//! Bedingungen in den Prüfprofilen. Sie sind in JavaScript geschrieben, nutzen aber nur einen kleinen
//! Teil davon. Alles andere ist ein Fehler beim Laden.

use crate::{Load, LoadError, bad};
use regex::{Regex, RegexBuilder};
use std::borrow::Cow;

#[derive(Clone, Debug, PartialEq)]
pub enum Value<'a> {
    Null,
    Bool(bool),
    Number(f64),
    Text(Cow<'a, str>),
    List(Vec<String>),
}

/// Liefert den Wert zu einem Namen.
pub type Lookup<'l, 'v> = &'l dyn Fn(&str) -> Value<'v>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operator {
    Or,
    And,
    BitAnd,
    Equal,
    Unequal,
    LessEqual,
    GreaterEqual,
    Less,
    Greater,
    ShiftRight,
    Add,
    Subtract,
    Remainder,
}

/// Zeichen je Rangstufe, die schwächste Bindung zuerst. Beginnt ein Zeichen wie ein anderes, steht das
/// längere vorn.
const LEVELS: [&[(&str, Operator)]; 8] = [
    &[("||", Operator::Or)],
    &[("&&", Operator::And)],
    &[("&", Operator::BitAnd)],
    &[("==", Operator::Equal), ("!=", Operator::Unequal)],
    &[("<=", Operator::LessEqual), (">=", Operator::GreaterEqual), ("<", Operator::Less), (">", Operator::Greater)],
    &[(">>", Operator::ShiftRight)],
    &[("+", Operator::Add), ("-", Operator::Subtract)],
    &[("%", Operator::Remainder)],
];

#[derive(Debug)]
pub enum Expr {
    Constant(Value<'static>),
    /// Eigenschaft des Objekts, Variable oder Element einer Liste.
    Name(String),
    Not(Box<Expr>),
    Negative(Box<Expr>),
    Binary(Operator, Box<[Expr; 2]>),
    /// `a ? b : c`
    Choice(Box<[Expr; 3]>),
    Length(Box<Expr>),
    ToText(Box<Expr>),
    Absolute(Box<Expr>),
    /// `/muster/.test(text)`
    Matches(Regex, Box<Expr>),
    /// `text.search(/muster/)`
    Search(Box<Expr>, Regex),
    IndexOf(Box<[Expr; 2]>),
    Split(Box<[Expr; 2]>),
    /// `liste.filter(name => bedingung)`
    Filter(Box<Expr>, String, Box<Expr>),
}

impl Expr {
    pub fn parse(text: &str) -> Load<Expr> {
        let mut parser = Parser { rest: text };
        let expr = parser.choice().and_then(|expr| if parser.at_end() { Ok(expr) } else { parser.unknown() });
        expr.map_err(|LoadError(e)| LoadError(format!("{e} im Ausdruck \"{text}\"")))
    }

    /// Namen, deren Wert der Ausdruck von außen braucht.
    pub fn names(&self) -> Vec<&str> {
        match self {
            Expr::Constant(_) => Vec::new(),
            Expr::Name(name) => vec![name],
            Expr::Not(a) | Expr::Negative(a) | Expr::Length(a) | Expr::ToText(a) | Expr::Absolute(a) => a.names(),
            Expr::Matches(_, a) | Expr::Search(a, _) => a.names(),
            Expr::Binary(_, parts) | Expr::IndexOf(parts) | Expr::Split(parts) => {
                parts.iter().flat_map(Expr::names).collect()
            }
            Expr::Choice(parts) => parts.iter().flat_map(Expr::names).collect(),
            Expr::Filter(list, element, condition) => {
                let mut names = condition.names();
                names.retain(|name| name != element);
                names.extend(list.names());
                names
            }
        }
    }

