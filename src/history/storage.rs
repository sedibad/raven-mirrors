//! Reading and atomically writing the history file.
use super::migrate::{self, Mirrors, Outcome};
use super::model::{Params, Store};
use serde::Serialize;
use std::fs::{self, DirBuilder};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const FORMAT_VERSION: u32 = 2;
/// Files above this size are treated as damaged.
pub const MAX_FILE_BYTES: u64 = 64 << 20;

#[derive(Serialize)]
struct Document<'a> {
    version: u32,
    mirrors: &'a Mirrors,
}

fn corrupt_name(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".corrupt");
    PathBuf::from(name)
}

fn read_limited(path: &Path) -> io::Result<Option<String>> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut text = String::new();
    file.take(MAX_FILE_BYTES + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "file too large"));
    }
    Ok(Some(text))
}

/// Drops unusable entries and applies the caps.
fn sanitize(mirrors: Mirrors, params: &Params) -> Mirrors {
    let mut out = Mirrors::new();
    for (url, mut list) in mirrors {
        let Some(k) = super::model::key(&url) else {
            continue;
        };
        list.retain(|e| e.bps.is_none_or(|s| s.is_finite() && s >= 0.0));
        list.sort_by_key(|e| e.at);
        let cap = params.max_entries_per_mirror.max(1);
        if list.len() > cap {
            list.drain(..list.len() - cap);
        }
        if !list.is_empty() {
            out.entry(k).or_default().extend(list);
        }
    }
    for list in out.values_mut() {
        list.sort_by_key(|e| e.at);
    }
    let max = params.max_mirrors.max(1);
    if out.len() > max {
        let mut by_age: Vec<(u64, String)> = out
            .iter()
            .map(|(k, v)| (v.last().map_or(0, |e| e.at), k.clone()))
            .collect();
        by_age.sort();
        for (_, k) in by_age.into_iter().take(out.len() - max) {
            out.remove(&k);
        }
    }
    out
}

fn move_aside(path: &Path, why: &str, store: &mut Store) {
    let target = corrupt_name(path);
    let note = match fs::rename(path, &target) {
        Ok(()) => format!(
            "history file was unusable ({why}); moved to {} and started fresh",
            target.display()
        ),
        Err(e) => format!("history file was unusable ({why}) and could not be moved aside: {e}"),
    };
    store.notices.push(note);
}

pub fn load(path: Option<&Path>, params: Params) -> Store {
    let mut store = Store::with_params(params);
    let Some(path) = path else { return store };
    store.path = Some(path.to_path_buf());
    // A history that another user could have written must not steer a run as root.
    let as_root = crate::trust::running_as_root();
    if as_root
        && path.symlink_metadata().is_ok()
        && crate::trust::trusted_path(path, false, true).is_none()
    {
        store.notices.push(format!(
            "history {} ignored: not a plain file owned by root with no group or world write",
            path.display()
        ));
        return store;
    }
    match read_limited(path) {
        Ok(None) => {}
        Ok(Some(text)) => match migrate::parse(&text, FORMAT_VERSION) {
            Outcome::Mirrors(m) => {
                store.mirrors = sanitize(m, &params);
                store.dirty = false;
            }
            Outcome::Newer(v) => {
                let why = format!("format version {v} is newer than {FORMAT_VERSION}");
                move_aside(path, &why, &mut store);
            }
            Outcome::Invalid(why) => move_aside(path, &why, &mut store),
        },
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            move_aside(path, &e.to_string(), &mut store)
        }
        Err(e) => store
            .notices
            .push(format!("cannot read history {}: {e}", path.display())),
    }
    store
}

