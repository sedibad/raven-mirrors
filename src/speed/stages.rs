//! Three stages: probe every country, dig into the winners, retest the best one by one.
use super::probe::{Failure, Sample, probe};
use super::{cdn, select};
use crate::cli::Options;
use crate::console::Console;
use crate::mirror::Mirror;
use crate::profile::Profile;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

#[derive(Clone)]
struct Runner {
    client: reqwest::Client,
    options: Arc<Options>,
    console: Arc<Console>,
    /// Mirrors that failed to connect, for one more gentle try at the end.
    lost: Arc<std::sync::Mutex<Vec<Mirror>>>,
    /// How many probes ran and how many of them point at the network, not the mirror.
    tally: Arc<Tally>,
}

#[derive(Default)]
struct Tally {
    tried: AtomicUsize,
    trouble: AtomicUsize,
}

/// Fewer probes than this say nothing about the network.
const TALLY_MIN_PROBES: usize = 20;

/// True when enough probes failed to connect, broke or were too slow to measure,
/// which points at the connection (a VPN, a weak line) rather than at the mirrors.
fn network_looks_strained(tried: usize, trouble: usize) -> bool {
    tried >= TALLY_MIN_PROBES && trouble * 10 >= tried * 3
}

/// Which profile to suggest, if any, once the network looks strained.
fn suggested_profile(current: Profile) -> Option<&'static str> {
    match current {
        Profile::Normal | Profile::Fast => Some("--profile vpn OR --profile weak"),
        Profile::Vpn => Some("--profile weak"),
        Profile::Weak => None,
    }
}

/// Most mirrors given a second chance, so a dead network cannot stall the run.
const MAX_SECOND_CHANCE: usize = 24;

/// The mirrors worth another try: no duplicates, none that already have a result.
fn pick_second_chance(lost: Vec<Mirror>, have: &[Sample], cap: usize) -> Vec<Mirror> {
    let mut seen = HashSet::new();
    lost.into_iter()
        .filter(|m| !have.iter().any(|s| s.mirror.url == m.url))
        .filter(|m| seen.insert(m.url.clone()))
        .take(cap)
        .collect()
}

fn label(mirror: &Mirror) -> String {
    mirror
        .country
        .map(|c| format!("[{}] ", c.code))
        .unwrap_or_default()
}

pub fn human_speed(bytes: f64) -> String {
    if bytes >= 1e6 {
        format!("{:.1} MB/s", bytes / 1e6)
    } else {
        format!("{:.0} kB/s", bytes / 1e3)
    }
}

impl Runner {
    async fn one(&self, mirror: &Mirror) -> Result<Sample, Failure> {
        let result = probe(&self.client, mirror, &self.options).await;
        match &result {
            Ok(s) => self.console.probe(
                &label(mirror),
                Ok((s.speed, s.connect.as_millis())),
                mirror.url.as_str(),
            ),
            Err(e) => self.console.probe(
                &label(mirror),
                Err(&e.to_string()),
                mirror.test_url.as_str(),
            ),
        }
        self.console.tick();
        self.tally.tried.fetch_add(1, Ordering::Relaxed);
        if matches!(
            result,
            Err(Failure::Connect | Failure::Download | Failure::TooSmall)
        ) {
            self.tally.trouble.fetch_add(1, Ordering::Relaxed);
        }
        if matches!(result, Err(Failure::Connect))
            && let Ok(mut lost) = self.lost.lock()
        {
            lost.push(mirror.clone());
        }
        result
    }

    /// Many parallel probes can starve each other, since one fast mirror may fill the
    /// whole line. Mirrors that only failed to connect get one more try, two at a time.
    async fn second_chance(&self, have: &[Sample]) -> Vec<Sample> {
        let lost = self
            .lost
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default();
        let again = pick_second_chance(lost, have, MAX_SECOND_CHANCE);
        if again.is_empty() {
            return Vec::new();
        }
        self.console.comment(format!(
            "SECOND CHANCE: {} MIRRORS DID NOT CONNECT, TRYING AGAIN 2 AT A TIME",
            again.len()
        ));
        self.many(again, 2).await
    }

    /// Runs probes with bounded concurrency, returning results in input order.
    async fn many(&self, mirrors: Vec<Mirror>, concurrency: usize) -> Vec<Sample> {
        let slots = Arc::new(Semaphore::new(concurrency));
        let mut tasks = JoinSet::new();
        self.console.begin("testing mirrors", mirrors.len());
        for (index, mirror) in mirrors.into_iter().enumerate() {
            let (runner, slots) = (self.clone(), Arc::clone(&slots));
            tasks.spawn(async move {
                let _slot = slots.acquire().await.ok()?;
                Some((index, runner.one(&mirror).await.ok()?))
            });
        }
        let mut done: Vec<(usize, Sample)> = tasks.join_all().await.into_iter().flatten().collect();
        self.console.end();
        done.sort_by_key(|(index, _)| *index);
        done.into_iter().map(|(_, sample)| sample).collect()
    }
}

