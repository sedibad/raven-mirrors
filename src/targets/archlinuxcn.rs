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
            name: "archlinuxcn",
            sources: &["https://raw.githubusercontent.com/archlinuxcn/mirrorlist-repo/master/archlinuxcn-mirrorlist"],
            test: "x86_64/archlinuxcn.files",
            verify: Some("x86_64/archlinuxcn.db"),
            references: &["https://repo.archlinuxcn.org/"],
        }
        .plan(
            self.common.clone(),
            |text, paths| {
                Ok(text
                    .lines()
                    .filter_map(|l| server_value(l, true))
                    .filter_map(|u| paths.mirror(parse_base(&u.replace("$arch", ""))?, None))
                    .collect())
            },
            move |url| format!("Server = {url}{arch}"),
        )
    }
}
