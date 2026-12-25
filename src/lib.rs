//! Prüft E-Rechnungen (XRechnung, ZUGFeRD, Factur-X), als XML oder im PDF.
//!
//! Es gibt zwei Prüfungen, jede nach einem Vorbild in Java: [`kosit`] entspricht dem
//! KoSIT-Validator, [`mustang`] dem Programm Mustang. Die übrigen Module sind die Teile darunter,
//! z. B. [`xsd`] für XML Schema, [`schematron`] für die Geschäftsregeln und [`pdfa`] für PDF/A-3.
//!
//! Die Regeln kommen aus den Dateien der Herausgeber und werden erst beim Prüfen gelesen. Ändern sich
//! nur Regeln, genügt es, die Dateien auszutauschen. Enthalten sie etwas, das der Prüfkern nicht kennt,
//! gibt es statt eines Ergebnisses einen [`LoadError`].

pub mod decimal;
mod decision;
pub mod font;
pub mod kosit;
mod library;
pub mod mustang;
mod names;
mod outline;
pub mod pdf;
pub mod pdfa;
pub mod schematron;
pub mod stamp;
pub mod write;
pub mod xml;
pub mod xmp;
pub mod xpath;
pub mod xsd;
mod zip;

pub use decision::Decision;

/// Eine Datei fehlt oder enthält etwas, das der Prüfkern nicht kennt. Dann gibt es kein
/// Prüfergebnis, statt eine Regel unbemerkt auszulassen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError(pub String);

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

type Load<T> = Result<T, LoadError>;

fn bad<T>(message: impl Into<String>) -> Load<T> {
    Err(LoadError(message.into()))
}

/// Löst einen Pfad auf, der relativ zur Datei `base` angegeben ist. Er darf den Ordner der
/// Regeldateien nicht verlassen.
fn resolve(base: &str, location: &str) -> Load<String> {
    if location.starts_with('/') || location.contains(':') || location.contains('\\') {
        return bad(format!("{base}: Dateien werden nur über relative Pfade eingebunden, nicht über \"{location}\""));
    }
    let mut parts: Vec<&str> = base.split('/').collect();
    parts.pop();
    for part in location.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.pop().is_none() => {
                return bad(format!("{base}: \"{location}\" liegt außerhalb des Ordners mit den Regeldateien"));
            }
            ".." => {}
            _ => parts.push(part),
        }
    }
    Ok(parts.join("/"))
}
