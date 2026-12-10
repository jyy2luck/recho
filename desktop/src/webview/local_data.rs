use std::{fs, io::ErrorKind, path::Path};

// RECHO_DATA_DIR can be a shared folder with files that belong to the user.
const DATA_ENTRIES: &[&str] = &[
    "capture-bodies",
    "capture-history.sqlite",
    "capture-history.sqlite-shm",
    "capture-history.sqlite-wal",
    "capture-history.sqlite-journal",
    "capture-list-filters.json",
    "certificates",
    "desktop-capture-columns.json",
    "desktop-captures.json",
    "desktop-rule-workspace.json",
    "desktop-search-presets.json",
    "desktop-theme.json",
    "library.json",
    "mcp-token.json",
    "platform.json",
    "rules.json",
    "settings.json",
    "workspace.json",
];

pub(super) fn reset(directory: &Path) -> Result<(), String> {
    if directory
        .join("control.json")
        .try_exists()
        .map_err(|error| error.to_string())?
    {
        return Err("数据目录仍在使用。请关闭其他 Recho 实例后重试。".into());
    }
    let removed = tempfile::Builder::new()
        .prefix(".recho-reset-")
        .tempdir_in(directory)
        .map_err(|error| error.to_string())?;
    let mut moved = Vec::new();
    for &entry in DATA_ENTRIES {
        let source = directory.join(entry);
        let target = removed.path().join(entry);
        match fs::rename(&source, &target) {
            Ok(()) => moved.push((source, target)),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                let mut restore_failed = false;
                for (source, target) in moved.into_iter().rev() {
                    restore_failed |= fs::rename(target, source).is_err();
                }
                if restore_failed {
                    let retained = removed.keep();
                    return Err(format!(
                        "无法移除 {entry}（{error}）。未恢复的数据位于 {}。",
                        retained.display()
                    ));
                }
                return Err(format!("无法移除 {entry}（{error}）"));
            }
        }
    }
    removed.close().map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_removes_recho_data_and_preserves_other_files() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::write(root.join("settings.json"), "settings").unwrap();
        fs::write(root.join("capture-history.sqlite-wal"), "wal").unwrap();
        fs::create_dir(root.join("certificates")).unwrap();
        fs::write(root.join("certificates/ca.key"), "key").unwrap();
        fs::write(root.join("unrelated.txt"), "keep").unwrap();
        fs::write(root.join("control.json"), "engine").unwrap();
        assert!(reset(root).is_err());
        assert!(root.join("settings.json").is_file());
        fs::remove_file(root.join("control.json")).unwrap();

        reset(root).unwrap();
        assert_eq!(fs::read(root.join("unrelated.txt")).unwrap(), b"keep");
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
        reset(root).unwrap();
    }
}
