//! Lint rules for Arch style mirrorlists, and an automatic cleaner for the safe ones.
use super::import::normalise;
use super::mirrorlist::{LineKind, has_placeholders, parse_lines, split_url};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Rule {
    pub id: &'static str,
    pub severity: Severity,
    pub message: &'static str,
}

pub const MIN_SERVERS: usize = 3;

pub const INSECURE: Rule = Rule {
    id: "L001",
    severity: Severity::Warning,
    message: "unencrypted scheme (http or ftp); prefer https",
};
pub const DUPLICATE_HOST: Rule = Rule {
    id: "L002",
    severity: Severity::Warning,
    message: "host already listed earlier",
};
pub const MISSING_PLACEHOLDERS: Rule = Rule {
    id: "L003",
    severity: Severity::Error,
    message: "URL needs both $repo and $arch",
};
pub const TRAILING_SLASH: Rule = Rule {
    id: "L004",
    severity: Severity::Info,
    message: "trailing slash",
};
pub const UNKNOWN_SCHEME: Rule = Rule {
    id: "L005",
    severity: Severity::Error,
    message: "scheme is not http, https or ftp",
};
pub const CREDENTIALS: Rule = Rule {
    id: "L006",
    severity: Severity::Error,
    message: "URL contains credentials",
};
pub const COMMENT_ONLY: Rule = Rule {
    id: "L007",
    severity: Severity::Error,
    message: "no active Server line; pacman has no mirror to use",
};
pub const TOO_FEW: Rule = Rule {
    id: "L008",
    severity: Severity::Warning,
    message: "fewer than 3 servers leaves no fallback",
};
pub const INVALID_URL: Rule = Rule {
    id: "L009",
    severity: Severity::Error,
    message: "not a valid URL",
};

/// Every rule, for listing and for tests that each one is reachable.
#[cfg(test)]
pub const RULES: [&Rule; 9] = [
    &INSECURE,
    &DUPLICATE_HOST,
    &MISSING_PLACEHOLDERS,
    &TRAILING_SLASH,
    &UNKNOWN_SCHEME,
    &CREDENTIALS,
    &COMMENT_ONLY,
    &TOO_FEW,
    &INVALID_URL,
];

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub rule: &'static Rule,
    /// 1-based line, or 0 for a whole-file finding.
    pub line: usize,
    pub detail: String,
}

impl Finding {
    /// `L003 error line 4: message (detail)`.
    pub fn render(&self) -> String {
        let sev = match self.rule.severity {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        };
        let place = if self.line == 0 {
            "file".to_string()
        } else {
            format!("line {}", self.line)
        };
        format!(
            "{} {sev} {place}: {} ({})",
            self.rule.id, self.rule.message, self.detail
        )
    }
}

/// True when the authority of a raw `scheme://authority/...` value has userinfo.
fn has_credentials(value: &str) -> bool {
    value
        .split_once("://")
        .is_some_and(|(_, rest)| rest.split('/').next().is_some_and(|a| a.contains('@')))
}

/// Shortens a value for messages and hides credentials.
fn shown(value: &str) -> String {
    let value = match value.split_once("://") {
        Some((s, rest)) if has_credentials(value) => {
            format!(
                "{s}://***@{}",
                rest.split_once('@').map_or(rest, |(_, r)| r)
            )
        }
        _ => value.to_string(),
    };
    value.chars().take(80).collect()
}

/// Runs every rule over `text`. Findings come in line order, file-level ones last.
pub fn lint(text: &str) -> Vec<Finding> {
    let lines = parse_lines(text);
    let mut out = Vec::new();
    let mut hosts = HashSet::new();
    let mut count = 0;
    for line in &lines {
        let LineKind::Server(value) = &line.kind else {
            continue;
        };
        count += 1;
        let mut add = |rule| {
            out.push(Finding {
                rule,
                line: line.number,
                detail: shown(value),
            });
        };
        if has_credentials(value) {
            add(&CREDENTIALS);
        }
        match split_url(value) {
            None => add(&INVALID_URL),
            Some(p) => {
                match p.scheme.as_str() {
                    "https" => {}
                    "http" | "ftp" => add(&INSECURE),
                    _ => add(&UNKNOWN_SCHEME),
                }
                if !hosts.insert(p.authority()) {
                    add(&DUPLICATE_HOST);
                }
            }
        }
        if !has_placeholders(value) {
            add(&MISSING_PLACEHOLDERS);
        }
        if value.ends_with('/') {
            add(&TRAILING_SLASH);
        }
    }
    let file_level = |rule, detail: String| Finding {
        rule,
        line: 0,
        detail,
    };
    if count == 0 {
        out.push(file_level(&COMMENT_ONLY, format!("{} lines", lines.len())));
    } else if count < MIN_SERVERS {
        out.push(file_level(&TOO_FEW, format!("{count} server(s)")));
    }
    out
}

