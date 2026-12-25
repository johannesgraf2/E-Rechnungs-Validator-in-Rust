//! Liest die Konfiguration des KoSIT-Validators.
//!
//! Zu ihr gehört eine XSLT-Vorlage, die aus den Ergebnissen den Prüfbericht macht und dabei über
//! Annahme oder Zurückweisung entscheidet. Der Prüfkern bildet die Vorlagen der KoSIT selbst nach.
//! Damit eine Änderung daran auffällt, vergleicht er beim Laden ihren Bauplan mit dem bekannten.

use super::{Level, Resource, Scenario, Validator};
use crate::library::Library;
use crate::outline::{self, XSL};
use crate::xml::{Document, NodeId, collapse};
use crate::xpath::Query;
use crate::{Load, LoadError, bad, resolve};
use std::collections::HashMap;
use std::io;
use std::path::Path;

const SCENARIOS: &str = "http://www.xoev.de/de/validator/framework/1/scenarios";
/// Die einzige unterstützte Bedingung für die Annahme: Der Bericht empfiehlt sie.
const ACCEPT: &str = "/rep:report/rep:assessment[1]/rep:accept[1]";
/// Bauplan der allgemeinen Vorlage für den Prüfbericht.
const DEFAULT_REPORT: &str = include_str!("default-report.txt");
/// Bauplan der Vorlage, die außerdem Angaben zur Rechnung nennt.
const XRECHNUNG_REPORT: &str = include_str!("xrechnung-report.txt");

impl<'r> Validator<'r> {
    /// Liest eine Konfiguration aus einem Ordner: `scenarios.xml` und die Regeldateien daneben.
    pub fn open(path: &Path) -> Load<Validator<'static>> {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return bad(format!("{} ist keine Datei.", path.display()));
        };
        let folder = path.with_file_name("");
        Validator::load(name, move |file| std::fs::read(folder.join(file)))
    }

    /// Liest eine Konfiguration. `read` liefert den Inhalt einer Datei; die Namen sind Pfade relativ
    /// zum selben Ordner wie `location`, mit `/` als Trenner.
    pub fn load(location: &str, read: impl Fn(&str) -> io::Result<Vec<u8>> + Send + Sync + 'r) -> Load<Validator<'r>> {
        let config = parse(location, &read)?;
        let scenarios = Loader { doc: &config, location, read: &read, templates: HashMap::new() }.scenarios()?;
        Ok(Validator { config, scenarios, library: Library::new(read) })
    }
}

fn parse(location: &str, read: &dyn Fn(&str) -> io::Result<Vec<u8>>) -> Load<Document> {
    let bytes = read(location).map_err(|e| LoadError(format!("{location}: {e}")))?;
    Document::parse(&bytes).map_err(|e| LoadError(format!("{location}: {e}")))
}

struct Loader<'a> {
    doc: &'a Document,
    location: &'a str,
    read: &'a dyn Fn(&str) -> io::Result<Vec<u8>>,
    /// Schon geprüfte Vorlagen: Ort → Nennt sie Angaben zur Rechnung?
    templates: HashMap<String, bool>,
}

impl<'a> Loader<'a> {
    fn fail<T>(&self, id: NodeId, message: impl std::fmt::Display) -> Load<T> {
        bad(format!("{}, Zeile {}: {message}", self.location, self.doc.start(id).0))
    }

    /// Kindelemente mit ihren Namen; Attribute sind nur erlaubt, wo der Prüfkern sie kennt.
    fn children(&self, id: NodeId, attributes: &[&str]) -> Load<Vec<(&'a str, NodeId)>> {
        if let Some(a) = self.doc.attributes(id).find(|&a| !attributes.contains(&self.doc.raw_name(a))) {
            return self.fail(id, format!("{} wird nicht unterstützt", self.doc.raw_name(a)));
        }
        self.doc
            .child_elements(id)
            .map(|c| match self.doc.namespace(c) {
                SCENARIOS => Ok((self.doc.local_name(c), c)),
                _ => self.fail(c, format!("{} wird nicht unterstützt", self.doc.raw_name(c))),
            })
            .collect()
    }

    fn text(&self, id: NodeId) -> String {
        collapse(&self.doc.string_value(id)).into()
    }

    fn scenarios(&mut self) -> Load<Vec<Scenario>> {
        let root = self.doc.root_element();
        if (self.doc.namespace(root), self.doc.local_name(root)) != (SCENARIOS, "scenarios") {
            return bad(format!("{} ist keine Konfiguration des KoSIT-Validators", self.location));
        }
        let version = self.doc.attr(root, "frameworkVersion").unwrap_or("");
        if !version.starts_with("1.") {
            return self.fail(root, format!("frameworkVersion \"{version}\" wird nicht unterstützt"));
        }
        let mut scenarios = Vec::new();
        for (name, id) in self.children(root, &["frameworkVersion"])? {
            match name {
                "name" | "author" | "date" | "description" => {}
                "scenario" => scenarios.push(self.scenario(id)?),
                "noScenarioReport" => {
                    let report = self.resource(id, &[])?;
                    self.template(&report.path)?;
                }
                _ => return self.fail(id, format!("{name} wird nicht unterstützt")),
            }
        }
        if scenarios.is_empty() {
            return self.fail(root, "Die Konfiguration enthält kein Szenario");
        }
        Ok(scenarios)
    }

