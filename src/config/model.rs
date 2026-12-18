//! The configuration schema. Unknown keys are errors.
use crate::history;
use crate::score::{Scales, Weights};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Http,
    Https,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    #[default]
    Text,
    Json,
    Csv,
    Markdown,
}

/// Run settings. Every field is optional: unset means "keep the command line default".
/// The same shape is used for `[defaults]` and for each `[target.NAME]`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tuning {
    pub protocols: Option<Vec<Protocol>>,
    pub per_mirror_timeout_ms: Option<u64>,
    pub min_per_mirror_ms: Option<u64>,
    pub max_per_mirror_ms: Option<u64>,
    pub min_bytes_per_mirror: Option<u64>,
    pub max_bytes_per_mirror: Option<u64>,
    pub eps: Option<f64>,
    pub eps_checks: Option<u64>,
    pub concurrency: Option<u64>,
    pub concurrency_for_unlabeled: Option<u64>,
    /// Country codes, English names or aliases.
    pub include_countries: Option<Vec<String>>,
    pub exclude_countries: Option<Vec<String>>,
    pub country_neighbors_per_country: Option<u64>,
    pub country_test_mirrors_per_country: Option<u64>,
    pub top_mirrors_number_to_retest: Option<u64>,
    pub retest_rounds: Option<u64>,
    pub max_mirrors_to_output: Option<u64>,
    pub verify_top: Option<u64>,
    pub max_db_lag_hours: Option<u64>,
    pub reference: Option<String>,
    pub strict_reference: Option<bool>,
    pub no_verify: Option<bool>,
    pub no_cache: Option<bool>,
}

impl Tuning {
    /// The command line defaults, written out so cross-field rules can be checked.
    pub fn builtin() -> Self {
        Self {
            protocols: Some(vec![Protocol::Https]),
            per_mirror_timeout_ms: Some(3000),
            min_per_mirror_ms: Some(300),
            max_per_mirror_ms: Some(1000),
            min_bytes_per_mirror: Some(70_000),
            max_bytes_per_mirror: Some(10_000_000),
            eps: Some(0.0625),
            eps_checks: Some(40),
            concurrency: Some(16),
            concurrency_for_unlabeled: Some(40),
            include_countries: Some(Vec::new()),
            exclude_countries: Some(Vec::new()),
            country_neighbors_per_country: Some(3),
            country_test_mirrors_per_country: Some(3),
            top_mirrors_number_to_retest: Some(8),
            retest_rounds: Some(3),
            max_mirrors_to_output: None,
            verify_top: Some(10),
            max_db_lag_hours: Some(24),
            reference: None,
            strict_reference: Some(false),
            no_verify: Some(false),
            no_cache: Some(false),
        }
    }