    pub fn eval<'v>(&'v self, get: Lookup<'_, 'v>) -> Load<Value<'v>> {
        Ok(match self {
            Expr::Constant(value) => value.clone(),
            Expr::Name(name) => get(name),
            Expr::Not(a) => Value::Bool(!a.eval(get)?.holds()),
            Expr::Negative(a) => Value::Number(-a.eval(get)?.number()),
            Expr::Absolute(a) => Value::Number(a.eval(get)?.number().abs()),
            Expr::ToText(a) => Value::Text(a.eval(get)?.to_string().into()),
            Expr::Binary(operator, parts) => {
                let [left, right] = &**parts;
                let left = left.eval(get)?;
                match operator {
                    Operator::Or if left.holds() => left,
                    Operator::And if !left.holds() => left,
                    _ => operator.apply(&left, right.eval(get)?)?,
                }
            }
            Expr::Choice(parts) => {
                let [condition, yes, no] = &**parts;
                if condition.eval(get)?.holds() { yes.eval(get)? } else { no.eval(get)? }
            }
            Expr::Length(a) => Value::Number(match a.eval(get)? {
                Value::Text(text) => text.encode_utf16().count() as f64,
                Value::List(items) => items.len() as f64,
                other => return other.unsuitable("length"),
            }),
            Expr::Matches(pattern, a) => Value::Bool(pattern.is_match(&a.eval(get)?.to_string())),
            Expr::Search(a, pattern) => {
                let text = a.eval(get)?.to_string();
                Value::Number(pattern.find(&text).map_or(-1.0, |found| found.start() as f64))
            }
            Expr::IndexOf(parts) => {
                let (text, part) = (parts[0].eval(get)?.to_string(), parts[1].eval(get)?.to_string());
                Value::Number(text.find(&part).map_or(-1.0, |at| at as f64))
            }
            Expr::Split(parts) => {
                let (text, by) = (parts[0].eval(get)?.to_string(), parts[1].eval(get)?.to_string());
                Value::List(text.split(&by).map(String::from).collect())
            }
            Expr::Filter(list, element, condition) => {
                let Value::List(items) = list.eval(get)? else { return Value::Null.unsuitable("filter") };
                let mut kept = Vec::new();
                for item in items {
                    let inner = |name: &str| if name == element { Value::Text(item.clone().into()) } else { get(name) };
                    if condition.eval(&inner)?.holds() {
                        kept.push(item);
                    }
                }
                Value::List(kept)
            }
        })
    }
}

impl Operator {
    fn apply<'v>(self, left: &Value, right: Value<'v>) -> Load<Value<'v>> {
        let (a, b) = (left.number(), right.number());
        Ok(match self {
            Operator::Or | Operator::And => return Ok(right),
            Operator::Equal => Value::Bool(left.equals(&right)),
            Operator::Unequal => Value::Bool(!left.equals(&right)),
            Operator::Less => Value::Bool(a < b),
            Operator::LessEqual => Value::Bool(a <= b),
            Operator::Greater => Value::Bool(a > b),
            Operator::GreaterEqual => Value::Bool(a >= b),
            Operator::BitAnd => Value::Number((a as i64 as i32 & b as i64 as i32).into()),
            Operator::ShiftRight => Value::Number((a as i64 as i32 >> (b as i64 & 31)).into()),
            Operator::Subtract => Value::Number(a - b),
            Operator::Remainder => Value::Number(a % b),
            Operator::Add => match (left, &right) {
                (Value::Text(_) | Value::List(_), _) | (_, Value::Text(_) | Value::List(_)) => {
                    return left.unsuitable("+");
                }
                _ => Value::Number(a + b),
            },
        })
    }
}

