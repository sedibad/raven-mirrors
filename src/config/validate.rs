//! Value checks that the schema alone cannot express.
use super::countries;
use super::error::Issue;
use super::model::{Config, OutputSettings, Tuning};
use crate::mirror;
use std::path::Path;

/// Command names of the targets, the only valid `[target.NAME]` tables.
pub const TARGETS: &[&str] = &[
    "arch",
    "blackarch",
    "artix",
    "archarm",
    "archlinuxcn",
    "arch4edu",
    "arcolinux",
    "cachyos",
    "chaotic-aur",
    "endeavouros",
    "manjaro",
    "openbsd",
    "rebornos",
    "stdin",
];

struct Check<'a> {
    prefix: String,
    issues: &'a mut Vec<Issue>,
}

impl Check<'_> {
    fn fail(&mut self, field: &str, message: impl Into<String>) {
        let key = if self.prefix.is_empty() {
            field.to_string()
        } else {
            format!("{}.{field}", self.prefix)
        };
        self.issues.push(Issue::new(key, message));
    }

    fn range(&mut self, field: &str, value: Option<u64>, lo: u64, hi: u64) {
        if let Some(v) = value
            && !(lo..=hi).contains(&v)
        {
            self.fail(field, format!("must be between {lo} and {hi}, got {v}"));
        }
    }

    fn float(&mut self, field: &str, value: f64, lo: f64, hi: f64) {
        if !(value.is_finite() && (lo..=hi).contains(&value)) {
            self.fail(field, format!("must be between {lo} and {hi}, got {value}"));
        }
    }

    fn path(&mut self, field: &str, value: Option<&Path>) {
        if value.is_some_and(|p| p.as_os_str().is_empty()) {
            self.fail(field, "must not be empty");
        }
    }
}

fn tuning(t: &Tuning, scope: &str, effective: &Tuning, issues: &mut Vec<Issue>) {
    let mut c = Check {
        prefix: scope.to_string(),
        issues,
    };
    if t.protocols.as_ref().is_some_and(Vec::is_empty) {
        c.fail("protocols", "needs at least one of \"http\", \"https\"");
    }
    c.range("per_mirror_timeout_ms", t.per_mirror_timeout_ms, 1, 600_000);
    c.range("min_per_mirror_ms", t.min_per_mirror_ms, 1, 600_000);
    c.range("max_per_mirror_ms", t.max_per_mirror_ms, 1, 600_000);
    c.range("min_bytes_per_mirror", t.min_bytes_per_mirror, 1, 1 << 30);
    c.range("max_bytes_per_mirror", t.max_bytes_per_mirror, 0, 1 << 30);
    c.range("eps_checks", t.eps_checks, 0, 10_000);
    c.range("concurrency", t.concurrency, 1, 10_000);
    c.range(
        "concurrency_for_unlabeled",
        t.concurrency_for_unlabeled,
        1,
        10_000,
    );
    c.range(
        "country_neighbors_per_country",
        t.country_neighbors_per_country,
        0,
        1000,
    );
    c.range(
        "country_test_mirrors_per_country",
        t.country_test_mirrors_per_country,
        0,
        1000,
    );
    c.range(
        "top_mirrors_number_to_retest",
        t.top_mirrors_number_to_retest,
        0,
        10_000,
    );
    c.range("retest_rounds", t.retest_rounds, 1, 100);
    c.range("max_mirrors_to_output", t.max_mirrors_to_output, 1, 100_000);
    c.range("verify_top", t.verify_top, 0, 100_000);
    c.range("max_db_lag_hours", t.max_db_lag_hours, 0, 24 * 365);
    if let Some(eps) = t.eps {
        c.float("eps", eps, 0.0, 1000.0);
    }
    for (field, list) in [
        ("include_countries", &t.include_countries),
        ("exclude_countries", &t.exclude_countries),
    ] {
        if let Some(list) = list
            && let Err(message) = countries::resolve_codes(list)
        {
            c.fail(field, message);
        }
    }
    if let Some(reference) = &t.reference
        && mirror::parse_base(reference).is_none()
    {
        c.fail(
            "reference",
            "must be a plain http(s) URL without credentials, query or fragment",
        );
    }
    // Rules between fields, judged on the merged values that would really be used.
    let (min, max) = (effective.min_per_mirror_ms, effective.max_per_mirror_ms);
    if let (Some(min), Some(max)) = (min, max)
        && min > max
        && (t.min_per_mirror_ms.is_some() || t.max_per_mirror_ms.is_some())
    {
        c.fail(
            "max_per_mirror_ms",
            format!("must be at least min_per_mirror_ms ({min}), got {max}"),
        );
    }
    let (min, max) = (
        effective.min_bytes_per_mirror,
        effective.max_bytes_per_mirror,
    );
    if let (Some(min), Some(max)) = (min, max)
        && max != 0
        && max < min
        && (t.min_bytes_per_mirror.is_some() || t.max_bytes_per_mirror.is_some())
    {
        c.fail(
            "max_bytes_per_mirror",
            format!("must be 0 or at least min_bytes_per_mirror ({min}), got {max}"),
        );
    }
    let filled = |l: &Option<Vec<String>>| l.as_ref().is_some_and(|l| !l.is_empty());
    if filled(&effective.include_countries) && filled(&effective.exclude_countries) {
        c.fail(
            "include_countries",
            "cannot be combined with exclude_countries",
        );
    }
    if effective.no_verify == Some(true) && effective.strict_reference == Some(true) {
        c.fail("no_verify", "cannot be combined with strict_reference");
    }
}

