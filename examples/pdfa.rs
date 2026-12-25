//! Für den Abgleich mit veraPDF.
//!
//! Neben dem Ordner der Profile liegt der Ordner `font` aus dem Programmarchiv von Mustang.
//!
//! `pdfa ORDNER_DER_PROFILE LISTE [3A 3B 3U]` zählt, wie oft jede Regel eingehalten und verletzt ist. Die
//! Liste nennt je Zeile eine PDF-Datei. Ausgabe je Datei und Profil: Pfad, Profil, Profil, konform,
//! `Regel=eingehalten/verletzt`.
//!
//! `pdfa ORDNER_DER_PROFILE LISTE PROFIL ZIELORDNER` schreibt stattdessen je Datei alle geprüften Objekte mit
//! ihren Eigenschaften auf (`0.txt`, `1.txt` usw. in der Reihenfolge der Liste).

use pruefkern::LoadError;
use pruefkern::font::Tables;
use pruefkern::pdf::File;
use pruefkern::pdfa::{Profile, check, trace};
use std::sync::atomic::{AtomicUsize, Ordering};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, list, wanted @ ..] = args.as_slice() else { panic!("Aufruf: pdfa ORDNER LISTE [PROFIL …] [ZIEL]") };
    let (wanted, target) = match wanted {
        [profile, target] if target.len() > 2 => (vec![profile.as_str()], Some(target)),
        [] => (vec!["3A", "3B", "3U"], None),
        some => (some.iter().map(String::as_str).collect(), None),
    };
    let load = |name: &str| {
        let xml = std::fs::read(format!("{folder}/PDFA-{name}.xml")).expect("Profil lesbar");
        (name.to_lowercase(), Profile::load(&xml).unwrap_or_else(|e| panic!("{name}: {e}")))
    };
    let profiles: Vec<(String, Profile)> = wanted.into_iter().map(load).collect();
    let tables = Tables::new(|name| std::fs::read(format!("{folder}/../{name}")));
    let list = std::fs::read_to_string(list).expect("Liste lesbar");
    let paths: Vec<&str> = list.lines().filter(|line| !line.is_empty()).collect();
    let next = AtomicUsize::new(0);
    let work = || {
        let mut out = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(path) = paths.get(i) else { return out };
            match target {
                Some(target) => {
                    let text = objects(path, &profiles[0].1, &tables);
                    std::fs::write(format!("{target}/{i}.txt"), text).expect("Zielordner beschreibbar");
                }
                None => out.push((i, lines(path, &profiles, &tables))),
            }
        }
    };
    let mut results = std::thread::scope(|scope| {
        let spawn = |_| std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(scope, work).expect("Thread");
        let threads: Vec<_> = (0..8).map(spawn).collect();
        threads.into_iter().flat_map(|t| t.join().expect("ohne Absturz")).collect::<Vec<_>>()
    });
    results.sort_unstable();
    results.iter().for_each(|(_, text)| print!("{text}"));
}

fn read(path: &str) -> Vec<u8> {
    // Windows kennt lange Pfade nur in dieser Schreibweise.
    let long = if path.len() > 240 { format!(r"\\?\{}", path.replace('/', "\\")) } else { path.into() };
    std::fs::read(long).expect("PDF lesbar")
}

fn objects(path: &str, profile: &Profile, tables: &Tables) -> String {
    let data = read(path);
    let file = File::open(&data).map_err(LoadError::from);
    file.and_then(|file| trace(&file, profile, tables)).unwrap_or_else(|e| format!("FEHLER\t{e}\n"))
}

fn lines(path: &str, profiles: &[(String, Profile)], tables: &Tables) -> String {
    let data = read(path);
    let file = File::open(&data).map_err(LoadError::from);
    let line = |(name, profile): &(String, Profile)| {
        let outcome = file.as_ref().map_err(Clone::clone).and_then(|file| check(file, profile, tables));
        match outcome {
            Err(e) => format!("{path}\t{name}\tFEHLER\t{e}\n"),
            Ok(outcome) => {
                let rules = profile.rules.iter().zip(&outcome.tallies).filter(|(_, t)| t.passed + t.failed > 0);
                let mut rules: Vec<String> =
                    rules.map(|(r, t)| format!("{}-{}={}/{}", r.clause, r.number, t.passed, t.failed)).collect();
                rules.sort_unstable();
                format!("{path}\t{name}\t{name}\t{}\t{}\n", outcome.failures.is_empty(), rules.join(" "))
            }
        }
    };
    profiles.iter().map(line).collect()
}
