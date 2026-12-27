//! Prüft Beispiele wie mit Mustang, aber nach kleinen eigenen Regeldateien. Die Sollwerte
//! (`mustang/*.txt`) stammen von Mustang 2.27.0 mit denselben Dateien, siehe `abgleich/README.md`.

#[path = "../examples/gemeinsam/aussagen.rs"]
mod aussagen;
mod gemeinsam;

use aussagen::statements;
use gemeinsam::rule_file;
use pruefkern::Decision;
use pruefkern::mustang::{Message, Report, Severity, Validator};
use std::io;
use std::sync::Mutex;

const CII: &str = "CrossIndustryInvoice";
const XRECHNUNG: &str = "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung";

#[test]
fn berichte_wie_mustang() {
    let validator = Validator::new(rule_file);
    for name in ["meldungen", "gruppen", "ubl", "zugferd1", "profil", "wurzel", "kaputt", "winzig"] {
        let file = format!("{name}.xml");
        let report = validator.check(&file, &std::fs::read(format!("tests/mustang/{file}")).unwrap()).unwrap();
        let have = statements(report.xml().as_bytes()).unwrap();
        let want = std::fs::read_to_string(format!("tests/mustang/{name}.txt")).unwrap();
        assert_eq!(have, want.lines().collect::<Vec<_>>(), "{name}");
        assert_eq!(report.valid(), want.ends_with("summary status=valid\n"), "{name}");
    }
}

/// Rechnung mit diesem Profil und weiteren Elementen; `Name` löst eine Regel aus.
fn invoice(root: &str, profile: &str, content: &str) -> Vec<u8> {
    let id = if root == "Invoice" { "CustomizationID" } else { "ID" };
    let profile = format!("<{id}>{profile}</{id}>");
    let context = "GuidelineSpecifiedDocumentContextParameter";
    let profile = if root == "Invoice" { profile } else { format!("<{context}>{profile}</{context}>") };
    format!("<{root} xmlns='urn:beispiel:rechnung'>{profile}<TypeCode>380</TypeCode>{content}</{root}>").into()
}

/// Prüft und nennt dazu die Regeldateien, die dafür gelesen wurden.
fn check(xml: &[u8]) -> (Report, Vec<String>) {
    let files = Mutex::new(Vec::new());
    let log = |name: &str| {
        files.lock().unwrap().push(name.to_string());
        rule_file(name)
    };
    let report = Validator::new(log).check("rechnung.xml", xml).unwrap();
    let mut files = files.into_inner().unwrap();
    files.sort();
    (report, files)
}

fn messages(report: &Report) -> Vec<(Severity, u8, &str)> {
    let xml = report.xml.iter().flat_map(|part| &part.messages);
    xml.chain(&report.messages).map(|m| (m.severity, m.kind, m.text.as_str())).collect()
}

