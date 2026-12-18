use super::{Common, Defaults, Plan, server_value};
use crate::mirror::parse_base;

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
}

impl Opts {
    pub fn plan(&self) -> Plan {
        Defaults {
            name: "rebornos",
            sources: &["https://raw.githubusercontent.com/RebornOS-Team/rebornos-mirrorlist/main/reborn-mirrorlist"],
            test: "Reborn-OS.files",
            verify: Some("Reborn-OS.db"),
            references: &[],
        }
        .plan(
            self.common.clone(),
            |text, paths| {
                Ok(text
                    .lines()
                    .filter_map(|l| server_value(l, false))
                    .filter_map(|u| paths.mirror(parse_base(u)?, None))
                    .collect())
            },
            |url| format!("Server = {}", url.as_str().trim_end_matches('/')),
        )
    }
}
