//! Prüfung nach einer Konfiguration des KoSIT-Validators.
//!
//! Die Konfiguration (`scenarios.xml`) legt fest, woran ein Format erkannt wird, welches Schema und
//! welche Regeln dafür gelten und welche Regeln anders eingestuft werden. Ablauf, Bewertung und
//! Prüfbericht entsprechen dem KoSIT-Validator 1.6.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let validator = pruefkern::kosit::Validator::open("xrechnung/scenarios.xml".as_ref())?;
//! let report = validator.check("rechnung.xml", &std::fs::read("rechnung.xml")?)?;
//! println!("{}", if report.accepted() { "annehmen" } else { "zurückweisen" });
//! std::fs::write("rechnung-report.xml", report.xml())?;
//! # Ok(())
//! # }
//! ```

mod config;
mod report;

pub use config::report_outline;
pub use report::Report;

use crate::library::Library;
use crate::stamp::{Timestamp, sha256};
use crate::xml::{Document, Kind, XmlError};
use crate::xpath::Query;
use crate::{Load, LoadError, schematron, xsd};
use std::collections::HashMap;

/// Kennung der Meldung, dass ein Prüfschritt abbrach.
const ABORTED: &str = "PROCESSING_ERROR";

/// Einstufung einer Meldung.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Information,
    Warning,
    Error,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Information => "information",
            Level::Warning => "warning",
            Level::Error => "error",
        }
    }
}

/// Stelle, an der eine Meldung auftrat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Position {
        line: u32,
        column: u32,
    },
    /// Pfad des Elements in XPath.
    Path(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// Fortlaufende Kennung wie beim KoSIT-Validator, z. B. `val-sch.2.1`.
    pub id: String,
    /// Regel, z. B. `BR-DE-15`.
    pub code: String,
    /// Einstufung in der Regeldatei; sie entscheidet, ob die Rechnung gültig ist.
    pub level: Level,
    /// Einstufung nach der Konfiguration; sie entscheidet, ob die Rechnung angenommen wird.
    pub custom_level: Level,
    pub text: String,
    pub place: Place,
}

/// Ergebnis eines Prüfschritts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step<'v> {
    /// `val-xsd`, `val-sch.1`, … oder `val-xml`.
    pub id: String,
    /// Name und Ort des Schemas oder der Regeldatei.
    pub resource: Option<(&'v str, &'v str)>,
    pub messages: Vec<Message>,
}

impl Step<'_> {
    pub fn valid(&self) -> bool {
        self.messages.iter().all(|m| m.level == Level::Information)
    }
}

/// Schema oder Regeldatei.
struct Resource {
    name: String,
    /// Ort, wie er in der Konfiguration steht.
    location: String,
    /// Derselbe Ort als Pfad ab dem Ordner der Konfiguration.
    path: String,
}

impl Resource {
    fn label(&self) -> Option<(&str, &str)> {
        Some((&self.name, &self.location))
    }
}

/// Prüfvorschrift für ein Format.
struct Scenario {
    name: String,
    /// Erkennt das Format am Inhalt der Rechnung.
    condition: Query,
    schema: Resource,
    rules: Vec<Resource>,
    /// Abweichende Einstufung nach Kennung der Regel.
    levels: HashMap<String, Level>,
    /// Nennt der Bericht Aussteller, Nummer und Datum der Rechnung?
    document_data: bool,
    /// Das Szenario in der Konfiguration; der Bericht führt es vollständig auf.
    node: u32,
}

/// Geladene Konfiguration; beliebig oft und aus mehreren Threads verwendbar.
pub struct Validator<'r> {
    config: Document,
    scenarios: Vec<Scenario>,
    library: Library<'r>,
}

