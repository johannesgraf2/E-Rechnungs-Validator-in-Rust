//! Liest Zeichentabellen (CMaps). Sie ordnen Codes aus Texten den Zeichen einer Schrift (CIDs) oder
//! Unicode zu (ISO 32000-1, 9.7.5 und 9.10.3; Adobe Technical Note 5014).
//!
//! Wo die Norm etwas offen lässt oder eine Tabelle gegen sie verstößt, gilt die Lesart von veraPDF.

use super::{Flaw, Parsed, unclear};
use crate::pdf::lexer::{Lexer, Token, is_eol, is_space};
use crate::pdf::{Object, latin1};
use crate::{Load, bad};
use std::collections::{BTreeMap, HashMap};
use std::iter::{once, repeat, successors};
use std::sync::Arc;

/// Anfänge der Abschnitte mit Einträgen.
const SECTIONS: [&[u8]; 7] = [
    b"begincodespacerange",
    b"begincidchar",
    b"begincidrange",
    b"beginnotdefchar",
    b"beginnotdefrange",
    b"beginbfchar",
    b"beginbfrange",
];

/// Befehle, die veraPDF ausführt und an denen es scheitert, wenn die Angaben davor nicht passen. In gewöhnlichen
/// Tabellen kommt keiner davon vor.
const OPERATORS: &str = "abs add and array atan bitshift ceiling cleartomark copy cos cvi cvr div eq exch exp floor \
    for ge gt idiv if ifelse index le length ln load log lt mod mul ne neg not or put roll round sin sqrt sub \
    truncate xor";

/// So viele Bereiche gültiger Codes nennt keine Tabelle. In den vordefinierten sind es höchstens fünf.
const MAX_SPACES: usize = 100;

/// Mehr Bytes hat ein Text zu einem Code nicht (ISO 32000-1, 9.10.3).
const MAX_TEXT: usize = 512;

/// Liefert eine vordefinierte Tabelle.
pub type Predefined<'p> = &'p dyn Fn(&str) -> Load<Option<Arc<CMap>>>;

#[derive(Default)]
pub struct CMap {
    /// Schreibrichtung (`WMode`): 0 waagerecht, 1 senkrecht.
    pub direction: i64,
    /// Tabelle, die diese ergänzt.
    base: Option<Arc<CMap>>,
    /// Welche Codes es gibt, auch nach der Tabelle darunter. Die kürzesten stehen vorn.
    spaces: Vec<Space>,
    /// Beginnt diese Tabelle oder die darunter mit einem unmöglichen Bereich von Codes? Dann ist unklar, welche es gibt.
    is_unclear: bool,
    /// Länge der kürzesten Codes, soweit diese Tabelle selbst welche nennt.
    shortest: Option<usize>,
    /// Abstand vom Code zur CID.
    cids: Ranges<u32>,
    highest: i32,
    /// Ersatzzeichen für Codes, die kein eigenes haben (`notdef`).
    substitutes: Ranges<u32>,
    /// Texte zu einzelnen Codes.
    texts: HashMap<u32, String>,
    /// Texte zu aufeinanderfolgenden Codes.
    runs: Ranges<Run>,
}

/// Codes gleicher Länge: je Byte der kleinste und der größte Wert.
type Space = Vec<(u8, u8)>;

/// Werte zu Bereichen von Codes: je Anfang das Ende und der Wert.
struct Ranges<T>(BTreeMap<u32, (u32, T)>);

/// Einträge mit dem ersten und dem letzten Code. Welcher bei mehreren zu einem Code gilt, steht erst am Ende fest.
#[derive(Default)]
struct Entries {
    cids: Vec<(u32, u32, u32)>,
    substitutes: Vec<(u32, u32, u32)>,
    runs: Vec<(u32, u32, Run)>,
}

/// Text zum ersten Code eines Bereichs, als Zahl aus `size` Bytes. Von Code zu Code zählt sie weiter.
#[derive(Clone, Copy)]
struct Run {
    first: u32,
    text: u64,
    size: usize,
}

impl<T> Default for Ranges<T> {
    fn default() -> Ranges<T> {
        Ranges(BTreeMap::new())
    }
}

