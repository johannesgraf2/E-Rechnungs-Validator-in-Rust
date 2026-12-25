//! Metadaten des Dokuments und einzelner Objekte (ISO 19005-3, 6.6).

use super::{Kind, Label, Load, Walk, missing};
use crate::pdf::{File, Object, Stream};
use crate::xmp::{self, Content, EXTENSION_NS, Node, Order, PDFA_ID_NS, Package, Schemas, Types};
use std::rc::Rc;

/// Größer sind keine Metadaten.
pub const MAX_SIZE: usize = 8 << 20;

/// Metadaten des Dokuments. Sie erklären auch Eigenschaften, die in denen einzelner Objekte vorkommen.
pub(super) enum Main {
    Missing,
    /// Es ist kein richtiges XML oder RDF.
    Invalid,
    Valid(Package, Schemas),
}

/// Teil eines Erweiterungsschemas mit den Feldern, die es dort gibt.
struct Part {
    kind: Kind,
    ns: &'static str,
    fields: &'static [&'static str],
}

const DEFINITION: Part = Part {
    kind: Kind::ExtensionSchemaDefinition,
    ns: xmp::SCHEMA_NS,
    fields: &["schema", "namespaceURI", "prefix", "property", "valueType"],
};
const PROPERTY: Part = Part {
    kind: Kind::ExtensionSchemaProperty,
    ns: xmp::PROPERTY_NS,
    fields: &["name", "valueType", "category", "description"],
};
const VALUE_TYPE: Part = Part {
    kind: Kind::ExtensionSchemaValueType,
    ns: xmp::TYPE_NS,
    fields: &["type", "namespaceURI", "prefix", "description", "field"],
};
const FIELD: Part =
    Part { kind: Kind::ExtensionSchemaField, ns: xmp::FIELD_NS, fields: &["name", "valueType", "description"] };

/// Stufe, die das Dokument für sich angibt, z. B. `3b` für PDF/A-3b oder `ua1` für PDF/UA-1. Ohne brauchbare
/// Angabe nimmt veraPDF `1b` an.
pub fn declared_level(file: &File) -> Load<String> {
    const LEVELS: [&str; 11] = ["1a", "1b", "2a", "2b", "2u", "3a", "3b", "3u", "4", "4e", "4f"];
    let stream = file.get(file.catalog(), "Metadata").stream();
    let data = stream.map(|stream| file.xml(stream, MAX_SIZE)).transpose()?.unwrap_or_default();
    let package = Package::read(&data)?.unwrap_or_default();
    let text = |ns, name| package.property(ns, name).and_then(Node::text);
    let part = |ns| text(ns, "part").and_then(|part| part.parse::<i32>().ok());
    if let Some(part) = part(PDFA_ID_NS) {
        let level = format!("{part}{}", text(PDFA_ID_NS, "conformance").unwrap_or_default().to_lowercase());
        if LEVELS.contains(&&*level) {
            return Ok(level);
        }
    }
    Ok(match part(xmp::PDFUA_ID_NS) {
        Some(part @ (1 | 2)) => format!("ua{part}"),
        _ => "1b".into(),
    })
}

