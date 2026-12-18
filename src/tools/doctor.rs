//! Environment diagnostics. Every check is a pure function of its inputs; `run` gathers
//! the real inputs once and `render` prints the result as an aligned table.
use super::lint::{Severity, lint};
use super::mirrorlist::servers;
use crate::output::backup;
use std::fmt::Write;
use std::fs;
use std::net::{SocketAddr, UdpSocket};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use url::Url;

const CLOCK_WARN: Duration = Duration::from_secs(60);
const CLOCK_FAIL: Duration = Duration::from_secs(300);
const MAX_READ: u64 = 1 << 20;
const PROXY_VARS: [&str; 4] = ["http_proxy", "https_proxy", "all_proxy", "no_proxy"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Ok,
    Warn,
    Fail,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
}

fn check(name: &'static str, status: Status, detail: impl Into<String>) -> Check {
    Check {
        name,
        status,
        detail: detail.into(),
    }
}

pub fn check_root(euid: u32) -> Check {
    if euid == 0 {
        check("root", Status::Ok, "running as root")
    } else {
        check(
            "root",
            Status::Warn,
            format!("uid {euid}; saving system files needs root"),
        )
    }
}

/// What the output file and its directory look like on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputFacts {
    /// `None` when the file does not exist, else whether it can be opened for writing.
    pub file_writable: Option<bool>,
    /// Mode bits of the parent directory, `None` when it does not exist.
    pub parent_mode: Option<u32>,
}

pub fn check_output(path: &str, facts: OutputFacts) -> Check {
    let name = "output";
    let Some(mode) = facts.parent_mode else {
        return check(
            name,
            Status::Fail,
            format!("directory of {path} does not exist"),
        );
    };
    if mode & 0o002 != 0 {
        let sticky = mode & 0o1000 != 0;
        let status = if sticky { Status::Warn } else { Status::Fail };
        return check(
            name,
            status,
            format!(
                "parent directory is world-writable (mode {:o})",
                mode & 0o7777
            ),
        );
    }
    match facts.file_writable {
        Some(false) => check(name, Status::Fail, format!("{path} is not writable")),
        Some(true) => check(name, Status::Ok, format!("{path} is writable")),
        None => check(name, Status::Ok, format!("{path} will be created")),
    }
}

/// `backup` is `None` when the output file itself does not exist yet.
pub fn check_backup(backup_path: &str, backup: Option<bool>) -> Check {
    match backup {
        Some(true) => check("backup", Status::Ok, format!("found {backup_path}")),
        Some(false) => check(
            "backup",
            Status::Warn,
            "none yet; the next --save creates one",
        ),
        None => check("backup", Status::Ok, "nothing to back up yet"),
    }
}

pub fn check_config(path: Option<&str>, exists: bool) -> Check {
    match (path, exists) {
        (Some(p), true) => check("config", Status::Ok, format!("found {p}")),
        (Some(p), false) => check("config", Status::Ok, format!("none at {p}; defaults apply")),
        (None, _) => check(
            "config",
            Status::Warn,
            "no config location: HOME and XDG_CONFIG_HOME unset",
        ),
    }
}

/// `dir` is the cache directory; `facts` is its (mode, owner) when it exists.
pub fn check_cache(dir: Option<&str>, facts: Option<(u32, u32)>, euid: u32) -> Check {
    let name = "cache";
    let (Some(dir), Some((mode, owner))) = (dir, facts) else {
        return check(name, Status::Ok, "not created yet");
    };
    if mode & 0o022 != 0 {
        check(
            name,
            Status::Fail,
            format!(
                "{dir} is group or world writable (mode {:o})",
                mode & 0o7777
            ),
        )
    } else if owner != euid {
        check(name, Status::Warn, format!("{dir} is owned by uid {owner}"))
    } else {
        check(name, Status::Ok, format!("{dir} mode {:o}", mode & 0o7777))
    }
}

