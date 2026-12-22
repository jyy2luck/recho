use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const APPLY: &str = "--apply-recho-update";
const STAGING_PREFIX: &str = ".recho-update-";
const APPLY_TOKEN: &[u8] = b"recho-update-ready";
#[cfg(windows)]
const HELPER: &str = "update-helper.exe";
#[cfg(target_os = "macos")]
const HELPER: &str = "update-helper";
#[cfg(windows)]
const PAYLOAD: &str = "update.exe";
#[cfg(target_os = "macos")]
const PAYLOAD: &str = "recho.app";
#[cfg(windows)]
const BACKUP: &str = "previous.exe";
#[cfg(target_os = "macos")]
const BACKUP: &str = "previous.app";

struct Installation {
    executable: PathBuf,
    target: PathBuf,
    kind: &'static str,
}

impl Installation {
    fn current() -> io::Result<Self> {
        let executable = env::current_exe()?;
        #[cfg(windows)]
        let (kind, target) = (
            if installed_with_inno(&executable)? {
                "windows-installed"
            } else {
                "windows-portable"
            },
            executable.clone(),
        );
        #[cfg(target_os = "macos")]
        let (kind, target) = (
            "macos",
            executable
                .ancestors()
                .nth(3)
                .filter(|path| path.extension() == Some(OsStr::new("app")))
                .filter(|path| path.join("Contents/MacOS/recho") == executable)
                .ok_or_else(|| io::Error::other("Recho must run from an installed .app bundle"))?
                .to_path_buf(),
        );
        Ok(Self {
            executable,
            target,
            kind,
        })
    }
}

pub(super) fn asset_kind() -> io::Result<&'static str> {
    Ok(Installation::current()?.kind)
}

pub(super) struct PreparedUpdate {
    stage: tempfile::TempDir,
    installation: Installation,
}

