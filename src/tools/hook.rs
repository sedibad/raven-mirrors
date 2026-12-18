//! A pacman hook that re-ranks mirrors after `pacman-mirrorlist` upgrades, and a helper
//! that carries the user's `Server` lines over into a fresh `.pacnew` file.
use super::mirrorlist::{LineKind, parse_lines};
use super::systemd::{DEFAULT_BINARY, check_command, exec_words};
use super::{
    PlannedFile, ToolError, ToolResult, description_text, install_files, invalid, io_error,
    unit_stem, write_public_file,
};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_HOOK_DIR: &str = "/etc/pacman.d/hooks";
pub const DEFAULT_TARGET: &str = "pacman-mirrorlist";
const MAX_TARGETS: usize = 8;
const MAX_LIST_BYTES: u64 = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookSpec {
    /// File name stem; the hook is written as `<name>.hook`.
    pub name: String,
    pub binary: String,
    /// A distribution subcommand such as `arch`.
    pub subcommand: String,
    pub extra_args: Vec<String>,
    /// File the ranked list is saved to.
    pub output: String,
    /// Packages whose upgrade triggers the hook.
    pub targets: Vec<String>,
    pub description: String,
}

impl HookSpec {
    pub fn new(subcommand: &str, output: &str) -> Self {
        Self {
            name: "raven-mirrors".into(),
            binary: DEFAULT_BINARY.into(),
            subcommand: subcommand.into(),
            extra_args: Vec::new(),
            output: output.into(),
            targets: vec![DEFAULT_TARGET.into()],
            description: "Re-ranking mirrors with raven-mirrors".into(),
        }
    }

    pub fn file_name(&self) -> String {
        format!("{}.hook", self.name)
    }

    /// Checks every field. Hook text is built only from a spec that passes.
    pub fn validate(&self) -> ToolResult<()> {
        unit_stem("name", &self.name)?;
        description_text("description", &self.description)?;
        check_command(
            &self.binary,
            &self.output,
            &self.subcommand,
            &self.extra_args,
        )?;
        if self.targets.is_empty() || self.targets.len() > MAX_TARGETS {
            return Err(invalid(
                "target",
                format!("give 1 to {MAX_TARGETS} packages"),
            ));
        }
        for (i, target) in self.targets.iter().enumerate() {
            package_name(target)?;
            if self.targets[..i].contains(target) {
                return Err(invalid("target", format!("{target} is listed twice")));
            }
        }
        Ok(())
    }

    /// The hook file text.
    pub fn render(&self) -> ToolResult<String> {
        self.validate()?;
        let mut out = String::from("[Trigger]\nOperation = Upgrade\nType = Package\n");
        for target in &self.targets {
            line(&mut out, "Target", target)?;
        }
        out.push_str("\n[Action]\n");
        line(&mut out, "Description", &self.description)?;
        line(&mut out, "When", "PostTransaction")?;
        let words = exec_words(&self.output, &self.extra_args, &self.subcommand);
        line(
            &mut out,
            "Exec",
            &format!("{} {}", self.binary, words.join(" ")),
        )?;
        check_hook_syntax(&out).map_err(ToolError::Io)?;
        Ok(out)
    }
}

/// A pacman package name: lowercase letters, digits and `@._+-`, not starting with `-` or `.`.
fn package_name(name: &str) -> ToolResult<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "@._+-".contains(c));
    if ok {
        Ok(())
    } else {
        Err(invalid("target", format!("{name:?} is not a package name")))
    }
}

fn line(out: &mut String, key: &str, value: &str) -> ToolResult<()> {
    if value.chars().any(char::is_control) {
        return Err(invalid(
            "hook value",
            format!("{key} contains a control character"),
        ));
    }
    let _ = writeln!(out, "{key} = {value}");
    Ok(())
}

