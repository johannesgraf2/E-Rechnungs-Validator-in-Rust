//! Vergleicht Prüfberichte des Prüfkerns mit denen des KoSIT-Validators oder von Mustang.
//!
//! Aufruf: `cargo run --release --example berichte -- BERICHTE_JAVA BERICHTE_PRUEFKERN`
//!
//! Mit nur einem Bericht (`BERICHT-report.xml`) schreibt das Beispiel dessen Aussagen; so entstehen
//! die Sollwerte in `tests/kosit/` und `tests/mustang/`.
//! Für den Mutationstest gibt `--befunde ORDNER` je Bericht eine TSV-Zeile aus.

#[path = "gemeinsam/aussagen.rs"]
mod aussagen;

use aussagen::statements;
use std::collections::BTreeMap;
use std::error::Error;
use std::io::{BufWriter, Write};
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (java, own) = match args.as_slice() {
        [option, folder] if option == "--befunde" => return findings(Path::new(folder)),
        [report] => {
            statements(&std::fs::read(report)?)?.iter().for_each(|line| println!("{}", line.replace('\n', "\\n")));
            return Ok(());
        }
        [java, own] => (Path::new(java), Path::new(own)),
        _ => return Err("Aufruf: berichte BERICHTE_JAVA BERICHTE_PRUEFKERN".into()),
    };
    let (mut files, mut different) = (0, 0);
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for entry in std::fs::read_dir(java)? {
        let name = entry?.file_name();
        files += 1;
        let want = statements(&std::fs::read(java.join(&name))?)?;
        let have = std::fs::read(own.join(&name)).map_or(Ok(Vec::new()), |report| statements(&report))?;
        if want == have {
            continue;
        }
        different += 1;
        println!("{}", name.display());
        for (mark, lines, others) in [("Java", &want, &have), ("hier", &have, &want)] {
            for line in lines.iter().filter(|l| !others.contains(l)) {
                println!("  {mark}: {line}");
                *kinds.entry(format!("{mark} {}", line.split(' ').next().unwrap_or(""))).or_default() += 1;
            }
        }
    }
    println!("{files} Berichte, {different} mit Unterschieden {kinds:?}");
    Ok(())
}

/// Nur Urteil und Meldungen. Bei PDF müssen beide Teilurteile positiv sein.
fn findings(folder: &Path) -> Result<(), Box<dyn Error>> {
    let mut out = BufWriter::new(std::io::stdout().lock());
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(stem) = name.to_str().and_then(|n| n.strip_suffix("-report.xml")) else { continue };
        let bytes = std::fs::read(entry.path())?;
        let lines = aussagen::extract(&bytes, true).map_err(|e| format!("{stem}: {e}"))?;
        let mut verdict = None;
        let mut messages = Vec::new();
        for line in &lines {
            match line.split_once(' ').unwrap_or((line, "")) {
                ("accept", _) | ("summary", "status=valid") => {
                    verdict.get_or_insert(true);
                }
                ("reject", _) | ("summary", "status=invalid") => verdict = Some(false),
                ("message" | "assertion" | "warning" | "error" | "notice" | "exception", _) => {
                    messages.push(line.split_whitespace().collect::<Vec<_>>().join(" "));
                }
                _ => {}
            }
        }
        let accepted = verdict.ok_or_else(|| format!("{stem}: Urteil fehlt"))?;
        write!(out, "{stem}\t{accepted}")?;
        for message in messages {
            write!(out, "\t{message}")?;
        }
        writeln!(out)?;
    }
    Ok(out.flush()?)
}