/// Compares an HTTP `Date` header with `now`. Skew above 60 s warns, above 300 s fails.
pub fn check_clock(date_header: Option<&str>, now: SystemTime) -> Check {
    let name = "clock";
    let Some(header) = date_header else {
        return check(name, Status::Warn, "no server Date header to compare with");
    };
    let Ok(server) = httpdate::parse_http_date(header.trim()) else {
        return check(
            name,
            Status::Warn,
            format!(
                "cannot parse Date header {:?}",
                header.chars().take(40).collect::<String>()
            ),
        );
    };
    let skew = server.duration_since(now).unwrap_or_else(|e| e.duration());
    let secs = skew.as_secs();
    let status = if skew > CLOCK_FAIL {
        Status::Fail
    } else if skew > CLOCK_WARN {
        Status::Warn
    } else {
        Status::Ok
    };
    check(
        name,
        status,
        format!("local clock differs from server by {secs} s"),
    )
}

/// True when a UDP socket can pick a route to `target`. No packet is sent.
pub fn can_route(target: SocketAddr) -> bool {
    let local = if target.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    UdpSocket::bind(local)
        .and_then(|s| s.connect(target))
        .is_ok()
}

pub fn check_families(v4: bool, v6: bool) -> Check {
    let name = "network";
    match (v4, v6) {
        (true, true) => check(name, Status::Ok, "IPv4 and IPv6 routes available"),
        (true, false) => check(name, Status::Ok, "IPv4 only; no IPv6 route"),
        (false, true) => check(name, Status::Warn, "IPv6 only; no IPv4 route"),
        (false, false) => check(name, Status::Fail, "no IPv4 or IPv6 route"),
    }
}

/// Proxy variables as `(name, value)`; names match case-insensitively. Credentials are hidden.
pub fn check_proxy(env: &[(String, String)]) -> Check {
    let name = "proxy";
    let mut notes = Vec::new();
    let mut bad = false;
    for var in PROXY_VARS {
        let Some((_, value)) = env
            .iter()
            .find(|(k, v)| k.eq_ignore_ascii_case(var) && !v.is_empty())
        else {
            continue;
        };
        if var == "no_proxy" {
            notes.push(format!("{var} set"));
            continue;
        }
        match Url::parse(value) {
            Ok(url)
                if url.host_str().is_some()
                    && matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h") =>
            {
                let auth = if url.username().is_empty() {
                    ""
                } else {
                    "***@"
                };
                let port = url.port().map_or(String::new(), |p| format!(":{p}"));
                notes.push(format!(
                    "{var}={}://{auth}{}{port}",
                    url.scheme(),
                    url.host_str().unwrap_or_default()
                ));
            }
            _ => {
                bad = true;
                notes.push(format!("{var} is not a usable proxy URL"));
            }
        }
    }
    match (notes.is_empty(), bad) {
        (true, _) => check(name, Status::Ok, "no proxy variables set"),
        (false, false) => check(name, Status::Ok, notes.join(", ")),
        (false, true) => check(name, Status::Warn, notes.join(", ")),
    }
}

/// True when an active `Include` line of pacman.conf names `mirrorlist`.
pub fn includes_mirrorlist(conf: &str, mirrorlist: &str) -> bool {
    conf.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .any(|(k, v)| k.trim() == "Include" && v.trim() == mirrorlist)
}

/// `conf` is the pacman.conf text, `None` when it cannot be read.
pub fn check_pacman_conf(conf: Option<&str>, mirrorlist: &str) -> Check {
    let name = "pacman.conf";
    match conf {
        None => check(name, Status::Warn, "cannot read pacman.conf"),
        Some(text) if includes_mirrorlist(text, mirrorlist) => {
            check(name, Status::Ok, format!("includes {mirrorlist}"))
        }
        Some(_) => check(
            name,
            Status::Fail,
            format!("no active Include = {mirrorlist}; pacman will not use the list"),
        ),
    }
}

