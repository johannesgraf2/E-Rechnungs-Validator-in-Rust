//! XSLT-Muster (`match="//ram:ID[…]"`): Trifft eine Regel auf einen Knoten zu?

use super::ast::{Axis, AxisStep, Expr, NodeTest, Path, Predicate, Step};
use super::eval::{Env, Focus, Frame, frame};
use super::value::{Item, Node};
use crate::xml::{Document, Kind};

/// Verbindung eines Schritts zum Knoten darüber.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// `a/b`
    Parent,
    /// `a//b`
    Ancestor,
}

#[derive(Debug, Clone)]
struct PatternStep {
    link: Link,
    attribute: bool,
    test: NodeTest,
    predicates: Vec<Predicate>,
}

/// Eine Alternative eines Musters; Schritte von links nach rechts.
#[derive(Debug, Clone)]
struct Alternative {
    /// Beginnt mit `/` oder `//`; dann muss über dem ersten Schritt der Dokumentknoten liegen.
    absolute: bool,
    steps: Vec<PatternStep>,
}

/// Muster einer Regel.
#[derive(Debug, Clone)]
pub struct Pattern {
    alternatives: Vec<Alternative>,
    /// So viele Variablenplätze brauchen die Prädikate.
    size: u32,
}

/// Womit die Suche nach passenden Knoten beginnen kann.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Elemente mit diesem Namen.
    Element(u32),
    /// Attribute mit diesem Namen.
    Attribute(u32),
    /// Nur eine vollständige Suche hilft.
    Any,
}

impl Pattern {
    /// Muster aus einem übersetzten Ausdruck.
    pub fn new(expr: Expr, size: u32) -> Result<Pattern, String> {
        let mut alternatives = Vec::new();
        collect(expr, &mut alternatives)?;
        Ok(Pattern { alternatives, size })
    }

    /// Je Alternative der Name, den ein passender Knoten haben muss.
    pub fn targets(&self) -> Vec<Target> {
        self.alternatives
            .iter()
            .map(|a| match a.steps.last() {
                Some(PatternStep { attribute, test: NodeTest::Name(n), .. }) => {
                    if *attribute {
                        Target::Attribute(*n)
                    } else {
                        Target::Element(*n)
                    }
                }
                _ => Target::Any,
            })
            .collect()
    }

    /// Trifft das Muster auf den Knoten zu? Fehler in Prädikaten zählen wie bei Saxon als „nein“.
    pub fn matches<'a>(&'a self, env: &Env<'a>, node: Node) -> bool {
        self.alternatives.iter().any(|a| a.matches(env, node, self.size))
    }
}

fn collect(expr: Expr, out: &mut Vec<Alternative>) -> Result<(), String> {
    match expr {
        Expr::Union(a, b) => {
            collect(*a, out)?;
            collect(*b, out)
        }
        Expr::Root => {
            out.push(Alternative { absolute: true, steps: Vec::new() });
            Ok(())
        }
        // `(a | b)[…]`: Die Bedingung gilt für jede Alternative.
        Expr::Filter(inner, predicates) if !predicates.iter().any(|p| p.positional) => {
            let mut inner_alternatives = Vec::new();
            collect(*inner, &mut inner_alternatives)?;
            for mut a in inner_alternatives {
                let last = a.steps.last_mut().ok_or("nicht unterstütztes Muster")?;
                last.predicates.extend(predicates.iter().cloned());
                out.push(a);
            }
            Ok(())
        }
        Expr::Path(path) => {
            let Path { start, steps } = *path;
            let mut link = Link::Parent;
            let mut converted = Vec::new();
            for step in steps {
                let Step::Axis(AxisStep { axis, test, predicates }) = step else {
                    return Err("nicht unterstützter Schritt im Muster".into());
                };
                match axis {
                    Axis::DescendantOrSelf if test == NodeTest::Node && predicates.is_empty() => {
                        link = Link::Ancestor;
                        continue;
                    }
                    // Der Übersetzer fasst `//a` zu `descendant::a` zusammen.
                    Axis::Descendant => link = Link::Ancestor,
                    Axis::Child | Axis::Attribute => {}
                    _ => return Err(format!("nicht unterstützte Achse {axis:?} im Muster")),
                }
                converted.push(PatternStep { link, attribute: axis == Axis::Attribute, test, predicates });
                link = Link::Parent;
            }
            let mut starts = match start {
                None => vec![Alternative { absolute: false, steps: Vec::new() }],
                Some(e) => {
                    let mut starts = Vec::new();
                    collect(e, &mut starts)?;
                    starts
                }
            };
            for a in &mut starts {
                a.steps.extend(converted.iter().cloned());
            }
            out.append(&mut starts);
            Ok(())
        }
        _ => Err("nicht unterstütztes Muster".into()),
    }
}

