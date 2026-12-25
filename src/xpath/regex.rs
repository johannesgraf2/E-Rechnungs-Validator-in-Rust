//! Reguläre Ausdrücke nach XPath und XML Schema, übersetzt für die Bibliothek `regex`.
//!
//! Die Schreibweise ist ähnlich, aber nicht gleich: `\s` meint dort nur vier Zeichen, `\d` alle
//! Ziffern aus Unicode, `\w` „alles außer Satzzeichen, Trennern und Sonstigem“, und Klassen kennen
//! eine Differenz (`[a-z-[aeiou]]`). Was die Übersetzung nicht kennt, ist ein Fehler.

use super::value::{Res, XError};
use regex::Regex;

const SPACE: &str = r" \t\n\r";
const NOT_WORD: &str = r"\p{P}\p{Z}\p{C}";
const NAME_START: &str = r":A-Z_a-z\u{C0}-\u{D6}\u{D8}-\u{F6}\u{F8}-\u{2FF}\u{370}-\u{37D}\u{37F}-\u{1FFF}\u{200C}\u{200D}\u{2070}-\u{218F}\u{2C00}-\u{2FEF}\u{3001}-\u{D7FF}\u{F900}-\u{FDCF}\u{FDF0}-\u{FFFD}\u{10000}-\u{EFFFF}";
const NAME_MORE: &str = r"\-.0-9\u{B7}\u{300}-\u{36F}\u{203F}\u{2040}";

/// Woher das Muster stammt: Bei XML Schema gilt es für den ganzen Wert, und `^`/`$` sind
/// gewöhnliche Zeichen.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    XPath,
    Schema,
}

/// Übersetzt ein Muster; `flags` wie bei `fn:matches` (`i`, `s`, `m`, `x`).
pub fn compile(pattern: &str, flags: &str, flavor: Flavor) -> Res<Regex> {
    let invalid = |why: &str| XError::new("FORX0002", format!("Ungültiger regulärer Ausdruck \"{pattern}\": {why}"));
    if let Some(bad) = flags.chars().find(|c| !matches!(c, 'i' | 's' | 'm' | 'x')) {
        return Err(XError::new("FORX0001", format!("Unbekannter Schalter \"{bad}\" für reguläre Ausdrücke")));
    }
    let source: String = if flags.contains('x') {
        pattern.chars().filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\r')).collect()
    } else {
        pattern.into()
    };
    let dot = if flags.contains('s') { r"[\s\S]" } else { r"[^\n\r]" };
    let mut translator = Translator { chars: source.chars().collect(), pos: 0, out: String::new(), flavor, dot };
    translator.all().map_err(|why| invalid(&why))?;
    let translated = match flavor {
        Flavor::XPath => translator.out,
        Flavor::Schema => format!("^(?:{})$", translator.out),
    };
    regex::RegexBuilder::new(&translated)
        .case_insensitive(flags.contains('i'))
        .multi_line(flags.contains('m'))
        .build()
        .map_err(|e| invalid(&e.to_string()))
}

struct Translator {
    chars: Vec<char>,
    pos: usize,
    out: String,
    flavor: Flavor,
    /// Was `.` bedeutet.
    dot: &'static str,
}

type Part<T> = Result<T, String>;

impl Translator {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Part<char> {
        let c = self.peek().ok_or("unerwartetes Ende")?;
        self.pos += 1;
        Ok(c)
    }

