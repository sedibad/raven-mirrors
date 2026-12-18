//! Times DNS resolution and flags answers a public mirror should never have.
//!
//! A mirror whose name resolves to a loopback, private or link-local address
//! is either misconfigured or the victim of DNS hijacking, and a list full of
//! such names turns the tool into an SSRF probe against the local network.
//! The classification is done by hand on purpose: the std helpers for several
//! of these ranges are still unstable.

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

/// What kind of address an IP is, from the point of view of a public server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AddressClass {
    /// Ordinary routable address.
    Public,
    Loopback,
    /// RFC 1918 and IPv6 unique local (fc00::/7).
    Private,
    LinkLocal,
    Unspecified,
    Multicast,
    /// Carrier grade NAT shared space, 100.64.0.0/10.
    Cgnat,
    /// Documentation ranges, never valid on the internet.
    Documentation,
    /// Benchmarking range 198.18.0.0/15.
    Benchmarking,
    /// Broadcast, "this network", future use and protocol assignments.
    Reserved,
}

impl AddressClass {
    pub fn is_public(self) -> bool {
        self == Self::Public
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Loopback => "loopback",
            Self::Private => "private network",
            Self::LinkLocal => "link-local",
            Self::Unspecified => "unspecified",
            Self::Multicast => "multicast",
            Self::Cgnat => "carrier-grade NAT",
            Self::Documentation => "documentation range",
            Self::Benchmarking => "benchmarking range",
            Self::Reserved => "reserved",
        }
    }
}

impl std::fmt::Display for AddressClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

fn classify_v4(ip: Ipv4Addr) -> AddressClass {
    let [a, b, c, _] = ip.octets();
    if ip.is_unspecified() {
        AddressClass::Unspecified
    } else if ip.is_loopback() {
        AddressClass::Loopback
    } else if ip.is_private() {
        AddressClass::Private
    } else if ip.is_link_local() {
        AddressClass::LinkLocal
    } else if ip.is_multicast() {
        AddressClass::Multicast
    } else if a == 100 && (64..=127).contains(&b) {
        AddressClass::Cgnat
    } else if ip.is_documentation() {
        AddressClass::Documentation
    } else if a == 198 && (b == 18 || b == 19) {
        AddressClass::Benchmarking
    } else if a == 0 || a >= 240 || (a == 192 && b == 0 && c == 0) {
        // 0/8, 240/4 (includes the broadcast address), 192.0.0.0/24
        AddressClass::Reserved
    } else {
        AddressClass::Public
    }
}

fn classify_v6(ip: Ipv6Addr) -> AddressClass {
    // Mapped and NAT64 addresses reach an IPv4 host, so they are only as
    // safe as the IPv4 address inside.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return classify_v4(v4);
    }
    let seg = ip.segments();
    if seg[0] == 0x64 && seg[1] == 0xff9b && seg[2..6].iter().all(|s| *s == 0) {
        let [h, l] = [seg[6].to_be_bytes(), seg[7].to_be_bytes()];
        return classify_v4(Ipv4Addr::new(h[0], h[1], l[0], l[1]));
    }
    if ip.is_unspecified() {
        AddressClass::Unspecified
    } else if ip.is_loopback() {
        AddressClass::Loopback
    } else if ip.is_multicast() {
        AddressClass::Multicast
    } else if seg[0] & 0xffc0 == 0xfe80 {
        AddressClass::LinkLocal
    } else if seg[0] & 0xfe00 == 0xfc00 {
        AddressClass::Private
    } else if seg[0] == 0x2001 && seg[1] == 0x0db8 {
        AddressClass::Documentation
    } else if seg[0] == 0x2001 && seg[1] == 0x0002 && seg[2] == 0 {
        AddressClass::Benchmarking
    } else {
        AddressClass::Public
    }
}

pub fn classify(ip: IpAddr) -> AddressClass {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => classify_v6(v6),
    }
}

/// An address that should not be the answer for a public mirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Suspicious {
    pub address: IpAddr,
    pub class: AddressClass,
}

/// Which non-public answers are acceptable, for mirrors inside a company.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Policy {
    pub allow_private: bool,
    pub allow_loopback: bool,
}

