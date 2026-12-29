use crate::profile::Profile;
use crate::targets::Command;
use clap::{Parser, ValueEnum};

/// How the final list is ordered.
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum RankBy {
    /// Weighted mix of speed, latency, stability, freshness and past reliability
    Score,
    /// Download speed only
    Speed,
}

/// What to do about the detached signature of each mirror's database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum SignatureMode {
    /// Do not look at signatures
    Off,
    /// Check them, drop mirrors with a bad signature, only report missing ones
    Warn,
    /// Drop every mirror whose database is not signed by a key in the keyring
    Require,
}

#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum Protocol {
    Http,
    Https,
}

fn positive(s: &str) -> Result<usize, String> {
    match s.parse() {
        Ok(0) => Err("value must be at least 1".into()),
        Ok(n) => Ok(n),
        Err(e) => Err(format!("{e}")),
    }
}

/// Rank mirrors by speed, then verify they are genuine and fresh.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    #[command(subcommand)]
    pub target: Command,
    #[command(flatten)]
    pub options: Options,
}

#[derive(Debug, Clone, clap::Args)]
pub struct Options {
    /// Allowed protocols, repeatable. Plain http is off unless asked for.
    #[arg(
        long = "protocol",
        env = "RAVEN_MIRRORS_PROTOCOL",
        value_delimiter = ',',
        default_value = "https"
    )]
    pub protocols: Vec<Protocol>,
    /// Settings for the kind of network: normal, fast, vpn or weak. Options you set yourself win.
    #[arg(
        long,
        env = "RAVEN_MIRRORS_PROFILE",
        value_enum,
        default_value_t = Profile::Normal
    )]
    pub profile: Profile,
    /// Connect and header timeout per mirror, ms
    #[arg(long, env = "RAVEN_MIRRORS_PER_MIRROR_TIMEOUT", default_value_t = 3000)]
    pub per_mirror_timeout: u64,
    /// Minimum download time per measurement, ms
    #[arg(long, env = "RAVEN_MIRRORS_MIN_PER_MIRROR", default_value_t = 300)]
    pub min_per_mirror: u64,
    /// Maximum download time per measurement, ms
    #[arg(long, env = "RAVEN_MIRRORS_MAX_PER_MIRROR", default_value_t = 1000)]
    pub max_per_mirror: u64,
    /// Minimum bytes for a valid measurement
    #[arg(
        long,
        env = "RAVEN_MIRRORS_MIN_BYTES_PER_MIRROR",
        default_value_t = 70_000
    )]
    pub min_bytes_per_mirror: usize,
    /// Maximum bytes per measurement, 0 means unlimited
    #[arg(
        long,
        env = "RAVEN_MIRRORS_MAX_BYTES_PER_MIRROR",
        default_value_t = 10_000_000
    )]
    pub max_bytes_per_mirror: usize,
    /// Stop early once relative speed jitter is at most this
    #[arg(long, env = "RAVEN_MIRRORS_EPS", default_value_t = 0.0625)]
    pub eps: f64,
    /// Number of recent chunks used for the jitter check, 0 disables it
    #[arg(long, env = "RAVEN_MIRRORS_EPS_CHECKS", default_value_t = 40)]
    pub eps_checks: usize,
    #[arg(long, env = "RAVEN_MIRRORS_CONCURRENCY", default_value_t = 16, value_parser = positive)]
    pub concurrency: usize,
    #[arg(long, env = "RAVEN_MIRRORS_CONCURRENCY_FOR_UNLABELED", default_value_t = 40, value_parser = positive)]
    pub concurrency_for_unlabeled: usize,
    /// Comma separated country codes to skip, ZZ means unknown country
    #[arg(
        long,
        env = "RAVEN_MIRRORS_EXCLUDE_COUNTRIES",
        value_delimiter = ',',
        conflicts_with = "include_countries"
    )]
    pub exclude_countries: Vec<String>,
    /// Comma separated country codes to keep, ZZ means unknown country
    #[arg(long, env = "RAVEN_MIRRORS_INCLUDE_COUNTRIES", value_delimiter = ',')]
    pub include_countries: Vec<String>,
    #[arg(
        long,
        env = "RAVEN_MIRRORS_COUNTRY_NEIGHBORS_PER_COUNTRY",
        default_value_t = 3
    )]
    pub country_neighbors_per_country: usize,
    #[arg(
        long,
        env = "RAVEN_MIRRORS_COUNTRY_TEST_MIRRORS_PER_COUNTRY",
        default_value_t = 3
    )]
    pub country_test_mirrors_per_country: usize,
    #[arg(
        long,
        env = "RAVEN_MIRRORS_TOP_MIRRORS_NUMBER_TO_RETEST",
        default_value_t = 8
    )]
    pub top_mirrors_number_to_retest: usize,
    /// Sequential retest rounds, the median is used
    #[arg(long, env = "RAVEN_MIRRORS_RETEST_ROUNDS", default_value_t = 3, value_parser = positive)]
    pub retest_rounds: usize,
    #[arg(long, env = "RAVEN_MIRRORS_MAX_MIRRORS_TO_OUTPUT", value_parser = positive)]
    pub max_mirrors_to_output: Option<usize>,
    /// How many of the fastest mirrors to verify and output, 0 means all
    #[arg(long, env = "RAVEN_MIRRORS_VERIFY_TOP", default_value_t = 10)]
    pub verify_top: usize,
    /// Allowed age gap behind the newest database, hours
    #[arg(long, env = "RAVEN_MIRRORS_MAX_DB_LAG", default_value_t = 24)]
    pub max_db_lag: u64,
    /// Trusted base URL to compare databases with, replaces the built-in one
    #[arg(long, env = "RAVEN_MIRRORS_REFERENCE")]
    pub reference: Option<String>,
    /// Fail if the trusted reference cannot be read
    #[arg(long, env = "RAVEN_MIRRORS_STRICT_REFERENCE")]
    pub strict_reference: bool,
    /// Skip database verification
    #[arg(
        long,
        env = "RAVEN_MIRRORS_NO_VERIFY",
        conflicts_with = "strict_reference"
    )]
    pub no_verify: bool,
    /// Do not use or write the cached mirror list
    #[arg(long, env = "RAVEN_MIRRORS_NO_CACHE")]
    pub no_cache: bool,
    /// Save the result atomically, keeping a backup of the old file
    #[arg(long = "save", env = "RAVEN_MIRRORS_SAVE")]
    pub save: Option<std::path::PathBuf>,
    #[arg(long, env = "RAVEN_MIRRORS_ALLOW_ROOT")]
    pub allow_root: bool,
    #[arg(long, env = "RAVEN_MIRRORS_DISABLE_COMMENTS")]
    pub disable_comments: bool,
    #[arg(long, env = "RAVEN_MIRRORS_DISABLE_COMMENTS_IN_FILE")]
    pub disable_comments_in_file: bool,
    /// Configuration file, instead of the standard places
    #[arg(long, env = "RAVEN_MIRRORS_CONFIG")]
    pub config: Option<std::path::PathBuf>,
    /// Ignore every configuration file
    #[arg(long, env = "RAVEN_MIRRORS_NO_CONFIG", conflicts_with = "config")]
    pub no_config: bool,
    /// Colours and live progress: auto, always or never
    #[arg(long, env = "RAVEN_MIRRORS_COLOR", value_enum, default_value = "auto")]
    pub color: crate::ui::ColorMode,
    /// At most this many mirrors from one operator in the list, 0 for no limit
    #[arg(long, env = "RAVEN_MIRRORS_MAX_PER_OPERATOR", default_value_t = 3)]
    pub max_per_operator: usize,
    /// Order of the final list
    #[arg(
        long,
        env = "RAVEN_MIRRORS_RANK_BY",
        value_enum,
        default_value = "score"
    )]
    pub rank_by: RankBy,
    /// Print a run report: text, json, csv or markdown (to stderr unless --report-file)
    #[arg(long, env = "RAVEN_MIRRORS_REPORT")]
    pub report: Option<String>,
    /// Write the report to this file
    #[arg(long, env = "RAVEN_MIRRORS_REPORT_FILE", requires = "report")]
    pub report_file: Option<std::path::PathBuf>,
    /// Do not read or update the per-mirror history
    #[arg(long, env = "RAVEN_MIRRORS_NO_HISTORY")]
    pub no_history: bool,
    /// When every test fails, print the untested list (never saved, exit code stays non-zero)
    #[arg(long, env = "RAVEN_MIRRORS_ALLOW_UNTESTED_FALLBACK")]
    pub allow_untested_fallback: bool,
    /// Check the detached signature of each database with gpgv (Arch and BlackArch do not sign theirs)
    #[arg(
        long,
        env = "RAVEN_MIRRORS_SIGNATURES",
        value_enum,
        default_value = "off"
    )]
    pub signatures: SignatureMode,
    /// Keyring for --signatures, default is the pacman keyring
    #[arg(long, env = "RAVEN_MIRRORS_KEYRING")]
    pub keyring: Option<std::path::PathBuf>,
    /// Drop a mirror when this share of the reference packages is missing or older, percent, 0 for off
    #[arg(
        long,
        env = "RAVEN_MIRRORS_MAX_PACKAGE_LAG",
        default_value_t = 25,
        value_parser = clap::value_parser!(u8).range(0..=100)
    )]
    pub max_package_lag: u8,
    /// Use only IPv4 or only IPv6 for every request
    #[arg(
        long,
        env = "RAVEN_MIRRORS_IP_FAMILY",
        value_enum,
        default_value = "auto"
    )]
    pub ip_family: crate::net::family::Family,
    /// Keep mirrors whose name resolves to a private, loopback or link-local address
    #[arg(long, env = "RAVEN_MIRRORS_ALLOW_PRIVATE_ADDRESSES")]
    pub allow_private_addresses: bool,
}