    fn all(&mut self) -> Part<()> {
        while let Some(c) = self.peek() {
            self.pos += 1;
            match c {
                '[' => {
                    let class = self.class()?;
                    self.out.push_str(&class);
                }
                '\\' => {
                    let escape = self.escape(false)?;
                    self.out.push_str(&escape);
                }
                '.' => self.out.push_str(self.dot),
                '^' | '$' if self.flavor == Flavor::Schema => {
                    self.out.push('\\');
                    self.out.push(c);
                }
                ']' | '}' => {
                    // Eine schließende Klammer ohne öffnende; `{n,m}` liest der Zweig unten.
                    return Err(format!("\"{c}\" ohne öffnende Klammer"));
                }
                '{' => {
                    let len = self.chars[self.pos..].iter().position(|&c| c == '}').ok_or("\"{\" ohne \"}\"")?;
                    let inner: String = self.chars[self.pos..self.pos + len].iter().collect();
                    if inner.is_empty() || !inner.chars().all(|c| c.is_ascii_digit() || c == ',') {
                        return Err(format!("ungültige Wiederholung {{{inner}}}"));
                    }
                    self.out.push_str(&format!("{{{inner}}}"));
                    self.pos += len + 1;
                }
                '(' if self.peek() == Some('?') && self.chars.get(self.pos + 1) != Some(&':') => {
                    return Err("\"(?\" wird nicht unterstützt".into());
                }
                _ => self.out.push(c),
            }
        }
        Ok(())
    }

    /// Zeichenfolge nach `\`; `in_class` liefert den Inhalt ohne eckige Klammern.
    fn escape(&mut self, in_class: bool) -> Part<String> {
        let c = self.next()?;
        let wrap = |inner: &str, negated: bool| match (in_class, negated) {
            (true, false) => inner.to_string(),
            (true, true) => format!("[^{inner}]"),
            (false, false) => format!("[{inner}]"),
            (false, true) => format!("[^{inner}]"),
        };
        Ok(match c {
            's' => wrap(SPACE, false),
            'S' => wrap(SPACE, true),
            'd' => r"\p{Nd}".into(),
            'D' => r"\P{Nd}".into(),
            'w' => wrap(NOT_WORD, true),
            'W' => wrap(NOT_WORD, false),
            'i' => wrap(NAME_START, false),
            'I' => wrap(NAME_START, true),
            'c' => wrap(&format!("{NAME_START}{NAME_MORE}"), false),
            'C' => wrap(&format!("{NAME_START}{NAME_MORE}"), true),
            'n' => r"\n".into(),
            'r' => r"\r".into(),
            't' => r"\t".into(),
            'p' | 'P' => {
                if self.next()? != '{' {
                    return Err(format!("nach \\{c} fehlt \"{{\""));
                }
                let mut name = String::new();
                loop {
                    match self.next()? {
                        '}' => break,
                        x => name.push(x),
                    }
                }
                if name.starts_with("Is") {
                    return Err(format!("Unicode-Block \"{name}\" wird nicht unterstützt"));
                }
                format!("\\{c}{{{name}}}")
            }
            '\\' | '|' | '.' | '-' | '^' | '?' | '*' | '+' | '{' | '}' | '(' | ')' | '[' | ']' | '$' => {
                format!("\\{c}")
            }
            _ => return Err(format!("unbekannte Zeichenfolge \"\\{c}\"")),
        })
    }

    /// Zeichenklasse hinter der öffnenden Klammer.
    fn class(&mut self) -> Part<String> {
        let mut out = String::from("[");
        if self.peek() == Some('^') {
            self.pos += 1;
            out.push('^');
        }
        let mut subtract = String::new();
        let mut first = true;
        loop {
            let c = self.next()?;
            match c {
                ']' if !first => break,
                ']' => return Err("leere Zeichenklasse".into()),
                '[' => return Err("\"[\" in einer Zeichenklasse".into()),
                '-' if self.peek() == Some('[') => {
                    self.pos += 1;
                    subtract = self.class()?;
                    if self.next()? != ']' {
                        return Err("nach der Differenz fehlt \"]\"".into());
                    }
                    break;
                }
                '\\' => {
                    let escape = self.escape(true)?;
                    out.push_str(&escape);
                    self.range(&mut out)?;
                }
                _ => {
                    literal(c, &mut out);
                    self.range(&mut out)?;
                }
            }
            first = false;
        }
        if !subtract.is_empty() {
            // Die Verneinung gilt vor der Differenz: [^a-z-[x]] = (alles außer a–z) ohne x.
            return Ok(format!("[{out}]--{subtract}]"));
        }
        out.push(']');
        Ok(out)
    }

