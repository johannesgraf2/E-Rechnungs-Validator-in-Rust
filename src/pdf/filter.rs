//! Packverfahren für Datenströme.

use super::budget::Budget;
use super::lexer::{hex_digit, is_space};
use crate::{Load, LoadError, bad};
use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags as flags};
use std::borrow::Cow;

/// Größer darf kein entpackter Datenstrom sein.
pub const MAX_SIZE: usize = 64 << 20;

/// Ein Filter mit den Angaben, die das Entpacken braucht.
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub name: String,
    pub predictor: Predictor,
    /// LZW: Wechselt die Codelänge einen Code früher?
    pub early_change: bool,
}

/// Vorhersage der Bildpunkte vor dem Packen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Predictor {
    pub kind: i64,
    pub colors: usize,
    pub bits: usize,
    pub columns: usize,
}

/// Entpackt Daten, solange der Vorrat reicht. Bilddaten (JPEG, JPEG 2000, Fax) lassen sich nicht entpacken.
pub fn decode<'a>(mut data: Cow<'a, [u8]>, filters: &[Filter], budget: &Budget) -> Load<Cow<'a, [u8]>> {
    for filter in filters {
        let limit = budget.left().min(MAX_SIZE);
        let decoded = match &*filter.name {
            "FlateDecode" | "Fl" => flate(&data, limit)?,
            "LZWDecode" | "LZW" => lzw(&data, filter.early_change, limit)?,
            "ASCIIHexDecode" | "AHx" => ascii_hex(&data),
            "ASCII85Decode" | "A85" => ascii85(&data, limit)?,
            "RunLengthDecode" | "RL" => run_length(&data, limit)?,
            "Crypt" => continue,
            other => return bad(format!("Das Packverfahren {other} im PDF wird hier nicht unterstützt.")),
        };
        if !budget.take(decoded.len()) {
            return too_large();
        }
        let predicted = matches!(&*filter.name, "FlateDecode" | "Fl" | "LZWDecode" | "LZW");
        data = Cow::Owned(if predicted { filter.predictor.undo(decoded)? } else { decoded });
    }
    Ok(data)
}

fn too_large<T>() -> Load<T> {
    bad("Ein Datenstrom im PDF ist zu groß.")
}

fn damaged() -> LoadError {
    LoadError("Ein gepackter Datenstrom im PDF ist beschädigt.".into())
}

/// Manche Programme lassen hinter den Daten die Prüfsumme weg; das macht nichts. Fehlt mehr oder stimmt die Prüfsumme
/// nicht, sind sich PDF-Programme nicht einig, was zählt.
fn flate(data: &[u8], limit: usize) -> Load<Vec<u8>> {
    let mut out = vec![0; (data.len() * 4).max(1 << 10).min(limit)];
    let mut length = inflate(data, flags::TINFL_FLAG_PARSE_ZLIB_HEADER, &mut out, limit)?;
    if length.is_none() {
        // Ohne den Kopf gehört zu den Daten auch keine Prüfsumme.
        length = inflate(data.get(2..).unwrap_or_default(), 0, &mut out, limit)?;
    }
    out.truncate(length.ok_or_else(damaged)?);
    Ok(out)
}

/// Entpackt nach `out` und liefert die Länge; `None`, wenn das Ende fehlt.
fn inflate(data: &[u8], flags: u32, out: &mut Vec<u8>, limit: usize) -> Load<Option<usize>> {
    let flags = flags | flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
    let mut state = Box::<DecompressorOxide>::default();
    let (mut read, mut written) = (0, 0);
    loop {
        let (status, consumed, produced) = decompress(&mut state, &data[read..], out, written, flags);
        read += consumed;
        written += produced;
        match status {
            TINFLStatus::HasMoreOutput if out.len() < limit => out.resize((out.len() * 2).min(limit), 0),
            TINFLStatus::HasMoreOutput => return too_large(),
            TINFLStatus::Done => return Ok(Some(written)),
            TINFLStatus::FailedCannotMakeProgress => return Ok(None),
            _ => return Err(damaged()),
        }
    }
}

