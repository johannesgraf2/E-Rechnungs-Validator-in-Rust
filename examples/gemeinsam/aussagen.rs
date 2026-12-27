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
        // Hier nennt Mustang das Programm, das die Datei erzeugt hat. Der Prüfkern ermittelt es nicht.
        "signature" => return,
        // Bei einem PDF meint Mustang damit nur die Rechnung darin, der Prüfkern alles.
        "summary" if doc.parent(id).is_some_and(|p| doc.child_elements(p).any(|c| doc.local_name(c) == "pdf")) => {
            return;
        }
        "pdf" => {
            for c in doc.child_elements(id) {
                if doc.local_name(c) == "report" {
                    out.extend(format_statements(doc, c));
                } else {
                    collect(doc, c, out, keep_aborts);
                }
            }
            return;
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

/// Ergebnis zu PDF/A im Bericht von veraPDF: das Prüfprofil mit den Summen und jeder Verstoß als eigene Zeile.
/// Ihre Reihenfolge und die Nummer eines Objekts in manchen Listen ergeben sich dort aus einer Streutabelle;
/// beides zählt hier nicht.
fn format_statements(doc: &Document, report: NodeId) -> Vec<String> {
    let inside = |id: NodeId, name: &'static str| {
        (id + 1..doc.end(id)).filter(move |&n| doc.is_element(n) && doc.local_name(n) == name)
    };
    let text = |id: NodeId, name| inside(id, name).next().map_or("".into(), |n| doc.string_value(n));
    let Some(result) = inside(report, "validationReport").next() else { return vec!["pdf".into()] };
    let named = |id: NodeId, names: &[&str]| -> String {
        names.iter().map(|name| format!(" {name}={}", doc.attr(id, name).unwrap_or(""))).collect()
    };
    let profile = named(result, &["profileName"]);
    if !profile.contains("PDF/A-3") {
        // Andere Stufen als PDF/A-3 sind nie richtig; der Prüfkern nennt dazu keine Verstöße.
        return vec![format!("pdf{profile}")];
    }
    let sums = inside(result, "details").next();
    let sums = sums.map(|id| named(id, &["passedRules", "failedRules", "passedChecks", "failedChecks"]));
    let compliant = named(result, &["isCompliant", "statement"]);
    let mut lines = vec![format!("pdf{profile}{compliant}{}", sums.unwrap_or_default())];
    let numbers = Regex::new(r"\b(indirectObjects|values|EmbeddedFiles)\[\d+\]").unwrap();
    for rule in inside(result, "rule") {
        let attributes = named(rule, &["specification", "clause", "testNumber", "failedChecks"]);
        let [description, object, test] = ["description", "object", "test"].map(|name| text(rule, name));
        for check in inside(rule, "check") {
            let place = format!("{}: {}", text(check, "context"), text(check, "errorMessage"));
            let place = numbers.replace_all(&place, "$1");
            let line = format!("assertion{attributes} {object} ({test}) {place} [{description}]");
            lines.push(collapse(&line).into());
        }
    }
    lines[1..].sort_unstable();
    lines
}