/// Highest severity among `findings`, if any.
pub fn worst(findings: &[Finding]) -> Option<Severity> {
    findings.iter().map(|f| f.rule.severity).max()
}

/// Cleans `text` and returns it. Comments are kept; the rest is normalised:
/// `Server = value` spacing, no trailing slash or whitespace, one blank line at most,
/// repeated URLs dropped, and servers that are invalid, use another scheme or carry
/// credentials removed. Missing placeholders and http use are left for the user.
pub fn fix(text: &str) -> String {
    let mut seen = HashSet::new();
    let mut out = String::new();
    let mut blank = true;
    for line in parse_lines(text) {
        let cleaned = match &line.kind {
            LineKind::Server(value) => {
                let Ok(key) = normalise(value) else { continue };
                if !seen.insert(key) {
                    continue;
                }
                format!("Server = {}", value.trim_end_matches('/'))
            }
            LineKind::Blank => String::new(),
            _ => line.text.trim_end().to_string(),
        };
        if cleaned.is_empty() {
            if blank {
                continue;
            }
            blank = true;
        } else {
            blank = false;
        }
        out.push_str(&cleaned);
        out.push('\n');
    }
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(text: &str) -> Vec<&'static str> {
        lint(text).iter().map(|f| f.rule.id).collect()
    }

    const GOOD: &str = "Server = https://a.example/$repo/os/$arch\nServer = https://b.example/$repo/os/$arch\nServer = https://c.example/$repo/os/$arch\n";

    #[test]
    fn clean_list_has_no_findings() {
        assert!(lint(GOOD).is_empty());
        assert_eq!(worst(&lint(GOOD)), None);
    }

    #[test]
    fn rule_ids_are_unique() {
        let ids: HashSet<_> = RULES.iter().map(|r| r.id).collect();
        assert_eq!(ids.len(), RULES.len());
        assert!(RULES.iter().all(|r| !r.message.is_empty()));
    }

    #[test]
    fn each_rule_fires() {
        let cases: [(&Rule, &str); 9] = [
            (&INSECURE, "Server = http://a.example/$repo/os/$arch\n"),
            (
                &DUPLICATE_HOST,
                "Server = https://a.example/x/$repo/$arch\nServer = https://A.example/y/$repo/$arch\n",
            ),
            (&MISSING_PLACEHOLDERS, "Server = https://a.example/$repo\n"),
            (
                &TRAILING_SLASH,
                "Server = https://a.example/$repo/os/$arch/\n",
            ),
            (&UNKNOWN_SCHEME, "Server = rsync://a.example/$repo/$arch\n"),
            (&CREDENTIALS, "Server = https://u:p@a.example/$repo/$arch\n"),
            (
                &COMMENT_ONLY,
                "# nothing\n#Server = https://a.example/$repo/$arch\n",
            ),
            (&TOO_FEW, "Server = https://a.example/$repo/os/$arch\n"),
            (&INVALID_URL, "Server = not-a-url/$repo/$arch\n"),
        ];
        for (rule, text) in cases {
            assert!(lint(text).iter().any(|f| f.rule == rule), "{}", rule.id);
        }
    }

    #[test]
    fn findings_carry_line_numbers_and_hide_credentials() {
        let text = format!("# c\nServer = https://u:secret@a.example/$repo/$arch\n{GOOD}");
        let f = lint(&text);
        let cred = f.iter().find(|f| f.rule == &CREDENTIALS).unwrap();
        assert_eq!(cred.line, 2);
        assert!(!cred.render().contains("secret"));
        assert!(cred.render().starts_with("L006 error line 2:"));
        assert_eq!(worst(&f), Some(Severity::Error));
    }

    #[test]
    fn empty_file_is_comment_only_at_file_level() {
        let f = lint("");
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].rule.id, f[0].line), ("L007", 0));
        assert!(f[0].render().contains("file:"));
        assert_eq!(ids("Server = https://a/$repo/$arch\n"), ["L008"]);
    }

    #[test]
    fn fix_normalises_and_drops_unsafe_lines() {
        let text = "\n\n# header  \nServer=https://a.example/$repo/os/$arch/  \n\n\n\nServer = https://A.example/$repo/os/$arch\nServer = https://u:p@b.example/$repo/$arch\nServer = rsync://c.example/x\nServer = junk\nServer = http://d.example/$repo/os/$arch\n#Server = https://off.example/x\n\n";
        let fixed = fix(text);
        assert_eq!(
            fixed,
            "# header\nServer = https://a.example/$repo/os/$arch\n\nServer = http://d.example/$repo/os/$arch\n#Server = https://off.example/x\n"
        );
        assert!(!fixed.contains("u:p"));
    }

    #[test]
    fn fix_is_idempotent_and_leaves_clean_text_alone() {
        assert_eq!(fix(GOOD), GOOD);
        let once = fix("Server=https://a.example/$repo/$arch/\n");
        assert_eq!(fix(&once), once);
        assert_eq!(fix("\n  \n"), "");
    }
}
