//! XML-Parser mit schlankem Baum im Speicher.
//!
//! Der Baum ist eine flache Liste: Element, seine Attribute, dann die Kinder. Dadurch ist die
//! Nummer eines Knotens zugleich seine Stelle in der Dokumentreihenfolge, und ein Teilbaum ist
//! ein zusammenhängender Bereich. Namen sind durchnummeriert; ein Namensvergleich ist damit ein
//! Zahlenvergleich.
//!
//! Eine DTD wird immer abgelehnt: E-Rechnungen brauchen keine, und sie wäre das Einfallstor für
//! externe Entitäten (XXE) und „Billion Laughs“.

mod decode;
mod parse;

pub use crate::names::{is_name_char, is_name_start, is_ncname};
pub(crate) use decode::cp1252;
pub use decode::decode;
use parse::Parser;
use std::borrow::Cow;
use std::collections::HashMap;

/// Nummer eines Knotens; Vergleich = Dokumentreihenfolge.
pub type NodeId = u32;
/// Kein Knoten, kein Name.
pub const NONE: u32 = u32::MAX;

pub const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Root,
    Element,
    Attribute,
    Text,
    Comment,
    Pi,
}

#[derive(Clone, Copy, Debug, Default)]
struct Span {
    start: u32,
    end: u32,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    kind: Kind,
    /// Anzahl der Attribute, die direkt hinter dem Element stehen.
    attrs: u16,
    /// Name (Element, Attribut, Verarbeitungsanweisung).
    name: u32,
    parent: u32,
    /// Voriges Geschwister (ohne Attribute).
    prev: u32,
    /// Erste Nummer hinter dem Teilbaum.
    end: u32,
    /// Wert von Text, Attribut, Kommentar und Verarbeitungsanweisung.
    value: Span,
    /// Stelle des Knotens in der Quelle.
    pos: u32,
    /// Stelle hinter dem öffnenden Tag.
    open_end: u32,
    /// Stelle hinter dem schließenden Tag.
    close_end: u32,
    /// Gültige Namensraum-Deklarationen.
    scope: u32,
}

/// Name mit Namensraum.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Name {
    pub ns: u32,
    pub local: Box<str>,
}

/// Deklaration eines Namensraums; `parent` ist die vorige, die an dieser Stelle gilt.
#[derive(Clone, Debug)]
struct Scope {
    parent: u32,
    /// So viele Deklarationen gelten hier zusammen mit dieser.
    count: u32,
    prefix: Box<str>,
    uri: u32,
}

/// Warum sich eine Datei nicht lesen lässt; Wortlaut wie bei Xerces, damit Berichte vergleichbar bleiben.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlError {
    pub message: String,
    pub line: u32,
    pub column: u32,
    /// `false`: Die Datei kann in Ordnung sein, nur dieser Parser liest sie nicht (XML 1.1, seltene
    /// Zeichenkodierung, Grenzen für Größe und Tiefe). Ein Urteil über sie gibt es dann nicht.
    pub malformed: bool,
}

impl XmlError {
    fn malformed(message: impl Into<String>, (line, column): (u32, u32)) -> XmlError {
        XmlError { message: message.into(), line, column, malformed: true }
    }

    fn unsupported(message: impl Into<String>) -> XmlError {
        XmlError { message: message.into(), line: 1, column: 1, malformed: false }
    }
}

impl std::fmt::Display for XmlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Zeile {}, Spalte {}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for XmlError {}

/// Geparstes Dokument.
#[derive(Clone, Debug)]
pub struct Document {
    /// Quelltext (UTF-8), dahinter Werte, die nicht wörtlich in der Quelle stehen.
    pool: String,
    source_len: usize,
    nodes: Vec<Node>,
    root: NodeId,
    names: Vec<Name>,
    /// Je Namensraum: lokaler Name → Nummer.
    name_index: Vec<HashMap<Box<str>, u32>>,
    uris: Vec<Box<str>>,
    uri_index: HashMap<Box<str>, u32>,
    scopes: Vec<Scope>,
    /// Elemente je Name in Dokumentreihenfolge: Anfang je Name und die Knoten dazu.
    by_name: Option<(Vec<u32>, Vec<NodeId>)>,
    /// Stellen der CDATA-Abschnitte in der Quelle.
    cdata: Vec<u32>,
    /// Texte, die in der Quelle aus mehreren Stücken bestehen.
    split: Vec<NodeId>,
}