impl<'a> Walk<'a> {
    /// Strom mit Metadaten, auf den ein Eintrag `/Metadata` verweist. Ohne die beiden Angaben zur Art zählt er
    /// nicht.
    pub(super) fn metadata_stream<'o>(&self, object: &'o Object) -> Option<&'o Stream>
    where
        'a: 'o,
    {
        let file = self.file;
        let is = |stream: &Stream, key: &str, name: &str| file.get(&stream.dict, key).is(name);
        file.resolve(object).stream().filter(|s| is(s, "Type", "Metadata") && is(s, "Subtype", "XML"))
    }

    /// Prüft die Metadaten eines Objekts oder die des Dokuments (`main`).
    pub(super) fn metadata(&mut self, object: &Object, main: bool) -> Load<()> {
        let Some(stream) = self.metadata_stream(object) else { return Ok(()) };
        self.once("metadata", 0, object, "PDMetadata", |walk| {
            walk.at("XMPPackage", 0, Label::None, |walk| walk.package(stream, main))?;
            walk.at("stream", 0, Label::None, |walk| walk.stream(stream))
        })
    }

    fn package(&mut self, stream: &Stream, main: bool) -> Load<()> {
        let document = self.main_metadata()?;
        let none = Schemas::default();
        let declared = match &*document {
            Main::Valid(_, schemas) => schemas,
            _ => &none,
        };
        let other = match &*document {
            Main::Missing | Main::Valid(..) if !main => {
                let package = Package::read(&self.file.xml(stream, MAX_SIZE)?)?;
                package.map(|package| (Schemas::read(&package, Some(declared)), package))
            }
            _ => None,
        };
        let found = match (&*document, &other) {
            (Main::Valid(package, schemas), _) if main => Some((package, schemas)),
            (_, other) => other.as_ref().map(|(schemas, package)| (package, schemas)),
        };
        let package = found.map(|(package, _)| package);
        self.check(if main { Kind::MainXMPPackage } else { Kind::XMPPackage }, &|name| match name {
            "isSerializationValid" => package.is_some().into(),
            "bytes" => package.and_then(|p| p.bytes.clone()).into(),
            "encoding" => package.and_then(|p| p.encoding.clone()).into(),
            "actualEncoding" => package.and_then(|p| p.actual_encoding).into(),
            "containsPDFAIdentification" => package.is_some_and(is_identified).into(),
            other => missing(other),
        })?;
        let Some((package, schemas)) = found else { return Ok(()) };
        if main && is_identified(package) {
            self.at("PDFAIdentification", 0, Label::None, |walk| walk.identification(package))?;
        }
        let container = |node: &&Node| node.is(EXTENSION_NS, "schemas");
        for (i, property) in package.properties.iter().filter(|p| !container(p)).enumerate() {
            self.property(i, property, schemas, declared)?;
        }
        for (i, container) in package.properties.iter().filter(container).enumerate() {
            self.at("ExtensionSchemasContainers", i, Label::None, |walk| walk.extension_schemas(container, schemas))?;
        }
        Ok(())
    }

    fn main_metadata(&mut self) -> Load<Rc<Main>> {
        if let Some(main) = &self.main_metadata {
            return Ok(main.clone());
        }
        let main = match self.metadata_stream(self.file.catalog().raw("Metadata")) {
            None => Main::Missing,
            Some(stream) => match Package::read(&self.file.xml(stream, MAX_SIZE)?)? {
                None => Main::Invalid,
                Some(package) => {
                    let schemas = Schemas::read(&package, None);
                    Main::Valid(package, schemas)
                }
            },
        };
        Ok(self.main_metadata.insert(Rc::new(main)).clone())
    }

    /// Kennung als PDF/A.
    fn identification(&mut self, package: &Package) -> Load<()> {
        let property = |name: &str| package.property(PDFA_ID_NS, name);
        self.check(Kind::PDFAIdentification, &|name| match name {
            "part" => {
                property(name).and_then(Node::text).and_then(|text| text.parse::<i32>().ok()).map(i64::from).into()
            }
            "conformance" => property(name).and_then(Node::text).map(String::from).into(),
            _ => match name.strip_suffix("Prefix") {
                Some(name) => property(name).and_then(|property| property.prefix.clone()).into(),
                None => missing(name),
            },
        })
    }

    /// Eine Eigenschaft muss bekannt oder in der Datei erklärt sein, und ihr Wert muss dazu passen.
    fn property(&mut self, index: usize, property: &Node, own: &Schemas, main: &Schemas) -> Load<()> {
        let Node { ns, name, prefix, .. } = property;
        let id = format!("{ns} - {}:{name}", prefix.as_deref().unwrap_or_default());
        if !self.first(&id)? {
            return Ok(());
        }
        let declared = |schemas: &'_ Schemas| {
            let schema = schemas.get(ns)?;
            let kind = schema.property(name)?;
            Some((kind.to_string(), schema.types().accept(kind, property)))
        };
        let (own, main) = (declared(own), declared(main));
        let predefined = xmp::predefined(ns, name);
        let found = own.clone().or_else(|| main.clone());
        let found = found.or_else(|| predefined.map(|kind| (kind.into(), Types(&[]).accept(kind, property))));
        self.at("Properties", index, Label::Text(id), |walk| {
            walk.check(Kind::XMPProperty, &|name| match name {
                "isPredefinedInXMP2005" => predefined.is_some().into(),
                "isDefinedInMainPackage" => main.is_some().into(),
                "isDefinedInCurrentPackage" => own.is_some().into(),
                "isValueTypeCorrect" => found.as_ref().map(|(_, correct)| *correct).into(),
                "predefinedType" => found.as_ref().map(|(kind, _)| kind.clone()).into(),
                other => missing(other),
            })
        })
    }

    fn extension_schemas(&mut self, container: &Node, schemas: &Schemas) -> Load<()> {
        self.check(Kind::ExtensionSchemasContainer, &|name| match name {
            "prefix" => container.prefix.clone().into(),
            "isValidBag" => matches!(container.content, Content::List(Order::Bag, _)).into(),
            other => missing(other),
        })?;
        for (i, definition) in container.items().iter().enumerate() {
            let ns = xmp::field(definition, xmp::SCHEMA_NS, "namespaceURI").and_then(Node::text);
            let types = schemas.get(ns.unwrap_or_default()).map_or(Types(&[]), |schema| schema.types());
            self.at("ExtensionSchemaDefinitions", i, Label::None, |walk| {
                walk.part(&DEFINITION, definition, types)?;
                for (i, property) in xmp::items(definition, xmp::SCHEMA_NS, "property").iter().enumerate() {
                    let work = |walk: &mut Self| walk.part(&PROPERTY, property, types);
                    walk.at("ExtensionSchemaProperties", i, Label::None, work)?;
                }
                for (i, value_type) in xmp::items(definition, xmp::SCHEMA_NS, "valueType").iter().enumerate() {
                    walk.at("ExtensionSchemaValueTypes", i, Label::None, |walk| {
                        walk.part(&VALUE_TYPE, value_type, types)?;
                        for (i, field) in xmp::items(value_type, xmp::TYPE_NS, "field").iter().enumerate() {
                            let work = |walk: &mut Self| walk.part(&FIELD, field, types);
                            walk.at("ExtensionSchemaFields", i, Label::None, work)?;
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    fn part(&mut self, part: &Part, node: &Node, types: Types) -> Load<()> {
        let field = |name: &str| xmp::field(node, part.ns, name);
        let unknown = node.children().iter().filter(|f| f.ns != part.ns || !part.fields.contains(&f.name.as_str()));
        let unknown: Vec<String> = unknown.map(|field| format!("{}({})", field.name, field.ns)).collect();
        self.check(part.kind, &|name| {
            if let Some(name) = name.strip_suffix("Prefix") {
                return field(name).and_then(|field| field.prefix.clone()).into();
            }
            if let Some((name, wanted)) = name.strip_prefix("is").and_then(|name| name.split_once("Valid")) {
                let name = part.fields.iter().find(|field| field.eq_ignore_ascii_case(name));
                let fits = |field: &Node| match wanted {
                    "Seq" => matches!(field.content, Content::List(Order::Seq | Order::Alt, _)),
                    _ => field.text().is_some(),
                };
                return name.and_then(|name| field(name)).is_none_or(fits).into();
            }
            match name {
                "containsUndefinedFields" => (!unknown.is_empty()).into(),
                "undefinedFields" => unknown.join(",").into(),
                "isValueTypeDefined" => {
                    field("valueType").is_none_or(|kind| types.know(kind.text().unwrap_or_default())).into()
                }
                "category" => field(name).map(|field| field.text().unwrap_or_default().to_string()).into(),
                other => missing(other),
            }
        })
    }
}

fn is_identified(package: &Package) -> bool {
    package.properties.iter().any(|property| property.ns == PDFA_ID_NS)
}
