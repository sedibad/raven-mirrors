//! A hardened systemd service and timer that re-rank the mirror list on a schedule.
use super::{
    PlannedFile, ToolError, ToolResult, description_text, install_files, invalid, plain_path,
    plain_word, unit_stem,
};
use crate::cli::Cli;
use clap::CommandFactory;
use std::fmt::Write;
use std::path::Path;

pub const DEFAULT_UNIT_DIR: &str = "/etc/systemd/system";
pub const DEFAULT_BINARY: &str = "/usr/bin/raven-mirrors";
/// Directories that are too broad to hand out as writable.
const BROAD_DIRS: [&str; 8] = [
    "/", "/etc", "/usr", "/boot", "/var", "/root", "/home", "/opt",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    const ALL: [(&'static str, Self); 7] = [
        ("Mon", Self::Mon),
        ("Tue", Self::Tue),
        ("Wed", Self::Wed),
        ("Thu", Self::Thu),
        ("Fri", Self::Fri),
        ("Sat", Self::Sat),
        ("Sun", Self::Sun),
    ];

    fn parse(text: &str) -> Option<Self> {
        Self::ALL.iter().find(|(n, _)| *n == text).map(|(_, d)| *d)
    }

    fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(_, d)| *d == self)
            .map_or("Mon", |(n, _)| n)
    }
}

/// The only calendar expressions the generator accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Calendar {
    Hourly,
    Daily,
    Weekly,
    /// `*-*-* HH:MM:SS`, or `Day *-*-* HH:MM:SS` when a weekday is given.
    At {
        day: Option<Weekday>,
        hour: u8,
        minute: u8,
        second: u8,
    },
}

fn two_digits(text: &str, max: u8) -> Option<u8> {
    let ok = text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit());
    ok.then(|| text.parse::<u8>().ok())
        .flatten()
        .filter(|v| *v <= max)
}

fn parse_time(text: &str) -> Option<(u8, u8, u8)> {
    let mut parts = text.split(':');
    let hour = two_digits(parts.next()?, 23)?;
    let minute = two_digits(parts.next()?, 59)?;
    let second = match parts.next() {
        Some(s) => two_digits(s, 59)?,
        None => 0,
    };
    parts.next().is_none().then_some((hour, minute, second))
}

impl Calendar {
    /// Accepts `hourly`, `daily`, `weekly`, `*-*-* 03:00[:00]` and `Mon *-*-* 04:30[:00]`.
    pub fn parse(text: &str) -> ToolResult<Self> {
        let bad = |why: &str| invalid("OnCalendar", format!("{why}: {text:?}"));
        match text {
            "hourly" => return Ok(Self::Hourly),
            "daily" => return Ok(Self::Daily),
            "weekly" => return Ok(Self::Weekly),
            _ => {}
        }
        if text
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || matches!(c, ' ' | '*' | '-' | ':')))
        {
            return Err(bad("unexpected character"));
        }
        let words: Vec<&str> = text.split(' ').collect();
        let (day, date, time) = match words.as_slice() {
            [date, time] => (None, *date, *time),
            [day, date, time] => (
                Some(Weekday::parse(day).ok_or_else(|| bad("unknown weekday"))?),
                *date,
                *time,
            ),
            _ => return Err(bad("expected [Day] *-*-* HH:MM[:SS]")),
        };
        if date != "*-*-*" {
            return Err(bad("only the date *-*-* is supported"));
        }
        let (hour, minute, second) = parse_time(time).ok_or_else(|| bad("bad time of day"))?;
        Ok(Self::At {
            day,
            hour,
            minute,
            second,
        })
    }

    /// The text written to `OnCalendar=`; always parses back to the same value.
    pub fn render(&self) -> String {
        match self {
            Self::Hourly => "hourly".into(),
            Self::Daily => "daily".into(),
            Self::Weekly => "weekly".into(),
            Self::At {
                day,
                hour,
                minute,
                second,
            } => {
                let prefix = day.map_or(String::new(), |d| format!("{} ", d.name()));
                format!("{prefix}*-*-* {hour:02}:{minute:02}:{second:02}")
            }
        }
    }

    /// Time between two runs, used to bound `RandomizedDelaySec`.
    pub fn period_secs(&self) -> u32 {
        match self {
            Self::Hourly => 3_600,
            Self::Daily => 86_400,
            Self::Weekly => 604_800,
            Self::At { day: None, .. } => 86_400,
            Self::At { day: Some(_), .. } => 604_800,
        }
    }
}

