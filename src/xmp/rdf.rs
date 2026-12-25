//! RDF/XML, soweit es in Metadaten erlaubt ist (ISO 16684-1, 7).

use super::{Content, Node, Order};
use crate::xml::{Document, Kind, NodeId, XML_NS};
use std::collections::{HashMap, HashSet};

pub const NS: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC_NS: &str = "http://purl.org/dc/elements/1.1/";
/// So hieß der Namensraum von Dublin Core in älteren Dateien.
const OLD_DC_NS: &str = "http://purl.org/dc/1.1/";

/// Das RDF ist falsch aufgebaut.
#[derive(Debug)]
pub struct Invalid;

type Res<T> = Result<T, Invalid>;

/// Wo eine Eigenschaft steht.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Top,
    Structure,
    List,
}

/// Eigenschaften, Felder oder Einträge, die zusammen an einer Stelle stehen.
#[derive(Default)]
struct Nodes {
    list: Vec<Node>,
    /// Namensraum und Name von allem, was dort nur einmal vorkommen darf.
    names: HashSet<(String, String)>,
}

/// Liest die Eigenschaften aus `rdf:RDF`, geordnet nach ihrem Namensraum.
pub fn read(doc: &Document, root: NodeId) -> Res<Vec<Node>> {
    if doc.has_cdata(root) {
        return Err(Invalid);
    }
    let mut properties = Nodes::default();
    let mut about = "";
    for child in elements(doc, root)? {
        if term(doc, child) != Some("Description") {
            return Err(Invalid);
        }
        // Alle Beschreibungen müssen vom selben Dokument handeln.
        let named = doc.attributes(child).filter(|&a| term(doc, a) == Some("about")).map(|a| doc.value(a));
        for name in named.filter(|name| !name.is_empty()) {
            if !about.is_empty() && about != name {
                return Err(Invalid);
            }
            about = name;
        }
        describe(doc, child, Place::Top, &mut properties)?;
    }
    let mut properties = properties.list;
    let mut ranks: HashMap<String, usize> = HashMap::new();
    for property in &properties {
        let next = ranks.len();
        ranks.entry(property.ns.clone()).or_insert(next);
    }
    properties.sort_by_key(|property| ranks[&property.ns]);
    Ok(properties)
}

/// Name, der zu RDF selbst gehört. Die Attribute `about` und `ID` dürfen ohne Präfix stehen.
fn term(doc: &Document, id: NodeId) -> Option<&str> {
    let name = doc.local_name(id);
    let own = match doc.namespace(id) {
        NS => true,
        "" => doc.kind(id) == Kind::Attribute && matches!(name, "about" | "ID"),
        _ => false,
    };
    own.then_some(name)
}

/// Namen mit fester Bedeutung in RDF; sie bezeichnen keine Eigenschaft.
fn is_reserved(term: Option<&str>) -> bool {
    const RESERVED: [&str; 12] = [
        "RDF",
        "Description",
        "li",
        "ID",
        "about",
        "nodeID",
        "resource",
        "parseType",
        "datatype",
        "aboutEach",
        "aboutEachPrefix",
        "bagID",
    ];
    term.is_some_and(|term| RESERVED.contains(&term))
}

/// Elemente in einem Element, das daneben nur Leerraum und Kommentare enthalten darf.
fn elements(doc: &Document, id: NodeId) -> Res<Vec<NodeId>> {
    // Leerraum wie in Java, also ohne geschützte Leerzeichen.
    let blank = |c: char| c.is_whitespace() && !matches!(c, '\u{85}' | '\u{A0}' | '\u{2007}' | '\u{202F}');
    let mut elements = Vec::new();
    for child in doc.children(id) {
        match doc.kind(child) {
            Kind::Element => elements.push(child),
            Kind::Comment => {}
            Kind::Text if doc.value(child).chars().all(blank) => {}
            _ => return Err(Invalid),
        }
    }
    Ok(elements)
}

/// Text eines Elements, das daneben höchstens Kommentare enthält.
fn text(doc: &Document, id: NodeId) -> Option<String> {
    let mut children = doc.children(id).filter(|&child| doc.kind(child) != Kind::Comment);
    children.all(|child| doc.kind(child) == Kind::Text).then(|| doc.string_value(id).into())
}

/// Attribute nach ihrem Namen geordnet.
fn attributes(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let mut attributes: Vec<NodeId> = doc.attributes(id).collect();
    attributes.sort_by_key(|&a| doc.raw_name(a));
    attributes
}

/// Liest die Eigenschaften aus den Attributen und Elementen einer Beschreibung.
fn describe(doc: &Document, id: NodeId, place: Place, out: &mut Nodes) -> Res<()> {
    let mut identified = false;
    for a in attributes(doc, id) {
        match term(doc, a) {
            Some("about" | "ID" | "nodeID") if !identified => identified = true,
            term if is_reserved(term) => return Err(Invalid),
            _ => add(out, place, node(doc, a, doc.value(a)))?,
        }
    }
    for child in elements(doc, id)? {
        property(doc, child, place, out)?;
    }
    Ok(())
}

fn node(doc: &Document, id: NodeId, text: &str) -> Node {
    let ns = match doc.namespace(id) {
        OLD_DC_NS => DC_NS,
        ns => ns,
    };
    Node {
        ns: ns.into(),
        name: doc.local_name(id).into(),
        prefix: doc.raw_name(id).split_once(':').map(|(prefix, _)| prefix.into()),
        content: Content::Text(text.into()),
        qualifiers: Vec::new(),
    }
}

