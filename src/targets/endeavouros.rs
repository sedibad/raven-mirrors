use super::{Common, Defaults, Paths, Plan, StateCheck, server_value};
use crate::country;
use crate::mirror::{Mirror, parse_base};

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
    #[arg(
        long,
        env = "RAVEN_MIRRORS_VERSION_MIRROR_TIMEOUT",
        default_value_t = 3000
    )]
    pub version_mirror_timeout: u64,
    #[arg(
        long,
        env = "RAVEN_MIRRORS_VERSION_MIRROR_CONCURRENCY",
        default_value_t = 40
    )]
    pub version_mirror_concurrency: usize,
}

/// Countries come from `## Germany` headings.
pub fn parse(text: &str, paths: &Paths) -> Result<Vec<Mirror>, String> {
    let mut current = None;
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("## ") {
            current = country::find(name);
        } else if let Some(url) = server_value(line, false) {
            let base = parse_base(&url.replace("$repo/$arch", ""));
            out.extend(base.and_then(|b| paths.mirror(b, current)));
        }
    }
    Ok(out)
}

impl Opts {
    pub fn plan(&self) -> Plan {
        let mut plan = Defaults {
            name: "endeavouros",
            sources: &["https://raw.githubusercontent.com/endeavouros-team/PKGBUILDS/master/endeavouros-mirrorlist/endeavouros-mirrorlist"],
            test: "endeavouros/x86_64/endeavouros.files",
            verify: Some("endeavouros/x86_64/endeavouros.db"),
            references: &[],
        }
        .plan(self.common.clone(), parse, |url| format!("Server = {url}$repo/$arch"));
        plan.state = Some(StateCheck {
            timeout_ms: self.version_mirror_timeout,
            concurrency: self.version_mirror_concurrency.max(1),
        });
        plan
    }
}
