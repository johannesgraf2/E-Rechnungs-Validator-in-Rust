//! Liest TrueType- und OpenType-Schriften.
//!
//! Wie lang eine Tabelle laut Verzeichnis ist, zählt wie bei veraPDF meist nicht, nur wo sie anfängt. Endet die Datei
//! mitten in einer Angabe, die der Prüfkern braucht, ist die ganze Schrift unbrauchbar.

use super::encoding::MACINTOSH;
use super::{Flaw, Parsed, Reader, u16_at, usable};
use crate::Load;
use crate::pdf::File;

pub struct TrueType<'a> {
    pub maps: Vec<Map<'a>>,
    /// Zahl der Zeichen.
    pub glyphs: usize,
    /// Breite und linker Rand je Zeichen.
    metrics: &'a [[u8; 4]],
    units_per_em: f64,
    /// Name jedes Zeichens, soweit er in der Schrift steht.
    names: Vec<&'a [u8]>,
    /// So viele Schritte (siehe [`File::spend`]) kostet es höchstens, ein Zeichen zu suchen.
    pub effort: usize,
}

/// Zuordnung von Zeichencodes zu Zeichen der Schrift (Untertabelle von `cmap`).
pub struct Map<'a> {
    pub platform: u16,
    pub encoding: u16,
    ranges: Vec<Range<'a>>,
}

/// Aufeinanderfolgende Codes und die Zeichen dazu.
struct Range<'a> {
    first: u16,
    last: u16,
    glyphs: Glyphs<'a>,
}

enum Glyphs<'a> {
    /// Das Zeichen ergibt sich aus dem Code und dieser Zahl.
    Shifted(u16),
    /// Die Zeichen sind aufgezählt; zu allen außer 0 kommt noch diese Zahl.
    Listed(&'a [[u8; 2]], u16),
    /// Aufgezählt, mit einem Byte je Zeichen.
    Bytes(&'a [u8]),
}

/// Eintrag einer Tabelle im Verzeichnis der Schrift; steht sie mehrfach darin, gilt der letzte.
fn entry<'a>(data: &'a [u8], name: &[u8; 4]) -> Parsed<Option<&'a [u8; 16]>> {
    let count = u16_at(data, 4)?;
    let directory = Reader::new(data, 12).take(16 * usize::from(count))?;
    Ok(directory.as_chunks().0.iter().rfind(|entry| entry.starts_with(name)))
}

/// Inhalt einer Tabelle der Schrift, dahinter der Rest der Datei.
fn table<'a>(data: &'a [u8], name: &[u8; 4]) -> Parsed<Option<&'a [u8]>> {
    let Some(entry) = entry(data, name)? else { return Ok(None) };
    data.get(Reader::new(entry, 8).uint(4)?..).map(Some).ok_or(Flaw::Broken)
}

/// Inhalt einer Tabelle, bei der auch die Länge zählt. Sie darf nicht über das Ende der Datei hinausreichen.
fn whole_table<'a>(data: &'a [u8], name: &[u8; 4]) -> Parsed<&'a [u8]> {
    let mut place = Reader::new(entry(data, name)?.ok_or(Flaw::Broken)?, 8);
    let (start, length) = (place.uint(4)?, place.uint(4)?);
    Reader::new(data, start).take(length)
}

/// Schriftprogramm im Format CFF in einer OpenType-Schrift.
pub fn outlines(data: &[u8]) -> Option<&[u8]> {
    whole_table(data, b"CFF ").ok()
}

