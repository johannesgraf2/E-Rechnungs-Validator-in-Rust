//! Was die Beispiele für den Abgleich mit den Java-Werkzeugen gemeinsam haben.

use std::{sync::atomic::AtomicUsize, sync::atomic::Ordering, time::Instant};

/// Schreibt Zeilenumbrüche und Tabulatoren als `\n` und `\t`.
pub fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

/// Wendet `check` parallel auf jede Datei der Liste an und schreibt die Zeilen in derselben Reihenfolge.
pub fn run_all(
    list: &str,
    target: &str,
    check: impl Fn(&str) -> String + Sync,
) -> Result<(), Box<dyn std::error::Error>> {
    let list = std::fs::read_to_string(list)?;
    let files: Vec<&str> = list.lines().collect();
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let mut lines: Vec<(usize, String)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..std::thread::available_parallelism().map_or(4, |n| n.get()))
            .map(|_| {
                let work = || {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(file) = files.get(i) else { return out };
                        out.push((i, check(file)));
                    }
                };
                std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(scope, work).expect("Thread")
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().expect("Thread")).collect()
    });
    println!("{} Dateien in {:.1?}", files.len(), start.elapsed());
    lines.sort_unstable();
    std::fs::write(target, lines.into_iter().map(|(_, l)| l + "\n").collect::<String>())?;
    Ok(())
}
