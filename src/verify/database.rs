//! Proves a download really is a pacman database and tells how new it is.
use std::collections::HashSet;
use std::io::Read;

const MAX_UNPACKED: u64 = 512 << 20;
const MAX_ENTRY: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Info {
    /// Unique package names
    pub packages: usize,
    /// Newest %BUILDDATE% in the database, unix seconds
    pub newest: u64,
}

/// Fails, instead of silently cutting, when the data is bigger than allowed.
struct Limit<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Limit<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            let mut probe = [0u8; 1];
            return match self.inner.read(&mut probe)? {
                0 => Ok(0),
                _ => Err(std::io::Error::other(
                    "database larger than the allowed size",
                )),
            };
        }
        let cap = usize::try_from(self.left)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let n = self.inner.read(buf.get_mut(..cap).unwrap_or_default())?;
        self.left -= n as u64;
        Ok(n)
    }
}

fn unpack(data: &[u8]) -> Result<Box<dyn Read + '_>, String> {
    if data.starts_with(&[0x1f, 0x8b]) {
        Ok(Box::new(flate2::read::GzDecoder::new(data)))
    } else if data.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        let decoder = ruzstd::decoding::StreamingDecoder::new(data).map_err(|e| e.to_string())?;
        Ok(Box::new(decoder))
    } else {
        Err("not a gzip or zstd database".into())
    }
}

fn field<'a>(desc: &'a str, name: &str) -> Option<&'a str> {
    let mut lines = desc.lines();
    lines.find(|l| *l == name)?;
    lines.next().map(str::trim)
}

pub fn inspect(data: &[u8], now: u64) -> Result<Info, String> {
    let mut archive = tar::Archive::new(Limit {
        inner: unpack(data)?,
        left: MAX_UNPACKED,
    });
    let mut names = HashSet::new();
    let mut newest = 0;
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.path().map_err(|e| e.to_string())?.ends_with("desc") {
            continue;
        }
        let mut desc = String::new();
        entry
            .take(MAX_ENTRY)
            .read_to_string(&mut desc)
            .map_err(|e| e.to_string())?;
        let date = field(&desc, "%BUILDDATE%").and_then(|d| d.parse::<u64>().ok());
        let date = date.ok_or("package entry without build date")?;
        // A date in the future would let a mirror fake being the newest.
        if date > now.saturating_add(3600) {
            return Err("build date is in the future".into());
        }
        let name = field(&desc, "%NAME%")
            .filter(|n| !n.is_empty())
            .ok_or("package entry without name")?;
        names.insert(name.to_string());
        newest = newest.max(date);
    }
    if names.is_empty() {
        return Err("database has no packages".into());
    }
    // Counting unique names stops padding with duplicate entries.
    Ok(Info {
        packages: names.len(),
        newest,
    })
}

/// Builds a small database for tests.
#[cfg(test)]
pub fn sample(dates: &[u64]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for (i, date) in dates.iter().enumerate() {
        let body = format!("%NAME%\np{i}\n\n%BUILDDATE%\n{date}\n");
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, format!("p{i}-1/desc"), body.as_bytes())
            .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_newest_date() {
        assert_eq!(
            inspect(&sample(&[5, 9, 7]), 100).unwrap(),
            Info {
                packages: 3,
                newest: 9
            }
        );
    }

    #[test]
    fn rejects_junk_future_and_truncated() {
        assert!(inspect(b"<html>error</html>", 100).is_err());
        assert!(inspect(&sample(&[1_000_000]), 100).is_err());
        let full = sample(&[1, 2, 3]);
        assert!(inspect(&full[..full.len() / 3], 100).is_err());
    }
}
