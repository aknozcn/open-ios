//! A writer for stored (uncompressed) zip archives, enough for an `.ipa`.
//! The same entries always give the same bytes.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The archive comment, by which an earlier archive of ours is recognized.
const COMMENT: &[u8] = b"unsigned iOS app archive written by openios build";
/// The comment of an archive written by `openios sign`.
const SIGNED_COMMENT: &[u8] = b"signed iOS app archive written by openios sign";

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
const END_LEN: usize = 22;
/// Made on Unix, so that the permissions are honoured; zip version 2.0.
const MADE_BY: u16 = (3 << 8) | 20;
const NEEDED: u16 = 20;
/// Names are UTF-8.
const UTF8: u16 = 1 << 11;
/// 1980-01-01 00:00, the first date the format knows.
const TIME: u16 = 0;
const DATE: u16 = (1 << 5) | 1;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "{0} is too large for a zip archive without zip64, which openios build does not write"
    )]
    TooLarge(String),
}

/// One member; the name of a folder ends in `/`.
pub struct Entry<'a> {
    pub name: String,
    pub data: &'a [u8],
    /// Unix permission bits.
    pub mode: u32,
}

const TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 1 == 1 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            bit += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

pub fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0, |crc, byte| {
        TABLE[usize::from(crc as u8 ^ byte)] ^ (crc >> 8)
    })
}

/// A size or offset as the format stores it. The largest value is the zip64
/// marker, so it does not fit either.
fn field32(value: usize, what: &str) -> Result<u32, Error> {
    u32::try_from(value)
        .ok()
        .filter(|v| *v != u32::MAX)
        .ok_or_else(|| Error::TooLarge(what.to_string()))
}

fn field16(value: usize, what: &str) -> Result<u16, Error> {
    u16::try_from(value)
        .ok()
        .filter(|v| *v != u16::MAX)
        .ok_or_else(|| Error::TooLarge(what.to_string()))
}

fn put16(out: &mut Vec<u8>, values: &[u16]) {
    values
        .iter()
        .for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
}

fn put32(out: &mut Vec<u8>, values: &[u32]) {
    values
        .iter()
        .for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
}

pub fn archive(entries: &[Entry]) -> Result<Vec<u8>, Error> {
    write(entries, COMMENT)
}

/// Like [`archive`], marked as written by `openios sign`.
pub fn archive_signed(entries: &[Entry]) -> Result<Vec<u8>, Error> {
    write(entries, SIGNED_COMMENT)
}

fn write(entries: &[Entry], comment: &[u8]) -> Result<Vec<u8>, Error> {
    let count = field16(entries.len(), "the number of files")?;
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for entry in entries {
        let name = &entry.name;
        let offset = field32(out.len(), "the archive")?;
        let size = field32(entry.data.len(), name)?;
        let name_len = field16(name.len(), name)?;
        let crc = crc32(entry.data);
        put32(&mut out, &[LOCAL]);
        put16(&mut out, &[NEEDED, UTF8, 0, TIME, DATE]);
        put32(&mut out, &[crc, size, size]);
        put16(&mut out, &[name_len, 0]);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(entry.data);

        // A regular file or a folder, with the DOS folder bit for the latter.
        let (kind, dos) = if name.ends_with('/') {
            (0o040_000, 0x10)
        } else {
            (0o100_000, 0)
        };
        put32(&mut directory, &[CENTRAL]);
        put16(&mut directory, &[MADE_BY, NEEDED, UTF8, 0, TIME, DATE]);
        put32(&mut directory, &[crc, size, size]);
        put16(&mut directory, &[name_len, 0, 0, 0, 0]);
        put32(&mut directory, &[((kind | entry.mode) << 16) | dos, offset]);
        directory.extend_from_slice(name.as_bytes());
    }
    let start = field32(out.len(), "the archive")?;
    let length = field32(directory.len(), "the file list")?;
    out.append(&mut directory);
    put32(&mut out, &[END]);
    put16(&mut out, &[0, 0, count, count]);
    put32(&mut out, &[length, start]);
    put16(&mut out, &[field16(comment.len(), "the comment")?]);
    out.extend_from_slice(comment);
    Ok(out)
}