/// Nimmt eine Eigenschaft auf. Jede darf nur einmal vorkommen, außer den Einträgen einer Liste.
fn add(out: &mut Nodes, place: Place, node: Node) -> Res<()> {
    let allowed = match (node.ns.as_str(), node.name.as_str()) {
        ("", _) => false,
        (NS, "li") => place == Place::List,
        (NS, "value") => place == Place::Structure,
        _ => true,
    };
    let mut first = || node.is(NS, "li") || out.names.insert((node.ns.clone(), node.name.clone()));
    if !allowed || !first() {
        return Err(Invalid);
    }
    out.list.push(node);
    Ok(())
}

/// Liest eine Eigenschaft. Wie ihr Wert geschrieben ist, zeigen die Attribute.
fn property(doc: &Document, id: NodeId, place: Place, out: &mut Nodes) -> Res<()> {
    let name = term(doc, id);
    if is_reserved(name) && name != Some("li") {
        return Err(Invalid);
    }
    let mut property = node(doc, id, "");
    let mut attributes = attributes(doc, id);
    attributes.retain(|&a| {
        let language = doc.namespace(a) == XML_NS && doc.local_name(a) == "lang";
        if language {
            property.qualifiers.push((XML_NS.into(), "lang".into()));
        }
        !language
    });
    match attributes.as_slice() {
        [] => match text(doc, id) {
            Some(text) => property.content = Content::Text(text),
            // Hinterlassenschaft alter Programme.
            None if place == Place::Top && doc.raw_name(id) == "iX:changes" => return Ok(()),
            None => property.content = nested(doc, id)?,
        },
        &[a] if term(doc, a) == Some("datatype") => {
            property.content = Content::Text(text(doc, id).ok_or(Invalid)?);
        }
        &[a] if term(doc, a) == Some("parseType") && doc.value(a) == "Resource" => {
            let mut fields = Nodes::default();
            for child in elements(doc, id)? {
                self::property(doc, child, Place::Structure, &mut fields)?;
            }
            property.content = Content::Structure(fields.list);
        }
        attributes => from_attributes(doc, id, attributes, &mut property)?,
    }
    unwrap_value(&mut property)?;
    add(out, place, property)
}

/// Wert aus dem einen Element, das in der Eigenschaft steht: Liste oder Struktur.
fn nested(doc: &Document, id: NodeId) -> Res<Content> {
    let &[child] = elements(doc, id)?.as_slice() else { return Err(Invalid) };
    let order = match term(doc, child) {
        Some("Bag") => Some(Order::Bag),
        Some("Seq") => Some(Order::Seq),
        Some("Alt") => Some(Order::Alt),
        Some("Description") => None,
        term if is_reserved(term) || doc.namespace(child).is_empty() => return Err(Invalid),
        _ => None,
    };
    let mut nodes = Nodes::default();
    describe(doc, child, if order.is_some() { Place::List } else { Place::Structure }, &mut nodes)?;
    Ok(match order {
        Some(order) => Content::List(order, nodes.list),
        None => Content::Structure(nodes.list),
    })
}

/// Die Eigenschaft hat keinen Inhalt; ihr Wert oder ihre Felder stehen in den Attributen.
fn from_attributes(doc: &Document, id: NodeId, attributes: &[NodeId], property: &mut Node) -> Res<()> {
    if doc.children(id).any(|child| doc.kind(child) != Kind::Comment) {
        return Err(Invalid);
    }
    let mut value = None;
    let mut fields = Nodes::default();
    for &a in attributes {
        match term(doc, a) {
            Some("ID" | "nodeID") => {}
            Some("resource" | "value") if value.is_none() => value = Some(doc.value(a)),
            Some("value") => return Err(Invalid),
            term if is_reserved(term) => return Err(Invalid),
            _ => add(&mut fields, Place::Structure, node(doc, a, doc.value(a)))?,
        }
    }
    let has = |name| attributes.iter().any(|&a| term(doc, a) == Some(name));
    if has("resource") && has("nodeID") {
        return Err(Invalid);
    }
    let fields = fields.list;
    match value {
        Some(value) => {
            property.content = Content::Text(value.into());
            property.qualifiers.extend(fields.into_iter().map(|field| (field.ns, field.name)));
        }
        None if fields.is_empty() => {}
        None => property.content = Content::Structure(fields),
    }
    Ok(())
}

/// Steht in einer Struktur `rdf:value`, ist das der eigentliche Wert; die übrigen Felder sind Angaben dazu.
fn unwrap_value(property: &mut Node) -> Res<()> {
    let Content::Structure(fields) = &mut property.content else { return Ok(()) };
    let Some(at) = fields.iter().position(|field| field.is(NS, "value")) else { return Ok(()) };
    let value = fields.remove(at);
    property.qualifiers.extend(value.qualifiers);
    property.qualifiers.extend(fields.drain(..).map(|field| (field.ns, field.name)));
    let mut seen = HashSet::new();
    if !property.qualifiers.iter().all(|qualifier| seen.insert(qualifier)) {
        return Err(Invalid);
    }
    property.content = value.content;
    Ok(())
}
