//! Man pages for the main command and every subcommand.
use super::{PlannedFile, ToolError, ToolResult, install_files};
use crate::cli::Cli;
use clap::{Command, CommandFactory};
use std::path::Path;

fn render(cmd: &Command) -> ToolResult<String> {
    let mut buf = Vec::new();
    clap_mangen::Man::new(cmd.clone())
        .render(&mut buf)
        .map_err(|e| ToolError::Io(format!("render man page: {e}")))?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// The man page of the main command.
pub fn main_page() -> ToolResult<String> {
    render(&Cli::command())
}

/// Man page of one subcommand, or `None` when no such subcommand exists.
pub fn subcommand_page(name: &str) -> Option<ToolResult<String>> {
    let mut cmd = Cli::command();
    cmd.build();
    let sub = cmd.find_subcommand(name)?.clone();
    let bin = cmd.get_name().to_string();
    Some(render(&sub.display_name(format!("{bin}-{name}"))))
}

/// File names and contents of every page: `raven-mirrors.1`, `raven-mirrors-arch.1`, ...
pub fn all_pages() -> ToolResult<Vec<(String, String)>> {
    let mut cmd = Cli::command();
    cmd.build();
    let bin = cmd.get_name().to_string();
    let mut pages = vec![(format!("{bin}.1"), render(&cmd)?)];
    let names: Vec<String> = cmd
        .get_subcommands()
        .filter(|s| !s.is_hide_set() && s.get_name() != "help")
        .map(|s| s.get_name().to_string())
        .collect();
    for name in names {
        if let Some(page) = subcommand_page(&name) {
            pages.push((format!("{bin}-{name}.1"), page?));
        }
    }
    Ok(pages)
}

/// Writes all pages into `dir` with mode 0644. The directory is created if missing;
/// a symlinked directory or a symlinked page is refused.
pub fn write_pages(dir: &Path, dry_run: bool) -> ToolResult<Vec<PlannedFile>> {
    install_files(dir, &all_pages()?, dry_run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn main_page_is_roff_and_names_the_tool() {
        let page = main_page().unwrap();
        assert!(page.contains(".TH"));
        assert!(page.contains("raven\\-mirrors"));
        assert!(page.contains("rollback"));
    }

    #[test]
    fn subcommand_page_uses_dashed_name() {
        let page = subcommand_page("arch").unwrap().unwrap();
        assert!(page.contains("raven\\-mirrors\\-arch"));
        assert!(subcommand_page("nonsense").is_none());
    }

    #[test]
    fn all_pages_cover_main_and_each_subcommand_once() {
        let pages = all_pages().unwrap();
        let names: Vec<&str> = pages.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names[0], "raven-mirrors.1");
        assert!(names.contains(&"raven-mirrors-manjaro.1"));
        assert!(names.contains(&"raven-mirrors-rollback.1"));
        assert!(!names.contains(&"raven-mirrors-help.1"));
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    #[test]
    fn write_pages_creates_dir_and_sets_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("man/man1");
        let planned = write_pages(&dir, false).unwrap();
        assert!(planned.len() > 10);
        for f in &planned {
            let meta = std::fs::metadata(&f.path).unwrap();
            assert_eq!(meta.permissions().mode() & 0o777, 0o644);
            assert_eq!(meta.len() as usize, f.bytes);
        }
    }

    #[test]
    fn write_pages_refuses_symlinked_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(write_pages(&link, false).is_err());
        assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0);
    }

    #[test]
    fn write_pages_refuses_symlinked_page() {
        let tmp = tempfile::tempdir().unwrap();
        let victim = tmp.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();
        std::os::unix::fs::symlink(&victim, tmp.path().join("raven-mirrors.1")).unwrap();
        assert!(write_pages(tmp.path(), false).is_err());
        assert_eq!(std::fs::read_to_string(victim).unwrap(), "keep");
    }
}
