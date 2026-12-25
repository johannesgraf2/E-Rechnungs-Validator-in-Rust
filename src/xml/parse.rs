//! Der Parser. Fehler meldet er mit Wortlaut und Stelle von Xerces; `abgleich/dokumente.tsv` enthält
//! die Beispiele dazu.

use super::decode::is_encoding_name;
use super::{Document, Kind, NONE, Name, Node, NodeId, Scope, Span, XML_NS, XmlError, is_space, position};
use crate::names::{is_name_char, is_name_start};
use memchr::{memchr, memchr2, memmem};
use std::collections::HashMap;

/// Tiefer verschachtelte Dokumente liest der Parser nicht.
const MAX_DEPTH: usize = 1000;
/// Auch das JDK hört bei so vielen Attributen an einem Element auf.
const MAX_ATTRIBUTES: usize = 10_000;
/// So viele Namensräume dürfen an einer Stelle zugleich erklärt sein; die Suche nach einem Präfix geht sie
/// alle durch.
const MAX_NAMESPACES: u32 = 500;
/// Eine Rechnung mit 20 MB hat rund eine halbe Million Knoten. Jeder braucht 48 Bytes, auch wenn er in der
/// Datei nur aus wenigen Zeichen besteht. Für die Tests genügen weniger.
const MAX_NODES: usize = if cfg!(test) { 500_000 } else { 5_000_000 };

const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

// Meldungen, die an mehreren Stellen vorkommen.
const UNFINISHED: &str = "XML document structures must start and end within the same entity.";
const NO_MARKUP: &str = "The content of elements must consist of well-formed character data or markup.";
const NO_COMMENT: &str = "Comment must start with \"<!--\".";
const NO_VERSION: &str = "The version is required in the XML declaration.";

/// Namenszeichen in ASCII, ohne Doppelpunkt.
const NAME_BYTE: [bool; 256] = {
    let mut table = [false; 256];
    let mut b = 0u8;
    while b < 128 {
        table[b as usize] = b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
        b += 1;
    }
    table
};

type Res<T> = Result<T, XmlError>;

/// Was ein Name bedeutet: gültige Deklarationen und Nummer des Namens.
type Meaning = Option<(u32, u32)>;

pub(super) struct Parser {
    text: String,
    pos: usize,
    /// Stelle des ersten Zeichens, das in XML nirgends stehen darf; bis dahin ist alles lesbar.
    invalid: usize,
    /// Werte, die nicht wörtlich in der Quelle stehen; ihre Stellen zählen hinter der Quelle weiter.
    extra: String,
    nodes: Vec<Node>,
    names: Vec<Name>,
    name_index: Vec<HashMap<Box<str>, u32>>,
    /// Je Name das Element, an dem er zuletzt als Attribut stand.
    owners: Vec<NodeId>,
    uris: Vec<Box<str>>,
    uri_index: HashMap<Box<str>, u32>,
    scopes: Vec<Scope>,
    /// Namen, wie sie in der Quelle stehen, und was sie zuletzt als Element und als Attribut bedeuteten.
    meanings: HashMap<Box<str>, [Meaning; 2]>,
    /// Attribute des Elements, das gerade gelesen wird: Name und Wert.
    attributes: Vec<(Span, Span)>,
    /// Siehe [`Document::parse_decoded`].
    pub(super) any_encoding: bool,
    /// Siehe [`Document::parse_rule_file`].
    pub(super) doctype_allowed: bool,
    /// Siehe [`Document::parse_without_comments`].
    pub(super) skip_comments: bool,
    cdata: Vec<u32>,
    split: Vec<NodeId>,
}

impl Parser {
    pub(super) fn new(text: String) -> Parser {
        Parser {
            invalid: first_invalid(&text),
            nodes: Vec::with_capacity((text.len() / 24 + 16).min(MAX_NODES)),
            text,
            pos: 0,
            extra: String::new(),
            names: Vec::new(),
            name_index: vec![HashMap::new(), HashMap::new()],
            owners: Vec::new(),
            uris: vec!["".into(), XML_NS.into()],
            uri_index: HashMap::from([("".into(), 0), (XML_NS.into(), 1)]),
            scopes: Vec::new(),
            meanings: HashMap::new(),
            attributes: Vec::new(),
            any_encoding: false,
            doctype_allowed: false,
            skip_comments: false,
            cdata: Vec::new(),
            split: Vec::new(),
        }
    }

    pub(super) fn run(mut self) -> Res<Document> {
        if self.text.len() > (u32::MAX / 4) as usize {
            return Err(XmlError::unsupported("Die Datei ist zu groß."));
        }
        self.push(Kind::Root, NONE, NONE, 0, Span::default(), NONE)?;
        if self.starts("<?xml") && self.bytes().get(5).copied().is_some_and(is_space) {
            self.declaration()?;
        }
        let mut last = NONE;
        let mut root = None;
        loop {
            self.skip_space();
            let rest = &self.text[self.pos..];
            if rest.is_empty() {
                break;
            } else if rest.starts_with("<?") || rest.starts_with("<!--") {
                last = self.misc(Document::ROOT, last)?;
            } else if root.is_some() {
                return self.misplaced(true);
            } else if rest.starts_with("<!DOCTYPE") {
                self.doctype()?;
            } else if rest.strip_prefix('<').is_some_and(|name| !name_with_colons(name).is_empty()) {
                last = self.tree(last)?;
                root = Some(last);
            } else {
                return self.misplaced(false);
            }
        }
        let Some(root) = root else { return self.fail(self.text.len(), "Premature end of file.") };
        self.nodes[0].end = self.nodes.len() as u32;
        let source_len = self.text.len();
        let mut pool = self.text;
        pool.push_str(&self.extra);
        Ok(Document {
            pool,
            source_len,
            nodes: self.nodes,
            root,
            names: self.names,
            name_index: self.name_index,
            uris: self.uris,
            uri_index: self.uri_index,
            scopes: self.scopes,
            by_name: None,
            cdata: self.cdata,
            split: self.split,
        })
    }

