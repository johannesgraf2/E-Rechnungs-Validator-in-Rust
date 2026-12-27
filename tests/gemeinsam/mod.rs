//! Baut kleine PDF-Dateien für die Tests und fasst zusammen, was der Prüfkern darin findet.
#![allow(dead_code, reason = "Nicht jeder Test braucht alles")]

pub mod zugferd;

use pruefkern::font::Tables;
use pruefkern::pdf::File;
use pruefkern::pdfa::{Profile, trace};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// PDF aus einzelnen Objekten. Nummer 1 ist das Stammverzeichnis, 2 der Seitenbaum, 3 die einzige Seite.
#[derive(Clone)]
pub struct Pdf(BTreeMap<u32, Vec<u8>>);

impl Pdf {
    /// Eine leere Seite.
    pub fn new() -> Pdf {
        Pdf(BTreeMap::new())
            .object(1, "<</Type /Catalog /Pages 2 0 R>>")
            .object(2, "<</Type /Pages /Count 1 /Kids [3 0 R]>>")
            .object(3, "<</Type /Page /Parent 2 0 R /MediaBox [0 0 200 200]>>")
    }

    /// Fügt ein Objekt hinzu oder ersetzt es.
    pub fn object(mut self, number: u32, text: &str) -> Pdf {
        self.0.insert(number, text.into());
        self
    }

    /// Fügt einen Datenstrom hinzu; `entries` steht außer der Länge in seinem Wörterbuch.
    pub fn stream(mut self, number: u32, entries: &str, data: &[u8]) -> Pdf {
        let head = format!("<<{entries} /Length {}>>\nstream\n", data.len());
        self.0.insert(number, [head.as_bytes(), data, b"\nendstream"].concat());
        self
    }

    pub fn build(&self) -> Vec<u8> {
        let mut file = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        append(&mut file, &self.0, "");
        file
    }
}

/// Hängt Objekte und eine Tabelle mit ihren Querverweisen an eine Datei an. `trailer` steht zusätzlich im
/// Dateianhang.
pub fn append(file: &mut Vec<u8>, objects: &BTreeMap<u32, Vec<u8>>, trailer: &str) {
    let mut table = String::new();
    for (number, object) in objects {
        table += &format!("{number} 1\n{:010} 00000 n \n", file.len());
        file.extend([format!("{number} 0 obj\n").as_bytes(), object, b"\nendobj\n"].concat());
    }
    let (start, size) = (file.len(), objects.keys().max().unwrap_or(&0) + 1);
    let id = "[<00112233445566778899AABBCCDDEEFF> <00112233445566778899AABBCCDDEEFF>]";
    file.extend(format!("xref\n0 1\n0000000000 65535 f \n{table}trailer\n").bytes());
    file.extend(format!("<</Size {size} /Root 1 0 R /ID {id} {trailer}>>\nstartxref\n{start}\n%%EOF\n").bytes());
}

/// Stelle, an der laut Datei die Querverweise beginnen.
pub fn start(file: &[u8]) -> usize {
    let text = String::from_utf8_lossy(file);
    text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap()
}

/// Regeldatei, wie sie Mustang unter diesem Namen mitbringt, nur kleiner: Hinter jedem Schema, jeder Regeldatei
/// und jedem Prüfprofil steht dieselbe Datei; die Tabellen zu Schriften sind kurze Auszüge.
pub fn rule_file(name: &str) -> io::Result<Vec<u8>> {
    std::fs::read(match name.rsplit_once('.') {
        Some((_, "xsd")) => Path::new("tests/mustang/rechnung.xsd").into(),
        Some((_, "xsl" | "xslt")) => Path::new("tests/mustang/regeln.xsl").into(),
        Some((_, "xml")) => Path::new("tests/pdfa/profil.xml").into(),
        _ => Path::new("tests/pdfa").join(name),
    })
}

pub fn tables() -> Tables<'static> {
    Tables::new(rule_file)
}

/// Kleines Prüfprofil.
pub fn profile() -> Profile {
    Profile::load(&std::fs::read("tests/pdfa/profil.xml").unwrap()).unwrap()
}

/// Ordner für die geprüften PDF-Dateien, wenn die Sollwerte neu zu schreiben sind.
fn renewal() -> Option<PathBuf> {
    std::env::var_os("PRUEFKERN_SOLLWERTE").map(PathBuf::from)
}

/// Legt eine geprüfte PDF-Datei ab, wenn die Sollwerte neu zu schreiben sind.
pub fn keep(name: &str, data: &[u8]) {
    if let Some(folder) = renewal() {
        // Windows erlaubt in Dateinamen keinen Doppelpunkt.
        std::fs::write(folder.join(format!("{}.pdf", name.replace(':', "-"))), data).unwrap();
    }
}

/// Alle Objekte, die der Prüfkern in einer PDF-Datei findet, siehe [`trace`].
pub fn describe(name: &str, data: &[u8]) -> String {
    keep(name, data);
    trace(&File::open(data).unwrap(), &profile(), &tables()).unwrap()
}

/// Kurzform für die Zeilen aus [`describe`]: Jedes Objekt steht eingerückt unter dem, zu dem es gehört. `+`
/// heißt ja, `-` heißt nein; was fehlt, steht nicht da. `note` ergänzt etwas zu einem Schritt auf dem Weg.
pub fn outline<'t>(lines: impl Iterator<Item = &'t str>, note: impl Fn(&str) -> String) -> String {
    let mut text = String::new();
    let mut above = Vec::new();
    for line in lines {
        let mut parts = line.split('\t');
        let steps = steps(parts.next().unwrap());
        let kind = parts.next().unwrap();
        let same = steps.iter().zip(&above).take_while(|(a, b)| a == b).count();
        for (depth, step) in steps.iter().enumerate().skip(same.min(steps.len() - 1)) {
            text += &format!("{:depth$}{step}{}\n", "", note(step));
        }
        text.pop();
        text += &format!(" {kind}");
        for property in parts {
            match property.split_once('=').unwrap() {
                (_, "null") => {}
                (name, "true") => text += &format!(" +{name}"),
                (name, "false") => text += &format!(" -{name}"),
                _ => text += &format!(" {property}"),
            }
        }
        text.push('\n');
        above = steps;
    }
    text
}

/// Trennt einen Ort in seine Schritte. In Klammern steht die Kennung eines Objekts; sie kann selbst
/// Schrägstriche enthalten.
fn steps(place: &str) -> Vec<&str> {
    let mut depth = 0;
    let separates = |c| {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth -= 1,
            _ => {}
        }
        c == '/' && depth == 0
    };
    place.split(separates).collect()
}

/// Vergleicht einen Text mit dem Sollwert in einer Datei. Nennt die Umgebungsvariable
/// `PRUEFKERN_SOLLWERTE` einen Ordner, schreibt der Test stattdessen die Sollwerte neu und legt die
/// geprüften PDF-Dateien in den Ordner. Dann ist der Vergleich mit veraPDF zu wiederholen
/// (`abgleich/README.md`).
pub fn compare(path: &str, have: &str) {
    if renewal().is_some() {
        std::fs::write(path, have).unwrap();
    }
    let want = std::fs::read_to_string(path).unwrap();
    for (number, (have, want)) in have.lines().zip(want.lines()).enumerate() {
        assert_eq!(have, want, "{path}:{}", number + 1);
    }
    assert_eq!(have.len(), want.len(), "{path}");
}
