//! Throws random and damaged input at every parser. Nothing may panic or hang,
//! whatever a hostile mirror, list or file sends.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use crate::filter::sync::{self, Sort};
use crate::targets::manjaro::{self, Branch};
use crate::targets::{Paths, blackarch, cachyos, chaotic, endeavouros, openbsd, stdin};
use crate::tools::{compare, hook, import, lint, mirrorlist};
use crate::verify::{database, signature, versions};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

/// Rounds per parser; `RAVEN_SMOKE_ROUNDS` raises it for a long soak run.
fn rounds() -> usize {
    std::env::var("RAVEN_SMOKE_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4000)
}

const NASTY: &[&str] = &[
    "\0",
    "\r\n",
    "%BUILDDATE%\n99999999999999999999\n",
    "%VERSION%\n1:2~3-4\n",
    "Server = ",
    "https://",
    "http://[::1]:99999/",
    "https://a.example/$repo/$arch",
    "$repo",
    "$arch",
    "../",
    "%00",
    "\u{feff}",
    "\u{202e}",
    "日本語",
    "-9223372036854775808",
    "18446744073709551616",
    "1e999",
    "NaN",
    "{\"urls\":[",
    "{\"mirrors\":[{\"url\":",
    "[[",
    "\"",
    "\\",
    "#",
    "##",
    "|",
    "@",
    " ",
    "\t",
];

fn paths() -> Paths {
    Paths {
        test: "t.files".into(),
        verify: Some("t.db".into()),
    }
}

fn text(rng: &mut fastrand::Rng, seeds: &[&str]) -> String {
    let mut out = if rng.bool() && !seeds.is_empty() {
        seeds[rng.usize(..seeds.len())].to_string()
    } else {
        String::new()
    };
    for _ in 0..rng.usize(0..12) {
        match rng.u8(0..5) {
            0 => out.push_str(NASTY[rng.usize(..NASTY.len())]),
            1 => out.extend((0..rng.usize(0..40)).map(|_| rng.char(' '..='~'))),
            2 => {
                if !out.is_empty() {
                    let mut at = rng.usize(..=out.len());
                    while !out.is_char_boundary(at) {
                        at -= 1;
                    }
                    out.truncate(at);
                }
            }
            3 => out.push('\n'),
            _ => out.extend((0..rng.usize(0..8)).map(|_| rng.char('\u{80}'..='\u{2fff}'))),
        }
    }
    out
}

fn bytes(rng: &mut fastrand::Rng, seed: &[u8]) -> Vec<u8> {
    let mut out = if rng.bool() {
        seed.to_vec()
    } else {
        (0..rng.usize(0..400)).map(|_| rng.u8(..)).collect()
    };
    for _ in 0..rng.usize(0..6) {
        if out.is_empty() {
            break;
        }
        let at = rng.usize(..out.len());
        match rng.u8(0..4) {
            0 => out[at] ^= 1 << rng.u8(0..8),
            1 => out.truncate(at),
            2 => out.insert(at, rng.u8(..)),
            _ => {
                out.remove(at);
            }
        }
    }
    out
}

/// Runs `f` on `rounds` inputs; reports the input that panicked or was slow.
fn hammer<T: std::fmt::Debug>(name: &str, mut make: impl FnMut() -> T, f: impl Fn(&T)) {
    for _ in 0..rounds() {
        let input = make();
        let start = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| f(&input)));
        assert!(result.is_ok(), "{name} panicked on {input:?}");
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "{name} took {:?} on {input:?}",
            start.elapsed()
        );
    }
}

const LIST: &str = "## Germany\nServer = https://a.example/$repo/os/$arch\n#Server = http://b.example/x/\nIN|https://c.example/$repo|c\n";
const STATUS: &str = r#"{"urls":[{"url":"https://a.example/","score":1.5,"delay":30,"completion_pct":1.0,"country_code":"DE"}]}"#;
const CACHY: &str =
    r#"{"mirrors":[{"url":"https://a.example/","country_code":"DE","delay_seconds":1}]}"#;
const DESC: &str = "%NAME%\nbash\n\n%VERSION%\n5.2.0-1\n\n%FILENAME%\nbash-5.2.0-1-x86_64.pkg.tar.zst\n\n%CSIZE%\n100\n\n%SHA256SUM%\nabc\n\n%BUILDDATE%\n100\n";

#[test]
fn list_parsers_survive_hostile_text() {
    let mut rng = fastrand::Rng::with_seed(1);
    let p = paths();
    hammer(
        "blackarch",
        || text(&mut rng, &[LIST]),
        |t| {
            let _ = blackarch::parse(t, &p);
        },
    );
    let mut rng = fastrand::Rng::with_seed(2);
    hammer(
        "chaotic",
        || text(&mut rng, &[LIST]),
        |t| {
            let _ = chaotic::parse(t, &p);
        },
    );
    let mut rng = fastrand::Rng::with_seed(3);
    hammer(
        "endeavouros",
        || text(&mut rng, &[LIST]),
        |t| {
            let _ = endeavouros::parse(t, &p);
        },
    );
    let mut rng = fastrand::Rng::with_seed(4);
    hammer(
        "openbsd",
        || text(&mut rng, &[LIST]),
        |t| {
            let _ = openbsd::parse(t, &p);
        },
    );
    let mut rng = fastrand::Rng::with_seed(5);
    hammer(
        "stdin",
        || text(&mut rng, &[LIST]),
        |t| {
            let _ = stdin::parse(t, &p, "|");
        },
    );
    let mut rng = fastrand::Rng::with_seed(6);
    hammer(
        "cachyos",
        || text(&mut rng, &[LIST, CACHY]),
        |t| {
            let _ = cachyos::parse(t, &p, 10);
        },
    );
}