    fn fail<T>(&self, at: usize, message: impl Into<String>) -> Res<T> {
        Err(XmlError::malformed(message, position(self.bytes(), at)))
    }

    /// Wie [`Parser::fail`]; endet die Datei schon vor dieser Stelle, meldet Xerces nur das.
    fn expected<T>(&self, at: usize, message: impl Into<String>) -> Res<T> {
        if at < self.text.len() { self.fail(at, message) } else { self.fail(self.text.len(), UNFINISHED) }
    }

    fn invalid_char<T>(&self, place: &str) -> Res<T> {
        let code = self.text[self.invalid..].chars().next().map_or(0, u32::from);
        self.fail(self.invalid, format!("An invalid XML character (Unicode: 0x{code:x}) was found in {place}."))
    }

    /// Vor oder hinter dem Wurzelelement steht etwas, das dort nicht hingehört.
    fn misplaced<T>(&self, root_seen: bool) -> Res<T> {
        let (side, section) = if root_seen { ("following", "trailing section") } else { ("preceding", "prolog") };
        let markup = format!("The markup in the document {side} the root element must be well-formed.");
        let at = self.pos;
        match &self.bytes()[at..] {
            [b'<', b'!', ..] if root_seen => self.fail(at + 2, NO_COMMENT),
            [b'<', b'!', b'-', ..] => self.expected(at + 3, NO_COMMENT),
            [b'<', b'!', ..] => self.expected(at + 2, markup),
            [b'<', b'/', ..] if root_seen => self.fail(at + 2, markup),
            [b'<', ..] => self.expected(at + 1, markup),
            [b'&', ..] if !root_seen => self.fail(at + 1, "Reference is not allowed in prolog."),
            _ => self.fail(at, format!("Content is not allowed in {section}.")),
        }
    }

