//! Prüft ein Dokument gegen ein geladenes Schema.
//!
//! Der Ablauf folgt Xerces bis in die Eigenheiten, denn aus ihm ergeben sich Zahl, Reihenfolge und
//! Wortlaut der Meldungen: Nach einem falsch platzierten Element meldet derselbe Elternknoten
//! nichts weiter zur Reihenfolge, seine Kinder werden aber weiter geprüft.

use super::model::{Cursor, Leaf, Model, Part, Process};
use super::types::{self, ANY_URI, BOOLEAN, Fault, SCHEMA_LOCATION};
use super::{ANY_TYPE, ComplexType, Content, Schema, TypeRef, XSD, XSI};
use crate::write::Quota;
use crate::xml::{Document, Kind, Locator, NodeId, is_ncname};
use crate::{Load, bad};
use std::borrow::Cow;
use std::collections::HashSet;

/// Verstoß gegen das Schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// Meldung im Wortlaut von Xerces, mit der Kennung am Anfang (`cvc-complex-type.2.4.a: …`).
    pub message: String,
    /// Betroffenes Element.
    pub node: NodeId,
    pub line: u32,
    pub column: u32,
}

impl Finding {
    /// Kennung am Anfang der Meldung, z. B. `cvc-elt.1.a`.
    pub fn code(&self) -> &str {
        self.message.split_once(": ").map_or("", |(code, _)| code)
    }
}

/// Was das Inhaltsmodell des Elternknotens zu einem Element sagt.
#[derive(Clone, Copy)]
enum Found {
    Element(u32),
    Any(Process),
    Nothing,
}

struct Run<'a> {
    schema: &'a Schema,
    doc: &'a Document,
    /// Name im Schema zu jedem Namen des Dokuments.
    names: Vec<Option<u32>>,
    /// Namensraum im Schema zu jedem Namensraum des Dokuments.
    uris: Vec<u32>,
    findings: Vec<Finding>,
    quota: Quota,
    locator: Locator<'a>,
    /// Text des zuletzt begonnenen Elements, sofern sein Typ Text enthält.
    text: Cow<'a, str>,
    ids: HashSet<String>,
}

impl Schema {
    /// Prüft das Dokument und liefert die Verstöße in der Reihenfolge des Dokuments. Werden es zu viele, endet
    /// die Prüfung vorzeitig; dann sagt das die letzte Meldung.
    pub fn validate(&self, doc: &Document) -> Load<Vec<Finding>> {
        let uris: Vec<u32> =
            (0..doc.uri_count()).map(|u| self.names.uri(doc.uri(u as u32)).unwrap_or(u32::MAX)).collect();
        let names = (0..doc.name_count() as u32)
            .map(|n| {
                let name = doc.name(n);
                self.names.get(uris[name.ns as usize], &name.local)
            })
            .collect();
        let mut run = Run {
            schema: self,
            doc,
            names,
            uris,
            findings: Vec::new(),
            quota: Quota::default(),
            locator: Locator::new(doc),
            text: Cow::Borrowed(""),
            ids: HashSet::new(),
        };
        run.element(doc.root_element(), Found::Nothing)?;
        if run.quota.is_full()
            && let Some(last) = run.findings.last()
        {
            let message = "Nach so vielen Meldungen endet die Prüfung gegen das Schema. Mögliche weitere Verstöße \
                           sind nicht aufgeführt.";
            run.findings.push(Finding { message: message.into(), ..*last });
        }
        Ok(run.findings)
    }
}

impl<'a> Run<'a> {
    /// Meldet einen Verstoß; die Stelle liegt hinter dem öffnenden oder hinter dem schließenden Tag.
    fn report(&mut self, node: NodeId, at_end: bool, message: String) {
        if self.quota.is_full() {
            return;
        }
        self.quota.add(&[&message]);
        let (line, column) = if at_end { self.locator.close_end(node) } else { self.locator.open_end(node) };
        self.findings.push(Finding { message, node, line, column });
    }

    fn matches(&self, id: NodeId, part: &Part) -> bool {
        let name = self.doc.name_id(id);
        match &part.leaf {
            Leaf::Element(e) => self.names[name as usize] == Some(self.schema.elements[*e as usize].name),
            Leaf::Any(wildcard) => wildcard.allows(self.uris[self.doc.name(name).ns as usize]),
        }
    }

