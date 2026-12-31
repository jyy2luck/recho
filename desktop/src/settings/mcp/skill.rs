use std::{fs, io, path::Path};

macro_rules! skill_file {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../../../../skills/recho/", $name)),
        )
    };
}

pub(super) fn install(target: &Path) -> io::Result<()> {
    match target.symlink_metadata() {
        Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let stage = tempfile::tempdir_in(parent)?;
    for (name, contents) in [
        skill_file!("SKILL.md"),
        skill_file!("agents/openai.yaml"),
        skill_file!("references/api-debugging.md"),
        skill_file!("references/capture.md"),
        skill_file!("references/network-analysis.md"),
        skill_file!("references/rules.md"),
        skill_file!("references/session-compare.md"),
    ] {
        let path = stage.path().join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, contents)?;
    }
    // A plain rename could replace an empty directory created during installation.
    tempfile::TempPath::try_from_path(stage.path())?.persist_noclobber(target)?;
    let _ = stage.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_taken(target: &Path) {
        let error = install(target).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn installs_all_bundled_files() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let target = home.path().join("用户/.agents/skills/recho");
        install(&target)?;
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../skills/recho");
        for folder in ["", "agents", "references"] {
            let installed = target.join(folder);
            let files = fs::read_dir(source.join(folder))?.collect::<io::Result<Vec<_>>>()?;
            assert_eq!(fs::read_dir(&installed)?.count(), files.len());
            for entry in files {
                if entry.file_type()?.is_file() {
                    assert_eq!(
                        fs::read(installed.join(entry.file_name()))?,
                        fs::read(entry.path())?
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn preserves_existing_directories_and_files() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let target = root.path().join("recho");
        fs::create_dir(&target)?;
        assert_taken(&target);
        assert_eq!(fs::read_dir(&target)?.count(), 0);

        let file = target.join("SKILL.md");
        fs::write(&file, "custom")?;
        assert_taken(&target);
        assert_taken(&file);
        assert_eq!(fs::read(&file)?, b"custom");
        assert_eq!(fs::read_dir(&target)?.count(), 1);
        Ok(())
    }

    #[test]
    fn preserves_dangling_symlinks() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let target = root.path().join("recho");
        let missing = Path::new("missing");
        #[cfg(unix)]
        std::os::unix::fs::symlink(missing, &target)?;
        #[cfg(windows)]
        if let Err(error) = std::os::windows::fs::symlink_dir(missing, &target) {
            if error.raw_os_error() == Some(1314) {
                return Ok(()); // Windows requires Developer Mode or symlink privileges.
            }
            return Err(error);
        }
        assert_taken(&target);
        assert_eq!(fs::read_link(target)?, missing);
        Ok(())
    }
}