impl<T: Copy> Ranges<T> {
    /// Überschneiden sich Einträge, gilt der spätere.
    fn new(entries: impl Iterator<Item = (u32, u32, T)>) -> Ranges<T> {
        let mut ranges = BTreeMap::new();
        // Aus vier Bytes liest veraPDF eine Zahl mit Vorzeichen.
        for (first, last, value) in entries.filter(|&(first, last, _)| first as i32 <= last as i32) {
            while let Some((&start, &(end, old))) = ranges.range(..=last).next_back()
                && end >= first
            {
                ranges.remove(&start);
                if end > last {
                    ranges.insert(last + 1, (end, old));
                }
                if start < first {
                    ranges.insert(start, (first - 1, old));
                }
            }
            ranges.insert(first, (last, value));
        }
        Ranges(ranges)
    }

    fn get(&self, code: u32) -> Option<T> {
        let (_, (last, value)) = self.0.range(..=code).next_back()?;
        (code <= *last).then_some(*value)
    }
}

impl Run {
    fn text(&self, code: u32) -> Load<String> {
        let number = self.text.wrapping_add((code - self.first).into()).to_be_bytes();
        let Some(unused) = number.len().checked_sub(self.size) else {
            return bad("In einer CMap im PDF ist der Text zu einem Bereich zu lang.");
        };
        // Beginnt der Text mit einem Nullbyte, sieht veraPDF nur das letzte Byte. Steht eine Kennung für die
        // Reihenfolge der Bytes darin, wird daraus ein ungültiges Zeichen.
        Ok(match &number[unused..] {
            bytes if bytes.windows(2).any(|pair| matches!(pair, [0xFE, 0xFF] | [0xFF, 0xFE])) => "\u{FFFE}".into(),
            [0, ..] => char::from(number[7]).into(),
            bytes => utf16(bytes),
        })
    }
}

impl CMap {
    /// Vordefinierte Tabelle für Codes aus zwei Bytes, die selbst schon die CID sind.
    pub fn identity(name: &str) -> CMap {
        CMap {
            direction: i64::from(name.ends_with('V')),
            spaces: vec![vec![(0, 0xFF); 2]],
            cids: Ranges::new(once((0, 0xFFFF, 0))),
            highest: 0xFFFF,
            ..CMap::default()
        }
    }

    /// Liest eine Tabelle. `base` ist die Tabelle, die sie ergänzt, falls das außerhalb der Daten steht.
    pub fn read(data: &[u8], base: Option<Arc<CMap>>, predefined: Predefined) -> Load<CMap> {
        let mut map = CMap { base: base.clone(), ..CMap::default() };
        match map.fill(data, predefined) {
            Ok(()) => {}
            // Ist ein Eintrag falsch aufgebaut, verwirft veraPDF alle.
            Err(Flaw::Broken) => map = CMap { base: base.clone(), ..CMap::default() },
            Err(Flaw::Unclear(error)) => return Err(error),
        }
        map.spaces.extend(base.iter().flat_map(|base| base.spaces.iter().cloned()));
        map.is_unclear |= base.is_some_and(|base| base.is_unclear);
        if map.spaces.is_empty() {
            map.shortest = Some(1);
        }
        map.spaces.sort_by_key(Vec::len);
        Ok(map)
    }

    fn fill(&mut self, data: &[u8], predefined: Predefined) -> Parsed<()> {
        let mut entries = Entries::default();
        let lexer = &mut Lexer::new(data, 0);
        let mut previous = Token::End;
        // So viele ganze Zahlen stehen unmittelbar davor.
        let mut numbers = 0;
        loop {
            let current = token(lexer)?;
            match (&current, previous) {
                (Token::End, _) => break,
                (Token::Object(Object::Name(name)), _) if name == b"WMode" => match (token(lexer)?, token(lexer)?) {
                    (Token::Object(Object::Integer(direction)), Token::Word(b"def"))
                        if i32::try_from(direction).is_ok() =>
                    {
                        self.direction = direction;
                    }
                    _ => return unclear("Die Schreibrichtung einer CMap im PDF ist unlesbar."),
                },
                (Token::Word(b"usecmap"), Token::Object(Object::Name(name))) => {
                    if let Some(base) = predefined(&latin1(&name))? {
                        self.add_base(base)?;
                    }
                }
                // Wie viele Einträge ein Abschnitt hat, steht davor. Steht dort etwas anderes, liest veraPDF keinen.
                // Ein leerer Abschnitt beginnt für veraPDF auch mit `begin` allein oder mit einem fremden Namen.
                (Token::Word(section), Token::Object(Object::Integer(count)))
                    if SECTIONS.contains(section) || section.starts_with(b"begin") && count as i32 <= 0 =>
                {
                    if numbers > 1 {
                        return unclear("In einer CMap im PDF stehen vor einem Abschnitt mehrere Zahlen.");
                    }
                    for left in (0..count as i32).rev() {
                        self.add_entry(section, lexer, left == 0, &mut entries)?;
                    }
                    // Dahinter kommt das Ende des Abschnitts.
                    token(lexer)?;
                }
                (Token::Word(word), previous) if !is_usual(word, &previous) => {
                    return unclear("In einer CMap im PDF steht ein ungewöhnlicher Befehl.");
                }
                _ => {}
            }
            numbers = if is_whole(&current) { numbers + 1 } else { 0 };
            previous = current;
        }
        self.cids = Ranges::new(entries.cids.into_iter());
        // Hier gilt zu jedem Code der erste Eintrag.
        self.substitutes = Ranges::new(entries.substitutes.into_iter().rev());
        self.runs = Ranges::new(entries.runs.into_iter().rev());
        Ok(())
    }

