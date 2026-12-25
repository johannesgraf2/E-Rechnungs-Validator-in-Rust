//! Prüft PDF-Dateien nach den Profilen für PDF/A-3 (ISO 19005-3).
//!
//! Die Regeln stehen in den Prüfprofilen von veraPDF. Sie nennen je Art von Objekt Bedingungen für
//! dessen Eigenschaften. Der Prüfkern geht durch das PDF, ermittelt die Eigenschaften nach
//! ISO 32000-1 und wertet die Bedingungen aus.

mod associated;
mod check;
mod cms;
mod color;
mod content;
mod cos;
mod document;
mod expr;
mod font;
mod graphics;
mod jpeg2000;
mod metadata;
mod model;
mod profile;
mod structure;
mod transparency;

pub use check::{Failure, Tally};
pub use metadata::{MAX_SIZE as MAX_METADATA, declared_level};
pub use profile::{Profile, Rule};

use crate::font::Tables;
use crate::pdf::{Dict, File, Key, Object};
use crate::{Load, bad};
use check::{Checker, Label};
use color::IccProfile;
use expr::Value;
use font::Font;
use model::Kind;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Norm, nach der geprüft wird.
pub const STANDARD: &str = "ISO 19005-3:2012";

/// So viele Schritte ist kein Objekt vom Anfang entfernt.
const MAX_DEPTH: usize = 2_000;

/// Ergebnis der Prüfung nach einem Profil.
#[derive(Debug)]
pub struct Outcome {
    /// Je Regel des Profils, wie oft sie eingehalten und verletzt ist.
    pub tallies: Vec<Tally>,
    /// Die ersten 100 Verstöße gegen jede Regel.
    pub failures: Vec<Failure>,
}

/// Prüft eine PDF-Datei nach einem Profil.
pub fn check(file: &File, profile: &Profile, tables: &Tables) -> Load<Outcome> {
    let checker = Walk::run(file, tables, Checker::new(file, profile)?)?;
    Ok(Outcome { tallies: checker.tallies, failures: checker.failures })
}

/// Listet alle Objekte auf, die [`check()`] prüft, je Zeile mit Ort, Art und Eigenschaften. Das hilft beim
/// Abgleich mit veraPDF.
pub fn trace(file: &File, profile: &Profile, tables: &Tables) -> Load<String> {
    let mut checker = Checker::new(file, profile)?;
    checker.trace = Some(String::new());
    Ok(Walk::run(file, tables, checker)?.trace.unwrap_or_default())
}

/// Geht durch das PDF und legt jedes Objekt den Regeln vor.
struct Walk<'a> {
    file: &'a File<'a>,
    tables: &'a Tables<'a>,
    checker: Checker<'a>,
    /// Schriften nach ihrer Stelle im Speicher; `None`, wenn es keine sind oder sie unlesbar sind.
    fonts: HashMap<*const Dict, Option<Rc<Font<'a>>>>,
    checked_fonts: HashSet<*const Dict>,
    font_readings: font::Readings,
    glyphs: HashSet<font::GlyphId>,
    /// So viele markierte Abschnitte sind schon vorgekommen.
    marks: usize,
    /// Strukturelemente zu Anmerkungen und Inhalten nach ihrer Nummer, sobald jemand danach fragt.
    structure_parents: Option<HashMap<i64, &'a Object>>,
    /// Objekte, die schon geprüft sind, je Nummer und Art.
    visited: HashSet<(Key, &'static str)>,
    /// Wie `visited`, für Objekte, die sich nur mit weiteren Angaben unterscheiden lassen, siehe [`Walk::first`].
    visited_texts: HashSet<String>,
    /// Dateien, auf die ein Eintrag `/AF` verweist, nach ihrer Stelle im Speicher.
    associated: HashSet<*const Dict>,
    /// Farbprofile, die schon gelesen sind.
    profiles: HashMap<Key, IccProfile>,
    /// Schmuckfarben nach ihrem Namen: Ersatzfarbraum und Umrechnung beim ersten Vorkommen.
    separations: HashMap<Vec<u8>, (Object, Option<Object>)>,
    /// Metadaten des Dokuments, sobald jemand sie braucht.
    main_metadata: Option<Rc<metadata::Main>>,
    /// So viele Inhalte stecken gerade ineinander.
    depth: usize,
    /// Objekte mit Regeln, die sich erst am Ende auswerten lassen.
    later: Vec<Later>,
}

