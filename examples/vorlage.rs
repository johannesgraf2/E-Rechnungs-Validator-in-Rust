//! Schreibt den Bauplan einer Berichtsvorlage des KoSIT-Validators.
//!
//! Hat die KoSIT eine Vorlage geändert, lehnt der Prüfkern die Konfiguration ab. Dann `report.rs`
//! an die Änderung anpassen und mit diesem Beispiel die Datei in `src/kosit/` erneuern.
//!
//! Aufruf: `cargo run --example vorlage -- default-report.xsl > src/kosit/default-report.txt`

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = std::env::args().nth(1).ok_or("Aufruf: vorlage VORLAGE.xsl")?;
    for part in pruefkern::kosit::report_outline(&pruefkern::xml::Document::parse(&std::fs::read(file)?)?) {
        println!("{part}");
    }
    Ok(())
}