/// Structural check: `[Trigger]` and `[Action]` sections of `Key = Value` lines with the
/// keys pacman requires, and no control characters.
pub fn check_hook_syntax(text: &str) -> Result<(), String> {
    let mut section = "";
    let mut seen: Vec<(String, String)> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        if raw.chars().any(char::is_control) {
            return Err(format!("line {n}: control character"));
        }
        if raw.is_empty() {
            continue;
        }
        if let Some(name) = raw.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = match name {
                "Trigger" => "Trigger",
                "Action" => "Action",
                _ => return Err(format!("line {n}: unexpected section [{name}]")),
            };
            continue;
        }
        let (key, _) = raw
            .split_once(" = ")
            .filter(|(k, v)| !section.is_empty() && !k.is_empty() && !v.is_empty())
            .ok_or_else(|| format!("line {n}: not a Key = Value line"))?;
        let known = match section {
            "Trigger" => ["Operation", "Type", "Target"].contains(&key),
            _ => ["Description", "When", "Exec"].contains(&key),
        };
        if !known {
            return Err(format!("line {n}: unknown key {key} in [{section}]"));
        }
        seen.push((section.to_string(), key.to_string()));
    }
    for (section, key) in [
        ("Trigger", "Operation"),
        ("Trigger", "Type"),
        ("Trigger", "Target"),
        ("Action", "When"),
        ("Action", "Exec"),
    ] {
        if !seen.iter().any(|(s, k)| s == section && k == key) {
            return Err(format!("[{section}] needs {key}"));
        }
    }
    Ok(())
}

/// Writes the hook into `dir`. With `dry_run` nothing is touched and the plan is returned.
pub fn install(spec: &HookSpec, dir: &Path, dry_run: bool) -> ToolResult<Vec<PlannedFile>> {
    let text = spec.render()?;
    install_files(dir, &[(spec.file_name(), text)], dry_run)
}

/// Rebuilds `new` (a fresh `.pacnew`) so that it carries the active `Server` lines of
/// `old` in their order, placed where the new file lists its own servers.
pub fn merge_pacnew(old: &str, new: &str) -> ToolResult<String> {
    let kept: Vec<String> = parse_lines(old)
        .into_iter()
        .filter_map(|l| match l.kind {
            LineKind::Server(v) => Some(v),
            _ => None,
        })
        .collect();
    if kept.is_empty() {
        return Err(invalid("old mirrorlist", "has no Server lines to keep"));
    }
    if let Some(bad) = kept.iter().find(|v| v.chars().any(char::is_control)) {
        return Err(invalid(
            "old mirrorlist",
            format!("control character in {bad:?}"),
        ));
    }
    let mut lines: Vec<String> = Vec::new();
    let mut insert_at = None;
    for l in parse_lines(new) {
        match l.kind {
            LineKind::Server(_) => {
                insert_at.get_or_insert(lines.len());
            }
            LineKind::CommentedServer(_) => {
                insert_at.get_or_insert(lines.len());
                lines.push(l.text);
            }
            _ => lines.push(l.text),
        }
    }
    let block = kept.into_iter().map(|v| format!("Server = {v}"));
    let at = insert_at.unwrap_or(lines.len());
    lines.splice(at..at, block);
    Ok(lines.join("\n") + "\n")
}

/// What `merge_pacnew_files` did, or would do in dry-run mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeReport {
    pub list: PathBuf,
    pub pacnew: PathBuf,
    pub merged: String,
    pub written: bool,
}

fn read_small(path: &Path) -> ToolResult<String> {
    let meta = fs::symlink_metadata(path).map_err(|e| io_error(path.display(), &e))?;
    if !meta.is_file() || meta.len() > MAX_LIST_BYTES {
        return Err(ToolError::Io(format!(
            "{}: not a regular file of at most {MAX_LIST_BYTES} bytes",
            path.display()
        )));
    }
    fs::read_to_string(path).map_err(|e| io_error(path.display(), &e))
}

