//! Liest Schriftprogramme im Format Type 1 (Adobe Type 1 Font Format, Version 1.1).
//!
//! Auf einen lesbaren Teil in PostScript folgt ein verschlüsselter. Er hält sich an einen festen Aufbau und lässt sich
//! deshalb lesen, ohne ihn auszuführen (Kapitel 7 der Beschreibung).

use super::cff::small;
use super::encoding::STANDARD;
use super::postscript::{Encoding, Program, Token, token};
use super::{Flaw, MAX_STACK, Parsed, Reader, unclear, usable};
use crate::pdf::lexer::{Lexer, is_space};
use crate::pdf::{File, latin1};
use crate::{Load, bad};
use memchr::memmem::find;
use std::collections::HashMap;

/// Startwerte für die Verschlüsselung des hinteren Teils und der einzelnen Zeichen.
const EEXEC: u16 = 55665;
const CHARSTRING: u16 = 4330;

/// Schluss einer Schrift. Bis dorthin zählt alles zum verschlüsselten Teil, auch die Nullen davor.
const END: &[u8] = b"cleartomark";

pub struct Type1 {
    encoding: Encoding,
    /// Breite je Zeichen in Tausendsteln der Schriftgröße, falls es eine nennt.
    widths: HashMap<String, Option<f64>>,
}

impl Type1 {
    /// Liest eine Schrift, wie sie in PDF-Dateien steht: ohne die Kopfzeilen von PFB-Dateien und mit
    /// verschlüsseltem Teil in Bytes, nicht in Hexadezimalziffern (ISO 32000-1, 9.9). Der Aufwand geht vom Vorrat
    /// der Datei ab.
    pub fn read(file: &File, data: &[u8]) -> Load<Option<Type1>> {
        usable(Type1::parse(file, data))
    }

    fn parse(file: &File, data: &[u8]) -> Parsed<Type1> {
        let lexer = &mut Lexer::new(data, 0);
        let mut program = Program::new(file);
        let mut widths = HashMap::new();
        while program.run(lexer)? {
            let rest = lexer.rest();
            if rest.first().is_some_and(|&byte| !is_space(byte)) {
                return unclear("In einer Schrift im PDF fehlt der Zwischenraum hinter `eexec`.");
            }
            let end = find(rest, END).unwrap_or(rest.len());
            // Entschlüsseln und lesen lässt sich jedes Byte nur einmal.
            file.spend(end)?;
            widths = read_hidden(file, &decrypt(rest[..end].trim_ascii_start(), EEXEC, 4))?;
            widths.values_mut().flatten().for_each(|width| *width *= program.scale);
            lexer.pos = data.len().min(lexer.pos + end + END.len());
        }
        if widths.is_empty() { Err(Flaw::Broken) } else { Ok(Type1 { encoding: program.encoding, widths }) }
    }

    /// Name des Zeichens zu einem Code nach der Kodierung, die in der Schrift steht.
    pub fn name_of(&self, code: u8) -> Option<&str> {
        let code = usize::from(code);
        match &self.encoding {
            Encoding::Unknown => None,
            Encoding::Standard => Some(if STANDARD[code].is_empty() { ".notdef" } else { STANDARD[code] }),
            Encoding::Own(names) => names.get(code)?.as_deref(),
        }
    }

    /// Namen aller Zeichen. Solche ohne Breite zählen nicht.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.widths.iter().filter(|(_, width)| width.is_some()).map(|(name, _)| name.as_str())
    }

    /// Breite eines Zeichens in Tausendsteln der Schriftgröße; `None`, wenn es fehlt.
    pub fn width(&self, name: &str) -> Option<f64> {
        *self.widths.get(name)?
    }
}

