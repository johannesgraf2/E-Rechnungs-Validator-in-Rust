//! Liest Schriftprogramme im Format CFF (Adobe Technical Notes 5176 und 5177).

use super::encoding::{CFF_STRINGS, EXPERT, Encoding, STANDARD};
use super::{Flaw, MAX_STACK, NO_WIDTH, Parsed, Reader, type1, unclear, usable};
use crate::pdf::File;
use crate::{Load, bad};
use std::borrow::Cow;
use std::collections::HashMap;
use std::iter::once;
use std::mem::take;
use std::ops::Range;

/// So viele Gruppen kann eine Schrift mit CIDs höchstens haben: Je Zeichen steht die Nummer der Gruppe in einem Byte.
const MAX_PARTS: usize = 256;

/// Länger sind die Angaben zu einer Schrift oder einer Gruppe nicht.
const MAX_SETTINGS: usize = 0xFFFF;

/// So tief rufen Unterprogramme einander nicht auf; erlaubt sind zehn Ebenen (Technical Note 5177, Anhang B).
const MAX_CALLS: usize = 1000;

/// So viel Speicher braucht ein Zeichen: seine Nummer und den Eintrag, unter dem es zu finden ist.
const GLYPH_SIZE: usize = 100;

pub struct Cff<'a> {
    file: &'a File<'a>,
    /// Benennt die Schrift ihre Zeichen mit Nummern (CIDs) statt mit Namen?
    pub is_cid: bool,
    /// Je Zeichen seine CID oder die Nummer seines Namens. Namen können auch überzählig sein.
    charset: Vec<u32>,
    strings: Index<'a>,
    /// Zeichen je CID oder je Name. Gibt es mehrere, zählt das letzte.
    cids: HashMap<u32, usize>,
    names: HashMap<Cow<'a, str>, usize>,
    programs: Index<'a>,
    /// Sprache der Zeichenprogramme, üblicherweise 2.
    program_type: f64,
    subroutines: Index<'a>,
    /// Angaben für alle Zeichen oder, bei CIDs, für einzelne Gruppen.
    parts: Vec<Part<'a>>,
    /// Gruppe jedes Zeichens, bei CIDs.
    groups: Vec<u8>,
    codes: Codes,
    scale: f64,
}

/// Welcher Code zu welchem Zeichen gehört.
enum Codes {
    /// Vordefinierte Kodierung.
    Known(&'static Encoding),
    /// Eigene Zuordnung der Schrift.
    Own(HashMap<u8, usize>),
}

struct Part<'a> {
    default_width: f64,
    nominal_width: f64,
    subroutines: Index<'a>,
    scale: f64,
}

/// Liste von Datensätzen.
#[derive(Clone, Copy, Default)]
struct Index<'a> {
    count: usize,
    size: usize,
    offsets: &'a [u8],
    /// Die ganze Schrift, und wo darin die Datensätze beginnen.
    data: &'a [u8],
    start: usize,
}

impl<'a> Index<'a> {
    fn read(file: &File, reader: &mut Reader<'a>) -> Parsed<Index<'a>> {
        let count = usize::from(reader.u16()?);
        if count == 0 {
            return Ok(Index::default());
        }
        file.spend(count)?;
        let size = usize::from(reader.u8()?);
        let offsets = reader.take((count + 1) * size)?;
        let index = Index { count, size, offsets, data: reader.data, start: reader.pos };
        reader.take(index.offset(count).checked_sub(1).ok_or(Flaw::Broken)?)?;
        // Damit kommt veraPDF teils zurecht, teils bricht es ab.
        if index.offset(0) == 0 || (0..count).any(|i| index.offset(i) > index.offset(i + 1)) {
            return unclear("In einer Schrift im PDF ist eine Liste durcheinander.");
        }
        Ok(index)
    }

    /// Wo der Datensatz `i` beginnt. Die Zählung fängt bei 1 an.
    fn offset(&self, i: usize) -> usize {
        Reader::new(self.offsets, i * self.size).uint(self.size).unwrap_or(0)
    }

    /// Wo der Datensatz `i` in der Schrift steht.
    fn place(&self, i: usize) -> Range<usize> {
        self.start + self.offset(i) - 1..self.start + self.offset(i + 1) - 1
    }

    fn get(&self, i: usize) -> Option<&'a [u8]> {
        if i < self.count { self.data.get(self.place(i)) } else { None }
    }
}

