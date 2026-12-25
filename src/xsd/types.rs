//! Einfache Typen: eingebaute Datentypen, davon abgeleitete Typen und die Prüfung eines Wertes.
//!
//! Reihenfolge der Prüfungen und Wortlaut der Meldungen sind die von Xerces, dem Schema-Prüfer
//! hinter KoSIT-Validator und Mustang. Datentypen, die in den Schemas für Rechnungen nicht
//! vorkommen (z. B. `xs:duration`), fehlen mit Absicht: Wer sie braucht, bekommt einen Fehler.

use crate::LoadError;
use crate::decimal::Decimal;
use crate::xml::{collapse, is_name_char, is_name_start, is_ncname, is_space};
use regex::Regex;
use std::borrow::Cow;
use std::collections::HashSet;

/// Schreibweise eines einzelnen Wertes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Atom {
    Text,
    NmToken,
    Name,
    NcName,
    Id,
    AnyUri,
    Boolean,
    Decimal,
    Integer,
    Date,
    DateTime,
    Time,
    Base64,
}

#[derive(Clone, Debug)]
pub enum Variety {
    Atomic(Atom),
    /// Liste, getrennt durch Leerzeichen; Typ der Einträge.
    List(u32),
    /// Einer dieser Typen muss passen.
    Union(Vec<u32>),
}

/// Umgang mit Leerraum im Wert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    Preserve,
    Replace,
    Collapse,
}

#[derive(Clone, Debug, Default)]
pub struct Facets {
    /// Muster mit ihrem Wortlaut; geprüft wird von hinten nach vorn.
    pub patterns: Vec<(Regex, String)>,
    pub length: Option<u32>,
    pub min_length: Option<u32>,
    pub max_length: Option<u32>,
    pub enumeration: Option<Vec<String>>,
    pub fraction_digits: Option<u32>,
    pub total_digits: Option<u32>,
    /// Grenzen für Zahlen mit ihrem Wortlaut.
    pub max_inclusive: Option<Decimal>,
    pub max_exclusive: Option<Decimal>,
    pub min_inclusive: Option<Decimal>,
    pub min_exclusive: Option<Decimal>,
}

#[derive(Clone, Debug)]
pub struct SimpleType {
    /// Name, wie er in Meldungen steht.
    pub name: String,
    /// Typ, von dem dieser abgeleitet ist; bei `anySimpleType` keiner.
    pub base: Option<u32>,
    pub space: Space,
    pub variety: Variety,
    pub facets: Facets,
}

impl SimpleType {
    /// Passt den Leerraum an. Xerces kürzt Zahlen und Datumswerte nur am Rand und lässt Binärdaten,
    /// wie sie sind. Am Ergebnis ändert das nichts, nur am Wert in der Meldung.
    fn normalize<'v>(&self, raw: &'v str) -> Cow<'v, str> {
        match self.variety {
            Variety::Atomic(atom) if atom.is_trimmed() && self.facets.patterns.is_empty() => {
                Cow::Borrowed(raw.trim_matches([' ', '\t', '\n', '\r']))
            }
            Variety::Atomic(Atom::Base64) if self.facets.patterns.is_empty() => Cow::Borrowed(raw),
            _ => normalize(raw, self.space),
        }
    }
}

/// Nummern eingebauter Typen, siehe `BUILT_IN`.
pub const ANY_SIMPLE: u32 = 0;
pub const ANY_URI: u32 = 9;
pub const BOOLEAN: u32 = 10;
/// Typ des Attributs `xsi:schemaLocation`: eine Liste von Adressen.
pub const SCHEMA_LOCATION: u32 = BUILT_IN.len() as u32;