impl Alternative {
    fn matches<'a>(&'a self, env: &Env<'a>, node: Node, size: u32) -> bool {
        match self.steps.split_last() {
            None => node.id == Document::ROOT,
            Some((last, before)) => self.step(env, node, last, before, size),
        }
    }

    fn step<'a>(
        &'a self,
        env: &Env<'a>,
        node: Node,
        step: &'a PatternStep,
        before: &'a [PatternStep],
        size: u32,
    ) -> bool {
        let doc = env.doc(node);
        let kind = doc.kind(node.id);
        if (kind == Kind::Attribute) != step.attribute || kind == Kind::Root || env.spend(1).is_err() {
            return false;
        }
        let principal = if step.attribute { Kind::Attribute } else { Kind::Element };
        if !env.test(node, &step.test, principal) {
            return false;
        }
        // Erst der billige Vergleich der Vorfahren, dann die Prädikate.
        let above = |id| Node { doc: node.doc, id };
        let parent = doc.parent(node.id);
        let fits = match before.split_last() {
            None => match (self.absolute, step.link) {
                (false, _) | (true, Link::Ancestor) => true,
                (true, Link::Parent) => parent == Some(Document::ROOT),
            },
            Some((next, rest)) => {
                let mut at = parent;
                loop {
                    let Some(id) = at else { break false };
                    if self.step(env, above(id), next, rest, size) {
                        break true;
                    }
                    if step.link == Link::Parent {
                        break false;
                    }
                    at = doc.parent(id);
                }
            }
        };
        fits && (step.predicates.is_empty() || predicates(env, node, step, size))
    }
}

fn predicates<'a>(env: &Env<'a>, node: Node, step: &'a PatternStep, size: u32) -> bool {
    let focus = Focus::node(node);
    let mut vars: Frame<'a> = frame(size);
    if !step.predicates.iter().any(|p| p.positional) {
        return env.fits(node, &step.predicates, &focus, &mut vars).unwrap_or(false);
    }
    // Die Stelle zählt unter allen Geschwistern, die zum selben Schritt passen.
    let doc = env.doc(node);
    let Some(parent) = doc.parent(node.id) else { return false };
    let principal = if step.attribute { Kind::Attribute } else { Kind::Element };
    let all: Vec<u32> = if step.attribute { doc.attributes(parent).collect() } else { doc.children(parent).collect() };
    if env.spend(all.len()).is_err() {
        return false;
    }
    let mut siblings: Vec<Node> =
        all.into_iter().map(|id| Node { doc: node.doc, id }).filter(|&n| env.test(n, &step.test, principal)).collect();
    for p in &step.predicates {
        let count = siblings.len();
        let mut kept = Vec::new();
        for (i, n) in siblings.into_iter().enumerate() {
            if env.predicate(p, Item::Node(n), i + 1, count, &focus, &mut vars).unwrap_or(false) {
                kept.push(n);
            }
        }
        siblings = kept;
    }
    siblings.contains(&node)
}