    fn scenario(&mut self, node: NodeId) -> Load<Scenario> {
        let mut name = String::new();
        let mut namespaces = Vec::new();
        let mut condition = None;
        let mut schema = None;
        let mut rules = Vec::new();
        let mut report = None;
        let mut accept = false;
        let mut seen = Vec::new();
        for (part, id) in self.children(node, &[])? {
            if seen.contains(&part) {
                return self.fail(id, format!("{part} steht mehrfach"));
            }
            if !matches!(part, "namespace" | "validateWithSchematron") {
                seen.push(part);
            }
            match part {
                "name" => name = self.text(id),
                "description" => {}
                "namespace" => namespaces.push((self.doc.attr(id, "prefix").unwrap_or("").into(), self.text(id))),
                "match" => condition = Some(id),
                "validateWithXmlSchema" => schema = Some(self.resource(id, &[])?),
                "validateWithSchematron" => rules.push(self.resource(id, &[])?),
                "createReport" => report = Some(id),
                "acceptMatch" => accept = self.text(id) == ACCEPT,
                _ => return self.fail(id, format!("{part} wird nicht unterstützt")),
            }
        }
        // So erkennt die Berichtsvorlage der KoSIT, dass kein Szenario passte.
        if name.to_lowercase().contains("fallback") {
            return self.fail(node, format!("Der Name \"{name}\" ist für ein Ersatzszenario vorbehalten"));
        }
        let (Some(condition), Some(schema), Some(report), true) = (condition, schema, report, accept) else {
            return self.fail(
                node,
                format!(
                    "Das Szenario \"{name}\" braucht match, validateWithXmlSchema, createReport und acceptMatch mit \
                     dem Wert {ACCEPT}"
                ),
            );
        };
        let condition = match Query::new(self.doc.string_value(condition).trim(), &namespaces) {
            Ok(query) => query,
            Err(e) => return self.fail(condition, e),
        };
        let levels = self.levels(report)?;
        let template = self.resource(report, &["customLevel"])?;
        let document_data = self.template(&template.path)?;
        Ok(Scenario { name, condition, schema, rules, levels, document_data, node })
    }

    /// Die eine Datei, die unter dem Element steht.
    fn resource(&self, id: NodeId, others: &[&str]) -> Load<Resource> {
        let mut found = None;
        for (name, c) in self.children(id, &[])? {
            if name == "resource" && found.is_none() {
                found = Some(c);
            } else if !others.contains(&name) {
                return self.fail(c, format!("{name} an dieser Stelle wird nicht unterstützt"));
            }
        }
        let Some(resource) = found else { return self.fail(id, "Die Angabe der Datei fehlt") };
        match self.children(resource, &[])?.as_slice() {
            &[("name", name), ("location", location)] => {
                let location = self.text(location);
                let path = resolve(self.location, &location)?;
                Ok(Resource { name: self.text(name), location, path })
            }
            _ => self.fail(resource, "Erwartet werden name und location"),
        }
    }

    fn levels(&self, report: NodeId) -> Load<HashMap<String, Level>> {
        let mut levels = HashMap::new();
        for (_, id) in self.children(report, &[])?.into_iter().filter(|c| c.0 == "customLevel") {
            let level = self.doc.attr(id, "level").unwrap_or("");
            let Some(level) =
                [Level::Information, Level::Warning, Level::Error].into_iter().find(|l| l.name() == level)
            else {
                return self.fail(id, format!("Die Einstufung \"{level}\" ist unbekannt"));
            };
            for code in self.text(id).split(' ') {
                if levels.insert(code.to_string(), level).is_some() {
                    return self.fail(id, format!("{code} ist mehrfach eingestuft"));
                }
            }
        }
        Ok(levels)
    }

    /// Prüft, ob der Prüfkern die Vorlage für den Bericht kennt. Ergebnis: Nennt sie Angaben zur
    /// Rechnung?
    fn template(&mut self, path: &str) -> Load<bool> {
        if let Some(&document_data) = self.templates.get(path) {
            return Ok(document_data);
        }
        let mut place = path.to_string();
        let mut parts = report_outline(&parse(&place, self.read)?);
        let document_data = parts.iter().eq(XRECHNUNG_REPORT.lines());
        if document_data {
            place = resolve(path, "default-report.xsl")?;
            parts = report_outline(&parse(&place, self.read)?);
        }
        if !parts.iter().eq(DEFAULT_REPORT.lines()) {
            let unknown = parts.iter().find(|part| !DEFAULT_REPORT.lines().any(|known| known == **part));
            let what = unknown.map_or("Es fehlen Teile", |part| part.split('|').next().unwrap_or(part));
            return bad(format!("{place}: Die Vorlage für den Prüfbericht ist anders als die bekannte ({what})"));
        }
        self.templates.insert(path.into(), document_data);
        Ok(document_data)
    }
}

/// Bauplan aller Teile einer Berichtsvorlage, von denen Meldungen und Bewertung abhängen. Die
/// Darstellung in HTML gehört nicht dazu.
///
/// So entstehen `default-report.txt` und `xrechnung-report.txt`, siehe `examples/vorlage.rs`.
pub fn report_outline(stylesheet: &Document) -> Vec<String> {
    let doc = stylesheet;
    let root = doc.root_element();
    let mut namespaces: Vec<String> = doc.namespaces(root).iter().map(|(p, u)| format!("{p}={u}")).collect();
    namespaces.sort_unstable();
    let mut out = vec![namespaces.join(" ")];
    for id in doc.child_elements(root) {
        let presentation = doc.attr(id, "name").or(doc.attr(id, "mode")).is_some_and(|n| n.starts_with("html:"));
        if doc.namespace(id) == XSL && doc.local_name(id) != "output" && !presentation {
            out.push(format!("{}|{}", outline::head(doc, id), outline::body(doc, id)));
        }
    }
    out
}
