//! Führt zwei kleine Regeldateien aus, je eine pro Übersetzer. Die Sollwerte (`*.tsv`) stammen
//! von Saxon, siehe `abgleich/README.md`.

use pruefkern::LoadError;
use pruefkern::schematron::{Finding, RuleSet};
use pruefkern::xml::Document;

const INVOICE: &str = include_str!("regeln/rechnung.xml");
const SKELETON: &str = include_str!("regeln/skeleton.xsl");
const SCHXSLT: &str = include_str!("regeln/schxslt.xsl");

fn load(rules: &str) -> Result<RuleSet, LoadError> {
    RuleSet::load(rules.as_bytes(), &|name| std::fs::read(format!("tests/regeln/{name}")))
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n")
}

fn show(finding: &Finding) -> String {
    let field = |value: &Option<String>| escape(value.as_deref().unwrap_or(""));
    format!(
        "{}{}|{}|{}|{}",
        if finding.report { "REPORT " } else { "" },
        field(&finding.id),
        field(&finding.flag),
        escape(&finding.location),
        escape(&finding.text)
    )
}

fn assert_like_saxon(rules: &str, expected: &str) {
    let doc = Document::parse_indexed(INVOICE.as_bytes()).unwrap();
    let outcome = load(rules).unwrap().run(&doc, true).unwrap();
    let mut have = vec!["rechnung.xml".to_string(), format!("regeln={}", outcome.fired)];
    have.extend(outcome.findings.iter().map(show));
    assert_eq!(have, expected.trim_end_matches(['\r', '\n']).split('\t').collect::<Vec<_>>());
}

#[test]
fn skeleton_wie_saxon() {
    assert_like_saxon(SKELETON, include_str!("regeln/skeleton.tsv"));
}

#[test]
fn schxslt_wie_saxon() {
    assert_like_saxon(SCHXSLT, include_str!("regeln/schxslt.tsv"));
}

#[test]
fn hinweise_nur_auf_wunsch() {
    let doc = Document::parse_indexed(INVOICE.as_bytes()).unwrap();
    let outcome = load(SCHXSLT).unwrap().run(&doc, false).unwrap();
    assert!(outcome.findings.iter().all(|f| !f.report));
    let first = &outcome.findings[0];
    assert_eq!(
        (first.id.as_deref(), first.flag.as_deref(), first.role.as_deref()),
        (Some("N-1"), Some("warning"), None)
    );
    assert_eq!(first.test, "matches(., $nummern)");
    assert_eq!(doc.start(first.node).0, 4, "Zeile des Elements");
}

