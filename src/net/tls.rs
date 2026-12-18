//! TCP connect timing per address, in the order RFC 8305 recommends.
//!
//! Despite the module name no handshake happens: the connect time is the
//! cleanest per-address latency number and needs no certificates.

use super::family::Family;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::task::JoinSet;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConnectError {
    #[error("connect timed out")]
    Timeout,
    #[error("connect failed: {0}")]
    Io(std::io::ErrorKind),
}

/// Outcome of one connect attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub addr: SocketAddr,
    pub family: Family,
    pub elapsed: Duration,
    pub result: Result<(), ConnectError>,
}

impl Attempt {
    pub fn is_ok(&self) -> bool {
        self.result.is_ok()
    }
}

/// Interleaves the families, IPv6 first, as RFC 8305 section 4 asks.
/// Order inside a family and duplicates are respected: the first occurrence wins.
pub fn order_addresses(addrs: &[SocketAddr]) -> Vec<SocketAddr> {
    let mut seen = std::collections::HashSet::new();
    let unique = addrs.iter().copied().filter(|a| seen.insert(*a));
    let (v6, v4): (Vec<_>, Vec<_>) = unique.partition(SocketAddr::is_ipv6);
    let (mut v6, mut v4) = (v6.into_iter(), v4.into_iter());
    let mut out = Vec::with_capacity(addrs.len());
    loop {
        let (a, b) = (v6.next(), v4.next());
        if a.is_none() && b.is_none() {
            return out;
        }
        out.extend(a);
        out.extend(b);
    }
}

/// Times one TCP connect, giving up after `limit`.
pub async fn connect_timed(addr: SocketAddr, limit: Duration) -> Attempt {
    let started = Instant::now();
    let result = match tokio::time::timeout(limit, TcpStream::connect(addr)).await {
        Ok(Ok(_stream)) => Ok(()),
        Ok(Err(e)) => Err(ConnectError::Io(e.kind())),
        Err(_) => Err(ConnectError::Timeout),
    };
    Attempt {
        addr,
        family: Family::of(addr.ip()),
        elapsed: started.elapsed(),
        result,
    }
}

/// Connects to every allowed address at once and returns one result per
/// address in RFC 8305 order.
pub async fn connect_all(addrs: &[SocketAddr], family: Family, limit: Duration) -> Vec<Attempt> {
    let ordered = order_addresses(&family.filter(addrs));
    let mut tasks = JoinSet::new();
    for (index, addr) in ordered.iter().copied().enumerate() {
        tasks.spawn(async move { (index, connect_timed(addr, limit).await) });
    }
    let mut done = Vec::with_capacity(ordered.len());
    while let Some(joined) = tasks.join_next().await {
        // A task only fails if it was cancelled or panicked: report no result for it.
        if let Ok(item) = joined {
            done.push(item);
        }
    }
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, attempt)| attempt).collect()
}

/// The quickest successful attempt.
pub fn fastest(attempts: &[Attempt]) -> Option<&Attempt> {
    attempts
        .iter()
        .filter(|a| a.is_ok())
        .min_by_key(|a| a.elapsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    const LIMIT: Duration = Duration::from_secs(5);

    #[test]
    fn interleaves_v6_first() {
        let input = [
            addr("1.1.1.1:443"),
            addr("2.2.2.2:443"),
            addr("[2001::1]:443"),
            addr("[2001::2]:443"),
            addr("[2001::3]:443"),
        ];
        let got = order_addresses(&input);
        let want = [
            addr("[2001::1]:443"),
            addr("1.1.1.1:443"),
            addr("[2001::2]:443"),
            addr("2.2.2.2:443"),
            addr("[2001::3]:443"),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn ordering_handles_one_family_duplicates_and_nothing() {
        assert!(order_addresses(&[]).is_empty());
        let v4 = [addr("1.1.1.1:1"), addr("2.2.2.2:1"), addr("1.1.1.1:1")];
        assert_eq!(order_addresses(&v4), [v4[0], v4[1]]);
        let v6 = [addr("[::2]:1"), addr("[::1]:1")];
        assert_eq!(order_addresses(&v6), v6);
    }

    #[tokio::test]
    async fn times_a_successful_connect() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = listener.local_addr().unwrap();
        let attempt = connect_timed(target, LIMIT).await;
        assert!(attempt.is_ok());
        assert_eq!(attempt.addr, target);
        assert_eq!(attempt.family, Family::V4);
        assert!(attempt.elapsed < LIMIT);
    }

    #[tokio::test]
    async fn reports_a_refused_connect() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = listener.local_addr().unwrap();
        drop(listener);
        let attempt = connect_timed(target, LIMIT).await;
        assert_eq!(
            attempt.result,
            Err(ConnectError::Io(std::io::ErrorKind::ConnectionRefused))
        );
    }

    #[tokio::test]
    async fn connects_to_all_in_order_and_filters_by_family() {
        let open = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (open_addr, closed_addr) = (open.local_addr().unwrap(), closed.local_addr().unwrap());
        drop(closed);
        let attempts = connect_all(&[closed_addr, open_addr], Family::Auto, LIMIT).await;
        let order: Vec<_> = attempts.iter().map(|a| a.addr).collect();
        assert_eq!(order, [closed_addr, open_addr]);
        assert_eq!(fastest(&attempts).map(|a| a.addr), Some(open_addr));
        assert!(
            connect_all(&[open_addr], Family::V6, LIMIT)
                .await
                .is_empty()
        );
    }

    #[test]
    fn fastest_ignores_failures() {
        let make = |ms, ok: bool| Attempt {
            addr: addr("1.1.1.1:1"),
            family: Family::V4,
            elapsed: Duration::from_millis(ms),
            result: if ok {
                Ok(())
            } else {
                Err(ConnectError::Timeout)
            },
        };
        let all = [make(1, false), make(30, true), make(20, true)];
        assert_eq!(
            fastest(&all).map(|a| a.elapsed),
            Some(Duration::from_millis(20))
        );
        assert!(fastest(&all[..1]).is_none());
    }
}
