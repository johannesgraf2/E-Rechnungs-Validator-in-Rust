//! Kopf von JPEG-2000-Bildern (ISO/IEC 15444-1, Anhang I).

use super::{Value, missing};
use std::iter::successors;

/// Kennung am Anfang der Datei: ein Kasten, dessen Inhalt immer gleich ist.
const SIGNATURE: &[u8] = b"\0\0\0\x0cjP  \r\n\x87\n";

/// Länge eines Kastens, der bis zum Ende reicht. Längere gibt es für veraPDF nicht.
const UNBOUNDED: u64 = i64::MAX as u64;

/// Angaben im Kopf eines Bildes. Was fehlt, bleibt leer oder 0.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Jpeg2000<'d> {
    channels: u16,
    /// Bits je Farbkanal; negativ, wenn die Werte ein Vorzeichen haben, 0, wenn die Kanäle verschieden sind.
    bit_depth: i64,
    has_bit_depths: bool,
    colors: Vec<ColorSpecification<'d>>,
}

#[derive(Debug, PartialEq)]
struct ColorSpecification<'d> {
    method: u8,
    approximation: u8,
    /// Nummer des Farbraums (Methode 1) oder Farbprofil (Methode 2).
    content: &'d [u8],
}

impl ColorSpecification<'_> {
    fn number(&self) -> Option<u32> {
        self.content.first_chunk().filter(|_| self.method == 1).map(|n| u32::from_be_bytes(*n))
    }
}

impl<'d> Jpeg2000<'d> {
    /// Stimmt am Aufbau etwas nicht, liest veraPDF nicht weiter. Was davor dasteht, gilt.
    pub fn read(data: &'d [u8]) -> Jpeg2000<'d> {
        let mut found = Jpeg2000::default();
        let Some(data) = data.strip_prefix(SIGNATURE) else { return found };
        let Some(header) = parts(data).find(|part| part.kind == b"jp2h") else { return found };
        let mut left = header.length;
        for Part { kind, total, length, content, .. } in parts(header.content) {
            if total > left {
                break;
            }
            left -= total;
            // Bricht die Datei ab, gilt 0.
            let byte = |i: usize| content.get(i).copied().unwrap_or(0);
            match (kind, length) {
                (b"ihdr", 14) => {
                    found.channels = u16::from_be_bytes([byte(8), byte(9)]);
                    found.bit_depth = content.get(10).map_or(0, |depth| i64::from(depth.cast_signed()) + 1);
                }
                (b"bpcc", _) => found.has_bit_depths = true,
                (b"colr", 3..) => {
                    let method = byte(0);
                    // Ein abgeschnittenes Farbprofil zählt nicht.
                    let is_usable = method != 2 || content.len() as u64 == length;
                    let content = content.get(3..).filter(|_| is_usable).unwrap_or_default();
                    found.colors.push(ColorSpecification { method, approximation: byte(2), content });
                    // Hier fehlt die Nummer des Farbraums.
                    if method == 1 && length < 7 {
                        break;
                    }
                }
                (b"ihdr" | b"colr", _) => break,
                _ => {}
            }
        }
        found
    }

    /// Farbangaben, die gelten: die einzige oder die, die als genau gekennzeichnet sind.
    fn valid(&self) -> impl Iterator<Item = &ColorSpecification<'d>> {
        self.colors.iter().filter(|color| self.colors.len() == 1 || color.approximation == 1)
    }

    fn number(&self) -> Option<u32> {
        self.valid().find_map(ColorSpecification::number)
    }

    /// Geben die Farbkanäle Druckfarben an?
    pub fn is_cmyk(&self) -> bool {
        self.number() == Some(12)
    }

    /// Alle Farbprofile, die das Bild enthält.
    pub fn profiles(&self) -> impl Iterator<Item = &'d [u8]> {
        self.colors.iter().filter(|color| color.method == 2).map(|color| color.content)
    }

    /// Farbprofil, das den Farbraum bestimmt. Eine Nummer geht vor.
    pub fn profile(&self) -> Option<&'d [u8]> {
        self.valid().find(|color| color.method == 2 && self.number().is_none()).map(|color| color.content)
    }

    pub fn property<'v>(&self, name: &str) -> Value<'v> {
        match name {
            "nrColorChannels" => i64::from(self.channels).into(),
            "nrColorSpaceSpecs" => self.colors.len().into(),
            "nrColorSpacesWithApproxField" => self.colors.iter().filter(|c| c.approximation == 1).count().into(),
            "colrMethod" => self.valid().next().map_or(0, |color| i64::from(color.method)).into(),
            "colrEnumCS" => self.number().map(i64::from).into(),
            "bitDepth" => self.bit_depth.into(),
            "bpccBoxPresent" => self.has_bit_depths.into(),
            other => missing(other),
        }
    }
}

/// Kasten (Box) einer JP2-Datei.
struct Part<'d> {
    kind: &'d [u8; 4],
    /// Länge, die der Kasten nennt, und davon die des Inhalts. In der Datei kann weniger stehen.
    total: u64,
    length: u64,
    content: &'d [u8],
    rest: &'d [u8],
}

/// Kästen, die hintereinanderstehen.
fn parts(data: &[u8]) -> impl Iterator<Item = Part<'_>> {
    successors(Part::read(data), |part| Part::read(part.rest))
}