/// Der Text nennt den Ort des Objekts.
enum Later {
    FileSpecification(String, *const Dict),
    /// Inhalt mit den Namen, die nur in den Hilfsmitteln der Umgebung stehen.
    Content(String, String),
}

impl<'a> Walk<'a> {
    fn run(file: &'a File<'a>, tables: &'a Tables<'a>, checker: Checker<'a>) -> Load<Checker<'a>> {
        let mut walk = Walk {
            file,
            tables,
            checker,
            fonts: HashMap::new(),
            checked_fonts: HashSet::new(),
            font_readings: font::Readings::default(),
            glyphs: HashSet::new(),
            marks: 0,
            structure_parents: None,
            visited: HashSet::new(),
            visited_texts: HashSet::new(),
            associated: HashSet::new(),
            profiles: HashMap::new(),
            separations: HashMap::new(),
            main_metadata: None,
            depth: 0,
            later: Vec::new(),
        };
        walk.root()?;
        walk.finish()?;
        file.certain()?;
        Ok(walk.checker)
    }

    fn check<'v>(&mut self, kind: Kind, get: &dyn Fn(&str) -> Value<'v>) -> Load<()>
    where
        'a: 'v,
    {
        self.checker.check(kind, get)
    }

    /// Geht einen Schritt weiter, tut dort etwas und kehrt zurück.
    fn at(
        &mut self,
        link: &'static str,
        index: usize,
        label: Label,
        work: impl FnOnce(&mut Self) -> Load<()>,
    ) -> Load<()> {
        if self.checker.depth() == MAX_DEPTH {
            return too_deep();
        }
        self.checker.enter(link, index, label);
        let done = work(self);
        self.checker.leave();
        done
    }

    /// Wie [`Walk::at`], aber ein Objekt mit Nummer nur beim ersten Mal.
    fn once(
        &mut self,
        link: &'static str,
        index: usize,
        object: &Object,
        kind: &'static str,
        work: impl FnOnce(&mut Self) -> Load<()>,
    ) -> Load<()> {
        match object.key() {
            None => self.at(link, index, Label::None, work),
            Some(key) if self.visited.insert((key, kind)) => self.at(link, index, Label::Object(key, kind), work),
            Some(_) => Ok(()),
        }
    }

    /// Kommt das, was dieser Text beschreibt, zum ersten Mal vor?
    fn first(&mut self, text: &str) -> Load<bool> {
        if self.visited_texts.contains(text) {
            return Ok(false);
        }
        self.file.store(text.len())?;
        Ok(self.visited_texts.insert(text.into()))
    }

    /// Wertet aus, was erst am Ende feststeht.
    fn finish(&mut self) -> Load<()> {
        for later in std::mem::take(&mut self.later) {
            match later {
                Later::FileSpecification(place, dict) => {
                    let associated = self.associated.contains(&dict);
                    let get = |name: &str| if name == "isAssociatedFile" { associated.into() } else { Value::Null };
                    self.checker.check_deferred(Kind::CosFileSpecification, &place, &get)?;
                }
                Later::Content(place, inherited) => {
                    self.checker.check_deferred(Kind::PDContentStream, &place, &|_| inherited.as_str().into())?;
                }
            }
        }
        Ok(())
    }
}

fn too_deep<T>() -> Load<T> {
    bad("Objekte im PDF sind zu tief verschachtelt.")
}

/// Der Prüfkern hat eine Eigenschaft im Modell eingetragen, ermittelt sie aber nicht.
fn missing(name: &str) -> ! {
    unreachable!("Eigenschaft {name} fehlt")
}
