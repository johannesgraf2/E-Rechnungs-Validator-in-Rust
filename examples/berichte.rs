//! Vergleicht Prüfberichte des Prüfkerns mit denen des KoSIT-Validators oder von Mustang.
//!
//! Aufruf: `cargo run --release --example berichte -- BERICHTE_JAVA BERICHTE_PRUEFKERN`
//!
//! Mit nur einem Bericht (`BERICHT-report.xml`) schreibt das Beispiel dessen Aussagen; so entstehen
//! die Sollwerte in `tests/kosit/` und `tests/mustang/`.

#[path = "gemeinsam/aussagen.rs"]
mod aussagen;

use aussagen::statements;
use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (java, own) = match args.as_slice() {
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
