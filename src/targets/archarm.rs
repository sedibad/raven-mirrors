use super::{ArchName, Common, Defaults, Plan, server_value};
use crate::mirror::parse_base;

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
    #[command(flatten)]
    pub arch: ArchName,
}

impl Opts {
    pub fn plan(&self) -> Plan {
        let arch = self.arch.value();
        Defaults {
            name: "archarm",
            sources: &["https://raw.githubusercontent.com/archlinuxarm/PKGBUILDs/master/core/pacman-mirrorlist/mirrorlist"],
            test: "aarch64/extra/extra.files",
            verify: Some("aarch64/core/core.db"),
            references: &[],
        }
        .plan(
            self.common.clone(),
            |text, paths| {
                Ok(text
                    .lines()
                    .filter_map(|l| server_value(l, true))
                    .filter_map(|u| paths.mirror(parse_base(&u.replace("$arch/$repo", ""))?, None))
                    .collect())
            },
            move |url| format!("Server = {url}{arch}/$repo"),
        )
    }
}