/// Eingebaute Datentypen: Name, Basistyp, Schreibweise, Leerraum.
const BUILT_IN: [(&str, &str, Atom, Space); 29] = [
    ("anySimpleType", "", Atom::Text, Space::Preserve),
    ("string", "anySimpleType", Atom::Text, Space::Preserve),
    ("normalizedString", "string", Atom::Text, Space::Replace),
    ("token", "normalizedString", Atom::Text, Space::Collapse),
    ("language", "token", Atom::Text, Space::Collapse),
    ("NMTOKEN", "token", Atom::NmToken, Space::Collapse),
    ("Name", "token", Atom::Name, Space::Collapse),
    ("NCName", "Name", Atom::NcName, Space::Collapse),
    ("ID", "NCName", Atom::Id, Space::Collapse),
    ("anyURI", "anySimpleType", Atom::AnyUri, Space::Collapse),
    ("boolean", "anySimpleType", Atom::Boolean, Space::Collapse),
    ("decimal", "anySimpleType", Atom::Decimal, Space::Collapse),
    ("integer", "decimal", Atom::Integer, Space::Collapse),
    ("nonPositiveInteger", "integer", Atom::Integer, Space::Collapse),
    ("negativeInteger", "nonPositiveInteger", Atom::Integer, Space::Collapse),
    ("nonNegativeInteger", "integer", Atom::Integer, Space::Collapse),
    ("positiveInteger", "nonNegativeInteger", Atom::Integer, Space::Collapse),
    ("long", "integer", Atom::Integer, Space::Collapse),
    ("int", "long", Atom::Integer, Space::Collapse),
    ("short", "int", Atom::Integer, Space::Collapse),
    ("byte", "short", Atom::Integer, Space::Collapse),
    ("unsignedLong", "nonNegativeInteger", Atom::Integer, Space::Collapse),
    ("unsignedInt", "unsignedLong", Atom::Integer, Space::Collapse),
    ("unsignedShort", "unsignedInt", Atom::Integer, Space::Collapse),
    ("unsignedByte", "unsignedShort", Atom::Integer, Space::Collapse),
    ("date", "anySimpleType", Atom::Date, Space::Collapse),
    ("dateTime", "anySimpleType", Atom::DateTime, Space::Collapse),
    ("time", "anySimpleType", Atom::Time, Space::Collapse),
    ("base64Binary", "anySimpleType", Atom::Base64, Space::Collapse),
];

/// Kleinster und größter Wert der ganzzahligen Typen.
const BOUNDS: [(&str, Option<i128>, Option<i128>); 12] = [
    ("nonPositiveInteger", None, Some(0)),
    ("negativeInteger", None, Some(-1)),
    ("nonNegativeInteger", Some(0), None),
    ("positiveInteger", Some(1), None),
    ("long", Some(i64::MIN as i128), Some(i64::MAX as i128)),
    ("int", Some(i32::MIN as i128), Some(i32::MAX as i128)),
    ("short", Some(i16::MIN as i128), Some(i16::MAX as i128)),
    ("byte", Some(i8::MIN as i128), Some(i8::MAX as i128)),
    ("unsignedLong", Some(0), Some(u64::MAX as i128)),
    ("unsignedInt", Some(0), Some(u32::MAX as i128)),
    ("unsignedShort", Some(0), Some(u16::MAX as i128)),
    ("unsignedByte", Some(0), Some(u8::MAX as i128)),
];

/// Weitere eingebaute Datentypen, die es gibt, die der Prüfkern aber nicht kennt.
pub const UNSUPPORTED: [&str; 16] = [
    "duration",
    "gYearMonth",
    "gYear",
    "gMonthDay",
    "gDay",
    "gMonth",
    "float",
    "double",
    "hexBinary",
    "QName",
    "NOTATION",
    "ENTITY",
    "ENTITIES",
    "IDREF",
    "IDREFS",
    "NMTOKENS",
];

/// Die eingebauten Datentypen; die Nummer eines Typs ist seine Stelle in der Liste.
pub fn built_in() -> Vec<SimpleType> {
    let mut list: Vec<SimpleType> = Vec::with_capacity(256);
    for (name, base, atom, space) in BUILT_IN {
        let base = list.iter().position(|t| t.name == base).map(|i| i as u32);
        let mut facets = Facets::default();
        if name == "language" {
            let pattern = "([a-zA-Z]{1,8})(-[a-zA-Z0-9]{1,8})*";
            facets.patterns.push((Regex::new(&format!("^(?:{pattern})$")).expect("gültiges Muster"), pattern.into()));
        }
        if let Some((_, min, max)) = BOUNDS.iter().find(|(n, ..)| *n == name) {
            facets.min_inclusive = min.map(|m| Decimal::new(m, 0));
            facets.max_inclusive = max.map(|m| Decimal::new(m, 0));
        }
        list.push(SimpleType { name: name.into(), base, space, variety: Variety::Atomic(atom), facets });
    }
    list.push(SimpleType {
        name: "#AnonType_schemaLocation".into(),
        base: Some(ANY_SIMPLE),
        space: Space::Collapse,
        variety: Variety::List(ANY_URI),
        facets: Facets::default(),
    });
    list
}

