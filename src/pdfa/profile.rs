//! Lädt Prüfprofile von veraPDF: Regeln für PDF/A in XML.

use super::expr::{Expr, Value};
use super::model::Kind;
use crate::xml::{Document, NodeId, collapse};
use crate::{Load, LoadError, bad};

const NAMESPACE: &str = "http://www.verapdf.org/ValidationProfile";
/// So nennen die Profile die Norm [`super::STANDARD`].
const SPECIFICATION: &str = "ISO_19005_3";

pub struct Profile {
    pub rules: Vec<Rule>,
    pub(super) variables: Vec<Variable>,
    /// Regeln je Art, auch die der Oberarten.
    by_kind: Vec<Vec<usize>>,
}

/// Eine Regel: Bedingung, die jedes Objekt einer Art erfüllen muss.
pub struct Rule {
    /// Abschnitt der Norm, z. B. `6.2.11.4.1`.
    pub clause: String,
    /// Nummer der Prüfung zu diesem Abschnitt.
    pub number: u32,
    pub description: String,
    /// Die Bedingung, wie sie im Profil steht.
    pub condition: String,
    pub(super) kind: Kind,
    pub(super) test: Expr,
    /// Lässt sich die Bedingung erst beurteilen, wenn alles gelesen ist?
    pub(super) deferred: bool,
    /// Meldung mit den Platzhaltern `%1`, `%2` usw.
    message: String,
    arguments: Vec<Expr>,
}

/// Wert, den sich die Prüfung von Objekt zu Objekt merkt.
pub(super) struct Variable {
    pub name: String,
    pub kind: Kind,
    pub start: Expr,
    pub value: Expr,
}

impl Profile {
    pub fn load(xml: &[u8]) -> Load<Profile> {
        let doc = Document::parse(xml).map_err(|e| LoadError(e.to_string()))?;
        let reader = Reader(&doc);
        let root = doc.root_element();
        if (doc.namespace(root), doc.local_name(root)) != (NAMESPACE, "profile") {
            return bad("Die Datei ist kein Prüfprofil für PDF/A.");
        }
        let (mut rules, mut variables) = (Vec::new(), Vec::new());
        for (name, id) in reader.children(root)? {
            match name {
                "details" | "hash" => {}
                "variables" => {
                    for (_, id) in reader.children(id)? {
                        variables.push(reader.variable(id)?);
                    }
                }
                "rules" => {
                    for (_, id) in reader.children(id)? {
                        rules.push(reader.rule(id)?);
                    }
                }
                _ => return bad(format!("Unbekannt im Prüfprofil: {name}")),
            }
        }
        if rules.is_empty() {
            return bad("Das Prüfprofil enthält keine Regel.");
        }
        let known = |kind: Kind, name: &str| kind.has(name) || variables.iter().any(|v: &Variable| v.name == name);
        let expressions = rules.iter().flat_map(|r: &Rule| r.arguments.iter().chain([&r.test]).map(|e| (r.kind, e)));
        let expressions = expressions.chain(variables.iter().flat_map(|v| [(v.kind, &v.value), (v.kind, &v.start)]));
        for (kind, expr) in expressions {
            if let Some(name) = expr.names().into_iter().find(|name| !known(kind, name)) {
                return bad(format!(
                    "Das Prüfprofil braucht {name} von {}; das ermittelt der Prüfkern nicht.",
                    kind.name()
                ));
            }
        }
        let rules_for = |kind: Kind| (0..rules.len()).filter(|&i| kind.line().any(|k| k == rules[i].kind)).collect();
        let by_kind = Kind::ALL.iter().map(|&kind| rules_for(kind)).collect();
        Ok(Profile { rules, variables, by_kind })
    }

    /// Nummern der Regeln für eine Art.
    pub(super) fn rules_for(&self, kind: Kind) -> &[usize] {
        &self.by_kind[kind as usize]
    }
}

