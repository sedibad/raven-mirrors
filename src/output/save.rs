//! Atomic writes: readers see the old file or the new one, never half of one.
use crate::error::{Error, Result};
use std::fs;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
use std::path::Path;

pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    let existing = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Some(meta),
        Ok(_) => {
            return Err(Error::Save(format!(
                "not a regular file: {}",
                path.display()
            )));
        }
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::Builder::new()
        .prefix(".raven-")
        .tempfile_in(parent)?;
    file.write_all(contents)?;
    let mode = existing
        .as_ref()
        .map_or(0o644, |m| m.permissions().mode() & 0o777);
    if let Some(meta) = &existing {
        // Only root can give files away; keeping our own owner is fine otherwise.
        let _ = fchown(file.as_file(), Some(meta.uid()), Some(meta.gid()));
    }
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| Error::Io(e.error))?;
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_keeps_mode_and_refuses_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("list");
        write_atomic(&file, b"a").unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o644
        );
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        write_atomic(&file, b"b").unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(write_atomic(&link, b"c").is_err());
        assert_eq!(fs::read(&file).unwrap(), b"b");
    }
}
