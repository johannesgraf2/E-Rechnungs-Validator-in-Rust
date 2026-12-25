//! Prüft Beispiele nach einer kleinen Konfiguration im Format des KoSIT-Validators. Die Sollwerte
//! (`kosit/*.txt`) stammen von dessen Version 1.6.3, siehe `abgleich/README.md`.

#[path = "../examples/gemeinsam/aussagen.rs"]
mod aussagen;

use aussagen::statements;
use pruefkern::kosit::{Level, Place, Validator};
use pruefkern::xml::Document;
use pruefkern::{Decision, LoadError};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

fn read(name: &str) -> io::Result<Vec<u8>> {
    std::fs::read(format!("tests/regeln/{name}"))
}

fn validator() -> Validator<'static> {
    Validator::load("scenarios.xml", read).unwrap()
}

fn invoice(name: &str) -> Vec<u8> {
    std::fs::read(format!("tests/kosit/{name}.xml")).unwrap()
}

#[test]
fn berichte_wie_der_kosit_validator() {
    let validator = validator();
    for name in ["gut", "fehler", "milde", "schema", "abbruch", "doppelt", "unbekannt", "kaputt"] {
        let report = validator.check(&format!("{name}.xml"), &invoice(name)).unwrap();
        let have = statements(report.xml().as_bytes()).unwrap();
        let want = std::fs::read_to_string(format!("tests/kosit/{name}.txt")).unwrap();
        assert_eq!(have, want.lines().collect::<Vec<_>>(), "{name}");
        assert_eq!(report.accepted(), want.ends_with("accept\n"), "{name}");
        assert_eq!(report.valid(), want.starts_with("report valid=true"), "{name}");
    }
}

/// Nennt der Bericht in HTML diese Texte? Er muss außerdem gültiges XML sein, denn so steht er
/// auch im Prüfbericht.
fn assert_html(html: &str, texts: &[&str]) {
    let page = html.strip_prefix("<!DOCTYPE html>\n").unwrap().replace("<br/>", " ");
    let page = Document::parse(page.as_bytes()).unwrap();
    let text = page.string_value(page.root_element()).split_whitespace().collect::<Vec<_>>().join(" ");
    for expected in texts {
        assert!(text.contains(expected), "\"{expected}\" fehlt in: {text}");
    }
}

#[test]
fn darstellung_in_html() {
    let validator = validator();
    let html = |name: &str| validator.check(&format!("{name}.xml"), &invoice(name)).unwrap().html();
    assert_html(
        &html("gut"),
        &[
            "Referenz: gut.xml",
            "Erkannter Dokumenttyp: Strenge Prüfung",
            "weder Fehler noch Warnungen. Es ist konform",
            "anzunehmen und weiter zu verarbeiten.",
            "0001 rechnung version=1 0002 nummer R-1",
        ],
    );
    assert_html(
        &html("fehler"),
        &[
            "Regeln (SchXslt) (val-sch.1) 11 1 1",
            "val-sch.1.1 N-1 warning [N-1] ungültige Nummer Pfad: /Q{urn:beispiel:rechnung}rechnung[1]",
            "nicht konform zu den formalen Vorgaben",
            "Bewertung: Es wird empfohlen das Dokument zurückzuweisen.",
            "nummer R 1 < ü",
        ],
    );
    assert_html(&html("milde"), &["da die vorhandenen Fehler derzeit toleriert werden."]);
    assert_html(&html("schema"), &["cvc-type.3.1.3 error The value 'DEU'", "Zeile: 4 Spalte: 23"]);
    assert_html(&html("abbruch"), &["Verarbeitungsfehler:", "nicht vollständig durchgeführt", "Regel S-1"]);
    assert_html(&html("unbekannt"), &["Erkannter Dokumenttyp: unbekannt", "da kein Prüfszenario gegriffen hat"]);
    assert_html(&html("kaputt"), &["must be terminated by the matching end-tag", "Zeile: 3 Spalte: 16"]);
}

