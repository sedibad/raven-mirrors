//! Loads every source (URL or file), merging all that work.
use super::{cache, http, retry};
use crate::cli::Options;
use crate::console::Console;
use crate::error::{Error, Result};
use crate::mirror::Mirror;
use crate::profile::Profile;
use crate::targets::Plan;
use std::io::Read;
use std::time::Duration;

const LIMIT: usize = 16 << 20;

async fn read(
    source: &str,
    plan: &Plan,
    profile: Profile,
    client: &reqwest::Client,
    console: &Console,
) -> std::result::Result<String, String> {
    let bytes = if source.contains("://") {
        let (floor_ms, floor_attempts) = profile.list_fetch_floor();
        let timeout = Duration::from_millis(plan.common.fetch_mirrors_timeout.max(floor_ms));
        let attempts = plan.common.fetch_mirrors_attempts.max(floor_attempts);
        retry::get(client, source, LIMIT, timeout, attempts, console).await?
    } else {
        let mut bytes = Vec::new();
        let file = std::fs::File::open(source).map_err(|e| e.to_string())?;
        file.take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > LIMIT {
            return Err("file too large".into());
        }
        bytes
    };
    let text = String::from_utf8(bytes).map_err(|_| "not valid UTF-8".to_string())?;
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

pub async fn load(plan: &Plan, options: &Options, console: &Console) -> Result<Vec<Mirror>> {
    let client = http::client_for(options, true)?;
    let mut mirrors = Vec::new();
    let mut failures = Vec::new();
    for source in &plan.sources {
        let remote = source.contains("://") && !options.no_cache;
        let fresh = read(source, plan, options.profile, &client, console)
            .await
            .and_then(|text| (plan.parse)(&text).map(|found| (text, found)));
        match fresh {
            // A good list that the filters empty is a real answer; the cache must not replace it.
            Ok((_, found)) if found.is_empty() => {
                console.comment(format!("SOURCE {source}: no mirror passes the filters"));
            }
            Ok((text, found)) => {
                if remote {
                    cache::store(plan.name, source, &text);
                }
                console.comment(format!("SOURCE {source}: {} mirrors", found.len()));
                mirrors.extend(found);
            }
            Err(reason) => {
                let cached = remote.then(|| cache::load(plan.name, source)).flatten();
                match cached.and_then(|text| (plan.parse)(&text).ok()) {
                    Some(found) => {
                        console.comment(format!(
                            "SOURCE {source} failed ({reason}), using cached copy"
                        ));
                        mirrors.extend(found);
                    }
                    None => {
                        console.comment(format!("SOURCE {source} failed: {reason}"));
                        failures.push(format!("{source}: {reason}"));
                    }
                }
            }
        }
    }
    if mirrors.is_empty() && !failures.is_empty() {
        return Err(Error::Source(failures.join("; ")));
    }
    Ok(mirrors)
}
