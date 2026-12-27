//! Prüfung von XRechnung und ZUGFeRD/Factur-X wie mit Mustang.
//!
//! Mustang bringt die Regeldateien der Herausgeber in seinem Programmarchiv mit; von dort liest sie
//! auch der Prüfkern. Welche davon für eine Rechnung gelten, entscheidet ihr Profil (BT-24). Steckt sie in
//! einem PDF, muss auch das den Vorgaben entsprechen: Format PDF/A-3, Metadaten, Name der eingebetteten
//! Datei. Ablauf, Meldungen und Prüfbericht entsprechen Mustang 2.27 mit der Angabe `--no-notices`.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let validator = pruefkern::mustang::Validator::open("Mustang-CLI-2.27.0.jar".as_ref())?;
//! let report = validator.check("rechnung.xml", &std::fs::read("rechnung.xml")?)?;
//! println!("{}", if report.valid() { "gültig" } else { "ungültig" });
//! std::fs::write("rechnung-report.xml", report.xml())?;
//! # Ok(())
//! # }
//! ```

mod arithmetic;
mod pdf;
mod report;

pub use report::{Message, PdfPart, Place, Report, Rule, Severity, Violation, XmlPart};

use crate::font::Tables;
use crate::library::{Library, Shelf};
use crate::pdfa::Profile;
use crate::xml::{Document, Kind, NodeId};
use crate::zip::Archive;
use crate::{Load, LoadError, bad, schematron};
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

/// Ordner im Programmarchiv, in denen Regeldateien liegen: Schemas, Schematron-Regeln, Prüfprofile für PDF/A
/// und Tabellen zu Schriften.
const FOLDERS: [&str; 4] = ["schema/", "xslt/", "org/verapdf/pdfa/validation/", "font/"];
/// Regeldateien von Factur-X 1.10 (ZUGFeRD 2.6).
const FACTUR_X: &str = "ZF_260";
/// Regeldateien zum französischen Profil EXTENDED-CTC-FR.
const FRANCE: &str = "xslt/XP_Z12_014";
const EN16931: &str = "urn:cen.eu:en16931:2017";

/// Kürzere Dateien können keine Rechnung sein.
const MIN_SIZE: usize = 32;

/// Prüft Rechnungen; beliebig oft und aus mehreren Threads verwendbar.
pub struct Validator<'r> {
    library: Library<'r>,
    /// Prüfprofile für PDF/A.
    profiles: Shelf<Profile>,
    tables: Tables<'r>,
}

impl<'r> Validator<'r> {
    /// `read` liefert den Inhalt einer Regeldatei; die Namen sind Pfade wie im Programmarchiv von
    /// Mustang.
    pub fn new(read: impl Fn(&str) -> io::Result<Vec<u8>> + Send + Sync + 'r) -> Validator<'r> {
        let read = Arc::new(read);
        let again = read.clone();
        let tables = Tables::new(move |name| again(name));
        Validator { library: Library::new(move |name| read(name)), profiles: Shelf::default(), tables }
    }

    /// Liest die Regeldateien aus dem Programmarchiv von Mustang (`Mustang-CLI-….jar`) oder aus
    /// einem Ordner mit demselben Aufbau.
    pub fn open(path: &Path) -> io::Result<Validator<'static>> {
        if path.is_dir() {
            let folder = path.to_path_buf();
            return Ok(Validator::new(move |name| std::fs::read(folder.join(name))));
        }
        let archive = Archive::open(File::open(path)?, &FOLDERS)?;
        Ok(Validator::new(move |name| archive.read(name)))
    }

    /// Prüft eine Rechnung (XML oder PDF); `name` nennt sie im Bericht.
    ///
    /// Fehlt eine Regeldatei, enthält sie etwas Unbekanntes oder kann der Prüfkern die Rechnung
    /// nicht lesen, obwohl sie in Ordnung sein könnte, gibt es kein Ergebnis.
    pub fn check(&self, name: &str, bytes: &[u8]) -> Load<Report> {
        let mut report = Report::new(name);
        if bytes.len() < MIN_SIZE {
            report.messages.push(Message::new(Severity::Error, 5, "File too small"));
            return Ok(report);
        }
        if bytes.starts_with(b"%PDF") {
            self.check_pdf(bytes, &mut report)?;
            return Ok(report);
        }
        match Document::parse_without_comments(bytes) {
            Ok(doc) => report.xml = Some(self.xml_part(&doc)?),
            Err(e) if !e.malformed => return Err(LoadError(e.message)),
            Err(e) => {
                let text = format!("Die Datei ist kein PDF und auch kein fehlerfreies XML. {e}");
                report.messages.push(Message::new(Severity::Exception, 8, text));
            }
        }
        Ok(report)
    }