impl Validator<'_> {
    /// Prüft eine Rechnung; `name` nennt sie im Bericht.
    ///
    /// Fehlt eine Regeldatei, enthält sie etwas Unbekanntes oder kann der XML-Parser die Rechnung
    /// nicht lesen, obwohl sie in Ordnung sein könnte, gibt es kein Ergebnis.
    pub fn check(&self, name: &str, bytes: &[u8]) -> Load<Report<'_>> {
        let mut report = Report::new(&self.config, name, sha256(bytes), Timestamp::now());
        let mut xml = Step { id: "val-xml".into(), resource: None, messages: Vec::new() };
        match Document::parse_indexed(bytes).and_then(checked) {
            Err(e) if !e.malformed => return Err(LoadError(e.message)),
            Err(e) => xml.messages.push(Message {
                id: "val-xml.1".into(),
                code: "generic-error".into(),
                level: Level::Error,
                custom_level: Level::Error,
                text: e.message,
                place: Place::Position { line: e.line, column: e.column },
            }),
            Ok(doc) => {
                report.scenario = self.select(&doc)?;
                if let Some(scenario) = report.scenario {
                    report.steps = self.run(scenario, &doc)?;
                }
                report.doc = Some(doc);
            }
        }
        report.steps.push(xml);
        Ok(report)
    }

    /// Das Szenario zu einer Rechnung. Passen mehrere, gilt wie beim KoSIT-Validator keines.
    fn select(&self, doc: &Document) -> Load<Option<&Scenario>> {
        let mut found = None;
        for scenario in &self.scenarios {
            let matches =
                scenario.condition.test(doc).map_err(|e| LoadError(format!("Szenario {}: {e}", scenario.name)))?;
            if matches && found.replace(scenario).is_some() {
                return Ok(None);
            }
        }
        Ok(found)
    }

    /// Führt alle Schritte gleichzeitig aus.
    fn run<'v>(&'v self, scenario: &'v Scenario, doc: &Document) -> Load<Vec<Step<'v>>> {
        let rules: Vec<&str> = scenario.rules.iter().map(|r| &*r.path).collect();
        let (findings, outcomes) = self.library.check(doc, Some(&scenario.schema.path), &rules, true)?;
        let valid = findings.is_empty();
        let messages = findings.into_iter().enumerate().map(|(i, f)| scenario.schema_message(i + 1, f)).collect();
        let mut steps = vec![Step { id: "val-xsd".into(), resource: scenario.schema.label(), messages }];
        // Die Regeln setzen den Aufbau voraus, den das Schema verlangt.
        if !valid {
            return Ok(steps);
        }
        for (i, (resource, outcome)) in scenario.rules.iter().zip(outcomes).enumerate() {
            let id = format!("val-sch.{}", i + 1);
            let messages = match outcome {
                Ok(outcome) => {
                    let findings = outcome.findings.into_iter().enumerate();
                    findings.map(|(n, f)| scenario.rule_message(&id, n + 1, f)).collect()
                }
                Err(e) => vec![Message {
                    id: format!("{id}.processing-error"),
                    code: ABORTED.into(),
                    level: Level::Error,
                    custom_level: Level::Error,
                    text: format!("Die Prüfung brach ab: {e}"),
                    place: Place::Path("/".into()),
                }],
            };
            steps.push(Step { id, resource: resource.label(), messages });
        }
        Ok(steps)
    }
}

/// Der KoSIT-Validator liest Rechnungen über Saxon. Dort darf der Name einer Verarbeitungsanweisung keinen
/// Doppelpunkt enthalten, obwohl XML selbst das nicht verbietet.
fn checked(doc: Document) -> Result<Document, XmlError> {
    let wrong = |&id: &u32| doc.kind(id) == Kind::Pi && doc.local_name(id).contains(':');
    let Some(id) = (0..doc.len()).find(wrong) else { return Ok(doc) };
    let (line, column) = doc.start(id);
    let message = format!("Invalid processing instruction name ({})", doc.local_name(id));
    Err(XmlError { message, line, column, malformed: true })
}

impl Scenario {
    fn message(&self, id: String, code: String, level: Level, text: String, place: Place) -> Message {
        let custom_level = self.levels.get(&code).copied().unwrap_or(level);
        Message { id, code, level, custom_level, text, place }
    }

    fn schema_message(&self, number: usize, finding: xsd::Finding) -> Message {
        let (code, text) = match finding.message.split_once(": ") {
            Some((code, text)) if code.starts_with("cvc-") => (code.into(), text.into()),
            _ => ("generic-error".into(), finding.message),
        };
        let place = Place::Position { line: finding.line, column: finding.column };
        self.message(format!("val-xsd.{number}"), code, Level::Error, text, place)
    }

    fn rule_message(&self, step: &str, number: usize, finding: schematron::Finding) -> Message {
        let level = level(&finding);
        let code = finding.id.unwrap_or_else(|| "UNSPECIFIC".into());
        self.message(format!("{step}.{number}"), code, level, finding.text, Place::Path(finding.location))
    }
}

/// Einstufung nach `flag` und `role` der Regel; ohne bekannte Angabe ist es ein Fehler.
fn level(finding: &schematron::Finding) -> Level {
    let given = |names: [&str; 2]| [&finding.flag, &finding.role].into_iter().flatten().any(|v| names.contains(&&**v));
    if given(["fatal", "error"]) {
        Level::Error
    } else if given(["warning", "warn"]) {
        Level::Warning
    } else if given(["information", "info"]) {
        Level::Information
    } else {
        Level::Error
    }
}