impl Document {
    /// Dokumentknoten.
    pub const ROOT: NodeId = 0;

    /// Parst ein Dokument (UTF-8, UTF-16, ISO-8859-1/-15, Windows-1252, US-ASCII).
    pub fn parse(bytes: &[u8]) -> Result<Document, XmlError> {
        let text = decode(bytes)?;
        Document::parse_str(text.into_owned())
    }

    /// Parst bereits dekodierten Text.
    pub fn parse_str(text: String) -> Result<Document, XmlError> {
        Parser::new(text).run()
    }

    /// Wie [`Document::parse_str`]. Was die XML-Deklaration als Kodierung nennt, zählt hier nicht, auch wenn es
    /// keine ist.
    pub fn parse_decoded(text: String) -> Result<Document, XmlError> {
        let mut parser = Parser::new(text);
        parser.any_encoding = true;
        parser.run()
    }

    /// Parst eine Regeldatei. Anders als eine Rechnung darf sie eine DOCTYPE-Angabe enthalten wie das offizielle
    /// Schema für XML-Signaturen. Sie wird überlesen; ein Verweis auf eine darin erklärte Entität bleibt ein
    /// Fehler.
    pub fn parse_rule_file(bytes: &[u8]) -> Result<Document, XmlError> {
        let mut parser = Parser::new(decode(bytes)?.into_owned());
        parser.doctype_allowed = true;
        parser.run()
    }

    /// Wie [`Document::parse`], zusätzlich mit Verzeichnis der Elemente je Name (für `//name`).
    pub fn parse_indexed(bytes: &[u8]) -> Result<Document, XmlError> {
        let mut doc = Document::parse(bytes)?;
        doc.build_index();
        Ok(doc)
    }

    /// Wie [`Document::parse_indexed`], aber ohne Kommentare: Der Text davor und dahinter wird eins.
    pub fn parse_without_comments(bytes: &[u8]) -> Result<Document, XmlError> {
        let mut parser = Parser::new(decode(bytes)?.into_owned());
        parser.skip_comments = true;
        let mut doc = parser.run()?;
        doc.build_index();
        Ok(doc)
    }