    fn model(&self, ty: &'a ComplexType) -> Load<Option<&'a Model>> {
        let Content::Elements { particle, .. } = &ty.content else { return Ok(None) };
        match ty.model.get_or_init(|| Model::build(particle.as_ref())) {
            Ok(model) => Ok(Some(model)),
            Err(message) => bad(format!("Typ {}: {message}", ty.name)),
        }
    }

    fn element(&mut self, id: NodeId, found: Found) -> Load<()> {
        let (schema, doc) = (self.schema, self.doc);
        let raw = doc.raw_name(id);
        self.text = Cow::Borrowed("");
        if matches!(found, Found::Any(Process::Skip)) || self.quota.is_full() {
            return Ok(());
        }
        let declaration = match found {
            Found::Element(e) => Some(e),
            _ => self.names[doc.name_id(id) as usize].and_then(|n| schema.global_elements.get(&n).copied()),
        };
        let xsi = |name: &str| {
            doc.attributes(id).find(|&a| doc.local_name(a) == name && doc.namespace(a) == XSI).map(|a| doc.value(a))
        };
        let mut declared = declaration.map(|e| schema.elements[e as usize].ty);
        match xsi("type") {
            Some(name) => {
                if let Some(ty) = self.xsi_type(id, name, declared)? {
                    declared = Some(ty);
                }
            }
            None if declared.is_some() => {}
            None if id == doc.root_element() => {
                self.report(id, false, format!("cvc-elt.1.a: Cannot find the declaration of element '{raw}'."));
            }
            None if matches!(found, Found::Any(Process::Strict)) => self.report(
                id,
                false,
                format!(
                    "cvc-complex-type.2.4.c: The matching wildcard is strict, but no declaration can be found for \
                     element '{raw}'."
                ),
            ),
            None => {}
        }
        let ty = declared.unwrap_or(TypeRef::Complex(ANY_TYPE));
        let complex = match ty {
            TypeRef::Complex(c) => Some(&schema.complex[c as usize]),
            TypeRef::Simple(_) => None,
        };
        if declaration.is_some_and(|e| schema.elements[e as usize].is_abstract) {
            self.report(
                id,
                false,
                format!("cvc-elt.2: The value of {{abstract}} in the element declaration for '{raw}' must be false."),
            );
        }
        if complex.is_some_and(|c| c.is_abstract) {
            self.report(id, false, format!("cvc-type.2: The type definition cannot be abstract for element {raw}."));
        }
        if declaration.is_some() && xsi("nil").is_some() {
            self.report(
                id,
                false,
                format!(
                    "cvc-elt.3.1: Attribute '{XSI},nil' must not appear on element '{raw}', because the {{nillable}} \
                     property of '{raw}' is false."
                ),
            );
        }
        self.attributes(id, complex)?;
        self.content(id, ty, complex)
    }

    /// Typ aus `xsi:type`, sofern er sich auflösen lässt.
    fn xsi_type(&mut self, id: NodeId, value: &str, declared: Option<TypeRef>) -> Load<Option<TypeRef>> {
        let (schema, raw) = (self.schema, self.doc.raw_name(id));
        let (uri, local) = match self.qname(id, value) {
            Ok(name) => name,
            Err(fault) => {
                self.report(id, false, fault);
                self.report(
                    id,
                    false,
                    format!("cvc-elt.4.1: The value '{value}' of attribute '{XSI},type' of element '{raw}' is not a valid QName."),
                );
                return Ok(None);
            }
        };
        let ty = if uri == XSD {
            if types::UNSUPPORTED.contains(&local.as_str()) {
                return bad(format!("Datentyp xs:{local} in xsi:type wird nicht unterstützt"));
            }
            match local.as_str() {
                "anyType" => Some(TypeRef::Complex(ANY_TYPE)),
                _ => types::built_in_id(&local).map(TypeRef::Simple),
            }
        } else {
            let name = schema.names.uri(uri).and_then(|u| schema.names.get(u, &local));
            name.and_then(|n| schema.global_types.get(&n).copied())
        };
        let Some(ty) = ty else {
            self.report(
                id,
                false,
                format!("cvc-elt.4.2: Cannot resolve '{value}' to a type definition for element '{raw}'."),
            );
            return Ok(None);
        };
        if let Some(declared) = declared
            && !schema.derives_from(ty, declared)
        {
            let name = schema.type_name(declared);
            self.report(
                id,
                false,
                format!(
                    "cvc-elt.4.3: Type '{value}' is not validly derived from the type definition, '{name}', of \
                     element '{raw}'."
                ),
            );
        }
        Ok(Some(ty))
    }

    /// Löst einen Namen mit Präfix auf, der als Wert im Dokument steht.
    fn qname(&self, id: NodeId, value: &str) -> Result<(&'a str, String), String> {
        let value = types::normalize(value, types::Space::Collapse);
        let (prefix, local) = match value.split_once(':') {
            Some((prefix, local)) if !prefix.is_empty() => (prefix, local),
            _ => ("", &*value),
        };
        if !prefix.is_empty() && !is_ncname(prefix) || !is_ncname(local) {
            return Err(format!("cvc-datatype-valid.1.2.1: '{value}' is not a valid value for 'QName'."));
        }
        match self.doc.lookup_prefix(id, prefix) {
            Some(uri) => Ok((uri, local.to_string())),
            None => Err(format!(
                "UndeclaredPrefix: Cannot resolve '{value}' as a QName: the prefix '{prefix}' is not declared."
            )),
        }
    }

    /// Prüft die Attribute eines Elements; `complex` fehlt bei einfachen Typen.
    fn attributes(&mut self, id: NodeId, complex: Option<&ComplexType>) -> Load<()> {
        let (schema, doc) = (self.schema, self.doc);
        let raw = doc.raw_name(id);
        for a in doc.attributes(id) {
            let (name, value) = (doc.raw_name(a), doc.value(a));
            if doc.namespace(a) == XSI {
                let ty = match doc.local_name(a) {
                    "type" => {
                        if let Err(fault) = self.qname(id, value) {
                            self.invalid_attribute(id, a, fault, "QName");
                        }
                        continue;
                    }
                    "nil" => Some(BOOLEAN),
                    "schemaLocation" => Some(SCHEMA_LOCATION),
                    "noNamespaceSchemaLocation" => Some(ANY_URI),
                    _ => None,
                };
                if let Some(ty) = ty {
                    self.attribute_value(id, a, ty)?;
                    continue;
                }
            }
            let Some(complex) = complex else {
                self.report(
                    id,
                    false,
                    format!(
                        "cvc-type.3.1.1: Element '{raw}' is a simple type, so it cannot have attributes, excepting \
                         those whose namespace name is identical to '{XSI}' and whose [local name] is one of 'type', \
                         'nil', 'schemaLocation' or 'noNamespaceSchemaLocation'. However, the attribute, '{name}' was \
                         found."
                    ),
                );
                continue;
            };
            let known = self.names[doc.name_id(a) as usize];
            let used =
                known.and_then(|n| complex.uses.iter().find(|u| schema.attributes[u.attribute as usize].name == n));
            let attribute = match (used, &complex.wildcard) {
                (Some(used), _) => Some(used.attribute),
                (None, Some(any)) if any.allows(self.uris[doc.name(doc.name_id(a)).ns as usize]) => {
                    if any.process == Process::Skip {
                        continue;
                    }
                    let global = known.and_then(|n| schema.global_attributes.get(&n).copied());
                    if global.is_none() && any.process == Process::Lax {
                        continue;
                    }
                    global
                }
                _ => None,
            };
            let Some(attribute) = attribute else {
                let message =
                    format!("cvc-complex-type.3.2.2: Attribute '{name}' is not allowed to appear in element '{raw}'.");
                self.report(id, false, message);
                continue;
            };
            let attribute = &schema.attributes[attribute as usize];
            let Some(actual) = self.attribute_value(id, a, attribute.ty)? else { continue };
            if let Some(fixed) = attribute.fixed.as_ref().filter(|f| **f != *actual) {
                self.report(
                    id,
                    false,
                    format!(
                        "cvc-attribute.4: The value '{value}' of attribute '{name}' on element '{raw}' is not valid \
                         with respect to its fixed {{value constraint}}. The attribute must have a value of '{fixed}'."
                    ),
                );
            }
            if let Some(fixed) = used.and_then(|u| u.fixed.as_ref()).filter(|f| **f != *actual) {
                self.report(
                    id,
                    false,
                    format!(
                        "cvc-complex-type.3.1: Value '{value}' of attribute '{name}' of element '{raw}' is not valid \
                         with respect to the corresponding attribute use. Attribute '{name}' has a fixed value of \
                         '{fixed}'."
                    ),
                );
            }
        }
        for used in complex.iter().flat_map(|c| &c.uses).filter(|u| u.required) {
            let name = schema.attributes[used.attribute as usize].name;
            if doc.attributes(id).any(|a| self.names[doc.name_id(a) as usize] == Some(name)) {
                continue;
            }
            let (uri, local) = &schema.names.list[name as usize];
            let namespace = match *uri {
                0 => String::new(),
                uri => format!(" belonging to namespace '{}',", schema.names.uris[uri as usize]),
            };
            self.report(
                id,
                false,
                format!("cvc-complex-type.4: Attribute '{local}'{namespace} must appear on element '{raw}'."),
            );
        }
        Ok(())
    }

    fn invalid_attribute(&mut self, id: NodeId, a: NodeId, fault: String, ty: &str) {
        let (raw, name, value) = (self.doc.raw_name(id), self.doc.raw_name(a), self.doc.value(a));
        self.report(id, false, fault);
        self.report(
            id,
            false,
            format!(
                "cvc-attribute.3: The value '{value}' of attribute '{name}' on element '{raw}' is not valid with \
                 respect to its type, '{ty}'."
            ),
        );
    }

    /// Prüft den Wert eines Attributs und liefert ihn mit angepasstem Leerraum.
    fn attribute_value(&mut self, id: NodeId, a: NodeId, ty: u32) -> Load<Option<Cow<'a, str>>> {
        let (schema, doc) = (self.schema, self.doc);
        match types::check(&schema.simple, ty, doc.value(a), &mut self.ids) {
            Ok(value) => Ok(Some(value)),
            Err(Fault::Refused(e)) => Err(e),
            Err(Fault::Invalid(fault)) => {
                self.invalid_attribute(id, a, fault, &schema.simple[ty as usize].name);
                Ok(None)
            }
        }
    }

