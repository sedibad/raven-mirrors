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

/// Countries come from headings like `# Australia (AU)`.
pub fn parse(text: &str, paths: &Paths) -> Result<Vec<Mirror>, String> {
    let mut current = None;
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(url) = server_value(line, true) {
            let base = parse_base(&url.replace("$repo/$arch", ""));
            out.extend(base.and_then(|b| paths.mirror(b, current)));
        } else if let Some((_, code)) = line
            .strip_prefix('#')
            .and_then(|l| l.strip_suffix(')'))
            .and_then(|l| l.rsplit_once('('))
            && code.len() == 2
            && code.bytes().all(|b| b.is_ascii_uppercase())
        {
            current = country::find(code);
        }
    }
    Ok(out)
}

impl Opts {
    pub fn plan(&self) -> Plan {
        let arch = self.arch.value();
        Defaults {
            name: "chaotic-aur",
            sources: &[
                "https://gitlab.com/chaotic-aur/pkgbuilds/-/raw/main/chaotic-mirrorlist/mirrorlist",
            ],
            test: "chaotic-aur/x86_64/chaotic-aur.files",
            verify: Some("chaotic-aur/x86_64/chaotic-aur.db"),
            references: &["https://cdn-mirror.chaotic.cx/"],
        }
        .plan(self.common.clone(), parse, move |url| {
            format!("Server = {url}$repo/{arch}")
        })
    }
}