impl<'d> Part<'d> {
    fn read(data: &'d [u8]) -> Option<Part<'d>> {
        let (total, rest) = data.split_first_chunk::<4>()?;
        let (kind, rest) = rest.split_first_chunk::<4>()?;
        let (total, start, rest) = match u32::from_be_bytes(*total) {
            1 => {
                let (total, rest) = rest.split_first_chunk::<8>()?;
                (u64::from_be_bytes(*total), 16, rest)
            }
            total => (total.into(), 8, rest),
        };
        // 0 heißt: bis zum Ende.
        let total = if total == 0 { UNBOUNDED } else { total };
        if total > UNBOUNDED {
            return None;
        }
        let length = total.saturating_sub(start);
        let (content, rest) = rest.split_at(rest.len().min(length as usize));
        // Ist die Länge zu klein, lässt sich nicht sagen, wo der nächste Kasten beginnt.
        Some(Part { kind, total, length, content, rest: if total < start { &[] } else { rest } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
        [&(content.len() as u32 + 8).to_be_bytes()[..], kind, content].concat()
    }

    #[test]
    fn liest_den_kopf() {
        let header = [
            boxed(b"ihdr", &[0, 0, 1, 0, 0, 0, 1, 0, 0, 3, 7, 7, 0, 0]),
            boxed(b"colr", &[1, 0, 0, 0, 0, 0, 16]),
            boxed(b"colr", &[2, 0, 1, 9, 9]),
        ];
        let (start, header) = (boxed(b"jP  ", b"\r\n\x87\n"), boxed(b"jp2h", &header.concat()));
        let data = [&start, &header, &b"\0\0\0\0jp2c..."[..]].concat();
        let found = Jpeg2000::read(&data);
        assert_eq!((found.channels, found.bit_depth, found.has_bit_depths), (3, 8, false));
        assert_eq!(found.colors.len(), 2);
        assert_eq!((found.colors[0].number(), found.colors[1].number()), (Some(16), None));
        assert_eq!((found.profile(), found.is_cmyk()), (Some(&[9, 9][..]), false));
        // Am Ende abgeschnitten, ohne Kennung am Anfang, mit unmöglicher Länge
        assert_eq!(Jpeg2000::read(&data[..45]).channels, 3);
        assert_eq!(Jpeg2000::read(&header), Jpeg2000::default());
        let broken = [&start, &b"\0\0\0\x01jp2h\0\0\0\0\0\0\0\x03"[..]].concat();
        assert_eq!(Jpeg2000::read(&broken), Jpeg2000::default());
    }

    /// Liest Kästen aus dem Kopf eines Bildes: Zahl der Kanäle, Bits, Zahl der Farbangaben, Methode und Nummer.
    fn summary(parts: &[&[u8]]) -> (u16, i64, usize, u8, Option<u32>) {
        let data = [SIGNATURE, &boxed(b"jp2h", &parts.concat())].concat();
        let found = Jpeg2000::read(&data);
        let method = found.valid().next().map_or(0, |color| color.method);
        (found.channels, found.bit_depth, found.colors.len(), method, found.number())
    }

    #[test]
    fn liest_nur_bis_zum_ersten_schaden() {
        let content = [0, 0, 0, 1, 0, 0, 0, 1, 0, 3, 127, 7, 0, 0, 0];
        let (size, color) = (boxed(b"ihdr", &content[..14]), boxed(b"colr", &[1, 0, 0, 0, 0, 0, 16]));
        assert_eq!(summary(&[&size, &color]), (3, 128, 1, 1, Some(16)));
        // Die Größe des Bildes steht in genau 14 Bytes.
        for length in [11, 13, 15] {
            assert_eq!(summary(&[&boxed(b"ihdr", &content[..length]), &color]), (0, 0, 0, 0, None));
            assert_eq!(summary(&[&color, &boxed(b"ihdr", &content[..length])]), (0, 0, 1, 1, Some(16)));
        }
        // Farbangabe ohne Länge, eine über das Ende des Kopfs hinaus, eine zu kurze und eine ohne Nummer
        for (length, count) in [(0, 0), (16, 0), (10, 0), (11, 1)] {
            let broken = [&[0, 0, 0, length], &color[4..]].concat();
            assert_eq!(summary(&[&size, &broken]), (3, 128, count, count as u8, None), "{length}");
        }
        // In der Kennung am Anfang muss alles stimmen.
        let data = [&SIGNATURE[..11], b"\r", &boxed(b"jp2h", &size)].concat();
        assert_eq!(Jpeg2000::read(&data), Jpeg2000::default());
        // Ein Farbprofil, von dem der Schluss fehlt
        let data = [SIGNATURE, &boxed(b"jp2h", &boxed(b"colr", &[2, 0, 0, 9, 9]))].concat();
        assert_eq!(Jpeg2000::read(&data).profile(), Some(&[9, 9][..]));
        assert_eq!(Jpeg2000::read(&data[..data.len() - 1]).profile(), Some(&[][..]));
    }

    #[test]
    fn waehlt_unter_mehreren_farbangaben() {
        let color = |method, approximation, last| boxed(b"colr", &[method, 0, approximation, 0, 0, 0, last]);
        let read = |parts: &[Vec<u8>]| {
            let data = [SIGNATURE, &boxed(b"jp2h", &parts.concat())].concat();
            let found = Jpeg2000::read(&data);
            (found.valid().next().map_or(0, |color| color.method), found.number(), found.profile().is_some())
        };
        // Es zählen die genauen, sonst keine. Eine Nummer geht vor, wo auch immer sie steht.
        assert_eq!(read(&[color(1, 0, 16), color(1, 0, 12)]), (0, None, false));
        assert_eq!(read(&[color(1, 0, 16), color(1, 1, 12)]), (1, Some(12), false));
        assert_eq!(read(&[color(2, 1, 0), color(1, 1, 12)]), (2, Some(12), false));
        assert_eq!(read(&[color(3, 1, 0), color(2, 1, 0)]), (3, None, true));
    }
}