struct Sweep {
    samples: Vec<Sample>,
    blocked: HashSet<String>,
    online: bool,
}

/// Stage 1: one mirror per country, a second if the first fails or is a CDN edge.
async fn sweep(runner: &Runner, queues: &mut select::Queues) -> Sweep {
    let slots = Arc::new(Semaphore::new(runner.options.concurrency));
    let mut tasks = JoinSet::new();
    runner
        .console
        .begin("testing one mirror per country", queues.len());
    for queue in queues.values_mut() {
        let Some((first, fallback)) = select::take_probes(queue) else {
            continue;
        };
        let (runner, slots) = (runner.clone(), Arc::clone(&slots));
        tasks.spawn(async move {
            let mut out = Sweep {
                samples: Vec::new(),
                blocked: HashSet::new(),
                online: false,
            };
            let Ok(_slot) = slots.acquire().await else {
                return (out, fallback);
            };
            let mut unused = fallback;
            let mut current = Some(first);
            while let Some(mirror) = current.take() {
                match runner.one(&mirror).await {
                    Ok(sample) => {
                        out.online = true;
                        let edge = sample.cdn;
                        out.samples.push(sample);
                        if edge
                            && unused
                                .as_ref()
                                .is_some_and(|f| f.url.host_str() != mirror.url.host_str())
                        {
                            current = unused.take();
                        }
                    }
                    Err(failure) => {
                        out.online |= failure.got_response();
                        if matches!(failure, Failure::Status(s) if cdn::is_block(s)) {
                            out.blocked.extend(select::operator(&mirror));
                        }
                        current = unused.take();
                    }
                }
            }
            (out, unused)
        });
    }
    let mut total = Sweep {
        samples: Vec::new(),
        blocked: HashSet::new(),
        online: false,
    };
    let joined = tasks.join_all().await;
    runner.console.end();
    for (part, unused) in joined {
        // A fallback that was never needed goes back to the front of its queue.
        if let Some(mirror) = unused
            && let Some(queue) = mirror.country.and_then(|c| queues.get_mut(c.code))
        {
            queue.untested.push_front(mirror);
        }
        total.samples.extend(part.samples);
        total.blocked.extend(part.blocked);
        total.online |= part.online;
    }
    total
        .samples
        .sort_by_key(|s| s.mirror.country.map(|c| c.code));
    total
}

fn by_speed(samples: &mut [Sample]) {
    samples.sort_by(|a, b| b.speed.total_cmp(&a.speed));
}

/// Median of all rounds; a failed round counts as zero.
fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    let at = |i: usize| values.get(i).copied().unwrap_or(0.0);
    if values.len().is_multiple_of(2) && mid > 0 {
        f64::midpoint(at(mid - 1), at(mid))
    } else {
        at(mid)
    }
}

/// Stage 3: one at a time, several rounds. Retested mirrors rank above the rest,
/// because only their numbers were measured without competing downloads.
async fn retest(runner: &Runner, mut samples: Vec<Sample>) -> Vec<Sample> {
    let count = runner
        .options
        .top_mirrors_number_to_retest
        .min(samples.len());
    if count == 0 {
        return samples;
    }
    let mut others = samples.split_off(count);
    runner.console.comment(format!(
        "RE-TESTING TOP {count}, {} ROUNDS",
        runner.options.retest_rounds
    ));
    let mut speeds = vec![Vec::new(); count];
    for _ in 0..runner.options.retest_rounds {
        for (sample, seen) in samples.iter().zip(&mut speeds) {
            // Rounds are summarised by the median, so they are not logged one by one.
            let round = probe(&runner.client, &sample.mirror, &runner.options).await;
            seen.push(round.map_or(0.0, |s| s.speed));
        }
    }
    for (sample, seen) in samples.iter_mut().zip(speeds) {
        // A mirror that fails half of its rounds or more is flaky. One bad round out of
        // three is a hiccup: the median already ignores it.
        let failed = seen.iter().filter(|v| **v == 0.0).count();
        sample.speed = if failed * 2 >= seen.len() {
            runner.console.comment(format!(
                "DROPPED, FLAKY IN RETEST ({failed} OF {} ROUNDS FAILED): {}",
                seen.len(),
                sample.mirror.url
            ));
            0.0
        } else {
            median(seen)
        };
    }
    samples.retain(|s| s.speed > 0.0);
    by_speed(&mut samples);
    samples.append(&mut others);
    samples
}

