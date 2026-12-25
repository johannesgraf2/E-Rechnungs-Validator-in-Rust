//! Prüfbericht im Format VARL des KoSIT-Validators und seine Darstellung in HTML.
//!
//! Bewertung, Aufbau und Wortlaut folgen den Berichtsvorlagen `default-report.xsl` und
//! `xrechnung-report.xsl` der KoSIT.

use super::{ABORTED, Level, Message, Place, Scenario, Step};
use crate::decision::{Decision, Finding};
use crate::stamp::{Timestamp, base64};
use crate::write::{MAX_MESSAGES, MAX_TEXT, Writer, XML_DECLARATION};
use crate::xml::{Document, Kind, NodeId, collapse, escape_text};
use crate::xpath::Query;
use crate::xpath::value::Item;
use std::fmt::Write;

const ENGINE: &str = concat!("Prüfkern ", env!("CARGO_PKG_VERSION"));

/// Angaben zur Rechnung: Element im Bericht, Beschriftung in HTML, Fundstelle in UBL und CII.
const DOCUMENT_DATA: [(&str, &str, &str); 3] = [
    (
        "seller",
        "Erkannter Rechnungssteller:",
        "/*/cac:AccountingSupplierParty/cac:Party/cac:PartyLegalEntity/cbc:RegistrationName | \
         /rsm:CrossIndustryInvoice/rsm:SupplyChainTradeTransaction/ram:ApplicableHeaderTradeAgreement\
         /ram:SellerTradeParty/ram:Name",
    ),
    ("id", "Erkannte Rechnungsnummer:", "/*/cbc:ID | /rsm:CrossIndustryInvoice/rsm:ExchangedDocument/ram:ID"),
    (
        "issueDate",
        "Erkanntes Rechnungsdatum:",
        "/*/cbc:IssueDate | /rsm:CrossIndustryInvoice/rsm:ExchangedDocument/ram:IssueDateTime/udt:DateTimeString",
    ),
];

const NAMESPACES: [(&str, &str); 5] = [
    ("cac", "urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"),
    ("cbc", "urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2"),
    ("rsm", "urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100"),
    ("ram", "urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100"),
    ("udt", "urn:un:unece:uncefact:data:standard:UnqualifiedDataType:100"),
];

