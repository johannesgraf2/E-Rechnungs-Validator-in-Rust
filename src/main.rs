//! Kommandozeile des Prüfkerns.

use pruefkern::{kosit, mustang};
use std::collections::HashSet;
use std::error::Error;
use std::ffi::OsString;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
Aufruf:
  pruefkern kosit --scenarios scenarios.xml [--html] [--output-dir ORDNER] RECHNUNG …
      Prüft Rechnungen nach einer Konfiguration des KoSIT-Validators und schreibt zu jeder den
      Prüfbericht RECHNUNG-report.xml, mit --html auch RECHNUNG-report.html.
  pruefkern mustang --rules Mustang-CLI.jar [--extract] [--output-dir ORDNER] RECHNUNG …
      Prüft XRechnung und ZUGFeRD/Factur-X mit den Regeldateien aus dem Programmarchiv von Mustang
      (oder einem Ordner, in den es entpackt ist) und schreibt zu jeder den Prüfbericht
      RECHNUNG-report.xml. Rechnungen im PDF prüft er samt dem Format PDF/A-3; mit --extract
      schreibt er die Rechnung aus dem PDF auch als RECHNUNG-invoice.xml.
  pruefkern --version

Die Dateien stehen im Ordner hinter --output-dir, sonst im aktuellen, und ersetzen dort ältere.
Statt einer Rechnung geht auch ein Ordner; er steht für alle Rechnungen darin (.xml, bei mustang
auch .pdf).
Ergebnis: 0 = alle Rechnungen in Ordnung, 1 = mindestens eine nicht, 2 = Prüfung nicht möglich";

/// Endung der Berichte.
const REPORT: &str = "-report.xml";
/// Was es auf Wunsch zusätzlich gibt: Angabe auf der Kommandozeile und Endung der Datei.
const HTML: (&str, &str) = ("--html", "-report.html");
const INVOICE: (&str, &str) = ("--extract", "-invoice.xml");

/// Rückgabewerte des Programms.
const GOOD: u8 = 0;
const BAD: u8 = 1;
const FAILED: u8 = 2;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let code = match args.first().and_then(|a| a.to_str()) {
        Some("--version") => {
            say(std::io::stdout(), &format!("pruefkern {}", env!("CARGO_PKG_VERSION")));
            Ok(GOOD)
        }
        Some("kosit") => Job::new(&args[1..], "--scenarios", HTML, &["xml"]).and_then(|job| check_kosit(&job)),
        Some("mustang") => {
            Job::new(&args[1..], "--rules", INVOICE, &["xml", "pdf"]).and_then(|job| check_mustang(&job))
        }
        _ => Err(USAGE.into()),
    };
    ExitCode::from(code.unwrap_or_else(|e| {
        say(std::io::stderr(), &e.to_string());
        FAILED
    }))
}

/// Schreibt eine Zeile. Liest niemand mehr mit, ändert das am Ergebnis nichts.
fn say(mut target: impl Write, line: &str) {
    let _ = writeln!(target, "{line}");
}

/// Stürzt der Prüfkern bei einer Rechnung ab, kommen die übrigen trotzdem an die Reihe.
fn guarded(work: impl FnOnce() -> Result<bool>) -> Result<bool> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err("Der Prüfkern ist abgestürzt.".into()))
}

fn check_kosit(job: &Job) -> Result<u8> {
    let validator = kosit::Validator::open(&job.rules)?;
    Ok(job.run(|name, bytes| {
        let report = validator.check(name, bytes)?;
        let verdict = if report.accepted() { "annehmen" } else { "zurückweisen" };
        let html = job.extra.map(|_| report.html().into());
        Ok(Checked { good: report.accepted(), verdict, report: report.xml(), extra: html })
    }))
}

fn check_mustang(job: &Job) -> Result<u8> {
    let failed = |e| format!("{}: {e}", job.rules.display());
    let validator = mustang::Validator::open(&job.rules).map_err(failed)?;
    Ok(job.run(|name, bytes| {
        let report = validator.check(name, bytes)?;
        let verdict = if report.valid() { "gültig" } else { "ungültig" };
        Ok(Checked { good: report.valid(), verdict, report: report.xml(), extra: report.invoice })
    }))
}

/// Ergebnis zu einer Rechnung.
struct Checked {
    good: bool,
    verdict: &'static str,
    report: String,
    /// Inhalt der zusätzlichen Datei.
    extra: Option<Vec<u8>>,
}

/// Angaben auf der Kommandozeile.
struct Job {
    rules: PathBuf,
    target: PathBuf,
    /// Endung der zusätzlichen Datei, falls verlangt.
    extra: Option<&'static str>,
    files: Vec<PathBuf>,
}