    /// Prüft die Rechnungsdaten. Kommentare fehlen darin schon, denn auch Mustang zeigt sie den Regeln nicht.
    fn xml_part(&self, doc: &Document) -> Load<XmlPart> {
        let start = Instant::now();
        let profile = profile(doc)?;
        let plan = Plan::new(doc, profile)?;
        let rules: Vec<&str> = plan.rules.iter().map(|r| &*r.0).collect();
        let (findings, outcomes) = self.library.check(doc, plan.schema.as_deref(), &rules, false)?;

        // Mustang nennt nur den ersten Verstoß gegen das Schema.
        let violation = findings.first().map(|f| schema_message(18, f.line, f.column, &f.message));
        let mut messages = Vec::from_iter(violation);
        messages.extend(plan.messages);
        let (mut fired, mut failed) = (0, 0);
        for ((file, kind), outcome) in plan.rules.iter().zip(outcomes) {
            match outcome {
                Ok(outcome) => {
                    fired += outcome.fired;
                    failed += outcome.failed;
                    let none = outcome.fired == 0;
                    messages.extend(outcome.findings.into_iter().map(|f| rule_message(file, *kind, f)));
                    if none {
                        messages.push(Message::new(Severity::Error, 26, "No rules matched, XML too minimal?"));
                    }
                }
                Err(e) => messages.push(Message::new(Severity::Exception, *kind, format!("Die Prüfung brach ab: {e}"))),
            }
        }
        messages.extend(arithmetic::check(doc)?.iter().map(|text| Message::new(Severity::Warning, 10, text)));
        let (profile, generation) = (profile.into(), plan.generation);
        Ok(XmlPart { profile, generation, fired, failed, duration: start.elapsed(), messages })
    }
}

/// Der Wortlaut nennt die Java-Klasse, wie Mustang es tut: Auswertungen erkennen daran die Meldung.
fn schema_message(kind: u8, line: u32, column: u32, text: &str) -> Message {
    let class = "org.xml.sax.SAXParseException";
    let text = format!("schema validation fails:{class}; lineNumber: {line}; columnNumber: {column}; {text}");
    Message::new(Severity::Error, kind, text)
}

fn rule_message(file: &str, kind: u8, finding: schematron::Finding) -> Message {
    let severity = match finding.flag.as_deref() {
        Some("warning") => Severity::Warning,
        Some("information") => Severity::Notice,
        _ => Severity::Error,
    };
    let rule = Rule { id: finding.id, file: file.into(), location: finding.location, test: finding.test };
    Message { rule: Some(rule), ..Message::new(severity, kind, finding.text) }
}

/// Kennung des Profils (BT-24). Steht sie mehrfach da, gilt wie bei Mustang die letzte.
fn profile(doc: &Document) -> Load<&str> {
    let named = |id: NodeId| match doc.local_name(id) {
        "CustomizationID" => true,
        "ID" => doc.parent(id).is_some_and(|p| doc.local_name(p) == "GuidelineSpecifiedDocumentContextParameter"),
        _ => false,
    };
    let text = (0..doc.len()).rev().find(|&t| doc.kind(t) == Kind::Text && doc.parent(t).is_some_and(named));
    match text {
        // Mustang läse nur eines der Stücke und wählte danach die Regeln.
        Some(t) if doc.is_split(t) => bad("CDATA oder ein Kommentar teilt die Kennung des Profils (BT-24)."),
        Some(t) => Ok(doc.value(t).trim_matches(|c| c <= ' ')),
        None => Ok(""),
    }
}

/// Nennt das Profil diese Kennung, allein oder mit einem Zusatz nach `#`?
fn conforms(profile: &str, uri: &str) -> bool {
    profile.strip_prefix(uri).is_some_and(|rest| rest.is_empty() || rest.starts_with('#'))
}

/// Was zu einer Rechnung zu prüfen ist.
#[derive(Default)]
struct Plan {
    generation: Option<u8>,
    schema: Option<String>,
    /// Regeldateien und die Nummer, unter der Mustang ihre Meldungen führt.
    rules: Vec<(String, u8)>,
    /// Was schon ohne Regeldateien feststeht.
    messages: Vec<Message>,
}

impl Plan {
    fn new(doc: &Document, profile: &str) -> Load<Plan> {
        match doc.local_name(doc.root_element()) {
            "CrossIndustryInvoice" => Ok(Plan::cii(doc, profile)),
            root @ ("Invoice" | "CreditNote") => Ok(Plan::ubl(root, profile)),
            "CrossIndustryDocument" => Ok(Plan::zugferd_1(profile)),
            "SCRDMCCBDACIOMessageStructure" => bad("Bestellungen (Order-X) werden nicht unterstützt."),
            _ => {
                let mut plan = Plan::default();
                plan.report(Severity::Error, 3, "Unsupported root element");
                Ok(plan)
            }
        }
    }