#[test]
fn anlagen_erscheinen_nicht_als_text() {
    let xml = b"<a><AttachmentBinaryObject mimeCode='application/pdf'>JVBERi0=</AttachmentBinaryObject></a>";
    let html = validator().check("a.xml", xml).unwrap().html();
    assert_html(&html, &["AttachmentBinaryObject [ … ] mimeCode=application/pdf"]);
    assert!(!html.contains("JVBERi0="));
}

#[test]
fn einstufung_und_abbruch() {
    let validator = validator();
    let report = validator.check("milde.xml", &invoice("milde")).unwrap();
    assert_eq!(report.scenario(), Some("Milde Prüfung"));
    let levels = |code: &str| {
        let message = report.messages().find(|m| m.code == code).unwrap();
        (message.level, message.custom_level)
    };
    assert_eq!(levels("E-1"), (Level::Error, Level::Warning));
    assert_eq!(levels("N-2"), (Level::Error, Level::Information));
    assert_eq!(levels("N-1"), (Level::Warning, Level::Warning));
    assert!(report.accepted() && !report.valid() && report.complete());

    let report = validator.check("abbruch.xml", &invoice("abbruch")).unwrap();
    assert!(!report.complete() && !report.accepted());
    let message = &report.steps()[1].messages[0];
    assert_eq!((message.id.as_str(), &message.place), ("val-sch.1.processing-error", &Place::Path("/".into())));
    assert!(message.text.contains("Cannot convert string \"viel\" to xs:decimal"), "{}", message.text);
}

#[test]
fn automatische_entscheidung_braucht_ein_eindeutiges_ergebnis() {
    let validator = validator();
    for (name, expected) in [
        ("gut", Decision::Accept),
        ("fehler", Decision::Reject),
        ("schema", Decision::Reject),
        ("milde", Decision::Review),
        ("abbruch", Decision::Review),
        ("unbekannt", Decision::Review),
        ("doppelt", Decision::Review),
        ("kaputt", Decision::Review),
    ] {
        let report = validator.check(name, &invoice(name)).unwrap();
        assert_eq!(report.decision(), expected, "{name}");
    }

    // Eine Warnung allein genügt im VARL-Bericht für valid=false.
    let warning = String::from_utf8(invoice("gut")).unwrap().replace("R-1", "R 1");
    let report = validator.check("warnung.xml", warning.as_bytes()).unwrap();
    assert!(report.accepted() && !report.valid());
    assert_eq!(report.decision(), Decision::Accept);

    // Dieselbe Warnung darf auch nach einer Hochstufung nicht allein zur Ablehnung führen.
    let strict = Validator::load("scenarios.xml", |name| {
        if name != "scenarios.xml" {
            return read(name);
        }
        let config = String::from_utf8(read(name)?).unwrap();
        let level = "<customLevel level='error'>N-1</customLevel>";
        Ok(config.replacen("</createReport>", &format!("{level}</createReport>"), 1).into())
    })
    .unwrap();
    let report = strict.check("warnung.xml", warning.as_bytes()).unwrap();
    assert!(!report.accepted());
    assert_eq!(report.decision(), Decision::Review);
}

/// Von sehr vielen Meldungen steht nur ein Teil im Bericht. An Einstufung und Bewertung ändert das nichts.
#[test]
fn sehr_viele_meldungen() {
    let validator = validator();
    let comments = format!("{}</r:rechnung>", "<!-- -->".repeat(10_010));
    let check = |name: &str| {
        let xml = String::from_utf8(invoice(name)).unwrap().replace("</r:rechnung>", &comments);
        let report = validator.check("viele.xml", xml.as_bytes()).unwrap();
        let last = report.steps()[1].messages.last().unwrap().clone();
        assert!(last.text.starts_with("Weitere Meldungen zu dieser Regel sind nicht aufgeführt"), "{}", last.text);
        assert!(!report.valid() && report.complete());
        (report.accepted(), last.code, last.level, last.custom_level)
    };
    assert_eq!(check("milde"), (true, "E-1".into(), Level::Error, Level::Warning));
    assert_eq!(check("gut"), (false, "E-1".into(), Level::Error, Level::Error));
}