impl Policy {
    pub fn allows(&self, class: AddressClass) -> bool {
        match class {
            AddressClass::Public => true,
            AddressClass::Private | AddressClass::Cgnat => self.allow_private,
            AddressClass::Loopback => self.allow_loopback,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum DnsError {
    #[error("DNS lookup timed out after {0:?}")]
    Timeout(Duration),
    #[error("DNS lookup failed: {0}")]
    Failed(String),
    #[error("DNS returned no addresses")]
    NoAddresses,
}

/// Everything learned from one lookup.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolution {
    pub host: String,
    pub v4: Vec<Ipv4Addr>,
    pub v6: Vec<Ipv6Addr>,
    pub elapsed: Duration,
}

impl Resolution {
    /// Splits and de-duplicates raw answers, keeping the resolver's order.
    pub fn new(host: &str, answers: impl IntoIterator<Item = IpAddr>, elapsed: Duration) -> Self {
        let (mut v4, mut v6) = (Vec::new(), Vec::new());
        for ip in answers {
            match ip {
                IpAddr::V4(a) if !v4.contains(&a) => v4.push(a),
                IpAddr::V6(a) if !v6.contains(&a) => v6.push(a),
                _ => {}
            }
        }
        Self {
            host: host.to_string(),
            v4,
            v6,
            elapsed,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.v4.is_empty() && self.v6.is_empty()
    }

    /// All addresses, IPv6 first as most stacks prefer it.
    pub fn addresses(&self) -> Vec<IpAddr> {
        let v6 = self.v6.iter().copied().map(IpAddr::V6);
        let v4 = self.v4.iter().copied().map(IpAddr::V4);
        v6.chain(v4).collect()
    }

    pub fn has_both_families(&self) -> bool {
        !self.v4.is_empty() && !self.v6.is_empty()
    }

    /// Addresses the policy does not allow.
    pub fn suspicious(&self, policy: &Policy) -> Vec<Suspicious> {
        self.addresses()
            .into_iter()
            .map(|address| Suspicious {
                address,
                class: classify(address),
            })
            .filter(|s| !policy.allows(s.class))
            .collect()
    }

    /// True when every answer passes the policy.
    #[cfg(test)]
    pub fn is_clean(&self, policy: &Policy) -> bool {
        self.suspicious(policy).is_empty()
    }
}

/// Runs any lookup future under a deadline and shapes its answer. Separate
/// from [`resolve`] so tests need no real DNS.
pub async fn resolve_with<F, Fut, I>(
    host: &str,
    timeout: Duration,
    lookup: F,
) -> Result<Resolution, DnsError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = std::io::Result<I>>,
    I: IntoIterator<Item = IpAddr>,
{
    let started = Instant::now();
    let answers = tokio::time::timeout(timeout, lookup())
        .await
        .map_err(|_| DnsError::Timeout(timeout))?
        .map_err(|e| DnsError::Failed(e.to_string()))?;
    let resolution = Resolution::new(host, answers, started.elapsed());
    if resolution.is_empty() {
        return Err(DnsError::NoAddresses);
    }
    Ok(resolution)
}

/// Resolves `host` with the system resolver.
pub async fn resolve(host: &str, timeout: Duration) -> Result<Resolution, DnsError> {
    resolve_with(host, timeout, || async {
        let found = tokio::net::lookup_host((host, 0)).await?;
        Ok(found.map(|s: SocketAddr| s.ip()).collect::<Vec<_>>())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn classifies_ipv4_ranges() {
        let cases = [
            ("0.0.0.0", AddressClass::Unspecified),
            ("127.0.0.1", AddressClass::Loopback),
            ("127.255.255.254", AddressClass::Loopback),
            ("10.1.2.3", AddressClass::Private),
            ("172.16.0.1", AddressClass::Private),
            ("172.31.255.255", AddressClass::Private),
            ("172.32.0.1", AddressClass::Public),
            ("192.168.1.1", AddressClass::Private),
            ("169.254.169.254", AddressClass::LinkLocal),
            ("224.0.0.251", AddressClass::Multicast),
            ("100.64.0.1", AddressClass::Cgnat),
            ("100.127.255.255", AddressClass::Cgnat),
            ("100.128.0.1", AddressClass::Public),
            ("100.63.255.255", AddressClass::Public),
            ("192.0.2.7", AddressClass::Documentation),
            ("198.51.100.7", AddressClass::Documentation),
            ("203.0.113.7", AddressClass::Documentation),
            ("198.18.0.1", AddressClass::Benchmarking),
            ("198.19.255.255", AddressClass::Benchmarking),
            ("198.20.0.1", AddressClass::Public),
            ("0.1.2.3", AddressClass::Reserved),
            ("240.0.0.1", AddressClass::Reserved),
            ("255.255.255.255", AddressClass::Reserved),
            ("192.0.0.8", AddressClass::Reserved),
            ("1.1.1.1", AddressClass::Public),
            ("93.184.216.34", AddressClass::Public),
        ];
        for (text, want) in cases {
            assert_eq!(classify(ip(text)), want, "{text}");
        }
    }

    #[test]
    fn classifies_ipv6_ranges() {
        let cases = [
            ("::", AddressClass::Unspecified),
            ("::1", AddressClass::Loopback),
            ("fe80::1", AddressClass::LinkLocal),
            ("febf::1", AddressClass::LinkLocal),
            ("fec0::1", AddressClass::Public),
            ("fc00::1", AddressClass::Private),
            ("fd12:3456::1", AddressClass::Private),
            ("ff02::1", AddressClass::Multicast),
            ("2001:db8::1", AddressClass::Documentation),
            ("2001:2::1", AddressClass::Benchmarking),
            ("2001:4860:4860::8888", AddressClass::Public),
            ("2606:4700::1111", AddressClass::Public),
        ];
        for (text, want) in cases {
            assert_eq!(classify(ip(text)), want, "{text}");
        }
    }

    #[test]
    fn embedded_ipv4_is_classified_by_its_inner_address() {
        assert_eq!(classify(ip("::ffff:127.0.0.1")), AddressClass::Loopback);
        assert_eq!(classify(ip("::ffff:10.0.0.1")), AddressClass::Private);
        assert_eq!(classify(ip("::ffff:8.8.8.8")), AddressClass::Public);
        assert_eq!(classify(ip("64:ff9b::a00:1")), AddressClass::Private);
        assert_eq!(classify(ip("64:ff9b::808:808")), AddressClass::Public);
    }

    #[test]
    fn policy_decides_what_is_allowed() {
        let strict = Policy::default();
        let lan = Policy {
            allow_private: true,
            allow_loopback: false,
        };
        let local = Policy {
            allow_private: false,
            allow_loopback: true,
        };
        assert!(strict.allows(AddressClass::Public));
        assert!(!strict.allows(AddressClass::Private));
        assert!(lan.allows(AddressClass::Private) && lan.allows(AddressClass::Cgnat));
        assert!(!lan.allows(AddressClass::Loopback));
        assert!(local.allows(AddressClass::Loopback));
        for never in [
            AddressClass::LinkLocal,
            AddressClass::Unspecified,
            AddressClass::Multicast,
            AddressClass::Documentation,
            AddressClass::Reserved,
        ] {
            assert!(
                !Policy {
                    allow_private: true,
                    allow_loopback: true
                }
                .allows(never)
            );
        }
    }

    #[test]
    fn resolution_splits_and_deduplicates() {
        let r = Resolution::new(
            "m.example",
            [
                ip("1.2.3.4"),
                ip("2606:4700::1"),
                ip("1.2.3.4"),
                ip("5.6.7.8"),
            ],
            Duration::from_millis(3),
        );
        assert_eq!(r.v4.len(), 2);
        assert_eq!(r.v6.len(), 1);
        assert!(r.has_both_families());
        assert_eq!(r.addresses()[0], ip("2606:4700::1"));
        assert_eq!(r.addresses().len(), 3);
        assert!(r.is_clean(&Policy::default()));
    }

    #[test]
    fn hijacked_answers_are_flagged() {
        let r = Resolution::new(
            "m.example",
            [ip("93.184.216.34"), ip("192.168.0.5"), ip("::1")],
            Duration::ZERO,
        );
        let flagged = r.suspicious(&Policy::default());
        assert_eq!(flagged.len(), 2);
        assert!(flagged.iter().any(|s| s.class == AddressClass::Private));
        assert!(flagged.iter().any(|s| s.class == AddressClass::Loopback));
        assert!(!r.is_clean(&Policy::default()));
        let relaxed = Policy {
            allow_private: true,
            allow_loopback: true,
        };
        assert!(r.is_clean(&relaxed));
    }

    #[tokio::test]
    async fn resolve_with_shapes_answers() {
        let r = resolve_with("h", Duration::from_secs(1), || async {
            Ok(vec![ip("9.9.9.9"), ip("2620:fe::fe")])
        })
        .await
        .unwrap();
        assert_eq!(r.host, "h");
        assert!(r.has_both_families());
    }

    #[tokio::test]
    async fn resolve_with_reports_failures() {
        let empty = resolve_with("h", Duration::from_secs(1), || async {
            Ok(Vec::<IpAddr>::new())
        })
        .await;
        assert_eq!(empty, Err(DnsError::NoAddresses));

        let failed = resolve_with("h", Duration::from_secs(1), || async {
            Err::<Vec<IpAddr>, _>(std::io::Error::other("boom"))
        })
        .await;
        assert!(matches!(failed, Err(DnsError::Failed(m)) if m.contains("boom")));
    }

    #[tokio::test]
    async fn resolve_with_times_out() {
        let limit = Duration::from_millis(30);
        let slow = resolve_with("h", limit, || async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(vec![ip("9.9.9.9")])
        })
        .await;
        assert_eq!(slow, Err(DnsError::Timeout(limit)));
    }

    #[tokio::test]
    async fn ip_literals_resolve_without_a_server() {
        let r = resolve("127.0.0.1", Duration::from_secs(5)).await.unwrap();
        assert_eq!(r.v4, vec![Ipv4Addr::LOCALHOST]);
        assert!(
            r.suspicious(&Policy::default())
                .iter()
                .all(|s| s.class == AddressClass::Loopback)
        );
    }
}
