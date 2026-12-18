use super::{ArchName, Common, Defaults, Paths, Plan, server_value};
use crate::country::{self, Country};
use crate::mirror::{Mirror, parse_base};
use serde::Deserialize;

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
    #[command(flatten)]
    pub arch: ArchName,
    /// Maximum seconds since last sync, JSON source only
    #[arg(long, env = "RAVEN_MIRRORS_MAX_DELAY", default_value_t = 10_000)]
    pub max_delay: i64,
}

#[derive(Deserialize)]
struct Api {
    mirrors: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    url: String,
    #[serde(default)]
    country_code: String,
    delay_seconds: Option<i64>,
    overall_status: Option<String>,
}

fn known(code: &str) -> Option<&'static Country> {
    (!code.eq_ignore_ascii_case("GLOBAL"))
        .then(|| country::find(code))
        .flatten()
}

/// Dashboard JSON if it parses, otherwise a mirrorlist with `code=XX` comments.
pub fn parse(text: &str, paths: &Paths, max_delay: i64) -> Result<Vec<Mirror>, String> {
    if let Ok(api) = serde_json::from_str::<Api>(text) {
        return Ok(api
            .mirrors
            .into_iter()
            .filter(|e| e.overall_status.as_deref() != Some("error"))
            .filter(|e| e.delay_seconds.is_none_or(|d| d <= max_delay))
            .filter_map(|e| paths.mirror(parse_base(&e.url)?, known(&e.country_code)))
            .collect());
    }
    let mut current = None;
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('#') {
            if let Some(code) = line
                .split_whitespace()
                .find_map(|t| t.strip_prefix("code="))
            {
                current = known(code);
            }
        } else if let Some(url) = server_value(line, false) {
            let base = parse_base(&url.replace("$arch/$repo", ""));
            out.extend(base.and_then(|b| paths.mirror(b, current)));
        }
    }
    Ok(out)
}

impl Opts {
    pub fn plan(&self) -> Plan {
        let arch = self.arch.value();
        let max_delay = self.max_delay;
        Defaults {
            name: "cachyos",
            sources: &["https://cachyos.org/archlinuxmirrorlist/api/cachyos-mirrors"],
            test: "x86_64/cachyos/cachyos.files",
            verify: Some("x86_64/cachyos/cachyos.db"),
            references: &["https://cdn77.cachyos.org/repo/"],
        }
        .plan(
            self.common.clone(),
            move |text, paths| parse(text, paths, max_delay),
            move |url| format!("Server = {url}{arch}/$repo"),
        )
    }
}