/// Merges `<list>.pacnew` into `list`, then removes the `.pacnew` file. Dry-run only reports.
pub fn merge_pacnew_files(list: &Path, dry_run: bool) -> ToolResult<MergeReport> {
    let mut pacnew_name = list.as_os_str().to_owned();
    pacnew_name.push(".pacnew");
    let pacnew = PathBuf::from(pacnew_name);
    let merged = merge_pacnew(&read_small(list)?, &read_small(&pacnew)?)?;
    if !dry_run {
        write_public_file(list, &merged)?;
        fs::remove_file(&pacnew).map_err(|e| io_error(pacnew.display(), &e))?;
    }
    Ok(MergeReport {
        list: list.to_path_buf(),
        pacnew,
        merged,
        written: !dry_run,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> HookSpec {
        HookSpec::new("arch", "/etc/pacman.d/mirrorlist")
    }

    #[test]
    fn renders_a_valid_hook() {
        let text = spec().render().unwrap();
        assert_eq!(
            text,
            "[Trigger]\nOperation = Upgrade\nType = Package\nTarget = pacman-mirrorlist\n\n[Action]\nDescription = Re-ranking mirrors with raven-mirrors\nWhen = PostTransaction\nExec = /usr/bin/raven-mirrors --allow-root --save /etc/pacman.d/mirrorlist arch\n"
        );
        assert_eq!(check_hook_syntax(&text), Ok(()));
        assert_eq!(spec().file_name(), "raven-mirrors.hook");
    }

    #[test]
    fn extra_args_and_targets_are_rendered() {
        let mut s = spec();
        s.extra_args = vec!["--protocol=https".into()];
        s.targets.push("pacman-mirrorlist-git".into());
        let text = s.render().unwrap();
        assert!(text.contains("Target = pacman-mirrorlist-git\n"));
        assert!(text.contains("--save /etc/pacman.d/mirrorlist --protocol=https arch\n"));
    }

    #[test]
    fn every_field_rejects_injection() {
        let bad = ["a\nb", "a\rb", "a\0b", "a b", "", "x\u{7f}"];
        for v in bad {
            let mut s = spec();
            s.name = v.into();
            assert!(s.validate().is_err(), "name {v:?}");
            let mut s = spec();
            s.binary = v.into();
            assert!(s.validate().is_err(), "binary {v:?}");
            let mut s = spec();
            s.output = v.into();
            assert!(s.validate().is_err(), "output {v:?}");
            let mut s = spec();
            s.targets = vec![v.into()];
            assert!(s.validate().is_err(), "target {v:?}");
            let mut s = spec();
            s.extra_args = vec![v.into()];
            assert!(s.validate().is_err(), "arg {v:?}");
        }
        for v in ["a\nb", "a\tb", "", "q\"q"] {
            let mut s = spec();
            s.description = v.into();
            assert!(s.validate().is_err(), "description {v:?}");
        }
        let mut s = spec();
        s.subcommand = "arch\nExec = /bin/sh".into();
        assert!(s.render().is_err());
        s.subcommand = "nope".into();
        assert!(s.render().is_err());
    }

    #[test]
    fn target_list_is_bounded_and_unique() {
        let mut s = spec();
        s.targets.clear();
        assert!(s.validate().is_err());
        s.targets = vec!["a".into(); 2];
        assert!(s.validate().is_err());
        s.targets = (0..=MAX_TARGETS).map(|i| format!("p{i}")).collect();
        assert!(s.validate().is_err());
        for bad in ["-x", ".x", "Up", "a/b", "a*"] {
            s.targets = vec![bad.into()];
            assert!(s.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn option_extras_cannot_override_fixed_flags() {
        let mut s = spec();
        s.extra_args = vec!["--save=/etc/shadow".into()];
        assert!(s.validate().is_err());
        s.extra_args = vec!["plain".into()];
        assert!(s.validate().is_err());
    }

    #[test]
    fn syntax_check_catches_structure_errors() {
        assert!(check_hook_syntax("Exec = x\n").is_err());
        assert!(check_hook_syntax("[Other]\n").is_err());
        assert!(check_hook_syntax("[Trigger]\nBogus = 1\n").is_err());
        assert!(check_hook_syntax("[Trigger]\nOperation = Upgrade\n").is_err());
        assert!(check_hook_syntax("[Trigger]\nOperation = a\u{1}\n").is_err());
    }

    #[test]
    fn install_dry_run_then_real() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hooks");
        let plan = install(&spec(), &dir, true).unwrap();
        assert_eq!(plan[0].path, dir.join("raven-mirrors.hook"));
        assert!(!dir.exists());
        install(&spec(), &dir, false).unwrap();
        let text = fs::read_to_string(dir.join("raven-mirrors.hook")).unwrap();
        assert_eq!(check_hook_syntax(&text), Ok(()));
        let mut bad = spec();
        bad.name = "x/../y".into();
        assert!(install(&bad, &dir, true).is_err());
    }

    const OLD: &str = "## mine\nServer = https://fast.example/$repo/os/$arch\nServer = https://other.example/$repo/os/$arch\n";
    const NEW: &str = "## Arch Linux mirrorlist\n\n## Germany\n#Server = https://de.example/$repo/os/$arch\n#Server = https://fr.example/$repo/os/$arch\n";

    #[test]
    fn merge_keeps_old_servers_and_new_comments() {
        let merged = merge_pacnew(OLD, NEW).unwrap();
        assert_eq!(
            merged,
            "## Arch Linux mirrorlist\n\n## Germany\nServer = https://fast.example/$repo/os/$arch\nServer = https://other.example/$repo/os/$arch\n#Server = https://de.example/$repo/os/$arch\n#Server = https://fr.example/$repo/os/$arch\n"
        );
        assert!(!merged.contains("## mine"));
    }

    #[test]
    fn merge_replaces_active_new_servers_and_appends_when_none() {
        let new = "# head\nServer = https://stock.example/$repo\n# tail\n";
        assert_eq!(
            merge_pacnew(OLD, new).unwrap(),
            "# head\nServer = https://fast.example/$repo/os/$arch\nServer = https://other.example/$repo/os/$arch\n# tail\n"
        );
        assert_eq!(
            merge_pacnew(OLD, "# only\n").unwrap(),
            "# only\nServer = https://fast.example/$repo/os/$arch\nServer = https://other.example/$repo/os/$arch\n"
        );
    }

    #[test]
    fn merge_refuses_old_list_without_servers_or_with_control_chars() {
        assert!(merge_pacnew("# nothing\n#Server = https://a/x\n", NEW).is_err());
        assert!(merge_pacnew("Server = https://a/x\u{1b}[0m\n", NEW).is_err());
    }

    #[test]
    fn merge_files_dry_run_and_real() {
        let tmp = tempfile::tempdir().unwrap();
        let list = tmp.path().join("mirrorlist");
        let pacnew = tmp.path().join("mirrorlist.pacnew");
        fs::write(&list, OLD).unwrap();
        fs::write(&pacnew, NEW).unwrap();
        let dry = merge_pacnew_files(&list, true).unwrap();
        assert!(!dry.written);
        assert_eq!(fs::read_to_string(&list).unwrap(), OLD);
        assert!(pacnew.exists());
        let done = merge_pacnew_files(&list, false).unwrap();
        assert_eq!(fs::read_to_string(&list).unwrap(), done.merged);
        assert_eq!(done.merged, dry.merged);
        assert!(!pacnew.exists());
        assert!(merge_pacnew_files(&list, false).is_err());
    }

    #[test]
    fn merge_files_refuse_symlinked_pacnew() {
        let tmp = tempfile::tempdir().unwrap();
        let list = tmp.path().join("mirrorlist");
        let target = tmp.path().join("target");
        fs::write(&list, OLD).unwrap();
        fs::write(&target, NEW).unwrap();
        std::os::unix::fs::symlink(&target, tmp.path().join("mirrorlist.pacnew")).unwrap();
        assert!(merge_pacnew_files(&list, true).is_err());
    }
}
