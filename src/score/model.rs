//! Combines the normalised components into one score and ranks mirrors.
use super::input::{Component, Metrics, Scales, ScoreError, Weights};
use super::normalize;
use std::cmp::Ordering;

/// One component of a score.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub component: Component,
    /// Normalised value, 0 to 1.
    pub value: f64,
    /// Weight divided by the sum of all weights.
    pub share: f64,
    /// True when the signal was unknown and the neutral value stands in.
    pub neutral: bool,
    /// The raw input, as text.
    pub detail: String,
}

impl Part {
    pub fn contribution(&self) -> f64 {
        self.value * self.share
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    /// Weighted sum, 0 to 1.
    pub total: f64,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ranked {
    /// Position in the input slice.
    pub index: usize,
    pub id: String,
    pub score: Score,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rejected {
    pub index: usize,
    pub id: String,
    pub error: ScoreError,
}

#[derive(Debug, Default)]
pub struct Ranking {
    /// Best first.
    pub ranked: Vec<Ranked>,
    /// Inputs with NaN, infinite or otherwise invalid numbers.
    pub rejected: Vec<Rejected>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Model {
    weights: Weights,
    scales: Scales,
}

/// Totals closer than this count as a tie.
const TIE_RESOLUTION: f64 = 1e-9;

fn tie_key(total: f64) -> i64 {
    (total / TIE_RESOLUTION).round() as i64
}

impl Model {
    #[cfg(test)]
    pub fn new(weights: Weights, scales: Scales) -> Result<Self, ScoreError> {
        weights.validate()?;
        scales.validate()?;
        Ok(Self { weights, scales })
    }

    pub fn score(&self, m: &Metrics) -> Result<Score, ScoreError> {
        m.validate()?;
        let shares = self.weights.shares()?;
        let neutral = self.scales.neutral;
        let known = |value: Option<f64>| (value.unwrap_or(neutral), value.is_none());
        let rounds_text = |m: &Metrics| match normalize::coefficient_of_variation(&m.rounds) {
            Some(cv) => format!("cv {cv:.3} over {} rounds", m.rounds.len()),
            None => format!("{} rounds", m.rounds.len()),
        };
        let raw = Component::ALL.map(|c| match c {
            Component::Throughput => (
                normalize::throughput(m.throughput, &self.scales),
                false,
                crate::speed::stages::human_speed(m.throughput),
            ),
            Component::Latency => (
                normalize::latency(m.connect_ms, &self.scales),
                false,
                format!("{:.0} ms", m.connect_ms),
            ),
            Component::Stability => {
                let (value, unknown) = known(normalize::stability(&m.rounds, &self.scales));
                (value, unknown, rounds_text(m))
            }
            Component::Freshness => {
                let (value, unknown) = known(
                    m.db_age_hours
                        .map(|age| normalize::freshness(age, &self.scales)),
                );
                let text = m
                    .db_age_hours
                    .map_or_else(|| "unknown age".into(), |a| format!("{a:.1} h old"));
                (value, unknown, text)
            }
            Component::History => {
                let (value, unknown) = known(m.history);
                let text = m
                    .history
                    .map_or_else(|| "no history".into(), |h| format!("reliability {h:.3}"));
                (value, unknown, text)
            }
        });
        let parts: Vec<Part> = Component::ALL
            .iter()
            .zip(raw)
            .zip(shares)
            .map(|((&component, (value, neutral, detail)), share)| Part {
                component,
                value,
                share,
                neutral,
                detail,
            })
            .collect();
        let total = parts
            .iter()
            .map(Part::contribution)
            .sum::<f64>()
            .clamp(0.0, 1.0);
        Ok(Score { total, parts })
    }

    /// Scores every item and sorts best first. Ties fall back to higher
    /// throughput, lower connect time, then id and input order, so the
    /// result never depends on hash order or sort stability.
    pub fn rank(&self, items: &[Metrics]) -> Ranking {
        let mut out = Ranking::default();
        for (index, m) in items.iter().enumerate() {
            match self.score(m) {
                Ok(score) => out.ranked.push(Ranked {
                    index,
                    id: m.id.clone(),
                    score,
                }),
                Err(error) => out.rejected.push(Rejected {
                    index,
                    id: m.id.clone(),
                    error,
                }),
            }
        }
        out.ranked.sort_by(|a, b| {
            let (ma, mb) = (&items[a.index], &items[b.index]);
            tie_key(b.score.total)
                .cmp(&tie_key(a.score.total))
                .then_with(|| mb.throughput.total_cmp(&ma.throughput))
                .then_with(|| ma.connect_ms.total_cmp(&mb.connect_ms))
                .then_with(|| a.id.cmp(&b.id))
                .then_with(|| a.index.cmp(&b.index))
        });
        out
    }
}

impl Ranked {
    #[cfg(test)]
    pub fn cmp_total(&self, other: &Self) -> Ordering {
        tie_key(other.score.total).cmp(&tie_key(self.score.total))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        Model::default()
    }

    fn full(id: &str, speed: f64, ms: f64) -> Metrics {
        Metrics::new(id, speed, ms)
            .with_rounds(vec![speed, speed, speed])
            .with_db_age_hours(1.0)
            .with_history(1.0)
    }

    #[test]
    fn perfect_mirror_scores_one_and_dead_mirror_zero() {
        let m = model();
        let best = m.score(&full("a", 1e9, 1.0)).unwrap();
        assert!((best.total - 1.0).abs() < 1e-9);
        let worst = Metrics::new("b", 0.0, 1e6)
            .with_rounds(vec![0.0, 0.0])
            .with_db_age_hours(1e6)
            .with_history(0.0);
        assert_eq!(m.score(&worst).unwrap().total, 0.0);
    }

    #[test]
    fn shares_add_up_to_total() {
        let m = model();
        let s = m.score(&full("a", 5e6, 80.0)).unwrap();
        let by_parts: f64 = s.parts.iter().map(Part::contribution).sum();
        assert!((by_parts - s.total).abs() < 1e-12);
        let shares: f64 = s.parts.iter().map(|p| p.share).sum();
        assert!((shares - 1.0).abs() < 1e-12);
    }

    #[test]
    fn faster_never_ranks_lower_when_all_else_equal() {
        let m = model();
        let mut last = -1.0;
        for speed in [1e5, 3e5, 1e6, 4e6, 2e7, 9e7] {
            let t = m.score(&full("a", speed, 50.0)).unwrap().total;
            assert!(t > last);
            last = t;
        }
    }

    #[test]
    fn lower_latency_scores_higher() {
        let m = model();
        let slow = m.score(&full("a", 1e7, 900.0)).unwrap().total;
        let quick = m.score(&full("a", 1e7, 30.0)).unwrap().total;
        assert!(quick > slow);
    }

    #[test]
    fn unknown_signals_use_the_neutral_value() {
        let m = model();
        let s = m.score(&Metrics::new("a", 1e7, 50.0)).unwrap();
        let neutral: Vec<_> = s
            .parts
            .iter()
            .filter(|p| p.neutral)
            .map(|p| p.component)
            .collect();
        assert_eq!(
            neutral,
            [
                Component::Stability,
                Component::Freshness,
                Component::History
            ]
        );
        assert!(s.parts.iter().filter(|p| p.neutral).all(|p| p.value == 0.5));
    }

    #[test]
    fn zero_weight_ignores_a_component() {
        let weights = Weights {
            throughput: 1.0,
            latency: 0.0,
            stability: 0.0,
            freshness: 0.0,
            history: 0.0,
        };
        let m = Model::new(weights, Scales::default()).unwrap();
        let a = m.score(&full("a", 1e7, 10.0)).unwrap().total;
        let b = m.score(&full("a", 1e7, 1400.0)).unwrap().total;
        assert_eq!(a, b);
    }

    #[test]
    fn invalid_weights_are_refused() {
        let zero = Weights {
            throughput: 0.0,
            latency: 0.0,
            stability: 0.0,
            freshness: 0.0,
            history: 0.0,
        };
        assert_eq!(
            Model::new(zero, Scales::default()).unwrap_err(),
            ScoreError::NoWeight
        );
        let nan = Weights {
            latency: f64::NAN,
            ..Weights::default()
        };
        assert!(Model::new(nan, Scales::default()).is_err());
        let negative = Weights {
            history: -0.1,
            ..Weights::default()
        };
        assert!(matches!(
            Model::new(negative, Scales::default()),
            Err(ScoreError::Negative { .. })
        ));
        let huge = Weights {
            throughput: f64::MAX,
            latency: f64::MAX,
            ..Weights::default()
        };
        assert!(huge.validate().is_err());
    }

    #[test]
    fn non_finite_inputs_are_rejected() {
        let m = model();
        for bad in [
            Metrics::new("a", f64::NAN, 10.0),
            Metrics::new("a", f64::INFINITY, 10.0),
            Metrics::new("a", 1e6, f64::NEG_INFINITY),
            Metrics::new("a", 1e6, -1.0),
            Metrics::new("a", 1e6, 1.0).with_rounds(vec![1.0, f64::NAN]),
            Metrics::new("a", 1e6, 1.0).with_db_age_hours(f64::INFINITY),
            Metrics::new("a", 1e6, 1.0).with_db_age_hours(-3.0),
            Metrics::new("a", 1e6, 1.0).with_history(1.5),
            Metrics::new("a", 1e6, 1.0).with_history(f64::NAN),
        ] {
            assert!(m.score(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ranking_sorts_and_reports_rejects() {
        let items = vec![
            full("slow", 1e6, 50.0),
            Metrics::new("broken", f64::NAN, 1.0),
            full("fast", 5e7, 50.0),
        ];
        let r = model().rank(&items);
        let ids: Vec<_> = r.ranked.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["fast", "slow"]);
        assert_eq!(r.rejected.len(), 1);
        assert_eq!(r.rejected[0].index, 1);
        assert_eq!(r.ranked[0].index, 2);
    }

    #[test]
    fn ties_break_deterministically() {
        // Only latency counts, and both are below the best bound: equal totals.
        let weights = Weights {
            throughput: 0.0,
            latency: 1.0,
            stability: 0.0,
            freshness: 0.0,
            history: 0.0,
        };
        let m = Model::new(weights, Scales::default()).unwrap();
        let items = vec![
            Metrics::new("c", 1e6, 5.0),
            Metrics::new("b", 9e6, 5.0),
            Metrics::new("a", 1e6, 2.0),
            Metrics::new("d", 1e6, 5.0),
        ];
        let ids = |items: &[Metrics]| -> Vec<String> {
            m.rank(items).ranked.into_iter().map(|r| r.id).collect()
        };
        // Faster first, then quicker connect, then id.
        assert_eq!(ids(&items), ["b", "a", "c", "d"]);
        let mut reversed = items.clone();
        reversed.reverse();
        assert_eq!(ids(&reversed), ids(&items));
    }

    #[test]
    fn identical_ids_keep_input_order() {
        let items = vec![full("x", 1e6, 5.0), full("x", 1e6, 5.0)];
        let r = model().rank(&items);
        assert_eq!(r.ranked[0].index, 0);
        assert_eq!(r.ranked[0].cmp_total(&r.ranked[1]), Ordering::Equal);
    }

    #[test]
    fn fitted_scales_follow_the_batch() {
        let items = vec![full("a", 20e6, 40.0), full("b", 8e6, 25.0)];
        let fitted = Scales::default().fitted(&items);
        assert_eq!(fitted.speed_ceiling, 20e6);
        assert_eq!(fitted.latency_best_ms, 25.0);
        fitted.validate().unwrap();
        let m = Model::new(Weights::default(), fitted).unwrap();
        let top = m.score(&items[0]).unwrap().parts[0].value;
        assert!((top - 1.0).abs() < 1e-12);
        // Garbage in the batch does not move the scale.
        let junk = vec![Metrics::new("x", f64::INFINITY, 0.1)];
        assert_eq!(Scales::default().fitted(&junk), Scales::default());
    }

    #[test]
    fn bad_scales_are_refused() {
        let bad = [
            Scales {
                speed_floor: 10.0,
                speed_ceiling: 10.0,
                ..Scales::default()
            },
            Scales {
                latency_best_ms: 0.0,
                ..Scales::default()
            },
            Scales {
                fresh_hours: 100.0,
                ..Scales::default()
            },
            Scales {
                neutral: 1.5,
                ..Scales::default()
            },
            Scales {
                max_cv: f64::NAN,
                ..Scales::default()
            },
        ];
        for s in bad {
            assert!(Model::new(Weights::default(), s).is_err(), "{s:?}");
        }
    }
}