    fn bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes().get(self.pos).copied()
    }

    fn starts(&self, s: &str) -> bool {
        self.bytes()[self.pos..].starts_with(s.as_bytes())
    }

    fn skip_space(&mut self) -> bool {
        let from = self.pos;
        while self.peek().is_some_and(is_space) {
            self.pos += 1;
        }
        self.pos > from
    }

    /// Nächste Stelle mit diesem Text, sonst das Ende der Datei.
    fn find(&self, from: usize, text: &str) -> usize {
        memmem::find(&self.bytes()[from..], text.as_bytes()).map_or(self.text.len(), |i| from + i)
    }

    fn span(&self, s: Span) -> &str {
        let (from, to) = (s.start as usize, s.end as usize);
        match from.checked_sub(self.text.len()) {
            Some(off) if to > from => &self.extra[off..to - self.text.len()],
            _ => &self.text[from..to],
        }
    }

    /// `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>`; die Kodierung ist schon ausgewertet.
    fn declaration(&mut self) -> Res<()> {
        const NAMES: [&str; 3] = ["version", "encoding", "standalone"];
        self.pos += 5;
        // So viele der drei Angaben sind erledigt; die zweite darf fehlen.
        let mut done = 0;
        loop {
            let spaced = self.skip_space();
            if self.peek() == Some(b'?') {
                break;
            }
            let Some(i) = NAMES.iter().position(|name| self.starts(name)) else {
                return self.expected(self.pos, "A pseudo attribute name is expected.");
            };
            let name = NAMES[i];
            self.pos += name.len();
            let quote = self.quote(
                |_| format!("The ' = ' character must follow \"{name}\" in the XML declaration."),
                |_| format!("The value following \"{name}\" in the XML declaration must be a quoted string."),
            )?;
            let from = self.pos;
            let Some(len) = memchr(quote, &self.bytes()[from..]) else {
                return self.fail(self.text.len(), UNFINISHED);
            };
            self.pos += len + 1;
            let value = &self.text[from..from + len];
            let wrong = match (done, i) {
                (0, 1..) => NO_VERSION.into(),
                (1, 0) => "The encoding declaration is required in the text declaration.".into(),
                (2, 0 | 1) => "The standalone name in XML declaration may be misspelled.".into(),
                (3, _) => "No more pseudo attributes are allowed.".into(),
                _ if !spaced => {
                    "White space is required before the encoding pseudo attribute in the XML declaration.".into()
                }
                // Dort gelten andere Zeichen als erlaubt, als Zeilenende und als Teil eines Namens.
                (_, 0) if value == "1.1" => return Err(XmlError::unsupported("XML 1.1 wird nicht unterstützt.")),
                (_, 0) if value != "1.0" => {
                    format!("XML version \"{value}\" is not supported, only XML 1.0 is supported.")
                }
                (_, 1) if !self.any_encoding && !is_encoding_name(value) => {
                    format!("Invalid encoding name \"{value}\".")
                }
                (_, 2) if !matches!(value, "yes" | "no") => {
                    format!("The standalone document declaration value must be \"yes\" or \"no\", not \"{value}\".")
                }
                _ => {
                    done = i + 1;
                    continue;
                }
            };
            return self.fail(self.pos, wrong);
        }
        if done == 0 {
            return self.fail(self.pos, NO_VERSION);
        }
        self.pos += 1;
        if self.peek() != Some(b'>') {
            return self.expected(self.pos, "The XML declaration must end with \"?>\".");
        }
        self.pos += 1;
        Ok(())
    }

    /// Überliest `<!DOCTYPE … [ … ]>`, ohne etwas davon auszuwerten.
    fn doctype(&mut self) -> Res<()> {
        if !self.doctype_allowed {
            let feature = "http://apache.org/xml/features/disallow-doctype-decl";
            return self.fail(self.pos, format!("DOCTYPE is disallowed when the feature \"{feature}\" set to true."));
        }
        let mut depth = 0u32;
        while let Some(b) = self.peek() {
            let closing = match b {
                b'"' => "\"",
                b'\'' => "'",
                b'<' if self.starts("<!--") => "-->",
                _ => "",
            };
            if !closing.is_empty() {
                self.pos = (self.find(self.pos + 1, closing) + closing.len()).min(self.text.len());
                continue;
            }
            self.pos += 1;
            match b {
                b'<' | b'[' => depth += 1,
                b'>' | b']' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return Ok(());
            }
        }
        self.fail(self.pos, UNFINISHED)
    }

    fn push(&mut self, kind: Kind, name: u32, parent: u32, pos: usize, value: Span, prev: u32) -> Res<NodeId> {
        if self.nodes.len() == MAX_NODES {
            return Err(XmlError::unsupported("Die Datei hat zu viele Elemente und Attribute."));
        }
        let id = self.nodes.len() as u32;
        self.nodes.push(Node {
            kind,
            attrs: 0,
            name,
            parent,
            prev,
            end: id + 1,
            value,
            pos: pos as u32,
            open_end: pos as u32,
            close_end: pos as u32,
            scope: if parent == NONE { NONE } else { self.nodes[parent as usize].scope },
        });
        Ok(id)
    }

    /// Überliest einen Kommentar und liefert die Stelle hinter seinem Text.
    fn comment(&mut self) -> Res<usize> {
        let to = self.find(self.pos + 4, "--");
        if self.invalid < to {
            return self.invalid_char("the comment");
        }
        if self.bytes().get(to + 2) != Some(&b'>') {
            return self.expected(to + 2, "The string \"--\" is not permitted within comments.");
        }
        self.pos = to + 3;
        Ok(to)
    }

    /// Kommentar oder Verarbeitungsanweisung.
    fn misc(&mut self, parent: NodeId, prev: u32) -> Res<NodeId> {
        let start = self.pos;
        if self.starts("<!--") {
            let to = self.comment()?;
            if self.skip_comments {
                return Ok(prev);
            }
            let value = self.normalized(start + 4, to, false)?;
            return self.push(Kind::Comment, NONE, parent, start, value, prev);
        }
        let from = start + 2;
        let target = name_with_colons(&self.text[from..]).to_string();
        if target.is_empty() {
            return self.expected(from, "The processing instruction must begin with the name of the target.");
        }
        self.pos += 2 + target.len();
        if target.eq_ignore_ascii_case("xml") {
            return self.fail(self.pos, "The processing instruction target matching \"[xX][mM][lL]\" is not allowed.");
        }
        let to = self.find(self.pos, "?>");
        if !self.skip_space() && self.pos != to {
            let message = "White space is required between the processing instruction target and data.";
            return self.expected(self.pos, message);
        }
        if self.invalid < to {
            return self.invalid_char("the processing instruction");
        }
        if to == self.text.len() {
            return self.fail(to, UNFINISHED);
        }
        let value = self.normalized(self.pos, to, false)?;
        self.pos = to + 2;
        let name = self.intern(0, &target);
        self.push(Kind::Pi, name, parent, start, value, prev)
    }

    /// Name eines Elements oder Attributs, ohne oder mit einem Präfix. Beginnt hier keiner, liefert
    /// `missing` die Meldung.
    fn name(&mut self, missing: impl Fn(&Self) -> String) -> Res<Span> {
        let from = self.pos;
        if self.peek() == Some(b':') {
            // Die Regeln für Namensräume verbieten einen leeren Präfix, Xerces liest aber darüber hinweg.
            return Err(XmlError::unsupported("Ein Name beginnt mit einem Doppelpunkt."));
        }
        if !self.text[from..].starts_with(is_name_start) {
            return self.expected(from, missing(self));
        }
        let mut to = self.name_end(from);
        if self.bytes().get(to) == Some(&b':') {
            let local = to + 1;
            to = self.name_end(local);
            if !self.text[local..].starts_with(is_name_start) {
                let name = &self.text[from..to];
                let rule = "QName::=(NCName:)?NCName";
                return self
                    .fail(to, format!("Element or attribute \"{name}\" do not match QName production: {rule}."));
            }
        }
        self.pos = to;
        Ok(Span { start: from as u32, end: to as u32 })
    }

    /// Ende der Namenszeichen ab dieser Stelle, ohne Doppelpunkt.
    fn name_end(&self, from: usize) -> usize {
        let bytes = self.bytes();
        let mut to = from;
        while bytes.get(to).is_some_and(|&b| NAME_BYTE[b as usize]) {
            to += 1;
        }
        if bytes.get(to).is_some_and(|b| !b.is_ascii()) {
            let rest = &self.text[to..];
            to += rest.find(|c| !is_name_char(c)).unwrap_or(rest.len());
        }
        to
    }

    fn intern(&mut self, ns: u32, local: &str) -> u32 {
        let index = &mut self.name_index[ns as usize];
        if let Some(&id) = index.get(local) {
            return id;
        }
        let id = self.names.len() as u32;
        self.names.push(Name { ns, local: local.into() });
        self.owners.push(NONE);
        index.insert(local.into(), id);
        id
    }

    fn intern_uri(&mut self, uri: &str) -> u32 {
        if let Some(&id) = self.uri_index.get(uri) {
            return id;
        }
        let id = self.uris.len() as u32;
        self.uris.push(uri.into());
        self.uri_index.insert(uri.into(), id);
        self.name_index.push(HashMap::new());
        id
    }

    /// Nummer eines Namens; `None`, wenn sein Präfix nicht erklärt ist.
    fn resolve(&mut self, scope: u32, name: Span, attribute: bool) -> Option<u32> {
        let raw = &self.text[name.start as usize..name.end as usize];
        if let Some(known) = self.meanings.get(raw)
            && let Some((known_scope, id)) = known[usize::from(attribute)]
            && known_scope == scope
        {
            return Some(id);
        }
        let raw = raw.to_string();
        let (prefix, local) = raw.split_once(':').unwrap_or(("", &raw));
        let uri = match prefix {
            "xml" => 1,
            "" if attribute => 0,
            "" => self.declared(scope, "").unwrap_or(0),
            _ => self.declared(scope, prefix)?,
        };
        let id = self.intern(uri, local);
        self.meanings.entry(raw.into()).or_default()[usize::from(attribute)] = Some((scope, id));
        Some(id)
    }

    /// Namensraum, für den ein Präfix an dieser Stelle steht.
    fn declared(&self, mut scope: u32, prefix: &str) -> Option<u32> {
        while scope != NONE {
            let declaration = &self.scopes[scope as usize];
            if &*declaration.prefix == prefix {
                return Some(declaration.uri);
            }
            scope = declaration.parent;
        }
        None
    }

    /// Wurzelelement mit allem darunter; ohne Rekursion.
    fn tree(&mut self, prev: u32) -> Res<NodeId> {
        // Offene Elemente: (Knoten, letztes Kind, Name in der Quelle)
        let mut open: Vec<(NodeId, u32, Span)> = Vec::new();
        let (root, closed, name) = self.open_tag(Document::ROOT, prev)?;
        if closed {
            return Ok(root);
        }
        open.push((root, NONE, name));
        while let Some(&(current, last, name)) = open.last() {
            let mut child = self.text_node(current, last)?;
            if child == NONE {
                match self.bytes().get(self.pos + 1) {
                    Some(b'/') => {
                        self.close_tag(current, name)?;
                        open.pop();
                        child = current;
                    }
                    Some(b'?') => child = self.misc(current, last)?,
                    Some(b'!') if self.starts("<!--") => child = self.misc(current, last)?,
                    Some(b'!') if self.starts("<!-") => return self.expected(self.pos + 3, NO_COMMENT),
                    Some(b'!') => return self.expected(self.pos + 2, NO_MARKUP),
                    _ => {
                        if open.len() >= MAX_DEPTH {
                            let message = format!("Mehr als {MAX_DEPTH} verschachtelte Elemente.");
                            return Err(XmlError::unsupported(message));
                        }
                        let (id, closed, name) = self.open_tag(current, last)?;
                        if !closed {
                            open.push((id, NONE, name));
                            continue;
                        }
                        child = id;
                    }
                }
            }
            if let Some(parent) = open.last_mut() {
                parent.1 = child;
            }
        }
        Ok(root)
    }

    fn close_tag(&mut self, id: NodeId, name: Span) -> Res<()> {
        let from = self.pos + 2;
        let raw = self.span(name);
        if !self.text[from..].starts_with(raw) {
            return self.fail(from, unmatched(raw));
        }
        self.pos = from + raw.len();
        self.skip_space();
        if self.peek() != Some(b'>') {
            let name = self.span(name);
            return self
                .expected(self.pos, format!("The end-tag for element type \"{name}\" must end with a '>' delimiter."));
        }
        self.pos += 1;
        let end = self.nodes.len() as u32;
        let node = &mut self.nodes[id as usize];
        node.end = end;
        node.close_end = self.pos as u32;
        Ok(())
    }

    /// Öffnendes Tag; liefert Knoten, „schon geschlossen“ (`<a/>`) und den Namen in der Quelle.
    fn open_tag(&mut self, parent: NodeId, prev: u32) -> Res<(NodeId, bool, Span)> {
        let start = self.pos;
        self.pos += 1;
        let element = self.name(|_| NO_MARKUP.into())?;
        let incomplete = |parser: &Self| {
            let name = parser.span(element);
            format!("Element type \"{name}\" must be followed by either attribute specifications, \">\" or \"/>\".")
        };
        let id = self.push(Kind::Element, NONE, parent, start, Span::default(), prev)?;
        let mut scope = self.nodes[id as usize].scope;
        let first_scope = self.scopes.len();
        let mut attributes = std::mem::take(&mut self.attributes);
        attributes.clear();
        let closed = loop {
            let spaced = self.skip_space();
            match self.peek() {
                Some(b'>') => {
                    self.pos += 1;
                    break false;
                }
                Some(b'/') if self.bytes().get(self.pos + 1) == Some(&b'>') => {
                    self.pos += 2;
                    break true;
                }
                Some(b'/') => return self.expected(self.pos + 1, incomplete(self)),
                Some(_) if spaced => {}
                _ => return self.expected(self.pos, incomplete(self)),
            }
            let name = self.name(incomplete)?;
            let value = self.attribute_value(element, name)?;
            let prefix: Box<str> = match self.span(name).strip_prefix("xmlns") {
                Some("") => "".into(),
                Some(rest) if rest.starts_with(':') => rest[1..].into(),
                _ => {
                    attributes.push((name, value));
                    continue;
                }
            };
            let uri = self.declared_uri(&prefix, value)?;
            if self.scopes[first_scope..].iter().any(|s| s.prefix == prefix) {
                return self.fail(self.pos, repeated(self.span(name), "", self.span(element)));
            }
            let count = self.scopes.get(scope as usize).map_or(0, |parent| parent.count) + 1;
            if count > MAX_NAMESPACES {
                let message = format!("Mehr als {MAX_NAMESPACES} Namensräume an einer Stelle.");
                return Err(XmlError::unsupported(message));
            }
            self.scopes.push(Scope { parent: scope, count, prefix, uri });
            scope = self.scopes.len() as u32 - 1;
        };
        if attributes.len() > MAX_ATTRIBUTES {
            return Err(XmlError::unsupported(format!("Mehr als {MAX_ATTRIBUTES} Attribute an einem Element.")));
        }
        let Some(name) = self.resolve(scope, element, false) else {
            let raw = self.span(element);
            let message = match prefix(raw) {
                "xmlns" => format!("Element \"{raw}\" cannot have \"xmlns\" as its prefix."),
                prefix => format!("The prefix \"{prefix}\" for element \"{raw}\" is not bound."),
            };
            return self.fail(self.pos, message);
        };
        for &(name, value) in &attributes {
            let Some(number) = self.resolve(scope, name, true) else {
                let (raw, element) = (self.span(name), self.span(element));
                let message = format!(
                    "The prefix \"{}\" for attribute \"{raw}\" associated with an element type \"{element}\" is not \
                     bound.",
                    prefix(raw)
                );
                return self.fail(self.pos, message);
            };
            let attribute = self.push(Kind::Attribute, number, id, name.start as usize, value, NONE)?;
            self.nodes[attribute as usize].scope = scope;
        }
        for attribute in &self.nodes[id as usize + 1..] {
            if std::mem::replace(&mut self.owners[attribute.name as usize], id) == id {
                let name = &self.names[attribute.name as usize];
                return self.fail(self.pos, repeated(&name.local, &self.uris[name.ns as usize], self.span(element)));
            }
        }
        let end = self.nodes.len() as u32;
        let node = &mut self.nodes[id as usize];
        node.name = name;
        node.scope = scope;
        node.attrs = attributes.len() as u16;
        node.end = end;
        node.open_end = self.pos as u32;
        node.close_end = self.pos as u32;
        self.attributes = attributes;
        Ok((id, closed, element))
    }

    /// Überliest `=` und das öffnende Anführungszeichen. Fehlt eines, liefern die Funktionen die Meldung.
    fn quote(&mut self, no_equals: impl Fn(&Self) -> String, no_quote: impl Fn(&Self) -> String) -> Res<u8> {
        self.skip_space();
        if self.peek() != Some(b'=') {
            return self.expected(self.pos, no_equals(self));
        }
        self.pos += 1;
        self.skip_space();
        match self.peek() {
            Some(quote @ (b'"' | b'\'')) => {
                self.pos += 1;
                Ok(quote)
            }
            _ => self.expected(self.pos, no_quote(self)),
        }
    }

    /// Wert eines Attributs samt `=` davor.
    fn attribute_value(&mut self, element: Span, name: Span) -> Res<Span> {
        let quote = self.quote(
            |p| {
                let (name, element) = (p.span(name), p.span(element));
                format!(
                    "Attribute name \"{name}\" associated with an element type \"{element}\" must be followed by the \
                     ' = ' character."
                )
            },
            |p| {
                let (name, element) = (p.span(name), p.span(element));
                format!(
                    "Open quote is expected for attribute \"{name}\" associated with an  element type  \"{element}\"."
                )
            },
        )?;
        let from = self.pos;
        let to = memchr2(quote, b'<', &self.bytes()[from..]).map_or(self.text.len(), |i| from + i);
        if self.invalid < to || self.bytes().get(to) != Some(&quote) {
            // Xerces liest der Reihe nach; ein falscher Verweis davor zählt zuerst.
            self.expand(from, to.min(self.invalid), true, true, &mut String::new())?;
            let (name, element) = (self.span(name), self.span(element));
            if self.invalid < to {
                return self.invalid_char(&format!("the value of attribute \"{name}\" and element is \"{element}\""));
            }
            let message = format!(
                "The value of attribute \"{name}\" associated with an element type \"{element}\" must not contain the \
                 '<' character."
            );
            return self.expected(to, message);
        }
        self.pos = to + 1;
        self.normalized(from, to, true)
    }

    /// Namensraum aus `xmlns="…"` oder `xmlns:p="…"`.
    fn declared_uri(&mut self, prefix: &str, value: Span) -> Res<u32> {
        let uri = self.span(value).to_string();
        let message = if prefix == "xmlns" || uri == XMLNS_NS {
            "The prefix \"xmlns\" cannot be bound to any namespace explicitly; neither can the namespace for \
             \"xmlns\" be bound to any prefix explicitly."
        } else if (prefix == "xml") != (uri == XML_NS) {
            "The prefix \"xml\" cannot be bound to any namespace other than its usual namespace; neither can the \
             namespace for \"xml\" be bound to any prefix other than \"xml\"."
        } else if uri.is_empty() && !prefix.is_empty() {
            let name = format!("xmlns:{prefix}");
            return self.fail(
                self.pos,
                format!(
                    "The value of the attribute \"{name}\" is invalid. Prefixed namespace bindings may not be empty."
                ),
            );
        } else {
            return Ok(self.intern_uri(&uri));
        };
        self.fail(self.pos, message)
    }

    /// Text bis zum nächsten Tag; CDATA-Abschnitte und Zeichenverweise gehören dazu.
    fn text_node(&mut self, parent: NodeId, prev: u32) -> Res<NodeId> {
        let (mut start, mut pieces) = (self.pos, 0);
        // Erster Abschnitt, solange er wörtlich in der Quelle steht, sonst der gesammelte Text.
        let mut single = Span::default();
        let mut joined: Option<String> = None;
        loop {
            let tag = self.peek() == Some(b'<');
            if tag && self.skip_comments && self.starts("<!--") {
                self.comment()?;
                if pieces == 0 {
                    start = self.pos;
                }
                continue;
            }
            let cdata = tag && self.starts("<![CDATA[");
            if tag && !cdata {
                break;
            }
            pieces += 1;
            let end = self.text.len();
            let from = if cdata { self.pos + 9 } else { self.pos };
            let to = if cdata {
                self.find(from, "]]>")
            } else {
                memchr(b'<', &self.bytes()[from..]).map_or(end, |i| from + i)
            };
            if cdata {
                self.cdata.push(self.pos as u32);
            }
            let raw = &self.bytes()[from..to];
            let mark = if cdata || memchr(b']', raw).is_none() { None } else { memmem::find(raw, b"]]>") };
            if to == end || mark.is_some() || self.invalid < to {
                let stop = mark.map_or(to, |i| from + i).min(self.invalid);
                self.expand(from, stop, false, !cdata, &mut String::new())?;
                return if stop == self.invalid {
                    self.invalid_char(if cdata { "the CDATA section" } else { "the element content of the document" })
                } else if mark.is_some() {
                    let message = "The character sequence \"]]>\" must not appear in content unless used to mark the \
                                   end of a CDATA section.";
                    self.fail(stop + 3, message)
                } else {
                    self.fail(end, UNFINISHED)
                };
            }
            self.pos = if cdata { to + 3 } else { to };
            let raw = &self.bytes()[from..to];
            let plain = memchr(b'\r', raw).is_none() && (cdata || memchr(b'&', raw).is_none());
            if plain && joined.is_none() && single.start == single.end {
                single = Span { start: from as u32, end: to as u32 };
                continue;
            }
            let mut out = joined.take().unwrap_or_else(|| self.span(single).to_string());
            self.expand(from, to, false, !cdata, &mut out)?;
            joined = Some(out);
        }
        let value = match joined {
            Some(joined) => self.store(&joined),
            None => single,
        };
        if value.start == value.end {
            return Ok(NONE);
        }
        let id = self.push(Kind::Text, NONE, parent, start, value, prev)?;
        if pieces > 1 {
            self.split.push(id);
        }
        Ok(id)
    }

    fn store(&mut self, value: &str) -> Span {
        let start = self.text.len() + self.extra.len();
        self.extra.push_str(value);
        Span { start: start as u32, end: (start + value.len()) as u32 }
    }

    /// Wert mit vereinheitlichten Zeilenenden, bei Attributen auch mit aufgelösten Verweisen.
    fn normalized(&mut self, from: usize, to: usize, attribute: bool) -> Res<Span> {
        let raw = &self.bytes()[from..to];
        if !raw.iter().any(|&b| b == b'\r' || (attribute && matches!(b, b'&' | b'\n' | b'\t'))) {
            return Ok(Span { start: from as u32, end: to as u32 });
        }
        let mut out = String::with_capacity(to - from);
        self.expand(from, to, attribute, attribute, &mut out)?;
        Ok(self.store(&out))
    }

    /// Hängt einen Abschnitt an `out` an, mit vereinheitlichten Zeilenenden und aufgelösten Verweisen.
    fn expand(&self, from: usize, to: usize, attribute: bool, references: bool, out: &mut String) -> Res<()> {
        let bytes = self.bytes();
        let mut i = from;
        while i < to {
            match bytes[i] {
                b'\r' => {
                    out.push(if attribute { ' ' } else { '\n' });
                    i += if bytes.get(i + 1) == Some(&b'\n') { 2 } else { 1 };
                }
                b'\n' | b'\t' if attribute => {
                    out.push(' ');
                    i += 1;
                }
                b'&' if references => {
                    let (c, end) = self.reference(i + 1, to)?;
                    out.push(c);
                    i = end;
                }
                _ => {
                    let mut end = i + 1;
                    while end < to && !matches!(bytes[end], b'\r' | b'&' | b'\n' | b'\t') {
                        end += 1;
                    }
                    out.push_str(&self.text[i..end]);
                    i = end;
                }
            }
        }
        Ok(())
    }

    /// Zeichenverweis (`&#228;`, `&#xE4;`) oder vordefinierte Entität. Beginnt hinter dem `&` und
    /// liefert das Zeichen und die Stelle hinter dem Semikolon.
    fn reference(&self, from: usize, to: usize) -> Res<(char, usize)> {
        let text = &self.text[from..to];
        let Some(number) = text.strip_prefix('#') else {
            let name = name_with_colons(text);
            let end = from + name.len();
            if name.is_empty() {
                return self.expected(end, "The entity name must immediately follow the '&' in the entity reference.");
            }
            if !text[name.len()..].starts_with(';') {
                return self
                    .expected(end, format!("The reference to entity \"{name}\" must end with the ';' delimiter."));
            }
            let c = match name {
                "lt" => '<',
                "gt" => '>',
                "amp" => '&',
                "quot" => '"',
                "apos" => '\'',
                _ => return self.fail(end + 1, format!("The entity \"{name}\" was referenced, but not declared.")),
            };
            return Ok((c, end + 1));
        };
        let (kind, mark, radix) =
            if number.starts_with('x') { ("hexadecimal", "#x", 16) } else { ("decimal", "#", 10) };
        let digits = &text[mark.len()..];
        let digits = &digits[..digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len())];
        let end = from + mark.len() + digits.len();
        if digits.is_empty() {
            let message =
                format!("A {kind} representation must immediately follow the \"&{mark}\" in a character reference.");
            return self.expected(end, message);
        }
        if !self.text[end..to].starts_with(';') {
            return self.expected(end, "The character reference must end with the ';' delimiter.");
        }
        let code = u32::from_str_radix(digits, radix).ok().and_then(char::from_u32);
        match code.filter(|&c| is_xml_char(c)) {
            Some(c) => Ok((c, end + 1)),
            None => self.fail(end + 1, format!("Character reference \"&{mark}{digits}\" is an invalid XML character.")),
        }
    }
}

fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn first_invalid(text: &str) -> usize {
    // U+FFFE und U+FFFF beginnen in UTF-8 mit EF.
    let suspicious = |b: u8| ((b < 0x20) & (b != b'\t') & (b != b'\n') & (b != b'\r')) | (b == 0xEF);
    if !text.bytes().fold(false, |found, b| found | suspicious(b)) {
        return usize::MAX;
    }
    text.char_indices().find(|&(_, c)| !is_xml_char(c)).map_or(usize::MAX, |(i, _)| i)
}

/// Name am Anfang des Textes; Doppelpunkte gehören dazu. Leer, wenn dort keiner beginnt.
fn name_with_colons(text: &str) -> &str {
    if !text.starts_with(|c| c == ':' || is_name_start(c)) {
        return "";
    }
    &text[..text.find(|c| c != ':' && !is_name_char(c)).unwrap_or(text.len())]
}

fn prefix(name: &str) -> &str {
    name.split_once(':').map_or("", |(prefix, _)| prefix)
}

fn unmatched(name: &str) -> String {
    format!("The element type \"{name}\" must be terminated by the matching end-tag \"</{name}>\".")
}

fn repeated(attribute: &str, uri: &str, element: &str) -> String {
    let bound = if uri.is_empty() { String::new() } else { format!(" bound to namespace \"{uri}\"") };
    format!("Attribute \"{attribute}\"{bound} was already specified for element \"{element}\".")
}

