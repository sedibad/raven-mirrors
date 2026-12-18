//! Shell completions for every command and option of the CLI.
use crate::cli::Cli;
use clap::CommandFactory;
use clap_complete::Generator;
pub use clap_complete::Shell;
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(test)]
pub const SHELLS: [Shell; 5] = [
    Shell::Bash,
    Shell::Zsh,
    Shell::Fish,
    Shell::Elvish,
    Shell::PowerShell,
];

/// Writes the completion script for `shell` to `out`.
pub fn write_completions<W: Write>(shell: Shell, out: &mut W) {
    let mut cmd = Cli::command();
    let name = cmd.get_name().to_string();
    clap_complete::generate(shell, &mut cmd, name, out);
}

pub fn generate_to_string(shell: Shell) -> String {
    let mut buf = Vec::new();
    write_completions(shell, &mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// Maps `$SHELL` (such as `/usr/bin/fish`) to a supported shell.
pub fn detect_shell(shell_env: &str) -> Option<Shell> {
    let name = Path::new(shell_env.trim()).file_name()?.to_str()?;
    match name {
        "bash" | "sh" => Some(Shell::Bash),
        "zsh" => Some(Shell::Zsh),
        "fish" => Some(Shell::Fish),
        "elvish" => Some(Shell::Elvish),
        "pwsh" | "powershell" => Some(Shell::PowerShell),
        _ => None,
    }
}

/// File name the script should have, such as `_raven-mirrors` for zsh.
pub fn file_name(shell: Shell) -> String {
    shell.file_name(Cli::command().get_name())
}

/// The system-wide directory where `shell` loads completions from, when it has one.
pub fn system_directory(shell: Shell) -> Option<PathBuf> {
    let dir = match shell {
        Shell::Bash => "/usr/share/bash-completion/completions",
        Shell::Zsh => "/usr/share/zsh/site-functions",
        Shell::Fish => "/usr/share/fish/vendor_completions.d",
        _ => return None,
    };
    Some(PathBuf::from(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shell_mentions_binary_and_a_subcommand() {
        for shell in SHELLS {
            let text = generate_to_string(shell);
            assert!(!text.is_empty(), "{shell}");
            assert!(text.contains("raven-mirrors"), "{shell}");
            assert!(text.contains("rollback"), "{shell}");
        }
    }

    #[test]
    fn options_are_completed_too() {
        assert!(generate_to_string(Shell::Fish).contains("per-mirror-timeout"));
    }

    #[test]
    fn writer_and_string_agree() {
        let mut buf = Vec::new();
        write_completions(Shell::Bash, &mut buf);
        assert_eq!(
            String::from_utf8(buf).unwrap(),
            generate_to_string(Shell::Bash)
        );
    }

    #[test]
    fn detects_shell_from_env_value() {
        assert_eq!(detect_shell("/usr/bin/fish"), Some(Shell::Fish));
        assert_eq!(detect_shell("/bin/zsh\n"), Some(Shell::Zsh));
        assert_eq!(detect_shell("bash"), Some(Shell::Bash));
        assert_eq!(detect_shell("/usr/bin/tcsh"), None);
        assert_eq!(detect_shell(""), None);
    }

    #[test]
    fn file_names_follow_each_shell_convention() {
        assert_eq!(file_name(Shell::Zsh), "_raven-mirrors");
        assert_eq!(file_name(Shell::Bash), "raven-mirrors.bash");
        assert_eq!(file_name(Shell::Fish), "raven-mirrors.fish");
    }

    #[test]
    fn system_directories_exist_only_for_three_shells() {
        assert!(system_directory(Shell::Zsh).is_some());
        assert!(system_directory(Shell::Bash).is_some());
        assert!(system_directory(Shell::Fish).is_some());
        assert!(system_directory(Shell::Elvish).is_none());
        assert!(system_directory(Shell::PowerShell).is_none());
    }
}
