//! Named bundles of timing and concurrency settings for different networks.
use clap::ValueEnum;
use std::time::Duration;

/// What kind of network the run is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Profile {
    /// The built-in defaults, for an ordinary connection
    #[default]
    Normal,
    /// Good connection: strict about speed, drops slow mirrors early
    Fast,
    /// Behind a VPN: fewer parallel tests, more time per mirror
    Vpn,
    /// Weak or unstable network: few parallel tests, long waits, small samples
    Weak,
}

/// Option name (without the dashes) and the value the profile gives it.
pub type Setting = (&'static str, &'static str);

impl Profile {
    pub fn settings(self) -> &'static [Setting] {
        match self {
            Self::Normal => &[],
            Self::Fast => &[
                ("per-mirror-timeout", "2000"),
                ("min-bytes-per-mirror", "200000"),
                ("concurrency", "24"),
                ("concurrency-for-unlabeled", "60"),
            ],
            Self::Vpn => &[
                ("per-mirror-timeout", "8000"),
                ("min-per-mirror", "1500"),
                ("max-per-mirror", "4000"),
                ("min-bytes-per-mirror", "30000"),
                ("concurrency", "8"),
                ("concurrency-for-unlabeled", "12"),
            ],
            Self::Weak => &[
                ("per-mirror-timeout", "15000"),
                ("min-per-mirror", "2500"),
                ("max-per-mirror", "8000"),
                ("min-bytes-per-mirror", "20000"),
                ("max-bytes-per-mirror", "5000000"),
                ("concurrency", "4"),
                ("concurrency-for-unlabeled", "6"),
            ],
        }
    }

    /// Total time to download one mirror's package database for verification.
    /// A slow line needs far longer than 30 seconds for a large database.
    pub fn verify_timeout(self) -> Duration {
        Duration::from_secs(match self {
            Self::Normal | Self::Fast => 30,
            Self::Vpn => 90,
            Self::Weak => 240,
        })
    }

    /// Least time (ms) and attempts to fetch a mirror list. The list options belong to each
    /// target and cannot be set from here, so the profile only raises them, never lowers.
    pub fn list_fetch_floor(self) -> (u64, usize) {
        match self {
            Self::Normal | Self::Fast => (0, 0),
            Self::Vpn => (60_000, 3),
            Self::Weak => (120_000, 4),
        }
    }

    /// Command line words for every setting the user did not choose themselves.
    pub fn args(self, chosen: &dyn Fn(&str) -> bool) -> Vec<String> {
        self.settings()
            .iter()
            .filter(|(name, _)| !chosen(name))
            .flat_map(|(name, value)| [format!("--{name}"), (*value).to_string()])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slower_networks_get_more_time_everywhere() {
        use Profile::{Fast, Normal, Vpn, Weak};
        assert_eq!(Normal.verify_timeout(), Fast.verify_timeout());
        assert!(Vpn.verify_timeout() > Normal.verify_timeout());
        assert!(Weak.verify_timeout() > Vpn.verify_timeout());
        assert_eq!(Normal.list_fetch_floor(), (0, 0));
        assert!(Weak.list_fetch_floor().0 > Vpn.list_fetch_floor().0);
        assert!(
            Vpn.list_fetch_floor().0 > 30_000,
            "must beat the 30 s default"
        );
    }

    #[test]
    fn normal_changes_nothing() {
        assert!(Profile::Normal.args(&|_| false).is_empty());
    }

    #[test]
    fn chosen_options_are_left_alone() {
        let args = Profile::Vpn.args(&|name| name == "concurrency");
        assert!(!args.contains(&"--concurrency".to_string()));
        assert!(args.contains(&"--per-mirror-timeout".to_string()));
    }

    #[test]
    fn weaker_profiles_are_gentler_than_normal_and_ordered() {
        let value = |p: Profile, name: &str| -> u64 {
            p.settings()
                .iter()
                .find(|(n, _)| *n == name)
                .map_or(0, |(_, v)| v.parse().unwrap_or(0))
        };
        assert!(value(Profile::Weak, "concurrency") < value(Profile::Vpn, "concurrency"));
        assert!(
            value(Profile::Weak, "per-mirror-timeout") > value(Profile::Vpn, "per-mirror-timeout")
        );
        assert!(value(Profile::Vpn, "concurrency") < 16);
        assert!(value(Profile::Fast, "concurrency") > 16);
    }

    #[test]
    fn every_setting_is_accepted_by_the_real_command_line() {
        use crate::cli::Cli;
        use clap::Parser;
        for profile in [Profile::Fast, Profile::Vpn, Profile::Weak] {
            let mut argv = vec!["raven-mirrors".to_string()];
            argv.extend(profile.args(&|_| false));
            argv.push("arch".into());
            assert!(Cli::try_parse_from(&argv).is_ok(), "{profile:?}");
        }
    }

    #[test]
    fn min_stays_below_max_in_every_profile() {
        for profile in [Profile::Fast, Profile::Vpn, Profile::Weak] {
            let get = |name: &str| {
                profile
                    .settings()
                    .iter()
                    .find(|(n, _)| *n == name)
                    .and_then(|(_, v)| v.parse::<u64>().ok())
            };
            if let (Some(min), Some(max)) = (get("min-per-mirror"), get("max-per-mirror")) {
                assert!(min <= max, "{profile:?}");
            }
            if let (Some(min), Some(max)) =
                (get("min-bytes-per-mirror"), get("max-bytes-per-mirror"))
            {
                assert!(min <= max, "{profile:?}");
            }
        }
    }
}
