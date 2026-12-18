//! Detached signature check of a package database, done by `gpgv`.
//!
//! The only pure Rust OpenPGP library available today pulls in crates with
//! open timing side channel advisories (RUSTSEC-2023-0071, RUSTSEC-2026-0387,
//! RUSTSEC-2026-0620), so the check is handed to `gpgv`, the small verify-only
//! program that ships with GnuPG on every Arch system. It reads the keyring
//! pacman itself uses, so the keys that count are the keys pacman trusts.
//!
//! `gpgv` trusts every key in the keyring it is given and knows no web of
//! trust. That is the same set pacman holds after `pacman-key --populate`.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where pacman keeps the keys it trusts, newest layout last.
const KEYRINGS: [&str; 2] = [
    "/etc/pacman.d/gnupg/pubring.gpg",
    "/etc/pacman.d/gnupg/pubring.kbx",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Good signature by a key in the keyring.
    Valid { key_id: String },
    /// The signature does not match the data, or its key is expired or revoked.
    Invalid,
    /// The mirror serves no signature file.
    NoSignature,
    /// The signing key is not in the keyring.
    KeyMissing,
    /// No verifier is available, so nothing was checked.
    Unavailable,
}

impl Outcome {
    pub fn is_valid(&self) -> bool {
        matches!(self, Self::Valid { .. })
    }

    /// Short words for the log.
    pub fn describe(&self) -> String {
        match self {
            Self::Valid { key_id } => format!("signed by {key_id}"),
            Self::Invalid => "BAD SIGNATURE".into(),
            Self::NoSignature => "no signature file".into(),
            Self::KeyMissing => "signed by a key that is not in the keyring".into(),
            Self::Unavailable => "not checked".into(),
        }
    }
}

pub trait Verifier: Send + Sync {
    fn verify(&self, data: &[u8], signature: Option<&[u8]>) -> Outcome;
}

/// Runs `gpgv` against a keyring.
#[derive(Debug, Clone)]
pub struct Gpgv {
    binary: PathBuf,
    keyring: PathBuf,
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

impl Gpgv {
    /// Finds `gpgv` and a keyring. `keyring` overrides the pacman default.
    pub fn locate(keyring: Option<&Path>) -> Result<Self, String> {
        let binary = find_in_path("gpgv").ok_or("gpgv is not installed (package gnupg)")?;
        let keyring = match keyring {
            Some(path) if path.is_file() => path.to_path_buf(),
            Some(path) => return Err(format!("keyring {} not found", path.display())),
            None => KEYRINGS
                .iter()
                .map(PathBuf::from)
                .find(|p| p.is_file())
                .ok_or("no pacman keyring found (run pacman-key --init, or pass --keyring)")?,
        };
        Ok(Self { binary, keyring })
    }

    #[cfg(test)]
    fn with(binary: PathBuf, keyring: PathBuf) -> Self {
        Self { binary, keyring }
    }

