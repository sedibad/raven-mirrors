//! Runs the real binary against a local server with good, stale and broken mirrors.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn database(date: u64) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    let body = format!("%NAME%\np\n\n%BUILDDATE%\n{date}\n");
    let mut header = tar::Header::new_gnu();
    header.set_size(body.len() as u64);
    header.set_mode(0o644);
    tar.append_data(&mut header, "p-1/desc", body.as_bytes())
        .unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}

fn serve() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("");
                let (status, body) = match path {
                    p if p.ends_with("/t.files") => (200, vec![b'x'; 200_000]),
                    "/good/t.db" | "/good2/t.db" | "/good3/t.db" => (200, database(now - 60)),
                    "/stale/t.db" => (200, database(now - 30 * 86_400)),
                    "/broken/t.db" => (200, b"<html>oops</html>".to_vec()),
                    _ => (404, Vec::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            });
        }
    });
    base
}

fn run(args: &[&str], input: &str) -> (bool, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_raven-mirrors"))
        .args(args)
        .env("NO_PROXY", "127.0.0.1")
        .env("XDG_STATE_HOME", env!("CARGO_TARGET_TMPDIR"))
        .env("XDG_CONFIG_HOME", env!("CARGO_TARGET_TMPDIR"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
    )
}

#[test]
fn keeps_only_the_verified_mirror_and_can_roll_back() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mirrorlist");
    std::fs::write(&file, "previous\n").unwrap();
    let input =
        format!("{base}/good/\n{base}/good2/\n{base}/stale/\n{base}/broken/\n{base}/missing/\n");
    let target = [
        "stdin",
        "--path-to-test",
        "t.files",
        "--path-to-verify",
        "t.db",
        "--output-prefix",
        "Server = ",
    ];
    let mut args = vec![
        "--protocol",
        "http",
        "--allow-root",
        "--disable-comments",
        "--save",
        file.to_str().unwrap(),
    ];
    args.extend(target);
    let (ok, out) = run(&args, &input);
    assert!(ok, "{out}");
    let mut lines: Vec<&str> = out.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        [
            format!("Server = {base}/good/"),
            format!("Server = {base}/good2/")
        ]
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), out);
    let (ok, _) = run(&["--allow-root", "rollback", file.to_str().unwrap()], "");
    assert!(ok);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "previous\n");
}

#[test]
fn https_only_by_default() {
    let base = serve();
    let (ok, _) = run(&["--allow-root", "stdin"], &format!("{base}/good/\n"));
    assert!(!ok);
}

#[test]
fn config_file_report_and_history_work_together() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("c.toml");
    std::fs::write(&config, "[defaults]\nconcurrency = 2\n").unwrap();
    std::fs::set_permissions(&config, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let report = dir.path().join("report.json");
    let input = format!("{base}/good/\n{base}/good2/\n{base}/stale/\n");
    let (ok, out) = run(
        &[
            "--protocol",
            "http",
            "--allow-root",
            "--disable-comments",
            "--config",
            config.to_str().unwrap(),
            "--report",
            "json",
            "--report-file",
            report.to_str().unwrap(),
            "stdin",
            "--path-to-test",
            "t.files",
            "--path-to-verify",
            "t.db",
        ],
        &input,
    );
    assert!(ok, "{out}");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["counts"]["verified"], 2);
    let rows = json["mirrors"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().any(|r| r["verified"] == false));
}

#[test]
fn bad_report_format_is_refused() {
    let (ok, _) = run(&["--allow-root", "--report", "xml", "stdin"], "");
    assert!(!ok);
}

#[test]
fn a_fresh_mirror_left_out_by_the_quota_is_not_called_rejected() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("report.json");
    let input = format!("{base}/good/\n{base}/good2/\n{base}/good3/\n");
    let (ok, out) = run(
        &[
            "--protocol",
            "http",
            "--allow-root",
            "--no-history",
            "--no-config",
            "--max-per-operator",
            "0",
            "--verify-top",
            "2",
            "--max-mirrors-to-output",
            "2",
            "--report",
            "json",
            "--report-file",
            report.to_str().unwrap(),
            "stdin",
            "--path-to-test",
            "t.files",
            "--path-to-verify",
            "t.db",
        ],
        &input,
    );
    assert!(ok, "{out}");
    let text = std::fs::read_to_string(&report).unwrap();
    assert!(!text.contains("failed database verification"), "{text}");
    assert!(!out.contains("REJECTED"), "{out}");
}

