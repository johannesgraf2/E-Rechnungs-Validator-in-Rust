//! Zerlegt PDF-Text in Objekte und Wörter. Dieselbe Schreibweise gilt in Dateien, Seiteninhalten und
//! Zeichentabellen (CMaps).

use super::object::{Dict, Hex, Key, Object, Text};
use crate::{Load, bad};

/// Tiefer verschachtelte Objekte kommen nicht vor.
const MAX_DEPTH: usize = 256;

/// So viele Werte stecken in keinem Objekt. In wenigen gepackten Bytes haben sonst beliebig viele Platz.
const MAX_VALUES: usize = 1_000_000;

/// So lang ist keine Zeichenkette und so lang kein Name.
const MAX_TEXT: usize = 8 << 20;
const MAX_NAME: usize = 1 << 16;

pub struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
    /// So viele Werte stecken in den Listen und Wörterbüchern, die schon gelesen sind.
    pub values: usize,
}

#[derive(Debug, PartialEq)]
pub enum Token<'a> {
    Object(Object),
    /// Alles andere: Schlüsselwort, Operator, Klammer.
    Word(&'a [u8]),
    End,
}

pub fn is_space(b: u8) -> bool {
    matches!(b, 0 | b'\t' | b'\n' | 0x0c | b'\r' | b' ')
}

pub fn is_eol(b: u8) -> bool {
    matches!(b, b'\n' | b'\r')
}