impl Options {
    pub fn allows_country(&self, code: Option<&str>) -> bool {
        let code = code.unwrap_or("ZZ");
        let has = |list: &[String]| list.iter().any(|c| c.trim().eq_ignore_ascii_case(code));
        !has(&self.exclude_countries)
            && (self.include_countries.is_empty() || has(&self.include_countries))
    }

    pub fn check(&self) -> Result<(), String> {
        if self.max_bytes_per_mirror > 0 && self.max_bytes_per_mirror < self.min_bytes_per_mirror {
            return Err(
                "--max-bytes-per-mirror must be 0 or at least --min-bytes-per-mirror".into(),
            );
        }
        if let Some(name) = &self.report
            && crate::report::Format::parse(name).is_none()
        {
            return Err("--report must be text, json, csv or markdown".into());
        }
        if !self.eps.is_finite() || self.eps < 0.0 {
            return Err("--eps must be a non-negative number".into());
        }
        Ok(())
    }
}

/// Builds options the same way the binary does.
#[cfg(test)]
pub fn options(args: &[&str]) -> Options {
    let mut all = vec!["raven-mirrors"];
    all.extend_from_slice(args);
    all.push("stdin");
    Cli::parse_from(all).options
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn country_filters() {
        let o = options(&["--exclude-countries", "us,ZZ"]);
        assert!(
            !o.allows_country(Some("US"))
                && !o.allows_country(None)
                && o.allows_country(Some("IN"))
        );
        let o = options(&["--include-countries", "IN"]);
        assert!(o.allows_country(Some("IN")) && !o.allows_country(None));
    }
}
