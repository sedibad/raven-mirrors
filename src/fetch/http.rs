use crate::cli::Protocol;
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

/// With https only, reqwest also refuses redirects that downgrade to http.
pub fn client(protocols: &[Protocol], pooled: bool) -> reqwest::Result<reqwest::Client> {
    let mut builder = crate::net::family::chosen()
        .client_builder()
        .user_agent(AGENT)
        .https_only(!protocols.contains(&Protocol::Http))
        .redirect(same_site_redirects())
        .connect_timeout(Duration::from_secs(5))
        .read_timeout(Duration::from_secs(10));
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
