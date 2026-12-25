//! Regeldateien, gelesen erst dann, wenn eine Rechnung sie braucht. Danach bleiben sie im Speicher.

use crate::schematron::{Outcome, RuleSet};
use crate::xml::Document;
use crate::xpath::value::{Res, XError};
use crate::xsd::{Finding, Schema};
use crate::{Load, LoadError, resolve};
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{Builder, Scope, ScopedJoinHandle};

/// Stapelgröße je Prüfschritt; Schemas und Regeln werden rekursiv ausgewertet.
const STACK: usize = 64 << 20;

/// Liefert den Inhalt einer Datei.
pub type Read<'r> = Box<dyn Fn(&str) -> io::Result<Vec<u8>> + Send + Sync + 'r>;

/// Geladene Dateien nach ihrem Pfad.
pub type Shelf<T> = Mutex<HashMap<String, Arc<T>>>;

pub struct Library<'r> {
    read: Read<'r>,
    schemas: Shelf<Schema>,
    rules: Shelf<RuleSet>,
}

impl<'r> Library<'r> {
    /// `read` liefert den Inhalt einer Datei; der Pfad gilt ab dem Ordner der Regeldateien, mit `/`
    /// als Trenner.
    pub fn new(read: impl Fn(&str) -> io::Result<Vec<u8>> + Send + Sync + 'r) -> Library<'r> {
        Library { read: Box::new(read), schemas: Shelf::default(), rules: Shelf::default() }
    }

    /// Prüft eine Rechnung gleichzeitig gegen ein Schema und mehrere Regeldateien. Bricht eine
    /// Regeldatei ab, steht an ihrer Stelle der Fehler.
    pub fn check(
        &self,
        doc: &Document,
        schema: Option<&str>,
        rules: &[&str],
        reports: bool,
    ) -> Load<(Vec<Finding>, Vec<Res<Outcome>>)> {
        std::thread::scope(|scope| {
            let schema = schema.map(|path| spawn(scope, move || self.schema(path)?.validate(doc))).transpose()?;
            let run = |path: &str| match self.rules(path)?.run(doc, reports) {
                Err(e) if e.code == XError::REFUSED => Err(LoadError(e.message)),
                outcome => Ok(outcome),
            };
            let rules = rules.iter().map(|path| spawn(scope, move || run(path)));
            let rules = rules.collect::<Load<Vec<_>>>()?;
            Ok((schema.map_or(Ok(Vec::new()), join)?, rules.into_iter().map(join).collect::<Load<_>>()?))
        })
    }

    /// Inhalt einer Datei.
    pub fn file(&self, path: &str) -> Load<Vec<u8>> {
        (self.read)(path).map_err(|e| LoadError(format!("{path}: {e}")))
    }

    fn schema(&self, path: &str) -> Load<Arc<Schema>> {
        get(&self.schemas, path, |path| Schema::load(path, &self.read))
    }

    fn rules(&self, path: &str) -> Load<Arc<RuleSet>> {
        get(&self.rules, path, |path| {
            let read_list = |name: &str| (self.read)(&resolve(path, name).map_err(io::Error::other)?);
            RuleSet::load(&self.file(path)?, &read_list).map_err(|e| LoadError(format!("{path}: {e}")))
        })
    }
}

/// Liefert eine Datei oder lädt sie. Ein Fehler wird nicht gemerkt; die nächste Rechnung versucht
/// es erneut.
pub fn get<T>(shelf: &Shelf<T>, path: &str, load: impl FnOnce(&str) -> Load<T>) -> Load<Arc<T>> {
    let open = || shelf.lock().unwrap_or_else(PoisonError::into_inner);
    let found = open().get(path).cloned();
    if let Some(found) = found {
        return Ok(found);
    }
    // Ohne Sperre, damit andere Dateien nicht warten.
    let loaded = Arc::new(load(path)?);
    Ok(open().entry(path.into()).or_insert(loaded).clone())
}

type Task<'scope, T> = ScopedJoinHandle<'scope, Load<T>>;

/// Führt einen Prüfschritt in einem eigenen Thread aus.
pub fn spawn<'scope, T: Send + 'scope>(
    scope: &'scope Scope<'scope, '_>,
    work: impl FnOnce() -> Load<T> + Send + 'scope,
) -> Load<Task<'scope, T>> {
    Builder::new().stack_size(STACK).spawn_scoped(scope, work).map_err(|e| LoadError(format!("Kein Thread: {e}")))
}

pub fn join<T>(task: Task<'_, T>) -> Load<T> {
    task.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Der Abbruch steht dann nicht im Bericht: Aus ihm würde sonst eine Ablehnung.
    #[test]
    fn zu_aufwendig_heisst_kein_ergebnis() {
        let library = Library::new(|path| std::fs::read(format!("tests/regeln/{path}")));
        let refusal = |content: &str| {
            let xml = format!(
                "<r:rechnung xmlns:r='urn:beispiel:rechnung' xmlns:k='urn:beispiel:kern'>{content}</r:rechnung>"
            );
            library.check(&Document::parse_str(xml).unwrap(), None, &["skeleton.xsl"], true).unwrap_err().0
        };
        // Die Regel sucht zu jedem dieser Elemente seinen Platz unter allen.
        let many = format!("<ohne>{}</ohne>", "<innen/>".repeat(2000));
        assert_eq!(refusal(&many), "Die Rechnung ist zu aufwendig zu prüfen.");
        let long = "1".repeat(1001);
        let line = format!("<r:zeile><k:menge>{long}</k:menge><k:preis>1</k:preis><k:betrag>1</k:betrag></r:zeile>");
        assert_eq!(refusal(&line), "Eine Zahl hat mehr als 1000 Ziffern.");
    }
}
