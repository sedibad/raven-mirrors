//! One speed measurement of one mirror.
use super::cdn;
use crate::cli::Options;
use crate::mirror::Mirror;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Sample {
    pub mirror: Mirror,
    /// Bytes per second
    pub speed: f64,
    pub connect: Duration,
    pub cdn: bool,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    Connect,
    Status(u16),
    /// A mirror that sends clients elsewhere is not serving the files itself.
    Redirect(String),
    Download,
    Page,
    TooSmall,
}

impl Failure {
    /// Proof that the network itself works.
    pub fn got_response(&self) -> bool {
        *self != Self::Connect
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect => f.write_str("FAILED TO CONNECT"),
            Self::Status(s) => write!(f, "HTTP {s}"),
            Self::Redirect(to) => write!(f, "REDIRECTS TO {to}"),
            Self::Download => f.write_str("DOWNLOAD BROKE"),
            Self::Page => f.write_str("GOT A WEB PAGE INSTEAD OF THE FILE"),
            Self::TooSmall => f.write_str("TOO FEW BYTES"),
        }
    }
}

/// Host named by a `Location` header, so the user sees where a mirror sends clients.
fn redirect_host(headers: &reqwest::header::HeaderMap, base: &url::Url) -> Option<String> {
    let location = headers.get(reqwest::header::LOCATION)?.to_str().ok()?;
    let target = base.join(location).ok()?;
    Some(crate::console::sanitize(target.host_str()?))
}

/// True once recent chunk speeds vary by no more than `eps`.
fn is_stable(recent: &[f64], eps: f64) -> bool {
    let n = recent.len() as f64;
    let mean = recent.iter().sum::<f64>() / n;
    let variance = recent.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / n;
    mean > 0.0 && variance.sqrt() / mean <= eps
}

/// One retry when the connection fails quickly (refused, reset): such failures are
/// often momentary, while a timeout means the mirror is really slow or down.
pub async fn probe(
    client: &reqwest::Client,
    mirror: &Mirror,
    o: &Options,
) -> Result<Sample, Failure> {
    let started = Instant::now();
    let first = probe_once(client, mirror, o).await;
    let quick = started.elapsed() < Duration::from_millis(o.per_mirror_timeout / 2);
    if first.as_ref().is_err_and(|e| *e == Failure::Connect) && quick {
        tokio::time::sleep(Duration::from_millis(250)).await;
        return probe_once(client, mirror, o).await;
    }
    first
}

async fn probe_once(
    client: &reqwest::Client,
    mirror: &Mirror,
    o: &Options,
) -> Result<Sample, Failure> {
    let started = Instant::now();
    let mut request = client.get(mirror.test_url.clone());
    if o.max_bytes_per_mirror > 0 {
        request = request.header(
            reqwest::header::RANGE,
            format!("bytes=0-{}", o.max_bytes_per_mirror - 1),
        );
    }
    let limit = Duration::from_millis(o.per_mirror_timeout);
    let Ok(Ok(mut response)) = tokio::time::timeout(limit, request.send()).await else {
        return Err(Failure::Connect);
    };
    if response.status().is_redirection()
        && let Some(host) = redirect_host(response.headers(), &mirror.test_url)
    {
        return Err(Failure::Redirect(host));
    }
    if !response.status().is_success() {
        return Err(Failure::Status(response.status().as_u16()));
    }
    let content_type = response.headers().get(reqwest::header::CONTENT_TYPE);
    if content_type
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"))
    {
        return Err(Failure::Page);
    }
    let edge = cdn::is_edge(response.headers());
    let connect = started.elapsed();

    let download = Instant::now();
    let max_time = Duration::from_millis(o.max_per_mirror);
    let min_time = Duration::from_millis(o.min_per_mirror);
    let mut recent = Vec::new();
    let (mut bytes, mut next, mut previous) = (0usize, 0usize, download);
    loop {
        let left = max_time.saturating_sub(download.elapsed());
        let chunk = match tokio::time::timeout(left, response.chunk()).await {
            Ok(Ok(Some(chunk))) => chunk,
            Ok(Ok(None)) | Err(_) => break,
            Ok(Err(_)) => return Err(Failure::Download),
        };
        bytes = bytes.saturating_add(chunk.len());
        if o.max_bytes_per_mirror > 0 && bytes >= o.max_bytes_per_mirror {
            break;
        }
        let now = Instant::now();
        if o.eps_checks > 0 {
            let speed = chunk.len() as f64 / now.duration_since(previous).as_secs_f64().max(1e-9);
            if recent.len() < o.eps_checks {
                recent.push(speed);
            } else if let Some(slot) = recent.get_mut(next) {
                *slot = speed;
                next = (next + 1) % o.eps_checks;
            }
        }
        previous = now;
        let elapsed = download.elapsed();
        if elapsed >= max_time
            || (bytes >= o.min_bytes_per_mirror
                && elapsed > min_time
                && o.eps_checks > 0
                && recent.len() == o.eps_checks
                && is_stable(&recent, o.eps))
        {
            break;
        }
    }
    let seconds = download.elapsed().as_secs_f64();
    if bytes < o.min_bytes_per_mirror.max(1) || seconds <= 0.0 {
        return Err(Failure::TooSmall);
    }
    Ok(Sample {
        mirror: mirror.clone(),
        speed: bytes as f64 / seconds,
        connect,
        cdn: edge,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_target_is_named() {
        use reqwest::header::{HeaderMap, HeaderValue, LOCATION};
        let base = url::Url::parse("https://a.example/x/y.files").unwrap();
        let mut h = HeaderMap::new();
        h.insert(LOCATION, HeaderValue::from_static("https://b.example/z"));
        assert_eq!(redirect_host(&h, &base).as_deref(), Some("b.example"));
        h.insert(LOCATION, HeaderValue::from_static("/other"));
        assert_eq!(redirect_host(&h, &base).as_deref(), Some("a.example"));
        assert_eq!(redirect_host(&HeaderMap::new(), &base), None);
        assert_eq!(
            Failure::Redirect("b.example".into()).to_string(),
            "REDIRECTS TO b.example"
        );
    }

    #[test]
    fn stability() {
        assert!(is_stable(&[10.0, 10.0, 10.0], 0.05));
        assert!(!is_stable(&[1.0, 10.0, 100.0], 0.05));
        assert!(!is_stable(&[0.0, 0.0], 0.05));
    }
}
