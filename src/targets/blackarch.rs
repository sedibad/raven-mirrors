use super::{ArchName, Common, Defaults, Paths, Plan, server_value};
use crate::country;
use crate::mirror::{Mirror, parse_base};

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
    #[command(flatten)]
    pub arch: ArchName,
}

/// Accepts both `CC|url|name` (mirror.lst) and pacman `Server =` lines.
pub fn parse(text: &str, paths: &Paths) -> Result<Vec<Mirror>, String> {
    Ok(text
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let (code, url) = if let Some(url) = server_value(line, true) {
                (None, url)
            } else if line.starts_with('#') {
                return None;
            } else {
                let mut parts = line.split('|');
                (parts.next(), parts.next()?)
            };
            let base = parse_base(&url.replace("$repo/os/$arch", ""))?;
            paths.mirror(base, code.and_then(country::find))
        })
        .collect())
}

impl Opts {
    pub fn plan(&self) -> Plan {
        let arch = self.arch.value();
        Defaults {
            name: "blackarch",
            sources: &[
                "https://raw.githubusercontent.com/BlackArch/blackarch/master/mirror/mirror.lst",
                "https://blackarch.org/blackarch-mirrorlist",
            ],
            test: "blackarch/os/x86_64/blackarch.files",
            verify: Some("blackarch/os/x86_64/blackarch.db"),
            references: &[
                "https://blackarch.org/blackarch/",
                "https://www.blackarch.org/blackarch/",
            ],
        }
        .plan(self.common.clone(), parse, move |url| {
            format!("Server = {url}$repo/os/{arch}")
        })
    }
}
