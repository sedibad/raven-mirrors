//! Who may have written a file we are about to believe.
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// A run as root believes nothing another user could have written: a forged mirror list or
/// history would steer the mirrorlist root saves. Other users may read their own files.
pub fn trusted(kind_ok: bool, owner: u32, mode: u32, as_root: bool) -> bool {
    kind_ok && (!as_root || (owner == 0 && mode & 0o022 == 0))
}

/// Metadata of `path` if it is a file (or directory) this run may believe.
/// Root never follows a link, so one planted in a cache or state directory is refused;
/// an ordinary user may keep these files behind links, as dotfile managers do.
pub fn trusted_path(path: &Path, directory: bool, as_root: bool) -> Option<std::fs::Metadata> {
    let meta = if as_root {
        std::fs::symlink_metadata(path).ok()?
    } else {
        std::fs::metadata(path).ok()?
    };
    let kind_ok = if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    };
    trusted(kind_ok, meta.uid(), meta.mode(), as_root).then_some(meta)
}

pub fn running_as_root() -> bool {
    rustix::process::geteuid().is_root()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_reads_only_what_root_alone_can_write() {
        // (is the right kind, owner, mode, running as root)
        assert!(trusted(true, 0, 0o100_644, true));
        assert!(!trusted(true, 1000, 0o100_644, true), "another user's file");
        assert!(!trusted(true, 0, 0o100_664, true), "group writable");
        assert!(!trusted(true, 0, 0o100_646, true), "world writable");
        assert!(!trusted(false, 0, 0o100_644, true), "wrong kind of file");
    }

    #[test]
    fn an_ordinary_user_reads_their_own_files() {
        assert!(trusted(true, 1000, 0o100_644, false));
        assert!(!trusted(false, 1000, 0o100_644, false));
    }

    #[test]
    fn root_refuses_a_link_but_a_user_may_use_one() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::write(&real, "list").unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(trusted_path(&real, false, false).is_some());
        assert!(
            trusted_path(&link, false, false).is_some(),
            "a user's own link"
        );
        assert!(
            trusted_path(&link, false, true).is_none(),
            "root refuses links"
        );
        assert!(trusted_path(dir.path(), true, false).is_some());
        assert!(trusted_path(dir.path(), false, false).is_none());
    }
}
