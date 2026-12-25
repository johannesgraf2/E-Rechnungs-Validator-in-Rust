//! Wendet eine Regeldatei auf viele Rechnungen an und schreibt je Rechnung eine Zeile.
//!
//! Das Format ist dasselbe wie bei `abgleich/Regeln.java`, das die Regeln mit Saxon ausführt.
//! So lassen sich beide Ergebnisse direkt vergleichen.
//!
//! Aufruf: `cargo run --release --example abgleich -- REGELN.xsl LISTE.txt AUSGABE.tsv`

mod gemeinsam;

use gemeinsam::{escape, run_all};
use pruefkern::{schematron::RuleSet, xml::Document};
use std::{fmt::Write, path::Path};

fn check(set: &RuleSet, file: &str) -> String {
    let mut line = file.to_string();
    let doc = match std::fs::read(file)
        .map_err(|e| e.to_string())
        .and_then(|b| Document::parse_indexed(&b).map_err(|e| e.to_string()))
    {
        Ok(doc) => doc,
        Err(_) => return line + "\tXML-FEHLER",
    };
    match set.run(&doc, true) {
        Err(e) => line.push_str(&format!("\tFEHLER {} {}", e.code, escape(&e.message))),
        Ok(outcome) => {
            let _ = write!(line, "\tregeln={}", outcome.fired);
            for f in outcome.findings {
                let _ = write!(
                    line,
                    "\t{}{}|{}|{}|{}",
                    if f.report { "REPORT " } else { "" },
                    escape(f.id.as_deref().unwrap_or("")),
                    escape(f.flag.as_deref().unwrap_or("")),
                    escape(&f.location),
                    escape(&f.text)
                );
            }
        }
    }
    line
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [rules, list, target] = args.as_slice() else { return Err("REGELN LISTE AUSGABE".into()) };
    let dir = Path::new(rules).parent().unwrap_or(Path::new("."));
    let set = RuleSet::load(&std::fs::read(rules)?, &|name| std::fs::read(dir.join(name)))?;
    run_all(list, target, |file| check(&set, file))
}