#[test]
fn json_parsers_survive_hostile_text() {
    let mut rng = fastrand::Rng::with_seed(7);
    let p = paths();
    hammer(
        "sync",
        || text(&mut rng, &[STATUS]),
        |t| {
            let _ = sync::parse(t, &p, 0.9, 3600, Sort::ScoreAsc);
            let _ = sync::parse(t, &p, 0.0, i64::MAX, Sort::Random);
        },
    );
    let mut rng = fastrand::Rng::with_seed(8);
    hammer(
        "manjaro",
        || {
            text(
                &mut rng,
                &[
                    r#"[{"url":"https://a/","country":"Germany","branches":[1,1,1],"last_sync":"00:10"}]"#,
                ],
            )
        },
        |t| {
            let _ = manjaro::parse(t, &p, Branch::Stable, 10);
        },
    );
    let mut rng = fastrand::Rng::with_seed(9);
    hammer(
        "history",
        || {
            text(
                &mut rng,
                &[r#"{"version":2,"mirrors":{}}"#, r#"{"version":1}"#],
            )
        },
        |t| {
            let _ = crate::history::migrate::parse(t, 2);
        },
    );
}

#[test]
fn mirrorlist_tools_survive_hostile_text() {
    let mut rng = fastrand::Rng::with_seed(10);
    hammer(
        "lint",
        || text(&mut rng, &[LIST]),
        |t| {
            let _ = lint::lint(t);
        },
    );
    let mut rng = fastrand::Rng::with_seed(11);
    hammer(
        "import",
        || {
            text(
                &mut rng,
                &[LIST, "https://a.example/archlinux/extra/os/x86_64\n"],
            )
        },
        |t| {
            let _ = import::parse(t, true);
            let _ = import::parse(t, false);
            let _ = import::normalise(t);
        },
    );
    let mut rng = fastrand::Rng::with_seed(12);
    hammer(
        "compare",
        || (text(&mut rng, &[LIST]), text(&mut rng, &[LIST])),
        |(a, b)| {
            let _ = compare::compare(a, b);
        },
    );
    let mut rng = fastrand::Rng::with_seed(13);
    hammer(
        "pacnew",
        || (text(&mut rng, &[LIST]), text(&mut rng, &[LIST])),
        |(a, b)| {
            let _ = hook::merge_pacnew(a, b);
        },
    );
    let mut rng = fastrand::Rng::with_seed(14);
    hammer(
        "lines",
        || text(&mut rng, &[LIST]),
        |t| {
            let _ = mirrorlist::parse_lines(t);
        },
    );
    let mut rng = fastrand::Rng::with_seed(15);
    hammer(
        "mirror url",
        || text(&mut rng, &["https://a.example/x/", "http://[::1]/"]),
        |t| {
            let _ = crate::mirror::parse_base(t);
        },
    );
}

#[test]
fn version_logic_survives_hostile_text() {
    let mut rng = fastrand::Rng::with_seed(16);
    hammer(
        "vercmp",
        || {
            (
                text(&mut rng, &["1:2.0-1", "1.0~rc1"]),
                text(&mut rng, &["2.0-1"]),
            )
        },
        |(a, b)| {
            let ab = versions::vercmp(a, b);
            let ba = versions::vercmp(b, a);
            assert_eq!(ab, ba.reverse(), "vercmp is not antisymmetric");
            assert_eq!(versions::vercmp(a, a), std::cmp::Ordering::Equal);
        },
    );
    let mut rng = fastrand::Rng::with_seed(17);
    hammer(
        "desc",
        || text(&mut rng, &[DESC]),
        |t| {
            let _ = versions::parse_desc(t);
        },
    );
    let mut rng = fastrand::Rng::with_seed(18);
    hammer(
        "status",
        || {
            text(
                &mut rng,
                &["[GNUPG:] GOODSIG ABCD x\n[GNUPG:] VALIDSIG ABCD 2020-01-01\n"],
            )
        },
        |t| {
            let _ = signature::parse_status(t);
        },
    );
}

#[test]
fn database_readers_survive_damaged_archives() {
    let gz = database::sample(&[5, 9, 7]);
    let xz = include_bytes!("verify/testdata/sample.db.xz").to_vec();
    let hungry = include_bytes!("verify/testdata/hungry.db.xz").to_vec();
    let mut rng = fastrand::Rng::with_seed(19);
    for seed in [gz, xz, hungry] {
        hammer(
            "inspect",
            || bytes(&mut rng, &seed),
            |d| {
                let _ = database::inspect(d, 100);
                let _ = versions::read_database(d);
            },
        );
    }
}

/// The generator must reach the code behind the first syntax check, or the run proves little.
#[test]
fn the_generator_produces_input_the_parsers_accept() {
    let p = paths();
    let mut rng = fastrand::Rng::with_seed(99);
    let (mut lists, mut jsons, mut archives) = (0, 0, 0);
    for _ in 0..2000 {
        if blackarch::parse(&text(&mut rng, &[LIST]), &p).is_ok_and(|l| !l.is_empty()) {
            lists += 1;
        }
        if sync::parse(
            &text(&mut rng, &[STATUS]),
            &p,
            0.0,
            i64::MAX,
            Sort::ScoreAsc,
        )
        .is_ok_and(|l| !l.is_empty())
        {
            jsons += 1;
        }
        if database::inspect(&bytes(&mut rng, &database::sample(&[5, 9])), 100).is_ok() {
            archives += 1;
        }
    }
    assert!(
        lists > 50 && jsons > 50 && archives > 50,
        "{lists} {jsons} {archives}"
    );
}
