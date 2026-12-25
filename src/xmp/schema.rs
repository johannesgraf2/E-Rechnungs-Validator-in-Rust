//! Erweiterungsschemata: Eigenschaften und Typen, die eine Datei selbst erklärt (ISO 19005-3, 6.6.2.3.3).

use super::types::{OwnType, OwnTypes, Types, normal};
use super::{EXTENSION_NS, Node, Package};
use std::collections::HashMap;
use std::rc::Rc;

pub const SCHEMA_NS: &str = "http://www.aiim.org/pdfa/ns/schema#";
pub const PROPERTY_NS: &str = "http://www.aiim.org/pdfa/ns/property#";
pub const TYPE_NS: &str = "http://www.aiim.org/pdfa/ns/type#";
pub const FIELD_NS: &str = "http://www.aiim.org/pdfa/ns/field#";

/// Erklärungen zu den Eigenschaften eines Namensraums.
#[derive(Clone, Debug, Default)]
pub struct Schema {
    /// Name jeder Eigenschaft und ihr Typ, wie er in der Datei steht.
    properties: HashMap<String, String>,
    types: Vec<Rc<OwnTypes>>,
}

/// Erklärungen einer Datei, je Namensraum.
#[derive(Clone, Debug, Default)]
pub struct Schemas(HashMap<String, Schema>);

impl Schema {
    /// Typ einer Eigenschaft.
    pub fn property(&self, name: &str) -> Option<&str> {
        self.properties.get(name).map(String::as_str)
    }

    pub fn types(&self) -> Types<'_> {
        Types(&self.types)
    }
}

impl Schemas {
    /// Sammelt die Erklärungen aus Metadaten. In den Metadaten eines einzelnen Objekts gelten auch die Typen
    /// aus denen des Dokuments (`main`).
    pub fn read(package: &Package, main: Option<&Schemas>) -> Schemas {
        let mut schemas = HashMap::new();
        for definition in package.property(EXTENSION_NS, "schemas").map_or(&[][..], Node::items) {
            let Some(ns) = value(definition, SCHEMA_NS, "namespaceURI") else { continue };
            let mut schema = Schema::default();
            if let Some(main) = main.and_then(|main| main.get(ns)) {
                schema.types.clone_from(&main.types);
            }
            let own = items(definition, SCHEMA_NS, "valueType").iter().filter_map(|own| {
                let (name, ns) = (value(own, TYPE_NS, "type")?, value(own, TYPE_NS, "namespaceURI")?);
                let fields = items(own, TYPE_NS, "field").iter().filter_map(|field| pair(field, FIELD_NS));
                Some((normal(name), OwnType::new(ns, fields)))
            });
            schema.types.push(Rc::new(own.collect()));
            for (name, kind) in items(definition, SCHEMA_NS, "property").iter().filter_map(|p| pair(p, PROPERTY_NS)) {
                if schema.types().know(&kind) {
                    schema.properties.entry(name).or_insert(kind);
                }
            }
            schemas.insert(ns.to_string(), schema);
        }
        Schemas(schemas)
    }

    pub fn get(&self, ns: &str) -> Option<&Schema> {
        self.0.get(ns)
    }
}

/// Feld einer Erklärung.
pub fn field<'n>(node: &'n Node, ns: &str, name: &str) -> Option<&'n Node> {
    node.children().iter().find(|field| field.is(ns, name))
}

/// Einträge eines Feldes, das eine Liste enthält.
pub fn items<'n>(node: &'n Node, ns: &str, name: &str) -> &'n [Node] {
    field(node, ns, name).map_or(&[], Node::items)
}

/// Wert eines Feldes; ein Feld ohne einfachen Wert zählt als leer.
fn value<'n>(node: &'n Node, ns: &str, name: &str) -> Option<&'n str> {
    field(node, ns, name).map(|field| field.text().unwrap_or_default())
}

/// Name und Typ aus der Erklärung einer Eigenschaft oder eines Feldes.
fn pair(node: &Node, ns: &str) -> Option<(String, String)> {
    Some((value(node, ns, "name")?.into(), value(node, ns, "valueType")?.into()))
}