/// Subcommand names of the CLI, hidden ones excluded.
pub fn known_subcommands() -> Vec<String> {
    Cli::command()
        .get_subcommands()
        .filter(|s| !s.is_hide_set())
        .map(|s| s.get_name().to_string())
        .collect()
}

/// Checks the parts of a command line shared by units and pacman hooks.
pub fn check_command(
    binary: &str,
    output: &str,
    subcommand: &str,
    extra_args: &[String],
) -> ToolResult<()> {
    plain_path("binary", binary)?;
    plain_path("output", output)?;
    if !known_subcommands().iter().any(|s| s == subcommand) {
        return Err(invalid("subcommand", format!("unknown {subcommand:?}")));
    }
    for arg in extra_args {
        plain_word("argument", arg)?;
        if !arg.starts_with('-') {
            return Err(invalid("argument", format!("{arg:?} must be an option")));
        }
        let flag = arg.split('=').next().unwrap_or_default();
        if matches!(flag, "--save" | "--allow-root") {
            return Err(invalid(
                "argument",
                format!("{flag} is set by the unit itself"),
            ));
        }
    }
    Ok(())
}

/// Words after the binary name: the fixed flags, extra options, then the subcommand.
pub fn exec_words(output: &str, extra_args: &[String], subcommand: &str) -> Vec<String> {
    let mut args = vec![
        "--allow-root".to_string(),
        "--save".into(),
        output.to_string(),
    ];
    args.extend(extra_args.iter().cloned());
    args.push(subcommand.to_string());
    args
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitSpec {
    /// File name stem of both units, such as `raven-mirrors`.
    pub name: String,
    pub binary: String,
    /// A distribution subcommand such as `arch`.
    pub subcommand: String,
    /// Extra global options, placed before the subcommand.
    pub extra_args: Vec<String>,
    /// File the ranked list is saved to.
    pub output: String,
    pub calendar: String,
    pub randomized_delay_secs: u32,
    pub description: String,
}

impl UnitSpec {
    pub fn new(subcommand: &str, output: &str) -> Self {
        Self {
            name: "raven-mirrors".into(),
            binary: DEFAULT_BINARY.into(),
            subcommand: subcommand.into(),
            extra_args: Vec::new(),
            output: output.into(),
            calendar: "weekly".into(),
            randomized_delay_secs: 3_600,
            description: "Rank and refresh the package mirror list".into(),
        }
    }

    /// Checks every field. All unit text is built only from a validated spec.
    pub fn validate(&self) -> ToolResult<Validated<'_>> {
        unit_stem("name", &self.name)?;
        description_text("description", &self.description)?;
        check_command(
            &self.binary,
            &self.output,
            &self.subcommand,
            &self.extra_args,
        )?;
        let output = Path::new(&self.output);
        let dir = output
            .parent()
            .and_then(Path::to_str)
            .filter(|d| !d.is_empty())
            .ok_or_else(|| invalid("output", "needs a parent directory"))?;
        if output.file_name().is_none() || self.output.ends_with('/') {
            return Err(invalid("output", "must name a file"));
        }
        if BROAD_DIRS.contains(&dir) {
            return Err(invalid(
                "output",
                format!("{dir} is too broad to make writable; use a dedicated directory"),
            ));
        }
        let calendar = Calendar::parse(&self.calendar)?;
        if self.randomized_delay_secs > calendar.period_secs() / 2 {
            return Err(invalid(
                "RandomizedDelaySec",
                "must not exceed half of the run interval",
            ));
        }
        Ok(Validated {
            spec: self,
            calendar,
            write_dir: dir.to_string(),
        })
    }

    /// Words after the binary name in `ExecStart=`.
    pub fn exec_args(&self) -> Vec<String> {
        exec_words(&self.output, &self.extra_args, &self.subcommand)
    }
}

