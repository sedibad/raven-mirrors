//! In-memory history: entries per mirror, caps, decay and pruning.
use super::{paths, storage};
use crate::mirror;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DAY: f64 = 86_400.0;

/// One run's result for one mirror.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix time in seconds.
    pub at: u64,
    pub ok: bool,
    /// Bytes per second, present for successful tests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bps: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub max_entries_per_mirror: usize,
    pub max_mirrors: usize,
    /// Days after which an entry counts half as much.
    pub half_life_days: f64,
    /// Weight of the 50% prior, in entries; keeps one lucky run from scoring 1.0.
    pub prior_weight: f64,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            max_entries_per_mirror: 30,
            max_mirrors: 20_000,
            half_life_days: 14.0,
            prior_weight: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    pub runs: usize,
    pub failures: usize,
    pub median_speed: Option<f64>,
    pub last_seen: u64,
}

#[derive(Debug, Default)]
pub struct Store {
    pub(super) mirrors: BTreeMap<String, Vec<Entry>>,
    pub(super) params: Params,
    pub(super) path: Option<PathBuf>,
    pub(super) dirty: bool,
    /// Things worth telling the user, such as a corrupt file that was moved aside.
    pub notices: Vec<String>,
}

pub(super) fn unix(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Canonical key: a safe http(s) base URL with a trailing slash.
pub fn key(url: &str) -> Option<String> {
    mirror::parse_base(url).map(String::from)
}

impl Store {
    pub fn with_params(params: Params) -> Self {
        Self {
            params,
            ..Self::default()
        }
    }

    /// Reads the default history file. Never fails: a missing file gives an
    /// empty store and a damaged one is moved aside first.
    pub fn load() -> Self {
        Self::load_from(
            paths::default_path().as_deref(),
            crate::config::history_params(),
        )
    }

    pub fn load_from(path: Option<&Path>, params: Params) -> Self {
        storage::load(path, params)
    }

    pub fn len(&self) -> usize {
        self.mirrors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mirrors.is_empty()
    }

    #[cfg(test)]
    pub fn entries(&self, url: &str) -> &[Entry] {
        key(url)
            .and_then(|k| self.mirrors.get(&k))
            .map_or(&[], Vec::as_slice)
    }

    /// Every remembered mirror URL, in order.
    pub fn urls(&self) -> impl Iterator<Item = &str> {
        self.mirrors.keys().map(String::as_str)
    }

    /// Stores one result. Returns false, storing nothing, for an unusable URL or speed.
    pub fn record(&mut self, url: &str, ok: bool, speed: Option<f64>, at: SystemTime) -> bool {
        let Some(k) = key(url) else { return false };
        if speed.is_some_and(|s| !s.is_finite() || s < 0.0) {
            return false;
        }
        let at = unix(at);
        if !self.mirrors.contains_key(&k) && self.mirrors.len() >= self.params.max_mirrors.max(1) {
            self.evict_stalest();
        }
        let list = self.mirrors.entry(k).or_default();
        let pos = list.partition_point(|e| e.at <= at);
        list.insert(
            pos,
            Entry {
                at,
                ok,
                bps: speed.filter(|_| ok),
            },
        );
        let cap = self.params.max_entries_per_mirror.max(1);
        if list.len() > cap {
            list.drain(..list.len() - cap);
        }
        self.dirty = true;
        true
    }

    /// Drops the mirror that was seen longest ago.
    fn evict_stalest(&mut self) {
        let stalest = self
            .mirrors
            .iter()
            .min_by_key(|(k, v)| (v.last().map_or(0, |e| e.at), (*k).clone()))
            .map(|(k, _)| k.clone());
        if let Some(k) = stalest {
            self.mirrors.remove(&k);
        }
    }

    /// Decayed success rate in 0..=1 at `now`, or `None` for an unknown mirror.
    pub fn reliability_at(&self, url: &str, now: SystemTime) -> Option<f64> {
        let list = self.mirrors.get(&key(url)?)?;
        if list.is_empty() {
            return None;
        }
        let now = unix(now);
        let half_life = if self.params.half_life_days > 0.0 {
            self.params.half_life_days * DAY
        } else {
            DAY
        };
        let (mut good, mut total) = (0.0, 0.0);
        for e in list {
            let age = now.saturating_sub(e.at) as f64;
            let weight = 0.5f64.powf(age / half_life);
            total += weight;
            if e.ok {
                good += weight;
            }
        }
        let prior = self.params.prior_weight.max(0.0);
        let denominator = total + prior;
        (denominator > 0.0).then(|| ((good + 0.5 * prior) / denominator).clamp(0.0, 1.0))
    }

    pub fn reliability(&self, url: &str) -> Option<f64> {
        self.reliability_at(url, SystemTime::now())
    }

    pub fn summary(&self, url: &str) -> Option<Summary> {
        let list = self.mirrors.get(&key(url)?)?;
        let last_seen = list.last()?.at;
        let mut speeds: Vec<f64> = list.iter().filter_map(|e| e.bps).collect();
        speeds.sort_by(f64::total_cmp);
        let median_speed = match speeds.len() {
            0 => None,
            n if n % 2 == 1 => speeds.get(n / 2).copied(),
            n => speeds
                .get(n / 2 - 1)
                .zip(speeds.get(n / 2))
                .map(|(a, b)| (a + b) / 2.0),
        };
        Some(Summary {
            runs: list.len(),
            failures: list.iter().filter(|e| !e.ok).count(),
            median_speed,
            last_seen,
        })
    }

    /// Removes entries older than the cutoff and mirrors left without any.
    /// Returns the number of entries removed.
    pub fn prune(&mut self, older_than: SystemTime) -> usize {
        let cutoff = unix(older_than);
        let mut removed = 0;
        self.mirrors.retain(|_, list| {
            let before = list.len();
            list.retain(|e| e.at >= cutoff);
            removed += before - list.len();
            !list.is_empty()
        });
        if removed > 0 {
            self.dirty = true;
        }
        removed
    }

    /// Convenience for `prune`: forget everything older than `age`.
    pub fn prune_older_than_age(&mut self, age: Duration, now: SystemTime) -> usize {
        self.prune(now.checked_sub(age).unwrap_or(UNIX_EPOCH))
    }

    /// Writes the store atomically. Does nothing when nothing changed or no path is known.
    pub fn save(&mut self) -> std::io::Result<()> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        if !self.dirty {
            return Ok(());
        }
        storage::write(&path, &self.mirrors)?;
        self.dirty = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://mirror.example/arch";

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn keys_are_canonical() {
        assert_eq!(
            key("HTTPS://Mirror.Example/arch").unwrap(),
            "https://mirror.example/arch/"
        );
        assert!(key("ftp://x/").is_none());
        assert!(key("https://u:p@x/").is_none());
        assert!(key("junk").is_none());
    }

    #[test]
    fn record_rejects_bad_input() {
        let mut s = Store::default();
        assert!(!s.record("nope", true, None, at(1)));
        assert!(!s.record(URL, true, Some(f64::NAN), at(1)));
        assert!(!s.record(URL, true, Some(-1.0), at(1)));
        assert!(s.is_empty());
        assert!(s.record(URL, true, Some(5.0), at(1)));
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn failed_runs_keep_no_speed_and_order_is_by_time() {
        let mut s = Store::default();
        s.record(URL, false, Some(9.0), at(50));
        s.record(URL, true, Some(1.0), at(10));
        let e = s.entries("https://MIRROR.example/arch/");
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].at, e[1].at), (10, 50));
        assert_eq!(e[1].bps, None);
    }

    #[test]
    fn per_mirror_cap_keeps_the_newest() {
        let mut s = Store::with_params(Params {
            max_entries_per_mirror: 3,
            ..Params::default()
        });
        for t in 1..=10 {
            s.record(URL, true, None, at(t));
        }
        let times: Vec<u64> = s.entries(URL).iter().map(|e| e.at).collect();
        assert_eq!(times, [8, 9, 10]);
    }

    #[test]
    fn mirror_cap_evicts_the_stalest() {
        let mut s = Store::with_params(Params {
            max_mirrors: 2,
            ..Params::default()
        });
        s.record("https://a.example/", true, None, at(100));
        s.record("https://b.example/", true, None, at(50));
        s.record("https://c.example/", true, None, at(200));
        assert_eq!(s.len(), 2);
        assert!(s.entries("https://b.example/").is_empty());
        assert!(!s.entries("https://a.example/").is_empty());
    }

    #[test]
    fn reliability_is_bounded_and_ordered() {
        let mut s = Store::default();
        let now = at(1_000_000);
        assert_eq!(s.reliability_at(URL, now), None);
        for i in 0..10 {
            s.record(URL, true, Some(1.0), at(1_000_000 - i));
            s.record("https://bad.example/", false, None, at(1_000_000 - i));
        }
        let good = s.reliability_at(URL, now).unwrap();
        let bad = s.reliability_at("https://bad.example/", now).unwrap();
        assert!(good > 0.9 && good <= 1.0, "{good}");
        assert!((0.0..0.1).contains(&bad), "{bad}");
    }

    #[test]
    fn one_lucky_run_is_not_perfect() {
        let mut s = Store::default();
        s.record(URL, true, None, at(10));
        let r = s.reliability_at(URL, at(10)).unwrap();
        assert!((r - 0.75).abs() < 1e-12);
    }

    #[test]
    fn old_failures_fade() {
        let mut s = Store::default();
        let now = 100 * 86_400;
        // A failure long ago followed by recent successes.
        s.record(URL, false, None, at(0));
        for i in 0..3 {
            s.record(URL, true, None, at(now - i));
        }
        let recent = s.reliability_at(URL, at(now)).unwrap();
        let mut s2 = Store::default();
        for i in 0..3 {
            s2.record(URL, true, None, at(now - i));
        }
        s2.record(URL, false, None, at(now - 10));
        let fresh_failure = s2.reliability_at(URL, at(now)).unwrap();
        assert!(recent > fresh_failure);
        assert!(recent > 0.85);
    }

    #[test]
    fn future_entries_count_as_now() {
        let mut s = Store::default();
        s.record(URL, true, None, at(5_000));
        let r = s.reliability_at(URL, at(10)).unwrap();
        assert!((r - 0.75).abs() < 1e-12);
    }

    #[test]
    fn summary_has_median_speed() {
        let mut s = Store::default();
        for (t, v) in [(1, 10.0), (2, 30.0), (3, 20.0)] {
            s.record(URL, true, Some(v), at(t));
        }
        s.record(URL, false, None, at(4));
        let sum = s.summary(URL).unwrap();
        assert_eq!((sum.runs, sum.failures, sum.last_seen), (4, 1, 4));
        assert_eq!(sum.median_speed, Some(20.0));
        s.record(URL, true, Some(40.0), at(5));
        assert_eq!(s.summary(URL).unwrap().median_speed, Some(25.0));
        assert!(s.summary("https://none.example/").is_none());
    }

    #[test]
    fn prune_drops_old_entries_and_empty_mirrors() {
        let mut s = Store::default();
        s.record(URL, true, None, at(10));
        s.record(URL, true, None, at(100));
        s.record("https://old.example/", true, None, at(5));
        assert_eq!(s.prune(at(50)), 2);
        assert_eq!(s.len(), 1);
        assert_eq!(s.entries(URL).len(), 1);
        assert_eq!(s.prune(at(50)), 0);
        assert_eq!(
            s.prune_older_than_age(Duration::from_secs(1_000), at(500)),
            0
        );
        assert_eq!(s.prune_older_than_age(Duration::from_secs(10), at(500)), 1);
        assert!(s.is_empty());
    }
}
