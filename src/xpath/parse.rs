//! Übersetzer für XPath 2.0 (der Umfang, den die Regeldateien brauchen).
//!
//! Alles, was nicht unterstützt wird, ist hier schon ein Fehler. So kann keine Regel unbemerkt
//! ausfallen.

use super::ast::{
    Arith, Atomic, Axis, AxisStep, Cmp, Expr, ItemType, NodeCmp, NodeTest, Occurs, Path, Predicate, SeqType, Step,
};
use super::functions::{self, Func};
use super::regex::{Flavor, compile};
use crate::decimal::Decimal;
use crate::xml::{is_name_char, is_name_start};
use std::collections::HashMap;

pub const FN_NS: &str = "http://www.w3.org/2005/xpath-functions";
pub const XS_NS: &str = "http://www.w3.org/2001/XMLSchema";

/// Alle Namen, nach denen die Ausdrücke einer Regeldatei fragen.
#[derive(Debug, Default, Clone)]
pub struct Names {
    list: Vec<(Box<str>, Box<str>)>,
    index: HashMap<(Box<str>, Box<str>), u32>,
}

impl Names {
    pub fn id(&mut self, ns: &str, local: &str) -> u32 {
        let key = (Box::from(ns), Box::from(local));
        if let Some(&id) = self.index.get(&key) {
            return id;
        }
        let id = self.list.len() as u32;
        self.list.push(key.clone());
        self.index.insert(key, id);
        id
    }

    /// Namensraum und lokaler Name in der Reihenfolge ihrer Nummern.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.list.iter().map(|(ns, local)| (&**ns, &**local))
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

/// Lokale Variablen mit festen Plätzen.
#[derive(Debug, Default, Clone)]
pub struct Locals {
    names: Vec<(Box<str>, u32)>,
    /// So viele Plätze braucht die Regel oder Funktion insgesamt.
    pub size: u32,
}

impl Locals {
    /// Neue Variable; eine gleichnamige ältere wird verdeckt.
    pub fn declare(&mut self, name: &str) -> u32 {
        let slot = self.size;
        self.size += 1;
        self.names.push((name.into(), slot));
        slot
    }

    pub fn find(&self, name: &str) -> Option<u32> {
        self.names.iter().rev().find(|(n, _)| &**n == name).map(|&(_, slot)| slot)
    }

    pub fn mark(&self) -> usize {
        self.names.len()
    }

    /// Variablen ab der Marke gelten nicht mehr; ihre Plätze bleiben belegt.
    pub fn forget(&mut self, mark: usize) {
        self.names.truncate(mark);
    }
}

/// Umgebung, in der ein Ausdruck übersetzt wird.
pub struct Static<'s> {
    pub names: &'s mut Names,
    /// Präfix → Namensraum.
    pub namespaces: &'s [(String, String)],
    /// Namensraum für Elementnamen ohne Präfix.
    pub default_ns: &'s str,
    pub globals: &'s HashMap<Box<str>, u32>,
    /// Je globaler Variable: Ist ihr Wert sicher ein Wahrheitswert?
    pub conditions: &'s [bool],
    /// (Namensraum, Name, Zahl der Argumente) → Nummer der Funktion.
    pub functions: &'s HashMap<(Box<str>, Box<str>, u32), u32>,
}

/// Übersetzt einen Ausdruck.
pub fn parse(text: &str, statics: &mut Static<'_>, locals: &mut Locals) -> Result<Expr, String> {
    let tokens = tokenize(text).map_err(|e| format!("{e} in \"{text}\""))?;
    let mut parser = Parser { tokens, pos: 0, statics, locals };
    let result = parser.expr().and_then(|e| parser.expect(&Tok::End).map(|()| e));
    result.map_err(|e| format!("{e} in \"{text}\""))
}

/// Feste reguläre Ausdrücke müssen sich übersetzen lassen, sonst fiele die Regel erst bei der
/// Prüfung einer Rechnung aus.
fn check_regex(func: Func, args: &[Expr]) -> Result<(), String> {
    let flags = match func {
        Func::Matches | Func::Tokenize => args.get(2),
        Func::Replace => args.get(3),
        _ => return Ok(()),
    };
    match (&args[1], flags) {
        (Expr::Str(pattern), None) => compile(pattern, "", Flavor::XPath),
        (Expr::Str(pattern), Some(Expr::Str(flags))) => compile(pattern, flags, Flavor::XPath),
        _ => return Ok(()),
    }
    .map(|_| ())
    .map_err(|e| e.message)
}