/// Serves exactly these paths.
fn serve_map(files: std::collections::HashMap<String, Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let files = std::sync::Arc::new(files);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let files = std::sync::Arc::clone(&files);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("");
                let (status, body) = match files.get(path) {
                    Some(body) => (200, body.clone()),
                    None if path.ends_with("/t.files") => (200, vec![b'x'; 200_000]),
                    None => (404, Vec::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            });
        }
    });
    base
}

fn gpg(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new("gpg")
        .arg("--homedir")
        .arg(home)
        .args(["--batch", "--yes", "--quiet"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn signatures_keep_signed_mirrors_and_reject_forged_ones() {
    if Command::new("gpg").arg("--version").output().is_err()
        || Command::new("gpgv").arg("--version").output().is_err()
    {
        return;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    assert!(
        gpg(
            &home,
            &[
                "--passphrase",
                "",
                "--pinentry-mode",
                "loopback",
                "--quick-generate-key",
                "Raven Test <t@example.org>",
                "ed25519",
                "sign",
                "1d"
            ]
        )
        .status
        .success()
    );
    let ring = dir.path().join("ring.gpg");
    std::fs::write(&ring, gpg(&home, &["--export"]).stdout).unwrap();
    let sign = |bytes: &[u8]| {
        let (data, sig) = (dir.path().join("d"), dir.path().join("d.sig"));
        let _ = std::fs::remove_file(&sig);
        std::fs::write(&data, bytes).unwrap();
        assert!(
            gpg(
                &home,
                &[
                    "--detach-sign",
                    "--output",
                    sig.to_str().unwrap(),
                    data.to_str().unwrap()
                ]
            )
            .status
            .success()
        );
        std::fs::read(sig).unwrap()
    };
    let (good, other) = (database(now - 60), database(now - 120));
    let mut files = std::collections::HashMap::new();
    files.insert("/signed/t.db".to_string(), good.clone());
    let signature = sign(&good);
    files.insert("/signed/t.db.sig".to_string(), signature.clone());
    // Without a trusted reference two mirrors must agree, so there are two signed ones.
    files.insert("/signed2/t.db".to_string(), good.clone());
    files.insert("/signed2/t.db.sig".to_string(), signature);
    // Correct database, but the signature belongs to different data.
    files.insert("/forged/t.db".to_string(), good.clone());
    files.insert("/forged/t.db.sig".to_string(), sign(&other));
    // Fresh and fine, but never signed.
    files.insert("/unsigned/t.db".to_string(), good);
    let base = serve_map(files);
    let input = format!("{base}/signed/\n{base}/signed2/\n{base}/forged/\n{base}/unsigned/\n");
    let target = [
        "stdin",
        "--path-to-test",
        "t.files",
        "--path-to-verify",
        "t.db",
        "--output-prefix",
        "Server = ",
    ];
    let run_with = |mode: &str| {
        let mut args = vec![
            "--protocol",
            "http",
            "--allow-root",
            "--disable-comments",
            "--no-history",
            "--signatures",
            mode,
            "--keyring",
            ring.to_str().unwrap(),
        ];
        args.extend(target);
        run(&args, &input)
    };
    let sorted = |out: &str| {
        let mut lines: Vec<String> = out.lines().map(str::to_string).collect();
        lines.sort_unstable();
        lines
    };
    // A bad signature is dropped in every mode but off; a missing one only when required.
    let (ok, out) = run_with("warn");
    assert!(ok, "{out}");
    assert_eq!(
        sorted(&out),
        [
            format!("Server = {base}/signed/"),
            format!("Server = {base}/signed2/"),
            format!("Server = {base}/unsigned/")
        ]
    );
    let (ok, out) = run_with("require");
    assert!(ok, "{out}");
    assert_eq!(
        sorted(&out),
        [
            format!("Server = {base}/signed/"),
            format!("Server = {base}/signed2/")
        ]
    );
    let (ok, out) = run_with("off");
    assert!(ok, "{out}");
    assert_eq!(out.lines().count(), 4, "{out}");
}

#[test]
fn operator_tools_run() {
    let dir = tempfile::tempdir().unwrap();
    let units = dir.path().join("units");
    let (ok, _) = run(
        &[
            "timer",
            "arch",
            "--output",
            "/etc/pacman.d/mirrorlist",
            "--dir",
            units.to_str().unwrap(),
            "--binary",
            "/usr/local/bin/raven-mirrors",
        ],
        "",
    );
    assert!(ok);
    let service = std::fs::read_to_string(units.join("raven-mirrors.service")).unwrap();
    assert!(
        service.contains("ExecStart=/usr/local/bin/raven-mirrors --allow-root --save"),
        "{service}"
    );
    assert!(units.join("raven-mirrors.timer").is_file());

    let hooks = dir.path().join("hooks");
    let (ok, _) = run(
        &[
            "hook",
            "arch",
            "--output",
            "/etc/pacman.d/mirrorlist",
            "--dir",
            hooks.to_str().unwrap(),
        ],
        "",
    );
    assert!(ok);
    let hook = std::fs::read_to_string(hooks.join("raven-mirrors.hook")).unwrap();
    assert!(hook.contains("Target = pacman-mirrorlist"), "{hook}");

    let (ok, out) = run(&["config-example"], "");
    assert!(ok && out.contains("[defaults]"), "{out}");
    let (ok, out) = run(&["history"], "");
    assert!(ok && out.contains("mirrors remembered"), "{out}");
    // A name that is not a distribution is refused instead of written into a unit.
    let (ok, _) = run(
        &[
            "timer",
            "nonsense",
            "--output",
            "/x",
            "--dir",
            units.to_str().unwrap(),
        ],
        "",
    );
    assert!(!ok);
}

#[test]
fn probe_explains_a_local_mirror() {
    let base = serve();
    let (ok, out) = run(&["probe", &format!("{base}/good/t.db")], "");
    assert!(ok, "{out}");
    for word in ["DNS", "TCP", "HTTP", "median"] {
        assert!(out.contains(word), "{out}");
    }
    let (ok, _) = run(&["probe", "ftp://example.org/"], "");
    assert!(!ok);
}

#[test]
fn profiles_are_known_by_name_and_unknown_ones_are_refused() {
    let (ok, out) = run(&["--help"], "");
    assert!(ok, "{out}");
    assert!(out.contains("--profile"), "{out}");
    let refused = Command::new(env!("CARGO_BIN_EXE_raven-mirrors"))
        .args(["--profile", "turbo", "arch"])
        .env("XDG_STATE_HOME", env!("CARGO_TARGET_TMPDIR"))
        .env("XDG_CONFIG_HOME", env!("CARGO_TARGET_TMPDIR"))
        .output()
        .unwrap();
    assert!(!refused.status.success());
    let err = String::from_utf8_lossy(&refused.stderr).to_string();
    for name in ["normal", "fast", "vpn", "weak"] {
        assert!(err.contains(name), "{err}");
    }
}

/// A profile changes timing and concurrency only; the verification result stays the same,
/// and an option given on the command line still beats the profile.
#[test]
fn a_profile_run_gives_the_same_verified_list() {
    let base = serve();
    let input = format!("{base}/good/\n{base}/good2/\n{base}/stale/\n{base}/broken/\n");
    for profile in ["fast", "vpn", "weak"] {
        let (ok, out) = run(
            &[
                "--profile",
                profile,
                "--concurrency",
                "2",
                "--protocol",
                "http",
                "--allow-root",
                "--disable-comments",
                "stdin",
                "--path-to-test",
                "t.files",
                "--path-to-verify",
                "t.db",
                "--output-prefix",
                "Server = ",
            ],
            &input,
        );
        assert!(ok, "{profile}: {out}");
        let mut lines: Vec<&str> = out.lines().collect();
        lines.sort_unstable();
        assert_eq!(
            lines,
            [
                format!("Server = {base}/good/"),
                format!("Server = {base}/good2/")
            ],
            "{profile}"
        );
    }
}

/// `loaded` counts what the sources listed, `filtered` what the filters left.
#[test]
fn the_report_tells_loaded_from_filtered() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("report.json");
    // Six lines, one of them listed twice: five distinct mirrors survive the filters.
    let input = format!(
        "{base}/good/\n{base}/good/\n{base}/good2/\n{base}/stale/\n{base}/broken/\n{base}/missing/\n"
    );
    let (ok, out) = run(
        &[
            "--protocol",
            "http",
            "--allow-root",
            "--disable-comments",
            "--report",
            "json",
            "--report-file",
            report.to_str().unwrap(),
            "stdin",
            "--path-to-test",
            "t.files",
            "--path-to-verify",
            "t.db",
            "--output-prefix",
            "Server = ",
        ],
        &input,
    );
    assert!(ok, "{out}");
    let json = std::fs::read_to_string(&report).unwrap();
    assert!(json.contains("\"loaded\": 6"), "{json}");
    assert!(json.contains("\"filtered\": 5"), "{json}");
}