/// Runs the lint rules over the list: errors fail, warnings warn, hints pass.
pub fn check_mirrorlist(text: Option<&str>) -> Check {
    let name = "mirrorlist";
    let Some(text) = text else {
        return check(name, Status::Fail, "cannot read the mirrorlist");
    };
    let findings = lint(text);
    let count = servers(text).len();
    let of = |sev| findings.iter().filter(|f| f.rule.severity == sev).count();
    let (errors, warnings) = (of(Severity::Error), of(Severity::Warning));
    let detail = format!("{count} servers, {errors} errors, {warnings} warnings");
    let status = match (errors, warnings) {
        (0, 0) => Status::Ok,
        (0, _) => Status::Warn,
        _ => Status::Fail,
    };
    check(name, status, detail)
}

/// Worst status of `checks`, `Ok` when empty.
pub fn overall(checks: &[Check]) -> Status {
    checks.iter().map(|c| c.status).max().unwrap_or(Status::Ok)
}

/// One `[STAT] name  detail` line per check, names padded to the longest, then a summary.
pub fn render(checks: &[Check]) -> String {
    let width = checks.iter().map(|c| c.name.len()).max().unwrap_or(0);
    let mut out = String::new();
    for c in checks {
        let _ = writeln!(
            out,
            "[{:<4}] {:<width$}  {}",
            c.status.label(),
            c.name,
            c.detail
        );
    }
    let count = |s| checks.iter().filter(|c| c.status == s).count();
    let _ = writeln!(
        out,
        "{} ok, {} warnings, {} failures",
        count(Status::Ok),
        count(Status::Warn),
        count(Status::Fail)
    );
    out
}

/// Where the real inputs come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub output: PathBuf,
    pub pacman_conf: PathBuf,
    /// A `Date` header fetched by the caller from a mirror, if it has one.
    pub date_header: Option<String>,
}

impl Paths {
    pub fn system(date_header: Option<String>) -> Self {
        Self {
            output: PathBuf::from("/etc/pacman.d/mirrorlist"),
            pacman_conf: PathBuf::from("/etc/pacman.conf"),
            date_header,
        }
    }
}

fn read_small(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= MAX_READ)
        .then(|| fs::read_to_string(path).ok())
        .flatten()
}

fn home_dir(var: &str, fallback: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))
}