    /// Verzeichnis der Elemente je Name anlegen.
    pub fn build_index(&mut self) {
        let mut starts = vec![0u32; self.names.len() + 1];
        for n in self.nodes.iter().filter(|n| n.kind == Kind::Element) {
            starts[n.name as usize + 1] += 1;
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut next = starts.clone();
        let mut list = vec![0u32; starts[starts.len() - 1] as usize];
        for (i, n) in self.nodes.iter().enumerate() {
            if n.kind == Kind::Element {
                let slot = &mut next[n.name as usize];
                list[*slot as usize] = i as u32;
                *slot += 1;
            }
        }
        self.by_name = Some((starts, list));
    }

    /// Alle Elemente mit diesem Namen in Dokumentreihenfolge, falls das Verzeichnis existiert.
    pub fn elements_named(&self, name: u32) -> Option<&[NodeId]> {
        let (starts, list) = self.by_name.as_ref()?;
        let from = starts[name as usize] as usize;
        let to = starts[name as usize + 1] as usize;
        Some(&list[from..to])
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> u32 {
        self.nodes.len() as u32
    }

    pub fn kind(&self, id: NodeId) -> Kind {
        self.nodes[id as usize].kind
    }

    pub fn is_element(&self, id: NodeId) -> bool {
        self.kind(id) == Kind::Element
    }

    /// Nummer des Namens; [`NONE`] bei Text, Kommentar und Dokument.
    pub fn name_id(&self, id: NodeId) -> u32 {
        self.nodes[id as usize].name
    }

    pub fn name(&self, name: u32) -> &Name {
        &self.names[name as usize]
    }

    /// Anzahl der verschiedenen Namen.
    pub fn name_count(&self) -> usize {
        self.names.len()
    }

    pub fn uri(&self, uri: u32) -> &str {
        &self.uris[uri as usize]
    }

    /// Anzahl der verschiedenen Namensräume; 0 ist „ohne Namensraum“.
    pub fn uri_count(&self) -> usize {
        self.uris.len()
    }

    /// Nummer eines Namens in diesem Dokument, falls er vorkommt.
    pub fn find_name(&self, ns: &str, local: &str) -> Option<u32> {
        let ns = *self.uri_index.get(ns)?;
        self.name_index[ns as usize].get(local).copied()
    }

    /// Lokaler Name („Invoice“); leer bei Text, Kommentar und Dokument.
    pub fn local_name(&self, id: NodeId) -> &str {
        match self.nodes[id as usize].name {
            NONE => "",
            n => &self.names[n as usize].local,
        }
    }

    pub fn namespace(&self, id: NodeId) -> &str {
        match self.nodes[id as usize].name {
            NONE => "",
            n => &self.uris[self.names[n as usize].ns as usize],
        }
    }

    /// Name wie in der Quelle geschrieben, mit Präfix.
    pub fn raw_name(&self, id: NodeId) -> &str {
        let n = &self.nodes[id as usize];
        let start = match n.kind {
            Kind::Element => n.pos as usize + 1,
            Kind::Attribute => n.pos as usize,
            Kind::Pi => return self.local_name(id),
            _ => return "",
        };
        let bytes = self.pool.as_bytes();
        let mut end = start;
        while end < bytes.len() && !matches!(bytes[end], b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>' | b'=') {
            end += 1;
        }
        &self.pool[start..end]
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let parent = self.nodes[id as usize].parent;
        (parent != NONE).then_some(parent)
    }

    /// Erste Nummer hinter dem Teilbaum.
    pub fn end(&self, id: NodeId) -> NodeId {
        self.nodes[id as usize].end
    }

    pub fn first_child(&self, id: NodeId) -> Option<NodeId> {
        let n = &self.nodes[id as usize];
        let first = id + 1 + u32::from(n.attrs);
        (first < n.end).then_some(first)
    }

    pub fn next_sibling(&self, id: NodeId) -> Option<NodeId> {
        let n = &self.nodes[id as usize];
        if n.kind == Kind::Attribute || n.parent == NONE {
            return None;
        }
        (n.end < self.nodes[n.parent as usize].end).then_some(n.end)
    }

    pub fn prev_sibling(&self, id: NodeId) -> Option<NodeId> {
        let prev = self.nodes[id as usize].prev;
        (prev != NONE).then_some(prev)
    }

    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children { doc: self, next: self.first_child(id) }
    }

    pub fn child_elements(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(id).filter(|&c| self.is_element(c))
    }

    /// Nummern der Attribute eines Elements.
    pub fn attributes(&self, id: NodeId) -> std::ops::Range<NodeId> {
        id + 1..id + 1 + u32::from(self.nodes[id as usize].attrs)
    }

    /// Wert eines Attributs ohne Namensraum.
    pub fn attr(&self, id: NodeId, local: &str) -> Option<&str> {
        self.attributes(id)
            .find(|&a| {
                let name = &self.names[self.nodes[a as usize].name as usize];
                name.ns == 0 && &*name.local == local
            })
            .map(|a| self.value(a))
    }

    /// Wert von Text, Attribut, Kommentar oder Verarbeitungsanweisung.
    pub fn value(&self, id: NodeId) -> &str {
        let v = self.nodes[id as usize].value;
        &self.pool[v.start as usize..v.end as usize]
    }

    /// Steht in diesem Element ein CDATA-Abschnitt? Im Baum ist er von anderem Text nicht zu unterscheiden.
    pub fn has_cdata(&self, id: NodeId) -> bool {
        let n = &self.nodes[id as usize];
        self.cdata.iter().any(|at| (n.open_end..n.close_end).contains(at))
    }

    /// Besteht dieser Text in der Quelle aus mehreren Stücken? Dazwischen liegt die Grenze eines CDATA-Abschnitts oder
    /// ein überlesener Kommentar.
    pub fn is_split(&self, id: NodeId) -> bool {
        self.split.binary_search(&id).is_ok()
    }

    /// Zeichenwert nach XPath: bei Elementen aller Text darunter.
    pub fn string_value(&self, id: NodeId) -> Cow<'_, str> {
        let n = &self.nodes[id as usize];
        if !matches!(n.kind, Kind::Root | Kind::Element) {
            return Cow::Borrowed(self.value(id));
        }
        let mut value: Cow<'_, str> = Cow::Borrowed("");
        for i in id + 1..n.end {
            if self.nodes[i as usize].kind == Kind::Text {
                if value.is_empty() {
                    value = Cow::Borrowed(self.value(i));
                } else {
                    value.to_mut().push_str(self.value(i));
                }
            }
        }
        value
    }