const STYLE: &str = "
body { font-family: Calibri, sans-serif; max-width: 230mm; }
dt { float: left; clear: left; }
dd { margin-left: 250px; }
table { width: 100%; border-collapse: collapse; font-size: smaller; }
th, td { text-align: left; vertical-align: top; overflow-wrap: anywhere; }
thead { background-color: #f0f0f0; }
.results td { border: 1px solid lightgray; padding: 2px; }
.document tr { border-bottom: 1px solid #c0c0c0; }
.document i, .document span { color: #666; }
.important { font-weight: bold; background-color: #e0e0e0; padding: 3pt; }
.error { color: #c00; }
.level2 { padding-left: 5mm; }
.level3 { padding-left: 10mm; }
.level4 { padding-left: 15mm; }
.level5 { padding-left: 20mm; }
.level6 { padding-left: 25mm; }
.level7 { padding-left: 30mm; }
.level8 { padding-left: 35mm; }
";

/// Ergebnis der Prüfung einer Rechnung.
pub struct Report<'v> {
    config: &'v Document,
    name: String,
    hash: [u8; 32],
    time: Timestamp,
    pub(super) scenario: Option<&'v Scenario>,
    pub(super) steps: Vec<Step<'v>>,
    /// Die Rechnung, sofern sie sich lesen ließ.
    pub(super) doc: Option<Document>,
}

impl<'v> Report<'v> {
    pub(super) fn new(config: &'v Document, name: &str, hash: [u8; 32], time: Timestamp) -> Report<'v> {
        Report { config, name: name.into(), hash, time, scenario: None, steps: Vec::new(), doc: None }
    }

    /// Name des Szenarios, nach dem geprüft wurde.
    pub fn scenario(&self) -> Option<&'v str> {
        self.scenario.map(|s| &*s.name)
    }

    pub fn steps(&self) -> &[Step<'v>] {
        &self.steps
    }

    pub fn messages(&self) -> impl Iterator<Item = &Message> {
        self.steps.iter().flat_map(|s| &s.messages)
    }

    /// Liefen alle Prüfschritte bis zum Ende? Sonst ist das Ergebnis unvollständig.
    pub fn complete(&self) -> bool {
        self.messages().all(|m| m.code != ABORTED)
    }

    /// Entspricht die Rechnung allen Vorgaben, auch ohne Warnung?
    pub fn valid(&self) -> bool {
        self.scenario.is_some() && self.steps.iter().all(Step::valid)
    }

    /// Ist die Rechnung nach der Konfiguration anzunehmen?
    pub fn accepted(&self) -> bool {
        self.scenario.is_some() && self.messages().all(|m| m.custom_level != Level::Error)
    }

    /// Zusätzliche Empfehlung für die Verarbeitung. Eine manuelle Prüfung ist nötig, wenn
    /// kein Szenario passt, eine Regel abbricht oder nur eine der beiden Einstufungen
    /// eine Meldung als Fehler wertet. Siehe auch [`Self::accepted`].
    pub fn decision(&self) -> Decision {
        let findings = self.messages().map(|m| {
            if m.code == ABORTED {
                Finding::Uncertain
            } else {
                Finding::Message { rule_error: m.level == Level::Error, blocking: m.custom_level == Level::Error }
            }
        });
        Decision::assess(self.scenario.is_some(), findings)
    }

    /// Prüfbericht in XML.
    pub fn xml(&self) -> String {
        let mut w = Writer::new(XML_DECLARATION);
        w.open(
            "rep:report",
            &[
                ("xmlns:rep", "http://www.xoev.de/de/validator/varl/1"),
                ("xmlns:s", "http://www.xoev.de/de/validator/framework/1/scenarios"),
                ("varlVersion", "1.0.0"),
                ("valid", bool_name(self.valid())),
            ],
        );
        w.open("rep:engine", &[]);
        w.text("rep:name", &[], ENGINE);
        w.close();
        w.text("rep:timestamp", &[], &self.time.iso());
        w.open("rep:documentIdentification", &[]);
        w.open("rep:documentHash", &[]);
        w.text("rep:hashAlgorithm", &[], "SHA-256");
        w.text("rep:hashValue", &[], &base64(&self.hash));
        w.close();
        w.text("rep:documentReference", &[], &self.name);
        w.close();
        w.open(if self.scenario.is_some() { "rep:scenarioMatched" } else { "rep:noScenarioMatched" }, &[]);
        if let Some(scenario) = self.scenario {
            copy(self.config, scenario.node, &mut w);
            if scenario.document_data {
                w.open("rep:documentData", &[]);
                for (element, _, value) in self.document_data() {
                    w.text(element, &[], &value);
                }
                w.close();
            }
        }
        for step in &self.steps {
            write_step(step, &mut w);
        }
        w.close();
        w.open("rep:assessment", &[]);
        w.open(if self.accepted() { "rep:accept" } else { "rep:reject" }, &[]);
        w.open("rep:explanation", &[]);
        w.embed(|w| self.write_page(w));
        w.close();
        w.close();
        w.close();
        w.close();
        w.finish()
    }

    /// Prüfbericht als HTML-Seite.
    pub fn html(&self) -> String {
        let mut w = Writer::new("<!DOCTYPE html>");
        self.write_page(&mut w);
        w.finish()
    }

    /// Die Seite ist zugleich gültiges XML, denn sie steht auch im Prüfbericht.
    fn write_page(&self, w: &mut Writer) {
        w.open("html", &[("xmlns", "http://www.w3.org/1999/xhtml"), ("lang", "de"), ("data-report-type", "report")]);
        w.open("head", &[]);
        w.empty("meta", &[("charset", "utf-8")]);
        w.text("title", &[], "Prüfbericht");
        w.raw("style", &[], STYLE);
        w.close();
        w.open("body", &[]);
        w.text("h1", &[], "Prüfbericht");
        self.write_metadata(w);
        if !self.complete() {
            let text = "<b>Verarbeitungsfehler:</b> Bei der Validierung sind Verarbeitungsfehler aufgetreten. Das \
                        Ergebnis ist unvollständig und nicht verwertbar.";
            w.raw("p", &[("class", "important error")], text);
        }
        self.write_conformance(w);
        if self.messages().next().is_some() {
            self.write_results(w);
        }
        self.write_assessment(w);
        if let Some(doc) = &self.doc {
            w.text("p", &[("class", "important")], "Inhalt des Rechnungsdokuments:");
            w.open("table", &[("class", "document")]);
            w.open("tbody", &[]);
            write_content(doc, w);
            w.close();
            w.close();
        }
        w.text("p", &[], &format!("Dieser Prüfbericht wurde erstellt mit {ENGINE}."));
        w.close();
        w.close();
    }

    fn write_metadata(&self, w: &mut Writer) {
        w.text("p", &[("class", "important")], "Angaben zum geprüften Dokument");
        w.open("dl", &[]);
        w.text("dt", &[], "Referenz:");
        w.text("dd", &[], &self.name);
        w.text("dt", &[], "Zeitpunkt der Prüfung:");
        w.text("dd", &[], &self.time.german());
        w.text("dt", &[], "Erkannter Dokumenttyp:");
        match self.scenario {
            Some(scenario) => w.text("dd", &[], &scenario.name),
            None => w.raw("dd", &[], "<b class=\"error\">unbekannt</b>"),
        }
        if self.scenario.is_some_and(|s| s.document_data) {
            for (_, label, value) in self.document_data() {
                w.text("dt", &[], label);
                w.text("dd", &[], &value);
            }
        }
        w.close();
    }

    fn write_conformance(&self, w: &mut Writer) {
        let mut class = "important";
        let text = if !self.complete() {
            class = "important error";
            "Die Konformitätsprüfung konnte aufgrund eines Verarbeitungsfehlers nicht vollständig durchgeführt werden. \
             Eine Aussage zur Konformität ist daher nicht möglich."
                .into()
        } else if self.scenario.is_none() {
            "Das geprüfte Dokument entspricht keinem zulässigen Dokumenttyp und ist damit <b>nicht konform</b> zu den \
             formalen Vorgaben."
                .into()
        } else {
            match (count(self.messages(), Level::Error), count(self.messages(), Level::Warning)) {
                (0, 0) => "Das geprüfte Dokument enthält weder Fehler noch Warnungen. Es ist konform zu den formalen \
                           Vorgaben."
                    .into(),
                (errors, warnings) => format!(
                    "Das geprüfte Dokument enthält {errors} Fehler / {warnings} Warnungen. Es ist <b>nicht \
                     konform</b> zu den formalen Vorgaben."
                ),
            }
        };
        w.raw("p", &[("class", class)], &format!("<b>Konformitätsprüfung:</b> {text}"));
    }

    fn write_assessment(&self, w: &mut Writer) {
        let (class, text) = if !self.complete() {
            (
                "important error",
                "Die Validierung konnte nicht vollständig durchgeführt werden. Das Dokument sollte nicht \
                 automatisiert angenommen werden.",
            )
        } else if self.scenario.is_none() {
            ("important error", "Es wird empfohlen das Dokument zurückzuweisen, da kein Prüfszenario gegriffen hat.")
        } else if !self.accepted() {
            ("important error", "Es wird empfohlen das Dokument zurückzuweisen.")
        } else if count(self.messages(), Level::Error) > 0 {
            (
                "important",
                "Es wird empfohlen das Dokument anzunehmen und zu verarbeiten, da die vorhandenen Fehler derzeit \
                 toleriert werden.",
            )
        } else {
            ("important", "Es wird empfohlen das Dokument anzunehmen und weiter zu verarbeiten.")
        };
        w.text("p", &[("class", class)], &format!("Bewertung: {text}"));
    }

    /// Übersicht der Prüfschritte und alle Meldungen.
    fn write_results(&self, w: &mut Writer) {
        w.text("p", &[], "Übersicht der Validierungsergebnisse:");
        open_table(w, &["Prüfschritt", "Fehler", "Warnungen", "Informationen"]);
        for step in &self.steps {
            w.open("tr", &[]);
            w.text("td", &[], &format!("{} ({})", step.resource.map_or("", |r| r.0), step.id));
            for level in [Level::Error, Level::Warning, Level::Information] {
                w.text("td", &[], &count(step.messages.iter(), level).to_string());
            }
            w.close();
        }
        w.close();
        w.close();
        w.text("p", &[], "Validierungsergebnisse im Detail:");
        open_table(w, &["Pos", "Code", "Adj. Grad", "Text"]);
        for message in self.messages() {
            w.open("tr", &[("class", message.custom_level.name())]);
            w.text("td", &[], &message.id);
            w.text("td", &[], &message.code);
            w.text("td", &[], message.custom_level.name());
            let place = match &message.place {
                Place::Position { line, column } => format!("Zeile: {line} Spalte: {column}"),
                Place::Path(path) => format!("Pfad: {path}"),
            };
            w.raw("td", &[], &format!("{}<br/>{}", escape_text(&collapse(&message.text)), escape_text(&place)));
            w.close();
        }
        w.close();
        w.close();
    }

    /// Aussteller, Nummer und Datum der Rechnung: Element, Beschriftung und Wert.
    fn document_data(&self) -> Vec<(&'static str, &'static str, String)> {
        let Some(doc) = &self.doc else { return Vec::new() };
        let namespaces = NAMESPACES.map(|(prefix, uri)| (prefix.into(), uri.into()));
        let mut out = Vec::new();
        for (element, label, path) in DOCUMENT_DATA {
            let query = Query::new(path, &namespaces).expect("fester Pfad");
            let found = query.eval(doc).unwrap_or_default();
            for item in found.iter().take(MAX_MESSAGES) {
                if let Item::Node(node) = item {
                    out.push((element, label, doc.string_value(node.id).into_owned()));
                }
            }
            if found.len() > MAX_MESSAGES {
                out.push((element, label, "Weitere Angaben sind nicht aufgeführt.".into()));
            }
        }
        out
    }
}

fn bool_name(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

/// Anzahl der Meldungen, die die Regeldatei so einstuft.
fn count<'m>(messages: impl Iterator<Item = &'m Message>, level: Level) -> usize {
    messages.filter(|m| m.level == level).count()
}

/// Übernimmt ein Element der Konfiguration mit allem darunter, Texte ohne überflüssigen Leerraum.
fn copy(config: &Document, id: NodeId, w: &mut Writer) {
    let name = format!("s:{}", config.local_name(id));
    let attributes: Vec<_> = config.attributes(id).map(|a| (config.raw_name(a), config.value(a))).collect();
    if config.child_elements(id).next().is_none() {
        return w.text(&name, &attributes, &collapse(&config.string_value(id)));
    }
    w.open(&name, &attributes);
    for c in config.child_elements(id) {
        copy(config, c, w);
    }
    w.close();
}

fn write_step(step: &Step, w: &mut Writer) {
    let attributes = [("id", &*step.id), ("valid", bool_name(step.valid()))];
    if step.resource.is_none() && step.messages.is_empty() {
        return w.empty("rep:validationStepResult", &attributes);
    }
    w.open("rep:validationStepResult", &attributes);
    if let Some((name, location)) = step.resource {
        w.open("s:resource", &[]);
        w.text("s:name", &[], name);
        w.text("s:location", &[], location);
        w.close();
    }
    for message in &step.messages {
        let place = match &message.place {
            Place::Position { line, column } => {
                vec![("lineNumber", line.to_string()), ("columnNumber", column.to_string())]
            }
            Place::Path(path) => vec![("xpathLocation", path.clone())],
        };
        let mut attributes = vec![("id", &*message.id), ("level", message.level.name())];
        attributes.extend(place.iter().map(|(name, value)| (*name, &**value)));
        attributes.push(("code", &message.code));
        w.text("rep:message", &attributes, &message.text);
    }
    w.close();
}

fn open_table(w: &mut Writer, columns: &[&str]) {
    w.open("table", &[("class", "results")]);
    w.open("thead", &[]);
    w.open("tr", &[]);
    for column in columns {
        w.text("th", &[], column);
    }
    w.close();
    w.close();
    w.open("tbody", &[]);
}

/// Die Elemente der Rechnung, je eines pro Zeile und nach Tiefe eingerückt.
fn write_content(doc: &Document, w: &mut Writer) {
    let limit = w.size() + MAX_TEXT;
    let mut depth_end: Vec<NodeId> = Vec::new();
    let mut number = 0;
    for id in 1..doc.len() {
        while depth_end.last().is_some_and(|&end| id >= end) {
            depth_end.pop();
        }
        if !doc.is_element(id) {
            continue;
        }
        if w.size() > limit {
            return w.raw("tr", &[], "<td></td><td>Der Rest der Rechnung ist nicht aufgeführt.</td>");
        }
        depth_end.push(doc.end(id));
        number += 1;
        let local = doc.local_name(id);
        let mut content = format!("<span>{}</span>", escape_text(local));
        for text in doc.children(id).filter(|&c| doc.kind(c) == Kind::Text).map(|c| doc.value(c).trim()) {
            if text.is_empty() {
                continue;
            }
            // Eingebettete Anlagen sind kein lesbarer Text.
            let text = if local.ends_with("BinaryObject") { "[ … ]".into() } else { escape_text(text) };
            let _ = write!(content, " <b>{text}</b>");
        }
        for a in doc.attributes(id).filter(|&a| doc.local_name(a) != "schemaLocation") {
            let _ = write!(content, " <i>{}={}</i>", escape_text(doc.local_name(a)), escape_text(doc.value(a)));
        }
        w.open("tr", &[]);
        w.text("td", &[], &format!("{number:04}"));
        w.raw("td", &[("class", &format!("level{}", depth_end.len().min(8)))], &content);
        w.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report<T>(xml: &str, read: impl FnOnce(Report) -> T) -> T {
        let config = Document::parse(b"<scenarios/>").unwrap();
        let mut report = Report::new(&config, "a.xml", [0; 32], Timestamp::now());
        report.doc = Some(Document::parse(xml.as_bytes()).unwrap());
        read(report)
    }

    fn data(xml: &str) -> Vec<String> {
        let show = |(element, _, value)| format!("{element} {value}");
        report(xml, |report| report.document_data().into_iter().map(show).collect())
    }

    #[test]
    fn angaben_zur_rechnung() {
        let [cac, cbc, rsm, ram, udt] = NAMESPACES.map(|(prefix, uri)| format!("xmlns:{prefix}='{uri}'"));
        let ubl = format!(
            "<Invoice {cac} {cbc}><cbc:ID>R-1</cbc:ID><cbc:IssueDate>2026-12-24</cbc:IssueDate>\
             <cac:AccountingSupplierParty><cac:Party><cac:PartyName><cbc:Name>Kurz</cbc:Name></cac:PartyName>\
             <cac:PartyLegalEntity><cbc:RegistrationName>Firma</cbc:RegistrationName></cac:PartyLegalEntity>\
             </cac:Party></cac:AccountingSupplierParty></Invoice>"
        );
        assert_eq!(data(&ubl), ["seller Firma", "id R-1", "issueDate 2026-12-24"]);
        let cii = format!(
            "<rsm:CrossIndustryInvoice {rsm} {ram} {udt}><rsm:ExchangedDocument><ram:ID>R-2</ram:ID><ram:IssueDateTime>\
             <udt:DateTimeString>20261224</udt:DateTimeString></ram:IssueDateTime></rsm:ExchangedDocument>\
             <rsm:SupplyChainTradeTransaction><ram:ApplicableHeaderTradeAgreement><ram:SellerTradeParty>\
             <ram:Name>Firma</ram:Name></ram:SellerTradeParty></ram:ApplicableHeaderTradeAgreement>\
             </rsm:SupplyChainTradeTransaction></rsm:CrossIndustryInvoice>"
        );
        assert_eq!(data(&cii), ["seller Firma", "id R-2", "issueDate 20261224"]);
        assert!(data("<a/>").is_empty());
        let many = data(&format!("<Invoice {cbc}>{}</Invoice>", "<cbc:ID>R</cbc:ID>".repeat(MAX_MESSAGES + 5)));
        assert_eq!((many.len(), &*many[MAX_MESSAGES]), (MAX_MESSAGES + 1, "id Weitere Angaben sind nicht aufgeführt."));
    }

    #[test]
    fn begrenzt_den_inhalt_der_rechnung() {
        let last = "<span>z</span>";
        let page = report("<a><b>1</b><z/></a>", |report| report.html());
        assert!(page.contains(last) && !page.contains("nicht aufgeführt"));
        let page = report(&format!("<a>{}<z/></a>", "<b/>".repeat(MAX_TEXT / 50)), |report| report.html());
        assert!(page.contains("Der Rest der Rechnung ist nicht aufgeführt.") && !page.contains(last));
        assert!(page.len() < MAX_TEXT + 10_000, "{}", page.len());
    }
}
