//! Prüft Rechnungen im PDF wie mit Mustang, aber nach kleinen eigenen Regeldateien. Die Sollwerte
//! (`mustang/pdf.txt`) stammen von Mustang 2.26.0 mit denselben Dateien, siehe `abgleich/README.md`.

#[path = "../examples/gemeinsam/aussagen.rs"]
mod aussagen;
mod gemeinsam;

use aussagen::statements;
use gemeinsam::zugferd::{CATALOG, METADATA, attach, good, metadata};
use gemeinsam::{append, compare, keep, rule_file, start};
use pruefkern::Decision;
use pruefkern::mustang::{Report, Severity, Validator};
use std::collections::BTreeMap;

fn check(name: &str, data: &[u8]) -> Report {
    keep(name, data);
    Validator::new(rule_file).check(&format!("{name}.pdf"), data).unwrap()
}

#[test]
fn entscheidung_bezieht_pdf_und_eingebettete_rechnung_ein() {
    let validator = Validator::new(rule_file);
    let decision = |pdf: gemeinsam::Pdf| validator.check("test.pdf", &pdf.build()).unwrap().decision();
    assert_eq!(decision(good()), Decision::Accept);
    let broken = good().object(1, &CATALOG.replace("/AF [5 0 R]", "/Verstossgegenregeln /Beispiel"));
    assert_eq!(decision(broken.clone()), Decision::Reject);
    assert_eq!(decision(attach(broken, 5, "factur-x.xml", b"")), Decision::Review);
}

#[test]
fn berichte_wie_mustang() {
    let xmp = |from: &str, to: &str| {
        assert!(METADATA.contains(from), "{from}");
        metadata(good(), &METADATA.replace(from, to))
    };
    let catalog = |from: &str, to: &str| {
        assert!(CATALOG.contains(from), "{from}");
        good().object(1, &CATALOG.replace(from, to))
    };
    let invoice = |xml: &[u8]| attach(good(), 5, "factur-x.xml", xml);
    let two = |second: &str| {
        let names = format!("(factur-x.xml) 5 0 R ({second}) 7 0 R");
        attach(catalog("(factur-x.xml) 5 0 R", &names), 7, second, b"<Name/>")
    };
    let sample = |name: &str| std::fs::read(format!("tests/mustang/{name}.xml")).unwrap();
    let ubl = String::from_utf8(sample("ubl")).unwrap();
    let miscalculated = ubl.replace("#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0", "").replace("75.01", "75.02");
    let entries = METADATA.split_once("    <fx:").unwrap().0;
    let cases = [
        ("in Ordnung", good()),
        ("Verstöße gegen PDF-A", catalog("/AF [5 0 R]", "/Verstossgegenregeln /Beispiel")),
        ("andere Stufe", xmp("pdfaid:part='3'", "pdfaid:part='2'")),
        ("Metadaten fehlen", catalog("/Metadata 4 0 R", "")),
        ("Metadaten leer", metadata(good(), "")),
        ("Metadaten kaputt", metadata(good(), METADATA.strip_suffix("'w'?>").unwrap())),
        ("Angaben fehlen", metadata(good(), &format!("{entries}</rdf:Description></rdf:RDF>"))),
        (
            "Angaben falsch",
            metadata(
                good(),
                &METADATA
                    .replace("EXTENDED", "extended")
                    .replace("INVOICE", "RECHNUNG")
                    .replace("factur-x.xml", "rechnung.xml")
                    .replace("1.0<", "9<"),
            ),
        ),
        (
            "Angaben aus mehreren Stücken",
            metadata(
                good(),
                &METADATA
                    .replace("INVOICE<", "INVOICE<fx:x>N</fx:x><")
                    .replace("1.0<", "9<fx:Version>1<fx:x/>.<!-- 5 -->0</fx:Version><"),
            ),
        ),
        ("Rechnung heißt anders", attach(good(), 5, "rechnung.xml", &sample("gruppen"))),
        ("Rechnung ist keine Datei", good().object(6, "null")),
        ("Rechnung leer", invoice(b"")),
        ("Rechnung kaputt", invoice(&sample("kaputt"))),
        ("Rechnung mit Fehlern", invoice(&sample("meldungen"))),
        ("Rechnung in UBL", invoice(ubl.as_bytes())),
        ("Rechnung in UBL mit Rechenfehler", invoice(miscalculated.as_bytes())),
        ("letzte von zwei Rechnungen zählt", two("xrechnung.xml")),
        ("andere Datei daneben", two("lieferschein.xml")),
        ("Ergänzung mit Fehler", two("additional_data.xml")),
    ];
    let mut text = String::new();
    for (name, pdf) in cases {
        let report = check(name, &pdf.build());
        let lines = statements(report.xml().as_bytes()).unwrap();
        let summaries: Vec<_> = lines.iter().filter_map(|line| line.strip_prefix("summary status=")).collect();
        assert_eq!(report.valid(), summaries == ["valid", "valid"], "{name}");
        assert_eq!(report.invoice.is_some(), report.xml.is_some(), "{name}");
        text += &format!("== {name}\n{}\n", lines.join("\n"));
    }
    compare("tests/mustang/pdf.txt", &text);
    assert!(check("in Ordnung", &good().build()).invoice == Some(sample("gruppen")));
    // Welche von zwei Rechnungen geprüft wurde, sieht man an der ausgegebenen.
    let last = check("letzte von zwei Rechnungen zählt", &two("xrechnung.xml").build());
    assert_eq!(last.invoice.as_deref(), Some(&b"<Name/>"[..]));
}

