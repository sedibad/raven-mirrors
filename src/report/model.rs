//! The report data and its JSON form.
use super::time::rfc3339;
use crate::speed::probe::Sample;
use serde::Serialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Bumped whenever a JSON field is renamed, removed or changes meaning.
pub const SCHEMA_VERSION: u32 = 1;

/// How many mirrors were left after each pipeline stage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub loaded: usize,
    pub filtered: usize,
    pub tested: usize,
    pub verified: usize,
    pub output: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Row {
    pub url: String,
    pub country: Option<String>,
    pub speed_bps: Option<f64>,
    pub connect_ms: Option<f64>,
    pub score: Option<f64>,
    /// `None` when verification did not run for this mirror.
    pub verified: Option<bool>,
    pub db_age_secs: Option<u64>,
    /// Why the mirror was dropped; empty for mirrors that made the list.
    pub reasons: Vec<String>,
}

fn finite(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite() && *x >= 0.0)
}

impl Row {
    #[cfg(test)]
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ..Self::default()
        }
    }

    pub fn from_sample(sample: &Sample) -> Self {
        Self {
            url: sample.mirror.url.to_string(),
            country: sample.mirror.country.map(|c| c.code.to_string()),
            speed_bps: Some(sample.speed),
            connect_ms: Some(sample.connect.as_secs_f64() * 1000.0),
            ..Self::default()
        }
        .sanitized()
    }

    #[cfg(test)]
    pub fn country(mut self, code: &str) -> Self {
        self.country = Some(code.to_string());
        self
    }

    #[cfg(test)]
    pub fn speed(mut self, bytes_per_second: f64) -> Self {
        self.speed_bps = Some(bytes_per_second);
        self.sanitized()
    }

    #[cfg(test)]
    pub fn connect(mut self, ms: f64) -> Self {
        self.connect_ms = Some(ms);
        self.sanitized()
    }

    pub fn score(mut self, score: f64) -> Self {
        self.score = Some(score);
        self.sanitized()
    }

    pub fn verified(mut self, verified: bool, db_age_secs: Option<u64>) -> Self {
        self.verified = Some(verified);
        self.db_age_secs = db_age_secs;
        self
    }

    pub fn reject(mut self, reason: impl Into<String>) -> Self {
        self.reasons.push(reason.into());
        self
    }

    /// Replaces NaN, infinite and negative numbers by "unknown".
    fn sanitized(mut self) -> Self {
        self.speed_bps = finite(self.speed_bps);
        self.connect_ms = finite(self.connect_ms);
        self.score = finite(self.score);
        self
    }

    #[cfg(test)]
    pub fn is_rejected(&self) -> bool {
        !self.reasons.is_empty() || self.verified == Some(false)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub tool: String,
    pub version: String,
    pub target: String,
    /// RFC 3339, UTC.
    pub started: String,
    pub started_unix: u64,
    pub duration_ms: u64,
    pub counts: Counts,
    pub mirrors: Vec<Row>,
}

impl Report {
    pub fn new(target: &str, started: SystemTime, duration: Duration) -> Self {
        let started_unix = started
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Self {
            schema_version: SCHEMA_VERSION,
            tool: "raven-mirrors".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            target: target.into(),
            started: rfc3339(started_unix),
            started_unix,
            duration_ms: u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
            counts: Counts::default(),
            mirrors: Vec::new(),
        }
    }

    pub fn with_counts(mut self, counts: Counts) -> Self {
        self.counts = counts;
        self
    }

    pub fn with_rows(mut self, rows: Vec<Row>) -> Self {
        self.mirrors = rows;
        self
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

#[cfg(test)]
pub fn sample_report() -> Report {
    Report::new(
        "arch",
        UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        Duration::from_millis(12_345),
    )
    .with_counts(Counts {
        loaded: 500,
        filtered: 300,
        tested: 120,
        verified: 9,
        output: 5,
    })
    .with_rows(vec![
        Row::new("https://mirror-a.example/arch/")
            .country("DE")
            .speed(25_400_000.0)
            .connect(18.0)
            .score(0.912)
            .verified(true, Some(3 * 3600)),
        Row::new("https://mirror-b.example/arch/")
            .country("US")
            .speed(800_000.0)
            .connect(240.0)
            .score(0.31)
            .verified(false, Some(5 * 86_400))
            .reject("database 5d behind"),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_has_stable_field_names() {
        let json: serde_json::Value =
            serde_json::from_str(&sample_report().to_json().unwrap()).unwrap();
        for key in [
            "schema_version",
            "tool",
            "version",
            "target",
            "started",
            "started_unix",
            "duration_ms",
            "counts",
            "mirrors",
        ] {
            assert!(json.get(key).is_some(), "{key}");
        }
        assert_eq!(json["schema_version"], SCHEMA_VERSION);
        assert_eq!(json["started"], "2023-11-14T22:13:20Z");
        assert_eq!(json["duration_ms"], 12_345);
        assert_eq!(json["counts"]["verified"], 9);
        let row = &json["mirrors"][0];
        for key in [
            "url",
            "country",
            "speed_bps",
            "connect_ms",
            "score",
            "verified",
            "db_age_secs",
            "reasons",
        ] {
            assert!(row.get(key).is_some(), "{key}");
        }
        assert_eq!(json["mirrors"][1]["reasons"][0], "database 5d behind");
    }

    #[test]
    fn unknown_values_are_null() {
        let row = Row::new("https://x.example/");
        let json = serde_json::to_value(&row).unwrap();
        assert!(json["speed_bps"].is_null() && json["verified"].is_null());
    }

    #[test]
    fn bad_numbers_become_unknown() {
        let row = Row::new("u")
            .speed(f64::NAN)
            .connect(f64::INFINITY)
            .score(-1.0);
        assert_eq!(
            (row.speed_bps, row.connect_ms, row.score),
            (None, None, None)
        );
    }

    #[test]
    fn rejection_is_detected() {
        assert!(!Row::new("u").is_rejected());
        assert!(Row::new("u").reject("slow").is_rejected());
        assert!(Row::new("u").verified(false, None).is_rejected());
        assert!(!Row::new("u").verified(true, None).is_rejected());
    }
}
