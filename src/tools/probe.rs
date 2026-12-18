//! `probe URL`: explains one mirror in numbers. DNS answers and their kind,
//! TCP connect time per address, then latency, jitter and loss of small requests.
use crate::cli::Protocol;
use crate::error::{Error, Result};
use crate::fetch::http;
use crate::net::{dns, family, latency, tls};
use std::fmt::Write;
use std::net::SocketAddr;
use std::time::Duration;

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

pub async fn run(text: &str) -> Result<()> {
    let url = reqwest::Url::parse(text).map_err(|e| Error::Tool(format!("{text}: {e}")))?;
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return Err(Error::Tool(
            "the URL needs a host and an http or https scheme".into(),
        ));
    };
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Error::Tool("only http and https URLs can be probed".into()));
    }
    let mut out = String::new();
    let _ = writeln!(out, "probe {url}  (IP family: {})", family::chosen());

    let found = dns::resolve(host, Duration::from_secs(5))
        .await
        .map_err(|e| Error::Tool(e.to_string()))?;
    let _ = writeln!(out, "\nDNS      {} in {}", found.host, ms(found.elapsed));
    for ip in found.addresses() {
        let _ = writeln!(out, "         {ip}  {}", dns::classify(ip));
    }
    if found.has_both_families() {
        let _ = writeln!(out, "         dual stack: IPv4 and IPv6");
    }
    if found
        .addresses()
        .iter()
        .any(|ip| !dns::classify(*ip).is_public())
    {
        let _ = writeln!(
            out,
            "         WARNING: a public mirror should not resolve to these"
        );
    }

    let addrs: Vec<SocketAddr> = found
        .addresses()
        .into_iter()
        .map(|ip| SocketAddr::new(ip, port))
        .collect();
    let attempts = tls::connect_all(&addrs, family::chosen(), Duration::from_secs(3)).await;
    let _ = writeln!(out, "\nTCP      port {port}");
    for a in &attempts {
        match &a.result {
            Ok(()) => {
                let _ = writeln!(out, "         {}  {}", a.addr.ip(), ms(a.elapsed));
            }
            Err(e) => {
                let _ = writeln!(out, "         {}  {e}", a.addr.ip());
            }
        }
    }
    if let Some(best) = tls::fastest(&attempts) {
        let _ = writeln!(out, "         fastest {}", best.addr.ip());
    }

    let client = http::client(&[Protocol::Http, Protocol::Https], true)
        .map_err(|e| Error::Tool(e.to_string()))?;
    let report = latency::sample(&client, &url, &latency::Config::default()).await;
    let _ = writeln!(
        out,
        "\nHTTP     {} of {} answered, {:.0}% lost",
        report.received, report.sent, report.loss_percent
    );
    if let Some(s) = report.summary {
        let _ = writeln!(
            out,
            "         median {:.1} ms, p95 {:.1} ms, min {:.1} ms, max {:.1} ms",
            s.median, s.p95, s.min, s.max
        );
    }
    if let Some(j) = report.jitter_ms {
        let _ = writeln!(out, "         jitter {j:.1} ms");
    }
    print!("{out}");
    Ok(())
}