/// Runs every check against the real system.
pub fn run(paths: &Paths) -> Vec<Check> {
    let euid = rustix::process::geteuid().as_raw();
    let output = paths.output.as_path();
    let output_text = output.display().to_string();
    let parent_mode = output
        .parent()
        .and_then(|p| fs::metadata(p).ok())
        .map(|m| m.mode());
    let file_writable = fs::metadata(output)
        .ok()
        .map(|_| fs::OpenOptions::new().append(true).open(output).is_ok());
    let backup_path = backup::path_for(output);
    let backup_exists = file_writable.map(|_| backup_path.is_file());
    let config =
        home_dir("XDG_CONFIG_HOME", ".config").map(|d| d.join("raven-mirrors/config.toml"));
    let cache = home_dir("XDG_CACHE_HOME", ".cache").map(|d| d.join("raven-mirrors"));
    let cache_facts = cache
        .as_deref()
        .and_then(|d| fs::metadata(d).ok())
        .map(|m| (m.mode(), m.uid()));
    let env: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| PROXY_VARS.iter().any(|p| k.eq_ignore_ascii_case(p)))
        .collect();
    let v4 = can_route(SocketAddr::from(([1, 1, 1, 1], 53)));
    let v6 = can_route(SocketAddr::from((
        [0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111],
        53,
    )));
    vec![
        check_root(euid),
        check_output(
            &output_text,
            OutputFacts {
                file_writable,
                parent_mode,
            },
        ),
        check_backup(&backup_path.display().to_string(), backup_exists),
        check_config(
            config.as_deref().and_then(Path::to_str),
            config.as_deref().is_some_and(Path::is_file),
        ),
        check_cache(cache.as_deref().and_then(Path::to_str), cache_facts, euid),
        check_clock(paths.date_header.as_deref(), SystemTime::now()),
        check_families(v4, v6),
        check_proxy(&env),
        check_pacman_conf(read_small(&paths.pacman_conf).as_deref(), &output_text),
        check_mirrorlist(read_small(output).as_deref()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn status(c: &Check) -> Status {
        c.status
    }

    #[test]
    fn root_check() {
        assert_eq!(status(&check_root(0)), Status::Ok);
        assert_eq!(status(&check_root(1000)), Status::Warn);
    }

    #[test]
    fn output_check_covers_modes() {
        let f = |file_writable, parent_mode| OutputFacts {
            file_writable,
            parent_mode,
        };
        assert_eq!(
            check_output("/x/f", f(Some(true), Some(0o755))).status,
            Status::Ok
        );
        assert_eq!(
            check_output("/x/f", f(None, Some(0o40755))).status,
            Status::Ok
        );
        assert_eq!(
            check_output("/x/f", f(Some(false), Some(0o755))).status,
            Status::Fail
        );
        assert_eq!(
            check_output("/x/f", f(Some(true), Some(0o777))).status,
            Status::Fail
        );
        assert_eq!(
            check_output("/x/f", f(Some(true), Some(0o41777))).status,
            Status::Warn
        );
        assert_eq!(check_output("/x/f", f(None, None)).status, Status::Fail);
    }

    #[test]
    fn backup_and_config_checks() {
        assert_eq!(check_backup("/b", Some(true)).status, Status::Ok);
        assert_eq!(check_backup("/b", Some(false)).status, Status::Warn);
        assert_eq!(check_backup("/b", None).status, Status::Ok);
        assert_eq!(check_config(Some("/c"), true).status, Status::Ok);
        assert!(check_config(Some("/c"), false).detail.contains("defaults"));
        assert_eq!(check_config(None, false).status, Status::Warn);
    }

    #[test]
    fn cache_permissions() {
        assert_eq!(check_cache(Some("/c"), None, 1).status, Status::Ok);
        assert_eq!(
            check_cache(Some("/c"), Some((0o40700, 1)), 1).status,
            Status::Ok
        );
        assert_eq!(
            check_cache(Some("/c"), Some((0o40775, 1)), 1).status,
            Status::Fail
        );
        assert_eq!(
            check_cache(Some("/c"), Some((0o40702, 1)), 1).status,
            Status::Fail
        );
        assert_eq!(
            check_cache(Some("/c"), Some((0o40700, 0)), 1).status,
            Status::Warn
        );
        assert_eq!(check_cache(None, None, 1).status, Status::Ok);
    }

    #[test]
    fn clock_skew_thresholds() {
        let now = httpdate::parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT").unwrap();
        let hdr = |off: i64| {
            let t = if off >= 0 {
                now + Duration::from_secs(off.unsigned_abs())
            } else {
                now - Duration::from_secs(off.unsigned_abs())
            };
            httpdate::fmt_http_date(t)
        };
        assert_eq!(check_clock(Some(&hdr(0)), now).status, Status::Ok);
        assert_eq!(check_clock(Some(&hdr(60)), now).status, Status::Ok);
        assert_eq!(check_clock(Some(&hdr(-120)), now).status, Status::Warn);
        assert_eq!(check_clock(Some(&hdr(301)), now).status, Status::Fail);
        assert_eq!(check_clock(Some(&hdr(-3600)), now).status, Status::Fail);
        assert_eq!(check_clock(Some("yesterday"), now).status, Status::Warn);
        assert_eq!(check_clock(None, now).status, Status::Warn);
    }

    #[test]
    fn family_matrix() {
        assert_eq!(check_families(true, true).status, Status::Ok);
        assert_eq!(check_families(true, false).status, Status::Ok);
        assert_eq!(check_families(false, true).status, Status::Warn);
        assert_eq!(check_families(false, false).status, Status::Fail);
    }

    #[test]
    fn routing_probe_sends_nothing_and_handles_loopback() {
        let lo = SocketAddr::from((Ipv4Addr::LOCALHOST, 9));
        assert!(can_route(lo));
    }

    #[test]
    fn proxy_variables() {
        let env = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        assert_eq!(check_proxy(&[]).detail, "no proxy variables set");
        let c = check_proxy(&env(&[
            ("HTTPS_PROXY", "http://user:pw@proxy.example:3128"),
            ("NO_PROXY", "x"),
        ]));
        assert_eq!(c.status, Status::Ok);
        assert!(
            c.detail
                .contains("https_proxy=http://***@proxy.example:3128")
        );
        assert!(!c.detail.contains("pw"));
        assert!(c.detail.contains("no_proxy set"));
        assert_eq!(
            check_proxy(&env(&[("http_proxy", "proxy.example:3128")])).status,
            Status::Warn
        );
        assert_eq!(
            check_proxy(&env(&[("http_proxy", "ftp://p.example")])).status,
            Status::Warn
        );
        assert_eq!(check_proxy(&env(&[("http_proxy", "")])).status, Status::Ok);
    }

    #[test]
    fn pacman_conf_include() {
        let conf = "[core]\n#Include = /etc/pacman.d/mirrorlist\n[extra]\nInclude   =  /etc/pacman.d/mirrorlist\n";
        assert!(includes_mirrorlist(conf, "/etc/pacman.d/mirrorlist"));
        assert!(!includes_mirrorlist(
            "#Include = /etc/pacman.d/mirrorlist\n",
            "/etc/pacman.d/mirrorlist"
        ));
        assert!(!includes_mirrorlist(conf, "/other"));
        assert_eq!(
            check_pacman_conf(Some(conf), "/etc/pacman.d/mirrorlist").status,
            Status::Ok
        );
        assert_eq!(
            check_pacman_conf(Some("[core]\n"), "/m").status,
            Status::Fail
        );
        assert_eq!(check_pacman_conf(None, "/m").status, Status::Warn);
    }

    #[test]
    fn mirrorlist_check_uses_lint_severity() {
        let good = "Server = https://a.example/$repo/os/$arch\nServer = https://b.example/$repo/os/$arch\nServer = https://c.example/$repo/os/$arch\n";
        assert_eq!(check_mirrorlist(Some(good)).status, Status::Ok);
        assert_eq!(
            check_mirrorlist(Some(&good.replace("https://a", "http://a"))).status,
            Status::Warn
        );
        assert_eq!(check_mirrorlist(Some("# empty\n")).status, Status::Fail);
        assert_eq!(check_mirrorlist(None).status, Status::Fail);
        assert!(check_mirrorlist(Some(good)).detail.starts_with("3 servers"));
    }

    #[test]
    fn render_aligns_columns_and_summarises() {
        let checks = vec![
            check("root", Status::Ok, "yes"),
            check("pacman.conf", Status::Fail, "missing"),
            check("net", Status::Warn, "slow"),
        ];
        let text = render(&checks);
        assert_eq!(
            text,
            "[OK  ] root         yes\n[FAIL] pacman.conf  missing\n[WARN] net          slow\n1 ok, 1 warnings, 1 failures\n"
        );
        assert_eq!(overall(&checks), Status::Fail);
        assert_eq!(overall(&[]), Status::Ok);
    }

    #[test]
    fn run_against_a_temp_tree_reports_every_check() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("mirrorlist");
        fs::write(&out, "Server = https://a.example/$repo/os/$arch\n").unwrap();
        let conf = tmp.path().join("pacman.conf");
        fs::write(&conf, format!("Include = {}\n", out.display())).unwrap();
        let checks = run(&Paths {
            output: out,
            pacman_conf: conf,
            date_header: None,
        });
        let names: Vec<_> = checks.iter().map(|c| c.name).collect();
        assert_eq!(
            names,
            [
                "root",
                "output",
                "backup",
                "config",
                "cache",
                "clock",
                "network",
                "proxy",
                "pacman.conf",
                "mirrorlist"
            ]
        );
        let by = |n: &str| checks.iter().find(|c| c.name == n).map(|c| c.status);
        assert_eq!(by("pacman.conf"), Some(Status::Ok));
        assert_eq!(by("backup"), Some(Status::Warn));
        assert_eq!(by("clock"), Some(Status::Warn));
    }
}
