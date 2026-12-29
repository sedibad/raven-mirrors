//! Drops mirrors whose database is broken, incomplete or stale.
use super::database::{self, Info};
use super::signature::{Gpgv, Outcome, Verifier};
use super::versions::{self, Package};
use crate::cli::{Options, Protocol, SignatureMode};
use crate::console::Console;
use crate::error::{Error, Result};
use crate::fetch::{http, retry};
use crate::mirror::{join, parse_base};
use crate::speed::probe::Sample;
use crate::targets::Plan;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::task::JoinSet;

const LIMIT: usize = 64 << 20;
const SIG_LIMIT: usize = 16 << 10;
const BATCH: usize = 4;
/// Without a trusted reference, mirrors can only vouch for each other, so two must agree.
const MIN_WITHOUT_REFERENCE: usize = 2;

/// What every database check needs besides the data itself.
struct Ctx {
    verifier: Option<Box<dyn Verifier>>,
    mode: SignatureMode,
    /// The trusted reference's packages, for the version comparison.
    reference: Option<Vec<Package>>,
    /// Share of reference packages that may be missing or older, 0 to 1. Zero is off.
    max_package_lag: f64,
    /// Total time allowed to download one database; longer on a slow network.
    deadline: Duration,
}

/// A database that passed every check, with what the signature said.
struct Checked {
    info: Info,
    signature: Option<Outcome>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `core.db` becomes `core.db.sig`.
fn sig_url(url: &str) -> Option<String> {
    let mut parsed = reqwest::Url::parse(url).ok()?;
    let path = format!("{}.sig", parsed.path());
    parsed.set_path(&path);
    Some(parsed.into())
}

async fn download(
    client: &reqwest::Client,
    url: &str,
    deadline: Duration,
    console: &Console,
) -> std::result::Result<Vec<u8>, String> {
    retry::get(client, url, LIMIT, deadline, 2, console).await
}

/// Downloads one mirror's database and runs all checks on it.
async fn check(
    client: &reqwest::Client,
    url: &str,
    ctx: Arc<Ctx>,
) -> std::result::Result<Checked, String> {
    let quiet = Console::new("", false, false);
    let data = download(client, url, ctx.deadline, &quiet).await?;
    let sig = match (&ctx.verifier, sig_url(url)) {
        (Some(_), Some(sig)) => {
            retry::get(client, &sig, SIG_LIMIT, Duration::from_secs(10), 1, &quiet)
                .await
                .ok()
        }
        _ => None,
    };
    tokio::task::spawn_blocking(move || {
        let info = database::inspect(&data, now())?;
        let signature = ctx
            .verifier
            .as_ref()
            .map(|v| v.verify(&data, sig.as_deref()));
        match (&signature, ctx.mode) {
            (Some(Outcome::Invalid), _) => return Err("BAD SIGNATURE on the database".into()),
            (Some(other), SignatureMode::Require) if !other.is_valid() => {
                return Err(format!("signature required, but: {}", other.describe()));
            }
            _ => {}
        }
        // A database whose package list cannot be read is not judged on versions.
        if let (Some(reference), true, Ok(mirror)) = (
            &ctx.reference,
            ctx.max_package_lag > 0.0,
            versions::read_database(&data),
        ) {
            let ratio = versions::diff(reference, &mirror).lag_ratio();
            if ratio > ctx.max_package_lag {
                return Err(format!(
                    "{:.0}% of the reference packages are missing or older, {:.0}% allowed",
                    ratio * 100.0,
                    ctx.max_package_lag * 100.0
                ));
            }
        }
        Ok(Checked { info, signature })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The official server's database, if one can be read. Always over https.
async fn reference(
    plan: &Plan,
    o: &Options,
    console: &Console,
) -> Option<(Info, Option<Vec<Package>>)> {
    let path = plan.paths.verify.as_deref()?;
    let client = http::client_with(&[Protocol::Https], true, http::waits(o)).ok()?;
    let bases = o
        .reference
        .clone()
        .map_or_else(|| plan.references.clone(), |r| vec![r]);
    for base in bases {
        let Some(url) = parse_base(&base).and_then(|b| join(&b, path)) else {
            continue;
        };
        let loaded =
            match download(&client, url.as_str(), o.profile.verify_timeout(), console).await {
                Ok(data) => tokio::task::spawn_blocking(move || {
                    database::inspect(&data, now())
                        .map(|info| (info, versions::read_database(&data).ok()))
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r),
                Err(e) => Err(e),
            };
        match loaded {
            Ok((info, packages)) => {
                console.comment(format!("REFERENCE {url}: {} packages", info.packages));
                return Some((info, packages));
            }
            Err(e) => console.comment(format!("REFERENCE {url} failed: {e}")),
        }
    }
    None
}

/// Acceptable if not much older or smaller than the baseline.
pub fn is_fresh(info: Info, best: Info, max_lag_hours: u64) -> bool {
    problem(info, best, max_lag_hours).is_none()
}

/// Why a database fails the check, in words the user can judge.
pub fn problem(info: Info, best: Info, max_lag_hours: u64) -> Option<String> {
    let behind = best.newest.saturating_sub(info.newest);
    if behind > max_lag_hours.saturating_mul(3600) {
        return Some(format!(
            "{} behind the newest database, {max_lag_hours} h allowed",
            crate::report::human_age(behind)
        ));
    }
    let floor = best.packages - best.packages / 10;
    if info.packages < floor {
        return Some(format!(
            "{} packages, at least {floor} expected (reference has {})",
            info.packages, best.packages
        ));
    }
    None
}

/// The middle value of what the mirrors report. A few liars cannot move it.
fn median(infos: &[Info]) -> Option<Info> {
    let mut packages: Vec<usize> = infos.iter().map(|i| i.packages).collect();
    let mut newest: Vec<u64> = infos.iter().map(|i| i.newest).collect();
    packages.sort_unstable();
    newest.sort_unstable();
    let mid = infos.len() / 2;
    Some(Info {
        packages: *packages.get(mid)?,
        newest: *newest.get(mid)?,
    })
}

fn passing(found: &[(Sample, Info)], trusted: Option<Info>, lag: u64) -> Vec<&(Sample, Info)> {
    let infos: Vec<Info> = found.iter().map(|(_, i)| *i).collect();
    let Some(best) = trusted.or_else(|| median(&infos)) else {
        return Vec::new();
    };
    found
        .iter()
        .filter(|(_, i)| is_fresh(*i, best, lag))
        .collect()
}

/// Outcome of the database checks. Mirrors never checked are in neither list.
pub struct Verified {
    pub good: Vec<Sample>,
    pub rejected: Vec<Sample>,
    /// Age of each checked mirror's newest package, seconds, by mirror url.
    pub ages: std::collections::HashMap<String, u64>,
}

/// `ranked` is fastest first. Verifies until enough mirrors have passed.
pub async fn filter(
    ranked: Vec<Sample>,
    plan: &Plan,
    o: &Options,
    console: &Console,
) -> Result<Verified> {
    let client = http::client_for(o, true)?;
    let (trusted, reference_packages) = match reference(plan, o, console).await {
        Some((info, packages)) => (Some(info), packages),
        None => (None, None),
    };
    let verifier: Option<Box<dyn Verifier>> = match o.signatures {
        SignatureMode::Off => None,
        mode => match Gpgv::locate(o.keyring.as_deref()) {
            Ok(gpgv) => Some(Box::new(gpgv)),
            Err(e) if mode == SignatureMode::Require => {
                return Err(Error::Source(format!("--signatures require: {e}")));
            }
            Err(e) => {
                console.comment(format!("SIGNATURES NOT CHECKED: {e}"));
                None
            }
        },
    };
    let ctx = Arc::new(Ctx {
        verifier,
        mode: o.signatures,
        reference: reference_packages,
        max_package_lag: f64::from(o.max_package_lag) / 100.0,
        deadline: o.profile.verify_timeout(),
    });
    if trusted.is_none() {
        if o.strict_reference {
            return Err(Error::Source("no trusted reference database".into()));
        }
        console.comment("NO TRUSTED REFERENCE, MIRRORS ARE COMPARED WITH EACH OTHER");
    }
    let wanted = match o.verify_top {
        0 => usize::MAX,
        n => n.max(o.max_mirrors_to_output.unwrap_or(0)),
    };
    let mut found: Vec<(Sample, Info)> = Vec::new();
    let mut signatures: Vec<Outcome> = Vec::new();
    let mut rejected: Vec<Sample> = Vec::new();
    let mut queue = ranked.into_iter().peekable();
    while queue.peek().is_some() && passing(&found, trusted, o.max_db_lag).len() < wanted {
        let mut tasks = JoinSet::new();
        for (index, sample) in queue.by_ref().take(BATCH).enumerate() {
            let client = client.clone();
            let ctx = Arc::clone(&ctx);
            let url = sample.mirror.verify_url.as_ref().map(ToString::to_string);
            tasks.spawn(async move {
                let result = match &url {
                    Some(url) => check(&client, url, ctx).await,
                    None => Err("no database to check".into()),
                };
                (index, sample, result)
            });
        }
        let mut batch = tasks.join_all().await;
        batch.sort_by_key(|(index, ..)| *index);
        for (_, sample, result) in batch {
            match result {
                Ok(checked) => {
                    signatures.extend(checked.signature);
                    found.push((sample, checked.info));
                }
                Err(e) => {
                    console.comment(format!("REJECTED {}: {e}", sample.mirror.url));
                    rejected.push(sample);
                }
            }
        }
    }
    let good: Vec<Sample> = passing(&found, trusted, o.max_db_lag)
        .into_iter()
        .take(wanted)
        .map(|(sample, _)| sample.clone())
        .collect();
    let infos: Vec<Info> = found.iter().map(|(_, i)| *i).collect();
    let baseline = trusted.or_else(|| median(&infos));
    for (sample, info) in &found {
        // A database that passes but did not fit in the top places is not rejected:
        // it was only not needed, and it must not count as a failure in the history.
        if let Some(why) = baseline.and_then(|best| problem(*info, best, o.max_db_lag))
            && !good.iter().any(|g| g.mirror.url == sample.mirror.url)
        {
            console.comment(format!("REJECTED {}: {why}", sample.mirror.url));
            rejected.push(sample.clone());
        }
    }
    let now = now();
    let ages = found
        .iter()
        .map(|(s, i)| (s.mirror.url.to_string(), now.saturating_sub(i.newest)))
        .collect();
    let needed = if trusted.is_some() {
        1
    } else {
        MIN_WITHOUT_REFERENCE
    };
    if good.len() < needed {
        return Err(Error::NothingVerified);
    }
    if let Some(summary) = signature_summary(&signatures) {
        console.comment(summary);
    }
    console.comment(format!("VERIFIED {} MIRRORS", good.len()));
    Ok(Verified {
        good,
        rejected,
        ages,
    })
}

/// One line on how the checked databases were signed, `None` when nothing was checked.
fn signature_summary(outcomes: &[Outcome]) -> Option<String> {
    if outcomes.is_empty() {
        return None;
    }
    if outcomes.iter().all(|o| *o == Outcome::NoSignature) {
        return Some(format!(
            "SIGNATURES: none of {} mirrors serves a .sig file for this database, nothing to check",
            outcomes.len()
        ));
    }
    let count = |f: fn(&Outcome) -> bool| outcomes.iter().filter(|o| f(o)).count();
    let mut parts = vec![format!("{} valid", count(Outcome::is_valid))];
    for (n, what) in [
        (
            count(|o| *o == Outcome::NoSignature),
            "without a signature file",
        ),
        (
            count(|o| *o == Outcome::KeyMissing),
            "signed by an unknown key",
        ),
        (
            count(|o| *o == Outcome::Unavailable),
            "could not be checked",
        ),
    ] {
        if n > 0 {
            parts.push(format!("{n} {what}"));
        }
    }
    Some(format!("SIGNATURES: {}", parts.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_with_versions(packages: &[(&str, &str)]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        for (name, version) in packages {
            let body = format!(
                "%FILENAME%\n{name}-{version}.pkg.tar.zst\n\n%NAME%\n{name}\n\n%VERSION%\n{version}\n\n%CSIZE%\n10\n\n%SHA256SUM%\n{}\n\n%BUILDDATE%\n{}\n",
                "0".repeat(64),
                now() - 60
            );
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            tar.append_data(
                &mut header,
                format!("{name}-{version}/desc"),
                body.as_bytes(),
            )
            .unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    async fn serve_once(body: Vec<u8>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/core.db", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn a_mirror_far_behind_the_reference_in_versions_is_rejected() {
        let reference = versions::read_database(&db_with_versions(&[
            ("a", "2-1"),
            ("b", "2-1"),
            ("c", "2-1"),
            ("d", "2-1"),
        ]))
        .unwrap();
        let ctx = |lag: f64| {
            Arc::new(Ctx {
                verifier: None,
                mode: SignatureMode::Off,
                reference: Some(reference.clone()),
                max_package_lag: lag,
                deadline: Duration::from_secs(30),
            })
        };
        let client = reqwest::Client::new();
        // Two of four packages are older on this mirror: 50% behind.
        let url = serve_once(db_with_versions(&[
            ("a", "2-1"),
            ("b", "2-1"),
            ("c", "1-1"),
            ("d", "1-1"),
        ]))
        .await;
        let why = check(&client, &url, ctx(0.25)).await.err().unwrap();
        assert!(why.contains("50%") && why.contains("25%"), "{why}");
        assert!(check(&client, &url, ctx(0.6)).await.is_ok());
        assert!(check(&client, &url, ctx(0.0)).await.is_ok());
    }

    #[test]
    fn signature_summary_counts() {
        assert_eq!(signature_summary(&[]), None);
        let outcomes = [
            Outcome::Valid { key_id: "A".into() },
            Outcome::NoSignature,
            Outcome::NoSignature,
        ];
        assert_eq!(
            signature_summary(&outcomes).unwrap(),
            "SIGNATURES: 1 valid, 2 without a signature file"
        );
    }

    #[test]
    fn sig_url_keeps_the_query_out_of_the_path() {
        assert_eq!(
            sig_url("https://m.example/core/os/x86_64/core.db").unwrap(),
            "https://m.example/core/os/x86_64/core.db.sig"
        );
    }

    #[test]
    fn problems_are_explained() {
        let best = Info {
            packages: 100,
            newest: 1_000_000,
        };
        let old = Info {
            newest: 1_000_000 - 30 * 3600,
            ..best
        };
        let why = problem(old, best, 24).unwrap();
        assert!(
            why.contains("behind") && why.contains("24 h allowed"),
            "{why}"
        );
        let small = Info {
            packages: 40,
            ..best
        };
        let why = problem(small, best, 24).unwrap();
        assert!(why.contains("40 packages") && why.contains("90"), "{why}");
        assert_eq!(problem(best, best, 24), None);
    }

    #[test]
    fn freshness_rules() {
        let best = Info {
            packages: 100,
            newest: 100_000,
        };
        assert!(is_fresh(best, best, 0));
        assert!(!is_fresh(
            Info {
                newest: 1000,
                ..best
            },
            best,
            24
        ));
        assert!(!is_fresh(
            Info {
                packages: 50,
                ..best
            },
            best,
            24
        ));
    }

    #[test]
    fn one_liar_cannot_move_the_baseline() {
        let honest = Info {
            packages: 100,
            newest: 1_000_000,
        };
        let liar = Info {
            packages: 10_000,
            newest: 1_003_000,
        };
        let mid = median(&[honest, honest, liar]).unwrap();
        assert_eq!(mid, honest);
        assert!(is_fresh(honest, mid, 24));
    }
}