    /// `self` with every field that `top` sets replaced. Setting one country
    /// list drops the other layer's opposite list, so a target can switch
    /// from "exclude" to "include" without tripping the conflict rule.
    pub fn overlaid(&self, top: &Tuning) -> Tuning {
        macro_rules! pick {
            ($($f:ident),*) => { Tuning { $($f: top.$f.clone().or_else(|| self.$f.clone()),)* } };
        }
        let mut merged = pick!(
            protocols,
            per_mirror_timeout_ms,
            min_per_mirror_ms,
            max_per_mirror_ms,
            min_bytes_per_mirror,
            max_bytes_per_mirror,
            eps,
            eps_checks,
            concurrency,
            concurrency_for_unlabeled,
            include_countries,
            exclude_countries,
            country_neighbors_per_country,
            country_test_mirrors_per_country,
            top_mirrors_number_to_retest,
            retest_rounds,
            max_mirrors_to_output,
            verify_top,
            max_db_lag_hours,
            reference,
            strict_reference,
            no_verify,
            no_cache
        );
        let sets = |l: &Option<Vec<String>>| l.as_ref().is_some_and(|l| !l.is_empty());
        if sets(&top.include_countries) && !sets(&top.exclude_countries) {
            merged.exclude_countries = None;
        }
        if sets(&top.exclude_countries) && !sets(&top.include_countries) {
            merged.include_countries = None;
        }
        merged
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScoreSettings {
    pub weights: Weights,
    pub scales: Scales,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HistorySettings {
    pub enabled: bool,
    /// Overrides the default location under `$XDG_STATE_HOME`.
    pub path: Option<PathBuf>,
    pub max_entries_per_mirror: u64,
    pub max_mirrors: u64,
    pub half_life_days: f64,
    pub prior_weight: f64,
    /// Entries older than this are dropped at the end of a run.
    pub retention_days: u64,
}

impl Default for HistorySettings {
    fn default() -> Self {
        let p = history::Params::default();
        Self {
            enabled: true,
            path: None,
            max_entries_per_mirror: p.max_entries_per_mirror as u64,
            max_mirrors: p.max_mirrors as u64,
            half_life_days: p.half_life_days,
            prior_weight: p.prior_weight,
            retention_days: 90,
        }
    }
}

impl HistorySettings {
    pub fn params(&self) -> history::Params {
        let size = |v: u64| usize::try_from(v).unwrap_or(usize::MAX);
        history::Params {
            max_entries_per_mirror: size(self.max_entries_per_mirror),
            max_mirrors: size(self.max_mirrors),
            half_life_days: self.half_life_days,
            prior_weight: self.prior_weight,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OutputSettings {
    /// Format of the run report.
    pub format: OutputFormat,
    /// Write the report here instead of standard output.
    pub report_file: Option<PathBuf>,
    /// Same as `--save`.
    pub save: Option<PathBuf>,
    pub disable_comments: Option<bool>,
    pub disable_comments_in_file: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub defaults: Tuning,
    /// Per target overrides, keyed by the target's command name.
    pub target: BTreeMap<String, Tuning>,
    pub score: ScoreSettings,
    pub history: HistorySettings,
    pub output: OutputSettings,
}

impl Config {
    /// Built-in defaults, then `[defaults]`, then `[target.NAME]`.
    pub fn effective(&self, target: Option<&str>) -> Tuning {
        let base = Tuning::builtin().overlaid(&self.defaults);
        match target.and_then(|t| self.target.get(t)) {
            Some(t) => base.overlaid(t),
            None => base,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_matches_the_command_line_defaults() {
        let o = crate::cli::options(&[]);
        let t = Tuning::builtin();
        assert_eq!(t.per_mirror_timeout_ms, Some(o.per_mirror_timeout));
        assert_eq!(t.min_per_mirror_ms, Some(o.min_per_mirror));
        assert_eq!(t.max_per_mirror_ms, Some(o.max_per_mirror));
        assert_eq!(t.min_bytes_per_mirror, Some(o.min_bytes_per_mirror as u64));
        assert_eq!(t.max_bytes_per_mirror, Some(o.max_bytes_per_mirror as u64));
        assert_eq!(t.eps, Some(o.eps));
        assert_eq!(t.eps_checks, Some(o.eps_checks as u64));
        assert_eq!(t.concurrency, Some(o.concurrency as u64));
        assert_eq!(
            t.concurrency_for_unlabeled,
            Some(o.concurrency_for_unlabeled as u64)
        );
        assert_eq!(
            t.country_neighbors_per_country,
            Some(o.country_neighbors_per_country as u64)
        );
        assert_eq!(
            t.country_test_mirrors_per_country,
            Some(o.country_test_mirrors_per_country as u64)
        );
        assert_eq!(
            t.top_mirrors_number_to_retest,
            Some(o.top_mirrors_number_to_retest as u64)
        );
        assert_eq!(t.retest_rounds, Some(o.retest_rounds as u64));
        assert_eq!(t.verify_top, Some(o.verify_top as u64));
        assert_eq!(t.max_db_lag_hours, Some(o.max_db_lag));
        assert_eq!(
            t.max_mirrors_to_output,
            o.max_mirrors_to_output.map(|v| v as u64)
        );
        assert_eq!(o.protocols.len(), 1);
    }

    #[test]
    fn overlay_prefers_the_top_layer() {
        let base = Tuning {
            eps: Some(0.1),
            concurrency: Some(8),
            ..Tuning::default()
        };
        let top = Tuning {
            concurrency: Some(2),
            ..Tuning::default()
        };
        let m = base.overlaid(&top);
        assert_eq!((m.eps, m.concurrency), (Some(0.1), Some(2)));
    }

    #[test]
    fn switching_country_mode_in_a_target_drops_the_other_list() {
        let cfg = Config {
            defaults: Tuning {
                exclude_countries: Some(vec!["US".into()]),
                ..Tuning::default()
            },
            target: BTreeMap::from([(
                "arch".to_string(),
                Tuning {
                    include_countries: Some(vec!["DE".into()]),
                    ..Tuning::default()
                },
            )]),
            ..Config::default()
        };
        let e = cfg.effective(Some("arch"));
        assert_eq!(e.include_countries, Some(vec!["DE".to_string()]));
        assert_eq!(e.exclude_countries, None);
        let other = cfg.effective(Some("manjaro"));
        assert_eq!(other.exclude_countries, Some(vec!["US".to_string()]));
    }

    #[test]
    fn history_settings_default_to_the_store_defaults() {
        let p = HistorySettings::default().params();
        assert_eq!(p, history::Params::default());
    }

    #[test]
    fn unknown_keys_are_rejected_everywhere() {
        for text in [
            "bogus = 1",
            "[defaults]\nbogus = 1",
            "[target.arch]\nbogus = 1",
            "[score.weights]\nbogus = 1",
            "[score.scales]\nbogus = 1",
            "[history]\nbogus = 1",
            "[output]\nbogus = 1",
        ] {
            assert!(toml::from_str::<Config>(text).is_err(), "{text}");
        }
    }
}