#[cfg(test)]
mod tests {
    use super::super::Document;
    use super::*;
    use std::time::{Duration, Instant};

    const EXAMPLES: &str = include_str!("../../abgleich/dokumente.tsv");

    /// Hier weicht der Parser bewusst von Xerces ab.
    const DIFFERENT: [&str; 8] = [
        // Beides liest er nicht.
        "<?xml version=\"1.1\"?><r/>",
        "<:a/>",
        // Statt des Attributs nennt Xerces ein internes Objekt.
        "<r xmlns:a=\"u\"><a:b xmlns:a=\"\"/></r>",
        // Nach einem Wagenrücklauf ohne Zeilenvorschub zählt Xerces die Spalte um eins zu niedrig.
        "<r>\\r\\n<s>\\r</r>",
        // In der Deklaration nennt Xerces teils keine oder eine ungenaue Stelle.
        "<?xml ",
        "<?xml?><r/>",
        "<?xml version= 1.0?><r/>",
        "<?xml version=\"1.0\" encoding=\"UTF 8\"?><r/>",
    ];

    fn outcome(xml: &str) -> String {
        match Document::parse_str(xml.to_string()) {
            Ok(_) => "gültig".into(),
            Err(e) => format!("{}:{} {}", e.line, e.column, e.message),
        }
    }

