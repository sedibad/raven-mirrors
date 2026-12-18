//! Which mirrors to test next: operator spreading, winning countries and neighbours.
use super::probe::Sample;
use crate::country::{self, Country};
use crate::mirror::Mirror;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

pub const SEEDS_TOP_K: usize = 4;
pub const NEIGHBOR_ORIGINS_TOP_K: usize = 2;

pub struct Queue {
    pub country: &'static Country,
    pub total: usize,
    pub untested: VecDeque<Mirror>,
}

/// Ordered by country code, so runs are reproducible.
pub type Queues = BTreeMap<&'static str, Queue>;

/// `eu.mirrors.example.org` and `us.cdn.example.org` share an operator.
pub fn operator(mirror: &Mirror) -> Option<String> {
    let url::Host::Domain(domain) = mirror.test_url.host()? else {
        return None;
    };
    Some(crate::mirror::registrable_domain(domain))
}

/// Operators present in more than one country.
pub fn shared_operators(queues: &Queues) -> HashSet<String> {
    let mut countries: HashMap<String, usize> = HashMap::new();
    for queue in queues.values() {
        for name in queue
            .untested
            .iter()
            .filter_map(operator)
            .collect::<HashSet<_>>()
        {
            *countries.entry(name).or_default() += 1;
        }
    }
    countries
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(name, _)| name)
        .collect()
}

pub fn build(mirrors: Vec<Mirror>) -> (Queues, Vec<Mirror>) {
    let mut queues = Queues::new();
    let mut unlabeled = Vec::new();
    for mirror in mirrors {
        match mirror.country {
            Some(country) => {
                let queue = queues.entry(country.code).or_insert_with(|| Queue {
                    country,
                    total: 0,
                    untested: VecDeque::new(),
                });
                queue.total += 1;
                queue.untested.push_back(mirror);
            }
            None => unlabeled.push(mirror),
        }
    }
    // Local operators first: they reflect the country better than global ones.
    let shared = shared_operators(&queues);
    for queue in queues.values_mut() {
        queue
            .untested
            .make_contiguous()
            .sort_by_key(|m| operator(m).is_some_and(|o| shared.contains(&o)));
    }
    (queues, unlabeled)
}

/// Removes the first mirror and a fallback, preferring a different host.
pub fn take_probes(queue: &mut Queue) -> Option<(Mirror, Option<Mirror>)> {
    let first = queue.untested.pop_front()?;
    let host = |m: &Mirror| {
        (
            m.test_url.host_str().map(str::to_string),
            m.test_url.port_or_known_default(),
        )
    };
    let at = queue
        .untested
        .iter()
        .position(|m| host(m) != host(&first))
        .unwrap_or(0);
    let fallback = queue.untested.remove(at);
    Some((first, fallback))
}

/// Takes up to `count`, at most one per shared operator and none from blocked ones.
pub fn take(
    queue: &mut Queue,
    count: usize,
    shared: &HashSet<String>,
    blocked: &HashSet<String>,
    used: &mut HashSet<String>,
) -> Vec<Mirror> {
    let mut taken = Vec::new();
    let mut deferred = Vec::new();
    while taken.len() < count {
        let Some(mirror) = queue.untested.pop_front() else {
            break;
        };
        let name = operator(&mirror);
        if name.as_ref().is_some_and(|n| blocked.contains(n)) {
            deferred.push(mirror);
            continue;
        }
        match name.filter(|o| shared.contains(o)) {
            Some(name) if !used.insert(name.clone()) => deferred.push(mirror),
            _ => taken.push(mirror),
        }
    }
    for mirror in deferred.into_iter().rev() {
        queue.untested.push_front(mirror);
    }
    taken
}

/// Union of the fastest and the quickest-connecting countries. CDN results count
/// only when there is nothing else.
pub fn top_countries(samples: &[Sample], k: usize) -> Vec<&'static str> {
    let direct = samples.iter().any(|s| s.mirror.country.is_some() && !s.cdn);
    let pool: Vec<(&'static str, &Sample)> = samples
        .iter()
        .filter(|s| !(direct && s.cdn))
        .filter_map(|s| Some((s.mirror.country?.code, s)))
        .collect();
    let mut by_speed = pool.clone();
    by_speed.sort_by(|a, b| b.1.speed.total_cmp(&a.1.speed).then(a.0.cmp(b.0)));
    let mut by_connect = pool;
    by_connect.sort_by(|a, b| a.1.connect.cmp(&b.1.connect).then(a.0.cmp(b.0)));
    let mut out = Vec::new();
    for list in [by_speed, by_connect] {
        let mut seen = Vec::new();
        for (code, _) in list {
            if seen.len() >= k {
                break;
            }
            if !seen.contains(&code) {
                seen.push(code);
                if !out.contains(&code) {
                    out.push(code);
                }
            }
        }
    }
    out
}

/// Neighbours of `origin` that still have mirrors, closest and best stocked first.
pub fn neighbors(origin: &str, queues: &Queues) -> Vec<&'static str> {
    let Some(origin) = country::find(origin) else {
        return Vec::new();
    };
    let mut scored: Vec<(&'static str, f64)> = origin
        .links
        .iter()
        .filter_map(|&(code, distance)| {
            let queue = queues.get(country::find(code)?.code)?;
            (!queue.untested.is_empty() && distance > 0.0)
                .then(|| (queue.country.code, (queue.total as f64).ln_1p() / distance))
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    scored.into_iter().map(|(code, _)| code).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mirror::parse_base;

    fn mirror(url: &str, code: &str) -> Mirror {
        Mirror::new(parse_base(url).unwrap(), "f", None, country::find(code)).unwrap()
    }

    #[test]
    fn local_operators_first_and_shared_taken_once() {
        let (mut queues, unlabeled) = build(vec![
            mirror("https://de.m.global.test/a/", "DE"),
            mirror("https://local.de.test/a/", "DE"),
            mirror("https://nl.m.global.test/a/", "NL"),
        ]);
        assert!(unlabeled.is_empty());
        assert_eq!(
            queues["DE"].untested[0].url.host_str(),
            Some("local.de.test")
        );
        let shared = shared_operators(&queues);
        let (mut used, blocked) = (HashSet::new(), HashSet::new());
        let de = take(
            queues.get_mut("DE").unwrap(),
            5,
            &shared,
            &blocked,
            &mut used,
        );
        assert_eq!(de.len(), 2);
        assert!(
            take(
                queues.get_mut("NL").unwrap(),
                5,
                &shared,
                &blocked,
                &mut used
            )
            .is_empty()
        );
        assert_eq!(queues["NL"].untested.len(), 1);
    }
}