/// Whether the file ends like an archive written by [`archive`].
pub fn is_ours(path: &Path) -> bool {
    let tail = || -> std::io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(path)?;
        let back = i64::try_from(END_LEN + COMMENT.len()).unwrap_or(i64::MAX);
        file.seek(SeekFrom::End(-back))?;
        let mut tail = Vec::new();
        file.read_to_end(&mut tail)?;
        Ok(tail)
    };
    tail().is_ok_and(|tail| tail.starts_with(&END.to_le_bytes()) && tail.ends_with(COMMENT))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::build::toolchain::tests::scratch;

    fn get16(bytes: &[u8], at: usize) -> usize {
        usize::from(u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()))
    }

    fn get32(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    /// One member as the central directory lists it.
    pub struct Member {
        pub name: String,
        pub mode: u32,
        pub data: Vec<u8>,
    }

    /// Reads an archive back through its central directory, checking that the
    /// local headers and checksums agree with it.
    pub fn read(zip: &[u8]) -> Vec<Member> {
        let comment = if zip.ends_with(SIGNED_COMMENT) {
            SIGNED_COMMENT
        } else {
            COMMENT
        };
        let end = zip.len() - END_LEN - comment.len();
        assert_eq!(get32(zip, end), END);
        let mut at = get32(zip, end + 16) as usize;
        assert_eq!(at + get32(zip, end + 12) as usize, end);
        let mut members = Vec::new();
        for _ in 0..get16(zip, end + 10) {
            assert_eq!(get32(zip, at), CENTRAL);
            assert_eq!(get16(zip, at + 4), usize::from(MADE_BY));
            assert_eq!(get16(zip, at + 8), usize::from(UTF8));
            assert_eq!(get16(zip, at + 10), 0, "stored");
            assert_eq!(get32(zip, at + 12), u32::from(DATE) << 16);
            let (crc, size) = (get32(zip, at + 16), get32(zip, at + 20) as usize);
            let length = get16(zip, at + 28);
            let name = &zip[at + 46..at + 46 + length];
            let local = get32(zip, at + 42) as usize;
            assert_eq!(get32(zip, local), LOCAL);
            assert_eq!(get32(zip, local + 14), crc);
            assert_eq!(&zip[local + 30..local + 30 + length], name);
            let start = local + 30 + length;
            let data = zip[start..start + size].to_vec();
            assert_eq!(crc32(&data), crc);
            members.push(Member {
                name: String::from_utf8(name.to_vec()).unwrap(),
                mode: get32(zip, at + 38) >> 16,
                data,
            });
            at += 46 + length;
        }
        assert_eq!(at, end);
        members
    }

    #[test]
    fn a_signed_archive_has_its_own_comment() {
        let entries = [Entry {
            name: "a".to_string(),
            data: b"x",
            mode: 0o644,
        }];
        let zip = archive_signed(&entries).unwrap();
        assert!(zip.ends_with(SIGNED_COMMENT));
        assert_eq!(read(&zip)[0].data, b"x");
        let dir = scratch("zip-signed");
        let path = dir.join("a.ipa");
        std::fs::write(&path, &zip).unwrap();
        assert!(!is_ours(&path));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn computes_the_known_checksum() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn writes_a_readable_deterministic_archive() {
        let entries = [
            Entry {
                name: "d/".to_string(),
                data: b"",
                mode: 0o755,
            },
            Entry {
                name: "d/ü".to_string(),
                data: b"text",
                mode: 0o644,
            },
        ];
        let zip = archive(&entries).unwrap();
        assert_eq!(zip, archive(&entries).unwrap());
        let members = read(&zip);
        let found: Vec<_> = members
            .iter()
            .map(|m| (m.name.as_str(), m.mode, m.data.as_slice()))
            .collect();
        assert_eq!(
            found,
            [
                ("d/", 0o040_755, &b""[..]),
                ("d/ü", 0o100_644, &b"text"[..])
            ]
        );
        let dir = scratch("zip-ours");
        let path = dir.join("a.ipa");
        std::fs::write(&path, &zip).unwrap();
        assert!(is_ours(&path));
        for other in [&zip[..zip.len() - 1], b"PK", b""] {
            std::fs::write(&path, other).unwrap();
            assert!(!is_ours(&path));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refuses_what_needs_zip64() {
        assert!(field32(0xffff_fffe, "x").is_ok());
        for too_large in [0xffff_ffff_usize, usize::MAX] {
            let error = field32(too_large, "big.bin").unwrap_err().to_string();
            assert!(
                error.starts_with("big.bin") && error.contains("zip64"),
                "{error}"
            );
        }
        let many: Vec<Entry> = (0..0xffff)
            .map(|_| Entry {
                name: String::new(),
                data: b"",
                mode: 0,
            })
            .collect();
        assert!(archive(&many).is_err());
    }
}
