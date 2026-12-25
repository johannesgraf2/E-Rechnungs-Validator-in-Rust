//! Werte zur Laufzeit: Knoten, atomare Werte und Folgen davon.

use super::ast::Atomic;
use crate::LoadError;
use crate::decimal::Decimal;
use std::borrow::Cow;
use std::cmp::Ordering;

/// Fehler bei der Auswertung mit dem Kennzeichen aus der XPath-Spezifikation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XError {
    pub code: &'static str,
    pub message: String,
}

impl XError {
    /// Kennzeichen für: Zu dieser Rechnung gibt es kein Ergebnis. Anders als bei allen übrigen Fehlern wäre
    /// der XSLT-Prozessor hier zu einem gekommen.
    pub const REFUSED: &'static str = "kein Ergebnis";

    pub fn new(code: &'static str, message: impl Into<String>) -> XError {
        XError { code, message: message.into() }
    }
}

impl From<LoadError> for XError {
    fn from(e: LoadError) -> XError {
        XError::new(XError::REFUSED, e.0)
    }
}

impl std::fmt::Display for XError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for XError {}

pub type Res<T> = Result<T, XError>;

/// Knoten: Nummer des Dokuments und des Knotens darin. Die Ordnung ist die Dokumentreihenfolge.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Node {
    pub doc: u32,
    pub id: u32,
}

/// `xs:date`; verglichen wird der Zeitpunkt des Tagesbeginns in UTC. Wie bei Saxon gibt es das Jahr
/// 0000 (XML Schema 1.1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Date {
    pub year: i64,
    pub month: u8,
    pub day: u8,
    /// Zeitzone in Minuten.
    pub zone: Option<i32>,
}

impl Date {
    /// Liest `2026-01-31`, `2026-01-31Z` oder `2026-01-31+01:00`.
    pub fn parse(text: &str) -> Option<Date> {
        let (negative, rest) = match text.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, text),
        };
        let year_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        if year_len < 4 || (year_len > 4 && rest.starts_with('0')) || !rest.is_ascii() {
            return None;
        }
        let year: i64 = rest[..year_len].parse().ok()?;
        let rest = &rest.as_bytes()[year_len..];
        if rest.len() < 6 || rest[0] != b'-' || rest[3] != b'-' {
            return None;
        }
        let two = |b: &[u8]| {
            (b.len() == 2 && b.iter().all(u8::is_ascii_digit))
                .then(|| i32::from(b[0] - b'0') * 10 + i32::from(b[1] - b'0'))
        };
        let (month, day) = (two(&rest[1..3])?, two(&rest[4..6])?);
        let zone = match &rest[6..] {
            [] => None,
            [b'Z'] => Some(0),
            [sign @ (b'+' | b'-'), hm @ ..] if hm.len() == 5 && hm[2] == b':' => {
                let (h, m) = (two(&hm[..2])?, two(&hm[3..])?);
                // Erlaubt sind nur 14 Stunden. Saxon prüft Stunden und Minuten aber einzeln und nimmt auch +14:59.
                if h > 14 || m > 59 {
                    return None;
                }
                Some(if *sign == b'-' { -(h * 60 + m) } else { h * 60 + m })
            }
            _ => return None,
        };
        let year = if negative { -year } else { year };
        if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
            return None;
        }
        Some(Date { year, month: month as u8, day: day as u8, zone })
    }

    /// Minuten seit einem festen Tag; ohne Zeitzone gilt UTC.
    fn minutes(&self) -> i64 {
        // Tage nach dem bürgerlichen Kalender (Algorithmus von Howard Hinnant).
        let y = if self.month <= 2 { self.year - 1 } else { self.year };
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let mp = (i64::from(self.month) + 9) % 12;
        let doy = (153 * mp + 2) / 5 + i64::from(self.day) - 1;
        let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy;
        days * 1440 - i64::from(self.zone.unwrap_or(0))
    }
}

fn days_in_month(year: i64, month: i32) -> i32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

impl std::fmt::Display for Date {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sign = if self.year < 0 { "-" } else { "" };
        write!(f, "{sign}{:04}-{:02}-{:02}", self.year.abs(), self.month, self.day)?;
        match self.zone {
            None => Ok(()),
            Some(0) => f.write_str("Z"),
            Some(z) => write!(f, "{}{:02}:{:02}", if z < 0 { '-' } else { '+' }, z.abs() / 60, z.abs() % 60),
        }
    }
}

