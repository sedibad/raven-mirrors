//! EndeavourOS publishes a `state` file holding an update counter.
use crate::cli::Options;
use crate::console::Console;
use crate::error::Result;
use crate::fetch::http;
use crate::mirror::{Mirror, join};
use crate::targets::StateCheck;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

/// Keeps only mirrors on the newest update number seen.
pub async fn latest(
    mirrors: Vec<Mirror>,
    check: &StateCheck,
    o: &Options,
    console: &Console,
) -> Result<Vec<Mirror>> {
    let client = http::client(&o.protocols, true)?;
    let slots = Arc::new(Semaphore::new(check.concurrency));
    let timeout = Duration::from_millis(check.timeout_ms);
    let mut tasks = JoinSet::new();
    for (index, mirror) in mirrors.into_iter().enumerate() {
        let (client, slots) = (client.clone(), Arc::clone(&slots));
        tasks.spawn(async move {
            let _slot = slots.acquire().await.ok();
            let version = async {
                let url = join(&mirror.url, "state")?;
                let response = client.get(url).timeout(timeout).send().await.ok()?;
                if !response.status().is_success() {
                    return None;
                }
                let body = http::read_limited(response, 4096).await.ok()?;
                let text = String::from_utf8(body).ok()?;
                text.trim_start_matches('\u{feff}')
                    .lines()
                    .next()?
                    .trim()
                    .parse::<u64>()
                    .ok()
            }
            .await;
            (index, mirror, version)
        });
    }
    let mut results = tasks.join_all().await;
    results.sort_by_key(|(index, ..)| *index);
    // Highest value that at least two mirrors agree on; a lone liar cannot set the bar.
    let mut counts = std::collections::BTreeMap::<u64, usize>::new();
    for version in results.iter().filter_map(|(.., v)| *v) {
        *counts.entry(version).or_default() += 1;
    }
    let newest = counts
        .iter()
        .rev()
        .find(|(_, n)| **n >= 2)
        .map(|(v, _)| *v)
        .or_else(|| counts.keys().next_back().copied());
    if let Some(version) = newest {
        console.comment(format!("TAKING MIRRORS WITH LATEST VERSION: {version}"));
    }
    Ok(results
        .into_iter()
        .filter(|(.., v)| newest.is_some() && *v == newest)
        .map(|(_, m, _)| m)
        .collect())
}
