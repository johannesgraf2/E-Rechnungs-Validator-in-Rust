//! ZUGFeRD/Factur-X im PDF: Format PDF/A-3, Angaben in den Metadaten und die eingebettete Rechnung.

use super::{Message, PdfPart, Place, Report, Severity, Validator, Violation, XmlPart, schema_message};
use crate::library::{get, join, spawn};
use crate::pdf::{File, Object, Stream, latin1};
use crate::pdfa::{self, Outcome, Profile};
use crate::xml::{Document, Kind};
use crate::{Load, LoadError};
use memchr::memmem::rfind;
use std::borrow::Cow;
use std::collections::HashMap;
use std::time::Instant;

/// So darf die Datei heißen, in der die Rechnung steckt.
const INVOICES: [&str; 6] =
    ["factur-x.xml", "zugferd-invoice.xml", "ZUGFeRD-invoice.xml", "xrechnung.xml", "order-x.xml", "cida.xml"];

/// Angabe zur Rechnung, die in den Metadaten stehen muss.
struct Entry {
    name: &'static str,
    values: &'static [&'static str],
    /// Nummer der Meldung, wenn die Angabe fehlt.
    missing: u8,
    /// Nummer und Wortlaut der Meldung, wenn sie nicht stimmt.
    wrong: (u8, &'static str),
}

const ENTRIES: [Entry; 4] = [
    Entry {
        name: "ConformanceLevel",
        values: &[
            "BASIC WL",
            "BASIC",
            "MINIMUM",
            "EN 16931",
            "COMFORT",
            "CIUS",
            "EXTENDED",
            "EXTENDED-CTC-FR",
            "XRECHNUNG",
        ],
        missing: 11,
        wrong: (12, "contains invalid value"),
    },
    Entry {
        name: "DocumentType",
        values: &["INVOICE", "ORDER", "ORDER_RESPONSE", "ORDER_CHANGE"],
        missing: 13,
        wrong: (14, "invalid"),
    },
    Entry {
        name: "DocumentFileName",
        values: &["factur-x.xml", "ZUGFeRD-invoice.xml", "zugferd-invoice.xml", "xrechnung.xml", "order-x.xml"],
        missing: 21,
        wrong: (19, "contains invalid value"),
    },
    Entry {
        name: "Version",
        values: &["1.0", "1p0", "2p0", "3p0", "1.2", "2.0", "2.1", "2.2", "2.3", "3.0"],
        missing: 15,
        wrong: (16, "contains invalid value"),
    },
];

/// Mehr Bytes hat keine Rechnung in einem PDF.
const MAX_INVOICE: usize = 16 << 20;

/// So weit vom Ende der Datei sucht Mustang nach `%%EOF`.
const TAIL: usize = 2048;

const ADDITIONAL_DATA: &str = "schema/ad/basic/additional_data_base_schema.xsd";

const NO_INVOICE: &str = "XML data not found in : did you specify a pdf or xml file and does the xml file contain an \
                          embedded XML file?";

