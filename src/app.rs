//! The pipeline: load, filter, speed test, verify, save.
use crate::cli::{Cli, Options};
use crate::console::Console;
use crate::error::{Error, Result};
use crate::fetch::{http, source};
use crate::mirror::Mirror;
use crate::output::backup;
use crate::speed::stages;
use crate::targets::{Command, Plan};
use crate::ui::ResultRow;
use crate::{extras, filter, verify};
use std::io::Read;
use std::sync::Arc;

fn from_stdin(plan: &Plan) -> Result<Vec<Mirror>> {
    const LIMIT: u64 = 16 << 20;
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::Source("stdin input too large".into()));
    }
    let text = String::from_utf8(bytes).map_err(|_| Error::Source("stdin is not UTF-8".into()))?;
    (plan.parse)(&text).map_err(Error::Source)
}

/// The usable mirrors, and how many the sources listed before any filter.
async fn gather(plan: &Plan, o: &Options, console: &Console) -> Result<(Vec<Mirror>, usize)> {
    let mut mirrors = if plan.sources.is_empty() {
        from_stdin(plan)?
    } else {
        source::load(plan, o, console).await?
    };
    let listed = mirrors.len();
    console.comment(format!("LOADED: {listed}"));
    filter::protocol::apply(&mut mirrors, o);
    // Country before dedup, so an excluded duplicate cannot hide an allowed one.
    filter::country::apply(&mut mirrors, o);
    filter::dedup::apply(&mut mirrors);
    if let Some(check) = &plan.state {
        mirrors = verify::state::latest(mirrors, check, o, console).await?;
    }
    console.comment(format!("AFTER FILTERING: {}", mirrors.len()));
    if mirrors.is_empty() {
        return Err(Error::NoMirrors);
    }
    Ok((mirrors, listed))
}

pub async fn run(cli: Cli) -> Result<()> {
    if let Some(done) = crate::tools::run::run(&cli.target) {
        return done;
    }
    if let Command::Probe { url } = &cli.target {
        crate::net::family::choose(cli.options.ip_family);
        return crate::tools::probe::run(url).await;
    }
    let o = Arc::new(cli.options);
    o.check().map_err(Error::Source)?;
    crate::net::family::choose(o.ip_family);
    if rustix::process::geteuid().is_root() && !o.allow_root {
        return Err(Error::Root);
    }
    let Some(plan) = cli.target.plan() else {
        if let Command::Rollback { file } = &cli.target {
            backup::rollback(file)?;
        }
        return Ok(());
    };
    let console = Arc::new(
        Console::new(
            &plan.common.comment_prefix,
            !o.disable_comments,
            !o.disable_comments_in_file,
        )
        .with_color(o.color),
    );
    console.comment(format!(
        "raven-mirrors {} {}",
        env!("CARGO_PKG_VERSION"),
        plan.name
    ));
    let started = std::time::SystemTime::now();
    let (mirrors, loaded) = gather(&plan, &o, &console).await?;
    let filtered = mirrors.len();
    let client = http::client_for(&o, false)?;
    let ranked = stages::run(
        mirrors.clone(),
        client,
        Arc::clone(&o),
        Arc::clone(&console),
    )
    .await;
    let limit = o.max_mirrors_to_output.unwrap_or(usize::MAX);

    if ranked.is_empty() {
        if o.allow_untested_fallback {
            // Opt-in only: shown on request, never saved, exit code stays non-zero.
            eprintln!("raven-mirrors: WARNING speed tests failed, the list below is UNTESTED");
            for mirror in mirrors.iter().take(limit) {
                println!("{}", (plan.format)(&mirror.url));
            }
        }
        return Err(Error::TestsFailed);
    }
    let tested = ranked.clone();
    // Spread over operators before verifying, so the places that get checked and kept
    // are not all taken by one operator.
    let mut ranked: Vec<_> = extras::diversify(
        ranked.into_iter().map(|s| (s, None)).collect(),
        o.max_per_operator,
    )
    .into_iter()
    .map(|(s, _)| s)
    .collect();
    let mut rejected: Vec<_> = Vec::new();
    let mut ages = std::collections::HashMap::new();
    if !o.no_verify {
        if ranked.iter().all(|s| s.mirror.verify_url.is_none()) {
            console.comment("NO PACKAGE DATABASE FOR THIS TARGET, VERIFICATION SKIPPED");
        } else {
            let checked = verify::freshness::filter(ranked, &plan, &o, &console).await?;
            ranked = checked.good;
            rejected = checked.rejected;
            ages = checked.ages;
        }
    }
    if plan.name != "stdin" {
        let (kept, bad) = extras::drop_private(ranked, o.allow_private_addresses, &console).await;
        ranked = kept;
        rejected.extend(bad);
    }
    if ranked.is_empty() {
        return Err(Error::NothingVerified);
    }
    let mut store = if o.no_history {
        None
    } else {
        Some(crate::history::Store::load())
    };
    let empty = crate::history::Store::with_params(crate::history::Params::default());
    let scored = extras::rank(ranked, store.as_ref().unwrap_or(&empty), o.rank_by);
    let scored = extras::diversify(scored, o.max_per_operator);
    let ranked: Vec<_> = scored.iter().map(|(s, _)| s.clone()).collect();
    let failed = rejected;
    let unchecked = extras::dropped(&extras::dropped(&tested, &ranked), &failed);
    if let Some(store) = &mut store {
        let now = std::time::SystemTime::now();
        extras::record(store, &ranked, &failed, now);
        store.prune_older_than_age(std::time::Duration::from_secs(90 * 86_400), now);
        // History is a convenience; failing to write it must not fail the run.
        if let Err(e) = store.save() {
            console.comment(format!("HISTORY NOT SAVED: {e}"));
        }
    }
    console.comment("RESULTS");
    let rows: Vec<ResultRow> = scored
        .iter()
        .take(limit)
        .map(|(s, score)| ResultRow {
            speed: s.speed,
            connect_ms: s.connect.as_millis(),
            country: s.mirror.country.map(|c| c.code.to_string()),
            score: *score,
            url: s.mirror.url.to_string(),
        })
        .collect();
    console.results(&rows);
    if !o.disable_comments {
        console.comment("MIRRORLIST");
    }
    for sample in ranked.iter().take(limit) {
        console.mirror((plan.format)(&sample.mirror.url));
    }
    if let Some(file) = &o.save {
        backup::save_with_backup(file, console.file_contents().as_bytes())?;
    }
    let report = extras::build_report(&extras::Run {
        target: plan.name,
        started,
        duration: started.elapsed().unwrap_or_default(),
        loaded,
        filtered,
        tested: tested.len(),
        kept: &scored,
        dropped: &failed,
        unchecked: &unchecked,
        ages: &ages,
        output: limit.min(scored.len()),
    });
    extras::emit(&report, &o).map_err(Error::Source)?;
    Ok(())
}
