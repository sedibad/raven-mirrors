//! Final ranking, history and report, applied after the speed tests and verification.
use crate::cli::{Options, RankBy};
use crate::history::Store;
use crate::report::{Counts, Format, Report, Row};
use crate::score::{Metrics, Model};
use crate::speed::probe::Sample;
use std::time::{Duration, SystemTime};

/// Orders samples by the scoring model. Returns each sample with its score.
/// Samples the model cannot score keep their speed order at the end.
pub fn rank(samples: Vec<Sample>, store: &Store, by: RankBy) -> Vec<(Sample, Option<f64>)> {
    if by == RankBy::Speed || samples.is_empty() {
        let mut samples = samples;
        // Fastest first. The sort is stable, so equal speeds keep their order.
        samples.sort_by(|a, b| b.speed.total_cmp(&a.speed));
        return samples.into_iter().map(|s| (s, None)).collect();
    }
    let metrics: Vec<Metrics> = samples
        .iter()
        .map(|s| {
            let id = s.mirror.url.as_str();
            let mut m = Metrics::new(id, s.speed, s.connect.as_secs_f64() * 1000.0);
            if let Some(r) = store.reliability(id) {
                m = m.with_history(r);
            }
            m
        })
        .collect();
    let ranking = Model::default().rank(&metrics);
    let mut slots: Vec<Option<Sample>> = samples.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(slots.len());
    for ranked in &ranking.ranked {
        if let Some(sample) = slots.get_mut(ranked.index).and_then(Option::take) {
            out.push((sample, Some(ranked.score.total)));
        }
    }
    out.extend(slots.into_iter().flatten().map(|s| (s, None)));
    out
}

/// Keeps the order but lets one operator fill at most `max` places, so a single
/// outage or bad sync cannot take out the whole list. Mirrors over the limit move
/// to the end, so a short list is still filled up.
pub fn diversify(ranked: Vec<(Sample, Option<f64>)>, max: usize) -> Vec<(Sample, Option<f64>)> {
    if max == 0 {
        return ranked;
    }
    let mut used: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let (mut kept, mut over) = (Vec::new(), Vec::new());
    for item in ranked {
        let count = crate::speed::select::operator(&item.0.mirror)
            .map(|name| {
                let n = used.entry(name).or_default();
                *n += 1;
                *n
            })
            .unwrap_or(0);
        if count > max {
            over.push(item);
        } else {
            kept.push(item);
        }
    }
    kept.extend(over);
    kept
}

/// Remembers who passed and who failed verification in this run.
pub fn record(store: &mut Store, passed: &[Sample], failed: &[Sample], now: SystemTime) {
    for sample in passed {
        store.record(sample.mirror.url.as_str(), true, Some(sample.speed), now);
    }
    for sample in failed {
        store.record(sample.mirror.url.as_str(), false, None, now);
    }
}

/// Samples in `tested` whose url is not in `kept`.
pub fn dropped(tested: &[Sample], kept: &[Sample]) -> Vec<Sample> {
    tested
        .iter()
        .filter(|t| !kept.iter().any(|k| k.mirror.url == t.mirror.url))
        .cloned()
        .collect()
}

pub struct Run<'a> {
    pub target: &'a str,
    pub started: SystemTime,
    pub duration: Duration,
    /// Listed by the sources, before any filter.
    pub loaded: usize,
    /// Left after the filters, the mirrors that were speed tested.
    pub filtered: usize,
    pub tested: usize,
    pub kept: &'a [(Sample, Option<f64>)],
    pub dropped: &'a [Sample],
    /// Tested, but never checked because enough other mirrors had passed.
    pub unchecked: &'a [Sample],
    pub ages: &'a std::collections::HashMap<String, u64>,
    pub output: usize,
}

