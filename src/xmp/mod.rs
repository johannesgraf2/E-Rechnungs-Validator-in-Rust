//! Metadaten in PDF-Dateien lesen (XMP, ISO 16684-1).
//!
//! Die Metadaten sind eine XML-Datei, darin steht in RDF eine Liste von Eigenschaften mit ihren Werten.
//! Dieses Modul liest sie und prüft, ob die Werte zum Typ der Eigenschaft passen (ISO 19005-3, 6.6.2.3).

mod predefined;
mod rdf;
mod schema;
mod types;

pub use predefined::predefined;
pub use schema::{FIELD_NS, PROPERTY_NS, SCHEMA_NS, Schema, Schemas, TYPE_NS, field, items};
pub use types::Types;

use crate::xml::{Document, Kind, NodeId, is_space};
use crate::{Load, bad};
use std::borrow::Cow;

/// So viele Knoten haben Metadaten höchstens.
const MAX_NODES: u32 = 100_000;
/// So lang sind Namen von Namensräumen und Typen höchstens. Die Prüfung braucht sie zu jedem Wert wieder.
const MAX_NAME: usize = 200;

/// Namensraum der Erweiterungsschemata und ihrer Teile (ISO 19005-3, 6.6.2.3.3).
pub const EXTENSION_NS: &str = "http://www.aiim.org/pdfa/ns/extension/";
/// Namensraum der Kennung als PDF/A (ISO 19005-3, 6.6.4).
pub const PDFA_ID_NS: &str = "http://www.aiim.org/pdfa/ns/id/";
/// Namensraum der Kennung als PDF/UA (ISO 14289-1, 5).
pub const PDFUA_ID_NS: &str = "http://www.aiim.org/pdfua/ns/id/";

/// Eigenschaft, Feld einer Struktur oder Eintrag einer Liste.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub ns: String,
    pub name: String,
    /// Präfix, wie es in der Datei steht.
    pub prefix: Option<String>,
    pub content: Content,
    /// Zusätzliche Angaben zum Wert wie `xml:lang`, je Namensraum und Name.
    qualifiers: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(String),
    Structure(Vec<Node>),
    List(Order, Vec<Node>),
}

/// Art einer Liste: ohne Reihenfolge, mit Reihenfolge, zur Auswahl.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Bag,
    Seq,
    Alt,
}

impl Node {
    pub fn is(&self, ns: &str, name: &str) -> bool {
        self.name == name && self.ns == ns
    }

    /// Wert, wenn es ein einfacher ist.
    pub fn text(&self) -> Option<&str> {
        match &self.content {
            Content::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Einträge, wenn es eine Liste ist.
    pub fn items(&self) -> &[Node] {
        match &self.content {
            Content::List(_, items) => items,
            _ => &[],
        }
    }

    /// Felder einer Struktur oder Einträge einer Liste.
    pub fn children(&self) -> &[Node] {
        match &self.content {
            Content::Text(_) => &[],
            Content::Structure(nodes) | Content::List(_, nodes) => nodes,
        }
    }

    fn has_language(&self) -> bool {
        self.qualifiers.iter().any(|(ns, name)| name == "lang" && ns == crate::xml::XML_NS)
    }
}

/// Inhalt eines Metadatenstroms.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Package {
    /// Angaben `bytes` und `encoding` im Kopf (`<?xpacket …?>`).
    pub bytes: Option<String>,
    pub encoding: Option<String>,
    /// Zeichenkodierung, in der die Metadaten vorliegen; `None`, wenn kein RDF darin steht.
    pub actual_encoding: Option<&'static str>,
    /// Eigenschaften, nach Namensraum geordnet.
    pub properties: Vec<Node>,
}

impl Package {
    /// Liest Metadaten. `Ok(None)` heißt, dass es kein richtiges XML oder RDF ist.
    pub fn read(data: &[u8]) -> Load<Option<Package>> {
        let doc = match Document::parse(data) {
            // Dann liest veraPDF sie berichtigt noch einmal.
            Err(e) if e.malformed => match repaired(data)? {
                Some(text) => Document::parse_decoded(text),
                None => return Ok(None),
            },
            doc => doc,
        };
        let doc = match doc {
            Ok(doc) => doc,
            Err(e) if e.malformed => return Ok(None),
            Err(e) => return bad(format!("Metadaten: {e}")),
        };
        check_limits(&doc)?;
        let mut head = "";
        let Some(root) = find_rdf(&doc, Document::ROOT, &mut head) else { return Ok(Some(Package::default())) };
        Ok(rdf::read(&doc, root).ok().map(|properties| Package {
            bytes: pseudo_attribute(head, "bytes").map(Into::into),
            encoding: pseudo_attribute(head, "encoding").map(Into::into),
            actual_encoding: Some(encoding(data).name),
            properties,
        }))
    }