    fn add_base(&mut self, base: Arc<CMap>) -> Parsed<()> {
        if self.base.as_ref().is_some_and(|known| !Arc::ptr_eq(known, &base)) {
            return unclear("Eine CMap im PDF ergänzt zwei verschiedene andere.");
        }
        self.spaces.extend(base.spaces.iter().cloned());
        self.is_unclear |= base.is_unclear;
        self.base = Some(base);
        Ok(())
    }

    /// Liest einen Eintrag eines Abschnitts.
    fn add_entry(&mut self, section: &[u8], lexer: &mut Lexer, is_last: bool, entries: &mut Entries) -> Parsed<()> {
        let first = hex(token(lexer)?)?;
        let last = if section.ends_with(b"range") { hex(token(lexer)?)? } else { first.clone() };
        if section == b"begincodespacerange" {
            return self.add_space(&first, &last);
        }
        if first.len() > 4 || last.len() > 4 {
            return unclear("In einer CMap im PDF ist ein Code zu lang.");
        }
        let (first, last) = (number(&first) as u32, number(&last) as u32);
        // In einem Bereich mit Texten darf sich nur das letzte Byte ändern (ISO 32000-1, 9.10.3).
        let near = first & !0xFF | last & 0xFF;
        match (section, token(lexer)?) {
            (b"beginbfchar", Token::Object(text)) => _ = self.texts.insert(first, single(text)?),
            (b"beginbfrange", Token::Object(Object::Array(texts))) => {
                let count = (first..=near).count();
                if texts.len() < count {
                    return Err(Flaw::Broken);
                }
                // Überzählige Texte hält veraPDF für den nächsten Eintrag.
                if texts.len() > count && !is_last {
                    return unclear("In einer CMap im PDF stehen zu einem Bereich zu viele Texte.");
                }
                for (code, text) in (first..=near).zip(texts) {
                    self.texts.insert(code, single(text)?);
                }
            }
            (b"beginbfrange", text) => {
                let Ok(text) = hex(text) else {
                    return unclear("In einer CMap im PDF ist der Text zu einem Bereich unlesbar.");
                };
                if !text.is_empty() {
                    entries.runs.push((first, near, Run { first, text: number(&text), size: text.len() }));
                }
            }
            (_, Token::Object(Object::Integer(cid))) => {
                let Ok(cid) = i32::try_from(cid).and_then(u32::try_from) else {
                    return unclear("In einer CMap im PDF steht eine unmögliche CID.");
                };
                if section.starts_with(b"beginnotdef") {
                    entries.substitutes.push((first, last, cid));
                } else {
                    let distance = cid.wrapping_sub(first);
                    self.highest = self.highest.max(last.wrapping_add(distance) as i32);
                    entries.cids.push((first, last, distance));
                }
            }
            _ => return Err(Flaw::Broken),
        }
        Ok(())
    }