/// Fundstellen des ersten und des letzten Verstoßes, wenn die Datei eine andere Vorlage nutzt.
fn locations(mode: &str) -> [String; 2] {
    let default = r#"<xsl:apply-templates select="." mode="schematron-get-full-path"/>"#;
    assert_eq!(SKELETON.matches(default).count(), 1);
    let rules = SKELETON.replace(default, &format!(r#"<xsl:apply-templates select="." mode="{mode}"/>"#));
    let doc = Document::parse_indexed(INVOICE.as_bytes()).unwrap();
    let findings = load(&rules).unwrap().run(&doc, false).unwrap().findings;
    [findings[0].location.clone(), findings[findings.len() - 1].location.clone()]
}

#[test]
fn schreibweisen_der_fundstelle() {
    assert_eq!(locations("schematron-get-full-path-2"), ["/r:rechnung/r:zeile[2]", "/r:rechnung/ohne/innen[2]"]);
    assert_eq!(locations("schematron-get-full-path-3"), ["/r:rechnung/r:zeile[2]", "/r:rechnung/ohne[1]/innen[2]"]);
}

/// Von sehr vielen Verstößen steht nur ein Teil da; am Ende sagt zu jeder Regel ein Eintrag, wie viele fehlen.
#[test]
fn begrenzt_die_meldungen() {
    let invoice = INVOICE.replace("<k:land>XX</k:land>", &"<k:land>XXX</k:land>".repeat(10_000));
    let outcome = load(SCHXSLT).unwrap().run(&Document::parse_indexed(invoice.as_bytes()).unwrap(), true).unwrap();
    let missing = |rule: &str, count| {
        format!("{rule}|/|Weitere Meldungen zu dieser Regel sind nicht aufgeführt (Anzahl: {count}).")
    };
    assert_eq!(outcome.failed, 10_014);
    assert_eq!(
        outcome.findings[10_000..].iter().map(show).collect::<Vec<_>>(),
        [missing("N-2|", 10), missing("E-1|fatal", 2), missing("S-1|fatal", 1), missing("REPORT S-2|", 1)]
    );
}

/// Was der Lader nicht kennt, darf er nicht übergehen: Sonst fiele eine Regel unbemerkt aus.
#[test]
fn unbekanntes_ist_ein_fehler() {
    let cases = [
        (SKELETON, "u:passt($soll, k:betrag)\"/>", "u:fehlt($soll, k:betrag)\"/>", "unbekannte Funktion u:fehlt()"),
        (SKELETON, "test=\". = $laender\"/>", "test=\". = $lander\"/>", "$lander"),
        (SKELETON, "test=\"k:preis &lt; 5\">\n      <svrl", "test=\"k:preis &lt; \">\n      <svrl", "unerwartet"),
        (
            SKELETON,
            "<xsl:when test=\". = $laender\"/>",
            "<xsl:when test=\". = $laender\"><k:x/></xsl:when>",
            "Bedingung",
        ),
        (
            SKELETON,
            "<xsl:apply-templates select=\"@*|*\" mode=\"M1\"/>\n  </xsl:template>\n  <xsl:template match=\"r:zeile\"",
            "</xsl:template>\n  <xsl:template match=\"r:zeile\"",
            "Durchlauf fehlt",
        ),
        (SKELETON, "<xsl:value-of select=\"1+ $preceding\"/>", "<xsl:value-of select=\"$preceding\"/>", "Fundstelle"),
        (SKELETON, "<xsl:output method=\"xml\"/>", "<xsl:key name=\"k\" match=\"x\" use=\"y\"/>", "xsl:key"),
        (
            SKELETON,
            "document('codes.xml')//liste[@name = 'land']",
            "document('fehlt.xml')//liste[@name = 'land']",
            "fehlt.xml",
        ),
        (SKELETON, "name=\"u:passt\" as=\"xs:boolean\"", "name=\"u:passt\"", "ohne Typangabe"),
        (SCHXSLT, "matches(., $nummern))\">", "matches(., '(?=x)'))\">", "wird nicht unterstützt"),
        (SCHXSLT, "<schxslt:pattern id=\"d1e2\"/>", "", "unbekanntes Muster d1e2"),
        (SCHXSLT, "flag=\"warning\" id=\"N-1\"", "flag=\"{$x}\" id=\"N-1\"", "flag"),
        (SCHXSLT, "flag=\"warning\" id=\"N-1\"", "stufe=\"warning\" id=\"N-1\"", "stufe"),
        ("<a/>", "<a/>", "<a/>", "keine kompilierte Schematron-Datei"),
        ("<a>", "<a>", "<a>", "must start and end within the same entity"),
    ];
    for (rules, from, to, message) in cases {
        assert_eq!(rules.matches(from).count(), 1, "Vorlage passt nicht mehr: {from}");
        match load(&rules.replace(from, to)) {
            Ok(_) => panic!("nicht erkannt: {to}"),
            Err(e) => assert!(e.0.contains(message), "{to}: {e}"),
        }
    }
}

#[test]
fn fehler_nennt_regel_und_stelle() {
    let invoice = INVOICE.replace("<k:preis>1.11</k:preis>", "<k:preis>1,11</k:preis>");
    let doc = Document::parse_indexed(invoice.as_bytes()).unwrap();
    let error = load(SKELETON).unwrap().run(&doc, false).unwrap_err();
    assert_eq!(error.code, "FORG0001");
    assert!(error.message.contains("\"1,11\"") && error.message.contains("Regel Z-1"), "{error}");
}