/// Ein Eintrag einer Folge. `'a` reicht über Dokumente und Regeldatei: Texte daraus werden
/// nicht kopiert.
#[derive(Clone, Debug)]
pub enum Item<'a> {
    Node(Node),
    Str(Cow<'a, str>),
    /// `xs:untypedAtomic`: Inhalt eines Knotens ohne Typ.
    Untyped(Cow<'a, str>),
    Uri(Cow<'a, str>),
    Bool(bool),
    Int(Decimal),
    Dec(Decimal),
    Dbl(f64),
    Date(Date),
}

/// Folge von Einträgen.
#[derive(Clone, Debug, Default)]
pub enum Value<'a> {
    #[default]
    Empty,
    One(Item<'a>),
    /// Nur Knoten; häufigster Fall und deshalb kompakt.
    Nodes(Vec<Node>),
    Many(Vec<Item<'a>>),
}

impl<'a> Value<'a> {
    pub fn bool(b: bool) -> Value<'a> {
        Value::One(Item::Bool(b))
    }

    pub fn int(i: usize) -> Value<'a> {
        Value::One(Item::Int(Decimal::from_int(i as i64)))
    }

    pub fn str(s: impl Into<Cow<'a, str>>) -> Value<'a> {
        Value::One(Item::Str(s.into()))
    }

    pub fn from_items(mut items: Vec<Item<'a>>) -> Value<'a> {
        match items.len() {
            0 => Value::Empty,
            1 => Value::One(items.remove(0)),
            _ => Value::Many(items),
        }
    }

    pub fn from_nodes(nodes: Vec<Node>) -> Value<'a> {
        match nodes.as_slice() {
            [] => Value::Empty,
            [n] => Value::One(Item::Node(*n)),
            _ => Value::Nodes(nodes),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Value::Empty => 0,
            Value::One(_) => 1,
            Value::Nodes(n) => n.len(),
            Value::Many(m) => m.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Aufwand für eine Kopie, gezählt wie in [`Env`](super::eval::Env).
    pub fn weight(&self) -> usize {
        match self {
            Value::Empty => 0,
            Value::One(i) => i.text_len() / 64,
            Value::Nodes(n) => n.len() / 16,
            Value::Many(m) => m.iter().map(|i| 1 + i.text_len() / 64).sum(),
        }
    }

    pub fn iter(&self) -> ValueIter<'_, 'a> {
        ValueIter { value: self, next: 0 }
    }

    pub fn into_items(self) -> Vec<Item<'a>> {
        match self {
            Value::Many(m) => m,
            other => {
                let mut out = Vec::with_capacity(other.len());
                other.append_to(&mut out);
                out
            }
        }
    }

    pub fn append_to(self, out: &mut Vec<Item<'a>>) {
        match self {
            Value::Empty => {}
            Value::One(i) => out.push(i),
            Value::Nodes(n) => out.extend(n.into_iter().map(Item::Node)),
            Value::Many(m) => out.extend(m),
        }
    }

    pub fn get(&self, index: usize) -> Option<Item<'a>> {
        match self {
            Value::Empty => None,
            Value::One(i) => (index == 0).then(|| i.clone()),
            Value::Nodes(n) => n.get(index).map(|&n| Item::Node(n)),
            Value::Many(m) => m.get(index).cloned(),
        }
    }

    /// Alle Einträge als Knoten; Fehler bei anderen Werten.
    pub fn into_nodes(self, what: &str) -> Res<Vec<Node>> {
        match self {
            Value::Empty => Ok(Vec::new()),
            Value::Nodes(n) => Ok(n),
            other => other
                .into_items()
                .into_iter()
                .map(|i| match i {
                    Item::Node(n) => Ok(n),
                    _ => Err(XError::new("XPTY0019", format!("{what}: Es werden Knoten erwartet."))),
                })
                .collect(),
        }
    }
}

pub struct ValueIter<'v, 'a> {
    value: &'v Value<'a>,
    next: usize,
}

impl<'a> Iterator for ValueIter<'_, 'a> {
    type Item = Item<'a>;
    fn next(&mut self) -> Option<Item<'a>> {
        let item = self.value.get(self.next)?;
        self.next += 1;
        Some(item)
    }
}