    /// Namensraum zu einem Präfix an dieser Stelle ("" = Standard-Namensraum).
    pub fn lookup_prefix(&self, id: NodeId, prefix: &str) -> Option<&str> {
        if prefix == "xml" {
            return Some(XML_NS);
        }
        let mut s = self.nodes[id as usize].scope;
        while s != NONE {
            let scope = &self.scopes[s as usize];
            if &*scope.prefix == prefix {
                return Some(&self.uris[scope.uri as usize]);
            }
            s = scope.parent;
        }
        prefix.is_empty().then_some("")
    }

    /// Alle an einem Element gültigen Präfixe mit ihrem Namensraum.
    pub fn namespaces(&self, id: NodeId) -> Vec<(&str, &str)> {
        let mut out: Vec<(&str, &str)> = Vec::new();
        let mut s = self.nodes[id as usize].scope;
        while s != NONE {
            let scope = &self.scopes[s as usize];
            if !out.iter().any(|(p, _)| *p == &*scope.prefix) {
                out.push((&scope.prefix, &self.uris[scope.uri as usize]));
            }
            s = scope.parent;
        }
        out
    }

    /// Nummer der Namensraum-Deklarationen; gleiche Nummer heißt gleiche Präfixe.
    pub fn scope(&self, id: NodeId) -> u32 {
        self.nodes[id as usize].scope
    }

    /// Wurzelelement.
    pub fn root_element(&self) -> NodeId {
        self.root
    }

    /// Zeile und Spalte hinter dem öffnenden Tag; dort meldet Xerces Fehler am Element.
    pub fn open_end(&self, id: NodeId) -> (u32, u32) {
        self.position(self.nodes[id as usize].open_end)
    }

    /// Zeile und Spalte hinter dem schließenden Tag; dort meldet Xerces Fehler am Inhalt.
    pub fn close_end(&self, id: NodeId) -> (u32, u32) {
        self.position(self.nodes[id as usize].close_end)
    }

    /// Zeile und Spalte des Knotens selbst.
    pub fn start(&self, id: NodeId) -> (u32, u32) {
        self.position(self.nodes[id as usize].pos)
    }

    fn position(&self, offset: u32) -> (u32, u32) {
        position(self.source().as_bytes(), offset as usize)
    }

    /// Quelltext (UTF-8, ohne BOM).
    pub fn source(&self) -> &str {
        &self.pool[..self.source_len]
    }
}

pub struct Children<'a> {
    doc: &'a Document,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let current = self.next?;
        self.next = self.doc.next_sibling(current);
        Some(current)
    }
}

/// Zeile und Spalte (ab 1) einer Stelle; Spalten zählen wie in Java UTF-16-Einheiten.
fn position(text: &[u8], offset: usize) -> (u32, u32) {
    let mut place = Place { offset: 0, line: 1, column: 1 };
    place.advance(text, offset);
    (place.line, place.column)
}

#[derive(Clone, Copy)]
struct Place {
    offset: usize,
    line: u32,
    column: u32,
}

impl Place {
    fn advance(&mut self, text: &[u8], to: usize) {
        for i in self.offset..to.min(text.len()) {
            match text[i] {
                // `\r\n` ist ein Umbruch; gezählt hat ihn schon das `\r`.
                b'\n' if i > 0 && text[i - 1] == b'\r' => self.column = 1,
                b'\n' | b'\r' => (self.line, self.column) = (self.line + 1, 1),
                // Folgebytes zählen nicht, Zeichen aus vier Bytes sind in Java zwei Einheiten.
                0x80..=0xBF => {}
                0xF0.. => self.column += 2,
                _ => self.column += 1,
            }
        }
        self.offset = to.max(self.offset);
    }
}

