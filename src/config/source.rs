//! Finding, reading and parsing the configuration file.
use super::error::{ConfigError, Issue, Result};
use super::model::Config;
use super::{span, validate};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Largest accepted config file.
pub const MAX_BYTES: u64 = 256 * 1024;
pub const ENV_VAR: &str = "RAVEN_MIRRORS_CONFIG";
pub const SYSTEM_PATH: &str = "/etc/raven-mirrors.toml";

/// Where to look. A path named by the user must exist; the standard places are optional.
#[derive(Debug, PartialEq, Eq)]
pub struct Search {
    pub required: bool,
    pub paths: Vec<PathBuf>,
}

/// Search order: `--config`, `$RAVEN_MIRRORS_CONFIG`, the user's XDG file, then `/etc`.
pub fn search(explicit: Option<&Path>, env: &dyn Fn(&str) -> Option<OsString>) -> Search {
    if let Some(p) = explicit {
        return Search {
            required: true,
            paths: vec![p.to_path_buf()],
        };
    }
    let var = |name: &str| env(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(p) = var(ENV_VAR) {
        return Search {
            required: true,
            paths: vec![p],
        };
    }
    let base = var("XDG_CONFIG_HOME")
        .filter(|p| p.is_absolute())
        .or_else(|| {
            var("HOME")
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".config"))
        });
    let mut paths: Vec<PathBuf> = base
        .into_iter()
        .map(|b| b.join("raven-mirrors").join("config.toml"))
        .collect();
    paths.push(SYSTEM_PATH.into());
    Search {
        required: false,
        paths,
    }
}

/// A root process must not trust a file that anyone could have rewritten.
pub fn check_permissions(mode: u32, running_as_root: bool) -> std::result::Result<(), String> {
    if running_as_root && mode & 0o002 != 0 {
        return Err(format!(
            "it is world-writable (mode {:03o}) and this process runs as root",
            mode & 0o777
        ));
    }
    Ok(())
}

fn io_error(path: &Path, source: io::Error) -> ConfigError {
    if source.kind() == io::ErrorKind::NotFound {
        ConfigError::Missing(path.to_path_buf())
    } else {
        ConfigError::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// Opens first and inspects the open file, so the checks apply to what is read.
pub fn read_file(path: &Path, running_as_root: bool) -> Result<String> {
    let file = File::open(path).map_err(|e| io_error(path, e))?;
    let meta = file.metadata().map_err(|e| io_error(path, e))?;
    if !meta.is_file() {
        return Err(ConfigError::NotAFile(path.to_path_buf()));
    }
    if meta.len() > MAX_BYTES {
        return Err(ConfigError::TooLarge {
            path: path.to_path_buf(),
            size: meta.len(),
            limit: MAX_BYTES,
        });
    }
    check_permissions(meta.mode(), running_as_root).map_err(|reason| ConfigError::Unsafe {
        path: path.to_path_buf(),
        reason,
    })?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error(path, e))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ConfigError::TooLarge {
            path: path.to_path_buf(),
            size: bytes.len() as u64,
            limit: MAX_BYTES,
        });
    }
    String::from_utf8(bytes).map_err(|_| {
        io_error(
            path,
            io::Error::new(io::ErrorKind::InvalidData, "file is not valid UTF-8"),
        )
    })
}

/// Parses and validates file text. `path` is only used in messages.
pub fn parse(text: &str, path: &Path) -> Result<Config> {
    if text.len() as u64 > MAX_BYTES {
        return Err(ConfigError::TooLarge {
            path: path.to_path_buf(),
            size: text.len() as u64,
            limit: MAX_BYTES,
        });
    }
    let config: Config = toml::from_str(text).map_err(|e| {
        let (line, column) = e
            .span()
            .map_or((1, 1), |s| span::line_column(text, s.start));
        ConfigError::Syntax {
            path: path.to_path_buf(),
            line,
            column,
            message: e.message().to_string(),
        }
    })?;
    let mut issues = validate::check(&config);
    if issues.is_empty() {
        return Ok(config);
    }
    for issue in &mut issues {
        locate(issue, text);
    }
    Err(ConfigError::Invalid {
        path: path.to_path_buf(),
        issues,
    })
}

fn locate(issue: &mut Issue, text: &str) {
    if let Some((line, column)) = span::locate(text, &issue.key) {
        issue.line = Some(line);
        issue.column = Some(column);
    }
}