pub(super) fn prepare(package: tempfile::TempPath) -> io::Result<PreparedUpdate> {
    let installation = Installation::current()?;
    let stage = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(installation.target.parent().ok_or_else(invalid_update)?)?;
    fs::copy(&installation.executable, stage.path().join(HELPER))?;
    #[cfg(windows)]
    {
        let payload = stage.path().join(PAYLOAD);
        if installation.kind == "windows-installed" {
            fs::copy(&package, payload)?;
        } else {
            let mut archive = zip::ZipArchive::new(fs::File::open(&package)?)?;
            let mut executable = archive.by_name("recho.exe")?;
            if !executable.is_file() || executable.is_symlink() || executable.size() == 0 {
                return Err(invalid_update());
            }
            io::copy(&mut executable, &mut fs::File::create_new(payload)?)?;
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut archive = zip::ZipArchive::new(fs::File::open(&package)?)?;
        for index in 0..archive.len() {
            let member = archive.by_index_raw(index)?;
            if !member
                .enclosed_name()
                .is_some_and(|path| path.starts_with(PAYLOAD) || path.starts_with("__MACOSX"))
            {
                return Err(invalid_update());
            }
        }
        let payload = stage.path().join(PAYLOAD);
        checked(
            Command::new("/usr/bin/ditto")
                .args(["-x", "-k"])
                .arg(&package)
                .arg(stage.path()),
            "Extracting the app bundle",
        )?;
        checked(
            Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict"])
                .arg(&payload),
            "Verifying the app bundle",
        )?;
        if !payload.join("Contents/MacOS/recho").is_file() {
            return Err(invalid_update());
        }
    }
    Ok(PreparedUpdate {
        stage,
        installation,
    })
}

impl PreparedUpdate {
    pub(super) fn launch(self) -> io::Result<()> {
        let mut child = Command::new(self.stage.path().join(HELPER))
            .arg(APPLY)
            .arg(&self.installation.target)
            .arg(&self.installation.executable)
            .arg(self.installation.kind)
            .args(env::args_os().skip(1))
            .stdin(Stdio::piped())
            .spawn()?;
        let mut pipe = child.stdin.take().expect("piped stdin");
        pipe.write_all(APPLY_TOKEN)?;
        let _ = self.stage.keep();
        // The helper sees EOF only after this process releases its executable.
        std::mem::forget(pipe);
        Ok(())
    }
}

pub(crate) fn apply_pending_update() -> io::Result<bool> {
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(APPLY)) {
        #[cfg(windows)]
        clean_previous_stage();
        return Ok(false);
    }
    let helper = env::current_exe()?;
    let stage = helper.parent().ok_or_else(invalid_update)?;
    let target = args.next().map(PathBuf::from).ok_or_else(invalid_update)?;
    let executable = args.next().map(PathBuf::from).ok_or_else(invalid_update)?;
    let kind = args.next().ok_or_else(invalid_update)?;
    if helper.file_name() != Some(OsStr::new(HELPER)) || !is_stage_for(stage, &target) {
        return Err(invalid_update());
    }
    #[cfg(windows)]
    if target != executable
        || !matches!(
            kind.to_str(),
            Some("windows-installed" | "windows-portable")
        )
    {
        return Err(invalid_update());
    }
    #[cfg(target_os = "macos")]
    if executable != target.join("Contents/MacOS/recho") || kind != "macos" {
        return Err(invalid_update());
    }
    let mut stdin = io::stdin().lock();
    let mut token = [0; APPLY_TOKEN.len()];
    stdin.read_exact(&mut token)?;
    if token != APPLY_TOKEN {
        return Err(invalid_update());
    }
    io::copy(&mut stdin, &mut io::sink())?;

    let restart_args: Vec<_> = args.collect();
    let mut restart = Command::new(&executable);
    restart
        .args(&restart_args)
        .stdin(Stdio::null())
        .env_remove("RECHO_UPDATE_ERROR");
    #[cfg(windows)]
    restart.env("RECHO_UPDATE_CLEANUP", stage);

    let payload = stage.join(PAYLOAD);
    let backup = stage.join(BACKUP);
    #[cfg(windows)]
    let result = if kind == "windows-installed" {
        install_inno(&payload, executable.parent().ok_or_else(invalid_update)?)
            .and_then(|()| launch_app(&mut restart))
    } else {
        replace_and_restart(&target, &payload, &backup, || launch_app(&mut restart))
    };
    #[cfg(target_os = "macos")]
    let result = replace_and_restart(&target, &payload, &backup, || launch_app(&mut restart));

    if let Err(error) = result {
        let mut restart_location = executable;
        let keep_stage = backup.exists();
        if keep_stage {
            // The backup is the recovery copy when a directory or executable could not be restored.
            eprintln!(
                "Update failed: {error}. Old application: {}",
                backup.display()
            );
            if !restart_location.is_file() {
                #[cfg(windows)]
                {
                    restart_location = backup.clone();
                }
                #[cfg(target_os = "macos")]
                {
                    restart_location = backup.join("Contents/MacOS/recho");
                }
            }
        }
        let mut recover = Command::new(restart_location);
        recover
            .args(restart_args)
            .stdin(Stdio::null())
            .env("RECHO_UPDATE_ERROR", error.to_string());
        #[cfg(windows)]
        if keep_stage {
            recover.env_remove("RECHO_UPDATE_CLEANUP");
        } else {
            recover.env("RECHO_UPDATE_CLEANUP", stage);
        }
        recover.spawn()?;
    }

    #[cfg(target_os = "macos")]
    if !backup.exists() {
        let _ = fs::remove_dir_all(stage);
    }
    Ok(true)
}

fn invalid_update() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid Recho update staging")
}

fn is_stage_for(stage: &Path, target: &Path) -> bool {
    target.is_absolute()
        && stage.parent() == target.parent()
        && stage
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.starts_with(STAGING_PREFIX))
        && fs::symlink_metadata(stage).is_ok_and(|entry| entry.file_type().is_dir())
}

fn launch_app(command: &mut Command) -> io::Result<()> {
    let mut child = command.spawn()?;
    // shortcut: detects immediate startup failures, use an app-ready signal if a longer check is needed.
    thread::sleep(Duration::from_millis(600));
    if let Some(status) = child.try_wait()? {
        return Err(io::Error::other(format!(
            "Recho stopped during restart ({status})"
        )));
    }
    Ok(())
}

