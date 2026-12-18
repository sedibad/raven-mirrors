//! `history`: what the tool remembers about each mirror from earlier runs.
use crate::history::Store;
use std::fmt::Write;
use std::time::SystemTime;

fn speed(bps: Option<f64>) -> String {
    bps.map_or_else(|| "-".into(), crate::ui::human_speed)
}

/// A table of remembered mirrors, most reliable first.
pub fn render(store: &Store, limit: usize, now: SystemTime) -> String {
    let mut rows: Vec<_> = store
        .urls()
        .filter_map(|url| {
            let summary = store.summary(url)?;
            Some((url, store.reliability_at(url, now)?, summary))
        })
        .collect();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let mut out = String::new();
    let _ = writeln!(out, "{} mirrors remembered", store.len());
    if store.is_empty() {
        return out;
    }
    let _ = writeln!(
        out,
        "{:>6} {:>5} {:>5} {:>10}  URL",
        "RELIAB", "RUNS", "FAILS", "MEDIAN"
    );
    for (url, reliability, s) in rows.into_iter().take(limit) {
        let _ = writeln!(
            out,
            "{:>5.0}% {:>5} {:>5} {:>10}  {url}",
            reliability * 100.0,
            s.runs,
            s.failures,
            speed(s.median_speed)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Params;

    #[test]
    fn lists_the_most_reliable_first() {
        let mut store = Store::with_params(Params::default());
        let now = SystemTime::now();
        for _ in 0..3 {
            store.record("https://good.example/arch/", true, Some(5e6), now);
            store.record("https://bad.example/arch/", false, None, now);
        }
        let text = render(&store, 10, now);
        assert!(text.starts_with("2 mirrors remembered"), "{text}");
        let good = text.find("good.example").unwrap();
        let bad = text.find("bad.example").unwrap();
        assert!(good < bad, "{text}");
        assert!(render(&Store::with_params(Params::default()), 10, now).contains("0 mirrors"));
    }
}
