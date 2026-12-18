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
            name: "arch4edu",
            sources: &["https://raw.githubusercontent.com/arch4edu/mirrorlist/refs/heads/master/mirrorlist.arch4edu"],
            test: "x86_64/arch4edu.files",
            verify: Some("x86_64/arch4edu.db"),
            references: &[],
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