/// Kennzeichen einer Schrift mit CIDs (ROS).
const ROS: u16 = 0x0C1E;

/// Schlüssel, vor denen mindestens so viele Zahlen stehen müssen. Fehlt eine, verwirft veraPDF die Schrift.
const NEEDED: [(u16, usize); 7] = [(4, 1), (15, 1), (16, 1), (17, 1), (18, 2), (0x0C06, 1), (0x0C07, 6)];
/// Dasselbe für Schriften mit CIDs und für deren Gruppen.
const NEEDED_WITH_CIDS: [(u16, usize); 8] =
    [(4, 1), (15, 1), (17, 1), (18, 2), (0x0C06, 1), (0x0C07, 6), (0x0C24, 1), (0x0C25, 1)];

/// Angaben in einem DICT: Schlüssel und die Zahlen davor.
struct Settings(Vec<(u16, Vec<f64>)>);

impl Settings {
    /// Reicht eine Zahl über das Ende hinaus, liest veraPDF dort einfach weiter.
    fn read(file: &File, data: &[u8], place: Range<usize>) -> Parsed<Settings> {
        let mut reader = Reader::new(data, place.start);
        let (mut entries, mut numbers) = (Vec::new(), Vec::new());
        if data.get(place.clone()).ok_or(Flaw::Broken)?.len() > MAX_SETTINGS {
            return unclear("In einer Schrift im PDF sind die Angaben zu lang.");
        }
        file.spend(place.len())?;
        while reader.pos < place.end {
            match reader.u8()? {
                12 => match reader.u8().map(|byte| 0x0C00 | u16::from(byte)) {
                    // Für veraPDF gehören diese Zahlen auch noch zur nächsten Angabe.
                    Ok(ROS) => entries.push((ROS, Vec::new())),
                    Ok(key) => entries.push((key, take(&mut numbers))),
                    Err(_) => return unclear("Eine Schrift im PDF bricht mitten in einer Angabe ab."),
                },
                key @ 0..=21 => entries.push((key.into(), take(&mut numbers))),
                28 => numbers.push(reader.i16()?.into()),
                29 => numbers.push(reader.i32()?.into()),
                30 => numbers.push(decimal(&mut reader)?),
                // Unbenutzt
                22..=27 | 31 | 255 => {}
                byte => numbers.push(small(byte, &mut reader)?),
            }
        }
        Ok(Settings(entries))
    }

    /// Stehen vor diesen Schlüsseln, wo immer sie vorkommen, genug Zahlen? Sonst ist die Schrift unbrauchbar.
    /// Schlüssel 4 (Weight) muss zudem einen Text nennen, den es gibt; so viele bringt die Schrift selbst mit.
    fn require(self, needed: &[(u16, usize)], strings: usize) -> Parsed<Settings> {
        let texts = 0.0..(CFF_STRINGS.len() + strings) as f64;
        let is_enough = |(key, numbers): &(u16, Vec<f64>)| {
            needed.iter().all(|(needed, count)| needed != key || numbers.len() >= *count)
                && (*key != 4 || numbers.last().is_some_and(|number| texts.contains(&number.trunc())))
        };
        if self.0.iter().all(is_enough) { Ok(self) } else { Err(Flaw::Broken) }
    }

    /// Zahlen vor einem Schlüssel; steht er mehrfach da, gilt der letzte, vor dem welche stehen.
    fn numbers(&self, key: u16) -> Option<&[f64]> {
        self.0.iter().rfind(|(known, numbers)| *known == key && !numbers.is_empty()).map(|(_, n)| n.as_slice())
    }

