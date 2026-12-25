//! Inhaltsmodelle: welche Kindelemente ein Element enthalten darf und in welcher Reihenfolge.
//!
//! Aus dem Modell des Schemas entsteht ein Automat. Ein Zustand ist die Menge der Stellen im
//! Modell, an denen es weitergehen kann; daraus ergibt sich auch die Liste der erwarteten Elemente
//! in der Fehlermeldung. Wiederholungen wie `maxOccurs="2"` zählt der Automat mit, soweit Xerces
//! das auch tut, denn davon hängt der Wortlaut der Meldung ab.

use std::collections::HashMap;

pub const UNBOUNDED: u32 = u32::MAX;
/// Obergrenze für die Größe eines Automaten.
const MAX_LEAVES: usize = 5000;
/// Obergrenze für Wiederholungen, die ausgeschrieben werden.
const MAX_REPEAT: u32 = 100;
const TOO_MANY: &str = "zu große Anzahl in minOccurs oder maxOccurs";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Process {
    Strict,
    Lax,
    Skip,
}

/// Für welche Namensräume ein Platzhalter gilt; 0 steht für „ohne Namensraum“.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Allowed {
    Any,
    /// Alle außer diesem und „ohne Namensraum“.
    Other(u32),
    List(Vec<u32>),
}

/// Platzhalter für beliebige Elemente oder Attribute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wildcard {
    pub allowed: Allowed,
    pub process: Process,
}

impl Wildcard {
    /// Gilt der Platzhalter für diesen Namensraum? `u32::MAX` steht für einen, den das Schema
    /// nicht kennt.
    pub fn allows(&self, ns: u32) -> bool {
        match &self.allowed {
            Allowed::Any => true,
            Allowed::Other(target) => ns != *target && ns != 0,
            Allowed::List(list) => list.contains(&ns),
        }
    }

