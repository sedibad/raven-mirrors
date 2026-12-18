//! One file per distribution. Each one turns its options into a `Plan`.
pub mod arch;
pub mod arch4edu;
pub mod archarm;
pub mod archlinuxcn;
pub mod arcolinux;
pub mod artix;
pub mod blackarch;
pub mod cachyos;
pub mod chaotic;
pub mod endeavouros;
pub mod manjaro;
pub mod openbsd;
pub mod rebornos;
pub mod stdin;

use crate::country::Country;
use crate::mirror::Mirror;
use clap::{Args, Subcommand};
use url::Url;

#[derive(Debug, Clone, Args)]
pub struct Common {
    /// URL or file with the mirror list, repeatable; all are merged
    #[arg(
        long,
        alias = "mirror-list-file",
        env = "RAVEN_MIRRORS_MIRROR_SOURCE",
        value_delimiter = ','
    )]
    pub mirror_source: Vec<String>,
    /// File, relative to a mirror, used for the speed test
    #[arg(long, env = "RAVEN_MIRRORS_PATH_TO_TEST")]
    pub path_to_test: Option<String>,
    /// Package database, relative to a mirror, used for verification
    #[arg(long, env = "RAVEN_MIRRORS_PATH_TO_VERIFY")]
    pub path_to_verify: Option<String>,
    #[arg(long, env = "RAVEN_MIRRORS_COMMENT_PREFIX", default_value = "# ")]
    pub comment_prefix: String,
    /// Total time to fetch a list, ms
    #[arg(
        long,
        env = "RAVEN_MIRRORS_FETCH_MIRRORS_TIMEOUT",
        default_value_t = 30_000
    )]
    pub fetch_mirrors_timeout: u64,
    #[arg(
        long,
        env = "RAVEN_MIRRORS_FETCH_MIRRORS_ATTEMPTS",
        default_value_t = 3
    )]
    pub fetch_mirrors_attempts: usize,
}

#[derive(Debug, Clone, Args)]
pub struct ArchName {
    /// Architecture written to the output, "auto" keeps $arch
    #[arg(long, env = "RAVEN_MIRRORS_ARCH", default_value = "auto")]
    pub arch: String,
}

impl ArchName {
    pub fn value(&self) -> String {
        if self.arch == "auto" {
            "$arch".into()
        } else {
            self.arch.clone()
        }
    }
}

/// Test and verify paths every parsed mirror gets.
#[derive(Clone)]
pub struct Paths {
    pub test: String,
    pub verify: Option<String>,
}

impl Paths {
    pub fn mirror(&self, base: Url, country: Option<&'static Country>) -> Option<Mirror> {
        Mirror::new(base, &self.test, self.verify.as_deref(), country)
    }
}

/// Keeps only mirrors that report the newest version in their `state` file.
pub struct StateCheck {
    pub timeout_ms: u64,
    pub concurrency: usize,
}

pub type Parse = Box<dyn Fn(&str) -> Result<Vec<Mirror>, String> + Send + Sync>;
pub type Format = Box<dyn Fn(&Url) -> String + Send + Sync>;

pub struct Plan {
    pub name: &'static str,
    pub common: Common,
    /// Empty means mirrors come from stdin.
    pub sources: Vec<String>,
    /// Trusted official servers to compare databases with.
    pub references: Vec<String>,
    pub paths: Paths,
    pub parse: Parse,
    pub format: Format,
    pub state: Option<StateCheck>,
}

pub struct Defaults {
    pub name: &'static str,
    pub sources: &'static [&'static str],
    pub test: &'static str,
    pub verify: Option<&'static str>,
    pub references: &'static [&'static str],
}

impl Defaults {
    pub fn plan(
        self,
        common: Common,
        parse: impl Fn(&str, &Paths) -> Result<Vec<Mirror>, String> + Send + Sync + 'static,
        format: impl Fn(&Url) -> String + Send + Sync + 'static,
    ) -> Plan {
        let paths = Paths {
            test: common
                .path_to_test
                .clone()
                .unwrap_or_else(|| self.test.into()),
            verify: common
                .path_to_verify
                .clone()
                .or_else(|| self.verify.map(Into::into)),
        };
        let sources = if common.mirror_source.is_empty() {
            self.sources.iter().map(|s| s.to_string()).collect()
        } else {
            common.mirror_source.clone()
        };
        let parse_paths = paths.clone();
        Plan {
            name: self.name,
            common,
            sources,
            references: self.references.iter().map(|s| s.to_string()).collect(),
            paths,
            parse: Box::new(move |text| parse(text, &parse_paths)),
            format: Box::new(format),
            state: None,
        }
    }
}