impl Value<'_> {
    pub fn into_owned(self) -> Value<'static> {
        match self {
            Value::Null => Value::Null,
            Value::Bool(value) => Value::Bool(value),
            Value::Number(number) => Value::Number(number),
            Value::Text(text) => Value::Text(text.into_owned().into()),
            Value::List(items) => Value::List(items),
        }
    }

    /// Gilt der Wert als wahr?
    pub fn holds(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(value) => *value,
            Value::Number(number) => *number != 0.0 && !number.is_nan(),
            Value::Text(text) => !text.is_empty(),
            Value::List(_) => true,
        }
    }

    fn number(&self) -> f64 {
        match self {
            Value::Null => 0.0,
            Value::Bool(value) => f64::from(u8::from(*value)),
            Value::Number(number) => *number,
            Value::Text(text) if text.trim().is_empty() => 0.0,
            Value::Text(text) => text.trim().parse().unwrap_or(f64::NAN),
            Value::List(_) => f64::NAN,
        }
    }

    fn equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Null, _) | (_, Value::Null) => self == other,
            (Value::Text(a), Value::Text(b)) => a == b,
            _ => self.number() == other.number(),
        }
    }

    fn unsuitable<T>(&self, what: &str) -> Load<T> {
        bad(format!("Der Wert {self} passt im Prüfprofil nicht zu \"{what}\""))
    }
}

impl std::fmt::Display for Value<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Null => f.write_str("null"),
            Value::Bool(value) => write!(f, "{value}"),
            Value::Number(number) => write!(f, "{number}"),
            Value::Text(text) => f.write_str(text),
            Value::List(items) => f.write_str(&items.join(",")),
        }
    }
}

impl From<bool> for Value<'_> {
    fn from(value: bool) -> Self {
        Value::Bool(value)
    }
}

impl From<f64> for Value<'_> {
    fn from(value: f64) -> Self {
        Value::Number(value)
    }
}

impl From<i64> for Value<'_> {
    fn from(value: i64) -> Self {
        Value::Number(value as f64)
    }
}

impl From<usize> for Value<'_> {
    fn from(value: usize) -> Self {
        Value::Number(value as f64)
    }
}

impl<'a> From<&'a str> for Value<'a> {
    fn from(value: &'a str) -> Self {
        Value::Text(value.into())
    }
}

impl From<String> for Value<'_> {
    fn from(value: String) -> Self {
        Value::Text(value.into())
    }
}

impl<'a, T: Into<Value<'a>>> From<Option<T>> for Value<'a> {
    fn from(value: Option<T>) -> Self {
        value.map_or(Value::Null, T::into)
    }
}

struct Parser<'s> {
    rest: &'s str,
}

impl<'s> Parser<'s> {
    fn choice(&mut self) -> Load<Expr> {
        let condition = self.level(0)?;
        if !self.eat("?") {
            return Ok(condition);
        }
        let yes = self.choice()?;
        self.expect(":")?;
        Ok(Expr::Choice(Box::new([condition, yes, self.choice()?])))
    }

    fn level(&mut self, level: usize) -> Load<Expr> {
        let Some(operators) = LEVELS.get(level) else { return self.unary() };
        let mut left = self.level(level + 1)?;
        while let Some(operator) = self.operator(operators) {
            left = Expr::Binary(operator, Box::new([left, self.level(level + 1)?]));
        }
        Ok(left)
    }

    fn operator(&mut self, operators: &[(&str, Operator)]) -> Option<Operator> {
        self.skip_space();
        let (sign, operator) = operators.iter().find(|(sign, _)| self.rest.starts_with(sign))?;
        if *operator == Operator::BitAnd && self.rest.starts_with("&&") {
            return None;
        }
        self.rest = &self.rest[sign.len()..];
        Some(*operator)
    }

