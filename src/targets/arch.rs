use super::{Common, Defaults, Plan};
use crate::filter::sync::{self, Sort};

const TIER_1: &str = "https://archlinux.org/mirrors/status/tier/1/json/";

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
    /// Minimum sync completion, 0 to 1
    #[arg(long, env = "RAVEN_MIRRORS_COMPLETION", default_value_t = 1.0)]
    pub completion: f64,
    /// Maximum seconds since last sync
    #[arg(long, env = "RAVEN_MIRRORS_MAX_DELAY", default_value_t = 86_400)]
    pub max_delay: i64,
    #[arg(
        long,
        env = "RAVEN_MIRRORS_SORT_MIRRORS_BY",
        default_value = "score_asc"
    )]
    pub sort_mirrors_by: Sort,
    #[arg(
        long,
        env = "RAVEN_MIRRORS_FETCH_FIRST_TIER_ONLY",
        conflicts_with = "mirror_source"
    )]
    pub fetch_first_tier_only: bool,
}

impl Opts {
    pub fn plan(&self) -> Plan {
        let (completion, max_delay, sort) = (self.completion, self.max_delay, self.sort_mirrors_by);
        let mut plan = Defaults {
            name: "arch",
            sources: &["https://archlinux.org/mirrors/status/json/"],
            test: "extra/os/x86_64/extra.files",
            verify: Some("core/os/x86_64/core.db"),
            references: &["https://geo.mirror.pkgbuild.com/"],
        }
        .plan(
            self.common.clone(),
            move |text, paths| sync::parse(text, paths, completion, max_delay, sort),
            |url| format!("Server = {url}$repo/os/$arch"),
        );
        if self.fetch_first_tier_only {
            plan.sources = vec![TIER_1.into()];
        }
        plan
    }
}