    fn report(&mut self, severity: Severity, kind: u8, text: &str) {
        self.messages.push(Message::new(severity, kind, text));
    }

    fn unsupported(&mut self, profile: &str) {
        let given = if profile.is_empty() { "(none given)" } else { profile };
        self.report(Severity::Error, 25, &format!("Unsupported profile type {given}"));
    }

    fn cii(doc: &Document, profile: &str) -> Plan {
        const SUPPORTED: [&str; 5] = [
            EN16931,
            "urn:factur-x.eu:1p0:minimum",
            "urn:factur-x.eu:1p0:basicwl",
            "urn:zugferd.de:2p0:minimum",
            "urn:zugferd.de:2p0:basicwl",
        ];
        let mut plan = Plan { generation: Some(2), ..Plan::default() };
        let has = |word| profile.contains(word);
        let (xrechnung, extended, french) = (has("xrechnung"), has("extended"), has("extended-ctc-fr"));
        let basic = has("basic") && !has("basicwl");
        // Mustang nimmt auch die zweite Kennung, meldet sie aber als unbekannt.
        let comfort = [EN16931, "urn:cen.eu:en16931:2017:compliant:factur-x.eu:1p0:en16931"];
        let comfort = comfort.iter().any(|uri| conforms(profile, uri)) && !extended && !xrechnung;
        let level = if has("minimum") {
            "MINIMUM"
        } else if has("basicwl") {
            "BASIC-WL"
        } else if basic {
            "BASIC"
        } else if comfort || xrechnung {
            "EN16931"
        } else if extended {
            "EXTENDED"
        } else {
            ""
        };
        // Nennt das Profil auch eine andere Stufe, geht diese vor.
        let xrechnung_only = xrechnung && level == "EN16931";
        if !level.is_empty() {
            let file = level.replace('-', "");
            plan.schema = Some(format!("schema/{FACTUR_X}/{level}/Factur-X_{file}.xsd"));
            if !xrechnung_only {
                let own = french && level == "EXTENDED";
                let own = own.then(|| format!("{FRANCE}/EXTENDED-CTC-FR-CII_V1.4.04.xslt"));
                plan.rules.push((own.unwrap_or(format!("xslt/{FACTUR_X}/FACTUR-X_{level}.xslt")), 4));
                if french && is_french(doc) {
                    plan.rules.push((format!("{FRANCE}/BR-FR-Flux2-Schematron-CII_V1.4.04.xslt"), 4));
                }
            }
        }
        if !SUPPORTED.iter().any(|uri| conforms(profile, uri)) {
            plan.unsupported(profile);
        }
        if xrechnung || basic || comfort {
            plan.rules.push(("xslt/en16931schematron/EN16931-CII-validation.xslt".into(), 24));
        }
        if xrechnung_only {
            // Mustang sucht die Version irgendwo in der Datei, nicht nur im Profil.
            const VERSIONS: [(&str, &str); 5] = [
                (":xrechnung_1.", "12"),
                (":xrechnung_2.0", "20"),
                (":xrechnung_2.1", "21"),
                (":xrechnung_2.2", "22"),
                (":xrechnung_2.3", "23"),
            ];
            let version = VERSIONS.iter().find(|v| doc.source().contains(v.0)).map_or("30", |v| v.1);
            plan.rules.push((xrechnung_rules("CII", version), 27));
        }
        plan
    }

    fn ubl(root: &str, profile: &str) -> Plan {
        let mut plan = Plan {
            generation: Some(2),
            schema: Some(format!("schema/UBL_21/maindoc/UBL-{root}-2.1.xsd")),
            rules: vec![("xslt/en16931schematron/EN16931-UBL-validation.xslt".into(), 24)],
            messages: Vec::new(),
        };
        if profile.contains("xrechnung") {
            let version = ["1.2", "2.0", "2.1", "2.2", "2.3", "3.0"].iter().find(|v| profile.ends_with(**v));
            match version {
                Some(v) => plan.rules.push((xrechnung_rules("UBL", &v.replace('.', "")), 27)),
                None => plan.report(Severity::Exception, 22, "Unsupported XR version"),
            }
        }
        plan
    }

    fn zugferd_1(profile: &str) -> Plan {
        const URI: &str = "urn:ferd:CrossIndustryDocument:invoice:1p0:";
        let mut plan = Plan {
            generation: Some(1),
            schema: Some("schema/ZF_10/ZUGFeRD1p0.xsd".into()),
            rules: vec![("xslt/ZUGFeRD_1p0.xslt".into(), 4)],
            messages: Vec::new(),
        };
        if !["basic", "comfort", "extended"].iter().any(|level| conforms(profile, &format!("{URI}{level}"))) {
            plan.unsupported(profile);
        }
        plan
    }
}

