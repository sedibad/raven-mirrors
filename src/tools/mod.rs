//! Operator tooling around the ranker: completions, man pages, systemd units,
//! pacman hooks, diagnostics, and mirrorlist compare, lint and import.

pub mod compare;
pub mod completions;
pub mod doctor;
pub mod history_view;
pub mod hook;
pub mod import;
pub mod lint;
pub mod man;
pub mod mirrorlist;
pub mod probe;
pub mod run;
pub mod systemd;

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// One error type for every tool: a rejected input value or a failed file operation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolError {
    #[error("invalid {field}: {reason}")]
    Invalid { field: &'static str, reason: String },
    #[error("{0}")]
    Io(String),
}

pub type ToolResult<T> = Result<T, ToolError>;

pub fn invalid(field: &'static str, reason: impl Into<String>) -> ToolError {
    ToolError::Invalid {
        field,
        reason: reason.into(),
    }
}

pub fn io_error(context: impl std::fmt::Display, e: &std::io::Error) -> ToolError {
    ToolError::Io(format!("{context}: {e}"))
}

/// Characters allowed in values that end up inside unit files, hook files and
/// command lines. No quotes, spaces, `$`, `%`, `\`, `;` or control characters,
/// so no value can start a new line, a new option or a shell expansion.
fn is_plain_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '+' | '@' | ':' | '=' | ',' | '-')
}

/// A single command line word that is safe to write unquoted.
pub fn plain_word<'a>(field: &'static str, value: &'a str) -> ToolResult<&'a str> {
    if value.is_empty() {
        return Err(invalid(field, "must not be empty"));
    }
    if value.len() > 512 {
        return Err(invalid(field, "too long"));
    }
    if let Some(bad) = value.chars().find(|c| !is_plain_char(*c)) {
        return Err(invalid(field, format!("character {bad:?} is not allowed")));
    }
    Ok(value)
}

/// An absolute path without `..` segments made only of plain characters.
pub fn plain_path<'a>(field: &'static str, value: &'a str) -> ToolResult<&'a str> {
    plain_word(field, value)?;
    if !value.starts_with('/') {
        return Err(invalid(field, "must be an absolute path"));
    }
    if value.split('/').any(|part| part == "..") {
        return Err(invalid(field, "must not contain .. segments"));
    }
    Ok(value)
}

/// Free text for a description line: printable ASCII only, no quotes.
pub fn description_text<'a>(field: &'static str, value: &'a str) -> ToolResult<&'a str> {
    if value.trim().is_empty() || value.len() > 200 {
        return Err(invalid(field, "must be 1 to 200 characters"));
    }
    if let Some(bad) = value.chars().find(|c| {
        !(c.is_ascii_graphic() || *c == ' ') || matches!(c, '"' | '\'' | '%' | '$' | '\\')
    }) {
        return Err(invalid(field, format!("character {bad:?} is not allowed")));
    }
    Ok(value)
}

/// A file name stem such as `raven-mirrors`: lowercase letters, digits and dashes.
pub fn unit_stem<'a>(field: &'static str, value: &'a str) -> ToolResult<&'a str> {
    let ok = !value.is_empty()
        && value.len() <= 48
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(value)
    } else {
        Err(invalid(
            field,
            "use 1 to 48 lowercase letters, digits or dashes",
        ))
    }
}

/// Creates `dir` when missing and refuses a symlink or a non-directory in its place.
pub fn ensure_dir(dir: &Path) -> ToolResult<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(meta) if meta.file_type().is_symlink() => Err(ToolError::Io(format!(
            "refusing to use symlink {}",
            dir.display()
        ))),
        Ok(_) => Err(ToolError::Io(format!("not a directory: {}", dir.display()))),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|e| io_error(dir.display(), &e))?;
            let meta = fs::symlink_metadata(dir).map_err(|e| io_error(dir.display(), &e))?;
            if meta.is_dir() {
                Ok(())
            } else {
                Err(ToolError::Io(format!("not a directory: {}", dir.display())))
            }
        }
        Err(e) => Err(io_error(dir.display(), &e)),
    }
}

/// Writes `contents` atomically with mode 0644, refusing symlink and special targets.
pub fn write_public_file(path: &Path, contents: &str) -> ToolResult<()> {
    crate::output::save::write_atomic(path, contents.as_bytes())
        .map_err(|e| ToolError::Io(format!("{}: {e}", path.display())))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))
        .map_err(|e| io_error(path.display(), &e))
}