    fn run(&self, data: &[u8], signature: &[u8]) -> std::io::Result<Outcome> {
        let dir = tempfile::tempdir()?;
        let (data_path, sig_path) = (dir.path().join("data"), dir.path().join("data.sig"));
        std::fs::File::create(&data_path)?.write_all(data)?;
        std::fs::File::create(&sig_path)?.write_all(signature)?;
        let output = Command::new(&self.binary)
            .env_clear()
            .env("LC_ALL", "C")
            .arg("--homedir")
            .arg(dir.path())
            .arg("--keyring")
            .arg(&self.keyring)
            .args(["--status-fd", "1", "--"])
            .arg(&sig_path)
            .arg(&data_path)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        Ok(parse_status(&String::from_utf8_lossy(&output.stdout)))
    }
}

impl Verifier for Gpgv {
    fn verify(&self, data: &[u8], signature: Option<&[u8]>) -> Outcome {
        let Some(signature) = signature else {
            return Outcome::NoSignature;
        };
        self.run(data, signature).unwrap_or(Outcome::Unavailable)
    }
}

/// Reads gpg's machine readable status lines. Valid needs both GOODSIG and VALIDSIG.
pub fn parse_status(status: &str) -> Outcome {
    let (mut good, mut valid_sig, mut bad, mut missing) = (None, false, false, false);
    for line in status.lines() {
        let Some(rest) = line.strip_prefix("[GNUPG:] ") else {
            continue;
        };
        let mut words = rest.split_whitespace();
        match words.next() {
            Some("GOODSIG") => good = words.next().map(str::to_string),
            Some("VALIDSIG") => valid_sig = true,
            Some("BADSIG" | "EXPSIG" | "EXPKEYSIG" | "REVKEYSIG") => bad = true,
            Some("NO_PUBKEY") => missing = true,
            // ERRSIG <keyid> <pk> <hash> <class> <time> <rc>: rc 9 is a missing key.
            Some("ERRSIG") => match words.nth(5) {
                Some("9") => missing = true,
                _ => bad = true,
            },
            _ => {}
        }
    }
    match good {
        Some(key_id) if valid_sig && !bad => Outcome::Valid { key_id },
        _ if bad => Outcome::Invalid,
        _ if missing => Outcome::KeyMissing,
        _ => Outcome::Invalid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_lines_are_read_strictly() {
        let good = "[GNUPG:] NEWSIG\n[GNUPG:] GOODSIG ABCD1234 Packager\n[GNUPG:] VALIDSIG FPR 2026-01-01 1 0 4 0 1 10 00 FPR\n";
        assert_eq!(
            parse_status(good),
            Outcome::Valid {
                key_id: "ABCD1234".into()
            }
        );
        // A GOODSIG alone, without VALIDSIG, is not enough.
        assert_eq!(
            parse_status("[GNUPG:] GOODSIG ABCD Packager\n"),
            Outcome::Invalid
        );
        assert_eq!(
            parse_status("[GNUPG:] BADSIG ABCD Packager\n"),
            Outcome::Invalid
        );
        assert_eq!(
            parse_status("[GNUPG:] ERRSIG ABCD 1 8 00 1700000000 9 FPR\n[GNUPG:] NO_PUBKEY ABCD\n"),
            Outcome::KeyMissing
        );
        assert_eq!(
            parse_status("[GNUPG:] ERRSIG ABCD 1 8 00 1700000000 4 FPR\n"),
            Outcome::Invalid
        );
        assert_eq!(parse_status(""), Outcome::Invalid);
        // A bad signature next to a good one never passes.
        assert_eq!(
            parse_status("[GNUPG:] GOODSIG A x\n[GNUPG:] VALIDSIG F\n[GNUPG:] BADSIG B y\n"),
            Outcome::Invalid
        );
    }

    fn gpg(home: &Path, args: &[&str], stdin: Option<&[u8]>) -> bool {
        let mut child = Command::new("gpg")
            .arg("--homedir")
            .arg(home)
            .args(["--batch", "--yes", "--quiet"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        if let Some(bytes) = stdin {
            child.stdin.take().unwrap().write_all(bytes).unwrap();
        }
        child.wait().unwrap().success()
    }

    /// Real gpg and gpgv, skipped where they are not installed.
    #[test]
    fn real_signatures_are_checked() {
        let (Some(_), Some(gpgv)) = (find_in_path("gpg"), find_in_path("gpgv")) else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir(&home).unwrap();
        // gpg refuses a homedir that others can read.
        std::fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        assert!(gpg(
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
            ],
            None
        ));
        let data = dir.path().join("core.db");
        std::fs::write(&data, b"database bytes").unwrap();
        assert!(gpg(
            &home,
            &[
                "--detach-sign",
                "--output",
                dir.path().join("core.db.sig").to_str().unwrap(),
                data.to_str().unwrap()
            ],
            None
        ));
        let keyring = dir.path().join("ring.gpg");
        let exported = Command::new("gpg")
            .arg("--homedir")
            .arg(&home)
            .args(["--batch", "--export"])
            .output()
            .unwrap();
        std::fs::write(&keyring, exported.stdout).unwrap();
        let sig = std::fs::read(dir.path().join("core.db.sig")).unwrap();

        let verifier = Gpgv::with(gpgv.clone(), keyring);
        assert!(verifier.verify(b"database bytes", Some(&sig)).is_valid());
        assert_eq!(
            verifier.verify(b"database bytez", Some(&sig)),
            Outcome::Invalid
        );
        assert_eq!(
            verifier.verify(b"database bytes", None),
            Outcome::NoSignature
        );

        let empty = dir.path().join("empty.gpg");
        std::fs::write(&empty, b"").unwrap();
        let stranger = Gpgv::with(gpgv, empty);
        assert_eq!(
            stranger.verify(b"database bytes", Some(&sig)),
            Outcome::KeyMissing
        );
    }
}
