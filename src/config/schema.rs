//! An example configuration file, with comments, for `--print-config-example` style use.

/// The commented example. Everything active in it is valid and equals the defaults;
/// alternatives are commented out.
pub fn example() -> String {
    EXAMPLE.to_string()
}

const EXAMPLE: &str = r#"# raven-mirrors configuration.
#
# Looked up in this order: --config FILE, $RAVEN_MIRRORS_CONFIG,
# $XDG_CONFIG_HOME/raven-mirrors/config.toml (or ~/.config/...), /etc/raven-mirrors.toml.
# Command line options and RAVEN_MIRRORS_* variables always win over this file.
# Unknown keys are errors. The file may be at most 256 KiB, and a world-writable
# file is refused when running as root.

# Settings for every target. Anything left out keeps the command line default.
[defaults]
# Allowed protocols. Plain http stays off unless listed.
protocols = ["https"]
# Connect and header timeout per mirror, milliseconds.
per_mirror_timeout_ms = 3000
# Download time per measurement, milliseconds.
min_per_mirror_ms = 300
max_per_mirror_ms = 1000
# Bytes per measurement; max 0 means unlimited.
min_bytes_per_mirror = 70000
max_bytes_per_mirror = 10000000
# Stop early once relative speed jitter over the last eps_checks chunks is at most eps.
eps = 0.0625
eps_checks = 40
# Parallel measurements.
concurrency = 16
concurrency_for_unlabeled = 40
# Countries by ISO code, English name or alias ("usa", "holland", "deutschland").
# Use either include or exclude, not both. "ZZ" means mirrors with no known country.
# include_countries = ["Germany", "Netherlands", "France"]
# exclude_countries = ["Russia", "ZZ"]
country_neighbors_per_country = 3
country_test_mirrors_per_country = 3
# How many of the fastest mirrors are measured again, and how many rounds.
top_mirrors_number_to_retest = 8
retest_rounds = 3
# max_mirrors_to_output = 10
# How many of the fastest mirrors are verified, 0 means all.
verify_top = 10
# Allowed age gap behind the newest package database, hours.
max_db_lag_hours = 24
# Trusted base URL to compare databases with.
# reference = "https://geo.mirror.pkgbuild.com/"
# strict_reference = false
# no_verify = false
# no_cache = false

# Per target overrides, named like the command: arch, manjaro, cachyos, chaotic-aur, ...
# Same keys as [defaults].
# [target.manjaro]
# max_db_lag_hours = 48
# exclude_countries = ["Russia"]

# How the final score is built. Weights are relative: only their ratios matter,
# but at least one must be greater than zero.
[score.weights]
throughput = 0.50
latency = 0.15
stability = 0.15
freshness = 0.10
history = 0.10

# Where a raw value scores 0 and where it scores 1.
[score.scales]
speed_floor = 100000.0
speed_ceiling = 100000000.0
latency_best_ms = 10.0
latency_worst_ms = 1500.0
# Retest rounds that vary by this much (std deviation / mean) score 0 for stability.
max_cv = 0.5
# Database age that still scores 1, and the age that scores 0, hours.
fresh_hours = 2.0
stale_hours = 48.0
# Value used when a signal is unknown.
neutral = 0.5

# Memory of earlier runs, used for the reliability score.
[history]
enabled = true
# path = "/home/me/.local/state/raven-mirrors/history.json"
max_entries_per_mirror = 30
max_mirrors = 20000
# A result counts half as much after this many days.
half_life_days = 14.0
# Weight of a 50% prior, in runs, so one lucky run does not score 100%.
prior_weight = 1.0
# Entries older than this are dropped.
retention_days = 90

[output]
# Report format: "text", "json", "csv" or "markdown".
format = "text"
# report_file = "/tmp/raven-report.json"
# save = "/etc/pacman.d/mirrorlist"
# disable_comments = false
# disable_comments_in_file = false
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::model::{Config, OutputFormat, Tuning};
    use crate::config::{source, validate};
    use std::path::Path;

    #[test]
    fn example_parses_and_validates() {
        let c = source::parse(&example(), Path::new("example.toml")).unwrap();
        assert_eq!(c.defaults.verify_top, Some(10));
        assert_eq!(c.output.format, OutputFormat::Text);
    }

    #[test]
    fn active_values_equal_the_defaults() {
        let c: Config = toml::from_str(&example()).unwrap();
        let d = Config::default();
        assert_eq!(c.score, d.score);
        assert_eq!(c.history, d.history);
        assert_eq!(c.output, d.output);
        let builtin = Tuning::builtin();
        assert_eq!(c.defaults.protocols, builtin.protocols);
        assert_eq!(
            c.defaults.per_mirror_timeout_ms,
            builtin.per_mirror_timeout_ms
        );
        assert_eq!(
            c.defaults.max_bytes_per_mirror,
            builtin.max_bytes_per_mirror
        );
        assert_eq!(c.defaults.eps, builtin.eps);
        assert_eq!(c.defaults.retest_rounds, builtin.retest_rounds);
        assert_eq!(c.defaults.max_db_lag_hours, builtin.max_db_lag_hours);
    }

    #[test]
    fn every_commented_setting_is_valid_when_enabled() {
        let enabled: String = example()
            .lines()
            .map(|l| {
                let t = l.trim_start_matches("# ");
                let is_setting = l.starts_with("# ")
                    && (t.contains(" = ") || t.starts_with("[target."))
                    && !t.starts_with("Use ")
                    && t.split(' ').next().is_some_and(|k| {
                        k.chars().all(|c| {
                            c.is_ascii_lowercase()
                                || c == '_'
                                || c == '['
                                || c == '.'
                                || c == ']'
                                || c == '-'
                        })
                    });
                if is_setting {
                    t.to_string()
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        // include and exclude cannot both be on, so drop the exclude line of [defaults].
        let enabled = enabled.replacen("exclude_countries = [\"Russia\", \"ZZ\"]\n", "", 1);
        let c = source::parse(&enabled, Path::new("example.toml"))
            .unwrap_or_else(|e| panic!("{e}\n{enabled}"));
        assert!(c.target.contains_key("manjaro"));
        assert!(validate::check(&c).is_empty());
    }
}