/// Rechnet Stellen in Zeile und Spalte um. Fragt man sie in der Reihenfolge des Dokuments ab, geht
/// der Text dafür nur einmal durch.
pub struct Locator<'a> {
    doc: &'a Document,
    place: Place,
}

impl<'a> Locator<'a> {
    pub fn new(doc: &'a Document) -> Locator<'a> {
        Locator { doc, place: Place { offset: 0, line: 1, column: 1 } }
    }

    /// Hinter dem öffnenden Tag; dort meldet Xerces Fehler am Element.
    pub fn open_end(&mut self, id: NodeId) -> (u32, u32) {
        self.find(self.doc.nodes[id as usize].open_end)
    }

    /// Hinter dem schließenden Tag; dort meldet Xerces Fehler am Inhalt.
    pub fn close_end(&mut self, id: NodeId) -> (u32, u32) {
        self.find(self.doc.nodes[id as usize].close_end)
    }

    fn find(&mut self, offset: u32) -> (u32, u32) {
        let offset = offset as usize;
        if offset < self.place.offset {
            self.place = Place { offset: 0, line: 1, column: 1 };
        }
        self.place.advance(self.doc.source().as_bytes(), offset);
        (self.place.line, self.place.column)
    }
}

pub fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// Entfernt Leerraum am Rand und verkürzt ihn innen auf einzelne Leerzeichen, wie `normalize-space()`.
pub fn collapse(text: &str) -> Cow<'_, str> {
    const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];
    let text = text.trim_matches(SPACE);
    let bytes = text.as_bytes();
    if !bytes.iter().any(|&b| b != b' ' && is_space(b)) && !bytes.windows(2).any(|w| w == b"  ") {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.split(SPACE).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" "))
}

/// Text für XML-Inhalt maskieren.
pub fn escape_text(s: &str) -> Cow<'_, str> {
    escape(s, |c| match c {
        '&' => Some("&amp;"),
        '<' => Some("&lt;"),
        '>' => Some("&gt;"),
        '\r' => Some("&#xD;"),
        _ => None,
    })
}

/// Text für einen Attributwert in doppelten Anführungszeichen maskieren.
pub fn escape_attr(s: &str) -> Cow<'_, str> {
    escape(s, |c| match c {
        '&' => Some("&amp;"),
        '<' => Some("&lt;"),
        '>' => Some("&gt;"),
        '"' => Some("&#34;"),
        '\r' => Some("&#xD;"),
        '\n' => Some("&#xA;"),
        '\t' => Some("&#x9;"),
        _ => None,
    })
}