    fn add_space(&mut self, first: &[u8], last: &[u8]) -> Parsed<()> {
        if self.spaces.len() >= MAX_SPACES {
            return unclear("Eine CMap im PDF nennt zu viele Bereiche von Codes.");
        }
        let space: Space = first.iter().copied().zip(last.iter().copied()).collect();
        // Sind die Grenzen eines Bereichs verkehrt oder verschieden lang, übergeht ihn veraPDF. Steht so einer aber ganz
        // vorn, bringt er auch andere durcheinander.
        if first.is_empty() || first.len() != last.len() || space.iter().any(|(low, high)| low > high) {
            self.is_unclear |= self.spaces.is_empty();
            return Ok(());
        }
        // Dasselbe gilt für einen, der sich mit einem früheren überschneidet.
        let overlaps = |known: &Space| known.iter().zip(&space).all(|(a, b)| a.0 <= b.1 && b.0 <= a.1);
        if !self.spaces.iter().any(overlaps) {
            self.shortest = Some(self.shortest.map_or(space.len(), |length| length.min(space.len())));
            self.spaces.push(space);
        }
        Ok(())
    }

    /// So viele Schritte (siehe `File::spend`) kostet es ungefähr, den nächsten Code zu lesen.
    pub fn effort(&self) -> usize {
        1 + self.spaces.len()
    }

    /// Nächster Code in einem Text: seine Länge und sein Wert. Codes, die es nicht gibt, zählen als 0.
    pub fn next(&self, text: &[u8]) -> Load<(usize, u32)> {
        if self.is_unclear {
            return bad("Eine CMap im PDF beginnt mit einem unmöglichen Bereich von Codes.");
        }
        // Bricht der Text mitten im Code ab, gelten die fehlenden Bytes als FF.
        let bytes = || text.iter().copied().chain(repeat(0xFF));
        let fitting = |space: &&Space| {
            let limits = space.iter().zip(bytes());
            limits.take_while(|((low, high), byte)| (low..=high).contains(&byte)).count()
        };
        let known = self.spaces.iter().find(|space| fitting(space) == space.len());
        // Passt kein Bereich ganz, ist der Code so lang wie in dem, der am weitesten passt.
        let similar = || self.spaces.iter().rev().max_by_key(fitting).filter(|space| fitting(space) > 0);
        // An einem ganz fremden Code scheitert veraPDF, wenn nur die Tabelle darunter Bereiche nennt.
        let Some(size) = known.or_else(similar).map(Vec::len).or(self.shortest) else {
            return bad("In einem Text im PDF steht ein Code, den es in der CMap der Schrift nicht gibt.");
        };
        let code =
            if known.is_some() { bytes().take(size).fold(0, |code, byte| code << 8 | u32::from(byte)) } else { 0 };
        Ok((size.clamp(1, text.len().max(1)), code))
    }

    /// Diese Tabelle und die, die sie ergänzt.
    fn line(&self) -> impl Iterator<Item = &CMap> {
        successors(Some(self), |map| map.base.as_deref())
    }

    /// Zeichen der Schrift zu einem Code.
    pub fn cid(&self, code: u32) -> u32 {
        let distance = self.line().find_map(|map| map.cids.get(code));
        let substitute = || self.line().find_map(|map| map.substitutes.get(code)).unwrap_or(0);
        distance.map_or_else(substitute, |distance| code.wrapping_add(distance))
    }

    /// Text zu einem Code. Auf die Länge des Codes kommt es nicht an, nur auf seinen Wert.
    pub fn text(&self, code: u32) -> Load<Option<String>> {
        for map in self.line() {
            if let Some(text) = map.texts.get(&code) {
                return Ok(Some(text.clone()));
            }
            if let Some(run) = map.runs.get(code) {
                return run.text(code).map(Some);
            }
        }
        Ok(None)
    }

    /// Größte CID, die vorkommt; Ersatzzeichen zählen nicht mit.
    pub fn highest(&self) -> i64 {
        self.line().map(|map| map.highest).max().unwrap_or(0).into()
    }
}

/// Nächstes Stück einer Tabelle.
fn token<'a>(lexer: &mut Lexer<'a>) -> Parsed<Token<'a>> {
    lexer.take(is_space);
    while lexer.eat(b"%") {
        // Hier endet ein Kommentar für veraPDF auch an einem Seitenvorschub.
        lexer.take(|byte| !is_eol(byte) && byte != 0x0C);
        lexer.take(is_space);
    }
    match lexer.token()? {
        // Eine geschweifte Klammer beginnt in PostScript ein Programm, `#` folgt auf die Basis einer Zahl.
        Token::Word([b'>' | b'{' | b'#', ..]) => unclear("In einer CMap im PDF steht ein ungewöhnliches Zeichen."),
        token => Ok(token),
    }
}

