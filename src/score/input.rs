//! Plain input types of the scoring model and their validation.
use crate::speed::probe::Sample;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ScoreError {
    #[error("{field} must be a finite number, got {value}")]
    NotFinite { field: &'static str, value: f64 },
    #[error("{field} must not be negative, got {value}")]
    Negative { field: &'static str, value: f64 },
    #[error("{field} must be within {min}..={max}, got {value}")]
    OutOfRange {
        field: &'static str,
        value: f64,
        min: f64,
        max: f64,
    },
    #[error("at least one weight must be greater than zero")]
    NoWeight,
    #[error("invalid scale: {0}")]
    BadScale(&'static str),
}

pub(super) fn finite(field: &'static str, value: f64) -> Result<f64, ScoreError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ScoreError::NotFinite { field, value })
    }
}

pub(super) fn non_negative(field: &'static str, value: f64) -> Result<f64, ScoreError> {
    if finite(field, value)? < 0.0 {
        Err(ScoreError::Negative { field, value })
    } else {
        Ok(value)
    }
}

/// One scored signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    Throughput,
    Latency,
    Stability,
    Freshness,
    History,
}

impl Component {
    pub const ALL: [Component; 5] = [
        Self::Throughput,
        Self::Latency,
        Self::Stability,
        Self::Freshness,
        Self::History,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Throughput => "throughput",
            Self::Latency => "latency",
            Self::Stability => "stability",
            Self::Freshness => "freshness",
            Self::History => "history",
        }
    }
}

/// Relative importance of each component, in any unit; only ratios matter.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Weights {
    pub throughput: f64,
    pub latency: f64,
    pub stability: f64,
    pub freshness: f64,
    pub history: f64,
}

impl Default for Weights {
    fn default() -> Self {
        Self {
            throughput: 0.50,
            latency: 0.15,
            stability: 0.15,
            freshness: 0.10,
            history: 0.10,
        }
    }
}

impl Weights {
    pub fn get(&self, component: Component) -> f64 {
        match component {
            Component::Throughput => self.throughput,
            Component::Latency => self.latency,
            Component::Stability => self.stability,
            Component::Freshness => self.freshness,
            Component::History => self.history,
        }
    }

    /// Every weight must be finite and non-negative, and their sum positive.
    pub fn validate(&self) -> Result<(), ScoreError> {
        let mut sum = 0.0;
        for c in Component::ALL {
            sum += non_negative(c.name(), self.get(c))?;
        }
        if sum > 0.0 && sum.is_finite() {
            Ok(())
        } else if sum.is_finite() {
            Err(ScoreError::NoWeight)
        } else {
            Err(ScoreError::NotFinite {
                field: "weight sum",
                value: sum,
            })
        }
    }

    /// Weights divided by their sum, so they add up to one.
    pub fn shares(&self) -> Result<[f64; 5], ScoreError> {
        self.validate()?;
        let sum: f64 = Component::ALL.iter().map(|&c| self.get(c)).sum();
        Ok(Component::ALL.map(|c| self.get(c) / sum))
    }
}

/// Where each raw signal maps to zero and to one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scales {
    /// Bytes per second that score 0.
    pub speed_floor: f64,
    /// Bytes per second that score 1.
    pub speed_ceiling: f64,
    /// Connect time in ms that scores 1.
    pub latency_best_ms: f64,
    /// Connect time in ms that scores 0.
    pub latency_worst_ms: f64,
    /// Coefficient of variation that scores 0.
    pub max_cv: f64,
    /// Database age in hours that still scores 1.
    pub fresh_hours: f64,
    /// Database age in hours that scores 0.
    pub stale_hours: f64,
    /// Value used when a signal is unknown.
    pub neutral: f64,
}

impl Default for Scales {
    fn default() -> Self {
        Self {
            speed_floor: 100_000.0,
            speed_ceiling: 100_000_000.0,
            latency_best_ms: 10.0,
            latency_worst_ms: 1500.0,
            max_cv: 0.5,
            fresh_hours: 2.0,
            stale_hours: 48.0,
            neutral: 0.5,
        }
    }
}

