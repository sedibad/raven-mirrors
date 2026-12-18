//! Package versions in a pacman database, and libalpm's version ordering.
//!
//! `rpmvercmp` and `vercmp` follow libalpm (`alpm_pkg_vercmp`) step by step so
//! that "newer" and "outdated" agree with what pacman itself would decide.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::Read;

const MAX_UNPACKED: u64 = 512 << 20;
const MAX_ENTRY: u64 = 1 << 20;

/// One `desc` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub filename: String,
    /// Compressed size in bytes.
    pub csize: u64,
    pub sha256: String,
    /// Unix seconds.
    pub builddate: u64,
}

/// First line after a `%HEADER%` line.
fn field<'a>(desc: &'a str, header: &str) -> Result<&'a str, String> {
    let mut lines = desc.lines();
    lines
        .find(|l| *l == header)
        .ok_or(format!("missing {header}"))?;
    lines
        .next()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or(format!("empty {header}"))
}

fn number(desc: &str, header: &str) -> Result<u64, String> {
    field(desc, header)?
        .parse()
        .map_err(|_| format!("bad number in {header}"))
}

/// Parses the text of one `desc` file.
pub fn parse_desc(desc: &str) -> Result<Package, String> {
    Ok(Package {
        name: field(desc, "%NAME%")?.to_string(),
        version: field(desc, "%VERSION%")?.to_string(),
        filename: field(desc, "%FILENAME%")?.to_string(),
        csize: number(desc, "%CSIZE%")?,
        sha256: field(desc, "%SHA256SUM%")?.to_string(),
        builddate: number(desc, "%BUILDDATE%")?,
    })
}

/// Fails, instead of silently cutting, once more than `left` bytes come out.
struct Capped<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.left = self
            .left
            .checked_sub(n as u64)
            .ok_or_else(|| std::io::Error::other("database larger than the allowed size"))?;
        Ok(n)
    }
}

/// Decompresses a gzip, zstd or xz database with a hard size limit.
pub fn unpack(data: &[u8]) -> Result<impl Read + '_, String> {
    let inner: Box<dyn Read + '_> = if data.starts_with(&[0x1f, 0x8b]) {
        Box::new(flate2::read::GzDecoder::new(data))
    } else if data.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        let decoder = ruzstd::decoding::StreamingDecoder::new(data).map_err(|e| e.to_string())?;
        Box::new(decoder)
    } else if data.starts_with(&super::database::XZ_MAGIC) {
        Box::new(super::database::xz(data))
    } else {
        return Err("not a gzip, zstd or xz database".into());
    };
    Ok(Capped {
        inner,
        left: MAX_UNPACKED,
    })
}

/// Reads every package of a database. Any malformed entry fails the lot,
/// because a half-read database would make a mirror look worse or better than it is.
pub fn read_database(data: &[u8]) -> Result<Vec<Package>, String> {
    let mut archive = tar::Archive::new(unpack(data)?);
    let mut packages = Vec::new();
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.path().map_err(|e| e.to_string())?.ends_with("desc") {
            continue;
        }
        if entry.size() > MAX_ENTRY {
            return Err("desc entry too large".into());
        }
        let mut text = String::new();
        entry
            .take(MAX_ENTRY)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        packages.push(parse_desc(&text)?);
    }
    if packages.is_empty() {
        return Err("database has no packages".into());
    }
    Ok(packages)
}

fn is_alpha(c: Option<u8>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphabetic())
}