impl<'a> TrueType<'a> {
    /// Liest eine Schrift, die in `file` steckt. Der Aufwand geht vom Vorrat der Datei ab.
    pub fn read(file: &File, data: &'a [u8]) -> Load<Option<TrueType<'a>>> {
        usable(TrueType::parse(file, data))
    }

    fn parse(file: &File, data: &'a [u8]) -> Parsed<TrueType<'a>> {
        // So viele Einträge hat das Verzeichnis.
        file.spend(u16_at(data, 4)?.into())?;
        let units_per_em = table(data, b"head")?.map_or(Ok(2048), |head| u16_at(head, 18))?;
        let count = usize::from(u16_at(table(data, b"hhea")?.ok_or(Flaw::Broken)?, 34)?);
        let metrics = Reader::new(table(data, b"hmtx")?.ok_or(Flaw::Broken)?, 0).take(4 * count)?.as_chunks().0;
        let glyphs = table(data, b"maxp")?.map_or(Ok(count), |maxp| u16_at(maxp, 4).map(usize::from))?;
        let maps = table(data, b"cmap")?.map_or(Ok(Vec::new()), |cmap| maps(file, cmap))?;
        let names = names(file, data, glyphs)?;
        let effort = (names.len() + maps.iter().map(|map| 1 + map.ranges.len()).sum::<usize>()) / 8;
        Ok(TrueType { maps, glyphs, metrics, units_per_em: units_per_em.into(), names, effort })
    }

    /// Breite eines Zeichens in Tausendsteln der Schriftgröße.
    pub fn width(&self, glyph: usize) -> f64 {
        // Zeichen ohne eigene Angabe sind so breit wie das letzte mit einer, Zeichen, die es gar nicht gibt, wie
        // das erste.
        let last = if glyph < self.glyphs { self.metrics.last() } else { self.metrics.first() };
        let units = self.metrics.get(glyph).or(last).map_or(0, |&[high, low, ..]| u16::from_be_bytes([high, low]));
        f64::from(units) * 1000.0 / self.units_per_em
    }

    pub fn map(&self, platform: u16, encoding: u16) -> Option<&Map<'a>> {
        self.maps.iter().find(|map| (map.platform, map.encoding) == (platform, encoding))
    }

    /// Zeichen mit diesem Namen nach der Tabelle `post`; gibt es mehrere, zählt das letzte.
    pub fn named(&self, name: &str) -> Option<usize> {
        self.names.iter().rposition(|&known| known == name.as_bytes()).filter(|_| name != ".notdef")
    }
}

/// Namen aller Zeichen nach der Tabelle `post`. Mit Version 1 meint die Schrift die übliche Reihenfolge der
/// Zeichen; die übergeht der Prüfkern wie veraPDF.
fn names<'a>(file: &File, data: &'a [u8], glyphs: usize) -> Parsed<Vec<&'a [u8]>> {
    let Some(post) = table(data, b"post")? else { return Ok(Vec::new()) };
    let mut reader = Reader::new(post, 32);
    match Reader::new(post, 0).uint(4) {
        Ok(0x0002_0000) => {
            whole_table(data, b"post")?;
            let count = usize::from(reader.u16()?);
            file.spend(count)?;
            file.store(size_of::<&[u8]>() * count)?;
            let numbers =
                reader.take(2 * count)?.as_chunks().0.iter().map(|&number| usize::from(u16::from_be_bytes(number)));
            // Namen, die nicht zu den üblichen gehören, stehen dahinter, jeder nach seiner Länge.
            let own = numbers.clone().max().unwrap_or(0).saturating_sub(MACINTOSH.len() - 1);
            let own: Vec<_> =
                (0..own).map_while(|_| reader.u8().and_then(|length| reader.take(length.into())).ok()).collect();
            let name = |number: usize| match MACINTOSH.get(number) {
                Some(name) => name.as_bytes(),
                None => own.get(number - MACINTOSH.len()).copied().unwrap_or_default(),
            };
            Ok(numbers.map(name).collect())
        }
        Ok(0x0002_8000) => {
            // Je Zeichen der Abstand zur üblichen Reihenfolge. veraPDF übersieht, dass davor noch ihre Zahl steht.
            let name = |(glyph, &distance): (usize, &u8)| {
                Some(MACINTOSH.get(glyph.checked_add_signed(isize::from(distance as i8))?)?.as_bytes())
            };
            file.spend(glyphs)?;
            reader.take(glyphs)?.iter().enumerate().map(name).collect::<Option<_>>().ok_or(Flaw::Broken)
        }
        _ => Ok(Vec::new()),
    }
}

/// Alle Zuordnungen in der Tabelle `cmap`.
fn maps<'a>(file: &File, cmap: &'a [u8]) -> Parsed<Vec<Map<'a>>> {
    let map = |i: usize| {
        let mut entry = Reader::new(cmap, 4 + 8 * i);
        let (platform, encoding, start) = (entry.u16()?, entry.u16()?, entry.uint(4)?);
        Ok(Map { platform, encoding, ranges: ranges(file, cmap.get(start..).ok_or(Flaw::Broken)?)? })
    };
    (0..u16_at(cmap, 2)?.into()).map(map).collect()
}

