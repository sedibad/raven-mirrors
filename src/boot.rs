//! Reads the command line, then fills gaps from the configuration file.
use crate::cli::Cli;
use crate::config;
use crate::profile::Profile;
use clap::Parser;
use std::ffi::OsString;

/// The command line and the environment always win over the file.
pub fn parse() -> Cli {
    let raw: Vec<OsString> = std::env::args_os().collect();
    let first = Cli::parse_from(&raw);
    let mut extra = if first.options.no_config {
        Vec::new()
    } else {
        from_config(&first, &raw)
    };
    let env_set = |option: &str| std::env::var_os(config::env_name(option)).is_some();
    let profile = profile_args(first.options.profile, &raw, &extra, &env_set);
    extra.extend(profile);
    if extra.is_empty() {
        return first;
    }
    Cli::parse_from(merged(&raw, extra))
}

/// Profile settings for every option that nothing stronger has set.
/// Order of authority: command line, environment, file, profile, built-in default.
fn profile_args(
    profile: Profile,
    raw: &[OsString],
    from_file: &[String],
    env_set: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    profile.args(&|option| {
        on_command_line(raw, option)
            || env_set(option)
            || from_file.contains(&format!("--{option}"))
    })
}

/// Arguments that stand for settings in the configuration file.
fn from_config(first: &Cli, raw: &[OsString]) -> Vec<String> {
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
    extra_args(&config.overrides(target), raw)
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
    fn each_stronger_source_beats_the_profile() {
        let raw = os(&[
            "raven-mirrors",
            "--profile",
            "weak",
            "--concurrency=2",
            "arch",
        ]);
        let from_file = vec!["--max-per-mirror".to_string(), "5000".to_string()];
        let env_set = |option: &str| option == "per-mirror-timeout";
        let args = profile_args(Profile::Weak, &raw, &from_file, &env_set);
        for taken in ["--concurrency", "--max-per-mirror", "--per-mirror-timeout"] {
            assert!(!args.iter().any(|a| a == taken), "{taken} was overridden");
        }
        let at = args.iter().position(|a| a == "--min-per-mirror");
        assert_eq!(
            at.and_then(|i| args.get(i + 1)).map(String::as_str),
            Some("2500")
        );
    }

    #[test]
    fn the_merged_command_line_parses_with_profile_values() {
        let raw = os(&[
            "raven-mirrors",
            "--profile",
            "vpn",
            "--concurrency",
            "3",
            "arch",
        ]);
        let extra = profile_args(Profile::Vpn, &raw, &[], &|_| false);
        let cli = Cli::parse_from(merged(&raw, extra));
        assert_eq!(cli.options.concurrency, 3);
        assert_eq!(cli.options.concurrency_for_unlabeled, 12);
        assert_eq!(cli.options.per_mirror_timeout, 8000);
        assert_eq!(cli.options.profile, Profile::Vpn);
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
