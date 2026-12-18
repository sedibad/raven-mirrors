//! Reads mirror URLs out of a mirrorlist, reflector output or rankmirrors output.
use super::mirrorlist::{LineKind, parse_lines};
use url::Url;

const MAX_LINE: usize = 2048;
const MAX_URLS: usize = 5000;
const SCHEMES: [&str; 3] = ["http", "https", "ftp"];
const ARCHES: [&str; 6] = [
    "x86_64",
    "x86_64_v3",
    "x86_64_v4",
    "aarch64",
    "armv7h",
    "i686",
];
const REPOS: [&str; 3] = ["core", "extra", "multilib"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Mirrorlist,
    Reflector,
    /// Bare URLs, each optionally followed by a timing.
    Rankmirrors,
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub format: Format,
    /// Normalised, deduplicated, in input order.
    pub urls: Vec<String>,
    /// 1-based line numbers and reasons for lines that looked like mirrors but were refused.
    pub skipped: Vec<(usize, String)>,
}

/// Guesses the format from the header comments and the line shapes.
pub fn detect(text: &str) -> Format {
    let lines = parse_lines(text);
    let has_server = lines
        .iter()
        .any(|l| matches!(l.kind, LineKind::Server(_) | LineKind::CommentedServer(_)));
    let reflector = lines
        .iter()
        .any(|l| l.kind == LineKind::Comment && l.text.to_ascii_lowercase().contains("reflector"));
    match (has_server, reflector) {
        (true, true) => Format::Reflector,
        (true, false) => Format::Mirrorlist,
        (false, _) if lines.iter().any(|l| bare_url(&l.text).is_some()) => Format::Rankmirrors,
        _ => Format::Empty,
    }
}

/// The URL at the start of a bare line such as `https://m.example/core/os/x86_64 0.42`.
fn bare_url(line: &str) -> Option<&str> {
    let token = line.split_whitespace().next()?;
    token.contains("://").then_some(token)
}

