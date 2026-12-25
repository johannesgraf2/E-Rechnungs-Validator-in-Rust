//! Wertet die Regeln für einzelne Objekte aus und merkt sich die Verstöße.

use super::expr::Value;
use super::model::Kind;
use super::profile::Profile;
use crate::Load;
use crate::pdf::{File, Key};
use std::fmt::Write;

/// Mehr Verstöße gegen eine Regel helfen niemandem; gezählt werden sie trotzdem.
const MAX_FAILURES: usize = 100;

/// So viele Schritte (siehe [`File::spend`]) dauert es ungefähr, ein Objekt zu prüfen.
const STEPS: usize = 10;

pub(super) struct Checker<'p> {
    file: &'p File<'p>,
    profile: &'p Profile,
    variables: Vec<Value<'static>>,
    place: Vec<Step>,
    pub tallies: Vec<Tally>,
    pub failures: Vec<Failure>,
    /// Alle geprüften Objekte mit ihren Eigenschaften, falls gewünscht.
    pub trace: Option<String>,
}

/// Wie oft eine Regel eingehalten und wie oft sie verletzt ist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub passed: usize,
    pub failed: usize,
}

/// Verstoß gegen eine Regel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// Nummer der Regel im Profil.
    pub rule: usize,
    /// Weg zum Objekt, z. B. `root/document[0]/pages[0](4 0 obj PDPage)`.
    pub place: String,
    pub message: String,
}

/// Schritt auf dem Weg zu einem Objekt.
struct Step {
    link: &'static str,
    index: usize,
    label: Label,
}

/// Kennung eines Objekts, soweit es eine hat.
#[derive(Clone, Debug)]
pub(super) enum Label {
    None,
    Number(Key),
    Object(Key, &'static str),
    Text(String),
}

impl<'p> Checker<'p> {
    pub fn new(file: &'p File<'p>, profile: &'p Profile) -> Load<Checker<'p>> {
        let mut variables = Vec::new();
        for variable in &profile.variables {
            variables.push(variable.start.eval(&|_| Value::Null)?.into_owned());
        }
        let tallies = vec![Tally::default(); profile.rules.len()];
        Ok(Checker { file, profile, variables, place: Vec::new(), tallies, failures: Vec::new(), trace: None })
    }

    /// So viele Schritte ist das aktuelle Objekt vom Anfang entfernt.
    pub fn depth(&self) -> usize {
        self.place.len()
    }

    pub fn enter(&mut self, link: &'static str, index: usize, label: Label) {
        self.place.push(Step { link, index, label });
    }

    pub fn leave(&mut self) {
        self.place.pop();
    }

    /// Prüft ein Objekt. `get` liefert seine Eigenschaften.
    pub fn check<'v>(&mut self, kind: Kind, get: &dyn Fn(&str) -> Value<'v>) -> Load<()>
    where
        'p: 'v,
    {
        self.run(kind, false, None, get)
    }

    /// Prüft die Regeln, die erst am Ende an die Reihe kommen; `place` nennt das Objekt.
    pub fn check_deferred<'v>(&mut self, kind: Kind, place: &str, get: &dyn Fn(&str) -> Value<'v>) -> Load<()>
    where
        'p: 'v,
    {
        self.run(kind, true, Some(place), get)
    }

    fn run<'v>(&mut self, kind: Kind, deferred: bool, place: Option<&str>, get: &dyn Fn(&str) -> Value<'v>) -> Load<()>
    where
        'p: 'v,
    {
        let (file, profile) = (self.file, self.profile);
        file.spend(STEPS)?;
        if let Some(trace) = &mut self.trace {
            // Schreiben in einen Text schlägt nie fehl.
            let _ = write!(trace, "{}\t{}", place.map_or_else(|| describe(&self.place), String::from), kind.name());
            for name in kind.line().flat_map(|kind| kind.own_properties()) {
                let _ = match get(name) {
                    Value::Text(text) => write!(trace, "\t{name}={text:?}"),
                    value => write!(trace, "\t{name}={value}"),
                };
            }
            trace.push('\n');
        }
        if cfg!(debug_assertions) {
            // Passt die Tabelle im Modell zu dem, was hier ankommt? Sonst bricht der Test ab.
            kind.line().flat_map(|kind| kind.own_properties()).for_each(|name| drop(get(name)));
        }
        let variables = &self.variables;
        let get = |name: &str| {
            if let Some(i) = profile.variables.iter().position(|v| v.name == name) {
                return variables[i].clone();
            }
            let value = get(name);
            if let Value::Text(text) = &value {
                // Ist die Arbeit zu viel, fällt das beim nächsten Objekt auf.
                let _ = file.spend(text.len() / 4);
            }
            value
        };
        for &index in profile.rules_for(kind) {
            let rule = &profile.rules[index];
            if rule.deferred != deferred {
                continue;
            }
            if rule.test.eval(&get)?.holds() {
                self.tallies[index].passed += 1;
            } else {
                self.tallies[index].failed += 1;
                if self.tallies[index].failed <= MAX_FAILURES {
                    let place = place.map_or_else(|| describe(&self.place), String::from);
                    let message = rule.text(&get)?;
                    file.store(place.len() + message.len())?;
                    self.failures.push(Failure { rule: index, place, message });
                }
            }
        }
        if !deferred {
            let mut changed = Vec::new();
            for (i, variable) in profile.variables.iter().enumerate() {
                if variable.kind == kind {
                    changed.push((i, variable.value.eval(&get)?.into_owned()));
                }
            }
            changed.into_iter().for_each(|(i, value)| self.variables[i] = value);
        }
        Ok(())
    }

    /// Weg zum aktuellen Objekt.
    pub fn place(&self) -> Load<String> {
        let place = describe(&self.place);
        self.file.store(place.len())?;
        Ok(place)
    }
}

fn describe(steps: &[Step]) -> String {
    let mut place = String::from("root");
    for Step { link, index, label } in steps {
        // Schreiben in einen Text schlägt nie fehl.
        let _ = write!(place, "/{link}[{index}]");
        let _ = match label {
            Label::None => Ok(()),
            Label::Number(key) => write!(place, "({key})"),
            Label::Object(key, kind) => write!(place, "({key} obj {kind})"),
            Label::Text(text) => write!(place, "({text:.200})"),
        };
    }
    place
}