#[test]
fn profil_bestimmt_die_regeldateien() {
    const EN16931: &str = "urn:cen.eu:en16931:2017";
    let cases: [(&str, &str, &[&str]); 14] = [
        (CII, "urn:factur-x.eu:1p0:minimum", &["ZF_260/MINIMUM/Factur-X_MINIMUM.xsd", "ZF_260/FACTUR-X_MINIMUM.xslt"]),
        (CII, "urn:zugferd.de:2p0:basicwl", &["ZF_260/BASIC-WL/Factur-X_BASICWL.xsd", "ZF_260/FACTUR-X_BASIC-WL.xslt"]),
        (
            CII,
            "urn:cen.eu:en16931:2017#compliant#urn:factur-x.eu:1p0:basic",
            &[
                "ZF_260/BASIC/Factur-X_BASIC.xsd",
                "ZF_260/FACTUR-X_BASIC.xslt",
                "en16931schematron/EN16931-CII-validation.xslt",
            ],
        ),
        (
            CII,
            EN16931,
            &[
                "ZF_260/EN16931/Factur-X_EN16931.xsd",
                "ZF_260/FACTUR-X_EN16931.xslt",
                "en16931schematron/EN16931-CII-validation.xslt",
            ],
        ),
        (
            CII,
            "urn:cen.eu:en16931:2017#conformant#urn:factur-x.eu:1p0:extended",
            &["ZF_260/EXTENDED/Factur-X_EXTENDED.xsd", "ZF_260/FACTUR-X_EXTENDED.xslt"],
        ),
        (
            CII,
            "urn:cen.eu:en16931:2017#conformant#urn.cpro.gouv.fr:1p0:extended-ctc-fr",
            &["ZF_260/EXTENDED/Factur-X_EXTENDED.xsd", "XP_Z12_014/EXTENDED-CTC-FR-CII_V1.4.04.xslt"],
        ),
        (
            CII,
            "xrechnung_3.0",
            &[
                "ZF_260/EN16931/Factur-X_EN16931.xsd",
                "XR_30/XRechnung-CII-validation.xsl",
                "en16931schematron/EN16931-CII-validation.xslt",
            ],
        ),
        (
            CII,
            "xrechnung_2.2",
            &[
                "ZF_260/EN16931/Factur-X_EN16931.xsd",
                "XR_22/XRechnung-CII-validation.xslt",
                "en16931schematron/EN16931-CII-validation.xslt",
            ],
        ),
        (CII, "unsinn", &[]),
        ("Invoice", EN16931, &["UBL_21/maindoc/UBL-Invoice-2.1.xsd", "en16931schematron/EN16931-UBL-validation.xslt"]),
        (
            "Invoice",
            "xrechnung_3.0",
            &[
                "UBL_21/maindoc/UBL-Invoice-2.1.xsd",
                "XR_30/XRechnung-UBL-validation.xsl",
                "en16931schematron/EN16931-UBL-validation.xslt",
            ],
        ),
        (
            "Invoice",
            "xrechnung_9.9",
            &["UBL_21/maindoc/UBL-Invoice-2.1.xsd", "en16931schematron/EN16931-UBL-validation.xslt"],
        ),
        (
            "CrossIndustryDocument",
            "urn:ferd:CrossIndustryDocument:invoice:1p0:comfort",
            &["ZF_10/ZUGFeRD1p0.xsd", "ZUGFeRD_1p0.xslt"],
        ),
        ("CrossIndustryDocument", "unsinn", &["ZF_10/ZUGFeRD1p0.xsd", "ZUGFeRD_1p0.xslt"]),
    ];
    for (root, profile, files) in cases {
        let full = profile.replace("xrechnung", XRECHNUNG);
        let (report, have) = check(&invoice(root, &full, ""));
        let folder = |file: &str| if file.ends_with(".xsd") { "schema" } else { "xslt" };
        let want: Vec<String> = files.iter().map(|file| format!("{}/{file}", folder(file))).collect();
        assert_eq!(have, want, "{root} {profile}");
        assert_eq!(report.xml.as_ref().unwrap().profile, full);

        let unmatched = (root == "CrossIndustryDocument").then_some("No rules matched, XML too minimal?");
        let unsupported = match (root, profile) {
            (_, "unsinn") => Some("Unsupported profile type unsinn"),
            ("Invoice", "xrechnung_9.9") => Some("Unsupported XR version"),
            _ => None,
        };
        let texts: Vec<&str> = messages(&report).iter().map(|m| m.2).collect();
        assert_eq!(texts, unsupported.into_iter().chain(unmatched).collect::<Vec<_>>(), "{root} {profile}");
        assert_eq!(report.valid(), texts.is_empty());
    }
}

#[test]
fn franzoesische_regeln_nur_innerhalb_frankreichs() {
    let party = |name: &str, country: &str| {
        format!("<{name}><PostalTradeAddress><CountryID>{country}</CountryID></PostalTradeAddress></{name}>")
    };
    let french = |seller: &str, buyer: &str, profile: &str| {
        let parties = party("SellerTradeParty", seller) + &party("BuyerTradeParty", buyer);
        let agreement = format!("<ApplicableHeaderTradeAgreement>{parties}</ApplicableHeaderTradeAgreement>");
        check(&invoice(CII, profile, &agreement)).1.iter().any(|file| file.contains("BR-FR"))
    };
    let extended = "urn:cen.eu:en16931:2017#conformant#urn.cpro.gouv.fr:1p0:extended-ctc-fr";
    assert!(french("FR", " fr ", extended));
    assert!(!french("FR", "DE", extended));
    assert!(!french("DE", "FR", extended));
    for profile in ["urn:cen.eu:en16931:2017", &format!("{XRECHNUNG}_3.0")] {
        assert!(!french("FR", "FR", profile), "{profile}");
    }
}