    fn content(&mut self, id: NodeId, ty: TypeRef, complex: Option<&'a ComplexType>) -> Load<()> {
        let (schema, doc) = (self.schema, self.doc);
        let raw = doc.raw_name(id);
        let model = complex.map_or(Ok(None), |c| self.model(c))?;
        let simple = match (ty, complex.map(|c| &c.content)) {
            (TypeRef::Simple(s), _) | (_, Some(&Content::Simple(s))) => Some(s),
            _ => None,
        };
        let element_only = matches!(complex.map(|c| &c.content), Some(Content::Elements { mixed: false, .. }));
        let mut cursor = Cursor::default();
        let mut append = simple.is_some();
        let (mut has_elements, mut has_text, mut stray_text) = (false, false, false);
        for child in doc.children(id) {
            match doc.kind(child) {
                Kind::Text => {
                    let value = doc.value(child);
                    has_text |= !value.is_empty();
                    stray_text |= element_only && !value.bytes().all(crate::xml::is_space);
                    if append && self.text.is_empty() {
                        self.text = Cow::Borrowed(value);
                    } else if append {
                        self.text.to_mut().push_str(value);
                    }
                }
                Kind::Element => {
                    has_elements = true;
                    // Hinter einem Kindelement sammelt Xerces keinen Text mehr. Geprüft wird dann der
                    // Text des letzten Kindes; der Fehler „keine Kindelemente erlaubt“ steht schon fest.
                    append = false;
                    let mut found = Found::Nothing;
                    if let Some(model) = model {
                        let step = model.step(&mut cursor, |part| self.matches(child, part));
                        if step.unexpected {
                            let message = self.unexpected(child, model, &cursor);
                            self.report(child, false, message);
                        }
                        found = match step.part.map(|p| &model.part(p).leaf) {
                            Some(Leaf::Element(e)) => Found::Element(*e),
                            Some(Leaf::Any(wildcard)) => Found::Any(wildcard.process),
                            None => Found::Nothing,
                        };
                    }
                    self.element(child, found)?;
                }
                _ => {}
            }
        }
        if let Some(simple) = simple {
            let text = std::mem::take(&mut self.text);
            if has_elements {
                let message = match complex {
                    None => format!(
                        "cvc-type.3.1.2: Element '{raw}' is a simple type, so it must have no element information \
                         item [children]."
                    ),
                    Some(_) => no_elements(raw),
                };
                self.report(id, true, message);
            }
            match types::check(&schema.simple, simple, &text, &mut self.ids) {
                Ok(_) => {}
                Err(Fault::Refused(e)) => return Err(e),
                Err(Fault::Invalid(fault)) => {
                    self.report(id, true, fault);
                    let message = match complex {
                        None => format!("cvc-type.3.1.3: The value '{text}' of element '{raw}' is not valid."),
                        Some(_) => no_elements(raw),
                    };
                    self.report(id, true, message);
                }
            }
            self.text = text;
            return Ok(());
        }
        let Some(model) = model else {
            if has_elements || has_text {
                self.report(
                    id,
                    true,
                    format!(
                        "cvc-complex-type.2.1: Element '{raw}' must have no character or element information item \
                         [children], because the type's content type is empty."
                    ),
                );
            }
            return Ok(());
        };
        if stray_text {
            self.report(
                id,
                true,
                format!(
                    "cvc-complex-type.2.3: Element '{raw}' cannot have character [children], because the type's \
                     content type is element-only."
                ),
            );
        }
        if !model.complete(&cursor) {
            let message = self.incomplete(raw, model, &cursor);
            self.report(id, true, message);
        }
        Ok(())
    }

