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

/// First bytes of every xz stream.
pub const XZ_MAGIC: [u8; 6] = [0xfd, b'7', b'z', b'X', b'Z', 0];
/// Most memory an xz stream may ask the decoder for, in KiB. Pacman databases need little.
const XZ_MEMORY_KIB: u32 = 64 * 1024;

pub fn xz(data: &[u8]) -> impl Read + '_ {
    lzma_rust2::XzReader::new_mem_limit(data, false, XZ_MEMORY_KIB)
}

fn unpack(data: &[u8]) -> Result<Box<dyn Read + '_>, String> {
    if data.starts_with(&[0x1f, 0x8b]) {
        Ok(Box::new(flate2::read::GzDecoder::new(data)))
    } else if data.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        let decoder = ruzstd::decoding::StreamingDecoder::new(data).map_err(|e| e.to_string())?;
        Ok(Box::new(decoder))
    } else if data.starts_with(&XZ_MAGIC) {
        Ok(Box::new(xz(data)))
    } else {
        Err("not a gzip, zstd or xz database".into())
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

    /// EndeavourOS serves its database as xz, made with the real `xz` tool.
    #[test]
    fn reads_an_xz_database() {
        let data = include_bytes!("testdata/sample.db.xz");
        assert!(data.starts_with(&XZ_MAGIC));
        assert_eq!(
            inspect(data, 100).unwrap(),
            Info {
                packages: 3,
                newest: 9
            }
        );
    }

    /// Made with `xz -9` (64 MiB dictionary): more memory than a database may ask for.
    #[test]
    fn an_xz_stream_that_wants_too_much_memory_is_refused() {
        let err = inspect(include_bytes!("testdata/hungry.db.xz"), 100).unwrap_err();
        assert!(err.contains("memory"), "{err}");
    }

    #[test]
    fn a_damaged_xz_database_is_rejected() {
        let data = include_bytes!("testdata/sample.db.xz");
        assert!(inspect(&data[..data.len() / 2], 100).is_err());
        let mut flipped = data.to_vec();
        let middle = flipped.len() / 2;
        flipped[middle] ^= 0xff;
        assert!(inspect(&flipped, 100).is_err());
    }

    #[test]
    fn rejects_junk_future_and_truncated() {
        assert!(inspect(b"<html>error</html>", 100).is_err());
        assert!(inspect(&sample(&[1_000_000]), 100).is_err());
        let full = sample(&[1, 2, 3]);
        assert!(inspect(&full[..full.len() / 3], 100).is_err());
    }
}