#[test]
fn abgebrochene_regeldatei_haelt_die_anderen_nicht_auf() {
    let validator = Validator::new(|name| {
        let rules = String::from_utf8(rule_file(name)?).unwrap();
        // Nur die Regeln zu XRechnung rechnen mit dem Kurs.
        Ok(if name.contains("XR_30") { rules } else { rules.replace("xs:decimal(.)", "1") }.into_bytes())
    });
    let xml = invoice("Invoice", &format!("{XRECHNUNG}_3.0"), "<Rate>viel</Rate><Name/>");
    let report = validator.check("rechnung.xml", &xml).unwrap();
    let have = messages(&report);
    assert_eq!(have[0], (Severity::Error, 24, "[R-1] Ein Name darf nicht leer sein."));
    let (severity, kind, text) = *have.last().unwrap();
    assert_eq!((severity, kind), (Severity::Exception, 27));
    assert!(text.starts_with("Die Prüfung brach ab: FORG0001: ") && text.contains("Regel R-4"), "{text}");
    assert!(!report.valid());
    assert_eq!(report.decision(), Decision::Review, "Abbruch trotz vorherigem Fehler");
}

#[test]
fn unklare_pruefung_ist_kein_beleg_fuer_einen_verstoss() {
    let validator = Validator::new(rule_file);
    for (name, expected) in [
        ("gruppen", Decision::Accept),
        ("ubl", Decision::Reject),
        ("meldungen", Decision::Reject),
        ("profil", Decision::Review),
        ("wurzel", Decision::Review),
        ("zugferd1", Decision::Review),
        ("kaputt", Decision::Review),
    ] {
        let xml = std::fs::read(format!("tests/mustang/{name}.xml")).unwrap();
        assert_eq!(validator.check(name, &xml).unwrap().decision(), expected, "{name}");
    }
    let xml = invoice("Invoice", &format!("{XRECHNUNG}_3.0#other"), "");
    let report = validator.check("version.xml", &xml).unwrap();
    assert!(!report.valid());
    assert_eq!(report.decision(), Decision::Review);
}

/// Das Element für Meldungen steht im Teil zur Rechnung und noch einmal am Ende, ohne Meldung gar nicht.
#[test]
fn bericht_ohne_meldungen() {
    let elements = |content: &str| {
        let (report, _) = check(&invoice("Invoice", "urn:cen.eu:en16931:2017", content));
        report.xml().matches("<messages>").count()
    };
    assert_eq!(elements("<Name>Holz</Name>"), 0);
    assert_eq!(elements("<Name> </Name>"), 2);
}

#[test]
fn meldung_zu_fehlerhaftem_xml() {
    for (xml, want) in [
        (
            std::fs::read("tests/mustang/kaputt.xml").unwrap(),
            "Zeile 4, Spalte 1: XML document structures must start and end within the same entity.",
        ),
        (
            b"<?xml version='1.0'?>\n<Invoice a='1' a='2'/>".to_vec(),
            "Zeile 2, Spalte 23: Attribute \"a\" was already specified for element \"Invoice\".",
        ),
        (b"Das ist weder das eine noch das andere.".to_vec(), "Zeile 1, Spalte 1: Content is not allowed in prolog."),
    ] {
        let report = check(&xml).0;
        let text = format!("Die Datei ist kein PDF und auch kein fehlerfreies XML. {want}");
        assert_eq!(messages(&report), [(Severity::Exception, 8, text.as_str())]);
        assert!(!report.valid());
    }
}

#[test]
fn meldung_nennt_regel_und_stelle() {
    let (report, _) = check(&invoice("Invoice", "urn:cen.eu:en16931:2017", "<Name>Holz\n   und\tLeim </Name>"));
    let part = report.xml.as_ref().unwrap();
    let [Message { severity: Severity::Warning, kind: 24, text, rule: Some(rule) }] = part.messages.as_slice() else {
        panic!("{:?}", part.messages);
    };
    assert_eq!(text, "[R-2] Der Name <Holz und Leim > ist lang.");
    assert_eq!((rule.id.as_deref(), rule.test.as_str()), (Some("R-2"), "string-length(.) < 10"));
    assert_eq!(rule.file, "xslt/en16931schematron/EN16931-UBL-validation.xslt");
    assert!(rule.location.ends_with("/*:Name[namespace-uri()='urn:beispiel:rechnung'][1]"), "{}", rule.location);
    assert!(report.valid(), "Warnungen ändern nichts am Ergebnis");
}

#[test]
fn nachrechnen_nur_mit_lesbaren_zahlen() {
    let xml = std::fs::read_to_string("tests/mustang/meldungen.xml").unwrap();
    let warned = |xml: &str| messages(&check(xml.as_bytes()).0).iter().any(|m| (m.0, m.1) == (Severity::Warning, 10));
    assert!(warned(&xml));
    assert!(!warned(&xml.replace("35.70", "35.72")));
    assert!(!warned(&xml.replace("10.005", "viel")));
}