impl Rule {
    /// Art der Objekte, für die die Regel gilt, z. B. `PDPage`.
    pub fn object(&self) -> &'static str {
        self.kind.name()
    }

    /// Meldung mit den Werten eines Objekts.
    pub(super) fn text<'v>(&'v self, get: &dyn Fn(&str) -> Value<'v>) -> Load<String> {
        // Steht auch in einem Wert `%1`, ist das kein Platzhalter.
        let mut parts = self.message.split('%');
        let mut text = String::from(parts.next().unwrap_or_default());
        for part in parts {
            let digits = part.len() - part.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let (number, rest) = part.split_at(digits);
            match number.parse::<usize>().ok().and_then(|number| self.arguments.get(number.checked_sub(1)?)) {
                Some(argument) => text += &argument.eval(get)?.to_string(),
                None => text.extend(["%", number]),
            }
            text += rest;
        }
        Ok(text)
    }
}

struct Reader<'d>(&'d Document);

impl<'d> Reader<'d> {
    fn children(&self, id: NodeId) -> Load<Vec<(&'d str, NodeId)>> {
        let doc = self.0;
        let named = |id| match doc.namespace(id) {
            NAMESPACE => Ok((doc.local_name(id), id)),
            _ => bad(format!("Unbekannt im Prüfprofil: {}", doc.raw_name(id))),
        };
        doc.child_elements(id).map(named).collect()
    }

    fn text(&self, id: NodeId) -> String {
        collapse(&self.0.string_value(id)).into()
    }

    fn attribute(&self, id: NodeId, name: &str) -> Load<&'d str> {
        let missing = || LoadError(format!("Im Prüfprofil fehlt das Attribut {name} an {}", self.0.raw_name(id)));
        self.0.attr(id, name).ok_or_else(missing)
    }

    fn kind(&self, id: NodeId) -> Load<Kind> {
        let name = self.attribute(id, "object")?;
        let unknown = || LoadError(format!("Das Prüfprofil braucht {name}; das ermittelt der Prüfkern nicht."));
        Kind::named(name).ok_or_else(unknown)
    }

    fn rule(&self, id: NodeId) -> Load<Rule> {
        let kind = self.kind(id)?;
        let deferred = self.0.attr(id, "deferred") == Some("true");
        let (mut clause, mut number, mut test) = (String::new(), 0, None);
        let (mut description, mut condition, mut message) = (String::new(), String::new(), String::new());
        let mut arguments = Vec::new();
        for (name, id) in self.children(id)? {
            match name {
                "id" => {
                    let standard = self.attribute(id, "specification")?;
                    if standard != SPECIFICATION {
                        return bad(format!("Das Prüfprofil gilt für {standard}; bekannt ist nur {SPECIFICATION}."));
                    }
                    clause = self.attribute(id, "clause")?.into();
                    number = self.attribute(id, "testNumber")?.parse().unwrap_or(0);
                }
                "description" => description = self.text(id),
                "test" => {
                    condition = self.text(id);
                    test = Some(Expr::parse(&condition)?);
                }
                "error" => {
                    for (name, id) in self.children(id)? {
                        match name {
                            "message" => message = self.text(id),
                            "arguments" => {
                                for (_, id) in self.children(id)? {
                                    arguments.push(Expr::parse(&self.text(id))?);
                                }
                            }
                            _ => return bad(format!("Unbekannt im Prüfprofil: {name}")),
                        }
                    }
                }
                "references" => {}
                _ => return bad(format!("Unbekannt im Prüfprofil: {name}")),
            }
        }
        match test {
            Some(test) if !clause.is_empty() => {
                Ok(Rule { clause, number, description, condition, kind, test, deferred, message, arguments })
            }
            _ => bad("Im Prüfprofil ist eine Regel unvollständig."),
        }
    }

    fn variable(&self, id: NodeId) -> Load<Variable> {
        let part = |wanted: &str| {
            let found = self.children(id)?.into_iter().find(|(name, _)| *name == wanted);
            found.map_or_else(|| bad("Im Prüfprofil ist eine Variable unvollständig."), |(_, id)| Ok(self.text(id)))
        };
        Ok(Variable {
            name: self.attribute(id, "name")?.into(),
            kind: self.kind(id)?,
            start: Expr::parse(&part("defaultValue")?)?,
            value: Expr::parse(&part("value")?)?,
        })
    }
}