    fn number(&self, key: u16) -> Option<f64> {
        self.numbers(key)?.last().copied()
    }

    fn place(&self, key: u16) -> Option<usize> {
        self.number(key).map(place)
    }

    /// Faktor von Einheiten der Schrift zu Tausendsteln der Schriftgröße.
    fn scale(&self) -> Option<f64> {
        Some(self.numbers(0x0C07)?.first()? * 1000.0)
    }
}

/// Stelle in der Schrift. Eine negative gibt es nicht.
fn place(number: f64) -> usize {
    if number < 0.0 { usize::MAX } else { number as usize }
}

/// Zahl in Dezimalschreibweise: je Ziffer vier Bit.
fn decimal(reader: &mut Reader) -> Parsed<f64> {
    let mut text = String::new();
    loop {
        let byte = reader.u8()?;
        for digit in [byte >> 4, byte & 0xF] {
            match digit {
                0..=9 => text.push(char::from(b'0' + digit)),
                10 => text.push('.'),
                11 => text.push('E'),
                12 => text.push_str("E-"),
                14 => text.push('-'),
                _ => return text.parse().map_err(|_| Flaw::Broken),
            }
        }
    }
}

/// Kleine ganze Zahl; sie sieht in DICTs und Zeichenprogrammen gleich aus, auch bei Type 1.
pub(super) fn small(byte: u8, reader: &mut Reader) -> Parsed<f64> {
    let value = i32::from(byte);
    Ok(f64::from(match byte {
        ..247 => value - 139,
        247..=250 => (value - 247) * 256 + i32::from(reader.u8()?) + 108,
        251.. => -(value - 251) * 256 - i32::from(reader.u8()?) - 108,
    }))
}

