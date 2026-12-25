//! Liest aus einem Prüfbericht alles, was über die Rechnung etwas aussagt: Szenario oder Profil,
//! Prüfschritte, jede Meldung mit Stelle und Wortlaut, Bewertung. Versteht das Format des
//! KoSIT-Validators und das von Mustang.

use pruefkern::xml::{Document, NodeId, XmlError, collapse};
use regex::Regex;

/// Jede Aussage des Berichts als eigene Zeile, in der Reihenfolge des Berichts.
pub fn statements(report: &[u8]) -> Result<Vec<String>, XmlError> {
    extract(report, false)
}

/// Beim Mutationstest zählen auch bekannte Regelabbrüche vor dem Aussortieren.
pub fn extract(report: &[u8], keep_aborts: bool) -> Result<Vec<String>, XmlError> {
    let doc = Document::parse(report)?;
    let mut out = Vec::new();
    collect(&doc, doc.root_element(), &mut out, keep_aborts);
    Ok(out)
}

fn collect(doc: &Document, id: NodeId, out: &mut Vec<String>, keep_aborts: bool) {
    let aborted = |m: NodeId| !keep_aborts && doc.attr(m, "code") == Some("PROCESSING_ERROR");
    let mut line = doc.local_name(id).to_string();
    match &*line {
        // Wer wann geprüft hat, unterscheidet sich zwangsläufig, ebenso die Darstellung in HTML.
        "engine" | "timestamp" | "documentReference" | "explanation" | "validator" | "duration" => return,
        "validation" => {}
        // Mustang zählt nur die Regeln der letzten Regeldatei, der Prüfkern die aus allen.
        "fired" => return,
        // Hier nennt Mustang das Programm, das die Datei erzeugt hat. Der Prüfkern ermittelt es nicht.
        "signature" => return,
        // Bei einem PDF meint Mustang damit nur die Rechnung darin, der Prüfkern alles.
        "summary" if doc.parent(id).is_some_and(|p| doc.child_elements(p).any(|c| doc.local_name(c) == "pdf")) => {
            return;
        }
        "pdf" => {
            let text = doc.children(id).find(|&c| !doc.is_element(c)).map_or("", |c| doc.value(c));
            out.extend(pdf_statements(text));
            return doc.child_elements(id).for_each(|c| collect(doc, c, out, keep_aborts));
        }
        // Stürzt eine Prüfung ab, nennt Mustang die Java-Ausnahme, der Prüfkern Regel und Grund.
        "exception" => return out.push(format!("{line} type={}", doc.attr(id, "type").unwrap_or(""))),
        // Zu fehlerhaftem XML nennt der KoSIT-Validator den Dateipfad, der Prüfkern die Stelle.
        "message" if doc.attr(id, "id") == Some("val-xml.1") => return out.push(line),
        // Bricht eine Regel ab, steht beim KoSIT-Validator der Schritt ohne Meldung als gültig da.
        "message" if aborted(id) => return,
        "validationStepResult" if doc.child_elements(id).any(aborted) => {
            line = format!("{line} id={} valid=true", doc.attr(id, "id").unwrap_or(""));
        }
        _ => {
            let attributes = doc.attributes(id).map(|a| format!(" {}={}", doc.raw_name(a), doc.value(a)));
            let mut attributes: Vec<String> = attributes.collect();
            attributes.sort_unstable();
            line.extend(attributes);
        }
    }
    let children: Vec<NodeId> = doc.child_elements(id).collect();
    if children.is_empty() {
        // Beschreibungen und Meldungen schreiben die Java-Werkzeuge mit anderem Leerraum.
        let text = doc.string_value(id);
        let parent = doc.parent(id).map_or("", |p| doc.local_name(p));
        let text = if line == "p" || parent == "messages" { collapse(&text) } else { text };
        if !text.is_empty() {
            line = format!("{line} {text}");
        }
    }
    out.push(line);
    for c in children {
        collect(doc, c, out, keep_aborts);
    }
}

/// Ergebnis zu PDF/A: die Stufe und jeder Verstoß als eigene Zeile. Bei veraPDF ergeben sich die Reihenfolge
/// der Verstöße und die Nummer eines Objekts in manchen Listen aus einer Streutabelle; beides zählt hier nicht.
fn pdf_statements(text: &str) -> Vec<String> {
    let numbers = Regex::new(r"\b(indirectObjects|values|EmbeddedFiles)\[\d+\]").unwrap();
    let text = numbers.replace_all(text.trim(), "$1");
    let result =
        r"(?s)^ValidationResult \[(flavour=(\w+), totalAssertions=\d+), assertions=\[(.*)\], (isCompliant=\w+)\]$";
    let Some(result) = Regex::new(result).unwrap().captures(&text) else { return vec![format!("pdf {text}")] };
    if !result[2].starts_with('3') {
        // Andere Stufen als PDF/A-3 sind nie richtig; der Prüfkern nennt dazu keine Verstöße.
        return vec![format!("pdf flavour={}", &result[2])];
    }
    let failures = result[3].split("TestAssertion ").skip(1).map(|failure| failure.trim_end_matches([',', ' ']));
    let mut lines = vec![format!("pdf {}, {}", &result[1], &result[4])];
    lines.extend(failures.map(|failure| format!("assertion {}", collapse(failure))));
    lines[1..].sort_unstable();
    lines
}
