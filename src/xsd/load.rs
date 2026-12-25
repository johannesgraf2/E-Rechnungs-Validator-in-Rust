//! Lädt ein Schema mit allen Dateien, die es einbindet.
//!
//! Die Schemas stammen von den Herausgebern der Formate und gelten als in sich richtig; geprüft
//! wird nur, dass der Prüfkern alles versteht, was darin steht.

use super::model::{self, Allowed, Particle, Process, Term, UNBOUNDED, Wildcard};
use super::types::{self, ANY_SIMPLE, Atom, Facets, SimpleType, Space, Variety};
use super::{ANY_TYPE, Attribute, AttributeUse, ComplexType, Content, Element, Names, Schema, TypeRef, XSD};
use crate::decimal::Decimal;
use crate::xml::{Document, NodeId};
use crate::xpath::regex::{Flavor, compile};
use crate::{Load, LoadError, bad, resolve};
use std::collections::HashMap;
use std::io;
use std::sync::OnceLock;

/// Eine Schemadatei.
struct Source {
    location: String,
    doc: Document,
    /// Zielnamensraum.
    namespace: u32,
    qualified_elements: bool,
    qualified_attributes: bool,
}

/// Datei und Knoten einer Deklaration.
type Place = (usize, NodeId);

struct Loader<'a> {
    sources: &'a [Source],
    names: Names,
    simple: Vec<Option<SimpleType>>,
    complex: Vec<Option<ComplexType>>,
    elements: Vec<Element>,
    attributes: Vec<Attribute>,
    types: HashMap<u32, TypeRef>,
    global_elements: HashMap<u32, u32>,
    global_attributes: HashMap<u32, u32>,
    /// Globale Typen, die noch zu lesen sind.
    pending: HashMap<TypeRef, Place>,
}

impl std::hash::Hash for TypeRef {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            TypeRef::Simple(id) => (0u8, id).hash(state),
            TypeRef::Complex(id) => (1u8, id).hash(state),
        }
    }
}

impl Schema {
    /// Lädt ein Schema. `read` liefert den Inhalt einer Datei; die Namen sind Pfade relativ zum
    /// selben Ordner wie `location`, mit `/` als Trenner.
    pub fn load(location: &str, read: &dyn Fn(&str) -> io::Result<Vec<u8>>) -> Load<Schema> {
        let mut names = Names::new();
        let sources = read_sources(location, read, &mut names)?;
        let mut loader = Loader {
            sources: &sources,
            names,
            simple: types::built_in().into_iter().map(Some).collect(),
            complex: vec![Some(any_type())],
            elements: Vec::new(),
            attributes: Vec::new(),
            types: HashMap::new(),
            global_elements: HashMap::new(),
            global_attributes: HashMap::new(),
            pending: HashMap::new(),
        };
        loader.run()?;
        let missing = || LoadError("Ein Typ wurde nicht gelesen".into());
        Ok(Schema {
            names: loader.names,
            simple: loader.simple.into_iter().collect::<Option<_>>().ok_or_else(missing)?,
            complex: loader.complex.into_iter().collect::<Option<_>>().ok_or_else(missing)?,
            elements: loader.elements,
            attributes: loader.attributes,
            global_types: loader.types,
            global_elements: loader.global_elements,
            global_attributes: loader.global_attributes,
        })
    }
}

/// `xs:anyType`: beliebiger Inhalt und beliebige Attribute.
fn any_type() -> ComplexType {
    let wildcard = Wildcard { allowed: Allowed::Any, process: Process::Lax };
    ComplexType {
        name: "anyType".into(),
        base: TypeRef::Complex(ANY_TYPE),
        is_abstract: false,
        content: Content::Elements {
            mixed: true,
            particle: Some(Particle { min: 0, max: UNBOUNDED, term: Term::Any(wildcard.clone()) }),
        },
        uses: Vec::new(),
        wildcard: Some(wildcard),
        model: OnceLock::new(),
    }
}