    /// Schreibweise in den Meldungen von Xerces, z. B. `WC[##other:"urn:…"]`.
    pub fn display(&self, uris: &[Box<str>]) -> String {
        let uri = |u: &u32| format!("\"{}\"", uris[*u as usize]);
        match &self.allowed {
            Allowed::Any => "WC[##any]".into(),
            Allowed::Other(target) => format!("WC[##other:{}]", uri(target)),
            Allowed::List(list) => format!("WC[{}]", list.iter().map(uri).collect::<Vec<_>>().join(",")),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Term {
    /// Nummer der Elementdeklaration.
    Element(u32),
    Any(Wildcard),
    Sequence(Vec<Particle>),
    Choice(Vec<Particle>),
}

#[derive(Clone, Debug)]
pub struct Particle {
    pub min: u32,
    pub max: u32,
    pub term: Term,
}

/// Element oder Platzhalter an einer Stelle des Modells.
#[derive(Clone, Debug)]
pub enum Leaf {
    Element(u32),
    Any(Wildcard),
}

#[derive(Clone, Debug)]
pub struct Part {
    pub leaf: Leaf,
    pub min: u32,
    pub max: u32,
    /// Ob der Automat diese Wiederholung mitzählt.
    counted: bool,
}

#[derive(Debug)]
struct State {
    /// Bereich in `Model::steps`.
    steps: (u32, u32),
    accepting: bool,
    /// Bestandteil, der sich in diesem Zustand wiederholt und gezählt wird.
    counted: Option<u32>,
}

#[derive(Debug, Default)]
pub struct Model {
    parts: Vec<Part>,
    states: Vec<State>,
    /// Übergänge: Bestandteil und Folgezustand, je Zustand in der Reihenfolge des Schemas.
    steps: Vec<(u32, u32)>,
}

/// Stand der Prüfung innerhalb eines Elements.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cursor {
    state: u32,
    count: u32,
    failed: bool,
}

/// Ergebnis für ein Kindelement: der passende Bestandteil und ob es hier unerwartet kam. Nach dem
/// ersten Fehler wird kein weiterer gemeldet.
pub struct Step {
    pub part: Option<u32>,
    pub unexpected: bool,
}

/// Angaben für die Fehlermeldung.
pub struct Expected {
    pub parts: Vec<u32>,
    /// Gezählter Bestandteil und wie oft er bisher vorkam.
    pub counted: Option<(u32, u32)>,
}

/// Syntaxbaum mit nummerierten Bestandteilen, in dem Wiederholungen schon ausgeschrieben sind.
#[derive(Clone)]
enum Node {
    Leaf(u32),
    Pair(bool, Box<Node>, Box<Node>),
    Optional(Box<Node>),
    ZeroOrMore(Box<Node>),
    OneOrMore(Box<Node>),
}

type Set = Vec<u32>;

/// Vereinigung zweier sortierter Mengen.
fn union(a: &Set, b: &Set) -> Set {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        out.push(a[i].min(b[j]));
        let smallest = out[out.len() - 1];
        i += usize::from(a[i] == smallest);
        j += usize::from(b[j] == smallest);
    }
    out.extend_from_slice(&a[i..]);
    out.extend_from_slice(&b[j..]);
    out
}

/// Prüft beim Laden, ob sich zu diesem Modell ein Automat bauen lässt.
pub fn check(particle: &Particle) -> Result<(), String> {
    if countable(particle) { Ok(()) } else { check_expanded(particle, true) }
}

fn check_expanded(p: &Particle, outside: bool) -> Result<(), String> {
    let (Term::Sequence(parts) | Term::Choice(parts)) = &p.term else {
        // Hier zählt Xerces erst am Ende des Elements und meldet dabei auch Fehler, wo keine sind.
        // In den Schemas für Rechnungen kommt das nicht vor.
        if !is_simple(p.min, p.max) && (outside || matches!(p.term, Term::Any(_))) {
            return Err("begrenzte Wiederholung neben einer wiederholten Gruppe".into());
        }
        return if p.max == UNBOUNDED || p.max <= MAX_REPEAT { Ok(()) } else { Err(TOO_MANY.into()) };
    };
    if p.min > MAX_REPEAT || p.max > MAX_REPEAT && p.max != UNBOUNDED {
        return Err(TOO_MANY.into());
    }
    let once = outside && p.min == 1 && p.max == 1 && (matches!(p.term, Term::Sequence(_)) || parts.len() == 1);
    parts.iter().try_for_each(|part| check_expanded(part, once))
}

/// Wiederholung, die ohne Zählen auskommt: `?`, `*`, `+` oder genau einmal.
fn is_simple(min: u32, max: u32) -> bool {
    min <= 1 && (max == 1 || max == UNBOUNDED)
}

impl Model {
    pub fn build(particle: Option<&Particle>) -> Result<Model, String> {
        let mut builder = Builder { parts: Vec::new(), leaves: Vec::new(), follow: Vec::new() };
        let tree = match particle {
            None => None,
            Some(p) if countable(p) => builder.counting(p),
            Some(p) => builder.expanded(p),
        };
        builder.automaton(tree)
    }

    pub fn part(&self, part: u32) -> &Part {
        &self.parts[part as usize]
    }

    fn steps(&self, state: u32) -> &[(u32, u32)] {
        let (from, to) = self.states[state as usize].steps;
        &self.steps[from as usize..to as usize]
    }

    /// Nächstes Kindelement; `matches` entscheidet, ob ein Bestandteil dazu passt.
    pub fn step(&self, cursor: &mut Cursor, matches: impl Fn(&Part) -> bool) -> Step {
        let anywhere = || (0..self.parts.len() as u32).find(|&p| matches(self.part(p)));
        if cursor.failed {
            return Step { part: anywhere(), unexpected: false };
        }
        let steps = self.steps(cursor.state);
        let mut found = steps.iter().position(|&(p, _)| matches(self.part(p)));
        let counted = self.states[cursor.state as usize].counted;
        if let (Some(i), Some(c)) = (found, counted) {
            let part = self.part(c);
            if steps[i].1 == cursor.state {
                cursor.count += 1;
                if cursor.count > part.max && part.max != UNBOUNDED {
                    // Die Wiederholung ist ausgeschöpft; vielleicht passt ein späterer Bestandteil.
                    found = steps[i + 1..].iter().position(|&(p, _)| matches(self.part(p))).map(|n| i + 1 + n);
                } else {
                    return Step { part: Some(steps[i].0), unexpected: false };
                }
            } else if cursor.count < part.min {
                found = None;
            }
        }
        let Some(i) = found else {
            cursor.failed = true;
            return Step { part: anywhere(), unexpected: true };
        };
        let (part, next) = steps[i];
        if let Some(c) = self.states[next as usize].counted {
            cursor.count = u32::from(c == part);
        }
        cursor.state = next;
        Step { part: Some(part), unexpected: false }
    }