/// Lädt die Konfiguration, nachdem in einer Datei eine Stelle ersetzt ist.
fn changed(file: &str, from: &str, to: &str) -> Result<(), LoadError> {
    let found = AtomicBool::new(false);
    let result = Validator::load("scenarios.xml", |name| {
        let content = read(name)?;
        if name != file {
            return Ok(content);
        }
        let content = String::from_utf8(content).unwrap();
        found.store(content.contains(from), Ordering::Relaxed);
        Ok(content.replacen(from, to, 1).into_bytes())
    });
    let result = result.map(drop);
    assert!(found.load(Ordering::Relaxed), "{from} steht nicht in {file}");
    result
}

/// Was der Lader nicht kennt, darf er nicht übergehen: Sonst wäre die Bewertung eine andere.
#[test]
fn unbekanntes_ist_ein_fehler() {
    let cases = [
        (
            "scenarios.xml",
            "frameworkVersion=\"1.0.0\"",
            "frameworkVersion=\"2.0\"",
            "Zeile 3: frameworkVersion \"2.0\"",
        ),
        ("scenarios.xml", "/framework/1/scenarios\"", "/framework/2/scenarios\"", "keine Konfiguration"),
        ("scenarios.xml", "<author>", "<author psvi=\"\">", ""),
        ("scenarios.xml", "<date>2026-12-24</date>", "<neu/>", "Zeile 6: neu wird nicht unterstützt"),
        ("scenarios.xml", "<date>2026-12-24</date>", "<x:neu xmlns:x=\"urn:x\"/>", "x:neu wird nicht unterstützt"),
        ("scenarios.xml", "<match>", "<neu/><match>", "neu wird nicht unterstützt"),
        ("scenarios.xml", "<match>", "<name>Zwei</name><match>", "name steht mehrfach"),
        ("scenarios.xml", "<match>exists(", "<match>existiert(", "existiert"),
        ("scenarios.xml", "Strenge Prüfung", "Fallback", "vorbehalten"),
        ("scenarios.xml", "<validateWithSchematron>", "<validateWithSchematron psvi=\"true\">", "psvi"),
        ("scenarios.xml", "rep:accept[1]</acceptMatch>", "rep:accept</acceptMatch>", "braucht match"),
        ("scenarios.xml", "<location>rechnung.xsd</location>", "<location>../rechnung.xsd</location>", "außerhalb"),
        ("scenarios.xml", "<location>rechnung.xsd</location>", "", "Erwartet werden name und location"),
        ("scenarios.xml", "level=\"warning\"", "level=\"egal\"", "Einstufung \"egal\""),
        ("scenarios.xml", ">N-2<", ">N-2 S-1<", "S-1 ist mehrfach eingestuft"),
        ("default-report.xsl", "('fatal', 'error')", "('fatal')", "template match=svrl:failed-assert"),
        ("default-report.xsl", "<xsl:template name=\"documentData\" />", "", "Es fehlen Teile"),
        ("xrechnung-report.xsl", "$input-document/*/cbc:ID,", "", "xrechnung-report.xsl"),
    ];
    for (file, from, to, message) in cases {
        match changed(file, from, to) {
            Ok(()) => assert!(message.is_empty(), "nicht erkannt: {to}"),
            Err(e) => assert!(!message.is_empty() && e.0.contains(message), "{to}: {e}"),
        }
    }
    // Die Darstellung in HTML macht der Prüfkern selbst; dort darf sich etwas ändern.
    changed("default-report.xsl", "font-family: Calibri;", "font-family: Arial;").unwrap();
}