fn lzw(data: &[u8], early_change: bool, limit: usize) -> Load<Vec<u8>> {
    const CLEAR: usize = 256;
    const END: usize = 257;
    let early = usize::from(early_change);
    let mut out: Vec<u8> = Vec::new();
    // Je Code: Anfang und Länge der Bytefolge in `out`.
    let mut table: Vec<(usize, usize)> = Vec::new();
    let mut previous: Option<(usize, usize)> = None;
    let (mut buffer, mut bits, mut width) = (0u32, 0, 9);
    for &b in data {
        buffer = buffer << 8 | u32::from(b);
        bits += 8;
        if bits < width {
            continue;
        }
        bits -= width;
        let code = (buffer >> bits & ((1 << width) - 1)) as usize;
        match code {
            CLEAR => {
                table.clear();
                (previous, width) = (None, 9);
                continue;
            }
            END => return Ok(out),
            _ => {}
        }
        let start = out.len();
        if code < CLEAR {
            out.push(code as u8);
        } else {
            let known = table.get(code - 258).copied();
            // Der Code kann den Eintrag meinen, der gerade erst entsteht.
            let (from, length) = match (known, previous) {
                (Some(entry), _) => entry,
                (None, Some((from, length))) if code - 258 == table.len() => (from, length + 1),
                _ => return Err(damaged()),
            };
            for i in from..from + length {
                out.push(out[i]);
            }
        }
        if let Some((from, length)) = previous {
            table.push((from, length + 1));
        }
        previous = Some((start, out.len() - start));
        width = match table.len() + 258 + early {
            0..=511 => 9,
            512..=1023 => 10,
            1024..=2047 => 11,
            _ => 12,
        };
        if out.len() > limit {
            return too_large();
        }
    }
    Ok(out)
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut digits: Vec<u8> = data.iter().take_while(|&&b| b != b'>').filter_map(|&b| hex_digit(b)).collect();
    if digits.len() % 2 == 1 {
        digits.push(0);
    }
    digits.as_chunks::<2>().0.iter().map(|[a, b]| a << 4 | b).collect()
}

fn ascii85(data: &[u8], limit: usize) -> Load<Vec<u8>> {
    let mut out = Vec::with_capacity((data.len() / 5 * 4).min(limit));
    let mut group = Vec::with_capacity(5);
    let mut flush = |group: &mut Vec<u8>| {
        let count = group.len();
        if count > 1 {
            group.resize(5, b'u' - b'!');
            let value = group.iter().fold(0u32, |v, &d| v.wrapping_mul(85).wrapping_add(d.into()));
            out.extend(&value.to_be_bytes()[..count - 1]);
        }
        group.clear();
        if out.len() > limit { too_large() } else { Ok(()) }
    };
    for &b in data {
        match b {
            b'~' => break,
            b'z' if group.is_empty() => {
                group.resize(5, 0);
                flush(&mut group)?;
            }
            b'!'..=b'u' => {
                group.push(b - b'!');
                if group.len() == 5 {
                    flush(&mut group)?;
                }
            }
            _ if is_space(b) => {}
            _ => return bad("Ein Datenstrom im PDF ist beschädigt."),
        }
    }
    flush(&mut group)?;
    Ok(out)
}

fn run_length(data: &[u8], limit: usize) -> Load<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = data;
    while let [length, tail @ ..] = rest {
        match *length {
            128 => break,
            n @ 0..128 => {
                let (copy, tail) = tail.split_at(tail.len().min(usize::from(n) + 1));
                out.extend(copy);
                rest = tail;
            }
            n => {
                let Some((b, tail)) = tail.split_first() else { break };
                out.extend(std::iter::repeat_n(*b, 257 - usize::from(n)));
                rest = tail;
            }
        }
        if out.len() > limit {
            return too_large();
        }
    }
    Ok(out)
}

impl Predictor {
    /// Macht die Vorhersage rückgängig.
    fn undo(&self, mut data: Vec<u8>) -> Load<Vec<u8>> {
        if self.kind < 2 {
            return Ok(data);
        }
        let row = self.colors.checked_mul(self.bits).and_then(|n| n.checked_mul(self.columns)).map(|n| n.div_ceil(8));
        let Some(row @ 1..=MAX_SIZE) = row else { return bad("Ein Datenstrom im PDF hat unsinnige Angaben.") };
        let step = (self.colors * self.bits).div_ceil(8);
        if self.kind == 2 {
            if self.bits != 8 {
                return bad("Diese Vorhersage (TIFF) im PDF wird nicht unterstützt.");
            }
            for line in data.chunks_mut(row) {
                for i in step..line.len() {
                    line[i] = line[i].wrapping_add(line[i - step]);
                }
            }
            return Ok(data);
        }
        // Vor jeder Zeile steht, womit sie vorhergesagt ist. Ohne dieses Byte rückt sie nach vorn.
        let (mut start, mut read) = (0, 0);
        while let Some(&kind) = data.get(read) {
            read += 1;
            let length = row.min(data.len() - read);
            for i in 0..length {
                let left = if i >= step { data[start + i - step] } else { 0 };
                let up = if start >= row { data[start + i - row] } else { 0 };
                let corner = if i >= step && start >= row { data[start + i - row - step] } else { 0 };
                let guess = match kind {
                    0 => 0,
                    1 => left,
                    2 => up,
                    3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                    4 => paeth(left, up, corner),
                    _ => return Err(damaged()),
                };
                data[start + i] = data[read + i].wrapping_add(guess);
            }
            start += length;
            read += length;
        }
        data.truncate(start);
        Ok(data)
    }
}