fn is_whole(token: &Token) -> bool {
    matches!(token, Token::Object(Object::Integer(_)))
}

/// Kommt der Befehl in Tabellen an dieser Stelle vor, oder übergeht ihn veraPDF?
fn is_usual(word: &[u8], previous: &Token) -> bool {
    match word {
        b"dict" => is_whole(previous),
        b"dup" => matches!(previous, Token::Word(b"dict")),
        b"defineresource" => matches!(previous, Token::Object(_)),
        b"pop" => matches!(previous, Token::Word(b"defineresource")),
        _ => OPERATORS.split(' ').all(|known| known.as_bytes() != word),
    }
}

/// Codes stehen in spitzen Klammern.
fn hex(token: Token) -> Parsed<Vec<u8>> {
    match token {
        Token::Object(Object::String(text)) if text.hex.is_some() && text.bytes.len() <= MAX_TEXT => Ok(text.bytes),
        Token::Object(Object::String(text)) if text.hex.is_some() => {
            unclear("In einer CMap im PDF ist ein Text zu lang.")
        }
        _ => Err(Flaw::Broken),
    }
}

fn number(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |number, &byte| number << 8 | u64::from(byte))
}

/// Text zu einem einzelnen Code. Statt des Texts darf ein Name dastehen. Ein einzelnes Byte steht für sich.
fn single(text: Object) -> Parsed<String> {
    match text {
        Object::Name(name) => Ok(latin1(&name)),
        text => Ok(match hex(Token::Object(text))?.as_slice() {
            [byte] => char::from(*byte).into(),
            bytes => utf16(bytes),
        }),
    }
}

