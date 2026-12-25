//! Prüft den Schema-Prüfer mit einem eigenen Schema, das jede unterstützte Eigenschaft enthält.
//! Die Sollwerte (`schema/probe.txt`) stammen von Xerces, siehe `abgleich/README.md`.

use pruefkern::LoadError;
use pruefkern::xml::Document;
use pruefkern::xsd::Schema;
use std::io;

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n")
}

/// Meldungen mit Zeile und Spalte.
fn messages(schema: &Schema, xml: &str) -> Vec<String> {
    let doc = Document::parse(xml.as_bytes()).unwrap();
    let findings = schema.validate(&doc).unwrap();
    findings.iter().map(|f| format!("{}:{} {}", f.line, f.column, escape(&f.message))).collect()
}

#[test]
fn meldungen_wie_xerces() {
    let schema = Schema::load("probe.xsd", &|name| std::fs::read(format!("tests/schema/{name}"))).unwrap();
    let have = messages(&schema, include_str!("schema/probe.xml"));
    let want: Vec<&str> = include_str!("schema/probe.txt").lines().collect();
    for (have, want) in have.iter().zip(&want) {
        assert_eq!(have, want);
    }
    assert_eq!(have.len(), want.len());
}

/// Lädt ein Schema mit diesem Inhalt; daneben gibt es nur `andere.xsd`.
fn load(content: &str) -> Result<Schema, LoadError> {
    let schema = format!(
        "<xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" xmlns=\"urn:a\" targetNamespace=\"urn:a\" \
         elementFormDefault=\"qualified\">\n{content}\n</xs:schema>"
    );
    Schema::load("ordner/a.xsd", &|name| match name {
        "ordner/a.xsd" => Ok(schema.clone().into_bytes()),
        "andere.xsd" => Ok(include_bytes!("schema/zweites.xsd").to_vec()),
        "leer.xsd" => Ok(b"<leer/>".to_vec()),
        _ => Err(io::Error::from(io::ErrorKind::NotFound)),
    })
}

/// Was der Lader nicht kennt, darf er nicht übergehen: Sonst fiele eine Vorgabe unbemerkt aus.
#[test]
fn unbekanntes_ist_ein_fehler() {
    let ty = |inner: &str| format!("<xs:element name=\"e\"><xs:complexType>{inner}</xs:complexType></xs:element>");
    let simple =
        |inner: &str| format!("<xs:simpleType name=\"T\"><xs:restriction {inner}</xs:restriction></xs:simpleType>");
    let cases = [
        ("<xs:group name=\"g\"/>".into(), "ordner/a.xsd, Zeile 2: xs:group"),
        ("<xs:element name=\"e\" type=\"xs:duration\"/>".into(), "Datentyp xs:duration"),
        ("<xs:element name=\"e\" type=\"xs:erfunden\"/>".into(), "Datentyp xs:erfunden"),
        ("<xs:element name=\"e\" type=\"Fehlt\"/>".into(), "Typ \"Fehlt\" fehlt"),
        ("<xs:element name=\"e\" type=\"x:T\"/>".into(), "Präfix"),
        ("<xs:element name=\"e\" substitutionGroup=\"f\"/>".into(), "substitutionGroup=\"f\""),
        ("<xs:element name=\"e\" nillable=\"true\"/>".into(), "nillable"),
        ("<xs:element name=\"e\" fixed=\"1\"/>".into(), "fixed"),
        ("<xs:element name=\"e\" abstract=\"ja\"/>".into(), "kein Wahrheitswert"),
        ("<xs:element name=\"e\"/><xs:element name=\"e\"/>".into(), "\"urn:a\":e ist doppelt erklärt"),
        ("<xs:element name=\"e\"><xs:key name=\"k\"/></xs:element>".into(), "xs:key"),
        ("<xs:element/>".into(), "Name fehlt"),
        ("<fremd/>".into(), "fremdes Element"),
        ("<xs:import namespace=\"urn:b\" schemaLocation=\"../andere.xsd\"/>".into(), "anderen Namensraum"),
        ("<xs:import namespace=\"urn:b\" schemaLocation=\"../leer.xsd\"/>".into(), "leer.xsd ist kein XML-Schema"),
        ("<xs:include schemaLocation=\"fehlt.xsd\"/>".into(), "ordner/fehlt.xsd: "),
        ("<xs:include schemaLocation=\"../../a.xsd\"/>".into(), "außerhalb des Ordners"),
        ("<xs:include schemaLocation=\"http://example.org/a.xsd\"/>".into(), "nur über relative Pfade"),
        (ty("<xs:all><xs:element name=\"a\"/></xs:all>"), "xs:all"),
        (ty("<xs:attributeGroup ref=\"g\"/>"), "xs:attributeGroup"),
        (ty("<xs:sequence><xs:group ref=\"g\"/></xs:sequence>"), "xs:group"),
        (ty("<xs:sequence><xs:element ref=\"f\"/></xs:sequence>"), "Element \"f\" fehlt"),
        (ty("<xs:sequence maxOccurs=\"viele\"/>"), "maxOccurs=\"viele\""),
        (ty("<xs:sequence minOccurs=\"2\"/>"), "minOccurs ist größer"),
        (ty("<xs:sequence><xs:any namespace=\"##alle\"/></xs:sequence>"), "##alle"),
        (ty("<xs:sequence><xs:any processContents=\"nie\"/></xs:sequence>"), "processContents=\"nie\""),
        (ty("<xs:attribute name=\"a\" use=\"immer\"/>"), "use=\"immer\""),
        (ty("<xs:attribute name=\"a\" type=\"xs:int\" fixed=\"1\"/>"), "fixed"),
        (ty("<xs:attribute ref=\"a\"/>"), "Attribut \"a\" fehlt"),
        (
            ty("<xs:choice maxOccurs=\"9999\"><xs:element name=\"a\"/><xs:element name=\"b\"/></xs:choice>"),
            "zu große Anzahl",
        ),
        (
            ty("<xs:sequence><xs:element name=\"a\" maxOccurs=\"2\"/><xs:sequence maxOccurs=\"2\"><xs:any/><xs:any/>\
                </xs:sequence></xs:sequence>"),
            "begrenzte Wiederholung",
        ),
        (
            "<xs:complexType name=\"A\"><xs:complexContent><xs:extension base=\"A\"/></xs:complexContent></xs:complexType>"
                .into(),
            "von sich selbst abgeleitet",
        ),
        (simple("base=\"xs:string\"><xs:totalDigits value=\"1\"/>"), "xs:totalDigits"),
        (simple("base=\"xs:date\"><xs:minInclusive value=\"2026-01-01\"/>"), "xs:minInclusive"),
        (simple("base=\"xs:decimal\"><xs:enumeration value=\"1\"/>"), "xs:enumeration"),
        (simple("base=\"xs:string\"><xs:pattern value=\"\\p{IsErfunden}\"/>"), "Zeile 2"),
        (simple("base=\"xs:string\"><xs:length value=\"-1\"/>"), "\"-1\" ist keine Anzahl"),
        (simple("base=\"xs:string\"><xs:length/>"), "value fehlt"),
        (simple(">"), "Basistyp fehlt"),
        ("<xs:annotation>&nbsp;</xs:annotation>".into(), "nbsp"),
    ];
    for (content, message) in cases {
        let content: String = content;
        match load(&content) {
            Ok(_) => panic!("nicht erkannt: {content}"),
            Err(e) => assert!(e.0.contains(message), "{content}: {e}"),
        }
    }
}