#[test]
fn ohne_regeldatei_kein_ergebnis() {
    let missing = AtomicBool::new(true);
    let validator = Validator::load("scenarios.xml", |name| {
        if name == "skeleton.xsl" && missing.load(Ordering::Relaxed) {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        read(name)
    })
    .unwrap();
    let error = validator.check("gut.xml", &invoice("gut")).err().unwrap();
    assert!(error.0.starts_with("skeleton.xsl: "), "{error}");
    // Ein Lesefehler gilt nur für diese eine Rechnung.
    missing.store(false, Ordering::Relaxed);
    assert!(validator.check("gut.xml", &invoice("gut")).unwrap().accepted());
}

/// XML erlaubt den Doppelpunkt an dieser Stelle, der KoSIT-Validator nicht.
#[test]
fn verarbeitungsanweisung_mit_doppelpunkt() {
    let validator = validator();
    let good = String::from_utf8(invoice("gut")).unwrap();
    for (from, to, place) in [
        ("?>\n", "?>\n<?pi:bad data?>", (2, 1)),
        ("R-1", "R-<?pi:bad data?>1", (3, 15)),
        ("</r:rechnung>", "</r:rechnung>\n<?pi:bad?>", (8, 1)),
        ("?>\n", "?>\n<?gut?><?:bad x?><?pi:bad?>", (2, 8)),
    ] {
        let xml = good.replacen(from, to, 1);
        let report = validator.check("anweisung.xml", xml.as_bytes()).unwrap();
        assert!(!report.accepted() && !report.valid(), "{xml}");
        assert_eq!(report.decision(), Decision::Review);
        let messages: Vec<_> = report.messages().map(|m| (&*m.id, &*m.text, &m.place)).collect();
        let name = if to.contains("<?:bad") { ":bad" } else { "pi:bad" };
        let text = format!("Invalid processing instruction name ({name})");
        let place = Place::Position { line: place.0, column: place.1 };
        assert_eq!(messages, [("val-xml.1", text.as_str(), &place)], "{xml}");
        // Ohne Doppelpunkt stört eine Anweisung nicht.
        let xml = xml.replace("pi:bad", "pi-bad").replace("<?:bad", "<?bad");
        assert!(validator.check("anweisung.xml", xml.as_bytes()).unwrap().accepted(), "{xml}");
    }
}

#[test]
fn stelle_eines_fehlers_in_utf_16() {
    let validator = validator();
    let text = String::from_utf8(invoice("gut")).unwrap().replace("UTF-8", "UTF-16");
    for unit in [u16::to_le_bytes, u16::to_be_bytes] {
        let encode = |text: &str| text.encode_utf16().flat_map(unit).collect::<Vec<u8>>();
        let whole = encode(&format!("\u{feff}{text}"));
        assert!(validator.check("gut.xml", &whole).unwrap().accepted());
        let mut cases = vec![(whole.iter().copied().chain([0]).collect::<Vec<u8>>(), (8, 1))];
        for (value, place) in [("R-1", (3, 13)), ("DE<", (4, 11)), ("50</r:summe>", (6, 12))] {
            // Die erste Hälfte eines Zeichens, zu der die zweite fehlt.
            let at = 2 + encode(&text[..text.find(value).unwrap()]).len();
            cases.push(([&whole[..at], &unit(0xD800), &whole[at..]].concat(), place));
        }
        for (xml, (line, column)) in cases {
            let report = validator.check("wide.xml", &xml).unwrap();
            let messages: Vec<_> = report.messages().map(|m| (&*m.text, &m.place)).collect();
            let place = Place::Position { line, column };
            assert_eq!(messages, [("Die Datei ist nicht gültig in UTF-16 kodiert.", &place)]);
            assert!(!report.accepted());
            assert!(report.xml().contains(&format!("lineNumber=\"{line}\" columnNumber=\"{column}\"")));
            assert_html(&report.html(), &[&format!("Zeile: {line} Spalte: {column}")]);
        }
    }
}

/// Was der Parser nicht lesen kann, ist kein Fehler in der Rechnung.
#[test]
fn unlesbar_heisst_nicht_fehlerhaft() {
    let validator = validator();
    let error = validator.check("a.xml", b"<?xml version='1.0' encoding='EBCDIC'?><a/>").err().unwrap();
    assert_eq!(error.0, "Die Zeichenkodierung \"EBCDIC\" ist nicht bekannt.");
    assert!(!validator.check("a.xml", b"<a>").unwrap().accepted());
    let xml = String::from_utf8(invoice("gut")).unwrap().replace(">05<", &format!(">0.{}<", "1".repeat(70_000)));
    let error = validator.check("a.xml", xml.as_bytes()).err().unwrap();
    assert_eq!(error.0, "Eine Zahl hat mehr als 1000 Ziffern.");
}