    /// Setzt `\n`, `\t`, `\r`, `\\` und `\u{…}` um.
    fn unescape(text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('\\') {
            out.push_str(before);
            let (c, len) = match after.as_bytes()[0] {
                b'n' => ('\n', 1),
                b't' => ('\t', 1),
                b'r' => ('\r', 1),
                b'u' => (char::from_u32(u32::from_str_radix(&after[1..5], 16).unwrap()).unwrap(), 5),
                _ => ('\\', 1),
            };
            out.push(c);
            rest = &after[len..];
        }
        out + rest
    }

    #[test]
    fn meldet_fehler_wie_xerces() {
        let mut wrong = Vec::new();
        for line in EXAMPLES.lines() {
            let (xml, want) = line.split_once('\t').unwrap();
            let have = outcome(&unescape(xml));
            if (have == want) == DIFFERENT.contains(&xml) {
                wrong.push(format!("{xml}\n    Xerces: {want}\n    hier:   {have}"));
            }
        }
        assert!(wrong.is_empty(), "{} Abweichungen:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn grenzen_sind_kein_fehler_in_der_datei() {
        let deep = "<a>".repeat(MAX_DEPTH + 1) + &"</a>".repeat(MAX_DEPTH + 1);
        assert!(!Document::parse_str(deep).unwrap_err().malformed);
        let many: String = (0..=MAX_ATTRIBUTES).map(|i| format!(" a{i}=''")).collect();
        assert!(!Document::parse_str(format!("<a{many}/>")).unwrap_err().malformed);
        assert!(!Document::parse_str(format!("<a>{}</a>", "<b/>".repeat(MAX_NODES))).unwrap_err().malformed);
    }

    #[test]
    fn ungewohntes_ist_kein_fehler_in_der_datei() {
        for xml in ["<?xml version='1.1'?><r>&#1;</r>", "<:a/>", "<r><:a/></r>", "<r b='' :a=''/>"] {
            assert!(!Document::parse_str(xml.into()).unwrap_err().malformed, "{xml}");
        }
        assert!(Document::parse_str("<?xml version='1.2'?><r/>".into()).unwrap_err().malformed);
    }

    /// Die Deklarationen aller offenen Elemente zählen zusammen.
    #[test]
    fn begrenzt_die_namensraeume_an_einer_stelle() {
        let declare = |from: u32, to: u32| (from..to).map(|i| format!(" xmlns:p{i}='u{i}'")).collect::<String>();
        let nested =
            |more: u32| format!("<a{}><b{}/><b{}/></a>", declare(0, 300), declare(300, 500 + more), declare(0, 200));
        let doc = Document::parse_str(nested(0)).unwrap();
        assert_eq!(doc.lookup_prefix(doc.root_element() + 1, "p499"), Some("u499"));
        assert!(!Document::parse_str(nested(1)).unwrap_err().malformed);
    }

    /// Eine Suche, die für jeden Eintrag alle anderen durchgeht, braucht bei diesen Mengen Minuten.
    #[test]
    fn viele_namen_kosten_wenig() {
        let start = Instant::now();
        let elements: String = (0..60_000).map(|i| format!("<e{i} xmlns='u{i}'/>")).collect();
        let doc = Document::parse_str(format!("<a>{elements}</a>")).unwrap();
        assert!((0..60_000).all(|i| doc.find_name(&format!("u{i}"), &format!("e{i}")).is_some()));
        let attributes: String = (0..9_999).map(|i| format!(" a{i}=''")).collect();
        let elements = format!("<b{attributes}/>").repeat(20) + &format!("<b{attributes} a5=''/>");
        assert!(outcome(&format!("<a>{elements}</a>")).ends_with("\"a5\" was already specified for element \"b\"."));
        assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    }

    /// Für FNV-1a, einen verbreiteten schnellen Streuwert, sind alle diese Namen gleich. Jeden neuen mit allen
    /// anderen zu vergleichen, dauert Minuten.
    #[test]
    fn gleiche_streuwerte_kosten_wenig() {
        let start = Instant::now();
        let blocks = ["aCjXbYiN", "aCjXcPba", "bbpbbYiN", "bbpbcPba"];
        let name = |i: usize| (0..8).map(|k| blocks[(i >> (2 * k)) % 4]).collect::<String>();
        let elements: String = (0..1 << 16).map(|i| format!("<bboWbHjFaIZc{}/>", name(i))).collect();
        assert_eq!(Document::parse_str(format!("<a>{elements}</a>")).unwrap().name_count(), (1 << 16) + 1);
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    }
}
