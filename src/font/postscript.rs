//! Führt den lesbaren Teil einer Schrift im Format Type 1 aus. Er ist in PostScript geschrieben.
//!
//! veraPDF kennt nur wenige Anweisungen und übergeht alle anderen. Passen die Angaben zu einer nicht, verwirft es die
//! ganze Schrift. Deshalb zählt hier, was wirklich auf dem Stapel liegt.

use super::{Flaw, MAX_STACK, Parsed, unclear};
use crate::pdf::lexer::{self, Lexer, is_regular};
use crate::pdf::{File, Object, latin1};
use std::collections::HashSet;

/// Anweisungen, die veraPDF ebenfalls ausführt, die aber in keiner gewöhnlichen Schrift vorkommen.
const UNUSUAL: &str =
    "abs add ceiling cleartomark copy count counttomark div floor idiv length load mod mul neg roll round sub";

/// So viel Speicher braucht ein Wert, auch einer mit Namen.
const VALUE_SIZE: usize = 40;

/// Kleinster Teil eines PostScript-Programms.
pub(super) enum Token<'a> {
    Name(&'a [u8]),
    Whole(i64),
    Decimal(f64),
    /// Zeichenkette oder Wahrheitswert. Auf den Inhalt kommt es nirgends an.
    Text,
    /// Anweisung oder Klammer.
    Word(&'a [u8]),
    End,
}

pub(super) struct Program<'a> {
    /// Was das Programm an Arbeit und Speicher braucht, geht vom Vorrat dieser Datei ab.
    file: &'a File<'a>,
    pub encoding: Encoding,
    /// Tausendstel der Schriftgröße je Einheit der Schrift.
    pub scale: f64,
    stack: Vec<Value<'a>>,
    lists: Vec<List<'a>>,
    /// Namen, denen das Programm einen Wert gibt.
    defined: HashSet<&'a [u8]>,
    is_looping: bool,
}

/// Name des Zeichens je Code.
pub(super) enum Encoding {
    /// Keine, oder eine, die veraPDF nicht kennt.
    Unknown,
    Standard,
    Own(Vec<Option<String>>),
}

#[derive(Clone, Copy)]
enum Value<'a> {
    Number(f64),
    Name(&'a [u8]),
    Text,
    /// Stelle in der Sammlung aller Listen.
    List(usize),
    Other,
}

/// Liste in eckigen oder Programm in geschweiften Klammern.
struct List<'a> {
    items: Vec<Value<'a>>,
    source: &'a [u8],
}

/// Zahlen enden wie im PDF, wo weder eine Ziffer noch ein Punkt steht: `65x` ist eine Zahl und ein Wort.
pub(super) fn token<'a>(lexer: &mut Lexer<'a>) -> Parsed<Token<'a>> {
    lexer.skip_space();
    // In Namen hat `#` hier keine Bedeutung.
    if lexer.eat(b"/") {
        return Ok(Token::Name(lexer.take(is_regular)));
    }
    match lexer.word() {
        Ok(lexer::Token::Word(b">")) => Err(Flaw::Broken),
        Ok(lexer::Token::Word(word)) => Ok(Token::Word(word)),
        Ok(lexer::Token::Object(Object::Integer(number))) => Ok(Token::Whole(number)),
        Ok(lexer::Token::Object(Object::Real(number))) => Ok(Token::Decimal(number)),
        Ok(lexer::Token::Object(_)) => Ok(Token::Text),
        Ok(lexer::Token::End) => Ok(Token::End),
        // Zu einer Zeichenkette ohne Ende gehört für veraPDF alles dahinter.
        Err(_) if lexer.rest().is_empty() => Ok(Token::Text),
        Err(error) => Err(error.into()),
    }
}