/// Übersetzt einen Sequenztyp wie `xs:string?`.
pub fn parse_type(text: &str, statics: &mut Static<'_>) -> Result<SeqType, String> {
    let tokens = tokenize(text)?;
    let mut locals = Locals::default();
    let mut parser = Parser { tokens, pos: 0, statics, locals: &mut locals };
    let result = parser.seq_type().and_then(|t| parser.expect(&Tok::End).map(|()| t));
    result.map_err(|e| format!("{e} im Typ \"{text}\""))
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// Name mit Präfix (leer, wenn keines angegeben ist).
    Name(Box<str>, Box<str>),
    /// `p:*`
    PrefixWild(Box<str>),
    /// `*:n`
    LocalWild(Box<str>),
    Var(Box<str>),
    Str(Box<str>),
    Int(Decimal),
    Dec(Decimal),
    Dbl(f64),
    /// Operator oder Satzzeichen.
    Sym(&'static str),
    End,
}

const SYMBOLS: [&str; 26] = [
    "<<", "<=", ">>", ">=", "!=", "::", "//", "..", "(", ")", "[", "]", ",", "/", "|", "=", "<", ">", "+", "-", "*",
    "@", ".", "?", "{", "}",
];

fn tokenize(text: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let mut rest = text;
    'outer: loop {
        rest = rest.trim_start_matches([' ', '\t', '\n', '\r']);
        let Some(c) = rest.chars().next() else { break };
        if rest.starts_with("(:") {
            rest = skip_comment(rest)?;
            continue;
        }
        if c == '"' || c == '\'' {
            let mut value = String::new();
            let mut body = &rest[1..];
            loop {
                let end = body.find(c).ok_or("nicht abgeschlossener Text")?;
                value.push_str(&body[..end]);
                body = &body[end + 1..];
                // Verdoppelte Anführungszeichen stehen für eines.
                match body.strip_prefix(c) {
                    Some(more) => {
                        value.push(c);
                        body = more;
                    }
                    None => break,
                }
            }
            out.push(Tok::Str(value.into()));
            rest = body;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && rest[1..].starts_with(|d: char| d.is_ascii_digit())) {
            let len = number_len(rest);
            let (number, after) = rest.split_at(len);
            if after.starts_with(is_name_start) {
                return Err(format!("nach der Zahl {number} fehlt ein Leerzeichen"));
            }
            out.push(if number.contains(['e', 'E']) {
                Tok::Dbl(number.parse().map_err(|_| format!("ungültige Zahl {number}"))?)
            } else {
                let value =
                    Decimal::parse(number).map_err(|e| e.0)?.ok_or_else(|| format!("ungültige Zahl {number}"))?;
                if number.contains('.') { Tok::Dec(value) } else { Tok::Int(value) }
            });
            rest = after;
            continue;
        }
        if c == '$' {
            let (name, after) = qname(rest[1..].trim_start()).ok_or("nach $ fehlt der Name")?;
            out.push(Tok::Var(name.into()));
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix("*:") {
            let len = ncname_len(after);
            if len > 0 {
                out.push(Tok::LocalWild(after[..len].into()));
                rest = &after[len..];
                continue;
            }
        }
        if is_name_start(c) {
            let len = ncname_len(rest);
            let (first, after) = rest.split_at(len);
            if let Some(tail) = after.strip_prefix(':')
                && !tail.starts_with(':')
            {
                if let Some(end) = tail.strip_prefix('*') {
                    out.push(Tok::PrefixWild(first.into()));
                    rest = end;
                    continue;
                }
                let local = ncname_len(tail);
                if local > 0 {
                    out.push(Tok::Name(first.into(), tail[..local].into()));
                    rest = &tail[local..];
                    continue;
                }
            }
            out.push(Tok::Name("".into(), first.into()));
            rest = after;
            continue;
        }
        for s in SYMBOLS {
            if let Some(after) = rest.strip_prefix(s) {
                out.push(Tok::Sym(s));
                rest = after;
                continue 'outer;
            }
        }
        return Err(format!("unerwartetes Zeichen \"{c}\""));
    }
    out.push(Tok::End);
    Ok(out)
}

fn skip_comment(text: &str) -> Result<&str, String> {
    let mut depth = 0;
    let mut rest = text;
    loop {
        if let Some(r) = rest.strip_prefix("(:") {
            depth += 1;
            rest = r;
        } else if let Some(r) = rest.strip_prefix(":)") {
            depth -= 1;
            rest = r;
            if depth == 0 {
                return Ok(rest);
            }
        } else {
            let mut chars = rest.chars();
            chars.next().ok_or("nicht abgeschlossener Kommentar")?;
            rest = chars.as_str();
        }
    }
}

fn number_len(text: &str) -> usize {
    let b = text.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut len = digits(0);
    if b.get(len) == Some(&b'.') && b.get(len + 1) != Some(&b'.') {
        len += 1 + digits(len + 1);
    }
    if matches!(b.get(len), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(len + 1), Some(b'+' | b'-')));
        let exponent = digits((len + 1 + sign).min(b.len()));
        if exponent > 0 {
            len += 1 + sign + exponent;
        }
    }
    len
}