/// Text in UTF-16. Ein einzelnes Byte am Ende ist ein Fehler.
fn utf16(bytes: &[u8]) -> String {
    let (pairs, rest) = bytes.as_chunks::<2>();
    let units = pairs.iter().map(|&pair| u16::from_be_bytes(pair)).chain(rest.iter().map(|_| 0xFFFD));
    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(data: &str, base: Option<CMap>) -> Load<CMap> {
        let predefined = |name: &str| Ok((name == "Identity-H").then(|| Arc::new(CMap::identity(name))));
        CMap::read(data.as_bytes(), base.map(Arc::new), &predefined)
    }

    fn open(data: &str) -> CMap {
        read(data, None).expect("lesbar")
    }

    fn next(map: &CMap, text: &[u8]) -> (usize, u32) {
        map.next(text).expect("bekannter Code")
    }

    fn text(map: &CMap, code: u32) -> Option<String> {
        map.text(code).expect("lesbar")
    }

    #[test]
    fn codes_verschiedener_laenge() {
        let map = open("2 begincodespacerange <00> <80> <8140> <9FFC> endcodespacerange");
        assert_eq!(next(&map, b"A"), (1, 0x41));
        assert_eq!(next(&map, &[0x81, 0x40, 0x41]), (2, 0x8140));
        // Das zweite Byte liegt außerhalb.
        assert_eq!(next(&map, &[0x81, 0x20, 0x41]), (2, 0));
        assert_eq!(next(&map, &[0xFF, 0x41]), (1, 0));
        // Am weitesten passt der Bereich mit drei Bytes.
        let map = open("3 begincodespacerange <00> <0F> <4150> <4250> <416070> <426070> endcodespacerange");
        assert_eq!(next(&map, &[0x41, 0x60, 0x01, 0x02]), (3, 0));
        assert_eq!(next(&map, &[0x41, 0x01, 0x01, 0x02]), (2, 0));
    }

    #[test]
    fn abgebrochener_code() {
        assert_eq!(next(&CMap::identity("Identity-H"), &[0x02]), (1, 0x02FF));
    }

    #[test]
    fn bereiche_die_sich_ueberschneiden() {
        let own = "1 begincodespacerange <00> <FF> endcodespacerange";
        assert_eq!(next(&open(&format!("/Identity-H usecmap {own}")), &[1, 2]), (2, 0x0102));
        assert_eq!(next(&open(&format!("{own} /Identity-H usecmap")), &[1, 2]), (1, 1));
        let base = Some(CMap::identity("Identity-H"));
        assert_eq!(next(&read(own, base).unwrap(), &[1, 2]), (1, 1));
        let map = open("2 begincodespacerange <0000> <FFFF> <41> <42> endcodespacerange");
        assert_eq!(next(&map, &[0x41, 0x42]), (2, 0x4142));
    }

    #[test]
    fn unmoegliche_bereiche() {
        for wrong in ["<4143> <4342>", "<41> <4142>", "<41> <>", "<> <41>", "<> <>"] {
            let map = open(&format!("2 begincodespacerange <42> <45> {wrong} endcodespacerange"));
            assert_eq!([next(&map, &[0x41, 0x42]), next(&map, b"B")], [(1, 0), (1, 0x42)], "{wrong}");
            let data = format!(
                "2 begincodespacerange {wrong} <42> <45> endcodespacerange 1 beginbfchar <41> <0061> endbfchar"
            );
            let map = open(&data);
            assert!(map.next(b"B").is_err() && read("", Some(open(&data))).unwrap().next(b"B").is_err(), "{wrong}");
            // Texte haben damit nichts zu tun.
            assert_eq!(text(&map, 0x41).as_deref(), Some("a"));
        }
    }

    #[test]
    fn fremder_code() {
        let narrow = || Some(open("1 begincodespacerange <4000> <44FF> endcodespacerange"));
        assert_eq!(next(&narrow().unwrap(), &[0x45, 0x41]), (2, 0));
        assert!(read("", narrow()).unwrap().next(&[0x45, 0x41]).is_err());
        assert_eq!(next(&open(""), &[0x45, 0x41]), (1, 0));
    }

    #[test]
    fn zeichen_der_schrift() {
        let map = open(
            "/Identity-H usecmap 2 begincidrange <0010> <0020> 5 <0030> <0020> 9 endcidrange
             1 begincidchar <0011> 77 endcidchar 1 beginnotdefrange <0000> <001F> 3 endnotdefrange",
        );
        assert_eq!([0x10, 0x11, 0x12, 0x30].map(|code| map.cid(code)), [5, 77, 7, 0x30]);
        assert_eq!(map.highest(), 0xFFFF);
        let map = open("2 beginnotdefrange <00> <1F> 3 <10> <2F> 4 endnotdefrange");
        assert_eq!([0x1F, 0x20, 0x30].map(|code| map.cid(code)), [3, 4, 0]);
        assert_eq!(map.highest(), 0);
    }

    #[test]
    fn vor_dem_abschnitt_steht_seine_laenge() {
        let map = open("1 begincidchar <41> 1 <42> 2 endcidchar 1 begincidchar <43> 3 endcidchar");
        assert_eq!([0x41, 0x42, 0x43].map(|code| map.cid(code)), [1, 0, 3]);
        for count in ["", "1.0", "1 /x", "(1)", "1 foo", "0", "2147483648"] {
            let map = open(&format!("{count} begincidchar <41> 1 endcidchar 1 begincidchar <42> 2 endcidchar"));
            assert_eq!([0x41, 0x42].map(|code| map.cid(code)), [0, 2], "{count}");
        }
    }

    #[test]
    fn leere_abschnitte() {
        for (word, cid) in [
            ("0 begin", 0),
            ("-1 beginfoo", 0),
            ("4294967295 begincmap", 0),
            ("+ begin", 0),
            ("1 begin", 1),
            ("0 dict begin", 1),
            // Das Vorzeichen allein ist die kleinste Zahl. Ihre unteren 32 Bit ergeben 1.
            ("- begin", 1),
        ] {
            // Statt des Endes überspringt veraPDF die nächste Zahl.
            let map = open(&format!("{word} 1 begincidchar <41> 1 endcidchar 1 begincidchar <42> 2 endcidchar"));
            assert_eq!([0x41, 0x42].map(|code| map.cid(code)), [cid, 2], "{word}");
        }
    }

    #[test]
    fn ein_falscher_eintrag_verwirft_alle() {
        for wrong in [
            "3 begincidchar <43> 3 endcidchar",
            "1 begincidchar <43> x endcidchar",
            "1 begincidchar 43 3 endcidchar",
            "1 begincidrange <43> 3 endcidrange",
            "1 begincodespacerange <00> 5 endcodespacerange",
            "1 beginbfchar <43> (C) endbfchar",
            "1 beginbfrange <43> <44> [<0043>] endbfrange",
            "1 begincidchar <43>",
        ] {
            let data =
                format!("/WMode 1 def 1 begincidchar <41> 1 endcidchar 1 beginbfchar <41> <0041> endbfchar {wrong}");
            let map = read(&data, Some(CMap::identity("Identity-V"))).unwrap();
            assert_eq!((map.cid(0x41), text(&map, 0x41), map.direction), (0x41, None, 0), "{wrong}");
        }
    }

    #[test]
    fn texte() {
        let map = open(
            "4 beginbfchar <41> <0061> <41> <00620063> <42> <> <43> /Euro endbfchar
             4 beginbfrange <41> <45> <0066> <50> <51> [<0078> <0079007A>] <43> <47> <0030> <70> <72> <> endbfrange
             1 beginbfrange <60> <61> [<0078> <0079> <007A>] endbfrange",
        );
        assert_eq!(text(&map, 0x41).as_deref(), Some("bc"));
        assert_eq!(text(&map, 0x42).as_deref(), Some(""));
        assert_eq!(text(&map, 0x43).as_deref(), Some("Euro"));
        // Von zwei Bereichen gilt der erste.
        assert_eq!(text(&map, 0x45).as_deref(), Some("j"));
        assert_eq!(text(&map, 0x47).as_deref(), Some("4"));
        assert_eq!(text(&map, 0x51).as_deref(), Some("yz"));
        assert_eq!(text(&map, 0x61).as_deref(), Some("y"));
        assert_eq!((text(&map, 0x62), text(&map, 0x70)), (None, None));
    }

    #[test]
    fn bereich_endet_mit_dem_letzten_byte() {
        let map = open("2 beginbfrange <0001> <0102> <0041> <0205> <0304> <0061> endbfrange");
        assert_eq!(text(&map, 2).as_deref(), Some("B"));
        assert_eq!((text(&map, 3), text(&map, 0x100), text(&map, 0x205)), (None, None, None));
    }

    #[test]
    fn text_zaehlt_im_bereich_weiter() {
        let map = open(
            "5 beginbfrange <10> <12> <0066006C> <20> <22> <00FF> <30> <32> <FEFE> <40> <42> <41> <50> <52>
             <004100420043004400450046> endbfrange",
        );
        assert_eq!(text(&map, 0x12).as_deref(), Some("n"));
        assert_eq!(text(&map, 0x21).as_deref(), Some("\u{100}"));
        assert_eq!(text(&map, 0x31).as_deref(), Some("\u{FFFE}"));
        assert_eq!(text(&map, 0x41).as_deref(), Some("\u{FFFD}"));
        assert!(map.text(0x50).is_err());
    }

    #[test]
    fn unklares_gibt_kein_urteil() {
        let long = format!("1 beginbfchar <41> <{}> endbfchar", "0041".repeat(257));
        let spaces: String = (0..=MAX_SPACES).map(|code| format!("<{code:02X}> <{code:02X}> ")).collect();
        let many = format!("{} begincodespacerange {spaces}endcodespacerange", MAX_SPACES + 1);
        for data in [
            "/WMode 1.0 def",
            "/WMode 4294967296 def",
            "/WMode 1 1 add def",
            "1 begincidchar <41> 1 >",
            "1 begincidchar <41> 16#41 endcidchar",
            "1 begincidchar <41> -1 endcidchar",
            "1 begincidchar <41> 2147483648 endcidchar",
            "1 begincidrange <41> <0000000042> 1 endcidrange",
            "2 beginbfrange <41> <41> [<0041> <0042>] <42> <42> <0042> endbfrange",
            "1 beginbfrange <41> <42> x endbfrange",
            "1 1 add pop",
            "% x\u{C}1 1 add pop",
            "{1}",
            "foo dup",
            "currentdict defineresource pop",
            "<41",
            "1 0 begin",
            "--1 beginbfchar",
            "1 1 begincidchar <41> 1 endcidchar",
            &long,
            &many,
        ] {
            assert!(read(data, None).is_err(), "{data}");
        }
        assert!(read("/Identity-H usecmap", Some(CMap::identity("Identity-V"))).is_err());
    }

    #[test]
    fn viele_bereiche() {
        let ranges: String = (0..60_000).map(|code| format!("<{code:04X}> <{code:04X}> 5\n")).collect();
        let map = open(&format!("60000 begincidrange\n{ranges}endcidrange"));
        let start = std::time::Instant::now();
        assert!((0..60_000).all(|code| map.cid(code) == 5));
        assert!(start.elapsed().as_secs() < 5);
    }
}