/// Entschlüsselter Teil: Unterprogramme und Zeichen. Zurück kommt die Breite je Zeichen in Einheiten der Schrift.
fn read_hidden(file: &File, data: &[u8]) -> Parsed<HashMap<String, Option<f64>>> {
    let lexer = &mut Lexer::new(data, 0);
    // So viele zufällige Bytes stehen vor jedem Programm.
    let mut random = 4;
    let mut subroutines = HashMap::new();
    let mut widths: HashMap<String, Option<f64>> = HashMap::new();
    loop {
        match token(lexer)? {
            Token::Name(b"lenIV") => random = whole(lexer)?.map_or(random, |number| number.max(0) as usize),
            // /Subrs ANZAHL array, dann je Unterprogramm dup NUMMER LÄNGE RD BYTES NP
            Token::Name(b"Subrs") => {
                let count = whole(lexer)?;
                token(lexer)?;
                for _ in 0..count.unwrap_or(1) {
                    let (Token::Word(b"dup") | Token::Name(b"dup")) = token(lexer)? else { break };
                    if count.is_none() {
                        return unclear("In einer Schrift im PDF fehlt die Zahl der Unterprogramme.");
                    }
                    let (number, length) = (number(lexer)?, number(lexer)?);
                    let program = program(lexer, length, random, usize::MAX)?;
                    // Statt NP darf auch `noaccess put` dastehen.
                    if let Token::Word(b"noaccess") | Token::Name(b"noaccess") = token(lexer)? {
                        token(lexer)?;
                    }
                    if let Some(width) = width(&program, &subroutines)? {
                        subroutines.insert(number, width);
                    }
                }
            }
            // /CharStrings ANZAHL dict dup begin, dann je Zeichen /NAME LÄNGE RD BYTES ND
            Token::Name(b"CharStrings") => {
                let Some(count) = whole(lexer)? else { continue };
                for _ in 0..3 {
                    token(lexer)?;
                }
                for _ in 0..count {
                    let name = match token(lexer)? {
                        Token::Name(name) => latin1(name),
                        Token::Word(b"end") => break,
                        _ => return Err(Flaw::Broken),
                    };
                    let length = whole(lexer)?.ok_or(Flaw::Broken)?;
                    let program = program(lexer, length, random, 1)?;
                    token(lexer)?;
                    // Steht ein Zeichen mehrfach da, gilt die letzte Breite.
                    file.store(100 + name.len())?;
                    let known = widths.entry(name).or_default();
                    *known = width(&program, &subroutines)?.or(*known);
                }
            }
            Token::Word(word) if word.starts_with(b"closefile") && !widths.is_empty() => return Ok(widths),
            Token::End if widths.is_empty() => return Err(Flaw::Broken),
            // Meist verwirft veraPDF auch so eine Schrift, aber nicht immer.
            Token::End => return unclear("Einer Schrift im PDF fehlt der Schluss."),
            _ => {}
        }
    }
}

/// Ganze Zahl. Steht dort ein Wort oder ein Text, ist es danach auch gelesen.
fn whole(lexer: &mut Lexer) -> Parsed<Option<i64>> {
    match token(lexer)? {
        Token::Whole(number @ -999_999..=999_999) => Ok(Some(number)),
        Token::Whole(_) | Token::Decimal(_) => unclear("In einer Schrift im PDF steht eine ungewöhnliche Zahl."),
        _ => Ok(None),
    }
}

/// Zahl zu einem Unterprogramm. Fehlt sie, nimmt veraPDF irgendeine von weiter vorn.
fn number(lexer: &mut Lexer) -> Parsed<i64> {
    whole(lexer)?.map_or_else(|| unclear("In einer Schrift im PDF fehlt eine Zahl."), Ok)
}

/// Programm der Form `RD BYTES`. Wie das Wort davor heißt, legt die Schrift selbst fest; üblich ist auch `-|`.
/// Dahinter übergeht veraPDF bis zu `spaces` Leerzeichen; vorgeschrieben ist genau eines.
fn program(lexer: &mut Lexer, length: i64, random: usize, spaces: usize) -> Parsed<Vec<u8>> {
    lexer.skip_space();
    if let [b'-', next, ..] = lexer.rest()
        && !is_space(*next)
    {
        // Nach einem Minus liest veraPDF hier nur noch ein Zeichen.
        lexer.pos += 2;
    } else {
        token(lexer)?;
    }
    lexer.pos += lexer.rest().iter().take(spaces).take_while(|byte| is_space(**byte)).count();
    let bytes = usize::try_from(length).ok().and_then(|length| lexer.rest().get(..length)).ok_or(Flaw::Broken)?;
    lexer.pos += bytes.len();
    Ok(decrypt(bytes, CHARSTRING, random))
}