/// A spec that passed `UnitSpec::validate`.
pub struct Validated<'a> {
    spec: &'a UnitSpec,
    calendar: Calendar,
    write_dir: String,
}

/// Builds a unit file; every value is checked for control characters.
#[derive(Default)]
struct UnitText(String);

impl UnitText {
    fn section(&mut self, name: &str) {
        if !self.0.is_empty() {
            self.0.push('\n');
        }
        let _ = writeln!(self.0, "[{name}]");
    }

    fn set(&mut self, key: &str, value: &str) -> ToolResult<()> {
        if value.chars().any(char::is_control) {
            return Err(invalid(
                "unit value",
                format!("{key} contains a control character"),
            ));
        }
        let _ = writeln!(self.0, "{key}={value}");
        Ok(())
    }
}

impl Validated<'_> {
    pub fn service(&self) -> ToolResult<String> {
        let s = self.spec;
        let mut u = UnitText::default();
        u.section("Unit");
        u.set("Description", &s.description)?;
        u.set("Wants", "network-online.target")?;
        u.set("After", "network-online.target nss-lookup.target")?;
        u.set("Documentation", "man:raven-mirrors(1)")?;
        u.section("Service");
        u.set("Type", "oneshot")?;
        let command = std::iter::once(s.binary.clone())
            .chain(s.exec_args())
            .collect::<Vec<_>>()
            .join(" ");
        u.set("ExecStart", &command)?;
        u.set("Environment", "XDG_CACHE_HOME=/var/cache")?;
        u.set("CacheDirectory", &s.name)?;
        u.set("TimeoutStartSec", "10min")?;
        u.set("Nice", "10")?;
        u.set("IOSchedulingClass", "idle")?;
        u.section("Service");
        for (key, value) in HARDENING {
            u.set(key, value)?;
        }
        u.set("ReadWritePaths", &self.write_dir)?;
        Ok(u.0.replacen("\n[Service]\n", "\n", 1))
    }

    pub fn timer(&self) -> ToolResult<String> {
        let s = self.spec;
        let mut u = UnitText::default();
        u.section("Unit");
        u.set("Description", &format!("Timer for: {}", s.description))?;
        u.section("Timer");
        u.set("OnCalendar", &self.calendar.render())?;
        u.set("RandomizedDelaySec", &s.randomized_delay_secs.to_string())?;
        u.set("Persistent", "true")?;
        u.set("AccuracySec", "1min")?;
        u.set("Unit", &format!("{}.service", s.name))?;
        u.section("Install");
        u.set("WantedBy", "timers.target")?;
        Ok(u.0)
    }
}

/// Sandboxing for the service. Only the output directory and the cache are writable.
const HARDENING: [(&str, &str); 24] = [
    ("ProtectSystem", "strict"),
    ("ProtectHome", "true"),
    ("PrivateTmp", "true"),
    ("PrivateDevices", "true"),
    ("NoNewPrivileges", "true"),
    ("CapabilityBoundingSet", ""),
    ("AmbientCapabilities", ""),
    ("RestrictAddressFamilies", "AF_INET AF_INET6"),
    ("SystemCallFilter", "@system-service"),
    ("SystemCallArchitectures", "native"),
    ("MemoryDenyWriteExecute", "true"),
    ("LockPersonality", "true"),
    ("ProtectKernelTunables", "true"),
    ("ProtectKernelModules", "true"),
    ("ProtectKernelLogs", "true"),
    ("ProtectControlGroups", "true"),
    ("ProtectClock", "true"),
    ("ProtectHostname", "true"),
    ("ProtectProc", "invisible"),
    ("RestrictNamespaces", "true"),
    ("RestrictRealtime", "true"),
    ("RestrictSUIDSGID", "true"),
    ("RemoveIPC", "true"),
    ("UMask", "0022"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitPair {
    pub service_name: String,
    pub service: String,
    pub timer_name: String,
    pub timer: String,
}

/// Structural check of a unit file: only blank lines, section headers and `Key=Value`.
pub fn check_unit_syntax(text: &str) -> Result<(), String> {
    let mut in_section = false;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if !matches!(name, "Unit" | "Service" | "Timer" | "Install") {
                return Err(format!("line {n}: unexpected section [{name}]"));
            }
            in_section = true;
            continue;
        }
        let key = line.split_once('=').map(|(k, _)| k);
        match key {
            Some(k)
                if in_section && !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric()) => {}
            _ => return Err(format!("line {n}: not a Key=Value line")),
        }
        if line.chars().any(char::is_control) {
            return Err(format!("line {n}: control character"));
        }
    }
    Ok(())
}