    /// Bereichsende nach einem Zeichen, z. B. `-z`.
    fn range(&mut self, out: &mut String) -> Part<()> {
        if self.peek() != Some('-') {
            return Ok(());
        }
        match self.chars.get(self.pos + 1) {
            // `-` am Ende oder vor einer Differenz ist kein Bereich.
            None | Some(']' | '[') => Ok(()),
            Some(_) => {
                self.pos += 1;
                out.push('-');
                match self.next()? {
                    '\\' => {
                        let end = self.escape(true)?;
                        out.push_str(&end);
                    }
                    end => literal(end, out),
                }
                Ok(())
            }
        }
    }
}

fn literal(c: char, out: &mut String) {
    if matches!(c, '-' | '&' | '~' | '^' | '#' | '$' | '.' | '|' | '(' | ')' | '{' | '}' | '*' | '+' | '?') {
        out.push('\\');
    }
    out.push(c);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pattern: &str, text: &str) -> bool {
        compile(pattern, "", Flavor::XPath).unwrap().is_match(text)
    }

    #[test]
    fn muster_aus_den_regeldateien() {
        let skonto = r"(^|\r?\n)#(SKONTO)#TAGE=([0-9]+#PROZENT=[0-9]+\.[0-9]{2})(#BASISBETRAG=-?[0-9]+\.[0-9]{2})?#$";
        assert!(m(skonto, "#SKONTO#TAGE=14#PROZENT=2.25#"));
        assert!(m(skonto, "Text\n#SKONTO#TAGE=14#PROZENT=2.25#BASISBETRAG=-1.00#"));
        assert!(!m(skonto, "#SKONTO#TAGE=14#PROZENT=2.25"));
        assert!(m(r"^[^@\s]+@([^@.\s]+\.)+[^@.\s]+$", "a.b@example.org"));
        assert!(!m(r"^[^@\s]+@([^@.\s]+\.)+[^@.\s]+$", "a.b@example"));
        assert!(m(r"^([a-zA-Z])([a-zA-Z0-9+.-])+:.*", "urn:x"));
        assert!(m(r"([ \n\r\t\s])", "a\u{a0}b c"));
        assert!(!m(r"^\s$", "\u{a0}"));
        assert!(m(r"^[-]?\d{1,19}(\.\d{1,2})?$", "-12.50"));
    }

    #[test]
    fn klassen() {
        assert!(m("^[a-z-[aeiou]]+$", "xyz"));
        assert!(!m("^[a-z-[aeiou]]+$", "xaz"));
        assert!(m(r"^[\w]+$", "Ärger1"));
        assert!(!m(r"^\w$", "-"));
        assert!(m(r"^[\S]$", "x"));
        assert!(m(r"^\p{Lu}\P{Lu}$", "Aa"));
        assert!(m("^[$&~^]+$", "&~$^"));
        assert!(m(r"^\i\c*$", "a-b.c"));
    }

    #[test]
    fn schema_gilt_fuer_den_ganzen_wert() {
        let r = compile("[A-Z]{3}|x$", "", Flavor::Schema).unwrap();
        assert!(r.is_match("EUR") && r.is_match("x$") && !r.is_match("EURO") && !r.is_match("x"));
    }

    #[test]
    fn unbekanntes_ist_ein_fehler() {
        for bad in ["(?=x)", r"(a)\1", r"\y", "[a", "[]", "a{x}", r"\p{IsBasicLatin}", "a]"] {
            assert!(compile(bad, "", Flavor::XPath).is_err(), "{bad}");
        }
        assert!(compile("a", "q", Flavor::XPath).is_err());
        assert!(compile("A B", "ix", Flavor::XPath).unwrap().is_match("ab"));
    }
}