/// Zeichen, die in XML nirgends stehen dürfen, werden zum Ersatzzeichen.
fn escape(s: &str, replacement: impl Fn(char) -> Option<&'static str>) -> Cow<'_, str> {
    let replacement = |c| match c {
        '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}' => Some("\u{fffd}"),
        _ => replacement(c),
    };
    if !s.chars().any(|c| replacement(c).is_some()) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match replacement(c) {
            Some(r) => out.push_str(r),
            None => out.push(c),
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baum_und_namen() {
        let xml = "<?xml version=\"1.0\"?>\n<a:r xmlns:a='urn:a' xmlns='urn:d' x=\"1\" a:y='2'>\
                   <b>eins</b><!--c--><b/>\n</a:r>";
        let d = Document::parse_indexed(xml.as_bytes()).unwrap();
        let r = d.root_element();
        assert_eq!((d.local_name(r), d.namespace(r), d.raw_name(r)), ("r", "urn:a", "a:r"));
        assert_eq!(d.attr(r, "x"), Some("1"));
        let attrs: Vec<_> = d.attributes(r).map(|a| (d.raw_name(a), d.namespace(a))).collect();
        assert_eq!(attrs, [("x", ""), ("a:y", "urn:a")]);
        let kids: Vec<_> = d.children(r).map(|c| (d.kind(c), d.string_value(c).into_owned())).collect();
        assert_eq!(
            kids,
            [
                (Kind::Element, "eins".into()),
                (Kind::Comment, "c".into()),
                (Kind::Element, String::new()),
                (Kind::Text, "\n".into())
            ]
        );
        let named = d.elements_named(d.find_name("urn:d", "b").unwrap()).unwrap();
        assert_eq!(named.len(), 2);
        assert_eq!(d.prev_sibling(d.prev_sibling(named[1]).unwrap()), Some(named[0]));
        assert_eq!(d.string_value(r), "eins\n");
        assert_eq!(d.lookup_prefix(named[0], "a"), Some("urn:a"));
        assert_eq!(d.lookup_prefix(named[0], "z"), None);
        assert_eq!(d.namespaces(named[0]), [("", "urn:d"), ("a", "urn:a")]);
    }

    #[test]
    fn werte() {
        let xml = "<r a='x&#10;y&amp;\n z'>a&lt;<![CDATA[<b>&amp;]]>c\r\nd&#x20AC;</r>";
        let d = Document::parse(xml.as_bytes()).unwrap();
        let r = d.root_element();
        assert_eq!(d.attr(r, "a"), Some("x\ny&  z"));
        assert_eq!(d.string_value(r), "a<<b>&amp;c\nd€");
        assert_eq!(d.children(r).count(), 1);
        let only = Document::parse(b"<r><![CDATA[x]]></r>").unwrap();
        assert_eq!(only.string_value(0), "x");
    }

    /// Text, Zahl der Kinder und ob der erste Text geteilt ist.
    #[test]
    fn mit_und_ohne_kommentare() {
        let read = |doc: Document| {
            let r = doc.root_element();
            let split = doc.children(r).find(|&c| doc.kind(c) == Kind::Text).is_some_and(|c| doc.is_split(c));
            (doc.string_value(r).into_owned(), doc.children(r).count(), split)
        };
        for (content, text, with, without) in [
            ("38<!--x-->0", "380", (3, false), (1, true)),
            ("38<!--x--><!--y&-->0", "380", (4, false), (1, true)),
            ("<!--x-->380<!--x-->", "380", (3, false), (1, false)),
            ("<!--x--><![CDATA[380]]><!--x-->", "380", (3, false), (1, false)),
            ("38<![CDATA[0]]>", "380", (1, true), (1, true)),
            ("<![CDATA[]]>380", "380", (1, true), (1, true)),
            ("3&#56;0", "380", (1, false), (1, false)),
            ("38<?x y?>0<!--x-->", "380", (4, false), (3, false)),
            (" <!--x--> <b/>\r\n<!--x-->\r\n", "  \n\n", (7, false), (3, true)),
            ("<!--x-->", "", (1, false), (0, false)),
        ] {
            let xml = format!("<?xml version='1.0'?><!--a--><r>{content}</r><!--z-->");
            assert_eq!(read(Document::parse(xml.as_bytes()).unwrap()), (text.into(), with.0, with.1), "{content}");
            let doc = Document::parse_without_comments(xml.as_bytes()).unwrap();
            assert!((0..doc.len()).all(|id| doc.kind(id) != Kind::Comment));
            assert_eq!(doc.children(Document::ROOT).count(), 1);
            assert_eq!(read(doc), (text.into(), without.0, without.1), "{content}");
        }
        for bad in ["<r>a<!--b--c--></r>", "<r>a<!--b", "<r><!--b--></r><!--", "<r>a<!--\u{1}--></r>", "<r>a<!--b-->"] {
            let found = [Document::parse(bad.as_bytes()), Document::parse_without_comments(bad.as_bytes())];
            let [Err(with), Err(without)] = found else { panic!("{bad}") };
            assert_eq!(with, without, "{bad}");
        }
    }

    #[test]
    fn leerraum() {
        for (text, want) in
            [("a b", "a b"), ("", ""), (" \n ", ""), (" a  b\t", "a b"), ("a\r\nb", "a b"), ("a\u{a0} ", "a\u{a0}")]
        {
            assert_eq!(collapse(text), want, "{text:?}");
        }
    }

    #[test]
    fn positionen_wie_xerces() {
        let d = Document::parse("<r>\n  <b x=\"ä\">1</b>\n</r>".as_bytes()).unwrap();
        let b = d.child_elements(d.root_element()).next().unwrap();
        assert_eq!(d.start(b), (2, 3));
        assert_eq!(d.open_end(b), (2, 12));
        assert_eq!(d.close_end(b), (2, 17));
    }
}
