use crate::country::Country;
use url::Url;

#[derive(Clone, Debug)]
pub struct Mirror {
    /// What ends up in the generated list.
    pub url: Url,
    /// Large file used for speed measurement.
    pub test_url: Url,
    /// Package database used to verify the mirror.
    pub verify_url: Option<Url>,
    pub country: Option<&'static Country>,
}

/// Only plain web URLs: no credentials, query or fragment may reach a config file.
pub fn is_safe(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        // A leftover `$repo` or `$arch` in a source list is a broken entry, not a path.
        && !url.path().contains('$')
}

pub fn parse_base(text: &str) -> Option<Url> {
    let mut url = Url::parse(text.trim()).ok().filter(is_safe)?;
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Some(url)
}

pub fn join(base: &Url, path: &str) -> Option<Url> {
    if path.is_empty() {
        return Some(base.clone());
    }
    base.join(path.trim_start_matches('/')).ok().filter(is_safe)
}

impl Mirror {
    pub fn new(
        base: Url,
        test_path: &str,
        verify_path: Option<&str>,
        country: Option<&'static Country>,
    ) -> Option<Self> {
        if !is_safe(&base) {
            return None;
        }
        let test_url = join(&base, test_path)?;
        let verify_url = verify_path.and_then(|p| join(&base, p));
        Some(Self {
            url: base,
            test_url,
            verify_url,
            country,
        })
    }
}

/// The part of a host name one organisation controls: `eu.cdn.example.org` gives
/// `example.org`, `a.sjtug.sjtu.edu.cn` gives `sjtu.edu.cn`. It follows the public
/// suffix list, so tenants of a shared service stay apart (`a.github.io` and
/// `b.github.io` are two parties) and `wide.ad.jp` is not lumped in with every
/// other `.ad.jp` site. An IP address stands for itself.
pub fn registrable_domain(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.parse::<std::net::IpAddr>().is_ok() {
        return host;
    }
    match psl::domain_str(&host) {
        Some(domain) => domain.to_string(),
        None => host,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registrable_domains() {
        assert_eq!(registrable_domain("at.mirrors.cicku.me"), "cicku.me");
        assert_eq!(
            registrable_domain("mirror.es.cdn-perfprod.com"),
            "cdn-perfprod.com"
        );
        assert_eq!(
            registrable_domain("mirrors.sjtug.sjtu.edu.cn"),
            "sjtu.edu.cn"
        );
        assert_eq!(registrable_domain("ftp.sjtu.edu.cn"), "sjtu.edu.cn");
        assert_eq!(registrable_domain("mirror.archlinux.tw."), "archlinux.tw");
        assert_eq!(
            registrable_domain("www.mirrorservice.org"),
            "mirrorservice.org"
        );
        assert_eq!(
            registrable_domain("archlinux.uk.mirror.allworldit.com"),
            "allworldit.com"
        );
        assert_eq!(registrable_domain("example.co.uk"), "example.co.uk");
        assert_eq!(registrable_domain("localhost"), "localhost");
    }

    #[test]
    fn shared_hosting_and_odd_suffixes_keep_operators_apart() {
        // Real mirror names from the Arch list and common multi-tenant services.
        assert_eq!(registrable_domain("ftp.tsukuba.wide.ad.jp"), "wide.ad.jp");
        assert_ne!(
            registrable_domain("ftp.tsukuba.wide.ad.jp"),
            registrable_domain("ftp.other.ad.jp")
        );
        assert_ne!(
            registrable_domain("alice.github.io"),
            registrable_domain("bob.github.io")
        );
        assert_ne!(
            registrable_domain("d111.cloudfront.net"),
            registrable_domain("d222.cloudfront.net")
        );
        assert_ne!(
            registrable_domain("a.pages.dev"),
            registrable_domain("b.pages.dev")
        );
        assert_eq!(registrable_domain("x.example.gen.tr"), "example.gen.tr");
        assert_eq!(registrable_domain("a.b.example.me.uk"), "example.me.uk");
        assert_eq!(registrable_domain("mirror.sg.gs"), "sg.gs");
    }

    #[test]
    fn an_ip_address_is_its_own_operator() {
        assert_eq!(registrable_domain("10.0.1.5"), "10.0.1.5");
        assert_ne!(
            registrable_domain("10.0.1.5"),
            registrable_domain("192.168.1.5")
        );
        assert_eq!(registrable_domain("[2001:db8::1]"), "[2001:db8::1]");
        assert_eq!(registrable_domain("2001:db8::1"), "2001:db8::1");
    }

    #[test]
    fn a_hostile_host_name_cannot_panic_the_lookup() {
        for host in [
            "",
            ".",
            "..",
            "a..b",
            "-",
            "xn--",
            "\u{202e}.com",
            "a.b.c.d.e.f.g.h",
        ] {
            let _ = registrable_domain(host);
        }
    }

    #[test]
    fn rejects_unsafe_urls() {
        assert!(parse_base("https://a.example/blackarch/$repo/$os/$arch").is_none());
        for bad in [
            "file:///etc/passwd",
            "https://u:p@h/",
            "https://h/?a=1",
            "https://h/#x",
            "mailto:a@b",
        ] {
            assert!(parse_base(bad).is_none(), "{bad}");
        }
        assert_eq!(
            parse_base("https://h/arch").unwrap().as_str(),
            "https://h/arch/"
        );
    }
}