/// Leerraum am Rand entfernen, wie es alle Umwandlungen aus Text tun.
pub fn trim_xml(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
}

/// `xs:double` aus Text; anders als Rust ohne „inf“, „nan“ und Hexadezimalzahlen.
pub fn parse_double(text: &str) -> Option<f64> {
    let text = trim_xml(text);
    match text {
        "INF" => return Some(f64::INFINITY),
        "-INF" => return Some(f64::NEG_INFINITY),
        "NaN" => return Some(f64::NAN),
        _ => {}
    }
    let digits = text.bytes().any(|b| b.is_ascii_digit());
    let allowed = text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'));
    if digits && allowed { text.parse().ok() } else { None }
}

pub fn parse_bool(text: &str) -> Option<bool> {
    match trim_xml(text) {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// `xs:double` als Text nach den XPath-Regeln: `12`, `0.5`, `1.0E7`, `NaN`, `INF`.
pub fn format_double(value: f64) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "INF" } else { "-INF" }.into();
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let abs = value.abs();
    if (1e-6..1e6).contains(&abs) {
        return format!("{value}");
    }
    let text = format!("{value:E}");
    match text.split_once('E') {
        Some((m, e)) if !m.contains('.') => format!("{m}.0E{e}"),
        _ => text,
    }
}

fn cannot(what: &str, text: &str, to: &str) -> XError {
    XError::new("FORG0001", format!("Cannot convert {what} \"{text}\" to {to}"))
}

impl<'a> Item<'a> {
    pub fn is_numeric(&self) -> bool {
        matches!(self, Item::Int(_) | Item::Dec(_) | Item::Dbl(_))
    }

    /// Länge in Bytes, wenn der Wert ein Text ist, sonst 0.
    pub fn text_len(&self) -> usize {
        match self {
            Item::Str(s) | Item::Untyped(s) | Item::Uri(s) => s.len(),
            _ => 0,
        }
    }