    /// Name oder Platzhalter, wie ihn Xerces schreibt.
    fn term(&self, part: &Part) -> String {
        let names = &self.schema.names;
        match &part.leaf {
            Leaf::Element(e) => names.display(self.schema.elements[*e as usize].name),
            Leaf::Any(wildcard) => wildcard.display(&names.uris),
        }
    }

    fn list(&self, model: &Model, parts: &[u32]) -> String {
        let parts: Vec<String> = parts.iter().map(|&p| self.term(model.part(p))).collect();
        format!("{{{}}}", parts.join(", "))
    }

    /// Meldung zu einem Element, das an dieser Stelle nicht kommen darf.
    fn unexpected(&self, id: NodeId, model: &Model, cursor: &Cursor) -> String {
        let doc = self.doc;
        let raw = doc.raw_name(id);
        let expected = model.expected(cursor);
        let list = self.list(model, &expected.parts);
        let counted = expected.counted.map(|(part, count)| (model.part(part), count));
        if expected.parts.is_empty() {
            if let Some((part, count)) = counted
                && count >= part.max
            {
                let (name, max) = (self.term(part), part.max);
                return format!(
                    "cvc-complex-type.2.4.f: '{name}' can occur a maximum of '{max}' times in the current sequence. \
                     This limit was exceeded. No child element is expected at this point."
                );
            }
            return format!(
                "cvc-complex-type.2.4.d: Invalid content was found starting with element '{raw}'. No child element is \
                 expected at this point."
            );
        }
        if let Some((part, count)) = counted {
            let (name, min, max) = (self.term(part), part.min, part.max);
            if count < min {
                let start = format!(
                    "Invalid content was found starting with element '{raw}'. '{name}' is expected to occur a minimum \
                     of '{min}' times in the current sequence."
                );
                return missing(["g", "h"], &start, min - count);
            }
            if count >= max && max != super::model::UNBOUNDED {
                return format!(
                    "cvc-complex-type.2.4.e: '{raw}' can occur a maximum of '{max}' times in the current sequence. \
                     This limit was exceeded. At this point one of '{list}' is expected."
                );
            }
        }
        let name = match (doc.namespace(id), doc.local_name(id)) {
            ("", local) => local.to_string(),
            (uri, local) => format!("{{\"{uri}\":{local}}}"),
        };
        format!(
            "cvc-complex-type.2.4.a: Invalid content was found starting with element '{name}'. One of '{list}' is \
             expected."
        )
    }

