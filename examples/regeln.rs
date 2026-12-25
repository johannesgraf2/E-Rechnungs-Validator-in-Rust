//! Wendet eine kompilierte Schematron-Datei auf Rechnungen an und zeigt Verstöße und Zeiten.
//!
//! Aufruf: `cargo run --release --example regeln -- REGELN.xsl RECHNUNG.xml …`

use pruefkern::{schematron::RuleSet, xml::Document};
use std::{path::Path, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let rules = args.next().ok_or("Regeldatei fehlt")?;
    let dir = Path::new(&rules).parent().unwrap_or(Path::new("."));
    let start = Instant::now();
    let set = RuleSet::load(&std::fs::read(&rules)?, &|name| std::fs::read(dir.join(name)))?;
    println!("{} Regeln geladen in {:.1?}", set.rule_count(), start.elapsed());
    for file in args {
        let bytes = std::fs::read(&file)?;
        let start = Instant::now();
        let doc = Document::parse_indexed(&bytes)?;
        let outcome = set.run(&doc, false)?;
        println!("{file}: {:.1?}, {} Regeln angewandt", start.elapsed(), outcome.fired);
        for f in outcome.findings {
            println!("  {} [{}] {}", f.id.unwrap_or_default(), f.flag.unwrap_or_default(), f.text.trim());
            println!("    {} (Zeile {})", f.location, doc.open_end(f.node).0);
        }
    }
    Ok(())
}
