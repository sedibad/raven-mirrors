use super::{Common, Defaults, Paths, Plan};
use crate::country;
use crate::mirror::{Mirror, is_safe, join, parse_base};
use url::Url;

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
    /// Appended to each URL in the output
    #[arg(long, env = "RAVEN_MIRRORS_PATH_TO_RETURN", default_value = "")]
    pub path_to_return: String,
    #[arg(long, env = "RAVEN_MIRRORS_OUTPUT_PREFIX", default_value = "")]
    pub output_prefix: String,
    #[arg(long, env = "RAVEN_MIRRORS_SEPARATOR", default_value = "\t")]
    pub separator: String,
}

/// Each line is a URL, optionally with a country before or after it.
pub fn parse(text: &str, paths: &Paths, separator: &str) -> Result<Vec<Mirror>, String> {
    let url_of = |s: &str| Url::parse(s.trim()).ok().filter(is_safe);
    Ok(text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let parts: Vec<&str> = if separator.is_empty() {
                vec![line]
            } else {
                line.trim().split(separator).collect()
            };
            let (url, code) = match parts.as_slice() {
                [u] => (url_of(u)?, None),
                [a, b] => match url_of(a) {
                    Some(u) => (u, Some(*b)),
                    None => (url_of(b)?, Some(*a)),
                },
                _ => return None,
            };
            // With no test path the URL is itself the file to measure.
            let url = if paths.test.is_empty() {
                url
            } else {
                parse_base(url.as_str())?
            };
            paths.mirror(url, code.and_then(country::find))
        })
        .collect())
}

impl Opts {
    pub fn plan(&self) -> Plan {
        let separator = self.separator.clone();
        let (prefix, suffix) = (self.output_prefix.clone(), self.path_to_return.clone());
        let mut plan = Defaults {
            name: "stdin",
            sources: &[],
            test: "",
            verify: None,
            references: &[],
        }
        .plan(
            self.common.clone(),
            move |text, paths| parse(text, paths, &separator),
            move |url| {
                format!(
                    "{prefix}{}",
                    join(url, &suffix).unwrap_or_else(|| url.clone())
                )
            },
        );
        plan.sources.clear();
        plan
    }
}
