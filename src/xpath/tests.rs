//! Vergleicht die Auswertung mit Saxon: `abgleich/ausdruecke.tsv` enthält zu jedem Ausdruck das
//! Ergebnis, das Saxon liefert.

use super::Query;
use super::value::Item;
use crate::xml::{Document, Kind};

const DOCUMENT: &str = include_str!("../../abgleich/ausdruecke.xml");
const EXPECTED: &str = include_str!("../../abgleich/ausdruecke.tsv");

fn evaluate(doc: &Document, text: &str) -> String {
    let namespaces = [("p", "urn:p"), ("q", "urn:q"), ("xs", super::parse::XS_NS)]
        .map(|(prefix, uri)| (prefix.to_string(), uri.to_string()));
    let query = match Query::new(text, &namespaces) {
        Ok(query) => query,
        Err(e) => return format!("NICHT ÜBERSETZT {e}"),
    };
    match query.eval(doc) {
        Err(e) => format!("FEHLER {}", e.code),
        Ok(value) if value.is_empty() => "()".into(),
        Ok(value) => value.iter().map(|item| show(doc, &item)).collect::<Vec<_>>().join(" | "),
    }
}

fn show(doc: &Document, item: &Item<'_>) -> String {
    let (kind, text) = match item {
        Item::Node(node) => {
            let kind = match doc.kind(node.id) {
                Kind::Root => "document",
                Kind::Element => "element",
                Kind::Attribute => "attribute",
                Kind::Text => "text",
                Kind::Comment => "comment",
                Kind::Pi => "processing_instruction",
            };
            (format!("{kind}({})", doc.raw_name(node.id)), doc.string_value(node.id).into_owned())
        }
        atom => (atom.type_name().trim_start_matches("xs:").to_string(), atom.clone().into_text().into_owned()),
    };
    format!("{kind} {}", text.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t"))
}

#[test]
fn rechnet_wie_saxon() {
    let doc = Document::parse_indexed(DOCUMENT.as_bytes()).unwrap();
    let mut wrong = Vec::new();
    for line in EXPECTED.lines() {
        let (text, want) = line.rsplit_once('\t').unwrap();
        let have = evaluate(&doc, text);
        // Was Saxon ablehnt, darf hier schon an der Übersetzung scheitern.
        let same = have == want || want.starts_with("FEHLER") && have.starts_with("NICHT ÜBERSETZT");
        if !same {
            wrong.push(format!("{text}\n    Saxon: {want}\n    hier:  {have}"));
        }
    }
    assert!(wrong.is_empty(), "{} Abweichungen:\n{}", wrong.len(), wrong.join("\n"));
}

/// Ob es einen Treffer gibt, steht wie bei Saxon mit dem ersten fest; ein Fehler dahinter zählt nicht mehr.
#[test]
fn sucht_nur_bis_zum_ersten_treffer() {
    let doc = Document::parse_indexed(DOCUMENT.as_bytes()).unwrap();
    for (text, want) in [
        ("exists(//p:zeile/*[xs:decimal(.) > 10])", "boolean true"),
        ("exists(//p:zeile/*[xs:decimal(.) > 100])", "FEHLER FORG0001"),
        ("empty(//p:zeile[*[xs:decimal(.) > 1]]/@nr)", "boolean false"),
        ("not(//p:zeile/p:menge/../*[xs:decimal(.) > 1])", "boolean false"),
        ("exists(//p:preis/preceding-sibling::*[xs:decimal(.) = 2])", "boolean true"),
        ("exists(//p:zeile[2]/preceding-sibling::*[xs:decimal(.) > 0])", "FEHLER FORG0001"),
        ("exists(//p:menge/ancestor::*[xs:decimal(@nr) > 0])", "boolean true"),
        ("if (/*/*/*[xs:decimal(.) > 1]) then 1 else 2", "integer 1"),
        ("count(//p:zeile/*[xs:decimal(.) > 1]) > 0", "FEHLER FORG0001"),
    ] {
        assert_eq!(evaluate(&doc, text), want, "{text}");
    }
}

/// Manche Regeln wachsen mit dem Quadrat der Rechnung. Reicht die Kraft nicht, gibt es kein Ergebnis, auch wenn
/// der Ausdruck andere Fehler übergeht.
#[test]
fn zu_viel_aufwand_ist_kein_ergebnis() {
    let lines: String = (0..1500).map(|i| format!("<z n='{i}'>{i}</z>")).collect();
    let text = "wort ".repeat(4000);
    let doc = Document::parse_indexed(format!("<r>{lines}<t>{text}</t></r>").as_bytes()).unwrap();
    for text in [
        "every $z in //z satisfies //z[@n = $z]",
        "every $z in //z satisfies count(//z) > 1",
        "every $z in //z satisfies not(/r/t = $z)",
        "count(//z[count(preceding::node()) > 5000]) = 0",
        "//z = //z/@n/concat('x', .)",
        "count(distinct-values((//z, //z/concat('x', .)))) = 3000",
        "string-length(string-join(for $z in //z return string(/r/t), '')) > 0",
        "count(tokenize(/r/t, ' ')) = 4000",
        "count(1 to 1000000000000) > 0",
        "count(string-to-codepoints(/r/t)) = 20000",
        "translate(/r/t, /r/t, '') = ''",
        "count(//z[matches(/r/t, 'x')]) = 0",
        "count(//z[count(//z) > 1500]) = 0 or true()",
        "(1 to 1000000000000) castable as xs:integer",
    ] {
        assert_eq!(evaluate(&doc, text), "FEHLER kein Ergebnis", "{text}");
    }
    for (text, want) in [
        ("count(//z[not(. = @n)])", "integer 0"),
        ("exists(//z[. = '1499'])", "boolean true"),
        ("sum(//z/xs:integer(@n))", "integer 1124250"),
        ("string-length(normalize-space(/r/t))", "integer 19999"),
    ] {
        assert_eq!(evaluate(&doc, text), want, "{text}");
    }
}

#[test]
fn mit_sehr_langen_zahlen_rechnet_er_nicht() {
    let doc = Document::parse_indexed(format!("<r><n>1{}</n></r>", "0".repeat(1000)).as_bytes()).unwrap();
    for text in ["xs:decimal(/r/n) > 1", "/r/n castable as xs:integer", "xs:integer(/r/n) = 1 or true()"] {
        assert_eq!(evaluate(&doc, text), "FEHLER kein Ergebnis", "{text}");
    }
    assert_eq!(evaluate(&doc, "/r/n > 1 and string-length(/r/n) = 1001"), "boolean true");
}