impl<'a> Cff<'a> {
    /// Liest eine Schrift, die in `file` steckt. Der Aufwand geht vom Vorrat der Datei ab.
    pub fn read(file: &'a File<'a>, data: &'a [u8]) -> Load<Option<Cff<'a>>> {
        usable(Cff::parse(file, data))
    }

    fn parse(file: &'a File<'a>, data: &'a [u8]) -> Parsed<Cff<'a>> {
        // Die Länge des Kopfs steht an dritter Stelle.
        let mut reader = Reader::new(data, Reader::new(data, 2).u8()?.into());
        let _names = Index::read(file, &mut reader)?;
        let fonts = Index::read(file, &mut reader)?;
        let strings = Index::read(file, &mut reader)?;
        let subroutines = Index::read(file, &mut reader)?;
        if fonts.count == 0 {
            return Err(Flaw::Broken);
        }
        let top = Settings::read(file, data, fonts.place(0))?;
        let is_cid = top.0.iter().any(|(key, _)| *key == ROS);
        let top = top.require(if is_cid { &NEEDED_WITH_CIDS } else { &NEEDED }, strings.count)?;
        let programs = Index::read(file, &mut Reader::new(data, top.place(17).ok_or(Flaw::Broken)?))?;
        let scale = top.scale();
        let mut program_type = top.number(0x0C06).unwrap_or(2.0);
        let mut parts: Vec<Part> = Vec::new();
        let mut groups = Vec::new();
        let mut codes = Codes::Known(&STANDARD);
        if is_cid {
            let list = Index::read(file, &mut Reader::new(data, top.place(0x0C24).ok_or(Flaw::Broken)?))?;
            if list.count > MAX_PARTS {
                return unclear("Eine Schrift im PDF hat zu viele Gruppen.");
            }
            for i in 0..list.count {
                let settings = Settings::read(file, data, list.place(i))?.require(&NEEDED_WITH_CIDS, strings.count)?;
                // Was einer Gruppe fehlt, übernimmt veraPDF von der davor.
                program_type = settings.number(0x0C06).unwrap_or(program_type);
                let subroutines = parts.last().map_or(Index::default(), |part| part.subroutines);
                let unit = if scale.is_some() { 1.0 } else { 1000.0 };
                parts.push(Part::read(file, data, &settings, unit, subroutines)?);
            }
            groups = read_groups(file, data, top.place(0x0C25).ok_or(Flaw::Broken)?, programs.count)?;
        } else {
            parts.push(Part { scale: 1.0, ..Part::read(file, data, &top, 1.0, Index::default())? });
            codes = match top.place(16) {
                None | Some(0) => codes,
                Some(1) => Codes::Known(&EXPERT),
                Some(place) => Codes::Own(own_codes(file, data, place)?),
            };
        }
        let place = top.place(15).unwrap_or(0);
        let charset = match CHARSETS.get(place) {
            Some(ranges) if !is_cid => {
                let names = ranges.iter().flat_map(|&(first, last)| u32::from(first)..=last.into());
                once(0).chain(names).take(programs.count).collect()
            }
            _ => read_charset(data, place, programs.count)?,
        };
        file.spend(5 * charset.len())?;
        file.store(GLYPH_SIZE * charset.len())?;
        let mut font = Cff {
            file,
            is_cid,
            charset,
            strings,
            cids: HashMap::new(),
            names: HashMap::new(),
            programs,
            program_type,
            subroutines,
            parts,
            groups,
            codes,
            scale: scale.unwrap_or(1.0),
        };
        let is_complete = font.charset.len() >= programs.count;
        if is_cid {
            font.cids = font.charset.iter().copied().zip(0..programs.count).collect();
            // CID 0 gehört zum ersten Zeichen. Sonst sucht veraPDF die Zeichen teils unter ihrer Nummer.
            if !is_complete || font.with_cid(0) != Some(0) {
                return unclear("In einer Schrift im PDF stimmt die Liste der Zeichen nicht.");
            }
        } else if !is_complete {
            return Err(Flaw::Broken);
        } else {
            let name = |glyph| {
                let name = font.name(glyph).ok_or(Flaw::Broken)?;
                // Viele Zeichen können denselben langen Namen nennen.
                file.spend(name.len() / 8)?;
                if let Cow::Owned(name) = &name {
                    file.store(name.len())?;
                }
                Ok((name, glyph))
            };
            font.names = (0..font.charset.len()).map(name).collect::<Parsed<_>>()?;
        }
        Ok(font)
    }

    /// Zahl der Zeichen.
    pub fn glyphs(&self) -> usize {
        self.programs.count
    }

    /// CIDs aller Zeichen.
    pub fn cids(&self) -> impl Iterator<Item = u32> {
        self.cids.keys().copied()
    }

    /// Zeichen mit dieser CID.
    pub fn with_cid(&self, cid: u32) -> Option<usize> {
        self.cids.get(&cid).copied()
    }

    /// Namen aller Zeichen, auch der überzähligen.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.keys().map(|name| &**name)
    }

    /// Zeichen mit diesem Namen.
    pub fn named(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied()
    }

    /// Name eines Zeichens.
    fn name(&self, glyph: usize) -> Option<Cow<'a, str>> {
        let number = *self.charset.get(glyph)? as usize;
        match CFF_STRINGS.get(number) {
            Some(name) => Some(Cow::Borrowed(name)),
            None => self.strings.get(number - CFF_STRINGS.len()).map(String::from_utf8_lossy),
        }
    }