    pub fn property(&self, ns: &str, name: &str) -> Option<&Node> {
        self.properties.iter().find(|p| p.is(ns, name))
    }
}

/// Lehnt Metadaten ab, die zu umfangreich sind oder die dieses Modul nicht beurteilen kann.
fn check_limits(doc: &Document) -> Load<()> {
    let is_type = |id: &NodeId| match doc.local_name(*id) {
        "type" => doc.namespace(*id) == TYPE_NS,
        "valueType" => matches!(doc.namespace(*id), PROPERTY_NS | FIELD_NS),
        _ => false,
    };
    let is_long = |name: &str| name.len() > MAX_NAME;
    let types: Vec<_> = (0..doc.len()).filter(is_type).map(|id| doc.string_value(id)).collect();
    if doc.len() > MAX_NODES
        || (0..doc.uri_count() as u32).any(|uri| is_long(doc.uri(uri)))
        || types.iter().any(|name| is_long(name))
    {
        return bad("Die Metadaten sind zu umfangreich.");
    }
    // Der Wert müsste dann ein gültiger XPath-Ausdruck sein.
    if types.iter().any(|name| name.to_ascii_lowercase().contains("xpath")) {
        return bad("Die Metadaten benutzen den Typ XPath.");
    }
    Ok(())
}

/// Sucht `rdf:RDF`. Steht davor `x:xmpmeta`, zählt nur dessen Inhalt. `head` ist danach der Inhalt der
/// letzten Anweisung `xpacket` auf dem Weg dorthin.
fn find_rdf<'d>(doc: &'d Document, parent: NodeId, head: &mut &'d str) -> Option<NodeId> {
    for child in doc.children(parent) {
        match (doc.kind(child), doc.namespace(child), doc.local_name(child)) {
            (Kind::Pi, _, "xpacket") => *head = doc.value(child),
            (Kind::Element, "adobe:ns:meta/", "xmpmeta" | "xapmeta") => return find_rdf(doc, child, head),
            (Kind::Element, rdf::NS, "RDF") => return Some(child),
            (Kind::Element, ..) => {
                if let Some(found) = find_rdf(doc, child, head) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

/// Wert zu `name="…"` in einer Anweisung.
fn pseudo_attribute<'t>(text: &'t str, name: &str) -> Option<&'t str> {
    text.match_indices(name).find_map(|(at, _)| {
        let blank = |c: char| c.is_ascii() && is_space(c as u8);
        let value = text[at + name.len()..].trim_start_matches(blank).strip_prefix('=')?.trim_start_matches(blank);
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        value[1..].split_once(quote).map(|(value, _)| value)
    })
}

struct Encoding {
    name: &'static str,
    /// Bytes je Zeichen; bei UTF-8 1.
    size: usize,
    big_endian: bool,
    /// Länge der Kennung am Anfang (BOM), soweit sie nicht zum Text gehört.
    bom: usize,
}

/// Kodierung nach den ersten Bytes.
fn encoding(data: &[u8]) -> Encoding {
    let (name, size, big_endian, bom) = match data {
        [0, 0, 0xFE, 0xFF, ..] => ("UTF-32BE", 4, true, 4),
        [0, 0, _, _, ..] => ("ISO-10646-UCS-4", 4, true, 0),
        [0, _, ..] => ("UTF-16BE", 2, true, 0),
        [0xFE, 0xFF, ..] => ("UTF-16BE", 2, true, 2),
        [0xFF, 0xFE, 0, 0, ..] => ("UTF-32", 4, false, 4),
        [0xFF, 0xFE, ..] => ("UTF-16LE", 2, false, 2),
        [_, 0, 0, 0, ..] => ("ISO-10646-UCS-4", 4, false, 0),
        [_, 0, ..] => ("UTF-16LE", 2, false, 0),
        // Das ist weder UTF-16 noch der Anfang von XML; veraPDF hält es für UTF-16.
        [0x80..=0xEE | 0xF0.., ..] => ("UTF-16", 2, true, 0),
        _ => ("UTF-8", 1, true, 0),
    };
    Encoding { name, size, big_endian, bom }
}

/// Berichtigter Text von Metadaten, die kein richtiges XML sind. Die Kodierung in der XML-Deklaration zählt dann
/// nicht, und Steuerzeichen werden zu Leerzeichen. `Ok(None)` heißt, dass veraPDF sie auch so nicht liest.
fn repaired(data: &[u8]) -> Load<Option<String>> {
    let Encoding { size, big_endian, bom, .. } = encoding(data);
    let units = data[bom..].chunks_exact(size);
    let complete = units.remainder().is_empty();
    let units = units.map(|unit| {
        let add = |sum: u32, byte: &u8| sum << 8 | u32::from(*byte);
        if big_endian { unit.iter().fold(0, add) } else { unit.iter().rev().fold(0, add) }
    });
    let text: Cow<str> = match size {
        1 => utf8(data),
        2 => {
            let chars = char::decode_utf16(units.map(|unit| unit as u16));
            chars.map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
        }
        _ => units.map(|unit| char::from_u32(unit).unwrap_or(char::REPLACEMENT_CHARACTER)).collect(),
    };
    // Darin können Werte stehen, die der Parser nicht auswertet.
    if text.contains("<!DOCTYPE") {
        return bad("Die Metadaten enthalten eine DTD.");
    }
    // Nur bei diesem Anfang ergänzt veraPDF fehlende Bytes.
    if !complete && data.starts_with(b"<\0\0\0") {
        return bad("Die Metadaten sind nicht gültig in UTF-32 kodiert.");
    }
    // Bei UTF-8 bleibt das BOM im Text und stört dort.
    Ok((complete && !data.starts_with(b"\xEF\xBB\xBF")).then(|| cleaned(&text)))
}

/// Bytes, die kein UTF-8 sind, zählen als Windows-1252; ältere Programme schreiben es so.
fn utf8(data: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = str::from_utf8(data) {
        return text.into();
    }
    let mut text = String::with_capacity(data.len());
    for chunk in data.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().map(|&b| match crate::xml::cp1252(b) {
            // Dieses Byte steht dort für kein Zeichen.
            '\u{80}'..='\u{9F}' => ' ',
            c => c,
        }));
    }
    text.into()
}