pub async fn run(
    mirrors: Vec<Mirror>,
    client: reqwest::Client,
    options: Arc<Options>,
    console: Arc<Console>,
) -> Vec<Sample> {
    let o = Arc::clone(&options);
    let runner = Runner {
        client,
        options,
        console,
        lost: Arc::default(),
        tally: Arc::default(),
    };
    let labeled = mirrors.iter().filter(|m| m.country.is_some()).count();
    let (mut queues, unlabeled) = select::build(mirrors);
    let shared = select::shared_operators(&queues);
    let countries = queues.len();
    let wanted = o
        .top_mirrors_number_to_retest
        .max(o.max_mirrors_to_output.unwrap_or(0))
        .max(o.verify_top);

    if countries > 0 {
        runner
            .console
            .comment(format!("STAGE 1: PROBING {countries} COUNTRIES"));
    }
    let Sweep {
        mut samples,
        blocked,
        online,
    } = sweep(&runner, &mut queues).await;

    let seeds = select::top_countries(&samples, select::SEEDS_TOP_K);
    let origins = select::top_countries(&samples, select::NEIGHBOR_ORIGINS_TOP_K);
    let mut used = HashSet::new();
    let mut deeper = Vec::new();
    let per_seed = o
        .country_test_mirrors_per_country
        .max(wanted.div_ceil(seeds.len().max(1)));
    for code in &seeds {
        if let Some(queue) = queues.get_mut(code) {
            deeper.extend(select::take(queue, per_seed, &shared, &blocked, &mut used));
        }
    }
    let mut chosen: HashSet<&str> = seeds.iter().copied().collect();
    for origin in origins {
        let mut added = 0;
        for code in select::neighbors(origin, &queues) {
            if added >= o.country_neighbors_per_country {
                break;
            }
            if !chosen.insert(code) {
                continue;
            }
            if let Some(queue) = queues.get_mut(code) {
                let found = select::take(
                    queue,
                    o.country_test_mirrors_per_country,
                    &shared,
                    &blocked,
                    &mut used,
                );
                added += usize::from(!found.is_empty());
                deeper.extend(found);
            }
        }
    }
    if !deeper.is_empty() {
        runner.console.comment(format!(
            "STAGE 2: {} MORE MIRRORS NEAR THE WINNERS",
            deeper.len()
        ));
        samples.extend(runner.many(deeper, o.concurrency).await);
    }

    // Too few results: test the rest, unless the network looks completely dead.
    let dead = countries > select::SEEDS_TOP_K * 2 && samples.is_empty() && !online;
    if samples.len() < labeled.min(wanted.max(1)) && !dead {
        let rest: Vec<Mirror> = queues
            .values_mut()
            .flat_map(|q| q.untested.drain(..))
            .collect();
        if !rest.is_empty() {
            runner.console.comment(format!(
                "TOO FEW RESULTS, TESTING {} REMAINING MIRRORS",
                rest.len()
            ));
            samples.extend(runner.many(rest, o.concurrency).await);
        }
    }
    if !unlabeled.is_empty() {
        runner.console.comment("TESTING MIRRORS WITHOUT A COUNTRY");
        samples.extend(runner.many(unlabeled, o.concurrency_for_unlabeled).await);
    }
    let retried = runner.second_chance(&samples).await;
    samples.extend(retried);
    by_speed(&mut samples);
    let tried = runner.tally.tried.load(Ordering::Relaxed);
    let trouble = runner.tally.trouble.load(Ordering::Relaxed);
    if network_looks_strained(tried, trouble)
        && let Some(advice) = suggested_profile(o.profile)
    {
        runner.console.comment(format!(
            "{trouble} OF {tried} TESTS FAILED OR WERE TOO SLOW, THE NETWORK OR A VPN MAY BE THE CAUSE, TRY {advice}"
        ));
    }
    retest(&runner, samples).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strained_network_needs_enough_probes_and_enough_trouble() {
        assert!(!network_looks_strained(10, 10), "too few probes to tell");
        assert!(!network_looks_strained(100, 29));
        assert!(network_looks_strained(100, 30));
        assert!(network_looks_strained(20, 20));
    }

    #[test]
    fn advice_moves_towards_gentler_profiles_and_stops_at_weak() {
        assert!(suggested_profile(Profile::Normal).is_some_and(|a| a.contains("vpn")));
        assert_eq!(suggested_profile(Profile::Vpn), Some("--profile weak"));
        assert_eq!(suggested_profile(Profile::Weak), None);
    }

    #[test]
    fn second_chance_skips_duplicates_and_mirrors_that_have_a_result() {
        let mirror = |url: &str| {
            let base = crate::mirror::parse_base(url).unwrap();
            Mirror::new(base, "t", None, None).unwrap()
        };
        let have = vec![Sample {
            mirror: mirror("https://done.example/x/"),
            speed: 1.0,
            connect: std::time::Duration::ZERO,
            cdn: false,
        }];
        let lost = vec![
            mirror("https://a.example/x/"),
            mirror("https://done.example/x/"),
            mirror("https://a.example/x/"),
            mirror("https://b.example/x/"),
            mirror("https://c.example/x/"),
        ];
        let picked = pick_second_chance(lost, &have, 2);
        let hosts: Vec<_> = picked.iter().map(|m| m.url.host_str().unwrap()).collect();
        assert_eq!(hosts, ["a.example", "b.example"]);
    }

    #[test]
    fn median_counts_failures() {
        assert_eq!(median(vec![5.0, 0.0, 9.0]), 5.0);
        assert_eq!(median(vec![0.0, 0.0, 9.0]), 0.0);
        assert_eq!(median(vec![2.0, 4.0]), 3.0);
    }
}