impl<'a> Program<'a> {
    pub fn new(file: &'a File<'a>) -> Program<'a> {
        Program {
            file,
            encoding: Encoding::Unknown,
            scale: 1.0,
            stack: Vec::new(),
            lists: Vec::new(),
            defined: HashSet::new(),
            is_looping: false,
        }
    }

    /// Führt das Programm bis zum nächsten `eexec` aus. Kommt keines mehr, ist das Ergebnis `false`.
    pub fn run(&mut self, lexer: &mut Lexer<'a>) -> Parsed<bool> {
        loop {
            let value = match self.token(lexer)? {
                Token::End => return Ok(false),
                Token::Word(b"eexec") | Token::Name(b"eexec") => return Ok(true),
                Token::Word(b"[" | b"{") => self.list(lexer)?,
                Token::Word(word) => {
                    self.execute(word)?;
                    continue;
                }
                Token::Whole(number) => Value::number(number as f64, lexer)?,
                Token::Decimal(number) => Value::number(number, lexer)?,
                Token::Name(name) => {
                    let mut ahead = Lexer::new(lexer.data, lexer.pos);
                    // Das gilt auch ohne `def`.
                    if name == b"Encoding"
                        && let Token::Word(b"StandardEncoding") | Token::Name(b"StandardEncoding") = token(&mut ahead)?
                    {
                        self.encoding = Encoding::Standard;
                        lexer.pos = ahead.pos;
                        continue;
                    }
                    Value::Name(name)
                }
                Token::Text => Value::Text,
            };
            self.stack.push(value);
        }
    }

    /// Nächstes Stück des Programms. Eine Schleife kann dasselbe sehr oft lesen.
    fn token(&self, lexer: &mut Lexer<'a>) -> Parsed<Token<'a>> {
        if self.stack.len() > MAX_STACK {
            return unclear("Eine Schrift im PDF ist zu aufwendig.");
        }
        let start = lexer.pos;
        let token = token(lexer)?;
        self.file.spend(5 + (lexer.pos - start) / 8)?;
        Ok(token)
    }

    /// Liest eine Liste oder ein Programm. Die Klammer davor ist schon gelesen; schließen darf sie jede Art.
    fn list(&mut self, lexer: &mut Lexer<'a>) -> Parsed<Value<'a>> {
        let start = lexer.pos;
        let mut items = Vec::new();
        // So viele innere Klammern sind noch offen.
        let mut open = 0;
        loop {
            let end = lexer.pos;
            let item = match self.token(lexer)? {
                Token::End | Token::Word(b")") => return Err(Flaw::Broken),
                Token::Word(b"[" | b"{") => {
                    open += 1;
                    continue;
                }
                Token::Word(b"]" | b"}") if open == 0 => {
                    self.file.store(VALUE_SIZE)?;
                    self.lists.push(List { items, source: &lexer.data[start..end] });
                    return Ok(Value::List(self.lists.len() - 1));
                }
                Token::Word(b"]" | b"}") => {
                    open -= 1;
                    Value::Other
                }
                Token::Word(_) => Value::Other,
                Token::Whole(number) => Value::number(number as f64, lexer)?,
                Token::Decimal(number) => Value::number(number, lexer)?,
                Token::Name(name) => Value::Name(name),
                Token::Text => Value::Text,
            };
            if open == 0 {
                self.file.store(VALUE_SIZE)?;
                items.push(item);
            }
        }
    }

    fn execute(&mut self, word: &[u8]) -> Parsed<()> {
        match word {
            b"begin" => _ = self.stack.pop(),
            b"pop" => _ = self.pop()?,
            b"clear" => self.stack.clear(),
            b"dup" => {
                let value = self.pop()?;
                self.stack.extend([value, value]);
            }
            b"exch" => {
                let (last, value) = (self.pop()?, self.pop()?);
                self.stack.extend([last, value]);
            }
            b"index" => {
                let depth = usize::try_from(self.pop_number()?).ok();
                let Some(&value) = depth.and_then(|depth| self.stack.iter().nth_back(depth)) else {
                    return unclear("Eine Schrift im PDF greift auf Werte zu, die es nicht gibt.");
                };
                self.stack.push(value);
            }
            b"dict" => {
                self.pop_number()?;
                self.stack.push(Value::Other);
            }
            b"array" => {
                let size = usize::try_from(self.pop_number()?).map_err(|_| Flaw::Broken)?;
                self.file.spend(size)?;
                self.file.store(VALUE_SIZE * (1 + size))?;
                self.stack.push(Value::List(self.lists.len()));
                self.lists.push(List { items: vec![Value::Other; size], source: b"" });
            }
            b"put" => {
                let value = self.stack.pop();
                let index = usize::try_from(self.pop_number()?).map_err(|_| Flaw::Broken)?;
                let Some(Value::List(list)) = self.stack.pop() else { return Err(Flaw::Broken) };
                *self.lists[list].items.get_mut(index).ok_or(Flaw::Broken)? = value.ok_or(Flaw::Broken)?;
            }
            b"def" => {
                if let [.., key, value] = self.stack[..] {
                    self.stack.truncate(self.stack.len() - 2);
                    if let Value::Name(name) = key {
                        self.define(name, value)?;
                    }
                }
            }
            b"for" => self.repeat()?,
            b"mark" | b"<<" | b">>" => self.stack.push(Value::Other),
            // In einer Schleife übergeht veraPDF auch unbekannte Anweisungen nicht.
            _ if self.is_looping
                || self.defined.contains(word)
                || UNUSUAL.split(' ').any(|unusual| unusual.as_bytes() == word) =>
            {
                return unclear("In einer Schrift im PDF steht eine ungewöhnliche Anweisung.");
            }
            _ => {}
        }
        Ok(())
    }

    /// Von allen Angaben zählen nur Kodierung und Maßstab.
    fn define(&mut self, name: &'a [u8], value: Value) -> Parsed<()> {
        self.file.store(VALUE_SIZE)?;
        self.defined.insert(name);
        let list = if let Value::List(list) = value { Some(self.lists[list].items.as_slice()) } else { None };
        match (name, list) {
            (b"Encoding", Some(items)) => {
                let names = items.iter().take(256).map(|item| match item {
                    Value::Name(name) => {
                        self.file.store(name.len())?;
                        Ok(Some(latin1(name)))
                    }
                    Value::Text => unclear("In der Kodierung einer Schrift im PDF steht ein Text statt eines Namens."),
                    _ => Ok(None),
                });
                self.encoding = Encoding::Own(names.collect::<Parsed<_>>()?);
            }
            (b"Encoding", None) => self.encoding = Encoding::Unknown,
            (b"FontMatrix", Some(items)) => {
                let mut numbers =
                    items.iter().filter_map(|item| if let Value::Number(n) = item { Some(n) } else { None });
                self.scale = numbers.next().map_or(0.0, |scale| scale * 1000.0);
                if numbers.count() > 5 {
                    return unclear("Der Maßstab einer Schrift im PDF hat zu viele Zahlen.");
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Schleife (`for`).
    fn repeat(&mut self) -> Parsed<()> {
        let Some(Value::List(program)) = self.stack.pop() else { return Err(Flaw::Broken) };
        let (last, change, first) = (self.pop_number()?, self.pop_number()?, self.pop_number()?);
        if change < 1 || last < first || self.is_looping {
            return unclear("In einer Schrift im PDF steht eine ungewöhnliche Schleife.");
        }
        self.is_looping = true;
        for number in (first..=last).step_by(change as usize) {
            self.stack.push(Value::Number(number.into()));
            if self.run(&mut Lexer::new(self.lists[program].source, 0))? {
                return unclear("In einer Schrift im PDF steht `eexec` in einer Schleife.");
            }
        }
        self.is_looping = false;
        Ok(())
    }

    /// Ohne Werte auf dem Stapel bricht veraPDF ab.
    fn pop(&mut self) -> Parsed<Value<'a>> {
        self.stack.pop().map_or_else(|| unclear("In einer Schrift im PDF fehlt ein Wert."), Ok)
    }

    /// Zahl als Angabe zu einer Anweisung. Nachkommastellen zählen nicht.
    fn pop_number(&mut self) -> Parsed<i32> {
        if let Some(Value::Number(number)) = self.stack.pop() { Ok(number as i32) } else { Err(Flaw::Broken) }
    }
}

impl Value<'_> {
    /// Zahl. Steht dahinter gleich `#`, ist sie die Basis der nächsten: `8#101`.
    fn number(number: f64, lexer: &mut Lexer) -> Parsed<Value<'static>> {
        let mut number = Some(number);
        if lexer.eat(b"#") {
            let digits = str::from_utf8(lexer.take(is_regular)).unwrap_or_default();
            // Mit Buchstaben als Ziffern kommt veraPDF nicht immer zurecht.
            let base = number.filter(|base| (2.0..=36.0).contains(base) && digits.bytes().all(|b| b.is_ascii_digit()));
            number = base.and_then(|base| i32::from_str_radix(digits, base as u32).ok()).map(f64::from);
        }
        match number {
            Some(number) if number.abs() < 2f64.powi(31) => Ok(Value::Number(number)),
            _ => unclear("Eine Zahl in einer Schrift im PDF ist unlesbar."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{empty, outcome};
    use super::*;

    /// Namen zu den Codes 65 bis 67 und der Maßstab, sobald das Programm zu Ende ist.
    fn run(source: &str) -> String {
        let file = empty();
        let mut program = Program::new(&file);
        outcome(program.run(&mut Lexer::new(source.as_bytes(), 0)).map(|_| {
            let names = match &program.encoding {
                Encoding::Unknown => "unbekannt".to_string(),
                Encoding::Standard => "Standard".to_string(),
                Encoding::Own(names) => {
                    let name = |code: usize| names.get(code).map_or("fehlt", |name| name.as_deref().unwrap_or("leer"));
                    [65, 66, 67].map(name).join(" ")
                }
            };
            format!("{names}, {}", program.scale)
        }))
    }

    #[test]
    fn kodierung_und_massstab() {
        for (source, result) in [
            ("", "unbekannt, 1"),
            ("/Encoding StandardEncoding def /FontMatrix [0.002 0 0 0.002 0 0] readonly def", "Standard, 2"),
            ("/Encoding 67 array 0 1 255 { 1 index exch /.notdef put } for", "verworfen"),
            ("/Encoding 67 array 0 1 66 { 1 index exch /.notdef put } for dup 65 /A put def", "A .notdef fehlt, 1"),
            ("/Encoding 256 array dup 65 /A put dup 8#102 /B put readonly def", "A B leer, 1"),
            // Danach gilt nur, was davor kam.
            ("/Encoding 256 array def eexec /FontMatrix [0.002] def", "leer leer leer, 1"),
            ("/Encoding 5 def /FontMatrix [/x [1] 0.003 {4 5}] def", "unbekannt, 3"),
            ("/FontMatrix 0.002 def", "unbekannt, 1"),
            ("/FontMatrix {} def", "unbekannt, 0"),
            ("/Encoding [/a", "verworfen"),
            ("/Encoding [/a ) ] def", "verworfen"),
            ("/Encoding 2 array 65 /A put", "verworfen"),
            ("(x) dict", "verworfen"),
            ("-1 array", "verworfen"),
            ("<41 >", "unbekannt, 1"),
            ("5 >", "verworfen"),
        ] {
            assert_eq!(run(source), result, "{source}");
        }
    }

    #[test]
    fn unklares_gibt_kein_urteil() {
        let long = "1 ".repeat(MAX_STACK + 2);
        for (source, reason) in [
            ("pop", "In einer Schrift im PDF fehlt ein Wert."),
            ("1 2 index", "Eine Schrift im PDF greift auf Werte zu, die es nicht gibt."),
            ("1 2 add", "In einer Schrift im PDF steht eine ungewöhnliche Anweisung."),
            ("/RD {string} def RD", "In einer Schrift im PDF steht eine ungewöhnliche Anweisung."),
            ("0 1 2 {pop foo} for", "In einer Schrift im PDF steht eine ungewöhnliche Anweisung."),
            ("0 -1 2 {pop} for", "In einer Schrift im PDF steht eine ungewöhnliche Schleife."),
            ("0 1 2 {pop 0 1 2 {pop} for} for", "In einer Schrift im PDF steht eine ungewöhnliche Schleife."),
            ("0 1 2 {eexec} for", "In einer Schrift im PDF steht `eexec` in einer Schleife."),
            ("/Encoding [(A)] def", "In der Kodierung einer Schrift im PDF steht ein Text statt eines Namens."),
            ("/FontMatrix [1 0 0 1 0 0 0] def", "Der Maßstab einer Schrift im PDF hat zu viele Zahlen."),
            ("16#1F", "Eine Zahl in einer Schrift im PDF ist unlesbar."),
            ("2147483648", "Eine Zahl in einer Schrift im PDF ist unlesbar."),
            (&long, "Eine Schrift im PDF ist zu aufwendig."),
        ] {
            assert_eq!(run(source), format!("kein Urteil: {reason}"), "{source}");
        }
    }
}