fn ncname_len(text: &str) -> usize {
    if !text.starts_with(is_name_start) {
        return 0;
    }
    text.find(|c| !is_name_char(c)).unwrap_or(text.len())
}

/// `präfix:name` oder `name` am Anfang des Texts.
fn qname(text: &str) -> Option<(&str, &str)> {
    let mut len = ncname_len(text);
    if len == 0 {
        return None;
    }
    if let Some(tail) = text[len..].strip_prefix(':') {
        len += match ncname_len(tail) {
            0 => 0,
            local => 1 + local,
        };
    }
    Some(text.split_at(len))
}

type Part<T> = Result<T, String>;

struct Parser<'p, 's> {
    tokens: Vec<Tok>,
    pos: usize,
    statics: &'p mut Static<'s>,
    locals: &'p mut Locals,
}

impl Parser<'_, '_> {
    fn peek(&self) -> &Tok {
        &self.tokens[self.pos]
    }

    fn peek_at(&self, offset: usize) -> &Tok {
        self.tokens.get(self.pos + offset).unwrap_or(&Tok::End)
    }

    fn next(&mut self) -> Tok {
        let tok = self.tokens[self.pos].clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn sym(&mut self, s: &str) -> bool {
        let hit = matches!(self.peek(), Tok::Sym(t) if *t == s);
        if hit {
            self.pos += 1;
        }
        hit
    }

    fn need(&mut self, s: &str) -> Part<()> {
        if self.sym(s) { Ok(()) } else { Err(format!("\"{s}\" erwartet statt {}", describe(self.peek()))) }
    }

    fn expect(&mut self, tok: &Tok) -> Part<()> {
        if self.peek() == tok { Ok(()) } else { Err(format!("unerwartet: {}", describe(self.peek()))) }
    }

    fn is_word(&self, offset: usize, word: &str) -> bool {
        matches!(self.peek_at(offset), Tok::Name(p, l) if p.is_empty() && &**l == word)
    }

    fn word(&mut self, word: &str) -> bool {
        let hit = self.is_word(0, word);
        if hit {
            self.pos += 1;
        }
        hit
    }

    fn need_word(&mut self, word: &str) -> Part<()> {
        if self.word(word) { Ok(()) } else { Err(format!("\"{word}\" erwartet statt {}", describe(self.peek()))) }
    }

    fn expr(&mut self) -> Part<Expr> {
        let first = self.single()?;
        if !matches!(self.peek(), Tok::Sym(",")) {
            return Ok(first);
        }
        let mut list = vec![first];
        while self.sym(",") {
            list.push(self.single()?);
        }
        Ok(Expr::Seq(list))
    }

    fn single(&mut self) -> Part<Expr> {
        let var_next = matches!(self.peek_at(1), Tok::Var(_));
        if var_next && self.word("for") {
            return self.binding(&|slot, seq, body| Expr::For(slot, seq, body), "return");
        }
        if var_next && self.word("some") {
            return self.binding(&|slot, seq, body| Expr::Some(slot, seq, body), "satisfies");
        }
        if var_next && self.word("every") {
            return self.binding(&|slot, seq, body| Expr::Every(slot, seq, body), "satisfies");
        }
        if matches!(self.peek_at(1), Tok::Sym("(")) && self.word("if") {
            self.need("(")?;
            let cond = self.expr()?;
            self.need(")")?;
            self.need_word("then")?;
            let yes = self.single()?;
            self.need_word("else")?;
            let no = self.single()?;
            return Ok(Expr::If(Box::new([cond, yes, no])));
        }
        self.or()
    }

    /// `for $a in …, $b in … return …` und dasselbe mit `some`/`every … satisfies`.
    fn binding(&mut self, make: &dyn Fn(u32, Box<Expr>, Box<Expr>) -> Expr, end: &str) -> Part<Expr> {
        let mark = self.locals.mark();
        let mut bindings = Vec::new();
        loop {
            let Tok::Var(name) = self.next() else { return Err("Variable erwartet".into()) };
            self.need_word("in")?;
            let seq = self.single()?;
            bindings.push((self.locals.declare(&name), seq));
            if !self.sym(",") {
                break;
            }
        }
        self.need_word(end)?;
        let body = self.single()?;
        self.locals.forget(mark);
        Ok(bindings.into_iter().rev().fold(body, |body, (slot, seq)| make(slot, Box::new(seq), Box::new(body))))
    }

    fn or(&mut self) -> Part<Expr> {
        let first = self.and()?;
        let mut list = vec![first];
        while self.word("or") {
            list.push(self.and()?);
        }
        Ok(if list.len() == 1 { list.remove(0) } else { Expr::Or(list) })
    }

    fn and(&mut self) -> Part<Expr> {
        let first = self.comparison()?;
        let mut list = vec![first];
        while self.word("and") {
            list.push(self.comparison()?);
        }
        Ok(if list.len() == 1 { list.remove(0) } else { Expr::And(list) })
    }

    fn comparison(&mut self) -> Part<Expr> {
        let left = self.range()?;
        let general = match self.peek() {
            Tok::Sym("=") => Some(Cmp::Eq),
            Tok::Sym("!=") => Some(Cmp::Ne),
            Tok::Sym("<") => Some(Cmp::Lt),
            Tok::Sym("<=") => Some(Cmp::Le),
            Tok::Sym(">") => Some(Cmp::Gt),
            Tok::Sym(">=") => Some(Cmp::Ge),
            _ => None,
        };
        if let Some(op) = general {
            self.pos += 1;
            let right = self.range()?;
            return Ok(Expr::General(op, Box::new(left), Box::new(right)));
        }
        let node = match self.peek() {
            Tok::Sym("<<") => Some(NodeCmp::Before),
            Tok::Sym(">>") => Some(NodeCmp::After),
            _ if self.is_word(0, "is") => Some(NodeCmp::Is),
            _ => None,
        };
        if let Some(op) = node {
            self.pos += 1;
            let right = self.range()?;
            return Ok(Expr::NodeCmp(op, Box::new(left), Box::new(right)));
        }
        for (word, op) in
            [("eq", Cmp::Eq), ("ne", Cmp::Ne), ("lt", Cmp::Lt), ("le", Cmp::Le), ("gt", Cmp::Gt), ("ge", Cmp::Ge)]
        {
            if self.word(word) {
                let right = self.range()?;
                return Ok(Expr::Value(op, Box::new(left), Box::new(right)));
            }
        }
        Ok(left)
    }

    fn range(&mut self) -> Part<Expr> {
        let left = self.additive()?;
        if self.word("to") {
            let right = self.additive()?;
            return Ok(Expr::Range(Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    fn additive(&mut self) -> Part<Expr> {
        let mut left = self.multiplicative()?;
        loop {
            let op = match self.peek() {
                Tok::Sym("+") => Arith::Add,
                Tok::Sym("-") => Arith::Sub,
                _ => return Ok(left),
            };
            self.pos += 1;
            let right = self.multiplicative()?;
            left = Expr::Arith(op, Box::new(left), Box::new(right));
        }
    }

    fn multiplicative(&mut self) -> Part<Expr> {
        let mut left = self.union()?;
        loop {
            let op = if self.sym("*") {
                Arith::Mul
            } else if self.word("div") {
                Arith::Div
            } else if self.word("idiv") {
                Arith::IDiv
            } else if self.word("mod") {
                Arith::Mod
            } else {
                return Ok(left);
            };
            let right = self.union()?;
            left = Expr::Arith(op, Box::new(left), Box::new(right));
        }
    }

    fn union(&mut self) -> Part<Expr> {
        let mut left = self.intersect()?;
        while self.sym("|") || self.word("union") {
            let right = self.intersect()?;
            left = Expr::Union(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn intersect(&mut self) -> Part<Expr> {
        let mut left = self.instance_of()?;
        loop {
            if self.word("intersect") {
                left = Expr::Intersect(Box::new(left), Box::new(self.instance_of()?));
            } else if self.word("except") {
                left = Expr::Except(Box::new(left), Box::new(self.instance_of()?));
            } else {
                return Ok(left);
            }
        }
    }

    fn instance_of(&mut self) -> Part<Expr> {
        let left = self.treat()?;
        if self.is_word(0, "instance") && self.is_word(1, "of") {
            self.pos += 2;
            return Ok(Expr::InstanceOf(Box::new(left), self.seq_type()?));
        }
        Ok(left)
    }

    fn treat(&mut self) -> Part<Expr> {
        let left = self.castable()?;
        if self.is_word(0, "treat") && self.is_word(1, "as") {
            self.pos += 2;
            return Ok(Expr::TreatAs(Box::new(left), self.seq_type()?));
        }
        Ok(left)
    }

    fn castable(&mut self) -> Part<Expr> {
        let left = self.cast()?;
        if self.is_word(0, "castable") && self.is_word(1, "as") {
            self.pos += 2;
            let (atomic, optional) = self.single_type()?;
            return Ok(Expr::CastableAs(Box::new(left), atomic, optional));
        }
        Ok(left)
    }

    fn cast(&mut self) -> Part<Expr> {
        let left = self.unary()?;
        if self.is_word(0, "cast") && self.is_word(1, "as") {
            self.pos += 2;
            let (atomic, optional) = self.single_type()?;
            return Ok(Expr::CastAs(Box::new(left), atomic, optional));
        }
        Ok(left)
    }

    fn single_type(&mut self) -> Part<(Atomic, bool)> {
        let Tok::Name(prefix, local) = self.next() else { return Err("Typname erwartet".into()) };
        let atomic = self.atomic_type(&prefix, &local)?;
        Ok((atomic, self.sym("?")))
    }

    fn atomic_type(&self, prefix: &str, local: &str) -> Part<Atomic> {
        if self.namespace(prefix)? != XS_NS {
            return Err(format!("unbekannter Typ {prefix}:{local}"));
        }
        functions::atomic(local).ok_or_else(|| format!("nicht unterstützter Typ {prefix}:{local}"))
    }

    fn seq_type(&mut self) -> Part<SeqType> {
        if self.is_word(0, "empty-sequence") {
            self.pos += 1;
            self.need("(")?;
            self.need(")")?;
            return Ok(SeqType { item: None, occurs: Occurs::Optional });
        }
        let item = if matches!(self.peek_at(1), Tok::Sym("(")) {
            if self.word("item") {
                self.need("(")?;
                self.need(")")?;
                ItemType::Item
            } else {
                match self.kind_test()? {
                    Some(test) => ItemType::Node(test),
                    None => return Err(format!("nicht unterstützter Typ {}", describe(self.peek()))),
                }
            }
        } else {
            let Tok::Name(prefix, local) = self.next() else { return Err("Typname erwartet".into()) };
            ItemType::Atomic(self.atomic_type(&prefix, &local)?)
        };
        let occurs = if self.sym("?") {
            Occurs::Optional
        } else if self.sym("*") {
            Occurs::Many
        } else if self.sym("+") {
            Occurs::OneOrMore
        } else {
            Occurs::One
        };
        Ok(SeqType { item: Some(item), occurs })
    }

    fn unary(&mut self) -> Part<Expr> {
        if self.sym("-") {
            return Ok(match self.unary()? {
                Expr::Int(d) => Expr::Int(d.neg()),
                Expr::Dec(d) => Expr::Dec(d.neg()),
                other => Expr::Neg(Box::new(other)),
            });
        }
        if self.sym("+") {
            return Ok(Expr::Plus(Box::new(self.unary()?)));
        }
        self.path()
    }

    fn path(&mut self) -> Part<Expr> {
        let mut steps = Vec::new();
        let start = if self.sym("//") {
            steps.push(any_descendant());
            Some(Expr::Root)
        } else if self.sym("/") {
            if !self.starts_step() {
                return Ok(Expr::Root);
            }
            Some(Expr::Root)
        } else {
            match self.step()? {
                Step::Expr(e) if !matches!(self.peek(), Tok::Sym("/" | "//")) => return Ok(e),
                Step::Expr(e) => Some(e),
                axis => {
                    steps.push(axis);
                    None
                }
            }
        };
        if matches!(start, Some(Expr::Root)) {
            steps.push(self.step()?);
        }
        loop {
            if self.sym("//") {
                steps.push(any_descendant());
            } else if !self.sym("/") {
                break;
            }
            steps.push(self.step()?);
        }
        Ok(Expr::Path(Box::new(Path { start, steps: shorten(steps) })))
    }

    /// Kann hier ein Schritt beginnen? Unterscheidet `/` allein von `/a`.
    fn starts_step(&self) -> bool {
        match self.peek() {
            Tok::Name(..) | Tok::PrefixWild(_) | Tok::LocalWild(_) | Tok::Var(_) | Tok::Str(_) => true,
            Tok::Int(_) | Tok::Dec(_) | Tok::Dbl(_) => true,
            Tok::Sym(s) => matches!(*s, "*" | "@" | "." | ".." | "("),
            Tok::End => false,
        }
    }

    fn step(&mut self) -> Part<Step> {
        if self.sym("..") {
            let predicates = self.predicates()?;
            return Ok(Step::Axis(AxisStep { axis: Axis::Parent, test: NodeTest::Node, predicates }));
        }
        if self.sym("@") {
            let test = self.node_test(Axis::Attribute)?;
            let predicates = self.predicates()?;
            return Ok(Step::Axis(AxisStep { axis: Axis::Attribute, test, predicates }));
        }
        if matches!(self.peek_at(1), Tok::Sym("::"))
            && let Tok::Name(_, name) = self.peek()
        {
            let axis = axis(name).ok_or_else(|| format!("nicht unterstützte Achse {name}"))?;
            self.pos += 2;
            let test = self.node_test(axis)?;
            let predicates = self.predicates()?;
            return Ok(Step::Axis(AxisStep { axis, test, predicates }));
        }
        let is_name_test = match self.peek() {
            Tok::Sym("*") | Tok::PrefixWild(_) | Tok::LocalWild(_) => true,
            Tok::Name(..) => !matches!(self.peek_at(1), Tok::Sym("(")),
            _ => false,
        };
        let is_kind_test = matches!(self.peek_at(1), Tok::Sym("("))
            && matches!(self.peek(), Tok::Name(p, l) if p.is_empty() && is_kind(l));
        if is_name_test || is_kind_test {
            let test = self.node_test(Axis::Child)?;
            let axis = if matches!(test, NodeTest::Attribute) { Axis::Attribute } else { Axis::Child };
            let predicates = self.predicates()?;
            return Ok(Step::Axis(AxisStep { axis, test, predicates }));
        }
        let primary = self.primary()?;
        let predicates = self.predicates()?;
        Ok(match (primary, predicates.is_empty()) {
            (e, true) => Step::Expr(e),
            // `.[…]` ist ein Schritt auf der Achse self.
            (Expr::Context, false) => Step::Axis(AxisStep { axis: Axis::Self_, test: NodeTest::Node, predicates }),
            (e, false) => Step::Expr(Expr::Filter(Box::new(e), predicates)),
        })
    }

    fn predicates(&mut self) -> Part<Vec<Predicate>> {
        let mut out = Vec::new();
        while self.sym("[") {
            let expr = self.expr()?;
            self.need("]")?;
            let positional = !is_plain_condition(&expr, self.statics.conditions) || uses_position(&expr);
            out.push(Predicate { expr, positional });
        }
        Ok(out)
    }

    fn node_test(&mut self, axis: Axis) -> Part<NodeTest> {
        if matches!(self.peek_at(1), Tok::Sym("("))
            && let Some(test) = self.kind_test()?
        {
            return Ok(test);
        }
        Ok(match self.next() {
            Tok::Sym("*") => NodeTest::AnyName,
            Tok::PrefixWild(prefix) => NodeTest::Namespace(self.namespace(&prefix)?.into()),
            Tok::LocalWild(local) => NodeTest::Local(local),
            Tok::Name(prefix, local) => {
                let ns = match (&*prefix, axis) {
                    ("", Axis::Attribute) => "",
                    ("", _) => self.statics.default_ns,
                    (p, _) => self.namespace(p)?,
                };
                let ns = ns.to_string();
                NodeTest::Name(self.statics.names.id(&ns, &local))
            }
            other => return Err(format!("Name erwartet statt {}", describe(&other))),
        })
    }

    /// `text()`, `node()` usw.; `None`, wenn hier keiner steht.
    fn kind_test(&mut self) -> Part<Option<NodeTest>> {
        let Tok::Name(prefix, name) = self.peek().clone() else { return Ok(None) };
        if !prefix.is_empty() || !is_kind(&name) {
            return Ok(None);
        }
        self.pos += 1;
        self.need("(")?;
        let test = match &*name {
            "node" => NodeTest::Node,
            "text" => NodeTest::Text,
            "comment" => NodeTest::Comment,
            "element" => NodeTest::Element,
            "attribute" => NodeTest::Attribute,
            "document-node" => NodeTest::Document,
            _ => NodeTest::Pi(match self.peek().clone() {
                Tok::Str(target) => {
                    self.pos += 1;
                    Some(target)
                }
                Tok::Name(p, target) if p.is_empty() => {
                    self.pos += 1;
                    Some(target)
                }
                _ => None,
            }),
        };
        self.need(")")?;
        Ok(Some(test))
    }

    fn namespace(&self, prefix: &str) -> Part<&str> {
        self.statics
            .namespaces
            .iter()
            .find(|(p, _)| p == prefix)
            .map(|(_, uri)| uri.as_str())
            .ok_or_else(|| format!("unbekanntes Präfix \"{prefix}\""))
    }

    fn primary(&mut self) -> Part<Expr> {
        match self.next() {
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Int(d) => Ok(Expr::Int(d)),
            Tok::Dec(d) => Ok(Expr::Dec(d)),
            Tok::Dbl(d) => Ok(Expr::Dbl(d)),
            Tok::Var(name) => match self.locals.find(&name) {
                Some(slot) => Ok(Expr::Local(slot)),
                None => self
                    .statics
                    .globals
                    .get(&name)
                    .map(|&g| Expr::Global(g))
                    .ok_or_else(|| format!("unbekannte Variable ${name}")),
            },
            Tok::Sym("(") => {
                if self.sym(")") {
                    return Ok(Expr::Seq(Vec::new()));
                }
                let inner = self.expr()?;
                self.need(")")?;
                Ok(inner)
            }
            Tok::Sym(".") => Ok(Expr::Context),
            Tok::Name(prefix, name) if matches!(self.peek(), Tok::Sym("(")) => self.call(&prefix, &name),
            other => Err(format!("unerwartet: {}", describe(&other))),
        }
    }

    fn call(&mut self, prefix: &str, name: &str) -> Part<Expr> {
        self.need("(")?;
        let mut args = Vec::new();
        if !self.sym(")") {
            loop {
                args.push(self.single()?);
                if self.sym(")") {
                    break;
                }
                self.need(",")?;
            }
        }
        let ns = if prefix.is_empty() { FN_NS } else { self.namespace(prefix)? };
        let unknown = || {
            format!(
                "unbekannte Funktion {}{name}() mit {} Argumenten",
                if prefix.is_empty() { String::new() } else { format!("{prefix}:") },
                args.len()
            )
        };
        if ns == FN_NS {
            let func = functions::lookup(name, args.len()).ok_or_else(unknown)?;
            check_regex(func, &args)?;
            return Ok(match func {
                Func::Concat if args.iter().all(|a| matches!(a, Expr::Str(_))) => Expr::Str(
                    args.iter().map(|a| if let Expr::Str(s) = a { &**s } else { "" }).collect::<String>().into(),
                ),
                _ => Expr::Call(func, args),
            });
        }
        if ns == XS_NS {
            if args.len() != 1 {
                return Err(unknown());
            }
            let atomic = functions::atomic(name).ok_or_else(unknown)?;
            return Ok(Expr::Call(Func::Cast(atomic), args));
        }
        let key = (Box::from(ns), Box::from(name), args.len() as u32);
        match self.statics.functions.get(&key) {
            Some(&index) => Ok(Expr::User(index, args)),
            None => Err(unknown()),
        }
    }
}

fn describe(tok: &Tok) -> String {
    match tok {
        Tok::Name(p, l) if p.is_empty() => format!("\"{l}\""),
        Tok::Name(p, l) => format!("\"{p}:{l}\""),
        Tok::PrefixWild(p) => format!("\"{p}:*\""),
        Tok::LocalWild(l) => format!("\"*:{l}\""),
        Tok::Var(v) => format!("\"${v}\""),
        Tok::Str(s) => format!("Text '{s}'"),
        Tok::Int(d) | Tok::Dec(d) => format!("Zahl {d}"),
        Tok::Dbl(d) => format!("Zahl {d}"),
        Tok::Sym(s) => format!("\"{s}\""),
        Tok::End => "Ende".into(),
    }
}

fn is_kind(name: &str) -> bool {
    matches!(name, "node" | "text" | "comment" | "processing-instruction" | "element" | "attribute" | "document-node")
}

fn axis(name: &str) -> Option<Axis> {
    Some(match name {
        "child" => Axis::Child,
        "descendant" => Axis::Descendant,
        "descendant-or-self" => Axis::DescendantOrSelf,
        "attribute" => Axis::Attribute,
        "self" => Axis::Self_,
        "parent" => Axis::Parent,
        "ancestor" => Axis::Ancestor,
        "ancestor-or-self" => Axis::AncestorOrSelf,
        "following-sibling" => Axis::FollowingSibling,
        "preceding-sibling" => Axis::PrecedingSibling,
        "following" => Axis::Following,
        "preceding" => Axis::Preceding,
        _ => return None,
    })
}

/// `//` steht für `/descendant-or-self::node()/`.
fn any_descendant() -> Step {
    Step::Axis(AxisStep { axis: Axis::DescendantOrSelf, test: NodeTest::Node, predicates: Vec::new() })
}

/// `descendant-or-self::node()/child::x` zu `descendant::x` zusammenfassen. Das ist nur gleich,
/// wenn kein Prädikat von der Stelle abhängt.
fn shorten(steps: Vec<Step>) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::with_capacity(steps.len());
    for step in steps {
        if let (
            Some(Step::Axis(AxisStep { axis: Axis::DescendantOrSelf, test: NodeTest::Node, predicates })),
            Step::Axis(next),
        ) = (out.last(), &step)
            && predicates.is_empty()
            && next.axis == Axis::Child
            && !next.predicates.iter().any(|p| p.positional)
        {
            let Step::Axis(mut next) = step else { unreachable!("eben geprüft") };
            next.axis = Axis::Descendant;
            out.pop();
            out.push(Step::Axis(next));
            continue;
        }
        out.push(step);
    }
    out
}

/// Liefert der Ausdruck sicher keine Zahl? Nur dann ist ein Prädikat eine reine Bedingung.
/// `conditions` nennt die globalen Variablen, die sicher Wahrheitswerte sind.
pub fn is_plain_condition(e: &Expr, conditions: &[bool]) -> bool {
    match e {
        Expr::Str(_)
        | Expr::Or(_)
        | Expr::And(_)
        | Expr::General(..)
        | Expr::Value(..)
        | Expr::NodeCmp(..)
        | Expr::Some(..)
        | Expr::Every(..)
        | Expr::InstanceOf(..)
        | Expr::CastableAs(..)
        | Expr::Context
        | Expr::Root
        | Expr::Union(..)
        | Expr::Intersect(..)
        | Expr::Except(..) => true,
        Expr::Global(g) => conditions.get(*g as usize).copied().unwrap_or(false),
        Expr::Path(p) => match p.steps.last() {
            Some(Step::Axis(_)) => true,
            Some(Step::Expr(e)) => is_plain_condition(e, conditions),
            None => false,
        },
        Expr::If(parts) => is_plain_condition(&parts[1], conditions) && is_plain_condition(&parts[2], conditions),
        Expr::Call(f, _) => f.returns_boolean() || f.returns_string(),
        _ => false,
    }
}

/// Ruft der Ausdruck `position()` oder `last()` für den eigenen Kontext auf?
fn uses_position(e: &Expr) -> bool {
    match e {
        Expr::Call(Func::Position | Func::Last, _) => true,
        Expr::Call(_, args) | Expr::User(_, args) | Expr::Seq(args) | Expr::Or(args) | Expr::And(args) => {
            args.iter().any(uses_position)
        }
        // Prädikate und spätere Schritte haben einen eigenen Kontext.
        Expr::Filter(e, _) | Expr::Neg(e) | Expr::Plus(e) => uses_position(e),
        Expr::Path(p) => match (&p.start, p.steps.first()) {
            (Some(e), _) => uses_position(e),
            (None, Some(Step::Expr(e))) => uses_position(e),
            _ => false,
        },
        Expr::General(_, a, b)
        | Expr::Value(_, a, b)
        | Expr::NodeCmp(_, a, b)
        | Expr::Arith(_, a, b)
        | Expr::Range(a, b)
        | Expr::Union(a, b)
        | Expr::Intersect(a, b)
        | Expr::Except(a, b)
        | Expr::For(_, a, b)
        | Expr::Some(_, a, b)
        | Expr::Every(_, a, b) => uses_position(a) || uses_position(b),
        Expr::If(parts) => parts.iter().any(uses_position),
        Expr::InstanceOf(e, _) | Expr::TreatAs(e, _) | Expr::CastAs(e, ..) | Expr::CastableAs(e, ..) => {
            uses_position(e)
        }
        Expr::Str(_)
        | Expr::Int(_)
        | Expr::Dec(_)
        | Expr::Dbl(_)
        | Expr::Local(_)
        | Expr::Global(_)
        | Expr::Context
        | Expr::Root => false,
    }
}