/// The loaded configuration and the file it came from, if any.
pub fn load_located(
    explicit: Option<&Path>,
    env: &dyn Fn(&str) -> Option<OsString>,
    running_as_root: bool,
) -> Result<(Config, Option<PathBuf>)> {
    let found = search(explicit, env);
    for path in &found.paths {
        match read_file(path, running_as_root) {
            Ok(text) => return Ok((parse(&text, path)?, Some(path.clone()))),
            Err(ConfigError::Missing(_)) if !found.required => {}
            Err(e) => return Err(e),
        }
    }
    Ok((Config::default(), None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), OsString::from(v)))
            .collect();
        move |k| map.get(k).cloned()
    }

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn search_order() {
        let e = env(&[
            (ENV_VAR, "/env.toml"),
            ("XDG_CONFIG_HOME", "/xdg"),
            ("HOME", "/home/u"),
        ]);
        let s = search(Some(Path::new("/cli.toml")), &e);
        assert_eq!((s.required, s.paths), (true, vec!["/cli.toml".into()]));
        let s = search(None, &e);
        assert_eq!((s.required, s.paths), (true, vec!["/env.toml".into()]));
        let e = env(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", "/home/u")]);
        let s = search(None, &e);
        assert!(!s.required);
        assert_eq!(
            s.paths,
            [
                PathBuf::from("/xdg/raven-mirrors/config.toml"),
                PathBuf::from(SYSTEM_PATH)
            ]
        );
    }

    #[test]
    fn search_falls_back_to_home_and_ignores_relative_xdg() {
        let e = env(&[
            ("XDG_CONFIG_HOME", "rel"),
            ("HOME", "/home/u"),
            (ENV_VAR, ""),
        ]);
        let s = search(None, &e);
        assert_eq!(
            s.paths[0],
            PathBuf::from("/home/u/.config/raven-mirrors/config.toml")
        );
        let s = search(None, &env(&[]));
        assert_eq!(s.paths, [PathBuf::from(SYSTEM_PATH)]);
    }

    #[test]
    fn permission_rule_only_bites_for_root() {
        assert!(check_permissions(0o100_666, false).is_ok());
        assert!(check_permissions(0o100_644, true).is_ok());
        assert!(check_permissions(0o100_660, true).is_ok());
        let err = check_permissions(0o100_646, true).unwrap_err();
        assert!(
            err.contains("world-writable") && err.contains("646"),
            "{err}"
        );
    }

    #[test]
    fn root_refuses_world_writable_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), "c.toml", "");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o666)).unwrap();
        assert!(matches!(
            read_file(&p, true),
            Err(ConfigError::Unsafe { .. })
        ));
        assert!(read_file(&p, false).is_ok());
    }

    #[test]
    fn size_limit_and_file_kind() {
        let dir = tempfile::tempdir().unwrap();
        let big = write(dir.path(), "big.toml", &"#".repeat(MAX_BYTES as usize + 1));
        assert!(matches!(
            read_file(&big, false),
            Err(ConfigError::TooLarge { .. })
        ));
        let exact = write(dir.path(), "ok.toml", &"#".repeat(MAX_BYTES as usize));
        assert!(read_file(&exact, false).is_ok());
        assert!(matches!(
            read_file(dir.path(), false),
            Err(ConfigError::NotAFile(_))
        ));
        assert!(matches!(
            read_file(&dir.path().join("nope"), false),
            Err(ConfigError::Missing(_))
        ));
        let bin = dir.path().join("bin.toml");
        std::fs::write(&bin, [0xff, 0xfe]).unwrap();
        assert!(matches!(
            read_file(&bin, false),
            Err(ConfigError::Io { .. })
        ));
    }

    #[test]
    fn syntax_errors_carry_line_and_column() {
        let err = parse("[defaults]\neps = \n", Path::new("c.toml")).unwrap_err();
        let ConfigError::Syntax { line, column, .. } = err else {
            panic!("{err}");
        };
        assert_eq!((line, column), (2, 7));
        let err = parse("[defaults]\nbogus = 1\n", Path::new("c.toml")).unwrap_err();
        let ConfigError::Syntax { line, message, .. } = err else {
            panic!("{err}");
        };
        assert_eq!(line, 2);
        assert!(message.contains("unknown field"), "{message}");
    }

    #[test]
    fn validation_errors_are_located() {
        let text = "[defaults]\neps = 0.1\n\n[target.arch]\nconcurrency = 0\n";
        let err = parse(text, Path::new("c.toml")).unwrap_err();
        let ConfigError::Invalid { issues, .. } = &err else {
            panic!("{err}");
        };
        assert_eq!((issues[0].line, issues[0].column), (Some(5), Some(1)));
        assert!(
            err.to_string()
                .contains("line 5, column 1: target.arch.concurrency")
        );
    }

    #[test]
    fn load_prefers_the_named_file_and_requires_it() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), "c.toml", "[defaults]\nverify_top = 4\n");
        let (c, from) = load_located(Some(&p), &env(&[]), false).unwrap();
        assert_eq!(c.defaults.verify_top, Some(4));
        assert_eq!(from, Some(p));
        let missing = dir.path().join("none.toml");
        assert!(matches!(
            load_located(Some(&missing), &env(&[]), false),
            Err(ConfigError::Missing(_))
        ));
        let e = env(&[(ENV_VAR, missing.to_str().unwrap())]);
        assert!(matches!(
            load_located(None, &e, false),
            Err(ConfigError::Missing(_))
        ));
    }

    #[test]
    fn load_uses_the_xdg_file_and_defaults_when_absent() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("raven-mirrors");
        std::fs::create_dir(&sub).unwrap();
        write(&sub, "config.toml", "[defaults]\nretest_rounds = 5\n");
        let e = env(&[("XDG_CONFIG_HOME", dir.path().to_str().unwrap())]);
        let (c, from) = load_located(None, &e, false).unwrap();
        assert_eq!(c.defaults.retest_rounds, Some(5));
        assert!(from.is_some());
        let empty = tempfile::tempdir().unwrap();
        let e = env(&[("XDG_CONFIG_HOME", empty.path().to_str().unwrap())]);
        // /etc/raven-mirrors.toml may exist on a developer machine; only the source differs.
        let (_, from) = load_located(None, &e, false).unwrap();
        assert!(from.is_none() || from.as_deref() == Some(Path::new(SYSTEM_PATH)));
    }

    #[test]
    fn a_broken_file_is_an_error_not_a_silent_default() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), "c.toml", "this is not toml");
        assert!(load_located(Some(&p), &env(&[]), false).is_err());
    }
}
