//! GET with exponential backoff, honouring Retry-After, under one total deadline.
use super::http::read_limited;
use crate::console::Console;
use std::time::{Duration, Instant, SystemTime};

const MAX_RETRY_AFTER: Duration = Duration::from_secs(5);

fn retryable(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}

fn retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    if let Ok(seconds) = value.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let date = httpdate::parse_http_date(value).ok()?;
    Some(date.duration_since(SystemTime::now()).unwrap_or_default())
}

pub async fn get(
    client: &reqwest::Client,
    url: &str,
    limit: usize,
    timeout: Duration,
    attempts: usize,
    console: &Console,
) -> Result<Vec<u8>, String> {
    let deadline = Instant::now() + timeout.min(Duration::from_secs(3600));
    let mut attempt = 0;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let (reason, wait) = match client.get(url).timeout(remaining).send().await {
            Ok(response) if response.status().is_success() => {
                match read_limited(response, limit).await {
                    Ok(body) => return Ok(body),
                    Err(e) => (e, None),
                }
            }
            Ok(response) => {
                let status = response.status().as_u16();
                let reason = format!("HTTP {status}");
                if !retryable(status) {
                    return Err(reason);
                }
                let header = response.headers().get(reqwest::header::RETRY_AFTER);
                (
                    reason,
                    header.and_then(|v| v.to_str().ok()).and_then(retry_after),
                )
            }
            Err(e) if e.is_timeout() || e.is_connect() || e.is_request() => (e.to_string(), None),
            Err(e) => return Err(e.to_string()),
        };
        attempt += 1;
        if attempt >= attempts || wait.is_some_and(|w| w > MAX_RETRY_AFTER) {
            return Err(reason);
        }
        let backoff = Duration::from_millis(250u64 << (attempt - 1).min(10));
        let delay = wait.map_or(backoff, |w| w.max(backoff));
        if Instant::now() + delay + Duration::from_secs(1) >= deadline {
            return Err(reason);
        }
        console.comment(format!("RETRY {}/{attempts} {url}: {reason}", attempt + 1));
        tokio::time::sleep(delay).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_and_retry_after() {
        assert!(retryable(503) && !retryable(404));
        assert_eq!(retry_after("3"), Some(Duration::from_secs(3)));
        assert_eq!(
            retry_after("Wed, 21 Oct 2015 07:28:00 GMT"),
            Some(Duration::ZERO)
        );
        assert_eq!(retry_after("soon"), None);
    }
}
