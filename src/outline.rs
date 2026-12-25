//! Bauplan von XSLT-Vorlagen: Daran erkennt der Prüfkern, ob eine Vorlage der Herausgeber noch das
//! tut, was er selbst nachbildet.

use crate::xml::{Document, Kind, NodeId, collapse};

pub const XSL: &str = "http://www.w3.org/1999/XSL/Transform";

/// Element mit seinen Attributen, nach Namen geordnet.
pub fn head(doc: &Document, id: NodeId) -> String {
    let mut attributes: Vec<String> =
        doc.attributes(id).map(|a| format!(" {}={}", doc.local_name(a), collapse(doc.value(a)))).collect();
    attributes.sort_unstable();
    format!("{}{}", doc.local_name(id), attributes.concat())
}

/// Inhalt einer Vorlage oder Funktion in einer Zeile: Anweisungen, ihre Attribute und Texte.
/// Leerraum und `xsl:text` zählen nicht.
pub fn body(doc: &Document, id: NodeId) -> String {
    let mut out: Vec<String> = Vec::new();
    for n in id + 1..doc.end(id) {
        match doc.kind(n) {
            Kind::Element if doc.local_name(n) == "text" && doc.namespace(n) == XSL => {}
            Kind::Element => out.push(head(doc, n)),
            Kind::Text if !doc.value(n).trim().is_empty() => out.push(collapse(doc.value(n)).into()),
            _ => {}
        }
    }
    out.join("|")
}
