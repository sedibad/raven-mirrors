//! Last good copy of each mirror list, used when its source is down.
use crate::trust::{running_as_root, trusted_path};
use std::path::PathBuf;
use std::time::Duration;

const MAX_AGE: Duration = Duration::from_secs(2 * 24 * 3600);
/// Same ceiling as a list fetched over the network.
const MAX_BYTES: u64 = 16 << 20;

/// FNV-1a: a stable file name for a source string.
fn key(target: &str, source: &str) -> String {
    let hash = source.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    });
    format!("{target}-{hash:016x}")
}

fn dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("raven-mirrors"))
}

pub fn store(target: &str, source: &str, text: &str) {
    let Some(dir) = dir() else { return };
    if std::fs::create_dir_all(&dir).is_ok() {
        // A failed cache write must never fail the run.
        let _ = crate::output::save::write_atomic(&dir.join(key(target, source)), text.as_bytes());
    }
}

pub fn load(target: &str, source: &str) -> Option<String> {
    let as_root = running_as_root();
    let dir = dir()?;
    trusted_path(&dir, true, as_root)?;
    let path = dir.join(key(target, source));
    let meta = trusted_path(&path, false, as_root)?;
    if meta.len() > MAX_BYTES {
        return None;
    }
    let age = meta.modified().ok()?.elapsed().ok()?;
    if age > MAX_AGE {
        return None;
    }
    std::fs::read_to_string(path).ok()
}