/// Ersetzt Steuerzeichen durch Leerzeichen, auch solche, die als Verweis geschrieben sind (`&#0;`).
fn cleaned(text: &str) -> String {
    let control = |code: u32| matches!(code, 0..=8 | 0x0B | 0x0C | 0x0E..=0x1F | 0x7F);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(|c: char| c == '&' || control(c.into())) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let after = match rest.strip_prefix("&#") {
            Some(reference) => {
                let (digits, radix, most) = match reference.strip_prefix('x') {
                    Some(digits) => (digits, 16, 4),
                    None => (reference, 10, 5),
                };
                let end = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
                // Von der Nummer zählen 16 Bit, und `&#x;` steht für 0.
                let code = match end {
                    0 => (radix == 16).then_some(0),
                    _ if end > most => None,
                    _ => u32::from_str_radix(&digits[..end], radix).ok().map(|code| code & 0xFFFF),
                };
                digits[end..].strip_prefix(';').filter(|_| code.is_some_and(control))
            }
            None => rest.strip_prefix(|c: char| control(c.into())),
        };
        out.push(if after.is_some() { ' ' } else { '&' });
        rest = after.unwrap_or(&rest[1..]);
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn read(content: &str) -> Load<Option<Package>> {
        let namespaces = format!("xmlns:t='{TYPE_NS}' xmlns:f='{FIELD_NS}'");
        let text = format!(
            "<r:RDF xmlns:r='{}' {namespaces}><r:Description r:about=''>{content}</r:Description></r:RDF>",
            rdf::NS
        );
        Package::read(text.as_bytes())
    }

    fn node(ns: &str, name: &str, content: Content) -> Node {
        Node { ns: ns.into(), name: name.into(), prefix: None, content, qualifiers: Vec::new() }
    }

    fn text(ns: &str, name: &str, value: &str) -> Node {
        node(ns, name, Content::Text(value.into()))
    }

    #[test]
    fn steuerzeichen_zaehlen_als_leerzeichen() {
        for (text, want) in [
            ("a\u{1}b&#0;c&#x1F;d\u{7F}", "a b c d "),
            ("&#9;&#x0A;&#65;&#;&#+1;&#X1;&amp;", "&#9;&#x0A;&#65;&#;&#+1;&#X1;&amp;"),
            ("&#1&#1;&&#1;&#99999999999;&#", "&#1 & &#99999999999;&#"),
            ("&#00127;&#000127;&#x007f;&#x0007F;&#x;&#65537;", " &#000127; &#x0007F;  "),
        ] {
            assert_eq!(cleaned(text), want, "{text:?}");
        }
    }

    /// Zuerst liest veraPDF die Metadaten so, wie sie sind, und erst wenn das nicht geht, berichtigt.
    #[test]
    fn liest_in_zwei_anlaeufen() {
        let file = |head: &str, value: &[u8]| {
            let mut file = format!("{head}<r:RDF xmlns:r='{}'><r:Description><a xmlns='u'>", rdf::NS).into_bytes();
            file.extend(value);
            file.extend(b"</a></r:Description></r:RDF>");
            file
        };
        let declared = |name: &str| format!("<?xml version='1.0' encoding='{name}'?>");
        let wide = |text: &str| text.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
        let value = |data: &[u8]| match Package::read(data) {
            Ok(package) => package.map(|package| package.property("u", "a").unwrap().text().unwrap().to_string()),
            Err(_) => Some("kein Urteil".into()),
        };
        for (data, want) in [
            (file("", b"\x7F"), Some("\u{7F}")),
            (file("", b"\x7F\x01"), Some("  ")),
            (file("", b"\xE4\x81"), Some("ä ")),
            ([b"\x81".to_vec(), file("", b"a")].concat(), None),
            (file(&declared("ISO-8859-1"), b"\xE4"), Some("ä")),
            (file(&declared("ISO-8859-1"), b"\xC3\xA4&#1;"), Some("ä ")),
            (file(&declared("ISO-8859-2"), b"a"), Some("kein Urteil")),
            (file(&declared("1 ä"), b"a"), Some("a")),
            (file("\u{FEFF}", b"a"), Some("a")),
            (file("\u{FEFF}", b"a&#1;"), None),
            (file("<!DOCTYPE a>", b"a"), Some("kein Urteil")),
            (wide(str::from_utf8(&file("\u{FEFF}", b"a\x01")).unwrap()), Some("a ")),
            ([wide(str::from_utf8(&file("\u{FEFF}", b"a")).unwrap()), vec![0]].concat(), None),
        ] {
            assert_eq!(value(&data).as_deref(), want, "{}", data.escape_ascii());
        }
    }

    #[test]
    fn grenzen_sind_kein_fehler_in_den_metadaten() {
        let name = "n".repeat(MAX_NAME);
        for (content, limit) in [
            (format!("<a xmlns='{name}'/>"), format!("<a xmlns='{name}n'/>")),
            (format!("<t:type>{name}</t:type>"), format!("<t:type>{name}<!-- -->n</t:type>")),
            (format!("<f:valueType>{name}</f:valueType>"), format!("<f:valueType>{name}n</f:valueType>")),
            ("<f:valueType>Text</f:valueType>".into(), "<f:valueType>bag XPath</f:valueType>".into()),
            ("<a xmlns='u'/>".into(), format!("<a xmlns='u'>{}</a>", "<!-- -->".repeat(MAX_NODES as usize))),
        ] {
            assert_eq!(read(&content).unwrap().unwrap().properties.len(), 1, "{content}");
            assert!(read(&limit).is_err(), "{:.100}", limit);
        }
    }

    /// Eine Suche, die für jeden Eintrag alle anderen durchgeht, braucht bei diesen Mengen Minuten.
    #[test]
    fn viele_angaben_kosten_wenig() {
        let start = Instant::now();
        let spaces: String = (0..40_000).map(|i| format!("<n:p xmlns:n='u{i}'/>")).collect();
        assert_eq!(read(&spaces).unwrap().unwrap().properties.len(), 40_000);
        assert_eq!(read(&"&#".repeat(2_000_000)), Ok(None));

        let list = |ns: &str, name: &str, items: Vec<Node>| node(ns, name, Content::List(Order::Bag, items));
        let entry = |fields: Vec<Node>| node(rdf::NS, "li", Content::Structure(fields));
        let many = |item: &dyn Fn(usize) -> Vec<Node>| (0..100_000).map(|i| entry(item(i))).collect::<Vec<_>>();
        let types = many(&|i| vec![text(TYPE_NS, "type", &format!("T{i}")), text(TYPE_NS, "namespaceURI", "u")]);
        let kinds = |ns: &'static str| {
            many(&|i| vec![text(ns, "name", &format!("p{i}")), text(ns, "valueType", &format!("T{i}"))])
        };
        let mut types = types;
        types.push(entry(vec![
            text(TYPE_NS, "type", "all"),
            text(TYPE_NS, "namespaceURI", "u"),
            list(TYPE_NS, "field", kinds(FIELD_NS)),
        ]));
        let mut properties = kinds(PROPERTY_NS);
        properties.push(entry(vec![text(PROPERTY_NS, "name", "all"), text(PROPERTY_NS, "valueType", "all")]));
        let definition = entry(vec![
            text(SCHEMA_NS, "namespaceURI", "u"),
            list(SCHEMA_NS, "valueType", types),
            list(SCHEMA_NS, "property", properties),
        ]);
        let mut package =
            Package { properties: vec![list(EXTENSION_NS, "schemas", vec![definition])], ..Package::default() };
        let main = Schemas::read(&package, None);
        let schema = main.get("u").unwrap();
        assert!((0..100_000).all(|i| schema.property(&format!("p{i}")).is_some()));
        let all = node("u", "all", Content::Structure((0..100_000).map(|i| text("u", &format!("p{i}"), "")).collect()));
        assert!(schema.types().accept(schema.property("all").unwrap(), &all));

        let other = entry(vec![text(SCHEMA_NS, "namespaceURI", "u")]);
        package.properties = vec![list(EXTENSION_NS, "schemas", vec![other; 10_000])];
        assert!(Schemas::read(&package, Some(&main)).get("u").unwrap().types().know("T7"));
        assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    }
}