/// Vorhersage von PNG: der Nachbar, der `left + up - corner` am nächsten liegt.
fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let (a, b, c) = (i16::from(left), i16::from(up), i16::from(corner));
    let (pa, pb, pc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
    if pa <= pb && pa <= pc {
        left
    } else if pb <= pc {
        up
    } else {
        corner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(name: &str) -> Filter {
        let predictor = Predictor { kind: 1, colors: 1, bits: 8, columns: 1 };
        Filter { name: name.into(), predictor, early_change: true }
    }

    fn run(name: &str, data: &[u8]) -> Load<Vec<u8>> {
        decode(data.into(), &[filter(name)], &Budget::new(1000)).map(Cow::into_owned)
    }

    #[test]
    fn entpackt_text_verfahren() {
        assert_eq!(run("ASCIIHexDecode", b"48 61 6C 6c 6F>xx").unwrap(), b"Hallo");
        assert_eq!(run("AHx", b"4>").unwrap(), b"@");
        assert_eq!(run("ASCII85Decode", b"87cURD]i,\"Ebo80~>").unwrap(), b"Hello World!");
        assert_eq!(run("A85", b"z~>").unwrap(), [0; 4]);
        assert!(run("A85", b"\xff").is_err());
        assert_eq!(run("RunLengthDecode", &[2, b'a', b'b', b'c', 254, b'x', 128, 9]).unwrap(), b"abcxxx");
        assert!(run("DCTDecode", b"").is_err());
    }

    #[test]
    fn entpackt_lzw() {
        // Beispiel aus ISO 32000-1, 7.4.4.2
        let data = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];
        assert_eq!(run("LZWDecode", &data).unwrap(), [45, 45, 45, 45, 45, 65, 45, 45, 45, 66]);
    }

    #[test]
    fn entpackt_flate_nur_unbeschaedigt() {
        let mut packed = miniz_oxide::deflate::compress_to_vec_zlib(b"immer immer immer wieder", 6);
        assert_eq!(run("FlateDecode", &packed).unwrap(), b"immer immer immer wieder");
        assert_eq!(run("Fl", &[&packed[..], b"\nmehr"].concat()).unwrap(), b"immer immer immer wieder");
        // Ohne die Prüfsumme, ohne das Ende der Daten, mit falscher Prüfsumme
        let end = packed.len() - 4;
        assert_eq!(run("Fl", &packed[..end + 1]).unwrap(), b"immer immer immer wieder");
        assert_eq!(run("Fl", &packed[..end]).unwrap(), b"immer immer immer wieder");
        (0..end).for_each(|end| assert!(run("Fl", &packed[..end]).is_err(), "{end}"));
        *packed.last_mut().unwrap() ^= 1;
        assert!(run("Fl", &packed).is_err());
        assert!(run("Fl", b"kein zlib").is_err());
    }

    #[test]
    fn entpackt_nur_solange_der_vorrat_reicht() {
        let flate = miniz_oxide::deflate::compress_to_vec_zlib(&[7; 600], 6);
        // Nur Codes für einzelne Bytes, dazwischen Neubeginn
        let codes = (0..608).map(|i| if i % 202 == 0 { 256 } else { 7 });
        let bits: Vec<u8> = codes.flat_map(|code| (0..9).rev().map(move |bit| (code >> bit & 1) as u8)).collect();
        let lzw: Vec<u8> = bits.chunks(8).map(|bits| bits.iter().fold(0, |byte, bit| byte << 1 | bit)).collect();
        let packed: [(&str, &[u8]); 5] = [
            ("FlateDecode", &flate),
            ("LZWDecode", &lzw),
            ("ASCIIHexDecode", &[b'7'; 1200]),
            ("ASCII85Decode", &[b'z'; 150]),
            ("RunLengthDecode", &[129, 7, 129, 7, 129, 7, 129, 7, 129, 7]),
        ];
        for (name, data) in packed {
            let budget = Budget::new(1000);
            let decode = || decode(data.into(), &[filter(name)], &budget).map(|data| data.len());
            assert!(decode().is_ok_and(|length| (600..1000).contains(&length)), "{name}");
            assert_eq!(decode(), too_large(), "{name}");
        }
    }

    #[test]
    fn macht_die_vorhersage_rueckgaengig() {
        let png = Predictor { kind: 12, colors: 1, bits: 8, columns: 3 };
        assert_eq!(png.undo(vec![0, 1, 2, 3, 2, 1, 1, 1, 1, 5, 1, 1]).unwrap(), [1, 2, 3, 2, 3, 4, 5, 6, 7]);
        assert_eq!(png.undo(vec![0, 10, 20, 30, 3, 1, 1, 1, 4, 1, 1, 1]).unwrap()[3..], [6, 14, 23, 7, 15, 24]);
        let tiff = Predictor { kind: 2, ..png };
        assert_eq!(tiff.undo(vec![1, 1, 1, 5, 0, 1]).unwrap(), [1, 2, 3, 5, 5, 6]);
    }
}