/// Nummer eines eingebauten Datentyps, sofern der Prüfkern ihn kennt.
pub fn built_in_id(name: &str) -> Option<u32> {
    BUILT_IN.iter().position(|(n, ..)| *n == name).map(|i| i as u32)
}

/// Warum ein Wert nicht in Ordnung ist.
pub enum Fault {
    /// Er verstößt gegen den Typ; Meldung mit der Kennung davor (`cvc-…: …`).
    Invalid(String),
    /// Der Prüfkern kann ihn nicht beurteilen.
    Refused(LoadError),
}

impl From<String> for Fault {
    fn from(message: String) -> Fault {
        Fault::Invalid(message)
    }
}

fn not_valid(value: &str, kind: &str) -> Fault {
    format!("cvc-datatype-valid.1.2.1: '{value}' is not a valid value for '{kind}'.").into()
}

/// Prüft einen Wert und liefert ihn mit angepasstem Leerraum zurück. `ids` sammelt die Werte vom
/// Typ `xs:ID`, die im Dokument nur einmal vorkommen dürfen.
pub fn check<'v>(
    types: &[SimpleType],
    id: u32,
    raw: &'v str,
    ids: &mut HashSet<String>,
) -> Result<Cow<'v, str>, Fault> {
    let ty = &types[id as usize];
    let value = ty.normalize(raw);
    let member = lexical(types, ty, raw, &value)?;
    facets(types, ty, &value)?;
    unique(types, member.map_or(ty, |m| &types[m as usize]), &value, ids)?;
    Ok(value)
}

/// Schreibweise prüfen; bei einer Vereinigung kommt der passende Typ zurück.
fn lexical(types: &[SimpleType], ty: &SimpleType, raw: &str, value: &str) -> Result<Option<u32>, Fault> {
    for (pattern, source) in ty.facets.patterns.iter().rev() {
        if !pattern.is_match(value) {
            let name = &ty.name;
            return Err(format!(
                "cvc-pattern-valid: Value '{raw}' is not facet-valid with respect to pattern '{source}' for type '{name}'."
            )
            .into());
        }
    }
    match &ty.variety {
        Variety::Atomic(atom) => atom.check(value).map_err(|kind| not_valid(value, kind)).map(|()| None),
        Variety::List(item) => {
            let item = &types[*item as usize];
            for part in value.split(' ').filter(|p| !p.is_empty()) {
                lexical(types, item, part, part)?;
                facets(types, item, part)?;
            }
            Ok(None)
        }
        Variety::Union(members) => {
            for &m in members {
                let member = &types[m as usize];
                let value = member.normalize(raw);
                match lexical(types, member, raw, &value).and_then(|_| facets(types, member, &value)) {
                    Ok(()) => return Ok(Some(m)),
                    Err(Fault::Invalid(_)) => {}
                    Err(refused) => return Err(refused),
                }
            }
            Err(format!("cvc-datatype-valid.1.2.3: '{raw}' is not a valid value of union type '{}'.", ty.name).into())
        }
    }
}

fn unique(types: &[SimpleType], ty: &SimpleType, value: &str, ids: &mut HashSet<String>) -> Result<(), Fault> {
    match &ty.variety {
        Variety::Atomic(Atom::Id) if !ids.insert(value.to_string()) => {
            Err(format!("cvc-id.2: There are multiple occurrences of ID value '{value}'.").into())
        }
        Variety::List(item) => {
            let item = &types[*item as usize];
            value.split(' ').filter(|p| !p.is_empty()).try_for_each(|part| unique(types, item, part, ids))
        }
        _ => Ok(()),
    }
}

