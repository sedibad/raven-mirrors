//! `--save` keeps the previous file next to the new one; `rollback` puts it back.
use super::save::write_atomic;
use crate::error::{Error, Result};
use std::path::{Path, PathBuf};

pub fn path_for(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".raven-bak");
    name.into()
}

pub fn save_with_backup(file: &Path, contents: &[u8]) -> Result<()> {
    if file.symlink_metadata().is_ok_and(|m| m.is_file()) {
        write_atomic(&path_for(file), &std::fs::read(file)?)?;
    }
    write_atomic(file, contents)
}

pub fn rollback(file: &Path) -> Result<()> {
    let backup = path_for(file);
    let old = std::fs::read(&backup)
        .map_err(|e| Error::Save(format!("no backup {}: {e}", backup.display())))?;
    write_atomic(file, &old)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_then_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mirrorlist");
        std::fs::write(&file, "old").unwrap();
        save_with_backup(&file, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        rollback(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
    }
}
