use crate::cli::{Options, Protocol};
use std::time::Duration;

const AGENT: &str = concat!("raven-mirrors/", env!("CARGO_PKG_VERSION"));

/// A mirror may only redirect inside its own organisation (`mirror.archlinux.tw` to
/// `mirror1.archlinux.tw`), never to another party and never from https to http, so
/// it cannot borrow someone else's files to look fast or fresh.
fn same_site_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let allowed = attempt.previous().last().is_some_and(|from| {
            let to = attempt.url();
            let downgrade = from.scheme() == "https" && to.scheme() != "https";
            match (from.host_str(), to.host_str()) {
                (Some(a), Some(b)) => {
                    !downgrade
                        && (a == b
                            || crate::mirror::registrable_domain(a)
                                == crate::mirror::registrable_domain(b))
                }
                _ => false,
            }
        });
        if allowed && attempt.previous().len() < 5 {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

/// Shortest time a connection may take to open, and to go quiet before it is dropped.
const CONNECT_FLOOR: Duration = Duration::from_secs(5);
const READ_FLOOR: Duration = Duration::from_secs(10);

/// Connect and read timeouts that follow `--per-mirror-timeout`, so a longer wait chosen
/// for a slow network (or by `--profile vpn` or `weak`) is not cut short by a fixed limit.
pub fn waits(o: &Options) -> (Duration, Duration) {
    let wait = Duration::from_millis(o.per_mirror_timeout);
    (
        wait.max(CONNECT_FLOOR),
        wait.saturating_mul(2).max(READ_FLOOR),
    )
}

/// A client with the timeouts the options ask for.
pub fn client_for(o: &Options, pooled: bool) -> reqwest::Result<reqwest::Client> {
    client_with(&o.protocols, pooled, waits(o))
}

/// With https only, reqwest also refuses redirects that downgrade to http.
pub fn client(protocols: &[Protocol], pooled: bool) -> reqwest::Result<reqwest::Client> {
    client_with(protocols, pooled, (CONNECT_FLOOR, READ_FLOOR))
}

pub fn client_with(
    protocols: &[Protocol],
    pooled: bool,
    (connect, read): (Duration, Duration),
) -> reqwest::Result<reqwest::Client> {
    let mut builder = crate::net::family::chosen()
        .client_builder()
        .user_agent(AGENT)
        .https_only(!protocols.contains(&Protocol::Http))
        .redirect(same_site_redirects())
        .connect_timeout(connect)
        .read_timeout(read);
    if !pooled {
        // Every speed test pays for its own connection, so results are comparable.
        builder = builder.pool_max_idle_per_host(0);
    }
    builder.build()
}

/// Reads a body, failing as soon as it grows past `limit`.
pub async fn read_limited(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if body.len() + chunk.len() > limit {
            return Err(format!("response larger than {limit} bytes"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn options(extra: &[&str]) -> Options {
        let mut argv = vec!["raven-mirrors"];
        argv.extend(extra);
        argv.push("arch");
        crate::cli::Cli::parse_from(argv).options
    }

    #[test]
    fn default_waits_keep_the_old_fixed_limits() {
        assert_eq!(
            waits(&options(&[])),
            (Duration::from_secs(5), Duration::from_secs(10))
        );
    }

    #[test]
    fn a_longer_per_mirror_timeout_lengthens_connect_and_read_waits() {
        let (connect, read) = waits(&options(&["--per-mirror-timeout", "15000"]));
        assert_eq!(connect, Duration::from_secs(15));
        assert_eq!(read, Duration::from_secs(30));
        let (connect, _) = waits(&options(&["--profile", "weak"]));
        assert_eq!(
            connect,
            Duration::from_secs(5),
            "the profile is applied in boot, not here"
        );
    }

    #[test]
    fn a_shorter_timeout_never_goes_below_the_floor() {
        let (connect, read) = waits(&options(&["--per-mirror-timeout", "100"]));
        assert_eq!((connect, read), (CONNECT_FLOOR, READ_FLOOR));
    }
}