impl Scales {
    pub fn validate(&self) -> Result<(), ScoreError> {
        let positive = |field, v: f64| {
            if finite(field, v)? > 0.0 {
                Ok(())
            } else {
                Err(ScoreError::BadScale("values must be greater than zero"))
            }
        };
        positive("speed_floor", self.speed_floor)?;
        positive("speed_ceiling", self.speed_ceiling)?;
        positive("latency_best_ms", self.latency_best_ms)?;
        positive("latency_worst_ms", self.latency_worst_ms)?;
        positive("max_cv", self.max_cv)?;
        positive("fresh_hours", self.fresh_hours)?;
        positive("stale_hours", self.stale_hours)?;
        if self.speed_floor >= self.speed_ceiling {
            return Err(ScoreError::BadScale(
                "speed_floor must be below speed_ceiling",
            ));
        }
        if self.latency_best_ms >= self.latency_worst_ms {
            return Err(ScoreError::BadScale(
                "latency_best_ms must be below latency_worst_ms",
            ));
        }
        if self.fresh_hours >= self.stale_hours {
            return Err(ScoreError::BadScale(
                "fresh_hours must be below stale_hours",
            ));
        }
        if !(0.0..=1.0).contains(&finite("neutral", self.neutral)?) {
            return Err(ScoreError::OutOfRange {
                field: "neutral",
                value: self.neutral,
                min: 0.0,
                max: 1.0,
            });
        }
        Ok(())
    }

    /// Stretches the scale to the batch: its fastest mirror scores 1 for throughput
    /// and its quickest connect scores 1 for latency. Invalid items are ignored.
    #[cfg(test)]
    pub fn fitted(&self, batch: &[Metrics]) -> Scales {
        let mut fitted = *self;
        let valid = || batch.iter().filter(|m| m.validate().is_ok());
        let fastest = valid().map(|m| m.throughput).fold(0.0, f64::max);
        if fastest > self.speed_floor {
            fitted.speed_ceiling = fastest;
        }
        let quickest = valid().map(|m| m.connect_ms).fold(f64::INFINITY, f64::min);
        if quickest.is_finite() && quickest > 0.0 && quickest < self.latency_worst_ms {
            fitted.latency_best_ms = quickest;
        }
        fitted
    }
}

/// Everything known about one verified mirror.
#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    pub id: String,
    /// Median speed in bytes per second.
    pub throughput: f64,
    pub connect_ms: f64,
    /// Speed of each retest round, bytes per second.
    pub rounds: Vec<f64>,
    pub db_age_hours: Option<f64>,
    /// Reliability from past runs, 0 to 1.
    pub history: Option<f64>,
}

impl Metrics {
    pub fn new(id: impl Into<String>, throughput: f64, connect_ms: f64) -> Self {
        Self {
            id: id.into(),
            throughput,
            connect_ms,
            rounds: Vec::new(),
            db_age_hours: None,
            history: None,
        }
    }

    #[cfg(test)]
    pub fn with_rounds(mut self, rounds: Vec<f64>) -> Self {
        self.rounds = rounds;
        self
    }

    #[cfg(test)]
    pub fn with_db_age_hours(mut self, hours: f64) -> Self {
        self.db_age_hours = Some(hours);
        self
    }

    pub fn with_history(mut self, reliability: f64) -> Self {
        self.history = Some(reliability);
        self
    }

    pub fn validate(&self) -> Result<(), ScoreError> {
        non_negative("throughput", self.throughput)?;
        non_negative("connect_ms", self.connect_ms)?;
        for &round in &self.rounds {
            non_negative("round speed", round)?;
        }
        if let Some(age) = self.db_age_hours {
            non_negative("db_age_hours", age)?;
        }
        if let Some(h) = self.history
            && !(0.0..=1.0).contains(&finite("history", h)?)
        {
            return Err(ScoreError::OutOfRange {
                field: "history",
                value: h,
                min: 0.0,
                max: 1.0,
            });
        }
        Ok(())
    }
}

impl From<&Sample> for Metrics {
    fn from(sample: &Sample) -> Self {
        Self::new(
            sample.mirror.url.as_str(),
            sample.speed,
            sample.connect.as_secs_f64() * 1000.0,
        )
    }
}
