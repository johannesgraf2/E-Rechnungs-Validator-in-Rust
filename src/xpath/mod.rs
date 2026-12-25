//! XPath 2.0 in dem Umfang, den die offiziellen Regeldateien nutzen.
//!
//! Ausdrücke werden einmal übersetzt ([`parse`]) und dann beliebig oft ausgewertet ([`eval`]).
//! Gerechnet wird wie in Saxon, dem Prozessor hinter KoSIT-Validator und Mustang.

pub mod ast;
pub mod eval;
pub mod functions;
pub mod parse;
pub mod pattern;
pub mod regex;
pub mod value;

#[cfg(test)]
mod tests;

use crate::xml::Document;
use eval::{Bound, Env, Focus, frame};
use std::collections::HashMap;
use value::{Res, Value};

/// Einzelner Ausdruck, ausgewertet am Dokumentknoten.
#[derive(Debug)]
pub struct Query {
    expr: ast::Expr,
    names: parse::Names,
    size: u32,
}

impl Query {
    /// Übersetzt den Ausdruck; `namespaces` nennt zu jedem Präfix den Namensraum.
    pub fn new(text: &str, namespaces: &[(String, String)]) -> Result<Query, String> {
        let mut names = parse::Names::default();
        let mut locals = parse::Locals::default();
        let mut statics = parse::Static {
            names: &mut names,
            namespaces,
            default_ns: "",
            globals: &HashMap::new(),
            conditions: &[],
            functions: &HashMap::new(),
        };
        let expr = parse::parse(text, &mut statics, &mut locals)?;
        Ok(Query { expr, names, size: locals.size })
    }

    /// Wahrheitswert des Ergebnisses.
    pub fn test(&self, doc: &Document) -> Res<bool> {
        let env = self.env(doc);
        env.finish(env.ebv(&self.expr, &Focus::root(), &mut frame(self.size)))
    }

    /// Alle Werte des Ergebnisses.
    pub fn eval<'a>(&'a self, doc: &'a Document) -> Res<Value<'a>> {
        let env = self.env(doc);
        env.finish(env.eval(&self.expr, &Focus::root(), &mut frame(self.size)))
    }

    fn env<'a>(&self, doc: &'a Document) -> Env<'a> {
        Env::new(vec![Bound::new(doc, &self.names)], &[], &[], &[])
    }
}