fn output(o: &OutputSettings, issues: &mut Vec<Issue>) {
    let mut c = Check {
        prefix: "output".into(),
        issues,
    };
    c.path("save", o.save.as_deref());
    c.path("report_file", o.report_file.as_deref());
}

/// Collects every problem instead of stopping at the first.
pub fn check(config: &Config) -> Vec<Issue> {
    let mut issues = Vec::new();
    let builtin = Tuning::builtin();
    tuning(
        &config.defaults,
        "defaults",
        &builtin.overlaid(&config.defaults),
        &mut issues,
    );
    for (name, t) in &config.target {
        if !TARGETS.contains(&name.as_str()) {
            let known = TARGETS.join(", ");
            issues.push(Issue::new(
                format!("target.{name}"),
                format!("unknown target, expected one of: {known}"),
            ));
            continue;
        }
        tuning(
            t,
            &format!("target.{name}"),
            &config.effective(Some(name)),
            &mut issues,
        );
    }
    if let Err(e) = config.score.weights.validate() {
        issues.push(Issue::new("score.weights", e.to_string()));
    }
    if let Err(e) = config.score.scales.validate() {
        issues.push(Issue::new("score.scales", e.to_string()));
    }
    let h = &config.history;
    let mut c = Check {
        prefix: "history".into(),
        issues: &mut issues,
    };
    c.range(
        "max_entries_per_mirror",
        Some(h.max_entries_per_mirror),
        1,
        1000,
    );
    c.range("max_mirrors", Some(h.max_mirrors), 1, 1_000_000);
    c.range("retention_days", Some(h.retention_days), 1, 36_500);
    c.float("half_life_days", h.half_life_days, 0.1, 3650.0);
    c.float("prior_weight", h.prior_weight, 0.0, 100.0);
    if let Some(p) = &h.path
        && !p.is_absolute()
    {
        c.fail("path", "must be an absolute path");
    }
    output(&config.output, &mut issues);
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Config {
        toml::from_str(text).unwrap()
    }

    fn keys(text: &str) -> Vec<String> {
        check(&parse(text)).into_iter().map(|i| i.key).collect()
    }

    #[test]
    fn defaults_are_valid() {
        assert!(check(&Config::default()).is_empty());
    }

    #[test]
    fn ranges_are_enforced() {
        let bad = keys(
            "[defaults]\nper_mirror_timeout_ms = 0\nconcurrency = 0\nretest_rounds = 0\n\
             max_mirrors_to_output = 0\neps = -1.0\nverify_top = 999999999",
        );
        for k in [
            "per_mirror_timeout_ms",
            "concurrency",
            "retest_rounds",
            "max_mirrors_to_output",
            "eps",
            "verify_top",
        ] {
            assert!(bad.contains(&format!("defaults.{k}")), "{k}: {bad:?}");
        }
    }

    #[test]
    fn nan_and_inf_eps_are_rejected() {
        assert_eq!(keys("[defaults]\neps = nan"), ["defaults.eps"]);
        assert_eq!(keys("[defaults]\neps = inf"), ["defaults.eps"]);
    }

    #[test]
    fn time_and_byte_bounds_must_be_ordered() {
        assert_eq!(
            keys("[defaults]\nmin_per_mirror_ms = 900\nmax_per_mirror_ms = 400"),
            ["defaults.max_per_mirror_ms"]
        );
        assert_eq!(
            keys("[defaults]\nmin_bytes_per_mirror = 5000\nmax_bytes_per_mirror = 100"),
            ["defaults.max_bytes_per_mirror"]
        );
        assert!(keys("[defaults]\nmax_bytes_per_mirror = 0").is_empty());
        // Only the min side is set, the built-in max (1000 ms) is then too low.
        assert_eq!(
            keys("[defaults]\nmin_per_mirror_ms = 2000"),
            ["defaults.max_per_mirror_ms"]
        );
    }

    #[test]
    fn target_overrides_are_checked_against_merged_values() {
        let k =
            keys("[defaults]\nmax_per_mirror_ms = 5000\n[target.arch]\nmin_per_mirror_ms = 4000");
        assert!(k.is_empty(), "{k:?}");
        let k =
            keys("[defaults]\nmax_per_mirror_ms = 5000\n[target.arch]\nmin_per_mirror_ms = 9000");
        assert_eq!(k, ["target.arch.max_per_mirror_ms"]);
    }

    #[test]
    fn include_and_exclude_conflict() {
        let k = keys("[defaults]\ninclude_countries = [\"DE\"]\nexclude_countries = [\"US\"]");
        assert_eq!(k, ["defaults.include_countries"]);
        let k = keys(
            "[defaults]\nexclude_countries = [\"US\"]\n[target.arch]\ninclude_countries = [\"DE\"]",
        );
        assert!(k.is_empty(), "{k:?}");
    }

    #[test]
    fn countries_must_exist() {
        let issues = check(&parse("[defaults]\nexclude_countries = [\"Germny\"]"));
        assert_eq!(issues.len(), 1);
        assert!(issues[0].message.contains("Germany (DE)"));
        assert!(keys("[defaults]\ninclude_countries = [\"usa\", \"zz\", \"holland\"]").is_empty());
    }

    #[test]
    fn reference_must_be_a_safe_url() {
        assert_eq!(
            keys("[defaults]\nreference = \"ftp://x/\""),
            ["defaults.reference"]
        );
        assert_eq!(
            keys("[defaults]\nreference = \"https://u:p@x/\""),
            ["defaults.reference"]
        );
        assert!(keys("[defaults]\nreference = \"https://geo.mirror.pkgbuild.com/\"").is_empty());
    }

    #[test]
    fn empty_protocol_list_and_verify_conflict() {
        assert_eq!(keys("[defaults]\nprotocols = []"), ["defaults.protocols"]);
        assert_eq!(
            keys("[defaults]\nno_verify = true\nstrict_reference = true"),
            ["defaults.no_verify"]
        );
    }

    #[test]
    fn unknown_targets_are_reported() {
        let issues = check(&parse("[target.archh]\nverify_top = 1"));
        assert_eq!(issues[0].key, "target.archh");
        assert!(issues[0].message.contains("arch,"));
    }

    #[test]
    fn score_history_and_output_are_checked() {
        let k = keys(
            "[score.weights]\nthroughput = 0\nlatency = 0\nstability = 0\nfreshness = 0\nhistory = 0\n\
             [score.scales]\nneutral = 2.0\n\
             [history]\nmax_entries_per_mirror = 0\nmax_mirrors = 0\nretention_days = 0\n\
             half_life_days = 0.0\nprior_weight = -1.0\npath = \"rel/h.json\"\n\
             [output]\nsave = \"\"\nreport_file = \"\"",
        );
        for k2 in [
            "score.weights",
            "score.scales",
            "history.max_entries_per_mirror",
            "history.max_mirrors",
            "history.retention_days",
            "history.half_life_days",
            "history.prior_weight",
            "history.path",
            "output.save",
            "output.report_file",
        ] {
            assert!(k.iter().any(|x| x == k2), "{k2}: {k:?}");
        }
    }

    #[test]
    fn every_problem_is_reported_not_just_the_first() {
        assert_eq!(
            keys("[defaults]\nconcurrency = 0\nretest_rounds = 0").len(),
            2
        );
    }
}