fn is_delimiter(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

pub fn is_regular(b: u8) -> bool {
    !is_space(b) && !is_delimiter(b)
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Lexer<'a> {
        Lexer { data, pos, values: 0 }
    }

    pub fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    pub fn rest(&self) -> &'a [u8] {
        self.data.get(self.pos..).unwrap_or_default()
    }

    /// Überspringt Leerraum und Kommentare.
    pub fn skip_space(&mut self) {
        while let Some(b) = self.peek() {
            match b {
                b'%' => self.take(|b| !is_eol(b)),
                _ if is_space(b) => self.take(is_space),
                _ => return,
            };
        }
    }

    /// Liest, solange `belongs` gilt.
    pub fn take(&mut self, belongs: impl Fn(u8) -> bool) -> &'a [u8] {
        let rest = self.rest();
        let length = rest.iter().position(|&b| !belongs(b)).unwrap_or(rest.len());
        self.pos += length;
        &rest[..length]
    }

    /// Steht hier `word`? Dann geht es dahinter weiter.
    pub fn eat(&mut self, word: &[u8]) -> bool {
        let found = self.rest().starts_with(word);
        if found {
            self.pos += word.len();
        }
        found
    }

    /// Steht hier ein Zeilenende (CR LF, LF oder CR)? Dann geht es dahinter weiter.
    pub fn eat_eol(&mut self) -> bool {
        self.eat(b"\r\n") || self.eat(b"\n") || self.eat(b"\r")
    }

    pub fn token(&mut self) -> Load<Token<'a>> {
        self.token_at(0)
    }

    /// Nur das nächste Wort: Von einem Wörterbuch und einer Liste ist das die Klammer am Anfang.
    pub fn word(&mut self) -> Load<Token<'a>> {
        self.skip_space();
        let length = match self.rest() {
            [b'<', b'<', ..] => 2,
            [b'[', ..] => 1,
            _ => return self.token(),
        };
        let (word, _) = self.rest().split_at(length);
        self.pos += length;
        Ok(Token::Word(word))
    }

    /// Ein vollständiges Objekt.
    pub fn object(&mut self) -> Load<Object> {
        match self.token()? {
            Token::Object(object) => self.or_reference(object),
            other => bad(format!("Statt eines Objekts steht im PDF {}.", show(&other))),
        }
    }

    /// Operand oder Anweisung im Inhalt einer Seite. Wie bei veraPDF darf zwischen einer Anweisung und einer
    /// Zahl der Zwischenraum fehlen: `0 0 m1 1 l`.
    pub fn instruction(&mut self) -> Load<Token<'a>> {
        self.skip_space();
        let start = self.pos;
        match self.rest() {
            // Eine Klammer ohne Anfang beendet den Inhalt.
            [b']', ..] => return Ok(Token::End),
            // Gleich hinter `ID` stehen Daten.
            [b'I', b'D', ..] => self.pos += 2,
            [b'I', ..] => return bad("Der Inhalt einer Seite im PDF ist beschädigt."),
            // Wörter, die mit diesen Buchstaben anfangen, enden nicht vor einer Ziffer.
            [] | [b'/' | b'(' | b'<' | b'[' | b'0'..=b'9' | b'+' | b'-' | b'.' | b't' | b'f' | b'n' | b'B', ..] => {
                return self.token();
            }
            rest => {
                // `d0` und `d1`
                self.pos += if matches!(rest, [b'd', b'0' | b'1', ..]) { 2 } else { 1 };
                let ends = |b: u8| is_space(b) || matches!(b, b'0'..=b'9' | b'/' | b'(' | b'<' | b'[' | b']');
                self.take(|b| !ends(b));
            }
        }
        Ok(Token::Word(&self.data[start..self.pos]))
    }

    /// Steht hinter der Zahl, die gerade gelesen ist, noch `0 R`? Dann ist alles zusammen ein Verweis.
    pub fn or_reference(&mut self, object: Object) -> Load<Object> {
        if let Object::Integer(_) = object {
            let mut ahead = Lexer::new(self.data, self.pos);
            if let (Ok(Token::Object(generation)), Ok(Token::Word(b"R"))) = (ahead.token(), ahead.token()) {
                let mut items = vec![object, generation];
                reference(&mut items)?;
                self.pos = ahead.pos;
                return Ok(items.remove(0));
            }
        }
        Ok(object)
    }

    fn token_at(&mut self, depth: usize) -> Load<Token<'a>> {
        self.skip_space();
        let Some(b) = self.peek() else { return Ok(Token::End) };
        if depth > MAX_DEPTH {
            return bad("Objekte im PDF sind zu tief verschachtelt.");
        }
        Ok(Token::Object(match b {
            b'/' => {
                self.pos += 1;
                Object::Name(self.name()?)
            }
            b'(' => Object::String(Text { bytes: self.literal()?, hex: None }),
            b'<' if self.eat(b"<<") => Object::Dict(self.dict(depth)?),
            b'<' => Object::String(self.hex()?),
            b'[' => {
                self.pos += 1;
                Object::Array(self.items(b"]", depth)?)
            }
            b'>' if self.rest().starts_with(b">>") => {
                self.pos += 2;
                return Ok(Token::Word(b">>"));
            }
            b'0'..=b'9' | b'+' | b'-' | b'.' => self.number(),
            _ if is_delimiter(b) => {
                let word = &self.rest()[..1];
                self.pos += 1;
                return Ok(Token::Word(word));
            }
            _ => {
                let word = self.take(is_regular);
                match word {
                    b"true" => Object::Bool(true),
                    b"false" => Object::Bool(false),
                    b"null" => Object::Null,
                    _ => return Ok(Token::Word(word)),
                }
            }
        }))
    }

    /// Zahl in der Schreibweise von PDF: ohne Exponent, auch `.5` und `5.`. Sie endet, wo weder eine Ziffer
    /// noch ein Punkt steht: `1-2` sind zwei Zahlen. Was sich nicht lesen lässt, etwa `1.2.3` oder ein Vorzeichen
    /// allein, hält veraPDF für die größte Zahl, die es kennt; das Vorzeichen gilt auch für sie.
    fn number(&mut self) -> Object {
        let negative = self.peek() == Some(b'-');
        self.pos += usize::from(matches!(self.peek(), Some(b'+' | b'-')));
        let digits = self.take(|b| b.is_ascii_digit() || b == b'.');
        let text = str::from_utf8(digits).unwrap_or_default();
        if digits.contains(&b'.') {
            let value = text.parse().unwrap_or(f64::MAX);
            Object::Real(if negative { -value } else { value })
        } else {
            let value = text.parse().unwrap_or(i64::MAX);
            Object::Integer(if negative { -value } else { value })
        }
    }

    /// Objekte bis zum Ende `end`; `5 0 R` wird ein Verweis.
    fn items(&mut self, end: &[u8], depth: usize) -> Load<Vec<Object>> {
        let mut items = Vec::new();
        loop {
            self.values += 1;
            if self.values > MAX_VALUES {
                return bad("Ein Objekt im PDF hat zu viele Werte.");
            }
            match self.token_at(depth + 1)? {
                Token::Object(object) => items.push(object),
                Token::Word(b"R") if matches!(items.as_slice(), [.., Object::Integer(_), Object::Integer(_)]) => {
                    reference(&mut items)?;
                }
                Token::Word(word) if word == end => return Ok(items),
                // Ein unbekanntes Wort als Wert im Wörterbuch zählt wie `null`.
                Token::Word(_) if end == b">>" && items.len() % 2 == 1 => items.push(Object::Null),
                other => return bad(format!("In einem Objekt im PDF steht {}.", show(&other))),
            }
        }
    }

    fn dict(&mut self, depth: usize) -> Load<Dict> {
        let mut dict = Dict::default();
        let mut items = self.items(b">>", depth)?.into_iter();
        while let Some(key) = items.next() {
            match (key, items.next()) {
                (Object::Name(key), Some(value)) => dict.insert(key, value),
                _ => return bad("Ein Wörterbuch im PDF ist unvollständig."),
            }
        }
        Ok(dict)
    }

    /// Zeichenkette in runden Klammern.
    fn literal(&mut self) -> Load<Vec<u8>> {
        self.pos += 1;
        let mut text = Vec::new();
        let mut open = 0;
        while let Some(b) = self.peek() {
            short(&text, MAX_TEXT)?;
            self.pos += 1;
            match b {
                b')' if open == 0 => return Ok(text),
                b'\\' => {
                    self.escape(&mut text);
                    continue;
                }
                b'\r' => {
                    self.eat(b"\n");
                    text.push(b'\n');
                    continue;
                }
                b'(' => open += 1,
                b')' => open -= 1,
                _ => {}
            }
            text.push(b);
        }
        bad("Eine Zeichenkette im PDF hat kein Ende.")
    }

    /// Ein Zeichen hinter `\`.
    fn escape(&mut self, text: &mut Vec<u8>) {
        let Some(b) = self.peek() else { return };
        self.pos += 1;
        text.push(match b {
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'b' => 8,
            b'f' => 0x0c,
            b'\n' => return,
            b'\r' => {
                self.eat(b"\n");
                return;
            }
            b'0'..=b'7' => {
                let mut code = u32::from(b - b'0');
                for _ in 0..2 {
                    let Some(digit @ b'0'..=b'7') = self.peek() else { break };
                    self.pos += 1;
                    code = code * 8 + u32::from(digit - b'0');
                }
                code as u8
            }
            other => other,
        });
    }

    /// Name hinter dem `/`, `#xx` aufgelöst.
    fn name(&mut self) -> Load<Vec<u8>> {
        let mut rest = short(self.take(is_regular), MAX_NAME)?;
        let behind = self.peek();
        let is_cut = matches!(rest, [.., b'#'] | [.., b'#', b'0'..=b'9' | b'A'..=b'F' | b'a'..=b'f']);
        if is_cut && behind.is_some_and(is_space) {
            // Für veraPDF gehört dann der Leerraum zum Namen.
            return bad("In einem Namen im PDF fehlt etwas hinter `#`.");
        }
        let mut name = Vec::with_capacity(rest.len());
        while let [b, tail @ ..] = rest {
            rest = tail;
            match (b, tail) {
                // Ganz am Ende der Daten löst veraPDF `#xx` nicht mehr auf.
                (b'#', [high, low, tail @ ..]) if behind.is_some() || !tail.is_empty() => {
                    match (hex_digit(*high), hex_digit(*low)) {
                        (Some(high), Some(low)) => {
                            name.push(high << 4 | low);
                            rest = tail;
                        }
                        _ => name.push(b'#'),
                    }
                }
                (b'#', []) if behind.is_none() => {}
                _ => name.push(*b),
            }
        }
        Ok(name)
    }

    /// Zeichenkette in spitzen Klammern.
    fn hex(&mut self) -> Load<Text> {
        self.pos += 1;
        let content = short(self.take(|b| b != b'>'), 2 * MAX_TEXT)?;
        if !self.eat(b">") {
            return bad("Eine Zeichenkette im PDF hat kein Ende.");
        }
        let mut digits: Vec<u8> = content.iter().filter_map(|&b| hex_digit(b)).collect();
        let count = content.iter().filter(|&&b| !is_space(b)).count();
        let hex = Some(Hex { digits: count, clean: count == digits.len() });
        if digits.len() % 2 == 1 {
            digits.push(0);
        }
        Ok(Text { bytes: digits.as_chunks::<2>().0.iter().map(|[a, b]| a << 4 | b).collect(), hex })
    }
}

