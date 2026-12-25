//! Liest einzelne Dateien aus einem ZIP-Archiv, ohne es zu entpacken.

use std::collections::HashMap;
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};
use std::sync::{Mutex, PoisonError};

const END: &[u8] = b"PK\x05\x06";
const DIRECTORY: &[u8] = b"PK\x01\x02";
const LOCAL: &[u8] = b"PK\x03\x04";
/// Länge des Archivendes ohne Kommentar; der darf danach noch 65535 Bytes haben.
const END_SIZE: usize = 22;

/// Wo eine Datei im Archiv steht.
struct Entry {
    offset: u32,
    packed: u32,
    size: u32,
    method: u16,
}

pub struct Archive<R> {
    source: Mutex<R>,
    /// Länge des Archivs in Bytes.
    length: u64,
    entries: HashMap<String, Entry>,
}

fn damaged() -> Error {
    Error::other("Das Archiv ist beschädigt oder kein ZIP-Archiv.")
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16> {
    bytes.get(at..at + 2).and_then(|b| b.try_into().ok()).map(u16::from_le_bytes).ok_or_else(damaged)
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    bytes.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes).ok_or_else(damaged)
}

fn read_at(source: &mut (impl Read + Seek), offset: u64, length: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0; length];
    source.seek(SeekFrom::Start(offset))?;
    source.read_exact(&mut bytes)?;
    Ok(bytes)
}

impl<R: Read + Seek> Archive<R> {
    /// Öffnet ein Archiv. Verfügbar sind nur die Dateien unter `folders`; das spart Zeit, wenn ein
    /// Archiv Zehntausende enthält.
    pub fn open(mut source: R, folders: &[&str]) -> Result<Archive<R>> {
        let length = source.seek(SeekFrom::End(0))?;
        let tail = length.min((END_SIZE + usize::from(u16::MAX)) as u64);
        let tail = read_at(&mut source, length - tail, tail as usize)?;
        let end = memchr::memmem::rfind(&tail, END).ok_or_else(damaged)?;
        let (size, offset) = (u32_at(&tail, end + 12)?, u32_at(&tail, end + 16)?);
        if offset == u32::MAX || u64::from(offset) + u64::from(size) > length {
            return Err(damaged());
        }
        let directory = read_at(&mut source, offset.into(), size as usize)?;
        let mut entries = HashMap::new();
        let mut rest = directory.as_slice();
        while rest.starts_with(DIRECTORY) {
            let part = |at| u16_at(rest, at).map(usize::from);
            let name = rest.get(46..46 + part(28)?).ok_or_else(damaged)?;
            if let Ok(name) = str::from_utf8(name)
                && folders.iter().any(|f| name.starts_with(f))
            {
                let entry = Entry {
                    offset: u32_at(rest, 42)?,
                    packed: u32_at(rest, 20)?,
                    size: u32_at(rest, 24)?,
                    method: u16_at(rest, 10)?,
                };
                entries.insert(name.into(), entry);
            }
            rest = rest.get(46 + part(28)? + part(30)? + part(32)?..).ok_or_else(damaged)?;
        }
        Ok(Archive { source: Mutex::new(source), length, entries })
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let missing = || Error::new(ErrorKind::NotFound, "Die Datei fehlt im Archiv.");
        let entry = self.entries.get(name).ok_or_else(missing)?;
        let packed = {
            let source = &mut *self.source.lock().unwrap_or_else(PoisonError::into_inner);
            let header = read_at(source, entry.offset.into(), 30)?;
            if !header.starts_with(LOCAL) || u64::from(entry.packed) > self.length {
                return Err(damaged());
            }
            let skip = 30 + u64::from(u16_at(&header, 26)?) + u64::from(u16_at(&header, 28)?);
            read_at(source, u64::from(entry.offset) + skip, entry.packed as usize)?
        };
        let size = entry.size as usize;
        let content = match entry.method {
            0 => packed,
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, size).map_err(|_| damaged())?,
            method => return Err(Error::other(format!("Das Packverfahren {method} wird nicht unterstützt."))),
        };
        if content.len() == size { Ok(content) } else { Err(damaged()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Archiv mit `a/eins.txt` (gepackt), `a/zwei.txt` (ungepackt), `b/drei.txt` und einem Kommentar.
    fn sample() -> Vec<u8> {
        let packed = miniz_oxide::deflate::compress_to_vec(b"eins eins eins", 6);
        let files: [(&str, &[u8], u32, u16); 3] =
            [("a/eins.txt", &packed, 14, 8), ("a/zwei.txt", b"zwei", 4, 0), ("b/drei.txt", b"drei", 4, 0)];
        let (mut out, mut directory) = (Vec::new(), Vec::new());
        for (name, content, size, method) in files {
            let offset = out.len() as u32;
            let mut common = vec![20, 0, 0, 0];
            common.extend(method.to_le_bytes());
            common.extend([0; 8]);
            common.extend((content.len() as u32).to_le_bytes());
            common.extend(size.to_le_bytes());
            common.extend((name.len() as u16).to_le_bytes());
            out.extend([LOCAL, &common, &[2, 0], name.as_bytes(), b"xx", content].concat());
            directory.extend([DIRECTORY, &[20, 0], &common, &[0; 12], &offset.to_le_bytes(), name.as_bytes()].concat());
        }
        let start = out.len() as u32;
        let sizes = [(directory.len() as u32).to_le_bytes(), start.to_le_bytes()].concat();
        [&out, &directory, END, &[0, 0, 0, 0, 3, 0, 3, 0], &sizes, &[4, 0], b"Ende"].concat()
    }

    fn open(bytes: &[u8]) -> Result<Archive<Cursor<&[u8]>>> {
        Archive::open(Cursor::new(bytes), &["a/"])
    }

    #[test]
    fn liest_einzelne_dateien() {
        let good = sample();
        let archive = open(&good).unwrap();
        assert_eq!(archive.read("a/eins.txt").unwrap(), b"eins eins eins");
        assert_eq!(archive.read("a/zwei.txt").unwrap(), b"zwei");
        for name in ["b/drei.txt", "a/fehlt.txt"] {
            assert_eq!(archive.read(name).unwrap_err().to_string(), "Die Datei fehlt im Archiv.");
        }
    }

    #[test]
    fn beschaedigtes_archiv_ist_ein_fehler() {
        let good = sample();
        assert!(open(b"").is_err());
        assert!(open(b"kein Archiv, nur ein laengerer Text").is_err());
        // Jedes einzelne falsche Byte: Fehler oder Inhalt, aber kein Absturz.
        for at in 0..good.len() {
            let mut bytes = good.clone();
            bytes[at] ^= 0xff;
            if let Ok(archive) = open(&bytes) {
                let _ = (archive.read("a/eins.txt"), archive.read("a/zwei.txt"));
            }
        }
    }
}