/// Turns one raw URL into its stored form or the reason it was refused.
///
/// Scheme and host are lowercased, the default port, query, fragment and trailing
/// slashes are dropped, and a rankmirrors test path such as `/core/os/x86_64/core.db`
/// becomes `/$repo/os/$arch`.
pub fn normalise(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > MAX_LINE {
        return Err("empty or too long".into());
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("contains whitespace or control characters".into());
    }
    let url = Url::parse(raw).map_err(|e| format!("not a URL ({e})"))?;
    if !SCHEMES.contains(&url.scheme()) {
        return Err(format!("scheme {:?} is not supported", url.scheme()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URL carries credentials".into());
    }
    let host = url.host_str().filter(|h| !h.is_empty()).ok_or("no host")?;
    let authority = url
        .port()
        .map_or_else(|| host.to_string(), |p| format!("{host}:{p}"));
    Ok(format!(
        "{}://{authority}{}",
        url.scheme(),
        placeholder_path(url.path())
    ))
}

fn placeholder_path(path: &str) -> String {
    let mut segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs
        .last()
        .is_some_and(|s| s.ends_with(".db") || s.ends_with(".db.tar.gz"))
    {
        segs.pop();
    }
    let n = segs.len();
    if n >= 3
        && segs[n - 2] == "os"
        && REPOS.contains(&segs[n - 3])
        && ARCHES.contains(&segs[n - 1])
    {
        segs[n - 3] = "$repo";
        segs[n - 1] = "$arch";
    }
    if segs.is_empty() {
        String::new()
    } else {
        format!("/{}", segs.join("/"))
    }
}

/// Parses `text`. Disabled `#Server` lines count only with `include_disabled`.
pub fn parse(text: &str, include_disabled: bool) -> Imported {
    let mut urls: Vec<String> = Vec::new();
    let mut skipped = Vec::new();
    for line in parse_lines(text) {
        let raw = match &line.kind {
            LineKind::Server(v) => v.as_str(),
            LineKind::CommentedServer(v) if include_disabled => v.as_str(),
            LineKind::Other => match bare_url(&line.text) {
                Some(t) => t,
                None => continue,
            },
            _ => continue,
        };
        let value = raw.split_whitespace().next().unwrap_or_default();
        match normalise(value) {
            Ok(url) if urls.len() >= MAX_URLS => {
                skipped.push((
                    line.number,
                    format!("limit of {MAX_URLS} mirrors reached: {url}"),
                ));
            }
            Ok(url) => {
                if !urls.contains(&url) {
                    urls.push(url);
                }
            }
            Err(reason) => skipped.push((line.number, reason)),
        }
    }
    Imported {
        format: detect(text),
        urls,
        skipped,
    }
}

/// `Server = url` lines, one per URL, ending with a newline.
pub fn render_servers(urls: &[String]) -> String {
    urls.iter().map(|u| format!("Server = {u}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalise_lowercases_and_drops_noise() {
        assert_eq!(
            normalise("HTTPS://Mirror.Example:443/arch/$repo/os/$arch/?q=1#f").unwrap(),
            "https://mirror.example/arch/$repo/os/$arch"
        );
        assert_eq!(
            normalise("http://m.example:8080/").unwrap(),
            "http://m.example:8080"
        );
    }

    #[test]
    fn normalise_refuses_unsafe_values() {
        for bad in [
            "",
            "file:///etc/passwd",
            "rsync://m.example/x",
            "javascript:alert(1)",
            "https://user:pw@m.example/x",
            "https://user@m.example/x",
            "https://m.example/a b",
            "https://m.example/a\tb",
            "nonsense",
            "https://",
        ] {
            assert!(normalise(bad).is_err(), "{bad:?}");
        }
        let long = format!("https://m.example/{}", "a".repeat(MAX_LINE));
        assert!(normalise(&long).is_err());
    }

    #[test]
    fn rankmirrors_test_paths_become_placeholders() {
        assert_eq!(
            normalise("https://m.example/archlinux/core/os/x86_64/core.db").unwrap(),
            "https://m.example/archlinux/$repo/os/$arch"
        );
        assert_eq!(
            normalise("https://m.example/archlinux/extra/os/aarch64").unwrap(),
            "https://m.example/archlinux/$repo/os/$arch"
        );
        assert_eq!(
            normalise("https://m.example/pub/core/os/riscv").unwrap(),
            "https://m.example/pub/core/os/riscv"
        );
    }

    #[test]
    fn parses_a_plain_mirrorlist() {
        let text = "# c\nServer = https://a.example/$repo/os/$arch\n#Server = https://off.example/$repo/os/$arch\nServer=https://a.example/$repo/os/$arch/\nServer = ftp://b.example/x\n";
        let got = parse(text, false);
        assert_eq!(got.format, Format::Mirrorlist);
        assert_eq!(
            got.urls,
            ["https://a.example/$repo/os/$arch", "ftp://b.example/x"]
        );
        assert!(got.skipped.is_empty());
        assert_eq!(parse(text, true).urls.len(), 3);
    }

    #[test]
    fn parses_reflector_output_and_reports_skips() {
        let text = "##\n## Arch Linux repository mirrorlist\n## Generated by Reflector\n##\n\n## Germany\nServer = https://de.example/$repo/os/$arch\nServer = file:///srv/local\nServer = https://u:p@c.example/x\n";
        let got = parse(text, false);
        assert_eq!(got.format, Format::Reflector);
        assert_eq!(got.urls, ["https://de.example/$repo/os/$arch"]);
        assert_eq!(got.skipped.iter().map(|s| s.0).collect::<Vec<_>>(), [8, 9]);
    }

    #[test]
    fn parses_rankmirrors_output() {
        let text = "Querying ...\nhttps://a.example/arch/core/os/x86_64/core.db  0.231\nhttp://b.example/arch/core/os/x86_64 1.5\nhttps://a.example/arch/core/os/x86_64/core.db 0.3\n";
        let got = parse(text, false);
        assert_eq!(got.format, Format::Rankmirrors);
        assert_eq!(
            got.urls,
            [
                "https://a.example/arch/$repo/os/$arch",
                "http://b.example/arch/$repo/os/$arch"
            ]
        );
    }

    #[test]
    fn garbage_and_empty_input_give_nothing() {
        for text in ["", "\n\n", "hello world\n[options]\n"] {
            let got = parse(text, true);
            assert_eq!(got.format, Format::Empty, "{text:?}");
            assert!(got.urls.is_empty() && got.skipped.is_empty());
        }
    }

    #[test]
    fn caps_the_number_of_mirrors() {
        let text: String = (0..MAX_URLS + 3)
            .map(|i| format!("Server = https://m{i}.example/x\n"))
            .collect();
        let got = parse(&text, false);
        assert_eq!(got.urls.len(), MAX_URLS);
        assert_eq!(got.skipped.len(), 3);
    }

    #[test]
    fn render_round_trips() {
        let urls = vec![
            "https://a.example/$repo".to_string(),
            "http://b.example/x".to_string(),
        ];
        let text = render_servers(&urls);
        assert_eq!(
            text,
            "Server = https://a.example/$repo\nServer = http://b.example/x\n"
        );
        assert_eq!(parse(&text, false).urls, urls);
    }
}