/// Liest die Datei und alles, was sie einbindet.
fn read_sources(location: &str, read: &dyn Fn(&str) -> io::Result<Vec<u8>>, names: &mut Names) -> Load<Vec<Source>> {
    let mut sources: Vec<Source> = Vec::new();
    // Ort und erwarteter Namensraum.
    let mut open: Vec<(String, Option<u32>)> = vec![(resolve("", location)?, None)];
    while let Some((location, expected)) = open.pop() {
        if sources.iter().any(|s| s.location == location) {
            continue;
        }
        let bytes = read(&location).map_err(|e| LoadError(format!("{location}: {e}")))?;
        let doc = Document::parse_rule_file(&bytes).map_err(|e| LoadError(format!("{location}: {e}")))?;
        let root = doc.root_element();
        if doc.namespace(root) != XSD || doc.local_name(root) != "schema" {
            return bad(format!("{location} ist kein XML-Schema"));
        }
        let namespace = names.intern_uri(doc.attr(root, "targetNamespace").unwrap_or(""));
        if expected.is_some_and(|e| e != namespace) {
            return bad(format!("{location} hat einen anderen Namensraum als die Stelle, die es einbindet"));
        }
        for id in doc.child_elements(root) {
            let kind = doc.local_name(id);
            if doc.namespace(id) != XSD || !matches!(kind, "import" | "include") {
                continue;
            }
            let Some(target) = doc.attr(id, "schemaLocation") else { continue };
            let target = resolve(&location, target)?;
            let expected =
                if kind == "include" { namespace } else { names.intern_uri(doc.attr(id, "namespace").unwrap_or("")) };
            open.push((target, Some(expected)));
        }
        let qualified = |attribute: &str| match doc.attr(root, attribute) {
            None | Some("unqualified") => Ok(false),
            Some("qualified") => Ok(true),
            Some(other) => bad(format!("{location}: {attribute}=\"{other}\" ist unbekannt")),
        };
        let (qualified_elements, qualified_attributes) =
            (qualified("elementFormDefault")?, qualified("attributeFormDefault")?);
        sources.push(Source { location, namespace, qualified_elements, qualified_attributes, doc });
    }
    Ok(sources)
}