pub fn build_report(run: &Run<'_>) -> Report {
    let mut rows = Vec::new();
    for (index, (sample, score)) in run.kept.iter().enumerate() {
        let age = run.ages.get(sample.mirror.url.as_str()).copied();
        let mut row = Row::from_sample(sample).verified(true, age);
        if let Some(score) = score {
            row = row.score(*score);
        }
        if index >= run.output {
            row = row.reject("beyond --max-mirrors-to-output");
        }
        rows.push(row);
    }
    for sample in run.dropped {
        rows.push(
            Row::from_sample(sample)
                .verified(false, run.ages.get(sample.mirror.url.as_str()).copied())
                .reject("failed a verification check"),
        );
    }
    for sample in run.unchecked {
        rows.push(Row::from_sample(sample).reject("not used, enough mirrors passed"));
    }
    Report::new(run.target, run.started, run.duration)
        .with_counts(Counts {
            loaded: run.loaded,
            filtered: run.filtered,
            tested: run.tested,
            verified: run.kept.len(),
            output: run.output.min(run.kept.len()),
        })
        .with_rows(rows)
}

/// Writes the report where the options say.
pub fn emit(report: &Report, o: &Options) -> Result<(), String> {
    let Some(name) = &o.report else {
        return Ok(());
    };
    let format = Format::parse(name).ok_or("unknown report format")?;
    let mut text = report.render(format).map_err(|e| e.to_string())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    match &o.report_file {
        Some(path) => crate::output::backup::save_with_backup(path, text.as_bytes())
            .map_err(|e| e.to_string()),
        None => {
            eprint!("{text}");
            Ok(())
        }
    }
}

/// Drops mirrors whose name resolves to a private, loopback or link-local address.
/// Such a mirror is a misconfiguration or DNS hijacking, and keeping it would make
/// pacman talk to the local network. A name that does not resolve here is kept: it
/// was just downloaded from, maybe through a proxy that does the lookup itself.
pub async fn drop_private(
    ranked: Vec<crate::speed::probe::Sample>,
    allow_private: bool,
    console: &crate::console::Console,
) -> (
    Vec<crate::speed::probe::Sample>,
    Vec<crate::speed::probe::Sample>,
) {
    use crate::net::dns::{self, Policy};
    let policy = Policy {
        allow_private,
        allow_loopback: allow_private,
    };
    let mut seen: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    let (mut kept, mut dropped) = (Vec::new(), Vec::new());
    for sample in ranked {
        let host = sample.mirror.url.host_str().unwrap_or_default().to_string();
        if !seen.contains_key(&host) {
            let verdict = match dns::resolve(&host, std::time::Duration::from_secs(3)).await {
                Ok(found) => found
                    .suspicious(&policy)
                    .first()
                    .map(|s| format!("{} ({})", s.address, s.class)),
                Err(_) => None,
            };
            seen.insert(host.clone(), verdict);
        }
        match seen.get(&host).cloned().flatten() {
            Some(why) => {
                console.comment(format!(
                    "REJECTED {}: name resolves to a non-public address {why}",
                    sample.mirror.url
                ));
                dropped.push(sample);
            }
            None => kept.push(sample),
        }
    }
    (kept, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(url: &str, speed: f64) -> Sample {
        let base = crate::mirror::parse_base(url).unwrap();
        Sample {
            mirror: crate::mirror::Mirror::new(base, "t", None, None).unwrap(),
            speed,
            connect: Duration::from_millis(10),
            cdn: false,
        }
    }

    #[test]
    fn one_operator_cannot_fill_the_list() {
        let ranked = vec![
            (sample("https://a.mirrors.cicku.me/x/", 9.0), None),
            (sample("https://b.mirrors.cicku.me/x/", 8.0), None),
            (sample("https://c.mirrors.cicku.me/x/", 7.0), None),
            (sample("https://other.example.org/x/", 1.0), None),
        ];
        let out = diversify(ranked.clone(), 2);
        let hosts: Vec<_> = out
            .iter()
            .map(|(s, _)| s.mirror.url.host_str().unwrap().to_string())
            .collect();
        assert_eq!(
            hosts,
            [
                "a.mirrors.cicku.me",
                "b.mirrors.cicku.me",
                "other.example.org",
                "c.mirrors.cicku.me"
            ]
        );
        assert_eq!(diversify(ranked.clone(), 0).len(), 4);
        assert_eq!(diversify(ranked, 2).len(), 4, "nothing is dropped");
    }

    #[test]
    fn nothing_to_rank_is_fine() {
        let store = Store::with_params(crate::history::Params::default());
        assert!(rank(Vec::new(), &store, RankBy::Score).is_empty());
    }
}
