//! Where the history file lives.
use std::ffi::OsString;
use std::path::PathBuf;

/// `$XDG_STATE_HOME/raven-mirrors/history.json`, else `~/.local/state/...`.
/// Relative or empty variables are ignored, as the XDG spec demands.
pub fn resolve(xdg_state: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute(xdg_state).or_else(|| absolute(home).map(|h| h.join(".local/state")))?;
    Some(base.join("raven-mirrors").join("history.json"))
}

pub fn default_path() -> Option<PathBuf> {
    resolve(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> Option<OsString> {
        Some(OsString::from(s))
    }

    #[test]
    fn prefers_xdg_state_home() {
        assert_eq!(
            resolve(os("/s"), os("/home/u")).unwrap(),
            PathBuf::from("/s/raven-mirrors/history.json")
        );
    }

    #[test]
    fn falls_back_to_home() {
        assert_eq!(
            resolve(None, os("/home/u")).unwrap(),
            PathBuf::from("/home/u/.local/state/raven-mirrors/history.json")
        );
        assert_eq!(
            resolve(os("relative/dir"), os("/home/u")).unwrap(),
            PathBuf::from("/home/u/.local/state/raven-mirrors/history.json")
        );
        assert!(resolve(os(""), os("")).is_none());
        assert!(resolve(None, None).is_none());
    }
}