    /// Text eines atomaren Werts (`xs:string(…)`); Knoten müssen vorher atomisiert sein.
    pub fn text(&self) -> Cow<'a, str> {
        match self {
            Item::Str(s) | Item::Untyped(s) | Item::Uri(s) => s.clone(),
            Item::Bool(b) => Cow::Borrowed(if *b { "true" } else { "false" }),
            Item::Int(d) | Item::Dec(d) => Cow::Owned(d.to_string()),
            Item::Dbl(d) => Cow::Owned(format_double(*d)),
            Item::Date(d) => Cow::Owned(d.to_string()),
            Item::Node(_) => unreachable!("Knoten werden vor text() atomisiert"),
        }
    }

    /// Wie [`Item::text`], ohne Kopie, wenn der Wert übergeben wird.
    pub fn into_text(self) -> Cow<'a, str> {
        match self {
            Item::Str(s) | Item::Untyped(s) | Item::Uri(s) => s,
            other => other.text(),
        }
    }

    /// `fn:number`: NaN, wenn der Wert keine Zahl ist.
    pub fn number(&self) -> f64 {
        match self {
            Item::Str(s) | Item::Untyped(s) => parse_double(s).unwrap_or(f64::NAN),
            Item::Bool(b) => f64::from(u8::from(*b)),
            Item::Int(d) | Item::Dec(d) => d.to_f64(),
            Item::Dbl(d) => *d,
            _ => f64::NAN,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Item::Node(_) => "node()",
            Item::Str(_) => "xs:string",
            Item::Untyped(_) => "xs:untypedAtomic",
            Item::Uri(_) => "xs:anyURI",
            Item::Bool(_) => "xs:boolean",
            Item::Int(_) => "xs:integer",
            Item::Dec(_) => "xs:decimal",
            Item::Dbl(_) => "xs:double",
            Item::Date(_) => "xs:date",
        }
    }

    /// `cast as`
    pub fn cast(self, to: Atomic) -> Res<Item<'a>> {
        let from = self.type_name();
        let text = match (&self, to) {
            (_, Atomic::Any) => return Ok(self),
            (_, Atomic::String) => return Ok(Item::Str(self.into_text())),
            (_, Atomic::Untyped) => return Ok(Item::Untyped(self.into_text())),
            (Item::Str(s) | Item::Untyped(s) | Item::Uri(s), _) => s,
            (Item::Bool(_), Atomic::Boolean)
            | (Item::Int(_), Atomic::Integer | Atomic::Decimal)
            | (Item::Dec(_), Atomic::Decimal)
            | (Item::Dbl(_), Atomic::Double)
            | (Item::Date(_), Atomic::Date) => return Ok(self),
            (Item::Int(d) | Item::Dec(d), _) => {
                return match to {
                    Atomic::Integer => Ok(Item::Int(d.trunc())),
                    Atomic::Double => Ok(Item::Dbl(d.to_f64())),
                    Atomic::Boolean => Ok(Item::Bool(!d.is_zero())),
                    _ => Err(wrong_cast(from, to)),
                };
            }
            (Item::Dbl(d), Atomic::Boolean) => return Ok(Item::Bool(*d != 0.0 && !d.is_nan())),
            (Item::Dbl(d), Atomic::Decimal | Atomic::Integer) => {
                let exact = Decimal::from_f64(*d)
                    .ok_or_else(|| XError::new("FOCA0002", format!("Cannot convert {} to {to}", format_double(*d))))?;
                return Ok(if to == Atomic::Integer { Item::Int(exact.trunc()) } else { Item::Dec(exact) });
            }
            (Item::Bool(b), Atomic::Integer) => return Ok(Item::Int(Decimal::from_int(i64::from(*b)))),
            (Item::Bool(b), Atomic::Decimal) => return Ok(Item::Dec(Decimal::from_int(i64::from(*b)))),
            (Item::Bool(b), Atomic::Double) => return Ok(Item::Dbl(f64::from(u8::from(*b)))),
            _ => return Err(wrong_cast(from, to)),
        };
        let t = trim_xml(text);
        match to {
            Atomic::Boolean => parse_bool(t).map(Item::Bool).ok_or_else(|| cannot("string", text, "xs:boolean")),
            Atomic::Integer => {
                Decimal::parse_integer(t)?.map(Item::Int).ok_or_else(|| cannot("string", text, "xs:integer"))
            }
            Atomic::Decimal => Decimal::parse(t)?.map(Item::Dec).ok_or_else(|| cannot("string", text, "xs:decimal")),
            Atomic::Double => parse_double(t).map(Item::Dbl).ok_or_else(|| cannot("string", text, "xs:double")),
            Atomic::Date => match Date::parse(t) {
                None => Err(cannot("string", text, "xs:date")),
                // Saxon zählt die Tage mit 32 Bits und verrechnet sich bei Jahren in dieser Größe.
                Some(date) if date.year.abs() > 5_000_000 => {
                    Err(XError::new(XError::REFUSED, format!("Das Jahr im Datum {text} ist zu groß.")))
                }
                Some(date) => Ok(Item::Date(date)),
            },
            Atomic::AnyUri => Ok(Item::Uri(self.into_text())),
            Atomic::Any | Atomic::String | Atomic::Untyped => unreachable!("oben behandelt"),
        }
    }

    pub fn instance_of(&self, t: Atomic) -> bool {
        match t {
            Atomic::Any => !matches!(self, Item::Node(_)),
            Atomic::String => matches!(self, Item::Str(_)),
            Atomic::Untyped => matches!(self, Item::Untyped(_)),
            Atomic::Boolean => matches!(self, Item::Bool(_)),
            Atomic::Integer => matches!(self, Item::Int(_)),
            Atomic::Decimal => matches!(self, Item::Int(_) | Item::Dec(_)),
            Atomic::Double => matches!(self, Item::Dbl(_)),
            Atomic::Date => matches!(self, Item::Date(_)),
            Atomic::AnyUri => matches!(self, Item::Uri(_)),
        }
    }
}

fn wrong_cast(from: &str, to: Atomic) -> XError {
    XError::new("XPTY0004", format!("Cannot convert {from} to {to}"))
}

impl std::fmt::Display for Atomic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Atomic::Any => "xs:anyAtomicType",
            Atomic::String => "xs:string",
            Atomic::Untyped => "xs:untypedAtomic",
            Atomic::Boolean => "xs:boolean",
            Atomic::Integer => "xs:integer",
            Atomic::Decimal => "xs:decimal",
            Atomic::Double => "xs:double",
            Atomic::Date => "xs:date",
            Atomic::AnyUri => "xs:anyURI",
        })
    }
}