fn facets(types: &[SimpleType], ty: &SimpleType, value: &str) -> Result<(), Fault> {
    let f = &ty.facets;
    let name = &ty.name;
    if f.max_length.is_some() || f.min_length.is_some() || f.length.is_some() {
        let length = data_length(types, ty, value);
        let wrong = |facet: &str, limit: u32| {
            Err(format!(
                "cvc-{facet}-valid: Value '{value}' with length = '{length}' is not facet-valid with respect to \
                 {facet} '{limit}' for type '{name}'."
            )
            .into())
        };
        match (f.max_length, f.min_length, f.length) {
            (Some(max), ..) if length > max as usize => return wrong("maxLength", max),
            (_, Some(min), _) if length < min as usize => return wrong("minLength", min),
            (.., Some(exact)) if length != exact as usize => return wrong("length", exact),
            _ => {}
        }
    }
    if let Some(allowed) = &f.enumeration
        && !allowed.iter().any(|a| a == value)
    {
        return Err(format!(
            "cvc-enumeration-valid: Value '{value}' is not facet-valid with respect to enumeration '[{}]'. It must \
             be a value from the enumeration.",
            allowed.join(", ")
        )
        .into());
    }
    if f.fraction_digits.is_some() || f.total_digits.is_some() {
        let (int, fraction) = digits(value);
        if let Some(limit) = f.fraction_digits.filter(|&l| fraction > l as usize) {
            return Err(format!(
                "cvc-fractionDigits-valid: Value '{value}' has {fraction} fraction digits, but the number of \
                 fraction digits has been limited to {limit}."
            )
            .into());
        }
        if let Some(limit) = f.total_digits.filter(|&l| int + fraction > l as usize) {
            return Err(format!(
                "cvc-totalDigits-valid: Value '{value}' has {} total digits, but the number of total digits has \
                 been limited to {limit}.",
                int + fraction
            )
            .into());
        }
    }
    if f.max_inclusive.is_some() || f.max_exclusive.is_some() || f.min_inclusive.is_some() || f.min_exclusive.is_some()
    {
        let number = Decimal::parse(value).map_err(Fault::Refused)?.unwrap_or_default();
        let integer = matches!(ty.variety, Variety::Atomic(Atom::Integer));
        for (facet, limit, ok) in [
            ("maxInclusive", &f.max_inclusive, [true, true, false]),
            ("maxExclusive", &f.max_exclusive, [true, false, false]),
            ("minExclusive", &f.min_exclusive, [false, false, true]),
            ("minInclusive", &f.min_inclusive, [false, true, true]),
        ] {
            if let Some(limit) = limit
                && !ok[(number.cmp(limit) as i8 + 1) as usize]
            {
                let limit = canonical(limit, integer);
                return Err(format!(
                    "cvc-{facet}-valid: Value '{value}' is not facet-valid with respect to {facet} '{limit}' for \
                     type '{name}'."
                )
                .into());
            }
        }
    }
    Ok(())
}

/// Grenzwert, wie ihn Xerces schreibt: `xs:decimal` immer mit Nachkommastelle.
fn canonical(number: &Decimal, integer: bool) -> String {
    let text = number.to_string();
    if integer || text.contains('.') { text } else { text + ".0" }
}

/// Länge im Sinne von `length`, `minLength` und `maxLength`; Text zählt wie in Java.
fn data_length(types: &[SimpleType], ty: &SimpleType, value: &str) -> usize {
    match &ty.variety {
        Variety::Atomic(Atom::Base64) => decoded_length(value),
        Variety::Atomic(_) => value.encode_utf16().count(),
        Variety::List(_) => value.split(' ').filter(|p| !p.is_empty()).count(),
        Variety::Union(members) => members.first().map_or(0, |&m| data_length(types, &types[m as usize], value)),
    }
}

/// Stellen vor und nach dem Komma ohne führende und abschließende Nullen.
fn digits(value: &str) -> (usize, usize) {
    let value = value.trim_start_matches(['+', '-']);
    let (int, fraction) = value.split_once('.').unwrap_or((value, ""));
    (int.trim_start_matches('0').len(), fraction.trim_end_matches('0').len())
}

/// Passt den Leerraum an.
pub fn normalize(text: &str, space: Space) -> Cow<'_, str> {
    const CONTROL: [char; 3] = ['\t', '\n', '\r'];
    match space {
        Space::Preserve => Cow::Borrowed(text),
        Space::Replace if !text.contains(CONTROL) => Cow::Borrowed(text),
        Space::Replace => Cow::Owned(text.replace(CONTROL, " ")),
        Space::Collapse => collapse(text),
    }
}

