//! Reads the command line, then fills gaps from the configuration file.
use crate::cli::Cli;
use crate::config;
use clap::Parser;
use std::ffi::OsString;

/// The command line and the environment always win over the file.
pub fn parse() -> Cli {
    let raw: Vec<OsString> = std::env::args_os().collect();
    let first = Cli::parse_from(&raw);
    if first.options.no_config {
        return first;
    }
    let root = rustix::process::geteuid().is_root();
    let located = config::load_located(
        first.options.config.as_deref(),
        &|key| std::env::var_os(key),
        root,
    );
    let config = match located {
        Ok((config, _)) => config,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    config::set_history(config.history.params());
    let target = first.target.plan().map(|p| p.name);
    let extra = extra_args(&config.overrides(target), &raw);
    if extra.is_empty() {
        return first;
    }
    Cli::parse_from(merged(&raw, extra))
}

fn on_command_line(raw: &[OsString], option: &str) -> bool {
    let long = format!("--{option}");
    raw.iter().any(|a| {
        let a = a.to_string_lossy();
        a == long || a.starts_with(&format!("{long}="))
    })
}

fn extra_args(overrides: &[config::Override], raw: &[OsString]) -> Vec<String> {
    config::to_args(overrides, &|option| {
        on_command_line(raw, option) || std::env::var_os(config::env_name(option)).is_some()
    })
}

/// Options go before the subcommand, right after the program name.
fn merged(raw: &[OsString], extra: Vec<String>) -> Vec<OsString> {
    let mut all = Vec::with_capacity(raw.len() + extra.len());
    all.extend(raw.first().cloned());
    all.extend(extra.into_iter().map(OsString::from));
    all.extend(raw.iter().skip(1).cloned());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn command_line_detection() {
        let raw = os(&["raven-mirrors", "--eps=0.1", "--concurrency", "4", "arch"]);
        assert!(on_command_line(&raw, "eps"));
        assert!(on_command_line(&raw, "concurrency"));
        assert!(!on_command_line(&raw, "eps-checks"));
    }

    #[test]
    fn extras_go_before_the_subcommand() {
        let raw = os(&["raven-mirrors", "--allow-root", "arch"]);
        let all = merged(&raw, vec!["--eps".into(), "0.2".into()]);
        assert_eq!(
            all,
            os(&["raven-mirrors", "--eps", "0.2", "--allow-root", "arch"])
        );
    }
}