    /// Meldung zu einem Element, dem am Ende noch etwas fehlt.
    fn incomplete(&self, raw: &str, model: &Model, cursor: &Cursor) -> String {
        let expected = model.expected(cursor);
        if let Some((part, count)) = expected.counted {
            let part = model.part(part);
            if count < part.min {
                let (name, min) = (self.term(part), part.min);
                let start = format!(
                    "The content of element '{raw}' is not complete. '{name}' is expected to occur a minimum of \
                     '{min}' times."
                );
                return missing(["i", "j"], &start, min - count);
            }
        }
        let list = self.list(model, &expected.parts);
        format!("cvc-complex-type.2.4.b: The content of element '{raw}' is not complete. One of '{list}' is expected.")
    }
}

fn no_elements(raw: &str) -> String {
    format!("cvc-complex-type.2.2: Element '{raw}' must have no element [children], and the value must be valid.")
}

/// Meldung, dass ein Element zu selten vorkommt: eigene Kennung für „eins fehlt“ und „mehrere“.
fn missing(codes: [&str; 2], start: &str, count: u32) -> String {
    if count == 1 {
        return format!(
            "cvc-complex-type.2.4.{}: {start} One more instance is required to satisfy this constraint.",
            codes[0]
        );
    }
    format!(
        "cvc-complex-type.2.4.{}: {start} '{count}' more instances are required to satisfy this constraint.",
        codes[1]
    )
}