/// Regeldatei zu XRechnung. Bis 2.3 hat Mustang sie selbst übersetzt, seitdem nimmt es die veröffentlichte.
fn xrechnung_rules(syntax: &str, version: &str) -> String {
    let ending = if version == "30" { "xsl" } else { "xslt" };
    format!("xslt/XR_{version}/XRechnung-{syntax}-validation.{ending}")
}

/// Sitzen Verkäufer und Käufer in Frankreich?
fn is_french(doc: &Document) -> bool {
    ["SellerTradeParty", "BuyerTradeParty"].iter().all(|party| {
        // Bis hierhin reichen die Vereinbarung und der Beteiligte darin.
        let (mut agreement, mut inside) = (0, 0);
        let country = (0..doc.len()).filter(|&id| doc.is_element(id)).find(|&id| {
            match doc.local_name(id) {
                "ApplicableHeaderTradeAgreement" => agreement = agreement.max(doc.end(id)),
                name if name == *party && id < agreement => inside = inside.max(doc.end(id)),
                "CountryID" if id < inside => {
                    return doc.parent(id).is_some_and(|parent| doc.local_name(parent) == "PostalTradeAddress");
                }
                _ => {}
            }
            false
        });
        country.is_some_and(|id| doc.string_value(id).trim().eq_ignore_ascii_case("FR"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Zu jeder Länderkennung alle Elemente darüber durchzugehen, braucht bei diesen Mengen rund 20 Sekunden.
    #[test]
    fn viele_laender_kosten_wenig() {
        let start = Instant::now();
        let countries = format!("<PostalTradeAddress>{}</PostalTradeAddress>", "<CountryID/>".repeat(480_000));
        let seller = format!("<SellerTradeParty>{countries}</SellerTradeParty>");
        let text = ["<a>".repeat(990), seller, "</a>".repeat(990)].concat();
        assert!(!is_french(&Document::parse_str(text).unwrap()));
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    }

    #[test]
    fn kennung_des_profils() {
        let profile = |id: &str| {
            let text = format!(
                "<Invoice><CustomizationID>alt</CustomizationID><CustomizationID>{id}</CustomizationID></Invoice>"
            );
            let doc = Document::parse_without_comments(text.as_bytes()).unwrap();
            profile(&doc).map(String::from).map_err(|e| e.0)
        };
        for (id, want) in [
            ("urn:a#b", "urn:a#b"),
            ("\n urn:a&#35;b\t", "urn:a#b"),
            ("<![CDATA[ urn:a#b ]]>", "urn:a#b"),
            ("<!--x--><![CDATA[urn:a#b]]><!--x-->", "urn:a#b"),
            ("", "alt"),
            ("<![CDATA[]]>", "alt"),
        ] {
            assert_eq!(profile(id).as_deref(), Ok(want), "{id}");
        }
        for id in [
            "urn:<![CDATA[a]]>#b",
            "urn:a<![CDATA[#b]]>",
            "<![CDATA[urn:a]]>#b",
            "<![CDATA[urn:a]]><![CDATA[#b]]>",
            "<![CDATA[]]>urn:a#b",
            "urn:a#b<![CDATA[]]>",
            "\n<![CDATA[urn:a#b]]>\n",
            "urn:a<!--x-->#b",
        ] {
            let want = "CDATA oder ein Kommentar teilt die Kennung des Profils (BT-24).";
            assert_eq!(profile(id).unwrap_err(), want, "{id}");
        }
    }

    #[test]
    fn sitz_in_frankreich() {
        let address = |land: &str| format!("<PostalTradeAddress><CountryID>{land}</CountryID></PostalTradeAddress>");
        let party = |name: &str, content: &str| format!("<{name}TradeParty>{content}</{name}TradeParty>");
        let invoice = |inside: &str, outside: &str| {
            let text =
                format!("<a><ApplicableHeaderTradeAgreement>{inside}</ApplicableHeaderTradeAgreement>{outside}</a>");
            is_french(&Document::parse_str(text).unwrap())
        };
        let [seller, buyer] = ["Seller", "Buyer"].map(|name| party(name, &address(" fr ")));
        assert!(invoice(&(seller.clone() + &buyer), ""));
        assert!(!invoice(&seller, &buyer), "Käufer außerhalb der Vereinbarung");
        assert!(!invoice(&(seller.clone() + &address("FR")), ""), "Anschrift ohne Beteiligten");
        assert!(!invoice(&(seller.clone() + &party("Buyer", "<CountryID>FR</CountryID>")), ""), "keine Anschrift");
        let first = |land: &str| party("Buyer", &format!("{}{}", address(land), address("FR")));
        assert!(!invoice(&(seller.clone() + &first("DE")), ""), "die erste Anschrift zählt");
    }
}
