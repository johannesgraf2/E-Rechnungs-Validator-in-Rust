//! Prüfbericht im Format von Mustang.

use crate::decision::{Decision, Finding};
use crate::pdfa;
use crate::stamp::Timestamp;
use crate::write::{Writer, XML_DECLARATION};
use crate::xml::{collapse, escape_text};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Notice,
    Warning,
    Error,
    /// Ein Teil der Prüfung kam nicht bis zum Ende.
    Exception,
}

impl Severity {
    /// Name des Elements im Bericht.
    pub fn name(self) -> &'static str {
        match self {
            Severity::Notice => "notice",
            Severity::Warning => "warning",
            Severity::Error => "error",
            Severity::Exception => "exception",
        }
    }
}

/// Regel, die eine Rechnung verletzt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Kennung, z. B. `BR-DE-15`.
    pub id: Option<String>,
    /// Regeldatei.
    pub file: String,
    /// Stelle in der Rechnung als XPath.
    pub location: String,
    /// Bedingung, die nicht erfüllt ist.
    pub test: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub severity: Severity,
    /// Art der Meldung in der Zählung von Mustang, z. B. 18 für einen Verstoß gegen das XML Schema.
    pub kind: u8,
    pub text: String,
    pub rule: Option<Rule>,
}

impl Message {
    pub(super) fn new(severity: Severity, kind: u8, text: impl AsRef<str>) -> Message {
        Message { severity, kind, text: collapse(text.as_ref()).into(), rule: None }
    }

    fn write(&self, w: &mut Writer) {
        let kind = self.kind.to_string();
        let Some(rule) = &self.rule else {
            return w.text(self.severity.name(), &[("type", &kind)], &self.text);
        };
        let id = rule.id.as_ref().map_or(String::new(), |id| format!(" [ID {id}]"));
        w.text(
            self.severity.name(),
            &[("type", &kind), ("location", &rule.location), ("criterion", &rule.test)],
            &format!("{}{id} from /{})", self.text, rule.file),
        );
    }
}

/// Ergebnis zu einem PDF, ohne die Rechnung darin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfPart {
    /// Stufe von PDF/A, die das PDF für sich angibt, z. B. `3b`; `0`, wenn es sich nicht öffnen lässt.
    pub level: String,
    /// So oft wurde eine Regel für PDF/A angewandt.
    pub(super) checks: usize,
    /// Verstöße gegen PDF/A-3, höchstens 100 je Regel.
    pub violations: Vec<Violation>,
    pub messages: Vec<Message>,
    pub(super) duration: Duration,
}

/// Verstoß gegen eine Regel für PDF/A.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation {
    /// Abschnitt der Norm, z. B. `6.2.11.4.1`.
    pub clause: String,
    /// Nummer der Prüfung zu diesem Abschnitt.
    pub number: u32,
    /// Was die Norm verlangt.
    pub rule: String,
    /// Weg zum Objekt im PDF.
    pub place: String,
    pub message: String,
}

impl PdfPart {
    pub fn valid(&self) -> bool {
        self.violations.is_empty() && valid(&self.messages)
    }

    fn write(&self, w: &mut Writer) {
        w.open("pdf", &[]);
        w.insert(&escape_text(&self.outcome()));
        w.open("info", &[]);
        w.text("duration", &[("unit", "ms")], &self.duration.as_millis().to_string());
        w.close();
        if !self.messages.is_empty() {
            messages(w, &self.messages);
        }
        summary(w, self.valid());
        w.close();
    }

    /// Ergebnis zu PDF/A, geschrieben wie bei veraPDF.
    fn outcome(&self) -> String {
        let assertion = |v: &Violation| {
            let Violation { clause, number, rule, place, message } = v;
            let id = format!("RuleId [specification={}, clause={clause}, testNumber={number}]", pdfa::STANDARD);
            let location = format!("Location [level=CosDocument, context={place}]");
            format!(
                "TestAssertion [ruleId={id}, status=failed, message={rule}, location={location}, \
                 locationContext=null, errorMessage={message}]"
            )
        };
        let assertions = self.violations.iter().map(assertion).collect::<Vec<_>>().join(", ");
        let compliant = self.violations.is_empty() && self.level.starts_with('3');
        format!(
            "ValidationResult [flavour={}, totalAssertions={}, assertions=[{assertions}], isCompliant={compliant}]",
            self.level, self.checks
        )
    }
}

/// Ergebnis zum XML-Teil einer Rechnung.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct XmlPart {
    /// Kennung des Profils (BT-24).
    pub profile: String,
    /// Generation des Formats: 1 = ZUGFeRD 1.0, 2 = ZUGFeRD 2, Factur-X und UBL; fehlt, wenn die Datei
    /// keine Rechnung ist.
    pub(super) generation: Option<u8>,
    /// So oft traf eine Regel zu.
    pub(super) fired: usize,
    /// So oft war eine Bedingung verletzt.
    pub(super) failed: usize,
    pub(super) duration: Duration,
    pub messages: Vec<Message>,
}