/// Die Beträge hinter dem Gleichheitszeichen ergeben den davor. Gruppen und reine Angaben zählen nicht mit.
#[test]
fn nachrechnen_mit_unterpositionen() {
    let xml = std::fs::read_to_string("tests/mustang/gruppen.xml").unwrap();
    let texts = |xml: &str| -> Vec<String> {
        let (report, _) = check(xml.as_bytes());
        messages(&report).iter().filter(|m| m.1 == 10).map(|m| m.2.to_string()).collect()
    };
    let group = "Sub invoice line hierarchy mismatch: GROUP line 1 has total 99.00 but sum of child lines is 96.50";
    assert_eq!(texts(&xml), [group]);
    let xml = xml.replace(">99.00<", ">96.50<");
    assert_eq!(texts(&xml), [""; 0]);
    let sum = "Arithmetical issue:Payable total in XML is 101.00, but calculated total is 100.00 with tax basis 100.00 \
               and with positions 96.50 = 96.50";
    assert_eq!(texts(&xml.replace(">100.00</DuePayableAmount>", ">101.00</DuePayableAmount>")), [sum]);
}

/// Mustang entfernt Kommentare, bevor es die Regeln anwendet. `text()` findet deshalb einen Text, nicht zwei.
#[test]
fn kommentare_teilen_keinen_wert() {
    let validator = Validator::new(|name| {
        let file = String::from_utf8(rule_file(name)?).unwrap();
        Ok(file.replace("matches(.,", "matches(text(),").into_bytes())
    });
    let kinds = |name: &str| -> Vec<Severity> {
        let xml = invoice("Invoice", "urn:cen.eu:en16931:2017", &format!("<Name>{name}</Name>"));
        messages(&validator.check("rechnung.xml", &xml).unwrap()).iter().map(|m| m.0).collect()
    };
    assert_eq!(kinds("Ho<!-- -->lz"), []);
    assert_eq!(kinds("<!-- --><!-- -->-Ho<!-- --><!-- -->lz<!-- -->"), [Severity::Notice]);
    // Eine Verarbeitungsanweisung trennt den Text dagegen auch dort; die Regel bricht ab.
    assert_eq!(kinds("Ho<?x?>lz"), [Severity::Exception]);
}

#[test]
fn ohne_verlaesslichen_befund_kein_ergebnis() {
    let failed = |validator: &Validator, xml: &[u8]| validator.check("rechnung.xml", xml).unwrap_err().to_string();
    let validator = Validator::new(rule_file);
    let order = b"<SCRDMCCBDACIOMessageStructure xmlns='urn:beispiel:rechnung'/>";
    assert_eq!(failed(&validator, order), "Bestellungen (Order-X) werden nicht unterstützt.");
    let encoding = b"<?xml version='1.0' encoding='EBCDIC-CP-DE'?><Invoice xmlns='urn:beispiel:rechnung'/>";
    assert!(failed(&validator, encoding).contains("EBCDIC-CP-DE"));

    // Mustang läse hier „…xrech“ und „…xrechnung_3.0“ und wählte danach die Regeln.
    for (root, profile) in [(CII, "xrech<![CDATA[nung]]>_3.0"), ("Invoice", "xrechnung_3.0<![CDATA[#other]]>")] {
        let split = invoice(root, &format!("urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:{profile}"), "");
        assert_eq!(failed(&validator, &split), "CDATA oder ein Kommentar teilt die Kennung des Profils (BT-24).");
        let whole = format!("<![CDATA[{XRECHNUNG}_3.0]]>");
        assert!(validator.check("ganz.xml", &invoice(root, &whole, "")).unwrap().valid());
    }

    let xml = invoice("Invoice", "urn:cen.eu:en16931:2017", "");
    let missing =
        Validator::new(|name| if name.ends_with(".xslt") { Err(io::Error::other("fehlt")) } else { rule_file(name) });
    assert_eq!(failed(&missing, &xml), "xslt/en16931schematron/EN16931-UBL-validation.xslt: fehlt");
    // Damit rechnet nur die Nachrechnung, keine Regel.
    let invoice = std::fs::read_to_string("tests/mustang/meldungen.xml").unwrap();
    let long = invoice.replace("10.005", &"1".repeat(1001));
    assert_eq!(failed(&validator, long.as_bytes()), "Eine Zahl hat mehr als 1000 Ziffern.");
    let unknown = Validator::new(|name| {
        Ok(String::from_utf8(rule_file(name)?).unwrap().replace("normalize-space(.)", "unbekannt(.)").into_bytes())
    });
    assert!(failed(&unknown, &xml).contains("unbekannt"), "{}", failed(&unknown, &xml));
}
