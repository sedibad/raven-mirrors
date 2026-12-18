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

#[derive(Debug, PartialEq)]
enum Bar {
    Version(u64),
    NoAgreement,
    NoData,
}

/// Highest value that at least two mirrors agree on; a lone liar cannot set the bar.
/// A single answer is trusted (nothing disagrees with it). Several answers with no
/// pair in agreement prove nothing, so the caller must not filter on them.
fn bar(versions: &[u64]) -> Bar {
    let mut counts = std::collections::BTreeMap::<u64, usize>::new();
    for version in versions {
        *counts.entry(*version).or_default() += 1;
    }
    if let Some((version, _)) = counts.iter().rev().find(|(_, n)| **n >= 2) {
        return Bar::Version(*version);
    }
    match counts.len() {
        0 => Bar::NoData,
        1 => counts
            .keys()
            .next()
            .map_or(Bar::NoData, |v| Bar::Version(*v)),
        _ => Bar::NoAgreement,
    }
}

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
    let versions: Vec<u64> = results.iter().filter_map(|(.., v)| *v).collect();
    let newest = match bar(&versions) {
        Bar::Version(version) => {
            console.comment(format!("TAKING MIRRORS WITH LATEST VERSION: {version}"));
            Some(version)
        }
        Bar::NoAgreement => {
            console
                .comment("STATE FILES DISAGREE AND NO TWO MIRRORS MATCH, NOT FILTERING BY VERSION");
            return Ok(results.into_iter().map(|(_, m, _)| m).collect());
        }
        Bar::NoData => None,
    };
    Ok(results
        .into_iter()
        .filter(|(.., v)| newest.is_some() && *v == newest)
        .map(|(_, m, _)| m)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_agreeing_mirrors_beat_a_lone_liar() {
        assert_eq!(bar(&[5, 5, 99999]), Bar::Version(5));
    }

    #[test]
    fn a_lone_liar_cannot_win_when_nobody_agrees() {
        assert_eq!(bar(&[5, 7, 99999]), Bar::NoAgreement);
    }

    #[test]
    fn one_answer_is_trusted_and_none_is_no_data() {
        assert_eq!(bar(&[7]), Bar::Version(7));
        assert_eq!(bar(&[]), Bar::NoData);
    }
}