    /// Name des Zeichens zu einem Code nach der Kodierung, die in der Schrift steht. Codes, die in einer
    /// eigenen Zuordnung fehlen, stehen wie bei veraPDF für das erste Zeichen nach `.notdef`.
    pub fn name_of(&self, code: u8) -> Cow<'a, str> {
        let name = match &self.codes {
            Codes::Known(encoding) => Some(Cow::Borrowed(encoding[usize::from(code)])),
            Codes::Own(codes) => self.name(codes.get(&code).copied().unwrap_or(1)),
        };
        name.filter(|name| !name.is_empty()).unwrap_or(Cow::Borrowed(".notdef"))
    }

    /// Breite eines Zeichens in Tausendsteln der Schriftgröße; `None`, wenn es keine hat.
    pub fn width(&self, glyph: usize) -> Load<Option<f64>> {
        // Überzählige Zeichen sind so breit wie das erste.
        let glyph = if glyph < self.glyphs() { glyph } else { 0 };
        let group = self.groups.get(glyph).copied().map_or(0, usize::from);
        let Some(part) = self.parts.get(group) else { return Ok(None) };
        let excess = match (self.programs.get(glyph), self.program_type) {
            (Some(program), 2.0) => self.excess(program, part)?,
            (Some(program), 1.0) => {
                self.file.spend(program.len() / 4)?;
                type1::width(program, &HashMap::new())?
            }
            _ => UNREADABLE,
        };
        let width = excess.map_or(part.default_width, |excess| part.nominal_width + excess) * self.scale * part.scale;
        Ok(Some(width).filter(|width| *width != NO_WIDTH))
    }

    /// Was ein Zeichenprogramm zur Breite sagt. Die Angabe steht vor dem ersten Befehl, der den Stapel leert,
    /// als überzähliger Wert (Technical Note 5177, 4.1).
    fn excess(&self, program: &'a [u8], part: &Part<'a>) -> Load<Option<f64>> {
        let mut stack: Vec<f64> = Vec::new();
        let mut open = vec![Reader::new(program, 0)];
        while let Some(reader) = open.last_mut() {
            self.file.spend(1)?;
            let expected = match reader.u8() {
                // hstem, vstem, hstemhm, vstemhm, hintmask, cntrmask: Paare
                Ok(1 | 3 | 18 | 23 | 19 | 20) => stack.len() & !1,
                // vmoveto, hmoveto
                Ok(4 | 22) => 1,
                // rmoveto
                Ok(21) => 2,
                // endchar, auch mit den vier Werten für ein zusammengesetztes Zeichen
                Ok(14) => stack.len() & 4,
                // callsubr, callgsubr
                Ok(byte @ (10 | 29)) => {
                    let list = if byte == 10 { &part.subroutines } else { &self.subroutines };
                    let bias = if list.count < 1240 {
                        107
                    } else if list.count < 33900 {
                        1131
                    } else {
                        32768
                    };
                    // Was es nicht gibt, bewirkt nichts.
                    let Some(number) = stack.pop().filter(|_| list.count > 0) else { continue };
                    let Ok(number) = usize::try_from(number as i64 + bias) else { return Ok(UNREADABLE) };
                    if open.len() == MAX_CALLS {
                        return bad("Unterprogramme einer Schrift im PDF rufen einander zu oft auf.");
                    }
                    open.extend(list.get(number).map(|program| Reader::new(program, 0)));
                    continue;
                }
                // return: veraPDF liest auch, was dahinter noch steht.
                Ok(11) => continue,
                Ok(byte @ (28 | 32..)) => {
                    let number = match byte {
                        28 => reader.i16().map(f64::from),
                        255 => reader.i32().map(|number| f64::from(number) / 65536.0),
                        _ => small(byte, reader),
                    };
                    match number {
                        Ok(_) if stack.len() == MAX_STACK => return bad("Ein Zeichen im PDF ist zu aufwendig."),
                        Ok(number) => stack.push(number),
                        Err(_) if open.len() == 1 => return Ok(None),
                        // veraPDF liest dann im Programm davor weiter.
                        Err(_) => return bad("Ein Unterprogramm einer Schrift im PDF bricht mitten in einer Zahl ab."),
                    }
                    continue;
                }
                // Alles andere kommt vor der Breite nicht vor.
                Ok(_) => return Ok(None),
                Err(_) => {
                    open.pop();
                    continue;
                }
            };
            return Ok(stack.first().copied().filter(|_| stack.len() > expected));
        }
        Ok(None)
    }
}

