use super::{Common, Defaults, Paths, Plan};
use crate::country;
use crate::mirror::{Mirror, parse_base};

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
}

/// Each line is `url   City, Country`.
pub fn parse(text: &str, paths: &Paths) -> Result<Vec<Mirror>, String> {
    Ok(text
        .lines()
        .filter_map(|line| {
            let (url, place) = line.trim().split_once(char::is_whitespace)?;
            let place = place.trim();
            let name = if place.ends_with("The Netherlands") {
                "NL"
            } else {
                place.rsplit(',').next().unwrap_or(place)
            };
            paths.mirror(parse_base(url)?, country::find(name))
        })
        .collect())
}

impl Opts {
    pub fn plan(&self) -> Plan {
        Defaults {
            name: "openbsd",
            sources: &["https://ftp.openbsd.org/pub/OpenBSD/ftplist"],
            test: "snapshots/ports.tar.gz",
            verify: None,
            references: &[],
        }
        .plan(self.common.clone(), parse, |url| url.to_string())
    }
}