#[test]
fn unbekannter_datentyp_in_der_rechnung() {
    let schema = load("<xs:element name=\"e\"/>").unwrap();
    let xml = "<e xmlns=\"urn:a\" xmlns:x=\"http://www.w3.org/2001/XMLSchema\" \
               xmlns:i=\"http://www.w3.org/2001/XMLSchema-instance\" i:type=\"x:duration\">P1D</e>";
    let error = schema.validate(&Document::parse(xml.as_bytes()).unwrap()).unwrap_err();
    assert_eq!(error.0, "Datentyp xs:duration in xsi:type wird nicht unterstützt");
}

#[test]
fn fundstelle_und_kennung() {
    let schema = load("<xs:element name=\"e\" type=\"xs:int\"/>").unwrap();
    // Die Spalte zählt wie Java: ein Zeichen außerhalb der Grundebene belegt zwei.
    let doc = Document::parse("<!--ä-->\r\n<!--𝟓--><e xmlns=\"urn:a\">\r\n x</e>".as_bytes()).unwrap();
    let findings = schema.validate(&doc).unwrap();
    assert_eq!((findings[0].line, findings[0].column, findings[0].code()), (3, 7, "cvc-datatype-valid.1.2.1"));
    assert_eq!(findings[0].node, doc.root_element());
    let doc = Document::parse("<!--𝟓--><e xmlns=\"urn:a\" n=\"\">1</e>".as_bytes()).unwrap();
    let findings = schema.validate(&doc).unwrap();
    assert_eq!((findings[0].line, findings[0].column, findings[0].code()), (1, 32, "cvc-type.3.1.1"));
}

/// Nach sehr vielen Verstößen endet die Prüfung; die letzte Meldung sagt es.
#[test]
fn begrenzt_die_meldungen() {
    let schema = load("<xs:element name=\"e\"/>").unwrap();
    let xml = |count: usize| {
        let items = "<e xmlns:x=\"http://www.w3.org/2001/XMLSchema\" i:type=\"x:int\">?</e>".repeat(count);
        format!("<e xmlns=\"urn:a\" xmlns:i=\"http://www.w3.org/2001/XMLSchema-instance\">{items}</e>")
    };
    // Je Element zwei: zum Wert und zum Element.
    assert_eq!(messages(&schema, &xml(4_999)).len(), 9_998);
    let found = messages(&schema, &xml(6_000));
    assert_eq!(found.len(), 10_001);
    assert!(found[9_999].contains(" cvc-type.3.1.3: ") && found[10_000].contains(" Nach so vielen Meldungen endet "));
}

#[test]
fn doctype_nur_in_regeldateien() {
    let xml = "<!DOCTYPE e [<!ENTITY x \"y\">]><e/>";
    assert!(Document::parse(xml.as_bytes()).is_err());
    assert_eq!(Document::parse_rule_file(xml.as_bytes()).unwrap().raw_name(1), "e");
}
