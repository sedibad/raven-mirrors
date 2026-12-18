//! Latency, jitter and loss from repeated small HEAD requests.

use super::stats::{self, Summary};
use std::time::{Duration, Instant};

/// How to sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    /// Requests to send.
    pub samples: usize,
    /// Give up on one request after this long; the request counts as lost.
    pub timeout: Duration,
    /// Pause between requests.
    pub gap: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            samples: 8,
            timeout: Duration::from_secs(3),
            gap: Duration::from_millis(50),
        }
    }
}

/// What the samples say. Times are in milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub sent: usize,
    pub received: usize,
    /// Median and p95 live in the summary; `None` when nothing came back.
    pub summary: Option<Summary>,
    /// Mean absolute difference of consecutive answered samples; needs two.
    pub jitter_ms: Option<f64>,
    /// Share of lost requests, 0 to 100.
    pub loss_percent: f64,
}

/// Builds the report from per-request times, `None` meaning lost.
pub fn summarize(samples: &[Option<f64>]) -> Report {
    let answered: Vec<f64> = samples.iter().flatten().copied().collect();
    let sent = samples.len();
    let loss_percent = if sent == 0 {
        0.0
    } else {
        (sent - answered.len()) as f64 * 100.0 / sent as f64
    };
    Report {
        sent,
        received: answered.len(),
        summary: Summary::from_samples(&answered).ok(),
        jitter_ms: stats::jitter(&answered).ok(),
        loss_percent,
    }
}

/// Time to the response head, `None` for a failed request or a 5xx answer.
async fn one(client: &reqwest::Client, url: &reqwest::Url, timeout: Duration) -> Option<f64> {
    let started = Instant::now();
    let response = client
        .head(url.clone())
        .timeout(timeout)
        .send()
        .await
        .ok()?;
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    (!response.status().is_server_error()).then_some(elapsed)
}

/// Sends `config.samples` HEAD requests one after another.
pub async fn sample(client: &reqwest::Client, url: &reqwest::Url, config: &Config) -> Report {
    let mut times = Vec::with_capacity(config.samples);
    for i in 0..config.samples {
        if i > 0 {
            tokio::time::sleep(config.gap).await;
        }
        times.push(one(client, url, config.timeout).await);
    }
    summarize(&times)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Serves HEAD requests. `behave` gets the request number and returns
    /// the status line to send, or `None` to hang up without answering.
    async fn serve(behave: fn(usize) -> Option<&'static str>) -> reqwest::Url {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/db", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let n = count.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    if let Some(status) = behave(n) {
                        let reply = format!(
                            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(reply.as_bytes()).await;
                    }
                });
            }
        });
        url.parse().unwrap()
    }

    fn client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    fn quick(samples: usize) -> Config {
        Config {
            samples,
            timeout: Duration::from_secs(2),
            gap: Duration::ZERO,
        }
    }

    #[test]
    fn summarizes_by_hand() {
        let r = summarize(&[Some(10.0), Some(20.0), None, Some(10.0), Some(40.0)]);
        assert_eq!((r.sent, r.received), (5, 4));
        assert_eq!(r.loss_percent, 20.0);
        // |20-10| + |10-20| + |40-10| over three steps
        assert_eq!(r.jitter_ms, Some(50.0 / 3.0));
        let s = r.summary.unwrap();
        assert_eq!(s.median, 15.0);
        assert!(s.p95 > 30.0 && s.p95 <= 40.0);
    }

    #[test]
    fn edge_cases_of_summarize() {
        let empty = summarize(&[]);
        assert_eq!((empty.sent, empty.loss_percent), (0, 0.0));
        assert!(empty.summary.is_none() && empty.jitter_ms.is_none());
        let all_lost = summarize(&[None, None]);
        assert_eq!(all_lost.loss_percent, 100.0);
        assert!(all_lost.summary.is_none());
        let single = summarize(&[Some(5.0)]);
        assert_eq!(single.jitter_ms, None);
        assert_eq!(single.summary.map(|s| s.median), Some(5.0));
    }

    #[tokio::test]
    async fn measures_a_healthy_server() {
        let url = serve(|_| Some("200 OK")).await;
        let report = sample(&client(), &url, &quick(4)).await;
        assert_eq!((report.sent, report.received), (4, 4));
        assert_eq!(report.loss_percent, 0.0);
        assert!(report.jitter_ms.is_some());
        assert!(report.summary.is_some_and(|s| s.median > 0.0));
    }

    #[tokio::test]
    async fn dropped_connections_and_5xx_count_as_loss() {
        let url = serve(|n| match n % 4 {
            0 => None,
            1 => Some("503 Service Unavailable"),
            _ => Some("200 OK"),
        })
        .await;
        let report = sample(&client(), &url, &quick(8)).await;
        assert_eq!((report.sent, report.received), (8, 4));
        assert_eq!(report.loss_percent, 50.0);
    }

    #[tokio::test]
    async fn dead_server_is_total_loss() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url: reqwest::Url = format!("http://{}/", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        drop(listener);
        let report = sample(&client(), &url, &quick(3)).await;
        assert_eq!(report.loss_percent, 100.0);
        assert!(report.summary.is_none());
    }
}
