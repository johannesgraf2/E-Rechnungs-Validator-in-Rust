//! Prüft viele Dateien gegen ein Schema und schreibt je Datei eine Zeile mit allen Meldungen.
//!
//! Das Format ist dasselbe wie bei `abgleich/Schema.java`, das den Schema-Prüfer des JDK verwendet.
//!
//! Aufruf: `cargo run --release --example schema -- SCHEMA.xsd LISTE.txt AUSGABE.tsv`

mod gemeinsam;

use gemeinsam::{escape, run_all};
use pruefkern::{xml::Document, xsd::Schema};
use std::{fmt::Write, time::Instant};

fn check(schema: &Schema, file: &str) -> String {
    let mut line = file.to_string();
    let doc = match std::fs::read(file)
        .map_err(|e| e.to_string())
        .and_then(|b| Document::parse(&b).map_err(|e| format!("{}:{} {}", e.line, e.column, e.message)))
    {
        Ok(doc) => doc,
        Err(e) => return line + "\tXML " + &escape(&e),
    };
    match schema.validate(&doc) {
        Err(e) => line.push_str(&format!("\tAUSNAHME {}", escape(&e.to_string()))),
        Ok(findings) => {
            for f in findings {
                let _ = write!(line, "\t{}:{} {}", f.line, f.column, escape(&f.message));
            }
        }
    }
    line
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [schema, list, target] = args.as_slice() else { return Err("SCHEMA LISTE AUSGABE".into()) };
    // Schemas binden Dateien aus Nachbarordnern ein; gelesen wird ab zwei Ebenen darüber.
    let path = schema.replace('\\', "/");
    let parts: Vec<&str> = path.split('/').collect();
    let (dir, location) = parts.split_at(parts.len().saturating_sub(3));
    let dir: String = dir.iter().map(|part| format!("{part}/")).collect();
    let start = Instant::now();
    let schema = Schema::load(&location.join("/"), &|name| std::fs::read(format!("{dir}{name}")))?;
    println!("{} Bestandteile geladen in {:.1?}", schema.component_count(), start.elapsed());
    run_all(list, target, |file| check(&schema, file))
}
