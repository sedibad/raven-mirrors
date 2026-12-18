//! Turns configuration values into plain command line overrides.
use super::countries;
use super::model::{Config, Tuning};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(u64),
    Float(f64),
    Flag,
    Text(String),
    List(Vec<String>),
}

/// One option the configuration wants to set, in the command line's own terms.
#[derive(Debug, Clone, PartialEq)]
pub struct Override {
    /// Long option name without dashes, such as `per-mirror-timeout`.
    pub option: &'static str,
    pub value: Value,
}

impl Override {
    pub fn flag_name(&self) -> String {
        format!("--{}", self.option)
    }

    /// Arguments to put on the command line, such as `["--eps", "0.1"]`.
    pub fn to_args(&self) -> Vec<String> {
        let flag = self.flag_name();
        match &self.value {
            Value::Flag => vec![flag],
            Value::Number(n) => vec![flag, n.to_string()],
            Value::Float(x) => vec![flag, x.to_string()],
            Value::Text(t) => vec![flag, t.clone()],
            Value::List(items) => vec![flag, items.join(",")],
        }
    }

    /// The option that clap refuses to combine with this one.
    pub fn conflicts_with(&self) -> Option<&'static str> {
        match self.option {
            "include-countries" => Some("exclude-countries"),
            "exclude-countries" => Some("include-countries"),
            "no-verify" => Some("strict-reference"),
            "strict-reference" => Some("no-verify"),
            _ => None,
        }
    }
}

pub fn env_name(option: &str) -> String {
    format!("RAVEN_MIRRORS_{}", option.to_uppercase().replace('-', "_"))
}

/// Arguments for every override the user has not already set.
/// `taken(option)` says whether the user set that option on the command line
/// or in the environment; the configuration never wins over either.
pub fn to_args(overrides: &[Override], taken: &dyn Fn(&str) -> bool) -> Vec<String> {
    overrides
        .iter()
        .filter(|o| !taken(o.option) && !o.conflicts_with().is_some_and(taken))
        .flat_map(Override::to_args)
        .collect()
}

impl Tuning {
    fn overrides(&self) -> Vec<Override> {
        let mut out = Vec::new();
        let mut number = |option, v: Option<u64>| {
            if let Some(n) = v {
                out.push(Override {
                    option,
                    value: Value::Number(n),
                });
            }
        };
        number("per-mirror-timeout", self.per_mirror_timeout_ms);
        number("min-per-mirror", self.min_per_mirror_ms);
        number("max-per-mirror", self.max_per_mirror_ms);
        number("min-bytes-per-mirror", self.min_bytes_per_mirror);
        number("max-bytes-per-mirror", self.max_bytes_per_mirror);
        number("eps-checks", self.eps_checks);
        number("concurrency", self.concurrency);
        number("concurrency-for-unlabeled", self.concurrency_for_unlabeled);
        number(
            "country-neighbors-per-country",
            self.country_neighbors_per_country,
        );
        number(
            "country-test-mirrors-per-country",
            self.country_test_mirrors_per_country,
        );
        number(
            "top-mirrors-number-to-retest",
            self.top_mirrors_number_to_retest,
        );
        number("retest-rounds", self.retest_rounds);
        number("max-mirrors-to-output", self.max_mirrors_to_output);
        number("verify-top", self.verify_top);
        number("max-db-lag", self.max_db_lag_hours);
        if let Some(eps) = self.eps {
            out.push(Override {
                option: "eps",
                value: Value::Float(eps),
            });
        }
        if let Some(protocols) = &self.protocols {
            out.push(Override {
                option: "protocol",
                value: Value::List(protocols.iter().map(|p| p.as_str().to_string()).collect()),
            });
        }
        for (option, list) in [
            ("include-countries", &self.include_countries),
            ("exclude-countries", &self.exclude_countries),
        ] {
            // An empty list means "unset": the command line cannot express it.
            if let Some(list) = list.as_ref().filter(|l| !l.is_empty()) {
                let codes = countries::resolve_codes(list).unwrap_or_else(|_| list.clone());
                out.push(Override {
                    option,
                    value: Value::List(codes),
                });
            }
        }
        if let Some(reference) = &self.reference {
            out.push(Override {
                option: "reference",
                value: Value::Text(reference.clone()),
            });
        }
        for (option, on) in [
            ("strict-reference", self.strict_reference),
            ("no-verify", self.no_verify),
            ("no-cache", self.no_cache),
        ] {
            if on == Some(true) {
                out.push(Override {
                    option,
                    value: Value::Flag,
                });
            }
        }
        out
    }
}