/// Ordnung zweier Texte nach Codepunkten (wie die Standard-Kollation von XPath).
fn compare_text(a: &str, b: &str) -> Ordering {
    // UTF-8 erhält die Reihenfolge der Codepunkte.
    a.as_bytes().cmp(b.as_bytes())
}

/// Vergleich zweier atomarer Werte; `None`, wenn NaN beteiligt ist.
pub fn compare(a: &Item<'_>, b: &Item<'_>) -> Res<Option<Ordering>> {
    use Item::{Bool, Date as D, Dbl, Dec, Int, Str, Untyped, Uri};
    Ok(match (a, b) {
        (Str(x) | Untyped(x) | Uri(x), Str(y) | Untyped(y) | Uri(y)) => Some(compare_text(x, y)),
        (Int(x) | Dec(x), Int(y) | Dec(y)) => Some(x.cmp(y)),
        (Dbl(_), Int(_) | Dec(_) | Dbl(_)) | (Int(_) | Dec(_), Dbl(_)) => a.number().partial_cmp(&b.number()),
        (Bool(x), Bool(y)) => Some(x.cmp(y)),
        (D(x), D(y)) => Some(x.minutes().cmp(&y.minutes())),
        _ => {
            return Err(XError::new("XPTY0004", format!("Cannot compare {} to {}", a.type_name(), b.type_name())));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gleitkommazahlen_als_text() {
        for (value, text) in [
            (12.0, "12"),
            (0.5, "0.5"),
            (1e6, "1.0E6"),
            (1234567.5, "1.2345675E6"),
            (999999.99, "999999.99"),
            (1e-7, "1.0E-7"),
            (0.1 + 0.2, "0.30000000000000004"),
            (-0.0, "-0"),
            (f64::NAN, "NaN"),
            (f64::NEG_INFINITY, "-INF"),
        ] {
            assert_eq!(format_double(value), text);
        }
        assert_eq!(parse_double(" 1.5e2\n"), Some(150.0));
        for bad in ["", "inf", "nan", "0x1", "1 2", "e5", "infinity"] {
            assert_eq!(parse_double(bad), None, "{bad}");
        }
    }

    #[test]
    fn datum() {
        let date = |s| Date::parse(s).unwrap();
        assert_eq!(date("2026-02-28").to_string(), "2026-02-28");
        assert_eq!(date("2026-02-28+01:00").to_string(), "2026-02-28+01:00");
        assert_eq!(date("2026-02-28Z").to_string(), "2026-02-28Z");
        for bad in [
            "2026-02-29",
            "2026-13-01",
            "20260228",
            "2026-2-8",
            "2026-02-28+15:00",
            "2026-02-28+14:60",
            "00000-01-01",
            "2026-02-28T",
        ] {
            assert_eq!(Date::parse(bad), None, "{bad}");
        }
        assert!(date("2024-02-29").minutes() < date("2024-03-01").minutes());
        assert_eq!(date("2024-03-01").minutes() - date("2024-02-28").minutes(), 2 * 1440);
        assert!(date("2026-01-01+02:00").minutes() < date("2026-01-01Z").minutes());
    }

    #[test]
    fn umwandeln() {
        let s = |t: &'static str| Item::Untyped(Cow::Borrowed(t));
        assert!(matches!(s(" 1.20 ").cast(Atomic::Decimal), Ok(Item::Dec(d)) if d.to_string() == "1.2"));
        assert_eq!(s("1.0").cast(Atomic::Integer).unwrap_err().code, "FORG0001");
        assert_eq!(s("").cast(Atomic::Decimal).unwrap_err().code, "FORG0001");
        assert!(matches!(Item::Dbl(-2.7).cast(Atomic::Integer), Ok(Item::Int(d)) if d.to_string() == "-2"));
        assert_eq!(Item::Dbl(f64::NAN).cast(Atomic::Decimal).unwrap_err().code, "FOCA0002");
        assert_eq!(s("2026-02-29").cast(Atomic::Date).unwrap_err().code, "FORG0001");
        assert_eq!(s("6000000-01-01").cast(Atomic::Date).unwrap_err().code, XError::REFUSED);
        assert!(matches!(s("false").cast(Atomic::Boolean), Ok(Item::Bool(false))));
        assert!(compare(&Item::Bool(true), &Item::Dbl(1.0)).is_err());
    }
}