impl<'a> Loader<'a> {
    fn doc(&self, s: usize) -> &'a Document {
        &self.sources[s].doc
    }

    fn fail<T>(&self, (s, id): Place, message: impl std::fmt::Display) -> Load<T> {
        let line = self.doc(s).start(id).0;
        bad(format!("{}, Zeile {line}: {message}", self.sources[s].location))
    }

    /// Lehnt Attribute ab, deren Bedeutung der Prüfkern nicht kennt.
    fn only(&self, (s, id): Place, known: &[&str]) -> Load<()> {
        let doc = self.doc(s);
        for a in doc.attributes(id) {
            let name = doc.local_name(a);
            if doc.namespace(a).is_empty() && name != "id" && !known.contains(&name) {
                return self.fail((s, id), format_args!("{name}=\"{}\" wird nicht unterstützt", doc.value(a)));
            }
        }
        Ok(())
    }

    /// Kindelemente ohne Anmerkungen.
    fn children(&self, (s, id): Place) -> Load<Vec<NodeId>> {
        let doc = self.doc(s);
        let mut out = Vec::new();
        for child in doc.child_elements(id) {
            if doc.namespace(child) != XSD {
                return self.fail((s, child), "fremdes Element im Schema");
            }
            if doc.local_name(child) != "annotation" {
                out.push(child);
            }
        }
        Ok(out)
    }

    fn unsupported<T>(&self, (s, id): Place) -> Load<T> {
        self.fail((s, id), format_args!("xs:{} wird hier nicht unterstützt", self.doc(s).local_name(id)))
    }

    fn flag(&self, (s, id): Place, name: &str) -> Load<bool> {
        match self.doc(s).attr(id, name) {
            None | Some("false" | "0") => Ok(false),
            Some("true" | "1") => Ok(true),
            Some(other) => self.fail((s, id), format_args!("{name}=\"{other}\" ist kein Wahrheitswert")),
        }
    }

    fn run(&mut self) -> Load<()> {
        // Erst alle globalen Namen erfassen, dann ihre Inhalte: So dürfen sie aufeinander verweisen.
        let mut open: Vec<(TypeRef, Place)> = Vec::new();
        let mut elements: Vec<(u32, Place)> = Vec::new();
        let mut attributes: Vec<(u32, Place)> = Vec::new();
        for s in 0..self.sources.len() {
            let doc = self.doc(s);
            let root = doc.root_element();
            self.only((s, root), &["targetNamespace", "elementFormDefault", "attributeFormDefault", "version"])?;
            for id in self.children((s, root))? {
                let place = (s, id);
                let kind = doc.local_name(id);
                if matches!(kind, "import" | "include") {
                    continue;
                }
                let Some(name) = doc.attr(id, "name") else { return self.fail(place, "Name fehlt") };
                let name = self.names.intern(self.sources[s].namespace, name);
                let duplicate = match kind {
                    "complexType" => {
                        self.complex.push(None);
                        let ty = TypeRef::Complex(self.complex.len() as u32 - 1);
                        open.push((ty, place));
                        self.types.insert(name, ty).is_some()
                    }
                    "simpleType" => {
                        self.simple.push(None);
                        let ty = TypeRef::Simple(self.simple.len() as u32 - 1);
                        open.push((ty, place));
                        self.types.insert(name, ty).is_some()
                    }
                    "element" => {
                        let ty = TypeRef::Complex(ANY_TYPE);
                        self.elements.push(Element { name, ty, is_abstract: false });
                        let id = self.elements.len() as u32 - 1;
                        elements.push((id, place));
                        self.global_elements.insert(name, id).is_some()
                    }
                    "attribute" => {
                        self.attributes.push(Attribute { name, ty: ANY_SIMPLE, fixed: None });
                        let id = self.attributes.len() as u32 - 1;
                        attributes.push((id, place));
                        self.global_attributes.insert(name, id).is_some()
                    }
                    _ => return self.unsupported(place),
                };
                if duplicate {
                    return self.fail(place, format_args!("{} ist doppelt erklärt", self.names.display(name)));
                }
            }
        }
        self.pending = open.iter().copied().collect();
        for (ty, _) in open {
            self.ensure(ty)?;
        }
        for (id, place) in attributes {
            self.only(place, &["name", "type", "default", "fixed"])?;
            let ty = self.attribute_type(place)?;
            let fixed = self.fixed_value(place, ty)?;
            let attribute = &mut self.attributes[id as usize];
            (attribute.ty, attribute.fixed) = (ty, fixed);
        }
        for (id, place) in elements {
            self.only(place, &["name", "type", "abstract", "nillable"])?;
            let ty = self.element_type(place)?;
            let is_abstract = self.flag(place, "abstract")?;
            let element = &mut self.elements[id as usize];
            (element.ty, element.is_abstract) = (ty, is_abstract);
        }
        Ok(())
    }

    /// Sorgt dafür, dass der Typ gelesen ist.
    fn ensure(&mut self, ty: TypeRef) -> Load<()> {
        let known = match ty {
            TypeRef::Simple(id) => self.simple[id as usize].is_some(),
            TypeRef::Complex(id) => self.complex[id as usize].is_some(),
        };
        if known {
            return Ok(());
        }
        let Some(place) = self.pending.remove(&ty) else {
            return bad("Ein Typ ist von sich selbst abgeleitet");
        };
        let name = self.doc(place.0).attr(place.1, "name").unwrap_or("").to_string();
        match ty {
            TypeRef::Simple(id) => {
                let ty = self.simple_type(place, name)?;
                self.simple[id as usize] = Some(ty);
            }
            TypeRef::Complex(id) => {
                let ty = self.complex_type(place, name)?;
                self.complex[id as usize] = Some(ty);
            }
        }
        Ok(())
    }

    fn simple(&mut self, id: u32) -> Load<&SimpleType> {
        self.ensure(TypeRef::Simple(id))?;
        Ok(self.simple[id as usize].as_ref().expect("gerade gelesen"))
    }

    /// Namensraum und lokaler Name eines Verweises (`cbc:IDType`).
    fn reference(&self, (s, id): Place, text: &'a str) -> Load<(&'a str, &'a str)> {
        let text = text.trim();
        let (prefix, local) = text.split_once(':').unwrap_or(("", text));
        match self.doc(s).lookup_prefix(id, prefix) {
            Some(uri) => Ok((uri, local)),
            None => self.fail((s, id), format_args!("Präfix von \"{text}\" ist nicht erklärt")),
        }
    }

    fn type_ref(&self, place: Place, text: &'a str) -> Load<TypeRef> {
        let (uri, local) = self.reference(place, text)?;
        if uri == XSD {
            if local == "anyType" {
                return Ok(TypeRef::Complex(ANY_TYPE));
            }
            return match types::built_in_id(local) {
                Some(id) => Ok(TypeRef::Simple(id)),
                None => self.fail(place, format_args!("Datentyp xs:{local} wird nicht unterstützt")),
            };
        }
        match self.names.uri(uri).and_then(|u| self.names.get(u, local)).and_then(|n| self.types.get(&n)) {
            Some(&ty) => Ok(ty),
            None => self.fail(place, format_args!("Typ \"{text}\" fehlt")),
        }
    }

    fn simple_ref(&self, place: Place, text: &'a str) -> Load<u32> {
        match self.type_ref(place, text)? {
            TypeRef::Simple(id) => Ok(id),
            TypeRef::Complex(_) => self.fail(place, format_args!("\"{text}\" ist kein einfacher Typ")),
        }
    }

    /// Name eines Typs, der keinen eigenen hat; so steht er auch bei Xerces in den Meldungen.
    fn anonymous(&self, (s, id): Place) -> String {
        let doc = self.doc(s);
        let mut name = String::from("#AnonType_");
        let mut parent = doc.parent(id);
        while let Some(p) = parent.filter(|&p| p != doc.root_element()) {
            name.push_str(doc.attr(p, "name").unwrap_or(""));
            parent = doc.parent(p);
        }
        name
    }

    fn inline_simple(&mut self, place: Place) -> Load<u32> {
        let ty = self.simple_type(place, self.anonymous(place))?;
        self.simple.push(Some(ty));
        Ok(self.simple.len() as u32 - 1)
    }

    fn element_type(&mut self, place: Place) -> Load<TypeRef> {
        let doc = self.doc(place.0);
        if self.flag(place, "nillable")? {
            return self.fail(place, "nillable=\"true\" wird nicht unterstützt");
        }
        let children = self.children(place)?;
        match (doc.attr(place.1, "type"), children.as_slice()) {
            (Some(name), []) => self.type_ref(place, name),
            (None, []) => Ok(TypeRef::Complex(ANY_TYPE)),
            (None, &[child]) if doc.local_name(child) == "simpleType" => {
                self.inline_simple((place.0, child)).map(TypeRef::Simple)
            }
            (None, &[child]) if doc.local_name(child) == "complexType" => {
                let child = (place.0, child);
                let ty = self.complex_type(child, self.anonymous(child))?;
                self.complex.push(Some(ty));
                Ok(TypeRef::Complex(self.complex.len() as u32 - 1))
            }
            (_, all) => self.unsupported((place.0, all[all.len() - 1])),
        }
    }

    fn attribute_type(&mut self, place: Place) -> Load<u32> {
        let doc = self.doc(place.0);
        let children = self.children(place)?;
        match (doc.attr(place.1, "type"), children.as_slice()) {
            (Some(name), []) => self.simple_ref(place, name),
            (None, []) => Ok(ANY_SIMPLE),
            (None, &[child]) if doc.local_name(child) == "simpleType" => self.inline_simple((place.0, child)),
            (_, all) => self.unsupported((place.0, all[all.len() - 1])),
        }
    }

    /// Fester Wert eines Attributs. Verglichen wird er als Text, daher nur bei Texttypen.
    fn fixed_value(&mut self, place: Place, ty: u32) -> Load<Option<String>> {
        let Some(value) = self.doc(place.0).attr(place.1, "fixed") else { return Ok(None) };
        let ty = self.simple(ty)?;
        match ty.variety {
            Variety::Atomic(atom) if atom.is_text() => Ok(Some(types::normalize(value, ty.space).into_owned())),
            _ => self.fail(place, "fixed wird bei diesem Datentyp nicht unterstützt"),
        }
    }

    fn attribute_use(&mut self, place: Place) -> Load<AttributeUse> {
        self.only(place, &["name", "ref", "type", "use", "default", "fixed", "form"])?;
        let (s, id) = place;
        let doc = self.doc(s);
        let (required, prohibited) = match doc.attr(id, "use") {
            None | Some("optional") => (false, false),
            Some("required") => (true, false),
            Some("prohibited") => (false, true),
            Some(other) => return self.fail(place, format_args!("use=\"{other}\" ist unbekannt")),
        };
        let attribute = if let Some(target) = doc.attr(id, "ref") {
            let (uri, local) = self.reference(place, target)?;
            let name = self.names.uri(uri).and_then(|u| self.names.get(u, local));
            match name.and_then(|n| self.global_attributes.get(&n)) {
                Some(&attribute) => attribute,
                None => return self.fail(place, format_args!("Attribut \"{target}\" fehlt")),
            }
        } else {
            let Some(name) = doc.attr(id, "name") else { return self.fail(place, "Name fehlt") };
            let qualified = self.form(place, self.sources[s].qualified_attributes)?;
            let name = self.names.intern(if qualified { self.sources[s].namespace } else { 0 }, name);
            let ty = self.attribute_type(place)?;
            self.attributes.push(Attribute { name, ty, fixed: None });
            self.attributes.len() as u32 - 1
        };
        let fixed = self.fixed_value(place, self.attributes[attribute as usize].ty)?;
        Ok(AttributeUse { attribute, required, prohibited, fixed })
    }

    fn form(&self, place: Place, default: bool) -> Load<bool> {
        match self.doc(place.0).attr(place.1, "form") {
            None => Ok(default),
            Some("qualified") => Ok(true),
            Some("unqualified") => Ok(false),
            Some(other) => self.fail(place, format_args!("form=\"{other}\" ist unbekannt")),
        }
    }

    fn wildcard(&mut self, place: Place) -> Load<Wildcard> {
        let doc = self.doc(place.0);
        let target = self.sources[place.0].namespace;
        let allowed = match doc.attr(place.1, "namespace").map_or("##any", str::trim) {
            "##any" => Allowed::Any,
            "##other" => Allowed::Other(target),
            list => {
                let mut allowed = Vec::new();
                for uri in list.split_ascii_whitespace() {
                    let uri = match uri {
                        "##targetNamespace" => target,
                        "##local" => 0,
                        _ if uri.starts_with("##") => {
                            return self.fail(place, format_args!("namespace=\"{list}\" ist unbekannt"));
                        }
                        _ => self.names.intern_uri(uri),
                    };
                    if !allowed.contains(&uri) {
                        allowed.push(uri);
                    }
                }
                Allowed::List(allowed)
            }
        };
        let process = match doc.attr(place.1, "processContents") {
            None | Some("strict") => Process::Strict,
            Some("lax") => Process::Lax,
            Some("skip") => Process::Skip,
            Some(other) => return self.fail(place, format_args!("processContents=\"{other}\" ist unbekannt")),
        };
        Ok(Wildcard { allowed, process })
    }

    /// `minOccurs` und `maxOccurs`.
    fn occurs(&self, place: Place) -> Load<(u32, u32)> {
        let number = |name: &str| match self.doc(place.0).attr(place.1, name).map(str::trim) {
            None => Ok(1),
            Some("unbounded") if name == "maxOccurs" => Ok(UNBOUNDED),
            Some(text) => match text.parse::<u32>() {
                Ok(n) if n < UNBOUNDED => Ok(n),
                _ => self.fail(place, format_args!("{name}=\"{text}\" ist keine Anzahl")),
            },
        };
        let (min, max) = (number("minOccurs")?, number("maxOccurs")?);
        if min > max {
            return self.fail(place, "minOccurs ist größer als maxOccurs");
        }
        Ok((min, max))
    }

    /// Bestandteil eines Inhaltsmodells; `maxOccurs="0"` heißt, dass es ihn nicht gibt.
    fn particle(&mut self, place: Place) -> Load<Option<Particle>> {
        let (s, id) = place;
        let doc = self.doc(s);
        let (min, max) = self.occurs(place)?;
        let kind = doc.local_name(id);
        let term = match kind {
            "element" => Term::Element(self.local_element(place)?),
            "any" => {
                self.only(place, &["namespace", "processContents", "minOccurs", "maxOccurs"])?;
                Term::Any(self.wildcard(place)?)
            }
            "sequence" | "choice" => {
                self.only(place, &["minOccurs", "maxOccurs"])?;
                let mut parts = Vec::new();
                for child in self.children(place)? {
                    parts.extend(self.particle((s, child))?);
                }
                if kind == "choice" { Term::Choice(parts) } else { Term::Sequence(parts) }
            }
            _ => return self.unsupported(place),
        };
        Ok((max > 0).then_some(Particle { min, max, term }))
    }

    fn local_element(&mut self, place: Place) -> Load<u32> {
        let (s, id) = place;
        let doc = self.doc(s);
        if let Some(target) = doc.attr(id, "ref") {
            self.only(place, &["ref", "minOccurs", "maxOccurs"])?;
            let (uri, local) = self.reference(place, target)?;
            let name = self.names.uri(uri).and_then(|u| self.names.get(u, local));
            return match name.and_then(|n| self.global_elements.get(&n)) {
                Some(&element) => Ok(element),
                None => self.fail(place, format_args!("Element \"{target}\" fehlt")),
            };
        }
        self.only(place, &["name", "type", "minOccurs", "maxOccurs", "form", "nillable"])?;
        let Some(name) = doc.attr(id, "name") else { return self.fail(place, "Name fehlt") };
        let qualified = self.form(place, self.sources[s].qualified_elements)?;
        let name = self.names.intern(if qualified { self.sources[s].namespace } else { 0 }, name);
        let ty = self.element_type(place)?;
        self.elements.push(Element { name, ty, is_abstract: false });
        Ok(self.elements.len() as u32 - 1)
    }

    /// Attribute eines Typs in der Reihenfolge des Schemas.
    fn attributes(&mut self, s: usize, nodes: &[NodeId]) -> Load<(Vec<AttributeUse>, Option<Wildcard>)> {
        let mut uses = Vec::new();
        let mut wildcard = None;
        for &id in nodes {
            match self.doc(s).local_name(id) {
                "attribute" if wildcard.is_none() => uses.push(self.attribute_use((s, id))?),
                "anyAttribute" if wildcard.is_none() => {
                    self.only((s, id), &["namespace", "processContents"])?;
                    wildcard = Some(self.wildcard((s, id))?);
                }
                _ => return self.unsupported((s, id)),
            }
        }
        Ok((uses, wildcard))
    }

    /// Ergänzt die Attribute des Basistyps. Bei einer Erweiterung gilt auch dessen Platzhalter.
    fn inherit(
        &self,
        place: Place,
        mut uses: Vec<AttributeUse>,
        wildcard: Option<Wildcard>,
        base: &ComplexType,
        extension: bool,
    ) -> Load<(Vec<AttributeUse>, Option<Wildcard>)> {
        if extension {
            uses.retain(|u| !u.prohibited);
        }
        let name = |u: &AttributeUse| self.attributes[u.attribute as usize].name;
        for inherited in &base.uses {
            if !uses.iter().any(|u| name(u) == name(inherited)) {
                uses.push(inherited.clone());
            }
        }
        uses.retain(|u| !u.prohibited);
        let wildcard = match (wildcard, &base.wildcard) {
            (own, Some(_)) if !extension => own,
            (own, None) => own,
            (None, Some(base)) => Some(base.clone()),
            // Vereinigung der erlaubten Namensräume.
            (Some(own), Some(base)) if own.allowed == base.allowed || own.allowed == Allowed::Any => Some(own),
            (Some(own), Some(base)) if base.allowed == Allowed::Any => {
                Some(Wildcard { allowed: Allowed::Any, process: own.process })
            }
            _ => return self.fail(place, "Diese Kombination von xs:anyAttribute wird nicht unterstützt"),
        };
        Ok((uses, wildcard))
    }

    fn complex_type(&mut self, place: Place, name: String) -> Load<ComplexType> {
        self.only(place, &["name", "mixed", "abstract", "final"])?;
        let (s, _) = place;
        let doc = self.doc(s);
        let mixed = self.flag(place, "mixed")?;
        let is_abstract = self.flag(place, "abstract")?;
        let children = self.children(place)?;
        let kind = children.first().map(|&c| doc.local_name(c));
        let (base, content, uses, wildcard) = match (kind, children.as_slice()) {
            (Some("simpleContent"), &[content]) => self.simple_content((s, content))?,
            (Some("complexContent"), &[content]) => self.complex_content((s, content), mixed)?,
            _ => {
                let (particle, uses, wildcard) = self.body(s, &children)?;
                let mut uses = uses;
                uses.retain(|u| !u.prohibited);
                (TypeRef::Complex(ANY_TYPE), content(mixed, particle), uses, wildcard)
            }
        };
        if let Content::Elements { particle: Some(particle), .. } = &content
            && let Err(why) = model::check(particle)
        {
            return self.fail(place, format_args!("Inhaltsmodell wird nicht unterstützt: {why}"));
        }
        Ok(ComplexType { name, base, is_abstract, content, uses, wildcard, model: OnceLock::new() })
    }

    /// Höchstens eine Gruppe, dahinter die Attribute.
    #[allow(clippy::type_complexity)]
    fn body(&mut self, s: usize, children: &[NodeId]) -> Load<(Option<Particle>, Vec<AttributeUse>, Option<Wildcard>)> {
        let mut rest = children;
        let mut particle = None;
        if let Some((&first, others)) = children.split_first()
            && matches!(self.doc(s).local_name(first), "sequence" | "choice")
        {
            rest = others;
            particle = self.particle((s, first))?;
            if self.children((s, first))?.is_empty() {
                particle = None;
            }
        }
        let (uses, wildcard) = self.attributes(s, rest)?;
        Ok((particle, uses, wildcard))
    }

    /// Basistyp und Kinder von `xs:extension` oder `xs:restriction`; `true` heißt Erweiterung.
    fn derivation(&mut self, place: Place) -> Load<(bool, Place, TypeRef, Vec<NodeId>)> {
        let (s, id) = place;
        let doc = self.doc(s);
        let children = self.children(place)?;
        let &[child] = children.as_slice() else { return self.fail(place, "xs:extension oder xs:restriction fehlt") };
        let extension = match doc.local_name(child) {
            "extension" => true,
            "restriction" => false,
            _ => return self.unsupported((s, child)),
        };
        self.only((s, child), &["base"])?;
        let Some(base) = doc.attr(child, "base") else { return self.fail((s, id), "Basistyp fehlt") };
        let base = self.type_ref((s, child), base)?;
        self.ensure(base)?;
        Ok((extension, (s, child), base, self.children((s, child))?))
    }

    #[allow(clippy::type_complexity)]
    fn simple_content(&mut self, place: Place) -> Load<(TypeRef, Content, Vec<AttributeUse>, Option<Wildcard>)> {
        self.only(place, &[])?;
        let (extension, child, base, children) = self.derivation(place)?;
        let s = place.0;
        let base_simple = match base {
            TypeRef::Simple(id) if extension => id,
            TypeRef::Complex(id) => match self.complex[id as usize].as_ref().expect("schon gelesen").content {
                Content::Simple(simple) => simple,
                _ => return self.fail(child, "Der Basistyp hat keinen einfachen Inhalt"),
            },
            TypeRef::Simple(_) => return self.fail(child, "xs:restriction braucht hier einen komplexen Basistyp"),
        };
        let mut simple = base_simple;
        let mut rest = children.as_slice();
        if !extension {
            let facets = children.iter().take_while(|&&c| !is_attribute(self.doc(s).local_name(c))).count();
            let name = self.anonymous(place);
            let ty = self.restriction(s, name, base_simple, &children[..facets])?;
            self.simple.push(Some(ty));
            simple = self.simple.len() as u32 - 1;
            rest = &children[facets..];
        }
        let (uses, wildcard) = self.attributes(s, rest)?;
        let (uses, wildcard) = match base {
            TypeRef::Simple(_) => (uses.into_iter().filter(|u| !u.prohibited).collect(), wildcard),
            TypeRef::Complex(id) => {
                let base = self.complex[id as usize].as_ref().expect("schon gelesen");
                self.inherit(child, uses, wildcard, base, extension)?
            }
        };
        Ok((base, Content::Simple(simple), uses, wildcard))
    }

    #[allow(clippy::type_complexity)]
    fn complex_content(
        &mut self,
        place: Place,
        mixed: bool,
    ) -> Load<(TypeRef, Content, Vec<AttributeUse>, Option<Wildcard>)> {
        self.only(place, &["mixed"])?;
        let mixed = if self.doc(place.0).attr(place.1, "mixed").is_some() { self.flag(place, "mixed")? } else { mixed };
        let (extension, child, base, children) = self.derivation(place)?;
        let TypeRef::Complex(id) = base else { return self.fail(child, "Der Basistyp ist kein komplexer Typ") };
        let (particle, uses, wildcard) = self.body(place.0, &children)?;
        let base_type = self.complex[id as usize].as_ref().expect("schon gelesen");
        let own = content(mixed, particle);
        let content = match (own, &base_type.content) {
            (own, _) if !extension => own,
            (Content::Empty, inherited) => inherited.clone(),
            (own, Content::Empty) => own,
            (
                Content::Elements { mixed, particle: own },
                Content::Elements { mixed: base_mixed, particle: inherited },
            ) if mixed == *base_mixed => {
                let parts = inherited.iter().cloned().chain(own).collect();
                Content::Elements { mixed, particle: Some(Particle { min: 1, max: 1, term: Term::Sequence(parts) }) }
            }
            _ => return self.fail(child, "Die Erweiterung passt nicht zum Inhalt des Basistyps"),
        };
        let (uses, wildcard) = self.inherit(child, uses, wildcard, base_type, extension)?;
        Ok((base, content, uses, wildcard))
    }

    fn simple_type(&mut self, place: Place, name: String) -> Load<SimpleType> {
        self.only(place, &["name", "final"])?;
        let (s, _) = place;
        let doc = self.doc(s);
        let children = self.children(place)?;
        let &[id] = children.as_slice() else { return self.fail(place, "Ableitung fehlt") };
        let child = (s, id);
        let parts = self.children(child)?;
        let is_simple = |id: NodeId| doc.local_name(id) == "simpleType";
        match doc.local_name(id) {
            "restriction" => {
                self.only(child, &["base"])?;
                let (base, facets) = match (doc.attr(id, "base"), parts.as_slice()) {
                    (Some(base), facets) => (self.simple_ref(child, base)?, facets),
                    (None, [first, facets @ ..]) if is_simple(*first) => (self.inline_simple((s, *first))?, facets),
                    _ => return self.fail(child, "Basistyp fehlt"),
                };
                self.restriction(s, name, base, facets)
            }
            "list" => {
                self.only(child, &["itemType"])?;
                let item = match (doc.attr(id, "itemType"), parts.as_slice()) {
                    (Some(item), []) => self.simple_ref(child, item)?,
                    (None, &[inline]) if is_simple(inline) => self.inline_simple((s, inline))?,
                    _ => return self.fail(child, "Typ der Einträge fehlt"),
                };
                if !matches!(self.simple(item)?.variety, Variety::Atomic(_)) {
                    return self.fail(child, "Listen aus Listen oder Vereinigungen werden nicht unterstützt");
                }
                Ok(derived(name, Variety::List(item)))
            }
            "union" => {
                self.only(child, &["memberTypes"])?;
                let mut members = Vec::new();
                for member in doc.attr(id, "memberTypes").unwrap_or("").split_ascii_whitespace() {
                    members.push(self.simple_ref(child, member)?);
                }
                for &part in &parts {
                    if !is_simple(part) {
                        return self.unsupported((s, part));
                    }
                    members.push(self.inline_simple((s, part))?);
                }
                for &member in &members {
                    self.simple(member)?;
                }
                Ok(derived(name, Variety::Union(members)))
            }
            _ => self.unsupported(child),
        }
    }

    /// Schränkt einen Typ durch Vorgaben wie `maxLength` ein.
    fn restriction(&mut self, s: usize, name: String, base: u32, nodes: &[NodeId]) -> Load<SimpleType> {
        let inherited = self.simple(base)?.clone();
        let doc = self.doc(s);
        let mut f: Facets = inherited.facets.clone();
        let mut space = inherited.space;
        let mut patterns: Vec<&str> = Vec::new();
        let mut enumeration: Option<Vec<String>> = None;
        let atom = match inherited.variety {
            Variety::Atomic(atom) => Some(atom),
            _ => None,
        };
        let is_number = matches!(atom, Some(Atom::Decimal | Atom::Integer));
        let has_length = !matches!(inherited.variety, Variety::Union(_))
            && atom.is_none_or(|a| a.is_text() || matches!(a, Atom::Id | Atom::Base64));
        for &id in nodes {
            let place = (s, id);
            self.only(place, &["value", "fixed"])?;
            let kind = doc.local_name(id);
            let Some(value) = doc.attr(id, "value") else { return self.fail(place, "value fehlt") };
            let count = || match value.trim().parse::<u32>() {
                Ok(n) => Ok(Some(n)),
                Err(_) => self.fail(place, format_args!("\"{value}\" ist keine Anzahl")),
            };
            let limit = || match Decimal::parse(value.trim())? {
                Some(n) => Ok(Some(n)),
                None => self.fail(place, format_args!("\"{value}\" ist keine Zahl")),
            };
            match kind {
                "length" if has_length => f.length = count()?,
                "minLength" if has_length => f.min_length = count()?,
                "maxLength" if has_length => f.max_length = count()?,
                "totalDigits" if is_number => f.total_digits = count()?,
                "fractionDigits" if is_number => f.fraction_digits = count()?,
                "maxInclusive" if is_number => (f.max_inclusive, f.max_exclusive) = (limit()?, None),
                "maxExclusive" if is_number => (f.max_inclusive, f.max_exclusive) = (None, limit()?),
                "minInclusive" if is_number => (f.min_inclusive, f.min_exclusive) = (limit()?, None),
                "minExclusive" if is_number => (f.min_inclusive, f.min_exclusive) = (None, limit()?),
                "pattern" if atom.is_some() => patterns.push(value),
                "enumeration" if atom.is_some_and(Atom::is_text) => {
                    enumeration.get_or_insert_default().push(types::normalize(value, inherited.space).into_owned());
                }
                "whiteSpace" if atom == Some(Atom::Text) => {
                    space = match value {
                        "preserve" => Space::Preserve,
                        "replace" => Space::Replace,
                        "collapse" => Space::Collapse,
                        _ => return self.fail(place, format_args!("whiteSpace=\"{value}\" ist unbekannt")),
                    };
                }
                _ => return self.unsupported(place),
            }
        }
        if enumeration.is_some() {
            f.enumeration = enumeration;
        }
        if !patterns.is_empty() {
            let source = patterns.join("|");
            let pattern = match compile(&source, "", Flavor::Schema) {
                Ok(pattern) => pattern,
                Err(e) => return self.fail((s, nodes[0]), e),
            };
            // Reihenfolge wie bei Xerces: eigenes Muster vorn, dahinter die geerbten rückwärts.
            f.patterns.reverse();
            f.patterns.insert(0, (pattern, source));
        }
        Ok(SimpleType { name, base: Some(base), space, variety: inherited.variety, facets: f })
    }
}

/// Liste oder Vereinigung; beide sind unmittelbar von `xs:anySimpleType` abgeleitet.
fn derived(name: String, variety: Variety) -> SimpleType {
    let space = if matches!(variety, Variety::List(_)) { Space::Collapse } else { Space::Preserve };
    SimpleType { name, base: Some(ANY_SIMPLE), space, variety, facets: Facets::default() }
}

fn content(mixed: bool, particle: Option<Particle>) -> Content {
    if mixed || particle.is_some() { Content::Elements { mixed, particle } } else { Content::Empty }
}

fn is_attribute(kind: &str) -> bool {
    matches!(kind, "attribute" | "attributeGroup" | "anyAttribute")
}