    fn unary(&mut self) -> Load<Expr> {
        if self.eat("!") {
            return Ok(Expr::Not(self.unary()?.into()));
        }
        if self.eat("-") {
            return Ok(Expr::Negative(self.unary()?.into()));
        }
        let mut expr = self.primary()?;
        while self.eat(".") {
            let object = Box::new(expr);
            expr = match self.word() {
                // Texte haben `length()` (Java), Listen `length` (JavaScript).
                "length" => {
                    if self.eat("(") {
                        self.expect(")")?;
                    }
                    Expr::Length(object)
                }
                "toString" => {
                    self.expect("(")?;
                    self.expect(")")?;
                    Expr::ToText(object)
                }
                "search" => {
                    self.expect("(")?;
                    let pattern = self.pattern()?;
                    self.expect(")")?;
                    Expr::Search(object, pattern)
                }
                "indexOf" => Expr::IndexOf(Box::new([*object, self.argument()?])),
                "split" => Expr::Split(Box::new([*object, self.argument()?])),
                "filter" => {
                    self.expect("(")?;
                    self.skip_space();
                    let element = self.word().to_string();
                    self.expect("=>")?;
                    let condition = self.choice()?;
                    self.expect(")")?;
                    Expr::Filter(object, element, condition.into())
                }
                other => return bad(format!("Unbekannte Funktion \"{other}\"")),
            };
        }
        Ok(expr)
    }

    /// Argument in Klammern.
    fn argument(&mut self) -> Load<Expr> {
        self.expect("(")?;
        let argument = self.choice()?;
        self.expect(")")?;
        Ok(argument)
    }

    fn primary(&mut self) -> Load<Expr> {
        self.skip_space();
        let constant = |value| Ok(Expr::Constant(value));
        match self.rest.chars().next() {
            Some('(') => self.argument(),
            Some(quote @ ('"' | '\'')) => constant(self.string(quote)?.into()),
            Some('/') => {
                let pattern = self.pattern()?;
                self.expect(".")?;
                self.expect("test")?;
                Ok(Expr::Matches(pattern, self.argument()?.into()))
            }
            Some('0'..='9') => constant(self.number()?.into()),
            Some(c) if c.is_alphabetic() => match self.word() {
                "true" => constant(true.into()),
                "false" => constant(false.into()),
                "null" => constant(Value::Null),
                "Math" => {
                    self.expect(".")?;
                    self.expect("abs")?;
                    Ok(Expr::Absolute(self.argument()?.into()))
                }
                name => Ok(Expr::Name(name.into())),
            },
            _ => self.unknown(),
        }
    }

    fn number(&mut self) -> Load<f64> {
        let bytes = self.rest.as_bytes();
        let belongs = |i: usize| match bytes[i] {
            b'0'..=b'9' | b'.' | b'e' => true,
            b'+' | b'-' => bytes[i - 1] == b'e',
            _ => false,
        };
        let length = (0..bytes.len()).find(|&i| !belongs(i)).unwrap_or(bytes.len());
        let number = self.rest[..length].parse();
        self.rest = &self.rest[length..];
        number.or_else(|_| self.unknown())
    }

    fn string(&mut self, quote: char) -> Load<String> {
        let mut text = String::new();
        let mut chars = self.rest[1..].chars();
        loop {
            match chars.next() {
                Some(c) if c == quote => break,
                Some('\\') => match chars.next() {
                    Some('u') => {
                        let code = chars.as_str().get(..4).and_then(|d| u32::from_str_radix(d, 16).ok());
                        let Some(c) = code.and_then(char::from_u32) else { return self.unknown() };
                        text.push(c);
                        chars.nth(3);
                    }
                    Some(c @ ('\\' | '\'' | '"')) => text.push(c),
                    _ => return self.unknown(),
                },
                Some(c) => text.push(c),
                None => return self.unknown(),
            }
        }
        self.rest = chars.as_str();
        Ok(text)
    }