/// Value of a `Server = ...` line, optionally also when commented out.
pub fn server_value(line: &str, commented: bool) -> Option<&str> {
    let line = line.trim();
    let line = if commented {
        line.trim_start_matches(['#', ' '])
    } else {
        line
    };
    let line = line.strip_prefix("Global ").unwrap_or(line);
    let (key, value) = line.split_once('=')?;
    (key.trim() == "Server").then(|| value.trim())
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Arch Linux
    Arch(arch::Opts),
    /// BlackArch
    #[command(name = "blackarch")]
    BlackArch(blackarch::Opts),
    /// Artix
    Artix(artix::Opts),
    /// Arch Linux ARM
    Archarm(archarm::Opts),
    /// Arch Linux CN
    #[command(name = "archlinuxcn")]
    ArchCn(archlinuxcn::Opts),
    /// arch4edu
    #[command(name = "arch4edu")]
    Arch4edu(arch4edu::Opts),
    /// ArcoLinux
    #[command(name = "arcolinux")]
    ArcoLinux(arcolinux::Opts),
    /// CachyOS
    #[command(name = "cachyos")]
    CachyOs(cachyos::Opts),
    /// Chaotic-AUR
    #[command(name = "chaotic-aur")]
    Chaotic(chaotic::Opts),
    /// EndeavourOS
    #[command(name = "endeavouros")]
    EndeavourOs(endeavouros::Opts),
    /// Manjaro
    Manjaro(manjaro::Opts),
    /// OpenBSD
    #[command(name = "openbsd")]
    OpenBsd(openbsd::Opts),
    /// RebornOS
    #[command(name = "rebornos")]
    RebornOs(rebornos::Opts),
    /// Your own list from stdin, one URL per line with optional country
    Stdin(stdin::Opts),
    /// Restore the file that the last --save replaced
    Rollback { file: std::path::PathBuf },
    /// Check the system and an existing mirrorlist for problems
    Doctor,
    /// Show what changed between two mirrorlists
    Compare {
        old: std::path::PathBuf,
        new: std::path::PathBuf,
    },
    /// Lint a mirrorlist, optionally printing a cleaned version
    Lint {
        file: std::path::PathBuf,
        /// Print the fixed list instead of the findings
        #[arg(long)]
        fix: bool,
    },
    /// Turn a mirrorlist, reflector or rankmirrors output into clean Server lines
    Import {
        file: std::path::PathBuf,
        /// Also take servers that are commented out
        #[arg(long)]
        include_disabled: bool,
    },
    /// Explain one mirror: DNS, TCP connect times, latency, jitter and loss
    Probe { url: String },
    /// Write a systemd service and timer that re-rank the mirrors on a schedule
    Timer {
        /// Distribution subcommand to run, such as arch
        distro: String,
        /// File the ranked list is saved to
        #[arg(long)]
        output: String,
        /// systemd calendar expression
        #[arg(long, default_value = "weekly")]
        calendar: String,
        /// Where the unit files go
        #[arg(long, default_value = crate::tools::systemd::DEFAULT_UNIT_DIR)]
        dir: std::path::PathBuf,
        /// Show what would be written and change nothing
        #[arg(long)]
        dry_run: bool,
        /// Path of the raven-mirrors binary the unit runs, default is this one
        #[arg(long)]
        binary: Option<String>,
        /// Options passed on to raven-mirrors, after --
        #[arg(last = true)]
        extra: Vec<String>,
    },
    /// Write a pacman hook that re-ranks after pacman-mirrorlist upgrades
    Hook {
        /// Distribution subcommand to run, such as arch
        distro: String,
        /// File the ranked list is saved to
        #[arg(long)]
        output: String,
        /// Where the hook goes
        #[arg(long, default_value = crate::tools::hook::DEFAULT_HOOK_DIR)]
        dir: std::path::PathBuf,
        /// Show what would be written and change nothing
        #[arg(long)]
        dry_run: bool,
        /// Path of the raven-mirrors binary the unit runs, default is this one
        #[arg(long)]
        binary: Option<String>,
        /// Options passed on to raven-mirrors, after --
        #[arg(last = true)]
        extra: Vec<String>,
    },
    /// Carry your Server lines from a mirrorlist into its fresh .pacnew file
    MergePacnew {
        list: std::path::PathBuf,
        /// Show the result and change nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Show what past runs learned about each mirror
    History {
        /// Most mirrors to show
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Print an annotated example configuration file
    ConfigExample,
    /// Print shell completions, or install them with --install
    Completions {
        /// Shell, taken from $SHELL when left out
        shell: Option<clap_complete::Shell>,
        /// Write the script where the shell loads completions from
        #[arg(long)]
        install: bool,
    },
    /// Print the man page, or write all pages into a directory
    Man {
        /// Directory for the pages, such as /usr/share/man/man1
        #[arg(long)]
        write: Option<std::path::PathBuf>,
    },
}

impl Command {
    pub fn plan(&self) -> Option<Plan> {
        Some(match self {
            Self::Arch(o) => o.plan(),
            Self::BlackArch(o) => o.plan(),
            Self::Artix(o) => o.plan(),
            Self::Archarm(o) => o.plan(),
            Self::ArchCn(o) => o.plan(),
            Self::Arch4edu(o) => o.plan(),
            Self::ArcoLinux(o) => o.plan(),
            Self::CachyOs(o) => o.plan(),
            Self::Chaotic(o) => o.plan(),
            Self::EndeavourOs(o) => o.plan(),
            Self::Manjaro(o) => o.plan(),
            Self::OpenBsd(o) => o.plan(),
            Self::RebornOs(o) => o.plan(),
            Self::Stdin(o) => o.plan(),
            Self::Rollback { .. }
            | Self::Doctor
            | Self::Compare { .. }
            | Self::Lint { .. }
            | Self::Import { .. }
            | Self::Probe { .. }
            | Self::Timer { .. }
            | Self::Hook { .. }
            | Self::MergePacnew { .. }
            | Self::History { .. }
            | Self::ConfigExample
            | Self::Completions { .. }
            | Self::Man { .. } => return None,
        })
    }
}

#[cfg(test)]
mod tests;
