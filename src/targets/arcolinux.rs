use super::{Common, Defaults, Plan, server_value};
use crate::mirror::{Mirror, is_safe, join, parse_base};
use url::Url;

const GITLAB: &str = "$repo/-/raw/main/$arch";
const PLAIN: &str = "$repo/$arch";

#[derive(Debug, clap::Args)]
pub struct Opts {
    #[command(flatten)]
    pub common: Common,
    /// Speed test file for GitLab hosted mirrors
    #[arg(
        long,
        env = "RAVEN_MIRRORS_GITLAB_PATH_TO_TEST",
        default_value = "arcolinux_repo_3party/-/raw/main/x86_64/arcolinux_repo_3party.files"
    )]
    pub gitlab_path_to_test: String,
}

impl Opts {
    pub fn plan(&self) -> Plan {
        let gitlab = self.gitlab_path_to_test.clone();
        Defaults {
            name: "arcolinux",
            sources: &["https://raw.githubusercontent.com/arcolinux/arcolinux-mirrorlist/refs/heads/master/etc/pacman.d/arcolinux-mirrorlist"],
            test: "arcolinux_repo_3party/x86_64/arcolinux_repo_3party.files",
            verify: None,
            references: &[],
        }
        .plan(
            self.common.clone(),
            move |text, paths| {
                Ok(text
                    .lines()
                    .filter_map(|l| server_value(l, false))
                    .filter_map(|raw| {
                        // The listed URL keeps its placeholders; tests use the stripped base.
                        let url = Url::parse(raw).ok().filter(is_safe)?;
                        let (base, test, db) = match raw.strip_suffix(GITLAB) {
                            Some(base) => {
                                let test = gitlab.clone();
                                let db = test.replace(".files", ".db");
                                (base, test, db)
                            }
                            None => {
                                let base = raw.strip_suffix(PLAIN).unwrap_or(raw);
                                (base, paths.test.clone(), paths.test.replace(".files", ".db"))
                            }
                        };
                        let base = parse_base(base)?;
                        let test_url = join(&base, &test)?;
                        let verify_url = join(&base, paths.verify.as_deref().unwrap_or(&db));
                        Some(Mirror { url, test_url, verify_url, country: None })
                    })
                    .collect())
            },
            |url| format!("Server = {url}"),
        )
    }
}