impl Job {
    /// `rules` ist die Angabe, hinter der die Regeldateien stehen. `extra` ist die Angabe, mit der es
    /// eine zusätzliche Datei gibt, und deren Endung; `endings` sind die der Rechnungen in einem Ordner.
    fn new(args: &[OsString], rules: &str, extra: (&str, &'static str), endings: &[&str]) -> Result<Job> {
        let mut found = None;
        let mut job = Job { rules: PathBuf::new(), target: ".".into(), extra: None, files: Vec::new() };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some(name) if name == rules => found = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
                Some("--output-dir") => job.target = args.next().ok_or(USAGE)?.into(),
                Some(name) if name == extra.0 => job.extra = Some(extra.1),
                Some(other) if other.starts_with("--") => {
                    return Err(format!("Unbekannte Angabe {other}\n\n{USAGE}").into());
                }
                _ => job.files.extend(inputs(Path::new(arg), endings)?),
            }
        }
        job.rules = found.ok_or(USAGE)?;
        if job.files.is_empty() {
            return Err(format!("Rechnungen fehlen\n\n{USAGE}").into());
        }
        std::fs::create_dir_all(&job.target).map_err(|e| in_file(&job.target, &e))?;
        job.check_reports()?;
        Ok(job)
    }

    /// Jede Rechnung braucht einen eigenen Bericht, und keine Ausgabe darf eine Rechnung ersetzen.
    fn check_reports(&self) -> Result<()> {
        let invoices: HashSet<PathBuf> =
            self.files.iter().filter_map(|file| std::fs::canonicalize(file).ok()).collect();
        let mut names = HashSet::new();
        for file in &self.files {
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            // Nicht jedes Dateisystem unterscheidet Groß- und Kleinschreibung.
            if !names.insert(name.to_lowercase()) {
                return Err(format!("Zwei Rechnungen heißen {name}. Ihre Berichte hätten denselben Namen.").into());
            }
            for output in std::iter::once(REPORT).chain(self.extra).map(|ending| self.output(file, ending)) {
                if std::fs::canonicalize(&output).is_ok_and(|output| invoices.contains(&output)) {
                    let place = "Mit --output-dir lässt sich ein anderer Ordner angeben.";
                    return Err(
                        format!("Die Ausgabe {} würde eine Rechnung ersetzen. {place}", output.display()).into()
                    );
                }
            }
        }
        Ok(())
    }

    fn output(&self, invoice: &Path, ending: &str) -> PathBuf {
        let mut name = invoice.file_stem().unwrap_or_default().to_os_string();
        name.push(ending);
        self.target.join(name)
    }

    /// Prüft alle Rechnungen und schreibt die Ausgaben. Lässt sich eine nicht prüfen, geht es mit der
    /// nächsten weiter.
    fn run(&self, check: impl Fn(&str, &[u8]) -> Result<Checked>) -> u8 {
        let codes = self.files.iter().map(|file| match guarded(|| self.one(file, &check)) {
            Ok(true) => GOOD,
            Ok(false) => BAD,
            Err(e) => {
                say(std::io::stderr(), &format!("{}: {e}", file.display()));
                FAILED
            }
        });
        codes.fold(GOOD, u8::max)
    }

    fn one(&self, file: &Path, check: impl Fn(&str, &[u8]) -> Result<Checked>) -> Result<bool> {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let checked = check(&name, &std::fs::read(file)?)?;
        let outputs = std::iter::once((REPORT, checked.report.into_bytes())).chain(self.extra.zip(checked.extra));
        for (ending, content) in outputs {
            let output = self.output(file, ending);
            std::fs::write(&output, content).map_err(|e| in_file(&output, &e))?;
        }
        say(std::io::stdout(), &format!("{name}: {}", checked.verdict));
        Ok(checked.good)
    }
}

fn in_file(path: &Path, error: &dyn Error) -> String {
    format!("{}: {error}", path.display())
}

/// Eine Rechnung oder alle eines Ordners.
fn inputs(path: &Path, endings: &[&str]) -> Result<Vec<PathBuf>> {
    if !path.is_dir() {
        return Ok(vec![path.into()]);
    }
    let entries = std::fs::read_dir(path).map_err(|e| in_file(path, &e))?;
    let mut files = entries.map(|entry| Ok(entry?.path())).collect::<Result<Vec<_>>>()?;
    files.retain(|f| f.extension().is_some_and(|e| endings.iter().any(|ending| e.eq_ignore_ascii_case(ending))));
    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ein_absturz_betrifft_nur_eine_rechnung() {
        assert!(guarded(|| Ok(true)).unwrap());
        assert_eq!(guarded(|| panic!("Absicht")).unwrap_err().to_string(), "Der Prüfkern ist abgestürzt.");
    }
}