impl Validator<'_> {
    /// Prüft ein PDF und gleichzeitig die Rechnung darin.
    pub(super) fn check_pdf(&self, data: &[u8], report: &mut Report) -> Load<()> {
        let start = Instant::now();
        if lacks_end(data) {
            return Err(LoadError("Der neuesten Fassung im PDF fehlt \"%%EOF\" am Ende.".into()));
        }
        match File::open(data) {
            Ok(file) => {
                let attachments = Attachments::find(&file);
                std::thread::scope(|scope| -> Load<()> {
                    let pdf = spawn(scope, || self.pdf_part(&file, &attachments, data.len(), start))?;
                    let invoice = attachments.invoice.map(|stream| file.xml(stream, MAX_INVOICE)).transpose()?;
                    report.xml = invoice.as_deref().map(|data| self.embedded(data)).transpose()?;
                    report.invoice = invoice.map(Cow::into_owned);
                    report.pdf = Some(join(pdf)?);
                    Ok(())
                })?;
                file.certain()?;
            }
            Err(e) if e.broken => {
                let reason = error(7, format!("Das PDF lässt sich nicht öffnen: {}", e.message));
                let messages = vec![reason, no_metadata(), wrong_level()];
                let (size, duration) = (data.len(), start.elapsed());
                report.pdf = Some(PdfPart {
                    level: "0".into(),
                    size,
                    rules: 0,
                    passed: 0,
                    violations: Vec::new(),
                    messages,
                    duration,
                });
            }
            Err(e) => return Err(e.into()),
        }
        if report.xml.is_none() {
            report.messages.push(Message::new(Severity::Exception, 17, "XML could not be extracted"));
        }
        Ok(())
    }

    fn pdf_part(&self, file: &File, attachments: &Attachments, size: usize, start: Instant) -> Load<PdfPart> {
        let metadata = file.get(file.catalog(), "Metadata").stream();
        let metadata = metadata.map(|stream| file.xml(stream, pdfa::MAX_METADATA)).transpose()?.unwrap_or_default();
        let mut messages = check_metadata(&String::from_utf8_lossy(&metadata), attachments.named_xml)?;
        for stream in &attachments.additional {
            messages.extend(self.additional_data(&file.xml(stream, MAX_INVOICE)?)?);
        }
        let level = pdfa::declared_level(file)?;
        let (mut rules, mut passed, mut violated) = (0, 0, Vec::new());
        if matches!(&*level, "3a" | "3b" | "3u") {
            let path = format!("org/verapdf/pdfa/validation/PDFA-{}.xml", level.to_uppercase());
            let profile = get(&self.profiles, &path, |path| {
                Profile::load(&self.library.file(path)?).map_err(|e| LoadError(format!("{path}: {e}")))
            })?;
            let outcome = pdfa::check(file, &profile, &self.tables)?;
            rules = profile.rules.len();
            passed = outcome.tallies.iter().map(|tally| tally.passed).sum();
            violated = violations(&profile, outcome);
        } else {
            messages.push(wrong_level());
        }
        Ok(PdfPart { level, size, rules, passed, violations: violated, messages, duration: start.elapsed() })
    }

    /// Prüft die Rechnung aus dem PDF.
    fn embedded(&self, data: &[u8]) -> Load<XmlPart> {
        let failed = |kind, text| {
            let messages = vec![Message::new(Severity::Exception, kind, text)];
            Ok(XmlPart { messages, ..XmlPart::default() })
        };
        if data.is_empty() {
            return failed(3, NO_INVOICE.into());
        }
        match Document::parse_without_comments(data) {
            Ok(doc) => {
                let mut part = self.xml_part(&doc)?;
                if matches!(doc.local_name(doc.root_element()), "Invoice" | "CreditNote") {
                    let text = "Factur-X/ZUGFeRD and Order-X are always strictly CII only, no UBL allowed.";
                    // Bei Mustang steht das vor den Meldungen aus der letzten Regeldatei und vor denen vom
                    // Nachrechnen (10).
                    let last = if part.profile.contains("xrechnung") { 27 } else { 24 };
                    let next = part.messages.iter().position(|m| m.kind == last || m.kind == 10);
                    part.messages.insert(next.unwrap_or(part.messages.len()), error(17, text));
                }
                Ok(part)
            }
            Err(e) if e.malformed => failed(22, e.to_string()),
            Err(e) => Err(LoadError(e.message)),
        }
    }

    /// Prüft Daten, die eine Rechnung im Profil BASIC ergänzen.
    fn additional_data(&self, data: &[u8]) -> Load<Option<Message>> {
        match Document::parse(data) {
            Ok(doc) => {
                let (findings, _) = self.library.check(&doc, Some(ADDITIONAL_DATA), &[], false)?;
                Ok(findings.first().map(|f| schema_message(2, f.line, f.column, &f.message)))
            }
            Err(e) if e.malformed => Ok(Some(schema_message(2, e.line, e.column, &e.message))),
            Err(e) => Err(LoadError(e.message)),
        }
    }
}

/// Endet die neueste Fassung vor ihrem `%%EOF`? Mustang liest dann die davor, also vielleicht eine andere Rechnung.
fn lacks_end(data: &[u8]) -> bool {
    let tail = &data[data.len().saturating_sub(TAIL)..];
    rfind(tail, b"%%EOF").is_some_and(|end| rfind(tail, b"startxref") > Some(end))
}

fn error(kind: u8, text: impl AsRef<str>) -> Message {
    Message::new(Severity::Error, kind, text)
}

fn no_metadata() -> Message {
    error(17, "Invalid XMP Metadata not found")
}

fn wrong_level() -> Message {
    error(23, "Not a PDF/A-3")
}

/// Die verletzten Regeln in der Reihenfolge des Profils, jede mit ihren Stellen.
fn violations(profile: &Profile, outcome: Outcome) -> Vec<Violation> {
    let mut places: Vec<Vec<Place>> = profile.rules.iter().map(|_| Vec::new()).collect();
    for failure in outcome.failures {
        places[failure.rule].push(Place { path: failure.place, message: failure.message });
    }
    let rules = profile.rules.iter().zip(outcome.tallies).zip(places);
    let violated = rules.filter(|((_, tally), _)| tally.failed > 0).map(|((rule, tally), places)| Violation {
        clause: rule.clause.clone(),
        number: rule.number,
        rule: rule.description.clone(),
        object: rule.object().into(),
        test: rule.condition.clone(),
        count: tally.failed,
        places,
    });
    violated.collect()
}

