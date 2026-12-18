use super::{Common, Defaults, Paths, Plan};
use crate::country;
use crate::mirror::{Mirror, join, parse_base};
use clap::ValueEnum;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Branch {
    Stable,
    Testing,
    Unstable,
}

impl Branch {
    fn name(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Testing => "testing",
            Self::Unstable => "unstable",
        }
    }
}

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
    #[arg(long, env = "RAVEN_MIRRORS_BRANCH", default_value = "stable")]
    pub branch: Branch,
    #[arg(long, env = "RAVEN_MIRRORS_MAX_DELAY", default_value_t = 86_400)]
    pub max_delay: i64,
}

#[derive(Deserialize)]
struct Entry {
    url: String,
    #[serde(default)]
    country: String,
    #[serde(default)]
    branches: Vec<i8>,
    #[serde(default)]
    protocols: Vec<String>,
    #[serde(default)]
    last_sync: serde_json::Value,
}

/// `last_sync` is "hh:mm" since the last sync; anything else means unknown.
fn seconds(value: &serde_json::Value) -> Option<i64> {
    let (h, m) = value.as_str()?.split_once(':')?;
    h.parse::<u32>()
        .ok()
        .map(i64::from)?
        .checked_mul(3600)?
        .checked_add(i64::from(m.parse::<u32>().ok()?).checked_mul(60)?)
}

pub fn parse(
    text: &str,
    paths: &Paths,
    branch: Branch,
    max_delay: i64,
) -> Result<Vec<Mirror>, String> {
    let list: Vec<Entry> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for e in list {
        let synced = e.branches.get(branch as usize).is_some_and(|&b| b > 0);
        if !synced || !seconds(&e.last_sync).is_some_and(|s| s <= max_delay) {
            continue;
        }
        for protocol in &e.protocols {
            let Some(mut url) = parse_base(&e.url) else {
                continue;
            };
            if url.set_scheme(protocol).is_err() {
                continue;
            }
            let dir = format!("{}/", branch.name());
            let Some(root) = join(&url, &dir) else {
                continue;
            };
            let Some(test_url) = join(&root, &paths.test) else {
                continue;
            };
            let verify_url = paths.verify.as_deref().and_then(|p| join(&root, p));
            out.push(Mirror {
                url,
                test_url,
                verify_url,
                country: country::find(&e.country),
            });
        }
    }
    Ok(out)
}

impl Opts {
    pub fn plan(&self) -> Plan {
        let (branch, max_delay) = (self.branch, self.max_delay);
        Defaults {
            name: "manjaro",
            sources: &["https://repo.manjaro.org/status.json"],
            test: "extra/x86_64/extra.files",
            verify: Some("core/x86_64/core.db"),
            references: &[],
        }
        .plan(
            self.common.clone(),
            move |text, paths| parse(text, paths, branch, max_delay),
            move |url| format!("Server = {url}{}/$repo/$arch", branch.name()),
        )
    }
}