/// Macht aus den letzten beiden Zahlen einen Verweis.
fn reference(items: &mut Vec<Object>) -> Load<()> {
    let mut last = || items.pop().filter(|o| o.string().is_none()).and_then(|o| u32::try_from(o.integer()?).ok());
    let (Some(generation), Some(number)) = (last(), last()) else {
        return bad("Ein Verweis im PDF ist unvollständig.");
    };
    items.push(Object::Ref(Key { number, generation }));
    Ok(())
}

pub fn hex_digit(b: u8) -> Option<u8> {
    char::from(b).to_digit(16).map(|d| d as u8)
}

fn short(text: &[u8], limit: usize) -> Load<&[u8]> {
    if text.len() > limit { bad("Ein Text im PDF ist zu lang.") } else { Ok(text) }
}

fn show(token: &Token) -> String {
    match token {
        Token::Object(_) => "ein Objekt".into(),
        Token::Word(word) => format!("\"{}\"", word[..word.len().min(20)].escape_ascii()),
        Token::End => "nichts mehr".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Liest bis zum Ende und trennt das Gelesene mit `|`; Anweisungen stehen in spitzen Klammern.
    fn read<'a>(text: &'a str, next: impl Fn(&mut Lexer<'a>) -> Load<Token<'a>>) -> String {
        let mut lexer = Lexer::new(text.as_bytes(), 0);
        let mut parts = Vec::new();
        loop {
            parts.push(match next(&mut lexer) {
                Ok(Token::End) => return parts.join("|"),
                Ok(Token::Word(word)) => format!("<{}>", word.escape_ascii()),
                Ok(Token::Object(Object::Integer(number))) => number.to_string(),
                Ok(Token::Object(Object::Real(number))) => format!("{number:e}"),
                Ok(Token::Object(object)) => format!("{object:?}"),
                Err(e) => {
                    parts.push(e.to_string());
                    return parts.join("|");
                }
            });
        }
    }

    #[test]
    fn zahlen_enden_vor_dem_ersten_fremden_zeichen() {
        for (text, want) in [
            ("0 -1 +2 007", "0|-1|2|7"),
            ("1.5 -.5 +.25 4.", "1.5e0|-5e-1|2.5e-1|4e0"),
            ("1-2+3", "1|-2|3"),
            ("0true", "0|Bool(true)"),
            ("7endobj", "7|<endobj>"),
            // Was keine Zahl ist, liegt außerhalb aller Grenzen.
            ("+ -", "9223372036854775807|-9223372036854775807"),
            ("99999999999999999999", "9223372036854775807"),
            ("-9223372036854775808", "-9223372036854775807"),
            (". -1.2.3", "1.7976931348623157e308|-1.7976931348623157e308"),
        ] {
            assert_eq!(read(text, Lexer::token), want, "{text}");
        }
    }

    #[test]
    fn anweisungen_brauchen_keinen_zwischenraum() {
        for (text, want) in [
            ("0 0 1 1re f", "0|0|1|1|<re>|<f>"),
            ("0 g1 0 0 RG", "0|<g>|1|0|0|<RG>"),
            ("0 0 m1 1 l", "0|0|<m>|1|1|<l>"),
            ("q/a gs", "<q>|Name([97])|<gs>"),
            // Diese Anfangsbuchstaben kennt auch `true`, `false`, `null`, `BI`.
            ("f1 1 B2 T1", "<f1>|1|<B2>|<T>|1"),
            ("0 d0 0 d1 0 d2", "0|<d0>|0|<d1>|0|<d>|2"),
            ("f* b* T* '\"", "<f*>|<b*>|<T*>|<\\'\\\">"),
            ("g%c\n q) Q", "<g%c>|<q)>|<Q>"),
            ("q ] Q", "<q>"),
            ("q Ix Q", "<q>|Der Inhalt einer Seite im PDF ist beschädigt."),
        ] {
            assert_eq!(read(text, Lexer::instruction), want, "{text}");
        }
    }

    #[test]
    fn rauten_in_namen() {
        let name = |text: &str| match Lexer::new(text.as_bytes(), 0).object() {
            Ok(object) => String::from_utf8(object.name().unwrap().into()).unwrap(),
            Err(e) => e.to_string(),
        };
        for (text, want) in [
            ("/A#42#4a ", "ABJ"),
            ("/A##42/", "A#B"),
            ("/A#4G#G4 ", "A#4G#G4"),
            ("/A#4/", "A#4"),
            ("/A#/", "A#"),
            ("/A#4 ", "In einem Namen im PDF fehlt etwas hinter `#`."),
            ("/A#\n", "In einem Namen im PDF fehlt etwas hinter `#`."),
            ("/#41#42", "A#42"),
            ("/A#4", "A#4"),
            ("/A#", "A"),
        ] {
            assert_eq!(name(text), want, "{text}");
        }
    }

    #[test]
    fn unbekannte_woerter_zaehlen_nur_als_wert_wie_null() {
        let object = |text: &str| Lexer::new(text.as_bytes(), 0).object();
        assert_eq!(object("<</A foo /B 5 0R /C R /D 1>>"), object("<</A null /B 5 0 R /C null /D 1>>"));
        assert_eq!(object("[1 foo]").unwrap_err().to_string(), "In einem Objekt im PDF steht \"foo\".");
        assert_eq!(object("<</A 1 2>>").unwrap_err().to_string(), "Ein Wörterbuch im PDF ist unvollständig.");
    }
}