/// Prüft die Angaben zur Rechnung in den Metadaten. `named_xml` siehe [`Attachments`].
fn check_metadata(text: &str, named_xml: bool) -> Load<Vec<Message>> {
    if text.is_empty() {
        return Ok(vec![no_metadata()]);
    }
    let start = text.find('<').unwrap_or(0);
    let doc = match Document::parse_str(text[start..].into()) {
        Ok(doc) => doc,
        Err(e) if e.malformed => {
            return Ok(vec![error(28, "XMP Metadata: Could not parse XMP metadata (XML invalid)")]);
        }
        Err(e) => return Err(LoadError(format!("Metadaten: {}", e.message))),
    };
    let texts: Vec<_> = (0..doc.len()).filter(|&id| doc.kind(id) == Kind::Text && !doc.value(id).is_empty()).collect();
    // Angaben können ineinander stecken und lang sein. Darum setzt das den Inhalt nicht erst zusammen.
    let is_value = |id: u32, value: &str| {
        if doc.kind(id) == Kind::Attribute {
            return doc.value(id) == value;
        }
        let first = texts.partition_point(|&text| text < id);
        let mut inside = texts[first..].iter().take_while(|&&text| text < doc.end(id));
        inside.try_fold(value, |rest, &text| rest.strip_prefix(doc.value(text))) == Some("")
    };
    let mut messages = Vec::new();
    for Entry { name, values, missing, wrong: (kind, wrong) } in ENTRIES {
        // Als Element oder als Attribut an `rdf:Description`; der Namensraum zählt nicht.
        let is_entry = |&id: &u32| match doc.kind(id) {
            Kind::Element => doc.local_name(id) == name,
            Kind::Attribute => {
                doc.local_name(id) == name && doc.parent(id).is_some_and(|p| doc.local_name(p) == "Description")
            }
            _ => false,
        };
        let found: Vec<_> = (0..doc.len()).filter(is_entry).collect();
        if found.is_empty() {
            messages.push(error(missing, format!("XMP Metadata: {name} not found")));
        }
        if !found.iter().any(|&id| values.iter().any(|value| is_value(id, value))) {
            if name == "DocumentFileName" && named_xml {
                let text = "Potentially incorrectly named XML file attachments detected";
                messages.push(Message::new(Severity::Notice, 17, text));
            }
            messages.push(error(kind, format!("XMP Metadata: {name} {wrong}")));
        }
    }
    Ok(messages)
}

/// Eingebettete Dateien, soweit Mustang sie findet.
#[derive(Default)]
struct Attachments<'f> {
    invoice: Option<&'f Stream>,
    /// Daten, die eine Rechnung im Profil BASIC ergänzen.
    additional: Vec<&'f Stream>,
    /// Endet ein Name auf `.xml`?
    named_xml: bool,
}

impl<'f> Attachments<'f> {
    fn find(file: &'f File) -> Attachments<'f> {
        let mut found = Attachments::default();
        // Was bis zu einem Fehler gelesen ist, zählt.
        let _ = found.read(file);
        found
    }

    /// `None`: Bei einem solchen Fehler hört Mustang auf zu suchen.
    fn read(&mut self, file: &'f File) -> Option<()> {
        let tree = file.dict(file.dict(file.catalog(), "Names")?, "EmbeddedFiles")?;
        if let Some(names) = file.array(tree, "Names") {
            return self.read_node(file, names);
        }
        // Tiefer sucht Mustang nicht.
        for kid in file.array(tree, "Kids")? {
            if let Some(names) = file.resolve(kid).dict().and_then(|kid| file.array(kid, "Names")) {
                self.read_node(file, names)?;
            }
        }
        Some(())
    }

    fn read_node(&mut self, file: &'f File, names: &'f [Object]) -> Option<()> {
        self.named_xml = false;
        let string = |object: &'f Object| {
            let text = file.resolve(object).string()?;
            file.spend(text.len()).ok()?;
            Some(text)
        };
        // Steht ein Schlüssel mehrfach da, gilt der letzte Wert an der ersten Stelle.
        let mut files = HashMap::new();
        for [key, value] in names.as_chunks().0 {
            let value = file.resolve(value);
            if !value.is_null() && value.dict().is_none() {
                return None;
            }
            files.insert(string(key)?, value);
        }
        for [key, _] in names.as_chunks().0 {
            let Some(specification) = string(key).and_then(|key| files.remove(key)) else { continue };
            let specification = specification.dict()?;
            let names = ["UF", "F", "DOS", "Mac", "Unix"].iter();
            let name = names.filter_map(|key| string(specification.raw(key))).map(file_name).next()?;
            self.named_xml |= name.to_ascii_lowercase().ends_with(".xml");
            let content = file.get(file.dict(specification, "EF")?, "F").stream()?;
            if INVOICES.contains(&&*name) {
                self.invoice = Some(content);
            }
            if name.starts_with("additional_data") {
                self.additional.push(content);
            }
        }
        Some(())
    }
}

/// Name einer Datei. Anders als bei [`crate::pdf::text`] zählt auch UTF-16 mit vertauschten Bytes, aber kein
/// UTF-8.
fn file_name(bytes: &[u8]) -> String {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(&rest.as_chunks().0.iter().map(|&pair| unit(pair)).collect::<Vec<_>>())
    };
    match bytes {
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        _ => latin1(bytes),
    }
}
