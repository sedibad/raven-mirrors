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
/// `example.org`, `a.sjtug.sjtu.edu.cn` gives `sjtu.edu.cn`. A small rule of thumb
/// instead of the full public suffix list, enough to tell operators apart.
pub fn registrable_domain(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    let n = labels.len();
    if n <= 2 {
        return host;
    }
    let second_level = matches!(
        labels[n - 2],
        "co" | "com" | "org" | "net" | "edu" | "ac" | "gov" | "ne" | "or" | "go" | "gr"
    );
    let keep = if labels[n - 1].len() == 2 && second_level && n >= 3 {
        3
    } else {
        2
    };
    labels[n - keep..].join(".")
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