/// So viel sagt für veraPDF ein Zeichenprogramm zur Breite, das sich nicht lesen lässt.
const UNREADABLE: Option<f64> = Some(NO_WIDTH);

impl<'a> Part<'a> {
    /// `subroutines` gelten, wenn keine eigenen dastehen.
    fn read(file: &File, data: &'a [u8], settings: &Settings, unit: f64, subroutines: Index<'a>) -> Parsed<Part<'a>> {
        let scale = settings.scale().map_or(1.0, |scale| scale * unit / 1000.0);
        let Some(&[.., size, start]) = settings.numbers(18) else {
            return Ok(Part { default_width: 0.0, nominal_width: 0.0, subroutines, scale });
        };
        let start = place(start);
        let private = Settings::read(file, data, start..start.saturating_add(size as usize))?;
        let subroutines = match private.place(19) {
            // Die Stelle zählt vom Anfang dieser Angaben.
            Some(place) => Index::read(file, &mut Reader::new(data, start.saturating_add(place)))?,
            None => subroutines,
        };
        // veraPDF nimmt ganze Zahlen.
        let whole = |key| private.number(key).map_or(0.0, f64::trunc);
        Ok(Part { default_width: whole(20), nominal_width: whole(21), subroutines, scale })
    }
}

/// Vordefinierte Zeichensätze ISOAdobe, Expert und ExpertSubset (Technical Note 5176, Anhang C) als Bereiche
/// von Namen.
const CHARSETS: [&[(u16, u16)]; 3] = [
    &[(1, 228)],
    &[
        (1, 1),
        (229, 238),
        (13, 15),
        (99, 99),
        (239, 248),
        (27, 28),
        (249, 266),
        (109, 110),
        (267, 318),
        (158, 158),
        (155, 155),
        (163, 163),
        (319, 326),
        (150, 150),
        (164, 164),
        (169, 169),
        (327, 378),
    ],
    &[
        (1, 1),
        (231, 232),
        (235, 238),
        (13, 15),
        (99, 99),
        (239, 248),
        (27, 28),
        (249, 251),
        (253, 266),
        (109, 110),
        (267, 270),
        (272, 272),
        (300, 302),
        (305, 305),
        (314, 315),
        (158, 158),
        (155, 155),
        (163, 163),
        (320, 326),
        (150, 150),
        (164, 164),
        (169, 169),
        (327, 346),
    ],
];

/// Liest, wie die Zeichen heißen. Das erste heißt immer `.notdef`. Mit dem letzten Bereich können mehr Namen
/// dastehen, als es Zeichen gibt. In einem unbekannten Format steht für veraPDF keiner.
fn read_charset(data: &[u8], place: usize, count: usize) -> Parsed<Vec<u32>> {
    let mut charset = vec![0];
    let mut reader = Reader::new(data, place);
    let format = reader.u8()?;
    while charset.len() < count && format <= 2 {
        let first = u32::from(reader.u16()?);
        let more = match format {
            0 => 0,
            1 => reader.u8()?.into(),
            _ => reader.u16()?.into(),
        };
        charset.extend(first..=first + more);
    }
    Ok(charset)
}

/// Liest, zu welcher Gruppe jedes Zeichen gehört. Wo nichts steht, ist es die erste.
fn read_groups(file: &File, data: &[u8], place: usize, count: usize) -> Parsed<Vec<u8>> {
    let mut reader = Reader::new(data, place);
    match reader.u8()? {
        0 => Ok(reader.take(count)?.to_vec()),
        3 => {
            let mut groups = vec![0; count];
            let ranges = reader.u16()?;
            let mut first = usize::from(reader.u16()?);
            for _ in 0..ranges {
                let (group, next) = (reader.u8()?, usize::from(reader.u16()?));
                if let Some(range) = groups.get_mut(first..next.min(count)) {
                    file.spend(1 + range.len() / 256)?;
                    range.fill(group);
                }
                first = next;
            }
            Ok(groups)
        }
        _ => Err(Flaw::Broken),
    }
}