/// Writes through a temp file in the same directory, then renames it into place.
pub fn write(path: &Path, mirrors: &Mirrors) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".history-")
        .suffix(".tmp")
        .tempfile_in(dir)?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    let doc = Document {
        version: FORMAT_VERSION,
        mirrors,
    };
    serde_json::to_writer(io::BufWriter::new(tmp.as_file_mut()), &doc)?;
    tmp.as_file_mut().flush()?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    // Make the rename itself durable; failure here only weakens durability.
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::model::Store;
    use super::*;
    use std::os::unix::fs::MetadataExt;
    use std::time::{Duration, UNIX_EPOCH};

    fn at(s: u64) -> std::time::SystemTime {
        UNIX_EPOCH + Duration::from_secs(s)
    }

    #[test]
    fn save_and_reload_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/raven-mirrors/history.json");
        let mut s = Store::load_from(Some(&path), Params::default());
        assert!(s.is_empty() && s.notices.is_empty());
        s.record("https://a.example/", true, Some(1e6), at(100));
        s.record("https://a.example/", false, None, at(200));
        s.save().unwrap();
        let back = Store::load_from(Some(&path), Params::default());
        assert_eq!(
            back.entries("https://a.example/"),
            s.entries("https://a.example/")
        );
        assert!(back.notices.is_empty());
    }

    #[test]
    fn file_and_directory_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/history.json");
        let mut s = Store::load_from(Some(&path), Params::default());
        s.record("https://a.example/", true, None, at(1));
        s.save().unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777,
            0o700
        );
    }

    #[test]
    fn save_leaves_no_temp_files_and_skips_clean_stores() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let mut s = Store::load_from(Some(&path), Params::default());
        s.save().unwrap();
        assert!(!path.exists());
        s.record("https://a.example/", true, None, at(1));
        s.save().unwrap();
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["history.json"]);
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        fs::write(&path, "{ not json").unwrap();
        let mut s = Store::load_from(Some(&path), Params::default());
        assert!(s.is_empty());
        assert_eq!(s.notices.len(), 1);
        assert_eq!(
            fs::read_to_string(corrupt_name(&path)).unwrap(),
            "{ not json"
        );
        assert!(!path.exists());
        s.record("https://a.example/", true, None, at(1));
        s.save().unwrap();
        assert_eq!(Store::load_from(Some(&path), Params::default()).len(), 1);
    }

    #[test]
    fn newer_version_is_preserved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        fs::write(&path, r#"{"version":99,"mirrors":{}}"#).unwrap();
        let s = Store::load_from(Some(&path), Params::default());
        assert!(s.notices[0].contains("newer"));
        assert!(corrupt_name(&path).exists());
    }

    #[test]
    fn old_version_is_migrated_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        fs::write(
            &path,
            r#"{"version":1,"runs":[{"url":"https://a.example/","ok":true,"speed":7.0,"at":5}]}"#,
        )
        .unwrap();
        let mut s = Store::load_from(Some(&path), Params::default());
        assert_eq!(s.entries("https://a.example/").len(), 1);
        assert!(s.notices.is_empty());
        s.record("https://a.example/", true, None, at(6));
        s.save().unwrap();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains(r#""version":2"#)
        );
    }

    #[test]
    fn loading_applies_caps_and_drops_junk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let text = r#"{"version":2,"mirrors":{
            "https://a.example/":[{"at":3,"ok":true},{"at":1,"ok":true},{"at":2,"ok":true}],
            "javascript:x":[{"at":1,"ok":true}],
            "https://b.example/":[{"at":1,"ok":true,"bps":-4.0}],
            "https://c.example/":[{"at":9,"ok":false}]}}"#;
        fs::write(&path, text).unwrap();
        let params = Params {
            max_entries_per_mirror: 2,
            max_mirrors: 1,
            ..Params::default()
        };
        let s = Store::load_from(Some(&path), params);
        assert_eq!(s.len(), 1);
        assert!(s.entries("https://c.example/").len() == 1);
        let s = Store::load_from(
            Some(&path),
            Params {
                max_entries_per_mirror: 2,
                ..Params::default()
            },
        );
        let times: Vec<u64> = s
            .entries("https://a.example/")
            .iter()
            .map(|e| e.at)
            .collect();
        assert_eq!(times, [2, 3]);
        assert!(s.entries("https://b.example/").is_empty());
    }

    #[test]
    fn unreadable_path_does_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        // A directory where the file should be.
        let path = dir.path().join("history.json");
        fs::create_dir(&path).unwrap();
        let s = Store::load_from(Some(&path), Params::default());
        assert!(s.is_empty());
        assert_eq!(s.notices.len(), 1);
    }

    #[test]
    fn no_path_means_memory_only() {
        let mut s = Store::load_from(None, Params::default());
        s.record("https://a.example/", true, None, at(1));
        s.save().unwrap();
    }
}