pub fn build_units(spec: &UnitSpec) -> ToolResult<UnitPair> {
    let valid = spec.validate()?;
    let service = valid.service()?;
    let timer = valid.timer()?;
    for text in [&service, &timer] {
        check_unit_syntax(text).map_err(ToolError::Io)?;
    }
    Ok(UnitPair {
        service_name: format!("{}.service", spec.name),
        service,
        timer_name: format!("{}.timer", spec.name),
        timer,
    })
}

/// Writes both units into `dir`. With `dry_run` nothing is touched and the plan is returned.
pub fn install(spec: &UnitSpec, dir: &Path, dry_run: bool) -> ToolResult<Vec<PlannedFile>> {
    let pair = build_units(spec)?;
    install_files(
        dir,
        &[
            (pair.service_name, pair.service),
            (pair.timer_name, pair.timer),
        ],
        dry_run,
    )
}

/// Commands the operator runs after installing, for display only.
pub fn activation_hint(spec: &UnitSpec) -> String {
    format!(
        "systemctl daemon-reload && systemctl enable --now {}.timer",
        spec.name
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> UnitSpec {
        UnitSpec::new("arch", "/etc/pacman.d/mirrorlist")
    }

    fn value<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
        text.lines()
            .filter_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
            .collect()
    }

    #[test]
    fn calendar_accepts_the_allowed_forms() {
        assert_eq!(Calendar::parse("daily").unwrap(), Calendar::Daily);
        assert_eq!(Calendar::parse("hourly").unwrap(), Calendar::Hourly);
        assert_eq!(Calendar::parse("weekly").unwrap(), Calendar::Weekly);
        assert_eq!(
            Calendar::parse("*-*-* 03:00:00").unwrap(),
            Calendar::At {
                day: None,
                hour: 3,
                minute: 0,
                second: 0
            }
        );
        assert_eq!(
            Calendar::parse("Mon *-*-* 04:30").unwrap(),
            Calendar::At {
                day: Some(Weekday::Mon),
                hour: 4,
                minute: 30,
                second: 0
            }
        );
    }

    #[test]
    fn calendar_rejects_everything_else() {
        for bad in [
            "",
            "monthly",
            "Daily",
            "*-*-* 24:00:00",
            "*-*-* 03:60",
            "*-*-* 3:00",
            "Mon,Tue *-*-* 03:00",
            "Monday *-*-* 03:00",
            "2026-01-01 03:00",
            "*-*-* 03:00:00:00",
            "daily\nExecStartPre=/bin/sh",
            "daily ",
            " daily",
            "*-*-*  03:00",
            "*-*-* 03:00 UTC",
            "*-*-* 03:00\0",
            "*-*-* 0a:00",
        ] {
            assert!(Calendar::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn calendar_render_round_trips() {
        for text in [
            "hourly",
            "daily",
            "weekly",
            "*-*-* 03:00:00",
            "Sun *-*-* 23:59:59",
        ] {
            let c = Calendar::parse(text).unwrap();
            assert_eq!(c.render(), text);
            assert_eq!(Calendar::parse(&c.render()).unwrap(), c);
        }
        assert_eq!(
            Calendar::parse("Mon *-*-* 04:30").unwrap().render(),
            "Mon *-*-* 04:30:00"
        );
    }

    #[test]
    fn period_bounds_follow_the_calendar() {
        assert_eq!(Calendar::Hourly.period_secs(), 3_600);
        assert_eq!(
            Calendar::parse("*-*-* 01:00").unwrap().period_secs(),
            86_400
        );
        assert_eq!(
            Calendar::parse("Fri *-*-* 01:00").unwrap().period_secs(),
            604_800
        );
    }

    #[test]
    fn service_contains_every_required_hardening_option() {
        let pair = build_units(&spec()).unwrap();
        for needle in [
            "ProtectSystem=strict",
            "ProtectHome=true",
            "PrivateTmp=true",
            "NoNewPrivileges=true",
            "CapabilityBoundingSet=\n",
            "RestrictAddressFamilies=AF_INET AF_INET6",
            "SystemCallFilter=@system-service",
            "MemoryDenyWriteExecute=true",
            "LockPersonality=true",
            "ReadWritePaths=/etc/pacman.d",
            "Type=oneshot",
            "CacheDirectory=raven-mirrors",
        ] {
            assert!(pair.service.contains(needle), "{needle}");
        }
        assert_eq!(pair.service_name, "raven-mirrors.service");
    }

    #[test]
    fn timer_has_schedule_delay_and_persistence() {
        let mut s = spec();
        s.calendar = "Mon *-*-* 04:30".into();
        let pair = build_units(&s).unwrap();
        assert_eq!(value(&pair.timer, "OnCalendar"), ["Mon *-*-* 04:30:00"]);
        assert_eq!(value(&pair.timer, "RandomizedDelaySec"), ["3600"]);
        assert_eq!(value(&pair.timer, "Persistent"), ["true"]);
        assert_eq!(value(&pair.timer, "Unit"), ["raven-mirrors.service"]);
        assert_eq!(value(&pair.timer, "WantedBy"), ["timers.target"]);
    }

    #[test]
    fn service_has_a_single_service_section_and_valid_syntax() {
        let pair = build_units(&spec()).unwrap();
        assert_eq!(pair.service.matches("[Service]").count(), 1);
        check_unit_syntax(&pair.service).unwrap();
        check_unit_syntax(&pair.timer).unwrap();
    }

    #[test]
    fn exec_line_parses_with_the_real_cli() {
        use clap::Parser;
        let mut s = spec();
        s.extra_args = vec!["--protocol=https".into(), "--verify-top=5".into()];
        let pair = build_units(&s).unwrap();
        let exec = value(&pair.service, "ExecStart")[0].to_string();
        let words: Vec<&str> = exec.split(' ').collect();
        assert_eq!(words[0], DEFAULT_BINARY);
        let mut argv = vec!["raven-mirrors"];
        argv.extend(&words[1..]);
        let cli = Cli::try_parse_from(argv).unwrap();
        assert!(cli.options.allow_root);
        assert_eq!(cli.options.verify_top, 5);
        assert_eq!(
            cli.options.save.as_deref(),
            Some(Path::new("/etc/pacman.d/mirrorlist"))
        );
    }

    #[test]
    fn injection_attempts_are_rejected_in_every_field() {
        let evil = [
            "x\nExecStartPre=/bin/evil",
            "x\rWants=a",
            "x\"y",
            "x'y",
            "x y",
            "x%n",
            "x$HOME",
            "x;reboot",
            "x\\y",
            "x\0y",
        ];
        for e in evil {
            let mut s = spec();
            s.output = format!("/etc/pacman.d/{e}");
            assert!(build_units(&s).is_err(), "output {e:?}");
            let mut s = spec();
            s.name = e.into();
            assert!(build_units(&s).is_err(), "name {e:?}");
            let mut s = spec();
            s.binary = format!("/usr/bin/{e}");
            assert!(build_units(&s).is_err(), "binary {e:?}");
            let mut s = spec();
            s.subcommand = e.into();
            assert!(build_units(&s).is_err(), "subcommand {e:?}");
            let mut s = spec();
            s.extra_args = vec![format!("--{e}")];
            assert!(build_units(&s).is_err(), "arg {e:?}");
            let mut s = spec();
            s.calendar = e.into();
            assert!(build_units(&s).is_err(), "calendar {e:?}");
            let mut s = spec();
            s.description = e.into();
            // Spaces and `;` are harmless in a description.
            let harmless = ["x y", "x;reboot"].contains(&e);
            assert_eq!(build_units(&s).is_err(), !harmless, "description {e:?}");
        }
    }

    #[test]
    fn extra_args_cannot_override_save_or_be_positional() {
        for bad in ["--save=/etc/passwd", "--save", "--allow-root", "arch", "-"] {
            let mut s = spec();
            s.extra_args = vec![bad.into()];
            if bad == "-" {
                assert!(s.validate().is_ok());
            } else {
                assert!(s.validate().is_err(), "{bad}");
            }
        }
    }

    #[test]
    fn unknown_subcommand_and_broad_directories_fail() {
        let mut s = spec();
        s.subcommand = "windows".into();
        assert!(s.validate().is_err());
        for out in [
            "/mirrorlist",
            "/etc/mirrorlist",
            "/usr/x",
            "/var/x",
            "rel/x",
            "/etc/pacman.d/",
            "/etc/../x",
        ] {
            assert!(UnitSpec::new("arch", out).validate().is_err(), "{out}");
        }
        assert!(
            UnitSpec::new("arch", "/var/lib/raven/list")
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn delay_may_not_exceed_half_the_interval() {
        let mut s = spec();
        s.calendar = "hourly".into();
        s.randomized_delay_secs = 1_800;
        assert!(s.validate().is_ok());
        s.randomized_delay_secs = 1_801;
        assert!(s.validate().is_err());
    }

    #[test]
    fn syntax_checker_flags_stray_lines() {
        assert!(check_unit_syntax("[Unit]\nA=b\n").is_ok());
        assert!(check_unit_syntax("A=b\n").is_err());
        assert!(check_unit_syntax("[Unit]\nrm -rf /\n").is_err());
        assert!(check_unit_syntax("[Evil]\nA=b\n").is_err());
        assert!(check_unit_syntax("[Unit]\nA=b\u{7}\n").is_err());
        assert!(check_unit_syntax("[Unit]\n=x\n").is_err());
    }

    #[test]
    fn unit_text_rejects_control_characters_directly() {
        let mut u = UnitText::default();
        u.section("Unit");
        assert!(u.set("A", "ok").is_ok());
        assert!(u.set("A", "b\nC=d").is_err());
    }

    #[test]
    fn install_dry_run_lists_both_files_without_writing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("units");
        let plan = install(&spec(), &dir, true).unwrap();
        let names: Vec<_> = plan
            .iter()
            .map(|f| f.path.file_name().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["raven-mirrors.service", "raven-mirrors.timer"]);
        assert!(!dir.exists());
    }

    #[test]
    fn install_writes_units_with_mode_0644() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let plan = install(&spec(), tmp.path(), false).unwrap();
        for f in plan {
            let meta = std::fs::metadata(&f.path).unwrap();
            assert_eq!(meta.permissions().mode() & 0o777, 0o644);
            assert_eq!(meta.len() as usize, f.bytes);
        }
    }

    #[test]
    fn install_validates_before_touching_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("units");
        let mut s = spec();
        s.calendar = "whenever".into();
        assert!(install(&s, &dir, false).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn activation_hint_names_the_timer() {
        assert!(activation_hint(&spec()).ends_with("raven-mirrors.timer"));
    }

    #[test]
    fn known_subcommands_include_distros() {
        let names = known_subcommands();
        assert!(names.contains(&"arch".to_string()) && names.contains(&"manjaro".to_string()));
    }
}