/// libalpm's `rpmvercmp` on plain version strings.
pub fn rpmvercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut one, mut two) = (0, 0);
    let (mut p1, mut p2) = (0, 0);
    while one < a.len() && two < b.len() {
        while a.get(one).is_some_and(|c| !c.is_ascii_alphanumeric()) {
            one += 1;
        }
        while b.get(two).is_some_and(|c| !c.is_ascii_alphanumeric()) {
            two += 1;
        }
        if one >= a.len() || two >= b.len() {
            break;
        }
        // Different separator lengths decide on their own.
        if one - p1 != two - p2 {
            return (one - p1).cmp(&(two - p2));
        }
        (p1, p2) = (one, two);
        let numeric = a.get(one).is_some_and(u8::is_ascii_digit);
        let in_class = |c: &u8| {
            if numeric {
                c.is_ascii_digit()
            } else {
                c.is_ascii_alphabetic()
            }
        };
        while a.get(p1).is_some_and(in_class) {
            p1 += 1;
        }
        while b.get(p2).is_some_and(in_class) {
            p2 += 1;
        }
        let mut seg1 = a.get(one..p1).unwrap_or_default();
        let mut seg2 = b.get(two..p2).unwrap_or_default();
        if seg1.is_empty() {
            return Ordering::Less;
        }
        if seg2.is_empty() {
            // A number always beats letters.
            return if numeric {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        if numeric {
            let zeros = |s: &[u8]| s.iter().take_while(|c| **c == b'0').count();
            seg1 = seg1.get(zeros(seg1)..).unwrap_or_default();
            seg2 = seg2.get(zeros(seg2)..).unwrap_or_default();
            // More digits wins.
            let by_len = seg1.len().cmp(&seg2.len());
            if by_len != Ordering::Equal {
                return by_len;
            }
        }
        let by_bytes = seg1.cmp(seg2);
        if by_bytes != Ordering::Equal {
            return by_bytes;
        }
        (one, two) = (p1, p2);
    }
    let (c1, c2) = (a.get(one).copied(), b.get(two).copied());
    if c1.is_none() && c2.is_none() {
        Ordering::Equal
    } else if (c1.is_none() && !is_alpha(c2)) || is_alpha(c1) {
        // Trailing letters (1.0rc1) are older than nothing, trailing numbers newer.
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

/// Splits `[epoch:]version[-release]`. The release starts at the last dash,
/// and a missing epoch means 0.
fn split_evr(evr: &str) -> (&str, &str, Option<&str>) {
    let (rest, release) = match evr.rsplit_once('-') {
        Some((rest, release)) => (rest, Some(release)),
        None => (evr, None),
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    match rest.get(digits..).and_then(|t| t.strip_prefix(':')) {
        Some(version) => {
            let epoch = rest.get(..digits).unwrap_or_default();
            (if epoch.is_empty() { "0" } else { epoch }, version, release)
        }
        None => ("0", rest, release),
    }
}

/// libalpm's `alpm_pkg_vercmp`: epoch, then version, then release if both have one.
pub fn vercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let ((e1, v1, r1), (e2, v2, r2)) = (split_evr(a), split_evr(b));
    rpmvercmp(e1, e2)
        .then_with(|| rpmvercmp(v1, v2))
        .then_with(|| match (r1, r2) {
            (Some(r1), Some(r2)) => rpmvercmp(r1, r2),
            _ => Ordering::Equal,
        })
}

/// A package whose versions differ between reference and mirror.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub name: String,
    pub reference: String,
    pub mirror: String,
}

/// How a mirror compares to a reference database.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Diff {
    /// In the reference, absent on the mirror.
    pub missing: Vec<String>,
    /// The mirror has an older version.
    pub outdated: Vec<Change>,
    /// The mirror has a newer version than the reference.
    pub newer: Vec<Change>,
    /// Same version on both.
    pub same: usize,
    /// Distinct package names in the reference.
    pub total: usize,
}

impl Diff {
    /// Share of reference packages the mirror lacks or has stale, 0 to 1.
    pub fn lag_ratio(&self) -> f64 {
        if self.total == 0 {
            return 0.0;
        }
        (self.missing.len() + self.outdated.len()) as f64 / self.total as f64
    }
}

/// Newest version per name; a database should not repeat names, but a bad one may.
fn newest_by_name(packages: &[Package]) -> HashMap<&str, &str> {
    let mut map: HashMap<&str, &str> = HashMap::new();
    for p in packages {
        let slot = map.entry(&p.name).or_insert(&p.version);
        if vercmp(&p.version, slot) == Ordering::Greater {
            *slot = &p.version;
        }
    }
    map
}

/// Compares a mirror's package list with the reference's. Lists come out sorted by name.
pub fn diff(reference: &[Package], mirror: &[Package]) -> Diff {
    let (want, have) = (newest_by_name(reference), newest_by_name(mirror));
    let mut names: Vec<&str> = want.keys().copied().collect();
    names.sort_unstable();
    let mut out = Diff {
        total: names.len(),
        ..Diff::default()
    };
    for name in names {
        let (Some(reference), Some(mirror)) = (want.get(name), have.get(name)) else {
            out.missing.push(name.to_string());
            continue;
        };
        let change = || Change {
            name: name.to_string(),
            reference: reference.to_string(),
            mirror: mirror.to_string(),
        };
        match vercmp(mirror, reference) {
            Ordering::Less => out.outdated.push(change()),
            Ordering::Greater => out.newer.push(change()),
            Ordering::Equal => out.same += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use Ordering::{Equal, Greater, Less};

    fn desc(name: &str, version: &str, date: u64) -> String {
        format!(
            "%FILENAME%\n{name}-{version}-x86_64.pkg.tar.zst\n\n%NAME%\n{name}\n\n%VERSION%\n{version}\n\n\
             %CSIZE%\n1234\n\n%SHA256SUM%\nabcdef\n\n%BUILDDATE%\n{date}\n"
        )
    }

    fn pkg(name: &str, version: &str) -> Package {
        parse_desc(&desc(name, version, 1)).unwrap()
    }

    fn database(entries: &[(&str, &str)]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        for (name, version) in entries {
            let body = desc(name, version, 1_700_000_000);
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            tar.append_data(
                &mut header,
                format!("{name}-{version}/desc"),
                body.as_bytes(),
            )
            .unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn parses_every_field() {
        let p = parse_desc(&desc("bash", "1:5.2-3", 99)).unwrap();
        assert_eq!(p.name, "bash");
        assert_eq!(p.version, "1:5.2-3");
        assert_eq!(p.filename, "bash-1:5.2-3-x86_64.pkg.tar.zst");
        assert_eq!((p.csize, p.builddate), (1234, 99));
        assert_eq!(p.sha256, "abcdef");
    }

    #[test]
    fn rejects_incomplete_desc() {
        assert!(
            parse_desc("%NAME%\nbash\n")
                .unwrap_err()
                .contains("%VERSION%")
        );
        let bad = desc("a", "1", 1).replace("1234", "12x4");
        assert!(parse_desc(&bad).unwrap_err().contains("%CSIZE%"));
        assert!(parse_desc("%NAME%\n\n%VERSION%\n1\n").is_err());
    }

    #[test]
    fn reads_gzip_database_and_skips_other_files() {
        let packages = read_database(&database(&[("a", "1-1"), ("b", "2-1")])).unwrap();
        let names: Vec<_> = packages.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn rejects_bad_databases() {
        assert!(read_database(b"<html>").is_err());
        let full = database(&[("a", "1-1")]);
        assert!(read_database(&full[..full.len() / 2]).is_err());
        assert!(read_database(&database(&[])).is_err());
    }

    #[test]
    fn reads_zstd_database() {
        let raw = {
            let gz = database(&[("a", "1-1")]);
            let mut tar = Vec::new();
            unpack(&gz).unwrap().read_to_end(&mut tar).unwrap();
            tar
        };
        let zst = ruzstd::encoding::compress_to_vec(
            raw.as_slice(),
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        assert_eq!(read_database(&zst).unwrap().len(), 1);
    }

    #[test]
    fn size_cap_fails_loudly() {
        let mut capped = Capped {
            inner: std::io::repeat(0),
            left: 10,
        };
        let mut sink = Vec::new();
        assert!(capped.read_to_end(&mut sink).is_err());
    }

    #[test]
    fn rpmvercmp_basics() {
        let cases = [
            ("1.5.0", "1.5.0", Equal),
            ("1.5.1", "1.5.0", Greater),
            ("1.5.0", "1.5.1", Less),
            ("1.0.10", "1.0.9", Greater),
            ("1.01", "1.1", Equal),
            ("1.0", "1.0.0", Less),
            ("1.0.0", "1.0", Greater),
            ("1.0a", "1.0", Less),
            ("1.0rc1", "1.0", Less),
            ("1.0", "1.0.1", Less),
            ("1.0a", "1.0alpha", Less),
            ("1.0alpha", "1.0b", Less),
            ("1.0b", "1.0beta", Less),
            ("1.0beta", "1.0rc", Less),
            ("1.0rc", "1.0", Less),
            ("1.0", "1.a", Greater),
            ("1.a", "1.0", Less),
            ("a", "1", Less),
            ("1.1", "1_1", Equal),
            ("1.1", "1..1", Less),
            ("1.0.1", "1.0.", Greater),
            ("2.0", "2.0.", Less),
            ("", "1", Less),
            ("1", "", Greater),
            // pacman has no special tilde. alpm-pkgver(7): any non-alphanumeric character
            // is a plain delimiter, and an extra segment after a delimiter makes a version
            // newer, even a letters-only one. So 1.0~rc1 is NEWER than 1.0 here, unlike in
            // rpm and dpkg. Only letters glued to the number (1.0rc1) make it older.
            ("1.0~rc1", "1.0", Greater),
            ("1.0~rc1", "1.0.rc1", Equal),
            ("1.0~rc1", "1.0rc1", Greater),
            ("1.0~1", "1.0", Greater),
        ];
        for (a, b, want) in cases {
            assert_eq!(rpmvercmp(a, b), want, "{a} vs {b}");
            assert_eq!(rpmvercmp(b, a), want.reverse(), "{b} vs {a}");
        }
    }

    #[test]
    fn vercmp_epoch_and_release() {
        let cases = [
            ("1:1.0", "2.0", Greater),
            ("1:1.0-1", "1:1.0-1", Equal),
            ("0:1.0", "1.0", Equal),
            (":1.0", "1.0", Equal),
            ("2:1.0", "1:9.9", Greater),
            ("1.0-1", "1.0-2", Less),
            ("1.0-10", "1.0-9", Greater),
            ("1.0-1", "1.0", Equal),
            ("1.0", "1.0-5", Equal),
            ("1.0-1", "1.1-1", Less),
            ("1.0.r5-2", "1.0-3", Greater),
            ("1.0-1.1", "1.0-1", Greater),
            ("1-2-3", "1-2-4", Less),
        ];
        for (a, b, want) in cases {
            assert_eq!(vercmp(a, b), want, "{a} vs {b}");
            assert_eq!(vercmp(b, a), want.reverse(), "{b} vs {a}");
        }
    }

    #[test]
    fn diff_sorts_packages_into_classes() {
        let reference = [
            pkg("bash", "5.2-2"),
            pkg("glibc", "2.40-1"),
            pkg("zlib", "1:1.3-1"),
            pkg("curl", "8.5-1"),
            pkg("vim", "9.1-1"),
        ];
        let mirror = [
            pkg("bash", "5.2-2"),
            pkg("glibc", "2.39-4"),
            pkg("zlib", "1:1.4-1"),
            pkg("curl", "8.5-1"),
            pkg("extra", "1-1"),
        ];
        let d = diff(&reference, &mirror);
        assert_eq!(d.missing, ["vim"]);
        assert_eq!(d.same, 2);
        assert_eq!(d.total, 5);
        assert_eq!(d.outdated.len(), 1);
        assert_eq!(d.outdated[0].name, "glibc");
        assert_eq!(d.outdated[0].mirror, "2.39-4");
        assert_eq!(d.newer.len(), 1);
        assert_eq!(d.newer[0].name, "zlib");
        assert_eq!(d.lag_ratio(), 2.0 / 5.0);
    }

    #[test]
    fn identical_and_empty_diffs_do_not_lag() {
        let list = [pkg("a", "1-1"), pkg("b", "1-1")];
        assert_eq!(diff(&list, &list).lag_ratio(), 0.0);
        assert_eq!(diff(&[], &list).lag_ratio(), 0.0);
        assert_eq!(diff(&list, &[]).lag_ratio(), 1.0);
    }

    #[test]
    fn duplicate_names_count_once_at_their_newest_version() {
        let reference = [pkg("a", "2-1"), pkg("a", "1-1")];
        let mirror = [pkg("a", "1-1"), pkg("a", "2-1")];
        let d = diff(&reference, &mirror);
        assert_eq!((d.total, d.same), (1, 1));
    }

    #[test]
    fn diff_from_real_database_bytes() {
        let reference = read_database(&database(&[("a", "2-1"), ("b", "1-1")])).unwrap();
        let mirror = read_database(&database(&[("a", "1-1")])).unwrap();
        let d = diff(&reference, &mirror);
        assert_eq!((d.outdated.len(), d.missing.len()), (1, 1));
        assert_eq!(d.lag_ratio(), 1.0);
    }

    #[test]
    fn unpack_reads_xz_and_still_refuses_junk() {
        let mut out = Vec::new();
        unpack(include_bytes!("testdata/sample.db.xz").as_slice())
            .unwrap()
            .read_to_end(&mut out)
            .unwrap();
        assert!(out.windows(7).any(|w| w == b"p0-1/de"));
        assert!(unpack(b"<html>nope</html>").is_err());
    }
}
