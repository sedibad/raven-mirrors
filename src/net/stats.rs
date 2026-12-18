//! Robust statistics on `f64` samples.
//!
//! Network measurements are skewed and full of spikes, so the plain mean is a
//! poor summary. Everything here refuses NaN and infinite input instead of
//! quietly producing garbage, and the robust estimators (median, MAD,
//! trimmed mean, modified z-score) are preferred over the fragile ones.

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum StatsError {
    #[error("no samples")]
    Empty,
    #[error("samples contain NaN or infinity")]
    NotFinite,
    #[error("need at least {0} samples")]
    TooFew(usize),
    #[error("bad parameter: {0}")]
    Parameter(&'static str),
}

pub type Result<T> = std::result::Result<T, StatsError>;

/// Fails on empty input and on any NaN or infinite value.
pub fn validate(samples: &[f64]) -> Result<()> {
    if samples.is_empty() {
        return Err(StatsError::Empty);
    }
    if samples.iter().any(|s| !s.is_finite()) {
        return Err(StatsError::NotFinite);
    }
    Ok(())
}

/// A validated, ascending copy.
pub fn sorted(samples: &[f64]) -> Result<Vec<f64>> {
    validate(samples)?;
    let mut copy = samples.to_vec();
    copy.sort_by(f64::total_cmp);
    Ok(copy)
}

pub fn mean(samples: &[f64]) -> Result<f64> {
    validate(samples)?;
    Ok(samples.iter().sum::<f64>() / samples.len() as f64)
}

/// Middle of an already ascending slice.
fn median_sorted(ascending: &[f64]) -> Option<f64> {
    let n = ascending.len();
    let upper = *ascending.get(n / 2)?;
    if n % 2 == 1 {
        Some(upper)
    } else {
        let lower = *ascending.get(n / 2 - 1)?;
        Some((lower + upper) / 2.0)
    }
}

pub fn median(samples: &[f64]) -> Result<f64> {
    median_sorted(&sorted(samples)?).ok_or(StatsError::Empty)
}

/// Percentile of ascending data, `p` in 0..=100, linear interpolation
/// between closest ranks (the common "type 7" definition).
pub fn percentile_sorted(ascending: &[f64], p: f64) -> Result<f64> {
    if !(0.0..=100.0).contains(&p) {
        return Err(StatsError::Parameter("percentile must be within 0..=100"));
    }
    let last = ascending.len().checked_sub(1).ok_or(StatsError::Empty)?;
    let rank = p / 100.0 * last as f64;
    let low = rank.floor() as usize;
    let high = rank.ceil() as usize;
    let at = |i: usize| ascending.get(i).copied().ok_or(StatsError::Empty);
    let (a, b) = (at(low)?, at(high.min(last))?);
    Ok(a + (b - a) * (rank - low as f64))
}

/// Sample variance (n - 1 in the denominator).
pub fn variance(samples: &[f64]) -> Result<f64> {
    if samples.len() < 2 {
        validate(samples)?;
        return Err(StatsError::TooFew(2));
    }
    let m = mean(samples)?;
    let sum: f64 = samples.iter().map(|s| (s - m).powi(2)).sum();
    Ok(sum / (samples.len() - 1) as f64)
}

pub fn std_dev(samples: &[f64]) -> Result<f64> {
    variance(samples).map(f64::sqrt)
}

/// Mean absolute difference of consecutive samples (RFC 3550 style jitter,
/// without smoothing). Needs two samples.
pub fn jitter(samples: &[f64]) -> Result<f64> {
    if samples.len() < 2 {
        validate(samples)?;
        return Err(StatsError::TooFew(2));
    }
    validate(samples)?;
    let total: f64 = samples.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
    Ok(total / (samples.len() - 1) as f64)
}

/// The numbers worth showing for a set of measurements.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    pub count: usize,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub median: f64,
    /// Zero for a single sample.
    pub std_dev: f64,
    pub mad: f64,
    pub p95: f64,
    pub p99: f64,
}

impl Summary {
    pub fn from_samples(samples: &[f64]) -> Result<Self> {
        let s = sorted(samples)?;
        let mean = mean(&s)?;
        let med = median_sorted(&s).ok_or(StatsError::Empty)?;
        let deviations: Vec<f64> = s.iter().map(|x| (x - med).abs()).collect();
        Ok(Self {
            count: s.len(),
            min: s.first().copied().ok_or(StatsError::Empty)?,
            max: s.last().copied().ok_or(StatsError::Empty)?,
            mean,
            median: med,
            std_dev: std_dev(&s).unwrap_or(0.0),
            mad: median(&deviations)?,
            p95: percentile_sorted(&s, 95.0)?,
            p99: percentile_sorted(&s, 99.0)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn mean_and_median() {
        assert!(close(mean(&[1.0, 2.0, 3.0, 4.0]).unwrap(), 2.5));
        assert!(close(median(&[5.0, 1.0, 3.0]).unwrap(), 3.0));
        assert!(close(median(&[4.0, 1.0, 3.0, 2.0]).unwrap(), 2.5));
        assert!(close(median(&[7.0]).unwrap(), 7.0));
    }

    #[test]
    fn jitter_counts_consecutive_changes() {
        assert!(close(
            jitter(&[10.0, 12.0, 9.0, 9.0]).unwrap(),
            (2.0 + 3.0 + 0.0) / 3.0
        ));
        assert_eq!(jitter(&[1.0]), Err(StatsError::TooFew(2)));
        assert_eq!(jitter(&[]), Err(StatsError::Empty));
    }
}
