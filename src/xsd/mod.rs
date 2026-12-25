//! Prüfung gegen XML Schema 1.0.
//!
//! Umgesetzt ist, was die Schemas für E-Rechnungen brauchen (UBL, UN/CEFACT CII, Factur-X samt
//! XML-Signatur und XAdES). Kommt in einem Schema etwas anderes vor, z. B. `xs:key` oder
//! `substitutionGroup`, ist das ein Fehler beim Laden. Meldungen, ihre Reihenfolge und ihre Stelle
//! sind dieselben wie bei Xerces.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let dir = std::path::Path::new("ubl/2.1/xsd");
//! let schema = pruefkern::xsd::Schema::load("maindoc/UBL-Invoice-2.1.xsd", &|name| std::fs::read(dir.join(name)))?;
//! let invoice = pruefkern::xml::Document::parse(&std::fs::read("rechnung.xml")?)?;
//! for finding in schema.validate(&invoice)? {
//!     println!("{}:{} {}", finding.line, finding.column, finding.message);
//! }
//! # Ok(())
//! # }
//! ```

mod load;
mod model;
mod types;
mod validate;

pub use validate::Finding;

use model::{Model, Particle, Wildcard};
use std::collections::HashMap;
use std::sync::OnceLock;
use types::{SimpleType, Variety};

const XSD: &str = "http://www.w3.org/2001/XMLSchema";
const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// Nummer von `xs:anyType`.
const ANY_TYPE: u32 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TypeRef {
    Simple(u32),
    Complex(u32),
}

#[derive(Debug)]
struct Element {
    name: u32,
    ty: TypeRef,
    is_abstract: bool,
}

#[derive(Clone, Debug)]
struct Attribute {
    name: u32,
    /// Nummer des einfachen Typs.
    ty: u32,
    /// Fester Wert aus der globalen Deklaration.
    fixed: Option<String>,
}

/// Verwendung eines Attributs in einem Typ.
#[derive(Clone, Debug)]
struct AttributeUse {
    attribute: u32,
    required: bool,
    prohibited: bool,
    fixed: Option<String>,
}

#[derive(Clone, Debug)]
enum Content {
    Empty,
    /// Nur Text; Nummer des einfachen Typs.
    Simple(u32),
    Elements {
        mixed: bool,
        particle: Option<Particle>,
    },
}

#[derive(Debug)]
struct ComplexType {
    /// Name, wie er in Meldungen steht.
    name: String,
    /// Typ, von dem dieser abgeleitet ist.
    base: TypeRef,
    is_abstract: bool,
    content: Content,
    uses: Vec<AttributeUse>,
    wildcard: Option<Wildcard>,
    /// Automat zum Inhalt; entsteht erst, wenn ein Element dieses Typs vorkommt.
    model: OnceLock<Result<Model, String>>,
}

/// Durchnummerierte Namen; Namensraum 0 ist „ohne Namensraum“.
#[derive(Debug)]
struct Names {
    uris: Vec<Box<str>>,
    uri_index: HashMap<Box<str>, u32>,
    list: Vec<(u32, Box<str>)>,
    /// Je Namensraum: lokaler Name → Nummer.
    index: Vec<HashMap<Box<str>, u32>>,
}

impl Names {
    fn new() -> Names {
        let mut names = Names { uris: Vec::new(), uri_index: HashMap::new(), list: Vec::new(), index: Vec::new() };
        names.intern_uri("");
        names
    }

    fn intern_uri(&mut self, uri: &str) -> u32 {
        if let Some(&id) = self.uri_index.get(uri) {
            return id;
        }
        let id = self.uris.len() as u32;
        self.uris.push(uri.into());
        self.uri_index.insert(uri.into(), id);
        self.index.push(HashMap::new());
        id
    }

    fn intern(&mut self, uri: u32, local: &str) -> u32 {
        if let Some(&id) = self.index[uri as usize].get(local) {
            return id;
        }
        let id = self.list.len() as u32;
        self.list.push((uri, local.into()));
        self.index[uri as usize].insert(local.into(), id);
        id
    }

    fn uri(&self, uri: &str) -> Option<u32> {
        self.uri_index.get(uri).copied()
    }

    fn get(&self, uri: u32, local: &str) -> Option<u32> {
        self.index.get(uri as usize)?.get(local).copied()
    }

    /// Name wie in den Meldungen von Xerces: `"urn:…":Invoice`.
    fn display(&self, name: u32) -> String {
        let (uri, local) = &self.list[name as usize];
        if *uri == 0 { local.to_string() } else { format!("\"{}\":{local}", self.uris[*uri as usize]) }
    }
}

/// Ein geladenes Schema mit allen eingebundenen Dateien.
#[derive(Debug)]
pub struct Schema {
    names: Names,
    simple: Vec<SimpleType>,
    complex: Vec<ComplexType>,
    elements: Vec<Element>,
    attributes: Vec<Attribute>,
    /// Globale Deklarationen nach Namen.
    global_types: HashMap<u32, TypeRef>,
    global_elements: HashMap<u32, u32>,
    global_attributes: HashMap<u32, u32>,
}

impl Schema {
    /// Anzahl der globalen Elemente und Typen.
    pub fn component_count(&self) -> usize {
        self.global_elements.len() + self.global_types.len()
    }

    /// Typ, von dem dieser abgeleitet ist; `xs:anyType` ist die Wurzel.
    fn base(&self, ty: TypeRef) -> Option<TypeRef> {
        match ty {
            TypeRef::Complex(ANY_TYPE) => None,
            TypeRef::Complex(id) => Some(self.complex[id as usize].base),
            TypeRef::Simple(id) => {
                Some(self.simple[id as usize].base.map_or(TypeRef::Complex(ANY_TYPE), TypeRef::Simple))
            }
        }
    }

    /// Darf `ty` anstelle von `base` stehen? Bei einer Vereinigung genügt einer ihrer Typen.
    fn derives_from(&self, ty: TypeRef, base: TypeRef) -> bool {
        if std::iter::successors(Some(ty), |&t| self.base(t)).any(|t| t == base) {
            return true;
        }
        let TypeRef::Simple(id) = base else { return false };
        let Variety::Union(members) = &self.simple[id as usize].variety else { return false };
        members.iter().any(|&m| self.derives_from(ty, TypeRef::Simple(m)))
    }

    fn type_name(&self, ty: TypeRef) -> &str {
        match ty {
            TypeRef::Simple(id) => &self.simple[id as usize].name,
            TypeRef::Complex(id) => &self.complex[id as usize].name,
        }
    }
}