/// A file the installer wrote, or would write in dry-run mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    pub path: std::path::PathBuf,
    pub bytes: usize,
    pub mode: u32,
}

/// Plans and optionally writes a set of `(file name, contents)` pairs in `dir`.
/// Every name is checked to be a bare file name first, so nothing leaves `dir`.
pub fn install_files(
    dir: &Path,
    files: &[(String, String)],
    dry_run: bool,
) -> ToolResult<Vec<PlannedFile>> {
    for (name, _) in files {
        let bare = Path::new(name)
            .file_name()
            .is_some_and(|n| n == name.as_str());
        if !bare || name.starts_with('.') {
            return Err(invalid(
                "file name",
                format!("{name:?} is not a bare file name"),
            ));
        }
    }
    let plan: Vec<PlannedFile> = files
        .iter()
        .map(|(name, text)| PlannedFile {
            path: dir.join(name),
            bytes: text.len(),
            mode: 0o644,
        })
        .collect();
    if dry_run {
        return Ok(plan);
    }
    ensure_dir(dir)?;
    for (file, (_, text)) in plan.iter().zip(files) {
        write_public_file(&file.path, text)?;
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_reject_injection() {
        assert!(plain_word("x", "--save").is_ok());
        for bad in [
            "a b", "a\nb", "a\"b", "a'b", "a$b", "a%h", "a;b", "a\\b", "", "a\0b", "é",
        ] {
            assert!(plain_word("x", bad).is_err(), "{bad:?}");
        }
        assert!(plain_word("x", &"a".repeat(513)).is_err());
    }

    #[test]
    fn plain_paths_must_be_absolute_and_clean() {
        assert!(plain_path("p", "/etc/pacman.d/mirrorlist").is_ok());
        assert!(plain_path("p", "etc/x").is_err());
        assert!(plain_path("p", "/etc/../shadow").is_err());
        assert!(plain_path("p", "/etc/a b").is_err());
    }

    #[test]
    fn descriptions_are_printable_and_unquoted() {
        assert!(description_text("d", "Refresh the Arch mirror list").is_ok());
        for bad in [
            "",
            "   ",
            "a\nb",
            "say \"hi\"",
            "it's",
            "50%",
            "$HOME",
            "tab\t",
        ] {
            assert!(description_text("d", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn stems_are_restricted() {
        assert!(unit_stem("n", "raven-mirrors").is_ok());
        for bad in ["", "-x", "Up", "a.b", "a/b", "a b"] {
            assert!(unit_stem("n", bad).is_err(), "{bad:?}");
        }
        assert!(unit_stem("n", &"a".repeat(49)).is_err());
    }

    #[test]
    fn ensure_dir_creates_and_refuses_symlink_and_file() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("a/b");
        ensure_dir(&sub).unwrap();
        ensure_dir(&sub).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&sub, &link).unwrap();
        assert!(ensure_dir(&link).is_err());
        let file = tmp.path().join("f");
        fs::write(&file, "x").unwrap();
        assert!(ensure_dir(&file).is_err());
    }

    #[test]
    fn install_files_dry_run_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("units");
        let files = vec![("a.service".to_string(), "x".to_string())];
        let plan = install_files(&dir, &files, true).unwrap();
        assert_eq!(plan[0].path, dir.join("a.service"));
        assert_eq!((plan[0].bytes, plan[0].mode), (1, 0o644));
        assert!(!dir.exists());
    }

    #[test]
    fn install_files_writes_0644_and_rejects_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let files = vec![("a.timer".to_string(), "hello\n".to_string())];
        install_files(tmp.path(), &files, false).unwrap();
        let meta = fs::metadata(tmp.path().join("a.timer")).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o644);
        for bad in ["../x", "a/b", ".hidden", "", "."] {
            let files = vec![(bad.to_string(), String::new())];
            assert!(install_files(tmp.path(), &files, true).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn write_public_file_refuses_symlink_target() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        fs::write(&real, "keep").unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(write_public_file(&link, "evil").is_err());
        assert_eq!(fs::read_to_string(&real).unwrap(), "keep");
    }
}