    /// Darf das Element hier enden? Nach einem Fehler wird nicht noch einmal gemeldet.
    pub fn complete(&self, cursor: &Cursor) -> bool {
        let state = &self.states[cursor.state as usize];
        cursor.failed || state.accepting && state.counted.is_none_or(|c| cursor.count >= self.part(c).min)
    }

    /// Was an dieser Stelle kommen dürfte.
    pub fn expected(&self, cursor: &Cursor) -> Expected {
        let counted = self.states[cursor.state as usize].counted;
        let mut parts = Vec::new();
        for &(part, next) in self.steps(cursor.state) {
            if let Some(c) = counted {
                let c = self.part(c);
                let exhausted = next == cursor.state && c.max != UNBOUNDED && cursor.count >= c.max;
                let too_early = next != cursor.state && cursor.count < c.min;
                if exhausted || too_early {
                    continue;
                }
            }
            parts.push(part);
        }
        Expected { parts, counted: counted.map(|c| (c, cursor.count)) }
    }
}

/// Ob Xerces für dieses Modell Zähler verwendet statt Wiederholungen auszuschreiben: nur wenn
/// Gruppen höchstens dann wiederholt werden, wenn sie aus einem einzelnen Bestandteil bestehen.
fn countable(particle: &Particle) -> bool {
    let (Term::Sequence(parts) | Term::Choice(parts)) = &particle.term else { return true };
    if particle.min == 1 && particle.max == 1 {
        return parts.iter().all(countable);
    }
    match parts.as_slice() {
        [] => true,
        [one] => matches!(one.term, Term::Element(_) | Term::Any(_)) && one.min == 1 && one.max == 1,
        _ => false,
    }
}

struct Builder {
    parts: Vec<Part>,
    /// Bestandteil je Stelle.
    leaves: Vec<u32>,
    /// Stellen, die auf eine Stelle folgen können.
    follow: Vec<Set>,
}

impl Builder {
    fn leaf(&mut self, term: &Term, min: u32, max: u32, counted: bool) -> Node {
        let leaf = match term {
            Term::Element(e) => Leaf::Element(*e),
            Term::Any(w) => Leaf::Any(w.clone()),
            _ => unreachable!("Gruppen sind keine Blätter"),
        };
        self.parts.push(Part { leaf, min, max, counted });
        Node::Leaf(self.parts.len() as u32 - 1)
    }

    fn counted_leaf(&mut self, term: &Term, min: u32, max: u32) -> Node {
        let leaf = Box::new(self.leaf(term, min, max, !is_simple(min, max)));
        match (min, max) {
            (1, 1) => *leaf,
            (0, 1) => Node::Optional(leaf),
            (0, _) => Node::ZeroOrMore(leaf),
            _ => Node::OneOrMore(leaf),
        }
    }

    /// Baum mit Zählern.
    fn counting(&mut self, p: &Particle) -> Option<Node> {
        let (Term::Sequence(parts) | Term::Choice(parts)) = &p.term else {
            return Some(self.counted_leaf(&p.term, p.min, p.max));
        };
        if let ([one], false) = (parts.as_slice(), p.min == 1 && p.max == 1) {
            return Some(self.counted_leaf(&one.term, p.min, p.max));
        }
        let choice = matches!(p.term, Term::Choice(_));
        let nodes: Vec<Node> = parts.iter().filter_map(|part| self.counting(part)).collect();
        let optional = choice && nodes.len() < parts.len();
        let node = join(choice, nodes)?;
        Some(if optional { Node::Optional(Box::new(node)) } else { node })
    }

    /// Baum mit ausgeschriebenen Wiederholungen.
    fn expanded(&mut self, p: &Particle) -> Option<Node> {
        let (Term::Sequence(parts) | Term::Choice(parts)) = &p.term else {
            return Some(repeat(self.leaf(&p.term, p.min, p.max, false), p.min, p.max));
        };
        let choice = matches!(p.term, Term::Choice(_));
        let nodes: Vec<Node> = parts.iter().filter_map(|part| self.expanded(part)).collect();
        // Eine Auswahl, von der nur ein Zweig nicht leer ist, darf auch leer bleiben.
        let optional = choice && nodes.len() == 1 && parts.len() > 1;
        let node = join(choice, nodes)?;
        let node = if optional { Node::Optional(Box::new(node)) } else { node };
        Some(repeat(node, p.min, p.max))
    }