    /// Muster zwischen Schrägstrichen.
    fn pattern(&mut self) -> Load<Regex> {
        self.expect("/")?;
        let (mut escaped, mut in_class) = (false, false);
        let end = self.rest.find(|c| {
            let last = c == '/' && !escaped && !in_class;
            match c {
                '[' if !escaped => in_class = true,
                ']' if !escaped => in_class = false,
                _ => {}
            }
            escaped = c == '\\' && !escaped;
            last
        });
        let Some(end) = end else { return self.unknown() };
        // `\w` meint in JavaScript nur ASCII-Zeichen.
        let pattern = RegexBuilder::new(&self.rest[..end]).unicode(false).build();
        self.rest = &self.rest[end + 1..];
        pattern.map_err(|e| LoadError(format!("Unbekanntes Muster: {e}")))
    }

    fn word(&mut self) -> &'s str {
        let length = self.rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(length);
        self.rest = rest;
        word
    }

    fn skip_space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn at_end(&self) -> bool {
        self.rest.trim().is_empty()
    }

    fn eat(&mut self, sign: &str) -> bool {
        self.skip_space();
        let rest = self.rest.strip_prefix(sign);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn expect(&mut self, sign: &str) -> Load<()> {
        if self.eat(sign) { Ok(()) } else { bad(format!("Statt \"{sign}\" steht \"{}\"", self.rest)) }
    }

    fn unknown<T>(&self) -> Load<T> {
        bad(format!("Unbekannt ist \"{}\"", self.rest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(text: &str) -> String {
        let expr = Expr::parse(text).unwrap();
        let value = |name: &str| match name {
            "F" => Value::Number(28.0),
            "AP" => "N&D&R".into(),
            "name" => "ABCDEF+Arial".into(),
            "nichts" => Value::Null,
            other => panic!("{other}"),
        };
        expr.eval(&value).unwrap().to_string()
    }

    #[test]
    fn rechnet_wie_javascript() {
        for (text, want) in [
            ("1 + 2 - 4", "-1"),
            ("F % 5 + 1", "4"),
            ("F == null || ((F & 1) == 0 && (F & 4) == 4)", "true"),
            ("(F & 4) >> 2", "1"),
            ("nichts == null", "true"),
            ("nichts != false", "true"),
            ("nichts < 5.0", "true"),
            ("-1.175e-38 < 0 && 3.403e+38 > 0", "true"),
            ("Math.abs(2 - 5) >= 3 ? 'ja' : \"nein\"", "ja"),
            ("F != 28 ? 1 : F == 0 ? 2 : 3", "3"),
            ("!(F == 28) || AP == 'N'", "false"),
            ("name.search(/[A-Z]{6}\\+/) != 0", "false"),
            ("'xABCDEF+'.search(/[A-Z]{6}\\+/)", "1"),
            ("/^[-\\w+\\.]+\\/[-\\w+\\.]+$/.test('text/xml')", "true"),
            ("/^[-\\w+\\.]+\\/[-\\w+\\.]+$/.test('täxt/xml')", "false"),
            ("AP.split('&').filter(elem => elem != 'N').toString()", "D,R"),
            ("AP.split('&').filter(elem => elem == 'X' || elem == 'Y').length == 0", "true"),
            ("name.length() <= 12", "true"),
            ("'a\\u0000b'.indexOf('\\u0000') == 1", "true"),
            ("\"\\uFEFF\".indexOf('x')", "-1"),
        ] {
            assert_eq!(eval(text), want, "{text}");
        }
    }

    #[test]
    fn nennt_die_noetigen_namen() {
        let names = |text| Expr::parse(text).unwrap().names().join(" ");
        assert_eq!(names("a == null || (b & 1) == 0 && c.length() > d"), "a b c d");
        assert_eq!(names("entries.split('&').filter(elem => elem != other).length"), "other entries");
    }

    #[test]
    fn unbekanntes_ist_ein_fehler() {
        for text in ["", "a ==", "a === b", "a * 2", "a.trim()", "Math.max(a)", "'offen", "a b", "/[/.test(a)", "a = 1"]
        {
            assert!(Expr::parse(text).is_err(), "{text}");
        }
        assert!(Expr::parse("nichts.length()").unwrap().eval(&|_| Value::Null).is_err());
    }
}