impl Atom {
    /// Prüft die Schreibweise; im Fehlerfall kommt der Name des Datentyps für die Meldung zurück.
    fn check(self, v: &str) -> Result<(), &'static str> {
        let (valid, name) = match self {
            Atom::Text => return Ok(()),
            Atom::NmToken => (!v.is_empty() && v.chars().all(|c| c == ':' || is_name_char(c)), "NMTOKEN"),
            Atom::Name => (is_name(v), "Name"),
            Atom::NcName | Atom::Id => (is_ncname(v), "NCName"),
            Atom::AnyUri => (is_uri(v), "anyURI"),
            Atom::Boolean => (matches!(v, "true" | "false" | "1" | "0"), "boolean"),
            Atom::Decimal => (is_decimal(v), "decimal"),
            Atom::Integer => (!v.contains('.') && is_decimal(v), "integer"),
            Atom::Date => (is_date(v), "date"),
            Atom::DateTime => (is_date_time(v), "dateTime"),
            Atom::Time => (is_time(v), "time"),
            Atom::Base64 => (is_base64(v), "base64Binary"),
        };
        if valid { Ok(()) } else { Err(name) }
    }

    fn is_trimmed(self) -> bool {
        use Atom::*;
        matches!(self, AnyUri | Boolean | Decimal | Integer | Date | DateTime | Time)
    }

    /// Ob Werte dieses Typs als Text verglichen werden dürfen.
    pub fn is_text(self) -> bool {
        matches!(self, Atom::Text | Atom::NmToken | Atom::Name | Atom::NcName | Atom::AnyUri)
    }
}

/// Name nach XML 1.0; anders als beim NCName ist ein Doppelpunkt erlaubt.
fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c == ':' || is_name_start(c)) && chars.all(|c| c == ':' || is_name_char(c))
}

fn is_decimal(v: &str) -> bool {
    let v = v.strip_prefix(['+', '-']).unwrap_or(v);
    let (int, fraction) = v.split_once('.').unwrap_or((v, ""));
    !(int.is_empty() && fraction.is_empty()) && int.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit())
}

/// Zwei Ziffern ab dieser Stelle.
fn two(b: &[u8], at: usize) -> Option<u32> {
    let digit = |i: usize| b.get(i).filter(|b| b.is_ascii_digit()).map(|b| u32::from(b - b'0'));
    Some(digit(at)? * 10 + digit(at + 1)?)
}

/// Datum am Anfang des Textes; liefert die Stelle dahinter.
fn date_end(b: &[u8]) -> Option<usize> {
    let from = usize::from(b.first() == Some(&b'-'));
    let end = from + b[from..].iter().position(|&c| c == b'-')?;
    let digits = &b[from..end];
    if digits.len() < 4 || (digits.len() > 4 && digits[0] == b'0') || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let year: i64 = std::str::from_utf8(digits).ok()?.parse().ok()?;
    // Xerces rechnet Jahre mit 32 Bit.
    if year == 0 || year > i64::from(i32::MAX) + from as i64 {
        return None;
    }
    let month = two(b, end + 1)?;
    let day = (b.get(end + 3) == Some(&b'-')).then(|| two(b, end + 4))??;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    (1..=last).contains(&day).then_some(end + 6)
}

/// Zeitzone (`Z`, `+01:00`) bis zum Ende des Textes; sie darf fehlen.
fn is_zone(b: &[u8]) -> bool {
    match b {
        [] | [b'Z'] => true,
        [b'+' | b'-', _, _, b':', _, _] => match (two(b, 1), two(b, 4)) {
            (Some(hours), Some(minutes)) => hours < 14 && minutes < 60 || hours == 14 && minutes == 0,
            _ => false,
        },
        _ => false,
    }
}

fn is_date(v: &str) -> bool {
    let b = v.as_bytes();
    date_end(b).is_some_and(|end| is_zone(&b[end..]))
}

