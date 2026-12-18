//! The one mirrorlist reader shared by compare, lint, doctor and import.
use crate::targets::server_value;
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineKind {
    Blank,
    Comment,
    /// An active `Server = value` line.
    Server(String),
    /// A disabled `#Server = value` line.
    CommentedServer(String),
    /// Anything else, such as `Include = ...` or `[options]`.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// 1-based line number.
    pub number: usize,
    pub text: String,
    pub kind: LineKind,
}

pub fn classify(line: &str) -> LineKind {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        LineKind::Blank
    } else if trimmed.starts_with('#') {
        match server_value(trimmed, true) {
            Some(value) if !value.is_empty() => LineKind::CommentedServer(value.to_string()),
            _ => LineKind::Comment,
        }
    } else {
        server_value(trimmed, false).map_or(LineKind::Other, |v| LineKind::Server(v.to_string()))
    }
}

pub fn parse_lines(text: &str) -> Vec<Line> {
    text.lines()
        .enumerate()
        .map(|(i, l)| Line {
            number: i + 1,
            text: l.to_string(),
            kind: classify(l),
        })
        .collect()
}

/// Active servers with their 1-based line numbers.
pub fn servers(text: &str) -> Vec<(usize, String)> {
    parse_lines(text)
        .into_iter()
        .filter_map(|l| match l.kind {
            LineKind::Server(v) => Some((l.number, v)),
            _ => None,
        })
        .collect()
}

/// The parts of a server URL that matter when comparing mirrors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parts {
    pub scheme: String,
    /// Lowercase host, IPv6 literals keep their brackets.
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
}

impl Parts {
    /// `host` or `host:port`.
    pub fn authority(&self) -> String {
        match self.port {
            Some(p) => format!("{}:{p}", self.host),
            None => self.host.clone(),
        }
    }
}

pub fn split_url(value: &str) -> Option<Parts> {
    let url = Url::parse(value.trim()).ok()?;
    Some(Parts {
        scheme: url.scheme().to_string(),
        host: url.host_str()?.to_string(),
        port: url.port(),
        path: url.path().to_string(),
    })
}

/// Comparison key: lowercase scheme and host, default port dropped, no trailing slash.
/// `$repo` and `$arch` stay literal. Unparsable values fall back to the trimmed text.
pub fn canonical(value: &str) -> String {
    match split_url(value) {
        Some(p) => format!(
            "{}://{}{}",
            p.scheme,
            p.authority(),
            p.path.trim_end_matches('/')
        ),
        None => value.trim().trim_end_matches('/').to_string(),
    }
}

/// True when the value has both pacman placeholders.
pub fn has_placeholders(value: &str) -> bool {
    value.contains("$repo") && value.contains("$arch")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_every_line_kind() {
        assert_eq!(classify("   "), LineKind::Blank);
        assert_eq!(classify("# just words"), LineKind::Comment);
        assert_eq!(
            classify("Server = https://a.example/$repo/os/$arch"),
            LineKind::Server("https://a.example/$repo/os/$arch".into())
        );
        assert_eq!(
            classify("#Server = https://b.example/$repo"),
            LineKind::CommentedServer("https://b.example/$repo".into())
        );
        assert_eq!(
            classify("Include = /etc/pacman.d/mirrorlist"),
            LineKind::Other
        );
        assert_eq!(classify("[options]"), LineKind::Other);
        assert_eq!(classify("#Server ="), LineKind::Comment);
    }

    #[test]
    fn servers_report_line_numbers() {
        let text = "# c\nServer = https://a.example/x\n\nServer=https://b.example/y\n";
        let got = servers(text);
        assert_eq!(
            got,
            vec![
                (2, "https://a.example/x".to_string()),
                (4, "https://b.example/y".to_string())
            ]
        );
    }

    #[test]
    fn canonical_ignores_case_default_port_and_trailing_slash() {
        let a = canonical("HTTPS://Mirror.Example:443/arch/$repo/os/$arch/");
        let b = canonical("https://mirror.example/arch/$repo/os/$arch");
        assert_eq!(a, b);
        assert_ne!(canonical("https://mirror.example:8443/x"), b);
        assert_eq!(canonical("not a url/"), "not a url");
    }

    #[test]
    fn split_url_keeps_ipv6_brackets_and_port() {
        let p = split_url("http://[2001:db8::1]:8080/a").unwrap();
        assert_eq!(p.authority(), "[2001:db8::1]:8080");
        assert_eq!(p.scheme, "http");
        assert!(split_url("nonsense").is_none());
        assert!(split_url("mailto:x@example.com").is_none());
    }

    #[test]
    fn placeholder_check_needs_both() {
        assert!(has_placeholders("https://a/$repo/os/$arch"));
        assert!(!has_placeholders("https://a/$repo/os/x86_64"));
    }
}
