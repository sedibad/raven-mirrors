//! Human units for speeds, durations and ages.

/// Decimal units, matching the progress comments of the speed stage.
pub fn human_speed(bytes_per_second: f64) -> String {
    if !bytes_per_second.is_finite() || bytes_per_second < 0.0 {
        return "-".into();
    }
    let b = bytes_per_second;
    if b >= 1e9 {
        format!("{:.2} GB/s", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB/s", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} kB/s", b / 1e3)
    } else {
        format!("{b:.0} B/s")
    }
}

pub fn human_duration(ms: u64) -> String {
    match ms {
        0..1000 => format!("{ms} ms"),
        1000..60_000 => format!("{:.1} s", ms as f64 / 1000.0),
        _ => {
            let s = ms / 1000;
            format!("{}m {:02}s", s / 60, s % 60)
        }
    }
}

/// Two most significant units of an age, such as `3d 4h`.
pub fn human_age(seconds: u64) -> String {
    let (d, h, m) = (
        seconds / 86_400,
        seconds % 86_400 / 3600,
        seconds % 3600 / 60,
    );
    match (d, h, m) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h {m:02}m"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds() {
        assert_eq!(human_speed(0.0), "0 B/s");
        assert_eq!(human_speed(999.0), "999 B/s");
        assert_eq!(human_speed(12_345.0), "12 kB/s");
        assert_eq!(human_speed(12_345_678.0), "12.3 MB/s");
        assert_eq!(human_speed(2.5e9), "2.50 GB/s");
        assert_eq!(human_speed(f64::NAN), "-");
        assert_eq!(human_speed(-1.0), "-");
        assert_eq!(human_speed(f64::INFINITY), "-");
    }

    #[test]
    fn durations() {
        assert_eq!(human_duration(0), "0 ms");
        assert_eq!(human_duration(999), "999 ms");
        assert_eq!(human_duration(1500), "1.5 s");
        assert_eq!(human_duration(61_000), "1m 01s");
        assert_eq!(human_duration(3_725_000), "62m 05s");
    }

    #[test]
    fn ages() {
        assert_eq!(human_age(5), "5s");
        assert_eq!(human_age(300), "5m");
        assert_eq!(human_age(3 * 3600 + 120), "3h 02m");
        assert_eq!(human_age(2 * 86_400 + 5 * 3600 + 7), "2d 5h");
    }
}