fn replace_and_restart(
    target: &Path,
    payload: &Path,
    backup: &Path,
    restart: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    // Windows can release the executable a moment after the inherited pipe is closed.
    let mut attempts = 0;
    loop {
        match fs::rename(target, backup) {
            Ok(()) => break,
            Err(error)
                if cfg!(windows)
                    && error.kind() == io::ErrorKind::PermissionDenied
                    && attempts < 20 =>
            {
                attempts += 1;
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(error),
        }
    }
    let installed = fs::rename(payload, target);
    let swapped = installed.is_ok();
    if let Err(error) = installed.and_then(|()| restart()) {
        let rollback = if swapped {
            fs::rename(target, payload)
        } else {
            Ok(())
        };
        if let Err(rollback) = rollback.and_then(|()| fs::rename(backup, target)) {
            return Err(io::Error::other(format!(
                "{error}; restoring the old Recho failed ({rollback}). Backup: {}",
                backup.display()
            )));
        }
        return Err(error);
    }
    #[cfg(windows)]
    let _ = fs::remove_file(backup);
    #[cfg(target_os = "macos")]
    let _ = fs::remove_dir_all(backup);
    Ok(())
}

fn checked(command: &mut Command, action: &str) -> io::Result<()> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "{action} failed ({}). {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

#[cfg(windows)]
fn install_inno(payload: &Path, directory: &Path) -> io::Result<()> {
    use std::ffi::OsString;

    let mut target_directory = OsString::from("/DIR=");
    target_directory.push(directory);
    checked(
        Command::new(payload)
            .args([
                "/SP-",
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/NOCLOSEAPPLICATIONS",
                "/LANG=english",
            ])
            .arg(target_directory),
        "Running Recho Setup",
    )
}

#[cfg(windows)]
fn installed_with_inno(executable: &Path) -> io::Result<bool> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr};
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND},
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW},
    };

    let subkey: Vec<u16> =
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\io.github.jyy2luck.recho_is1"
            .encode_utf16()
            .chain([0])
            .collect();
    let name: Vec<u16> = "InstallLocation".encode_utf16().chain([0]).collect();
    let mut value = vec![0u16; 32_768];
    let mut bytes = (value.len() * size_of::<u16>()) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            ptr::null_mut(),
            value.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match result {
        0 => {
            let directory = OsString::from_wide(&value[..(bytes as usize / 2).saturating_sub(1)]);
            let recorded = PathBuf::from(directory).join("recho.exe");
            Ok(recorded.is_file() && same_file::is_same_file(executable, recorded)?)
        }
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(false),
        error => Err(io::Error::from_raw_os_error(error as i32)),
    }
}

#[cfg(windows)]
fn clean_previous_stage() {
    let Some(stage) = env::var_os("RECHO_UPDATE_CLEANUP").map(PathBuf::from) else {
        return;
    };
    if !env::current_exe().is_ok_and(|executable| is_stage_for(&stage, &executable)) {
        return;
    }
    thread::spawn(move || {
        // The Windows helper cannot remove its own executable until it stops running.
        for _ in 0..40 {
            match fs::remove_file(stage.join(HELPER)) {
                Ok(()) => break,
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
        let _ = fs::remove_file(stage.join(PAYLOAD));
        let _ = fs::remove_file(stage.join(BACKUP));
        let _ = fs::remove_dir(stage);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_previous_application_if_updated_one_cannot_start() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let payload = dir.path().join("payload");
        let backup = dir.path().join("backup");
        fs::write(&target, "old").unwrap();
        fs::write(&payload, "new").unwrap();

        let result = replace_and_restart(&target, &payload, &backup, || {
            assert_eq!(fs::read_to_string(&target).unwrap(), "new");
            Err(io::Error::other("restart failed"))
        });

        assert!(result.is_err());
        assert_eq!(fs::read_to_string(target).unwrap(), "old");
        assert_eq!(fs::read_to_string(payload).unwrap(), "new");
        assert!(!backup.exists());
    }
}