/// Eigene Kodierung: Zeichen je Code. Unbekannte Formate enthalten für veraPDF nichts.
fn own_codes(file: &File, data: &[u8], place: usize) -> Parsed<HashMap<u8, usize>> {
    let mut reader = Reader::new(data, place);
    let format = reader.u8()?;
    let mut codes = HashMap::new();
    if format & 0x7F > 1 {
        return Ok(codes);
    }
    let count = reader.u8()?;
    let mut glyph = 1;
    for _ in 0..count {
        let first = reader.u8()?;
        let more = if format & 0x7F == 0 { 0 } else { usize::from(reader.u8()?) };
        file.spend(1 + more)?;
        codes.extend((first..=u8::MAX).zip(glyph..=glyph + more));
        glyph += more + 1;
    }
    if format & 0x80 != 0 {
        // Zusätzliche Codes für Zeichen, die schon einen haben. Für veraPDF steht dort `.notdef`.
        for _ in 0..reader.u8()? {
            let (code, _name) = (reader.u8()?, reader.u16()?);
            codes.insert(code, 0);
        }
    }
    Ok(codes)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{empty, outcome};
    use super::*;

    #[test]
    fn listen() {
        let file = empty();
        let read = |data: &[u8]| {
            outcome(Index::read(&file, &mut Reader::new(data, 0)).map(|index| {
                let items: Vec<_> = (0..index.count).map(|i| String::from_utf8_lossy(index.get(i).unwrap())).collect();
                items.join(",")
            }))
        };
        assert_eq!(read(&[0, 0]), "");
        assert_eq!(read(&[0, 2, 1, 1, 3, 4, b'a', b'b', b'c']), "ab,c");
        assert_eq!(read(&[0, 2, 1, 1, 3, 4, b'a', b'b']), "verworfen");
        assert_eq!(read(&[0, 1, 1, 1, 0]), "verworfen");
        let unclear = "kein Urteil: In einer Schrift im PDF ist eine Liste durcheinander.";
        assert_eq!(read(&[0, 1, 1, 0, 1]), unclear);
        assert_eq!(read(&[0, 2, 1, 1, 3, 2, b'a']), unclear);
    }

    #[test]
    fn angaben() {
        let file = empty();
        let read = |data: &[u8]| {
            outcome(Settings::read(&file, data, 0..data.len()).map(|settings| {
                settings.0.iter().map(|(key, numbers)| format!("{key:X} {numbers:?}")).collect::<Vec<_>>().join(", ")
            }))
        };
        assert_eq!(read(&[140, 141, 18, 28, 0xFF, 0xFE, 12, 7]), "12 [1.0, 2.0], C07 [-2.0]");
        assert_eq!(read(&[30, 0xE1, 0xA5, 0xC3, 0xFF, 15]), "F [-0.0015]");
        // Zahlen vor ROS gehören auch zur nächsten Angabe.
        assert_eq!(read(&[140, 12, 30, 141, 17]), "C1E [], 11 [1.0, 2.0]");
        assert_eq!(read(&[28, 0]), "verworfen");
        assert_eq!(read(&[12]), "kein Urteil: Eine Schrift im PDF bricht mitten in einer Angabe ab.");
        assert_eq!(read(&[139; 0x10000]), "kein Urteil: In einer Schrift im PDF sind die Angaben zu lang.");
        let enough = |data: &[u8]| {
            Settings::read(&file, data, 0..data.len()).unwrap_or(Settings(Vec::new())).require(&NEEDED, 2).is_ok()
        };
        assert!(enough(&[140, 17, 5, 140, 140, 18]));
        assert!(!enough(&[140, 17, 17]));
        assert!(!enough(&[140, 18]));
        // Zwei eigene Texte haben die Nummern 391 und 392.
        assert!(enough(&[138, 139, 4, 28, 1, 136, 4]));
        assert!(!enough(&[139, 138, 4]) && !enough(&[28, 1, 137, 4]));
    }
}