    /// Nummeriert die Stellen und bestimmt, was am Anfang, am Ende und hinter jeder Stelle steht.
    /// Ergebnis: darf leer sein, erste Stellen, letzte Stellen.
    fn sets(&mut self, node: &Node) -> Result<(bool, Set, Set), String> {
        Ok(match node {
            Node::Leaf(part) => {
                if self.leaves.len() >= MAX_LEAVES {
                    return Err("Das Inhaltsmodell ist zu groß".into());
                }
                let position = self.leaves.len() as u32;
                self.leaves.push(*part);
                self.follow.push(Vec::new());
                (false, vec![position], vec![position])
            }
            Node::Pair(choice, left, right) => {
                let (left_empty, left_first, left_last) = self.sets(left)?;
                let (right_empty, right_first, right_last) = self.sets(right)?;
                if *choice {
                    (left_empty || right_empty, union(&left_first, &right_first), union(&left_last, &right_last))
                } else {
                    self.connect(&left_last, &right_first);
                    let first = if left_empty { union(&left_first, &right_first) } else { left_first };
                    let last = if right_empty { union(&left_last, &right_last) } else { right_last };
                    (left_empty && right_empty, first, last)
                }
            }
            Node::Optional(inner) => {
                let (_, first, last) = self.sets(inner)?;
                (true, first, last)
            }
            Node::ZeroOrMore(inner) | Node::OneOrMore(inner) => {
                let (empty, first, last) = self.sets(inner)?;
                self.connect(&last, &first);
                (empty || matches!(node, Node::ZeroOrMore(_)), first, last)
            }
        })
    }

    fn connect(&mut self, last: &Set, first: &Set) {
        for &l in last {
            self.follow[l as usize] = union(&self.follow[l as usize], first);
        }
    }

