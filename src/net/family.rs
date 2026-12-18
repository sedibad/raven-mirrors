//! IP family selection and binding of HTTP clients to it.

use clap::ValueEnum;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

static CHOSEN: std::sync::OnceLock<Family> = std::sync::OnceLock::new();

/// Fixes the family every client of this run uses. Only the first call counts.
pub fn choose(family: Family) {
    let _ = CHOSEN.set(family);
}

/// The family chosen for this run, `Auto` before any choice.
pub fn chosen() -> Family {
    CHOSEN.get().copied().unwrap_or_default()
}

/// Which IP family to measure with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, ValueEnum)]
pub enum Family {
    /// Whatever the system picks.
    #[default]
    Auto,
    V4,
    V6,
}

impl Family {
    /// The concrete family of an address.
    pub fn of(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(_) => Self::V4,
            IpAddr::V6(_) => Self::V6,
        }
    }

    /// Whether an address may be used under this selection.
    pub fn allows(self, ip: IpAddr) -> bool {
        self == Self::Auto || self == Self::of(ip)
    }

    /// Keeps the addresses this selection allows, in order.
    pub fn filter(self, addrs: &[SocketAddr]) -> Vec<SocketAddr> {
        addrs
            .iter()
            .copied()
            .filter(|a| self.allows(a.ip()))
            .collect()
    }

    /// The wildcard address that forces the family, `None` for `Auto`.
    pub fn local_address(self) -> Option<IpAddr> {
        match self {
            Self::Auto => None,
            Self::V4 => Some(Ipv4Addr::UNSPECIFIED.into()),
            Self::V6 => Some(Ipv6Addr::UNSPECIFIED.into()),
        }
    }

    /// Binds a builder's outgoing sockets to this family.
    pub fn bind(self, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        match self.local_address() {
            Some(ip) => builder.local_address(ip),
            None => builder,
        }
    }

    /// A fresh builder already bound to this family.
    pub fn client_builder(self) -> reqwest::ClientBuilder {
        self.bind(reqwest::Client::builder())
    }
}

impl std::fmt::Display for Family {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Auto => "auto",
            Self::V4 => "IPv4",
            Self::V6 => "IPv6",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn classifies_addresses() {
        assert_eq!(Family::of(addr("1.2.3.4:80").ip()), Family::V4);
        assert_eq!(Family::of(addr("[::1]:80").ip()), Family::V6);
    }

    #[test]
    fn filter_follows_selection() {
        let all = [
            addr("1.1.1.1:443"),
            addr("[2606::1]:443"),
            addr("8.8.8.8:443"),
        ];
        assert_eq!(Family::Auto.filter(&all), all);
        assert_eq!(Family::V4.filter(&all), [all[0], all[2]]);
        assert_eq!(Family::V6.filter(&all), [all[1]]);
        assert!(Family::V6.filter(&all[..1]).is_empty());
    }

    #[test]
    fn local_address_is_the_wildcard_of_the_family() {
        assert_eq!(Family::Auto.local_address(), None);
        assert_eq!(Family::V4.local_address(), Some("0.0.0.0".parse().unwrap()));
        assert_eq!(Family::V6.local_address(), Some("::".parse().unwrap()));
    }

    #[test]
    fn parses_from_the_command_line() {
        assert_eq!(Family::from_str("v4", true), Ok(Family::V4));
        assert_eq!(Family::from_str("V6", true), Ok(Family::V6));
        assert!(Family::from_str("v5", true).is_err());
        assert_eq!(Family::default(), Family::Auto);
    }

    #[test]
    fn builders_build() {
        for family in [Family::Auto, Family::V4, Family::V6] {
            assert!(family.client_builder().build().is_ok());
        }
    }
}