/// Hier weicht der Prüfkern ab: Er nennt den Grund, und er sucht nicht nach Resten einer Rechnung.
#[test]
fn pdf_das_sich_nicht_oeffnen_laesst() {
    let mut cut = good().build();
    cut.truncate(cut.len() - 40);
    let locked = std::fs::read("tests/pdf/kennwort.pdf").unwrap();
    let no_start = "Am Ende des PDFs fehlt \"startxref\".";
    for (data, reason) in [(cut, no_start), (locked, "Das PDF ist mit einem Kennwort geschützt.")] {
        let report = check("unlesbar", &data);
        let part = report.pdf.as_ref().unwrap();
        let messages: Vec<_> = part.messages.iter().map(|m| (m.severity, m.kind, m.text.as_str())).collect();
        let text = format!("Das PDF lässt sich nicht öffnen: {reason}");
        let want = [(7, text.as_str()), (17, "Invalid XMP Metadata not found"), (23, "Not a PDF/A-3")];
        assert_eq!(messages, want.map(|(kind, text)| (Severity::Error, kind, text)));
        assert_eq!((part.level.as_str(), part.valid(), report.valid()), ("0", false, false));
        assert!(report.xml.is_none());
        assert_eq!((report.messages[0].severity, report.messages[0].kind), (Severity::Exception, 17));
    }
}

/// Mustang sucht in den letzten 2.048 Bytes nach `%%EOF` und liest die Fassung davor, veraPDF immer die neueste.
#[test]
fn kein_urteil_ohne_schluss_der_neuesten_fassung() {
    let check = |data: &[u8]| Validator::new(rule_file).check("test.pdf", data).map(|report| report.valid());
    let cut = |data: &[u8]| check(data.strip_suffix(b"%%EOF\n").unwrap());
    let first = good().build();
    let with_newer = |text: &str| {
        let mut data = first.clone();
        append(&mut data, &BTreeMap::from([(7, format!("({text})").into())]), &format!("/Prev {}", start(&first)));
        data
    };
    assert!(check(&with_newer("neu")).unwrap());
    let error = cut(&with_newer("neu")).unwrap_err();
    assert_eq!(error.to_string(), "Der neuesten Fassung im PDF fehlt \"%%EOF\" am Ende.");
    // Hier lesen alle dieselbe Fassung. Dass der Schluss fehlt, ist nur ein Verstoß gegen PDF/A.
    for data in [with_newer(&"-".repeat(2048)), first.clone()] {
        assert!(cut(&data).is_ok());
    }
}