    fn automaton(mut self, tree: Option<Node>) -> Result<Model, String> {
        let (empty, mut start, last) = match &tree {
            None => (true, Vec::new(), Vec::new()),
            Some(tree) => self.sets(tree)?,
        };
        // Das Ende ist eine eigene Stelle hinter allen anderen.
        let end = self.leaves.len() as u32;
        self.connect(&last, &vec![end]);
        if empty {
            start.push(end);
        }
        let mut sets = vec![start];
        let mut known: HashMap<Set, u32> = HashMap::new();
        let mut of_leaf: Vec<Option<u32>> = vec![None; self.leaves.len()];
        let mut model = Model { parts: self.parts, ..Model::default() };
        let mut state = 0;
        while state < sets.len() {
            let set = std::mem::take(&mut sets[state]);
            let from = model.steps.len();
            // Stellen desselben Bestandteils gehören zu einem Übergang.
            let mut by_part: Vec<(u32, Vec<u32>)> = Vec::new();
            for &position in set.iter().filter(|&&p| p != end) {
                let part = self.leaves[position as usize];
                match by_part.iter_mut().find(|(p, _)| *p == part) {
                    Some((_, positions)) => positions.push(position),
                    None => by_part.push((part, vec![position])),
                }
            }
            by_part.sort_unstable_by_key(|(part, _)| *part);
            for (part, positions) in by_part {
                let single = (positions.len() == 1).then_some(positions[0] as usize);
                let next = match single.and_then(|p| of_leaf[p]) {
                    Some(next) => next,
                    None => {
                        let target = positions.iter().fold(Vec::new(), |set, &p| union(&set, &self.follow[p as usize]));
                        let next = *known.entry(target).or_insert_with_key(|target| {
                            sets.push(target.clone());
                            sets.len() as u32 - 1
                        });
                        if let Some(p) = single {
                            of_leaf[p] = Some(next);
                        }
                        next
                    }
                };
                model.steps.push((part, next));
            }
            let steps = (from as u32, model.steps.len() as u32);
            let looping = model.steps[from..].iter().find(|&&(_, next)| next as usize == state);
            let counted = looping.map(|&(part, _)| part).filter(|&part| model.parts[part as usize].counted);
            model.states.push(State { steps, accepting: set.last() == Some(&end), counted });
            state += 1;
        }
        Ok(model)
    }
}

fn join(choice: bool, nodes: Vec<Node>) -> Option<Node> {
    nodes.into_iter().reduce(|left, right| Node::Pair(choice, Box::new(left), Box::new(right)))
}

/// Schreibt `{min,max}` aus; die Größe hat [`check`] geprüft.
fn repeat(node: Node, min: u32, max: u32) -> Node {
    let boxed = |n: &Node| Box::new(n.clone());
    match (min, max) {
        (1, 1) => node,
        (0, 1) => Node::Optional(Box::new(node)),
        (0, UNBOUNDED) => Node::ZeroOrMore(Box::new(node)),
        (1, UNBOUNDED) => Node::OneOrMore(Box::new(node)),
        _ => {
            let mut all: Vec<Node> = Vec::new();
            if max == UNBOUNDED {
                all.extend((1..min).map(|_| node.clone()));
                all.push(Node::OneOrMore(boxed(&node)));
            } else {
                all.extend((0..min).map(|_| node.clone()));
                all.extend((min..max).map(|_| Node::Optional(boxed(&node))));
            }
            join(false, all).expect("mindestens eine Wiederholung")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(id: u32, min: u32, max: u32) -> Particle {
        Particle { min, max, term: Term::Element(id) }
    }

    fn sequence(parts: Vec<Particle>) -> Particle {
        Particle { min: 1, max: 1, term: Term::Sequence(parts) }
    }

    /// Läuft über die Elemente; Ergebnis: Stelle des ersten Fehlers und ob das Ende erlaubt ist.
    fn run(model: &Model, input: &[u32]) -> (Option<usize>, bool) {
        let mut cursor = Cursor::default();
        for (i, name) in input.iter().enumerate() {
            let step = model.step(&mut cursor, |p| matches!(p.leaf, Leaf::Element(e) if e == *name));
            if step.unexpected {
                return (Some(i), false);
            }
        }
        (None, model.complete(&cursor))
    }

    #[test]
    fn folge_mit_optionalen_teilen() {
        let model = Model::build(Some(&sequence(vec![element(1, 0, 1), element(2, 1, 1), element(3, 0, UNBOUNDED)])));
        let model = model.unwrap();
        assert_eq!(run(&model, &[1, 2, 3, 3]), (None, true));
        assert_eq!(run(&model, &[2]), (None, true));
        assert_eq!(run(&model, &[1]), (None, false));
        assert_eq!(run(&model, &[1, 1]), (Some(1), false));
        assert_eq!(run(&model, &[2, 1]), (Some(1), false));
        assert_eq!(model.expected(&Cursor::default()).parts, [0, 1]);
    }

    #[test]
    fn zaehlt_wiederholungen() {
        let model = Model::build(Some(&sequence(vec![element(1, 2, 3), element(2, 0, 1)]))).unwrap();
        assert_eq!(run(&model, &[1]), (None, false));
        assert_eq!(run(&model, &[1, 1]), (None, true));
        assert_eq!(run(&model, &[1, 1, 1, 2]), (None, true));
        assert_eq!(run(&model, &[1, 1, 1, 1]), (Some(3), false));
        assert_eq!(run(&model, &[1, 2]), (Some(1), false));
    }

    #[test]
    fn wiederholte_gruppen() {
        let choice = Particle { min: 0, max: 2, term: Term::Choice(vec![element(1, 1, 1), element(2, 1, 2)]) };
        let model = Model::build(Some(&sequence(vec![choice, element(3, 1, 1)]))).unwrap();
        assert_eq!(run(&model, &[3]), (None, true));
        assert_eq!(run(&model, &[1, 2, 3]), (None, true));
        assert_eq!(run(&model, &[2, 2, 1, 3]), (None, true));
        assert_eq!(run(&model, &[1, 1, 1]), (Some(2), false));
    }

    #[test]
    fn leeres_modell() {
        let model = Model::build(None).unwrap();
        assert_eq!(run(&model, &[]), (None, true));
        assert_eq!(run(&model, &[1]), (Some(0), false));
    }

    #[test]
    fn grenzen() {
        let repeated = |max| Particle { min: 0, max, term: Term::Sequence(vec![element(1, 1, 1), element(2, 1, 1)]) };
        assert!(check(&repeated(5000)).is_err());
        assert!(check(&repeated(5)).is_ok());
        assert!(check(&element(1, 0, 100_000)).is_ok());
        assert!(check(&sequence(vec![repeated(5), element(3, 0, UNBOUNDED)])).is_ok());
        assert!(check(&sequence(vec![repeated(5), element(3, 0, 2)])).is_err());
    }
}