impl Config {
    /// Overrides for a run of `target`: `[defaults]` first, then `[target.NAME]`,
    /// then `[output]`. Only values the file sets appear. Flags can only be
    /// switched on, never off, because that is all a command line can say.
    pub fn overrides(&self, target: Option<&str>) -> Vec<Override> {
        let layered = Tuning::default().overlaid(&self.defaults).overlaid(
            target
                .and_then(|t| self.target.get(t))
                .unwrap_or(&Tuning::default()),
        );
        let mut out = layered.overrides();
        if let Some(save) = &self.output.save {
            out.push(Override {
                option: "save",
                value: Value::Text(save.to_string_lossy().into_owned()),
            });
        }
        for (option, on) in [
            ("disable-comments", self.output.disable_comments),
            (
                "disable-comments-in-file",
                self.output.disable_comments_in_file,
            ),
        ] {
            if on == Some(true) {
                out.push(Override {
                    option,
                    value: Value::Flag,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Options};
    use clap::{CommandFactory, Parser};

    fn config(text: &str) -> Config {
        toml::from_str(text).unwrap()
    }

    fn args(list: &[Override]) -> Vec<String> {
        to_args(list, &|_| false)
    }

    /// Parses real clap arguments the way the binary would.
    fn parse_options(extra: &[String]) -> Options {
        let mut all = vec!["raven-mirrors".to_string()];
        all.extend_from_slice(extra);
        all.push("stdin".into());
        Cli::parse_from(all).options
    }

    #[test]
    fn only_set_values_become_overrides() {
        assert!(Config::default().overrides(None).is_empty());
        let c = config("[defaults]\nverify_top = 4\neps = 0.1");
        let o = c.overrides(None);
        assert_eq!(
            args(&o),
            ["--verify-top", "4", "--eps", "0.1"].map(String::from)
        );
    }

    #[test]
    fn targets_override_defaults() {
        let c =
            config("[defaults]\nconcurrency = 8\n[target.arch]\nconcurrency = 2\nno_cache = true");
        assert_eq!(
            args(&c.overrides(Some("arch"))),
            ["--concurrency", "2", "--no-cache"].map(String::from)
        );
        assert_eq!(
            args(&c.overrides(Some("manjaro"))),
            ["--concurrency", "8"].map(String::from)
        );
    }

    #[test]
    fn countries_are_written_as_codes() {
        let c = config("[defaults]\nexclude_countries = [\"russia\", \"United States\", \"zz\"]");
        assert_eq!(
            args(&c.overrides(None)),
            ["--exclude-countries", "RU,US,ZZ"].map(String::from)
        );
    }

    #[test]
    fn target_can_switch_country_mode() {
        let c = config(
            "[defaults]\nexclude_countries = [\"US\"]\n[target.arch]\ninclude_countries = [\"Germany\"]",
        );
        assert_eq!(
            args(&c.overrides(Some("arch"))),
            ["--include-countries", "DE"].map(String::from)
        );
    }

    #[test]
    fn output_settings_and_flags() {
        let c = config(
            "[output]\nsave = \"/tmp/mirrorlist\"\ndisable_comments = true\ndisable_comments_in_file = false\n\
             [defaults]\nno_verify = false\nprotocols = [\"https\", \"http\"]",
        );
        assert_eq!(
            args(&c.overrides(None)),
            [
                "--protocol",
                "https,http",
                "--save",
                "/tmp/mirrorlist",
                "--disable-comments"
            ]
            .map(String::from)
        );
    }

    #[test]
    fn user_settings_win() {
        let c = config("[defaults]\nverify_top = 4\nconcurrency = 2");
        let o = c.overrides(None);
        let taken = |opt: &str| opt == "verify-top";
        assert_eq!(
            to_args(&o, &taken),
            ["--concurrency", "2"].map(String::from)
        );
    }

    #[test]
    fn conflicting_partner_blocks_the_override() {
        let c = config("[defaults]\nexclude_countries = [\"US\"]\nno_verify = true");
        let o = c.overrides(None);
        let taken = |opt: &str| opt == "include-countries" || opt == "strict-reference";
        assert!(to_args(&o, &taken).is_empty());
    }

    #[test]
    fn env_names_follow_the_command_line() {
        assert_eq!(
            env_name("per-mirror-timeout"),
            "RAVEN_MIRRORS_PER_MIRROR_TIMEOUT"
        );
        assert_eq!(env_name("max-db-lag"), "RAVEN_MIRRORS_MAX_DB_LAG");
    }

    /// Every option the file can produce must be accepted by the real parser,
    /// and must show up in the parsed values.
    #[test]
    fn overrides_are_accepted_by_the_real_command_line() {
        let c = config(
            "[defaults]\nprotocols = [\"http\", \"https\"]\nper_mirror_timeout_ms = 1234\n\
             min_per_mirror_ms = 100\nmax_per_mirror_ms = 900\nmin_bytes_per_mirror = 1000\n\
             max_bytes_per_mirror = 2000000\neps = 0.2\neps_checks = 10\nconcurrency = 5\n\
             concurrency_for_unlabeled = 7\ninclude_countries = [\"Germany\", \"nl\"]\n\
             country_neighbors_per_country = 1\ncountry_test_mirrors_per_country = 2\n\
             top_mirrors_number_to_retest = 4\nretest_rounds = 2\nmax_mirrors_to_output = 6\n\
             verify_top = 3\nmax_db_lag_hours = 12\nreference = \"https://ref.example/\"\n\
             no_cache = true\nstrict_reference = true\n\
             [output]\nsave = \"/tmp/x\"\ndisable_comments = true\ndisable_comments_in_file = true",
        );
        let o = parse_options(&args(&c.overrides(None)));
        assert_eq!(o.protocols.len(), 2);
        assert_eq!(o.per_mirror_timeout, 1234);
        assert_eq!((o.min_per_mirror, o.max_per_mirror), (100, 900));
        assert_eq!(
            (o.min_bytes_per_mirror, o.max_bytes_per_mirror),
            (1000, 2_000_000)
        );
        assert_eq!((o.eps, o.eps_checks), (0.2, 10));
        assert_eq!((o.concurrency, o.concurrency_for_unlabeled), (5, 7));
        assert_eq!(o.include_countries, ["DE", "NL"]);
        assert_eq!(
            (
                o.country_neighbors_per_country,
                o.country_test_mirrors_per_country
            ),
            (1, 2)
        );
        assert_eq!((o.top_mirrors_number_to_retest, o.retest_rounds), (4, 2));
        assert_eq!(
            (o.max_mirrors_to_output, o.verify_top, o.max_db_lag),
            (Some(6), 3, 12)
        );
        assert_eq!(o.reference.as_deref(), Some("https://ref.example/"));
        assert!(
            o.no_cache && o.strict_reference && o.disable_comments && o.disable_comments_in_file
        );
        assert_eq!(o.save.as_deref(), Some(std::path::Path::new("/tmp/x")));
        assert!(o.check().is_ok());
        let _ = Cli::command();
    }

    #[test]
    fn exclude_and_no_verify_are_accepted_by_clap() {
        let c = config("[defaults]\nexclude_countries = [\"US\"]\nno_verify = true");
        let o = parse_options(&args(&c.overrides(None)));
        assert_eq!(o.exclude_countries, ["US"]);
        assert!(o.no_verify);
    }
}