fn is_time(v: &str) -> bool {
    let b = v.as_bytes();
    let (Some(hours), Some(minutes), Some(seconds)) = (two(b, 0), two(b, 3), two(b, 6)) else { return false };
    if b[2] != b':' || b[5] != b':' {
        return false;
    }
    let mut end = 8;
    let mut zero = seconds == 0;
    if b.get(8) == Some(&b'.') {
        let fraction = b[9..].iter().take_while(|c| c.is_ascii_digit()).count();
        if fraction == 0 {
            return false;
        }
        zero &= b[9..9 + fraction].iter().all(|&c| c == b'0');
        end = 9 + fraction;
    }
    let valid = hours < 24 && minutes < 60 && seconds < 60 || hours == 24 && minutes == 0 && zero;
    valid && is_zone(&b[end..])
}

fn is_date_time(v: &str) -> bool {
    let Some(t) = v.find('T') else { return false };
    date_end(v.as_bytes()) == Some(t) && is_time(&v[t + 1..])
}

fn base64_value(b: u8) -> Option<u8> {
    Some(match b {
        b'A'..=b'Z' => b - b'A',
        b'a'..=b'z' => b - b'a' + 26,
        b'0'..=b'9' => b - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    })
}

fn is_base64(v: &str) -> bool {
    let bytes = v.as_bytes();
    let padding = bytes.iter().rev().filter(|&&b| !is_space(b)).take_while(|&&b| b == b'=').count();
    let (mut count, mut last) = (0usize, 0u8);
    for &b in bytes {
        match base64_value(b) {
            Some(value) => {
                count += 1;
                last = value;
            }
            None if is_space(b) => {}
            None if b == b'=' => break,
            None => return false,
        }
    }
    // Hinter dem ersten „=“ darf nur noch die Auffüllung stehen.
    let rest = bytes.iter().filter(|&&b| !is_space(b)).count() - count;
    if rest != padding || (count + padding) % 4 != 0 {
        return false;
    }
    match padding {
        0 => true,
        1 => last & 0b11 == 0,
        2 => last & 0b1111 == 0,
        _ => false,
    }
}

fn decoded_length(v: &str) -> usize {
    v.bytes().filter(|&b| base64_value(b).is_some()).count() * 3 / 4
}

/// Adresse nach RFC 2396, so großzügig wie Xerces: Leerzeichen, Umlaute und Ähnliches gelten als
/// zulässig, weil sie sich umschreiben lassen.
fn is_uri(v: &str) -> bool {
    if v.is_empty() {
        return true;
    }
    let mut rest = v;
    let mut scheme = false;
    if let Some(colon) = v.find(':') {
        if colon == 0 {
            return false;
        }
        let head = &v[..colon];
        if !head.contains(['/', '?', '#']) {
            let mut chars = head.chars();
            let first = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
            if !first || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
                return false;
            }
            rest = &v[colon + 1..];
            if rest.is_empty() || rest.starts_with('#') {
                return false;
            }
            scheme = true;
        }
    }
    let mut opaque = scheme && !rest.starts_with('/');
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        let authority = &after[..end];
        if uri_part(authority, false) || is_ipv6_authority(authority) {
            rest = &after[end..];
            opaque = scheme && !rest.starts_with('/');
        }
    }
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    uri_part(path, opaque) && uri_part(query, true) && uri_part(fragment, true)
}

/// Prüft `%XX` und die eckigen Klammern; alles andere ist erlaubt oder wird umgeschrieben.
fn uri_part(s: &str, brackets: bool) -> bool {
    let b = s.as_bytes();
    b.iter().enumerate().all(|(i, c)| match c {
        b'%' => matches!(b.get(i + 1..i + 3), Some([x, y]) if x.is_ascii_hexdigit() && y.is_ascii_hexdigit()),
        b'[' | b']' => brackets,
        b'#' => false,
        _ => true,
    })
}