impl XmlPart {
    pub fn valid(&self) -> bool {
        valid(&self.messages)
    }

    fn write(&self, w: &mut Writer) {
        w.open("xml", &[]);
        if let Some(generation) = self.generation {
            self.info(w, generation);
        }
        if !self.messages.is_empty() {
            messages(w, &self.messages);
        }
        summary(w, self.valid());
        w.close();
    }

    fn info(&self, w: &mut Writer, generation: u8) {
        w.open("info", &[]);
        w.text("version", &[], &generation.to_string());
        w.text("profile", &[], &self.profile);
        w.empty("validator", &[("name", "Prüfkern"), ("version", env!("CARGO_PKG_VERSION"))]);
        w.open("rules", &[]);
        w.text("fired", &[], &self.fired.to_string());
        w.text("failed", &[], &self.failed.to_string());
        w.close();
        w.text("duration", &[("unit", "ms")], &self.duration.as_millis().to_string());
        w.close();
    }
}

/// Ergebnis der Prüfung einer Datei.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    name: String,
    time: Timestamp,
    /// Fehlt, wenn die Datei kein PDF ist.
    pub pdf: Option<PdfPart>,
    /// Ergebnis zu den Rechnungsdaten; fehlt, wenn die Datei keine enthält.
    pub xml: Option<XmlPart>,
    /// Die Rechnung aus einem PDF, Byte für Byte so, wie sie geprüft wurde. Ein anderes Programm findet
    /// im selben PDF womöglich eine andere.
    pub invoice: Option<Vec<u8>>,
    /// Meldungen zur Datei insgesamt.
    pub messages: Vec<Message>,
}

impl Report {
    pub(super) fn new(name: &str) -> Report {
        let (name, time) = (name.into(), Timestamp::now());
        Report { name, time, pdf: None, xml: None, invoice: None, messages: Vec::new() }
    }

    /// Erfüllt die Rechnung alle Vorgaben? Hinweise und Warnungen ändern daran nichts.
    pub fn valid(&self) -> bool {
        self.pdf.as_ref().is_none_or(PdfPart::valid)
            && self.xml.as_ref().is_some_and(XmlPart::valid)
            && valid(&self.messages)
    }

    /// Zusätzliche Empfehlung für die Verarbeitung. Ausnahmen, unbekannte Profile oder
    /// fehlende Regeltreffer erfordern eine manuelle Prüfung. Siehe auch [`Self::valid`].
    pub fn decision(&self) -> Decision {
        let xml = self.xml.iter().flat_map(|part| &part.messages);
        let pdf = self.pdf.iter().flat_map(|part| &part.messages);
        let messages = self.messages.iter().chain(xml).chain(pdf).map(|m| match m.severity {
            Severity::Notice | Severity::Warning => Finding::Message { rule_error: false, blocking: false },
            Severity::Exception => Finding::Uncertain,
            // Unbekanntes Wurzelelement, Profil oder keine passende Regel.
            Severity::Error if matches!(m.kind, 3 | 25 | 26) => Finding::Uncertain,
            Severity::Error => Finding::Message { rule_error: true, blocking: true },
        });
        let violations =
            self.pdf.iter().flat_map(|p| &p.violations).map(|_| Finding::Message { rule_error: true, blocking: true });
        Decision::assess(self.xml.is_some(), messages.chain(violations))
    }

    /// Prüfbericht in XML.
    pub fn xml(&self) -> String {
        let mut w = Writer::new(XML_DECLARATION);
        w.open("validation", &[("filename", &self.name), ("datetime", &self.time.iso())]);
        if let Some(part) = &self.pdf {
            part.write(&mut w);
        }
        if let Some(part) = &self.xml {
            part.write(&mut w);
        }
        // Mustang schreibt dieses Element auch leer, aber nur, wenn es zur Rechnung eine Meldung gibt.
        if !self.messages.is_empty() || self.xml.as_ref().is_some_and(|part| !part.messages.is_empty()) {
            messages(&mut w, &self.messages);
        }
        summary(&mut w, self.valid());
        w.close();
        w.finish()
    }
}

fn valid(messages: &[Message]) -> bool {
    messages.iter().all(|m| m.severity < Severity::Error)
}

fn messages(w: &mut Writer, messages: &[Message]) {
    w.open("messages", &[]);
    messages.iter().for_each(|m| m.write(w));
    w.close();
}

fn summary(w: &mut Writer, valid: bool) {
    w.empty("summary", &[("status", if valid { "valid" } else { "invalid" })]);
}