/// Breite, die ein Zeichenprogramm nennt, in ganzen Einheiten der Schrift. Von Unterprogrammen zählt für veraPDF nur,
/// welche Breite sie für sich allein nennen.
pub(super) fn width(program: &[u8], subroutines: &HashMap<i64, f64>) -> Load<Option<f64>> {
    let mut reader = Reader::new(program, 0);
    let mut stack: Vec<f64> = Vec::new();
    while let Some(command) = command(&mut reader) {
        match command {
            // hsbw: Abstand links, Breite
            13 => return Ok(stack.last().map(|width| width.trunc())),
            // sbw: Abstand links und unten, Breite, Höhe
            0x0C07 => return Ok(stack.iter().nth_back(1).map(|width| width.trunc())),
            // callsubr
            10 => {
                if let Some(width) = stack.pop().and_then(|number| subroutines.get(&(number as i64))) {
                    return Ok(Some(*width));
                }
            }
            // div
            0x0C0C => {
                if let [.., dividend, divisor] = stack[..] {
                    stack.truncate(stack.len() - 2);
                    stack.push(if divisor == 0.0 { 0.0 } else { dividend / divisor });
                }
            }
            byte @ 32..=255 => {
                let number =
                    if byte == 255 { reader.i32().map(f64::from) } else { small(byte.to_be_bytes()[1], &mut reader) };
                let Ok(number) = number else { return Ok(None) };
                if stack.len() == MAX_STACK {
                    return bad("Ein Zeichen im PDF ist zu aufwendig.");
                }
                stack.push(number);
            }
            _ => {
                // So viele Zahlen gehören zum Befehl.
                let used = match command {
                    4 | 6 | 7 | 22 | 0x0C11 => 1,
                    1 | 3 | 5 | 21 | 0x0C21 => 2,
                    30 | 31 => 4,
                    0x0C06 => 5,
                    8 | 0x0C01 | 0x0C02 => 6,
                    _ => 0,
                };
                stack.truncate(stack.len().saturating_sub(used));
            }
        }
    }
    Ok(None)
}

/// Nächster Befehl eines Zeichenprogramms; auf eine 12 folgt seine zweite Hälfte.
fn command(reader: &mut Reader) -> Option<u16> {
    let byte = reader.u8().ok()?;
    Some(if byte == 12 { 0x0C00 | u16::from(reader.u8().ok()?) } else { byte.into() })
}