fn is_ipv6_authority(s: &str) -> bool {
    let host = s.rsplit_once('@').map_or(s, |(user, host)| if uri_part(user, false) { host } else { "" });
    let Some((address, port)) = host.strip_prefix('[').and_then(|h| h.split_once(']')) else { return false };
    let port_ok = port.is_empty() || port.strip_prefix(':').is_some_and(|p| p.is_empty() || p.parse::<u16>().is_ok());
    port_ok && address.parse::<std::net::Ipv6Addr>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(name: &str, value: &str) -> bool {
        let types = built_in();
        let id = types.iter().position(|t| t.name == name).unwrap() as u32;
        check(&types, id, value, &mut HashSet::new()).is_ok()
    }

    #[test]
    fn datum_und_uhrzeit() {
        for good in ["2026-11-02", "2024-02-29", "2026-11-02Z", "2026-11-02+14:00", "-0044-03-15", "12026-01-01"] {
            assert!(valid("date", good), "{good}");
        }
        for bad in ["02.11.2026", "2023-02-29", "0000-01-01", "2026-11-02+14:01", "2026-1-1", "02026-01-01", ""] {
            assert!(!valid("date", bad), "{bad}");
        }
        for good in ["12:00:00", "24:00:00", "23:59:59.999Z", "12:00:00-05:00", "24:00:00.000"] {
            assert!(valid("time", good), "{good}");
        }
        for bad in ["24:00:01", "12:00", "12:00:60", "12:00:00.", "12:00:00Zx", "1:00:00"] {
            assert!(!valid("time", bad), "{bad}");
        }
        assert!(valid("dateTime", "2026-11-02T24:00:00+01:00"));
        assert!(!valid("dateTime", "2026-11-02 12:00:00"));
        assert!(!valid("dateTime", "2026-11-02"));
    }

    #[test]
    fn zahlen() {
        for good in ["1", "-0.50", "+3.", ".5", " 7 ", "1000000000000000000000000000000000000000000.5"] {
            assert!(valid("decimal", good), "{good}");
        }
        for bad in ["", "1,5", "1e5", ".", "-", "--1", "+-1", "1 2", "٣"] {
            assert!(!valid("decimal", bad), "{bad}");
        }
        assert!(valid("integer", "-12") && !valid("integer", "12.0"));
        assert!(valid("positiveInteger", "1") && !valid("positiveInteger", "0"));
        assert!(valid("byte", "127") && !valid("byte", "128") && !valid("byte", "-129"));
    }

    #[test]
    fn sehr_lange_zahlen() {
        let long = "7".repeat(100_000);
        // Solange nur die Schreibweise zählt, ist die Länge gleich.
        assert!(valid("decimal", &long) && valid("integer", &long) && !valid("decimal", &(long.clone() + "x")));
        let types = built_in();
        let id = built_in_id("positiveInteger").unwrap();
        assert!(matches!(check(&types, id, &long, &mut HashSet::new()), Err(Fault::Refused(_))));
    }

    #[test]
    fn base64() {
        for good in ["", "QUJD", "QUJDRA==", "QUJD\n RA= =", "QUI="] {
            assert!(valid("base64Binary", good), "{good}");
        }
        for bad in ["Q", "QQ", "QUJDRA=", "QUJDRB==", "Q===", "====", "QUI=QUJD", "QUJ=", "QÄ==", "QUJDRA==="] {
            assert!(!valid("base64Binary", bad), "{bad}");
        }
    }

    #[test]
    fn adressen() {
        for good in
            ["", "http://example.org/a b", "urn:x:y", "a%20b", "../x", "#", "ä", "http://[::1]:80/", "//x", "?q#f"]
        {
            assert!(valid("anyURI", good), "{good}");
        }
        for bad in ["%", "%zz", ":", "://", "http:", "http:#a", "1http://x", "a#b#c", "http://[::1/", "a[b"] {
            assert!(!valid("anyURI", bad), "{bad}");
        }
    }

    #[test]
    fn namen_und_sprache() {
        assert!(valid("NCName", "a-b") && !valid("NCName", "a:b") && !valid("NCName", "1a"));
        assert!(valid("Name", ":a") && valid("NMTOKEN", "1a:b") && !valid("NMTOKEN", "a b"));
        assert!(valid("language", "de-DE") && !valid("language", "de_DE"));
    }

    #[test]
    fn leerraum() {
        assert_eq!(normalize(" a\t\n b ", Space::Collapse), "a b");
        assert_eq!(normalize("a\tb  c", Space::Replace), "a b  c");
        assert!(matches!(normalize("a b", Space::Collapse), Cow::Borrowed(_)));
    }
}