/// Liest die Formate 0, 4 und 6. Andere übergeht der Prüfkern wie veraPDF.
fn ranges<'a>(file: &File, data: &'a [u8]) -> Parsed<Vec<Range<'a>>> {
    let format = u16_at(data, 0)?;
    let count = if format == 4 { usize::from(u16_at(data, 6)? / 2) } else { 1 };
    // Auch sehr viele Einträge können auf dieselbe Zuordnung zeigen.
    file.spend(5 + count)?;
    file.store(size_of::<Map>() + size_of::<Range>() * count)?;
    let mut ranges = match format {
        0 => vec![Range { first: 0, last: 255, glyphs: Glyphs::Bytes(Reader::new(data, 6).take(256)?) }],
        4 => (0..count).filter_map(|i| segment(data, count, i).transpose()).collect::<Parsed<_>>()?,
        6 => {
            let (first, count) = (u16_at(data, 6)?, u16_at(data, 8)?);
            let glyphs = Reader::new(data, 10).take(2 * usize::from(count))?.as_chunks().0;
            let last = count.checked_sub(1).map(|more| first.saturating_add(more));
            last.map(|last| Range { first, last, glyphs: Glyphs::Listed(glyphs, 0) }).into_iter().collect()
        }
        _ => Vec::new(),
    };
    ranges.retain(|range| range.first <= range.last);
    Ok(ranges)
}

/// Abschnitt `i` von `count` im Format 4.
fn segment(data: &[u8], count: usize, i: usize) -> Parsed<Option<Range<'_>>> {
    // Nacheinander stehen da: alle letzten Codes, eine Null, alle ersten, alle Zahlen dazu, alle Abstände.
    let place = |list: usize| 16 + 2 * (list * count + i);
    let last = u16_at(data, 14 + 2 * i)?;
    let (first, shift, offset) = (u16_at(data, place(1))?, u16_at(data, place(2))?, u16_at(data, place(3))?);
    let glyphs = if offset == 0 || first > last {
        Glyphs::Shifted(shift)
    } else if last == u16::MAX {
        // Bis hierher reicht meist nur der Abschnitt, der das Ende anzeigt. veraPDF übergeht jeden.
        return Ok(None);
    } else {
        // Der Abstand zählt von der Stelle, an der er selbst steht.
        let mut list = Reader::new(data, place(3) + usize::from(offset));
        Glyphs::Listed(list.take(2 * (usize::from(last - first) + 1))?.as_chunks().0, shift)
    };
    Ok(Some(Range { first, last, glyphs }))
}

impl Map<'_> {
    /// Zeichen der Schrift zu einem Code; auch hier kann 0 herauskommen, das Zeichen für „fehlt“. Steht ein Code
    /// mehrfach da, gilt die letzte Angabe.
    pub fn glyph(&self, code: u32) -> Option<usize> {
        let code = u16::try_from(code).ok()?;
        let range = self.ranges.iter().rfind(|range| (range.first..=range.last).contains(&code))?;
        Some(range.glyph(code).into())
    }

    /// Code, der in der Schrift als erster steht.
    pub fn first(&self) -> Option<u32> {
        self.ranges.first().map(|range| range.first.into())
    }
}

impl Range<'_> {
    fn glyph(&self, code: u16) -> u16 {
        let index = usize::from(code - self.first);
        match self.glyphs {
            Glyphs::Shifted(shift) => code.wrapping_add(shift),
            Glyphs::Listed(glyphs, shift) => match u16::from_be_bytes(glyphs[index]) {
                0 => 0,
                glyph => glyph.wrapping_add(shift),
            },
            Glyphs::Bytes(glyphs) => glyphs[index].into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::empty;
    use super::*;

    /// Schrift mit einem Zeichen, das `A` heißt. Die Tabelle mit dem Namen steht am Ende; im Verzeichnis ist sie um
    /// `excess` Bytes länger.
    fn font(version: u8, excess: u32) -> Vec<u8> {
        let hhea = [&[0; 34][..], &[0, 1]].concat();
        let post = [&[0, version, 0, 0][..], &[0; 28], &[0, 1, 1, 2, 1, b'A']].concat();
        let (mut directory, mut content) = (vec![0, 1, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0], Vec::new());
        for (name, table, excess) in [(b"hhea", hhea, 0), (b"hmtx", vec![1, 0, 0, 0], 0), (b"post", post, excess)] {
            let (start, length) = (60 + content.len() as u32, table.len() as u32 + excess);
            directory.extend([&name[..], &[0; 4], &start.to_be_bytes(), &length.to_be_bytes()].concat());
            content.extend(table);
        }
        [directory, content].concat()
    }

    #[test]
    fn laenge_der_tabelle_mit_den_namen() {
        let name = |version, excess| {
            TrueType::read(&empty(), &font(version, excess)).unwrap().map(|font| font.named("A").is_some())
        };
        assert_eq!((name(2, 0), name(3, 0)), (Some(true), Some(false)));
        // Reicht sie über das Ende hinaus, ist die Schrift unbrauchbar, aber nur, wenn es Namen zu lesen gibt.
        assert_eq!((name(2, 1), name(3, 1)), (None, Some(false)));
    }
}