/// Entschlüsselt Daten und lässt die ersten `skip` Bytes weg (Abschnitt 7 der Beschreibung).
fn decrypt(data: &[u8], key: u16, skip: usize) -> Vec<u8> {
    let mut key = key;
    let plain = data.iter().map(|&byte| {
        let plain = byte ^ (key >> 8) as u8;
        key = u16::from(byte).wrapping_add(key).wrapping_mul(52845).wrapping_add(22719);
        plain
    });
    plain.skip(skip).collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{empty, outcome};
    use super::*;

    /// Gegenstück zu [`decrypt`].
    fn encrypt(data: &[u8], key: u16) -> Vec<u8> {
        let mut key = key;
        let cipher = data.iter().map(|&plain| {
            let byte = plain ^ (key >> 8) as u8;
            key = u16::from(byte).wrapping_add(key).wrapping_mul(52845).wrapping_add(22719);
            byte
        });
        cipher.collect()
    }

    /// Programm eines Zeichens: vier zufällige Bytes und `0 breite hsbw`.
    fn glyph(width: u16) -> Vec<u8> {
        let [high, low] = (width - 108).to_be_bytes();
        encrypt(&[0, 0, 0, 0, 139, 247 + high, low, 13], CHARSTRING)
    }

    /// Liest eine Schrift aus dem Teil hinter `eexec`. `#` steht darin für das Programm eines Zeichens, das 500 breit
    /// ist, und alle seine Angaben: `8 RD …`.
    fn read(hidden: &str) -> String {
        let mut plain = b"0000".to_vec();
        for (i, part) in hidden.split('#').enumerate() {
            if i > 0 {
                plain.extend([b"8 RD ", glyph(500).as_slice()].concat());
            }
            plain.extend(part.as_bytes());
        }
        let font = [b"/Encoding StandardEncoding def eexec\n", encrypt(&plain, EEXEC).as_slice(), END].concat();
        let file = empty();
        outcome(Type1::parse(&file, &font).map(|font| {
            let width = |name| font.width(name).map_or("fehlt".into(), |width| width.to_string());
            format!("{} {}, {} {}", font.name_of(65).unwrap(), width("A"), font.name_of(66).unwrap(), width("B"))
        }))
    }

    #[test]
    fn zeichen_und_unterprogramme() {
        for (hidden, result) in [
            ("/CharStrings 2 dict dup begin /A # ND /B # ND end closefile", "A 500, B 500"),
            ("/CharStrings 1 dict dup begin /A # ND /B # ND end closefile", "A 500, B fehlt"),
            ("/Subrs 1 array dup 0 # NP ND /CharStrings 1 dict dup begin /B # ND end closefile", "A fehlt, B 500"),
            ("/Subrs 1 array dup 0 # noaccess put /CharStrings 1 dict dup begin /B # ND closefile", "A fehlt, B 500"),
            ("/CharStrings 2 dict dup begin /A # ND", "verworfen"),
            ("/CharStrings 1 dict dup begin /A # ND", "kein Urteil: Einer Schrift im PDF fehlt der Schluss."),
            ("/CharStrings 2 dict dup begin A # ND closefile", "verworfen"),
            ("/CharStrings 2 dict dup begin /A 99 RD abc", "verworfen"),
            ("closefile", "verworfen"),
        ] {
            assert_eq!(read(hidden), result, "{hidden}");
        }
    }

    #[test]
    fn unklares_gibt_kein_urteil() {
        for (hidden, reason) in [
            ("/lenIV 4.0 def", "In einer Schrift im PDF steht eine ungewöhnliche Zahl."),
            ("/Subrs x array dup 0 # NP", "In einer Schrift im PDF fehlt die Zahl der Unterprogramme."),
            ("/Subrs 1 array dup x # NP", "In einer Schrift im PDF fehlt eine Zahl."),
        ] {
            assert_eq!(read(hidden), format!("kein Urteil: {reason}"), "{hidden}");
        }
        let file = empty();
        let missing = Type1::read(&file, b"currentfile eexec(").err().unwrap();
        assert_eq!(missing.to_string(), "In einer Schrift im PDF fehlt der Zwischenraum hinter `eexec`.");
        let long = width(&vec![139; MAX_STACK + 1], &HashMap::new()).unwrap_err();
        assert_eq!(long.to_string(), "Ein Zeichen im PDF ist zu aufwendig.");
    }

    #[test]
    fn befehle_vor_der_breite() {
        let known = HashMap::from([(3, 250.0)]);
        for (program, result) in [
            // 100 200 hsbw
            (&[239, 247, 92, 13][..], Some(200.0)),
            // 100 200 100 div hsbw
            (&[239, 247, 92, 239, 12, 12, 13], Some(2.0)),
            // 100 0 div hsbw
            (&[239, 139, 12, 12, 13], Some(0.0)),
            // 1 2 300 4 sbw
            (&[140, 141, 247, 192, 143, 12, 7], Some(300.0)),
            // 3 callsubr und 4 callsubr
            (&[142, 10], Some(250.0)),
            (&[143, 10], None),
            // 1 2 rmoveto hsbw
            (&[140, 141, 21, 13], None),
            (&[255, 0, 0], None),
            (&[], None),
        ] {
            assert_eq!(width(program, &known).unwrap(), result, "{program:?}");
        }
    }
}
