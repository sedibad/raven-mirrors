use super::{Common, Defaults, Plan};
use crate::filter::sync::{self, Sort};

const TIER_1: &str = "https://status.artixlinux.org/mirrors/status/tier/1/json/";

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
    #[arg(long, env = "RAVEN_MIRRORS_COMPLETION", default_value_t = 1.0)]
    pub completion: f64,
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
            name: "artix",
            sources: &["https://status.artixlinux.org/mirrors/status/json/"],
            test: "world/os/x86_64/world.files",
            verify: Some("system/os/x86_64/system.db"),
            references: &[],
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
