//! Maps raw signals onto the unit interval. Every function is monotonic.
use super::input::Scales;

fn unit(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

/// Position of `value` between `lo` and `hi` on a log axis, clamped to 0..=1.
fn log_position(value: f64, lo: f64, hi: f64) -> f64 {
    if value <= 0.0 {
        return 0.0;
    }
    unit((value.ln() - lo.ln()) / (hi.ln() - lo.ln()))
}

pub fn throughput(bytes_per_second: f64, s: &Scales) -> f64 {
    log_position(bytes_per_second, s.speed_floor, s.speed_ceiling)
}

pub fn latency(connect_ms: f64, s: &Scales) -> f64 {
    1.0 - log_position(connect_ms, s.latency_best_ms, s.latency_worst_ms)
}

/// Population standard deviation over mean. `None` below two values or without a positive mean.
pub fn coefficient_of_variation(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    if mean <= 0.0 {
        return None;
    }
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
    Some(variance.sqrt() / mean)
}

/// `None` when fewer than two rounds were measured.
pub fn stability(rounds: &[f64], s: &Scales) -> Option<f64> {
    if rounds.len() < 2 {
        return None;
    }
    Some(match coefficient_of_variation(rounds) {
        Some(cv) => unit(1.0 - cv / s.max_cv),
        None => 0.0,
    })
}

pub fn freshness(age_hours: f64, s: &Scales) -> f64 {
    unit(1.0 - (age_hours - s.fresh_hours) / (s.stale_hours - s.fresh_hours))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> Scales {
        Scales::default()
    }

    #[test]
    fn throughput_is_log_scaled_and_clamped() {
        let s = s();
        assert_eq!(throughput(0.0, &s), 0.0);
        assert_eq!(throughput(s.speed_floor, &s), 0.0);
        assert!((throughput(s.speed_ceiling, &s) - 1.0).abs() < 1e-12);
        assert_eq!(throughput(1e12, &s), 1.0);
        // The geometric mean of floor and ceiling sits in the middle.
        let mid = (s.speed_floor * s.speed_ceiling).sqrt();
        assert!((throughput(mid, &s) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn throughput_never_decreases() {
        let s = s();
        let mut last = -1.0;
        for exp in 0..120 {
            let v = 10f64.powf(f64::from(exp) / 10.0);
            let t = throughput(v, &s);
            assert!(t >= last);
            last = t;
        }
    }

    #[test]
    fn latency_never_increases() {
        let s = s();
        assert_eq!(latency(0.0, &s), 1.0);
        assert_eq!(latency(s.latency_best_ms, &s), 1.0);
        assert_eq!(latency(s.latency_worst_ms, &s), 0.0);
        assert_eq!(latency(1e9, &s), 0.0);
        let mut last = 2.0;
        for ms in (0..3000).step_by(7) {
            let l = latency(f64::from(ms), &s);
            assert!(l <= last);
            last = l;
        }
    }

    #[test]
    fn cv_of_known_values() {
        assert_eq!(coefficient_of_variation(&[5.0]), None);
        assert_eq!(coefficient_of_variation(&[0.0, 0.0]), None);
        assert_eq!(coefficient_of_variation(&[4.0, 4.0, 4.0]), Some(0.0));
        let cv = coefficient_of_variation(&[2.0, 6.0]).unwrap();
        assert!((cv - 0.5).abs() < 1e-12);
    }

    #[test]
    fn stability_falls_as_spread_grows() {
        let s = s();
        assert_eq!(stability(&[1.0], &s), None);
        assert_eq!(stability(&[], &s), None);
        assert_eq!(stability(&[7.0, 7.0, 7.0], &s), Some(1.0));
        let calm = stability(&[10.0, 11.0, 10.5], &s).unwrap();
        let wild = stability(&[2.0, 20.0, 9.0], &s).unwrap();
        assert!(calm > wild);
        assert_eq!(stability(&[0.0, 0.0], &s), Some(0.0));
        assert_eq!(stability(&[1.0, 100.0], &s), Some(0.0));
    }

    #[test]
    fn freshness_is_linear_between_bounds() {
        let s = s();
        assert_eq!(freshness(0.0, &s), 1.0);
        assert_eq!(freshness(s.fresh_hours, &s), 1.0);
        assert_eq!(freshness(s.stale_hours, &s), 0.0);
        assert_eq!(freshness(1e6, &s), 0.0);
        let mid = (s.fresh_hours + s.stale_hours) / 2.0;
        assert!((freshness(mid, &s) - 0.5).abs() < 1e-12);
    }
}
