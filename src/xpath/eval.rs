//! Auswertung der übersetzten Ausdrücke.

use super::ast::{
    Arith, Atomic, Axis, AxisStep, Cmp, Expr, ItemType, NodeCmp, NodeTest, Occurs, Path, Predicate, SeqType, Step,
};
use super::functions::Func;
use super::parse::Names;
use super::regex::{Flavor, compile};
use super::value::{Item, Node, Res, Value, XError, compare, parse_double, trim_xml};
use crate::decimal::{DIVIDE_PRECISION, Decimal};
use crate::xml::{Document, Kind, NONE, NodeId, collapse};
use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt::Display;
use std::iter::successors;
use std::rc::Rc;

/// So tief dürfen sich Funktionen der Regeldateien selbst aufrufen.
const MAX_CALLS: u32 = 2000;
/// So viele Schritte darf eine Regeldatei brauchen. Manche Regeln wachsen mit dem Quadrat der Rechnung.
const MAX_STEPS: u64 = if cfg!(test) { 2_000_000 } else { 800_000_000 };
/// Schritte für jeden ausgewerteten Ausdruck.
const EXPRESSION: usize = 8;
/// Schritte für jeden Eintrag einer Folge, der nicht schon in der Rechnung steht; er belegt viel Speicher.
const NEW_ITEM: usize = 500;
/// Kommt ein Name höchstens so oft vor, findet man damit benannte Kinder schneller über das Verzeichnis.
const RARE: usize = 8;

/// Anweisungen in `xsl:function`, `xsl:variable` und Regeln, die einen Wert liefern.
#[derive(Debug, Clone)]
pub enum Instr {
    /// `xsl:variable`: Platz, Typ und Wert.
    Let(u32, Option<SeqType>, Content),
    /// `xsl:sequence`
    Sequence(Expr),
    /// `xsl:value-of` und fester Text.
    ValueOf(Expr),
    /// `xsl:choose` und `xsl:if`.
    Choose(Vec<(Expr, Vec<Instr>)>, Vec<Instr>),
}

/// Wert einer Variablen: Ausdruck in `select` oder Anweisungen im Inneren.
#[derive(Debug, Clone)]
pub enum Content {
    Select(Expr),
    Body(Vec<Instr>),
}

/// Mit `xsl:function` vereinbarte Funktion. Die Parameter belegen die ersten Plätze.
#[derive(Debug, Clone)]
pub struct Function {
    pub name: String,
    pub params: Vec<Option<SeqType>>,
    pub result: Option<SeqType>,
    pub body: Vec<Instr>,
    pub size: u32,
}

/// Globale Variable oder globaler Parameter.
#[derive(Debug, Clone)]
pub struct Global {
    pub name: String,
    pub ty: Option<SeqType>,
    pub content: Content,
    pub size: u32,
}

/// Dokument mit den Nummern der Namen, nach denen die Regeln fragen.
pub struct Bound<'a> {
    pub doc: &'a Document,
    names: Vec<u32>,
}

impl<'a> Bound<'a> {
    pub fn new(doc: &'a Document, names: &Names) -> Bound<'a> {
        Bound { doc, names: names.iter().map(|(ns, local)| doc.find_name(ns, local).unwrap_or(NONE)).collect() }
    }

    /// Nummer eines Regelnamens in diesem Dokument, [`NONE`], wenn er nicht vorkommt.
    pub fn name(&self, name: u32) -> u32 {
        self.names[name as usize]
    }
}

/// Kontext eines Ausdrucks: `.`, `position()`, `last()` und `current()`.
#[derive(Clone)]
pub struct Focus<'a> {
    pub item: Option<Item<'a>>,
    pub position: usize,
    pub size: usize,
    pub current: Option<Node>,
}

impl<'a> Focus<'a> {
    pub const NONE: Focus<'static> = Focus { item: None, position: 0, size: 0, current: None };

    pub fn node(node: Node) -> Focus<'a> {
        Focus { item: Some(Item::Node(node)), position: 1, size: 1, current: Some(node) }
    }

    /// Dokumentknoten der Rechnung.
    pub fn root() -> Focus<'a> {
        Focus::node(Node { doc: 0, id: Document::ROOT })
    }
}

/// Werte der lokalen Variablen. XSLT-Prozessoren rechnen Variablen erst aus, wenn sie gebraucht
/// werden; ein Fehler zählt deshalb erst beim Zugriff.
pub type Frame<'a> = Vec<Res<Value<'a>>>;

pub fn frame<'a>(size: u32) -> Frame<'a> {
    (0..size).map(|_| Ok(Value::Empty)).collect()
}

type RegexCache = HashMap<(Box<str>, Box<str>), Rc<regex::Regex>>;

/// Laufzeitumgebung einer Prüfung.
pub struct Env<'a> {
    /// Zuerst die Rechnung, dahinter die Codelisten der Regeldatei.
    pub docs: Vec<Bound<'a>>,
    /// Dateinamen der Codelisten für `document('…')`.
    pub aux: &'a [String],
    pub functions: &'a [Function],
    pub globals: &'a [Global],
    values: Vec<OnceCell<Res<Value<'a>>>>,
    /// Übersetzte Muster nach Muster und Schaltern.
    regexes: RefCell<RegexCache>,
    calls: Cell<u32>,
    /// Bisheriger Aufwand: ausgewertete Ausdrücke, besuchte Knoten, verglichene Werte, durchlaufene
    /// Zeichen. Gewichtet, sodass jeder Schritt ähnlich lange dauert.
    steps: Cell<u64>,
    /// Warum es zu dieser Rechnung kein Ergebnis gibt.
    refused: OnceCell<XError>,
}

impl<'a> Env<'a> {
    pub fn new(docs: Vec<Bound<'a>>, aux: &'a [String], functions: &'a [Function], globals: &'a [Global]) -> Env<'a> {
        Env {
            docs,
            aux,
            functions,
            globals,
            values: globals.iter().map(|_| OnceCell::new()).collect(),
            regexes: RefCell::default(),
            calls: Cell::new(0),
            steps: Cell::new(0),
            refused: OnceCell::new(),
        }
    }

    fn count(&self, steps: usize) {
        self.steps.set(self.steps.get().saturating_add(steps as u64));
    }

    /// Zählt Schritte; ein Fehler, sobald es zu viele sind.
    pub fn spend(&self, steps: usize) -> Res<()> {
        self.count(steps);
        if self.steps.get() <= MAX_STEPS {
            return Ok(());
        }
        Err(self.note(XError::new(XError::REFUSED, "Die Rechnung ist zu aufwendig zu prüfen.")))
    }

    /// Merkt sich, dass es kein Ergebnis gibt: Den Fehler selbst können `or`, `castable as` und Muster übergehen.
    fn note(&self, error: XError) -> XError {
        if error.code == XError::REFUSED {
            self.refused.get_or_init(|| error.clone());
        }
        error
    }

    /// Ergebnis der ganzen Auswertung.
    pub fn finish<T>(&self, result: Res<T>) -> Res<T> {
        match self.refused.get() {
            Some(refused) => Err(refused.clone()),
            None => result,
        }
    }

    pub fn doc(&self, node: Node) -> &'a Document {
        self.docs[node.doc as usize].doc
    }

    /// Zeichenwert eines Knotens.
    pub fn string_value(&self, node: Node) -> Cow<'a, str> {
        self.doc(node).string_value(node.id)
    }

    fn atomize(&self, item: Item<'a>) -> Item<'a> {
        let item = match item {
            Item::Node(n) => {
                let doc = self.doc(n);
                self.count((doc.end(n.id) - n.id) as usize);
                match doc.kind(n.id) {
                    Kind::Comment | Kind::Pi => Item::Str(self.string_value(n)),
                    _ => Item::Untyped(self.string_value(n)),
                }
            }
            other => other,
        };
        // Wer einen Text braucht, geht ihn meist einmal durch.
        self.count(item.text_len() / 8);
        item
    }

    fn cast(&self, item: Item<'a>, to: Atomic) -> Res<Item<'a>> {
        if matches!(to, Atomic::Decimal | Atomic::Integer) {
            // Mit einer langen Zahl zu rechnen, kostet bis zum Quadrat ihrer Länge.
            self.count(item.text_len().min(1000).pow(2) / 64);
        }
        item.cast(to).map_err(|e| self.note(e))
    }

    fn atoms(&self, value: Value<'a>) -> Vec<Item<'a>> {
        value.into_items().into_iter().map(|i| self.atomize(i)).collect()
    }

    /// Höchstens ein atomarer Wert.
    fn atom(&self, value: Value<'a>, what: impl Display) -> Res<Option<Item<'a>>> {
        match value {
            Value::Empty => Ok(None),
            Value::One(i) => Ok(Some(self.atomize(i))),
            other => Err(XError::new(
                "XPTY0004",
                format!("A sequence of more than one item is not allowed as {what} ({} items)", other.len()),
            )),
        }
    }

    fn context(&self, f: &Focus<'a>) -> Res<Item<'a>> {
        f.item.clone().ok_or_else(|| XError::new("XPDY0002", "The context item is absent"))
    }

    fn context_node(&self, f: &Focus<'a>) -> Res<Node> {
        match &f.item {
            Some(Item::Node(n)) => Ok(*n),
            Some(_) => Err(XError::new("XPTY0020", "The context item is not a node")),
            None => Err(XError::new("XPDY0002", "The context item is absent")),
        }
    }

    fn global(&self, index: u32) -> Res<Value<'a>> {
        let cell = &self.values[index as usize];
        if let Some(v) = cell.get() {
            return self.copy(v);
        }
        self.enter()?;
        let g = &self.globals[index as usize];
        let value = self.content(&g.content, g.ty.as_ref(), &Focus::root(), &mut frame(g.size));
        self.leave();
        self.copy(cell.get_or_init(|| value))
    }

    /// Wert einer Variablen, für jeden Zugriff neu.
    fn copy(&self, value: &Res<Value<'a>>) -> Res<Value<'a>> {
        self.count(value.as_ref().map_or(0, Value::weight));
        value.clone()
    }

    fn enter(&self) -> Res<()> {
        if self.calls.get() >= MAX_CALLS {
            return Err(XError::new("SXLM0001", "Too many nested function calls. May be due to infinite recursion"));
        }
        self.calls.set(self.calls.get() + 1);
        Ok(())
    }

    fn leave(&self) {
        self.calls.set(self.calls.get() - 1);
    }

    /// Wert einer Variablen.
    pub fn content(
        &self,
        content: &'a Content,
        ty: Option<&SeqType>,
        f: &Focus<'a>,
        vars: &mut Frame<'a>,
    ) -> Res<Value<'a>> {
        match (content, ty) {
            (Content::Select(e), None) => self.eval(e, f, vars),
            (Content::Select(e), Some(t)) => {
                let value = self.eval(e, f, vars)?;
                self.convert(value, t, "variable")
            }
            // Mit Typ zählen die gelieferten Werte …
            (Content::Body(body), Some(t)) => {
                let mut out = Vec::new();
                self.run(body, f, vars, &mut out)?;
                self.convert(Value::from_items(out), t, "variable")
            }
            // … ohne Typ entsteht ein Textfragment, das sich wie sein Text verhält.
            (Content::Body(body), None) => {
                let mut out = Vec::new();
                self.run(body, f, vars, &mut out)?;
                let text: String = out.into_iter().map(|i| self.atomize(i).into_text()).collect();
                Ok(Value::One(Item::Untyped(Cow::Owned(text))))
            }
        }
    }

    /// Anweisungen ausführen und ihre Werte sammeln.
    pub fn run(&self, body: &'a [Instr], f: &Focus<'a>, vars: &mut Frame<'a>, out: &mut Vec<Item<'a>>) -> Res<()> {
        for instr in body {
            match instr {
                Instr::Let(slot, ty, content) => {
                    vars[*slot as usize] = self.content(content, ty.as_ref(), f, vars);
                }
                Instr::Sequence(e) => self.eval(e, f, vars)?.append_to(out),
                // Entsteht als Textknoten; sein Wert hat noch keinen Typ.
                Instr::ValueOf(e) => out.push(Item::Untyped(self.value_of(e, f, vars)?)),
                Instr::Choose(branches, otherwise) => {
                    let mut chosen = otherwise;
                    for (cond, branch) in branches {
                        if self.ebv(cond, f, vars)? {
                            chosen = branch;
                            break;
                        }
                    }
                    self.run(chosen, f, vars, out)?;
                }
            }
        }
        Ok(())
    }

    /// `xsl:value-of`: alle Werte als Text, mit Leerzeichen getrennt.
    pub fn value_of(&self, e: &'a Expr, f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<Cow<'a, str>> {
        let mut items = self.atoms(self.eval(e, f, vars)?);
        Ok(match items.len() {
            0 => Cow::Borrowed(""),
            1 => items.remove(0).into_text(),
            _ => Cow::Owned(items.into_iter().map(Item::into_text).collect::<Vec<_>>().join(" ")),
        })
    }

    /// Umwandlung nach den Regeln für Funktionsargumente.
    fn convert(&self, value: Value<'a>, ty: &SeqType, what: impl Display) -> Res<Value<'a>> {
        let wrong = |have: &str| {
            XError::new(
                "XPTY0004",
                format!("The required item type of the {what} is {ty:?}; the supplied value is {have}"),
            )
        };
        let Some(item_type) = &ty.item else {
            return if value.is_empty() { Ok(value) } else { Err(wrong("not empty")) };
        };
        let count = value.len();
        let fits = match ty.occurs {
            Occurs::One => count == 1,
            Occurs::Optional => count <= 1,
            Occurs::OneOrMore => count >= 1,
            Occurs::Many => true,
        };
        if !fits {
            return Err(wrong(&format!("a sequence of {count} items")));
        }
        let ItemType::Atomic(want) = item_type else {
            return match value.iter().find(|i| !self.item_matches(i, item_type)) {
                Some(bad) => Err(wrong(bad.type_name())),
                None => Ok(value),
            };
        };
        let mut out = Vec::with_capacity(count);
        for item in value.into_items() {
            let item = self.atomize(item);
            let item = match (&item, want) {
                (Item::Untyped(_), _)
                | (Item::Int(_) | Item::Dec(_), Atomic::Double)
                | (Item::Uri(_), Atomic::String) => self.cast(item, *want)?,
                _ => item,
            };
            if !item.instance_of(*want) {
                return Err(wrong(item.type_name()));
            }
            out.push(item);
        }
        Ok(Value::from_items(out))
    }

    fn item_matches(&self, item: &Item<'a>, ty: &ItemType) -> bool {
        match (item, ty) {
            (_, ItemType::Item) => true,
            (Item::Node(n), ItemType::Node(test)) => {
                let kind = self.doc(*n).kind(n.id);
                let principal = if kind == Kind::Attribute { Kind::Attribute } else { Kind::Element };
                self.test(*n, test, principal)
            }
            (Item::Node(_), ItemType::Atomic(_)) | (_, ItemType::Node(_)) => false,
            (i, ItemType::Atomic(t)) => i.instance_of(*t),
        }
    }

    fn matches_type(&self, value: &Value<'a>, ty: &SeqType) -> bool {
        let count = value.len();
        let Some(item) = &ty.item else { return count == 0 };
        let fits = match ty.occurs {
            Occurs::One => count == 1,
            Occurs::Optional => count <= 1,
            Occurs::OneOrMore => count >= 1,
            Occurs::Many => true,
        };
        fits && value.iter().all(|i| self.item_matches(&i, item))
    }

    pub fn eval(&self, e: &'a Expr, f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<Value<'a>> {
        self.spend(EXPRESSION)?;
        Ok(match e {
            Expr::Str(s) => Value::str(&**s),
            Expr::Int(d) => Value::One(Item::Int(d.clone())),
            Expr::Dec(d) => Value::One(Item::Dec(d.clone())),
            Expr::Dbl(d) => Value::One(Item::Dbl(*d)),
            Expr::Seq(list) => {
                let mut out = Vec::with_capacity(list.len());
                for e in list {
                    self.eval(e, f, vars)?.append_to(&mut out);
                }
                Value::from_items(out)
            }
            Expr::Local(slot) => self.copy(&vars[*slot as usize])?,
            Expr::Global(index) => self.global(*index)?,
            Expr::Context => Value::One(self.context(f)?),
            Expr::Root => {
                let n = self.context_node(f)?;
                Value::One(Item::Node(Node { doc: n.doc, id: Document::ROOT }))
            }
            Expr::Path(p) => self.path(p, f, vars)?,
            Expr::Filter(e, predicates) => {
                let mut items = self.eval(e, f, vars)?.into_items();
                for p in predicates {
                    items = self.filter(items, p, f, vars)?;
                }
                Value::from_items(items)
            }
            Expr::Or(_)
            | Expr::And(_)
            | Expr::General(..)
            | Expr::Some(..)
            | Expr::Every(..)
            | Expr::InstanceOf(..)
            | Expr::CastableAs(..) => Value::bool(self.ebv(e, f, vars)?),
            Expr::Value(op, a, b) => {
                let a = self.eval(a, f, vars)?;
                let b = self.eval(b, f, vars)?;
                let (Some(a), Some(b)) = (self.atom(a, "an operand")?, self.atom(b, "an operand")?) else {
                    return Ok(Value::Empty);
                };
                Value::bool(holds(*op, compare(&a, &b)?))
            }
            Expr::NodeCmp(op, a, b) => {
                let a = self.eval(a, f, vars)?.into_nodes("Vergleich")?;
                let b = self.eval(b, f, vars)?.into_nodes("Vergleich")?;
                match (a.as_slice(), b.as_slice()) {
                    ([], _) | (_, []) => Value::Empty,
                    ([a], [b]) => Value::bool(match op {
                        NodeCmp::Is => a == b,
                        NodeCmp::Before => a < b,
                        NodeCmp::After => a > b,
                    }),
                    _ => return Err(XError::new("XPTY0004", "Node comparison requires single nodes")),
                }
            }
            Expr::Arith(op, a, b) => {
                let a = self.eval(a, f, vars)?;
                let b = self.eval(b, f, vars)?;
                let (Some(a), Some(b)) = (self.numeric(a)?, self.numeric(b)?) else { return Ok(Value::Empty) };
                Value::One(arithmetic(*op, a, b)?)
            }
            Expr::Neg(e) => match self.eval(e, f, vars).and_then(|v| self.numeric(v))? {
                None => Value::Empty,
                Some(Item::Int(d)) => Value::One(Item::Int(d.neg())),
                Some(Item::Dec(d)) => Value::One(Item::Dec(d.neg())),
                Some(other) => Value::One(Item::Dbl(-other.number())),
            },
            Expr::Plus(e) => match self.eval(e, f, vars).and_then(|v| self.numeric(v))? {
                None => Value::Empty,
                Some(n) => Value::One(n),
            },
            Expr::Range(a, b) => {
                let a = self.integer(a, f, vars)?;
                let b = self.integer(b, f, vars)?;
                let (Some(a), Some(b)) = (a, b) else { return Ok(Value::Empty) };
                self.collect((a..=b).map(|i| Item::Int(Decimal::from_int(i))))?
            }
            Expr::Union(a, b) => {
                let mut nodes = self.eval(a, f, vars)?.into_nodes("union")?;
                nodes.extend(self.eval(b, f, vars)?.into_nodes("union")?);
                self.sort(&mut nodes);
                Value::from_nodes(nodes)
            }
            Expr::Intersect(a, b) | Expr::Except(a, b) => {
                let mut nodes = self.eval(a, f, vars)?.into_nodes("intersect")?;
                let mut other = self.eval(b, f, vars)?.into_nodes("intersect")?;
                self.sort(&mut nodes);
                self.sort(&mut other);
                let keep = matches!(e, Expr::Intersect(..));
                nodes.retain(|n| other.binary_search(n).is_ok() == keep);
                Value::from_nodes(nodes)
            }
            Expr::If(parts) => {
                let branch = if self.ebv(&parts[0], f, vars)? { &parts[1] } else { &parts[2] };
                self.eval(branch, f, vars)?
            }
            Expr::For(slot, seq, body) => {
                let seq = self.eval(seq, f, vars)?;
                let mut out = Vec::with_capacity(seq.len());
                for item in seq.iter() {
                    vars[*slot as usize] = Ok(Value::One(item));
                    self.eval(body, f, vars)?.append_to(&mut out);
                }
                Value::from_items(out)
            }
            Expr::TreatAs(e, ty) => {
                let value = self.eval(e, f, vars)?;
                if !self.matches_type(&value, ty) {
                    return Err(XError::new("XPDY0050", "Value does not match the type in 'treat as'"));
                }
                value
            }
            Expr::CastAs(e, ty, optional) => {
                match self.eval(e, f, vars).and_then(|v| self.atom(v, "a cast operand"))? {
                    Some(item) => Value::One(self.cast(item, *ty)?),
                    None if *optional => Value::Empty,
                    None => return Err(XError::new("XPTY0004", "Cast does not allow an empty sequence")),
                }
            }
            Expr::Call(func, args) => self.call(*func, args, f, vars)?,
            Expr::User(index, args) => {
                let function = &self.functions[*index as usize];
                let mut inner = frame(function.size);
                for (i, (arg, ty)) in args.iter().zip(&function.params).enumerate() {
                    let value = self.eval(arg, f, vars);
                    inner[i] = match ty {
                        Some(t) => value.and_then(|v| {
                            self.convert(v, t, format_args!("argument {} of {}()", i + 1, function.name))
                        }),
                        None => value,
                    };
                }
                self.enter()?;
                let mut out = Vec::new();
                let result = self.run(&function.body, &Focus::NONE, &mut inner, &mut out);
                self.leave();
                result?;
                let value = Value::from_items(out);
                match &function.result {
                    Some(t) => self.convert(value, t, format_args!("result of {}()", function.name))?,
                    None => value,
                }
            }
        })
    }

    /// `or` und `and`: Der erste Teil mit dem Wert `decisive` legt das Ergebnis fest. Bricht einer ab,
    /// kommen wie bei Saxon noch die folgenden an die Reihe; der Fehler zählt nur, wenn keiner entscheidet.
    fn junction(&self, parts: &'a [Expr], decisive: bool, f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<bool> {
        let mut result = Ok(!decisive);
        for part in parts {
            match self.ebv(part, f, vars) {
                Ok(value) if value == decisive => return Ok(decisive),
                Ok(_) => {}
                error => result = error,
            }
        }
        result
    }

    /// Wahrheitswert eines Ausdrucks, möglichst ohne ihn ganz auszuwerten.
    pub fn ebv(&self, e: &'a Expr, f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<bool> {
        self.spend(EXPRESSION)?;
        Ok(match e {
            Expr::Or(list) => self.junction(list, true, f, vars)?,
            Expr::And(list) => self.junction(list, false, f, vars)?,
            Expr::General(op, a, b) => {
                if let Expr::Path(p) = &**a
                    && let Some((Step::Expr(last), before)) = p.steps.split_last()
                {
                    return self.general_path(*op, (p, before, last), b, f, vars);
                }
                let a = self.eval(a, f, vars)?;
                if a.is_empty() {
                    return Ok(false);
                }
                let b = self.eval(b, f, vars)?;
                self.general(*op, &a, &b)?
            }
            Expr::Some(slot, seq, cond) | Expr::Every(slot, seq, cond) => {
                let every = matches!(e, Expr::Every(..));
                let seq = self.eval(seq, f, vars)?;
                for item in seq.iter() {
                    vars[*slot as usize] = Ok(Value::One(item));
                    if self.ebv(cond, f, vars)? != every {
                        return Ok(!every);
                    }
                }
                every
            }
            Expr::InstanceOf(e, ty) => {
                let value = self.eval(e, f, vars)?;
                self.matches_type(&value, ty)
            }
            Expr::CastableAs(e, ty, optional) => match self.atom(self.eval(e, f, vars)?, "a cast operand") {
                Ok(Some(item)) => self.cast(item, *ty).is_ok(),
                Ok(None) => *optional,
                Err(_) => false,
            },
            Expr::Call(Func::Not, args) => !self.ebv(&args[0], f, vars)?,
            Expr::Call(Func::Boolean, args) => self.ebv(&args[0], f, vars)?,
            Expr::Call(Func::Exists, args) => !self.is_empty(&args[0], f, vars)?,
            Expr::Call(Func::Empty, args) => self.is_empty(&args[0], f, vars)?,
            Expr::Call(Func::True, _) => true,
            Expr::Call(Func::False, _) => false,
            Expr::Path(p) if matches!(p.steps.last(), Some(Step::Axis(_))) => !self.is_empty(e, f, vars)?,
            _ => truth(&self.eval(e, f, vars)?)?,
        })
    }

    /// Ist die Folge leer? Bei Pfaden genügt der erste Treffer.
    fn is_empty(&self, e: &'a Expr, f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<bool> {
        if let Expr::Path(p) = e
            && p.steps.iter().all(|s| matches!(s, Step::Axis(_)))
        {
            for node in self.start(p, f, vars)? {
                if self.reaches(node, &p.steps, f, vars)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        Ok(self.eval(e, f, vars)?.is_empty())
    }

    /// Führen die Achsenschritte von einem Knoten aus zu einem Treffer? Der erste genügt; wie bei Saxon kommen
    /// die Knoten dahinter nicht mehr an die Reihe.
    fn reaches(&self, node: Node, steps: &'a [Step], f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<bool> {
        let Some((Step::Axis(step), rest)) = steps.split_first() else { return Ok(true) };
        if step.predicates.iter().any(|p| p.positional) {
            for n in self.axis_step(&[node], step, f, vars)? {
                if self.reaches(n, rest, f, vars)? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        let mut found = Ok(false);
        self.axis(node, step.axis, &step.test, |n| {
            found = self.fits(n, &step.predicates, f, vars);
            if matches!(found, Ok(true)) {
                found = self.reaches(n, rest, f, vars);
            }
            matches!(found, Ok(false))
        });
        found
    }

    /// Erfüllt ein Knoten alle Prädikate? Seine Stelle darf für sie keine Rolle spielen.
    pub fn fits(&self, n: Node, predicates: &'a [Predicate], f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<bool> {
        for p in predicates {
            if !self.predicate(p, Item::Node(n), 1, 1, f, vars)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn start(&self, p: &'a Path, f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<Vec<Node>> {
        match &p.start {
            None => Ok(vec![self.context_node(f)?]),
            // Nicht sortiert: `(b, a)/name()` liefert die Namen in genau dieser Reihenfolge.
            Some(e) => self.eval(e, f, vars)?.into_nodes("Pfad"),
        }
    }

    fn path(&self, p: &'a Path, f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<Value<'a>> {
        self.steps(p, &p.steps, f, vars)
    }

    /// Die ersten Schritte eines Pfads.
    fn steps(&self, p: &'a Path, steps: &'a [Step], f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<Value<'a>> {
        let mut nodes = self.start(p, f, vars)?;
        for (i, step) in steps.iter().enumerate() {
            if nodes.is_empty() {
                return Ok(Value::Empty);
            }
            let e = match step {
                Step::Axis(step) => {
                    nodes = self.axis_step(&nodes, step, f, vars)?;
                    continue;
                }
                Step::Expr(e) => e,
            };
            let size = nodes.len();
            let mut items = Vec::with_capacity(size);
            for (k, &n) in nodes.iter().enumerate() {
                let focus = Focus { item: Some(Item::Node(n)), position: k + 1, size, current: f.current };
                self.eval(e, &focus, vars)?.append_to(&mut items);
            }
            let count = items.iter().filter(|i| matches!(i, Item::Node(_))).count();
            if count == items.len() {
                nodes = Value::from_items(items).into_nodes("Pfad")?;
                self.sort(&mut nodes);
            } else if count > 0 {
                return Err(XError::new("XPTY0018", "Path result mixes nodes and atomic values"));
            } else if i + 1 < p.steps.len() {
                return Err(XError::new("XPTY0019", "Path step does not return nodes"));
            } else {
                return Ok(Value::from_items(items));
            }
        }
        Ok(Value::from_nodes(nodes))
    }

    fn axis_step(&self, context: &[Node], step: &'a AxisStep, f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<Vec<Node>> {
        let mut out = Vec::new();
        for &n in context {
            let from = out.len();
            self.axis(n, step.axis, &step.test, |n| {
                out.push(n);
                true
            });
            for p in &step.predicates {
                let size = out.len() - from;
                let mut kept = from;
                for i in 0..size {
                    let node = out[from + i];
                    if self.predicate(p, Item::Node(node), i + 1, size, f, vars)? {
                        out[kept] = node;
                        kept += 1;
                    }
                }
                out.truncate(kept);
            }
            if step.axis.reverse() {
                out[from..].reverse();
            }
        }
        if context.len() > 1 {
            self.sort(&mut out);
        }
        Ok(out)
    }

    /// In Dokumentreihenfolge bringen, ohne Doppelte.
    fn sort(&self, nodes: &mut Vec<Node>) {
        if !nodes.windows(2).all(|w| w[0] < w[1]) {
            self.count(4 * nodes.len());
            nodes.sort_unstable();
            nodes.dedup();
        }
    }

    /// Zählt den Aufwand, einen Wert mit vielen anderen zu vergleichen.
    fn compared(&self, item: &Item<'a>, others: usize) -> Res<()> {
        self.spend(others * (1 + item.text_len() / 64))
    }

    /// Folge aus Einträgen, die dafür neu entstehen.
    fn collect(&self, items: impl Iterator<Item = Item<'a>>) -> Res<Value<'a>> {
        let items = items.map(|item| self.spend(NEW_ITEM).map(|()| item));
        Ok(Value::from_items(items.collect::<Res<_>>()?))
    }

    fn filter(
        &self,
        items: Vec<Item<'a>>,
        p: &'a Predicate,
        f: &Focus<'a>,
        vars: &mut Frame<'a>,
    ) -> Res<Vec<Item<'a>>> {
        let size = items.len();
        let mut out = Vec::new();
        for (i, item) in items.into_iter().enumerate() {
            if self.predicate(p, item.clone(), i + 1, size, f, vars)? {
                out.push(item);
            }
        }
        Ok(out)
    }

    pub fn predicate(
        &self,
        p: &'a Predicate,
        item: Item<'a>,
        position: usize,
        size: usize,
        f: &Focus<'a>,
        vars: &mut Frame<'a>,
    ) -> Res<bool> {
        let focus = Focus { item: Some(item), position, size, current: f.current };
        if !p.positional {
            return self.ebv(&p.expr, &focus, vars);
        }
        let value = self.eval(&p.expr, &focus, vars)?;
        match &value {
            Value::One(i) if i.is_numeric() => Ok(i.number() == position as f64),
            _ => truth(&value),
        }
    }

    /// Passt der Knoten zum Knotentest? `principal` ist die Art, die ein Name auf der Achse meint.
    pub fn test(&self, node: Node, test: &NodeTest, principal: Kind) -> bool {
        let bound = &self.docs[node.doc as usize];
        let (doc, id) = (bound.doc, node.id);
        let kind = doc.kind(id);
        match test {
            NodeTest::Name(n) => kind == principal && doc.name_id(id) == bound.name(*n),
            NodeTest::AnyName => kind == principal,
            NodeTest::Namespace(ns) => kind == principal && doc.namespace(id) == &**ns,
            NodeTest::Local(local) => kind == principal && doc.local_name(id) == &**local,
            NodeTest::Node => true,
            NodeTest::Text => kind == Kind::Text,
            NodeTest::Comment => kind == Kind::Comment,
            NodeTest::Pi(target) => kind == Kind::Pi && target.as_ref().is_none_or(|t| doc.local_name(id) == &**t),
            NodeTest::Element => kind == Kind::Element,
            NodeTest::Attribute => kind == Kind::Attribute,
            NodeTest::Document => kind == Kind::Root,
        }
    }

    /// Geht die Knoten einer Achse in Achsenreihenfolge durch, solange `take` weitere will.
    fn axis(&self, node: Node, axis: Axis, test: &NodeTest, mut take: impl FnMut(Node) -> bool) {
        let bound = &self.docs[node.doc as usize];
        let doc = bound.doc;
        let named = match test {
            NodeTest::Name(n) => match bound.name(*n) {
                NONE => return,
                name => doc.elements_named(name),
            },
            _ => None,
        };
        let principal = if axis == Axis::Attribute { Kind::Attribute } else { Kind::Element };
        let mut visited = 0;
        let mut next = |id: NodeId| {
            visited += 1;
            let n = Node { doc: node.doc, id };
            // Attribute liegen nur auf ihrer eigenen Achse.
            let listed = doc.kind(id) != Kind::Attribute || axis == Axis::Attribute || id == node.id;
            !(listed && self.test(n, test, principal)) || take(n)
        };
        let mut ancestors = successors(doc.parent(node.id), |&id| doc.parent(id));
        match axis {
            Axis::Child => match named.filter(|list| list.len() <= RARE) {
                Some(list) => list.iter().copied().filter(|&id| doc.parent(id) == Some(node.id)).all(next),
                None => doc.children(node.id).all(next),
            },
            Axis::Attribute => doc.attributes(node.id).all(next),
            Axis::Self_ => next(node.id),
            Axis::Parent => doc.parent(node.id).is_none_or(next),
            Axis::Ancestor => ancestors.all(next),
            Axis::AncestorOrSelf => next(node.id) && ancestors.all(next),
            Axis::Descendant | Axis::DescendantOrSelf => {
                let end = doc.end(node.id);
                (axis == Axis::Descendant || next(node.id))
                    && match named {
                        Some(list) => {
                            let from = list.partition_point(|&id| id <= node.id);
                            list[from..].iter().copied().take_while(|&id| id < end).all(next)
                        }
                        None => (node.id + 1..end).all(next),
                    }
            }
            Axis::FollowingSibling => successors(doc.next_sibling(node.id), |&id| doc.next_sibling(id)).all(next),
            Axis::PrecedingSibling => successors(doc.prev_sibling(node.id), |&id| doc.prev_sibling(id)).all(next),
            Axis::Following => (doc.end(node.id)..doc.len()).all(next),
            // Alles davor außer den Vorfahren, rückwärts.
            Axis::Preceding => {
                let before = |&id: &NodeId| doc.end(id) <= node.id;
                match named {
                    Some(list) => {
                        let to = list.partition_point(|&id| id < node.id);
                        list[..to].iter().copied().rev().filter(before).all(next)
                    }
                    None => (0..node.id).rev().filter(before).all(next),
                }
            }
        };
        self.count(visited);
    }

    /// Vergleich mit `=`, `<` …: irgendein Paar muss passen.
    fn general(&self, op: Cmp, a: &Value<'a>, b: &Value<'a>) -> Res<bool> {
        if let (Value::One(x), Value::One(y)) = (a, b) {
            return general_pair(op, &self.atomize(x.clone()), &self.atomize(y.clone()));
        }
        let right: Vec<Item<'a>> = b.iter().map(|i| self.atomize(i)).collect();
        for x in a.iter() {
            let x = self.atomize(x);
            self.compared(&x, right.len())?;
            for y in &right {
                if general_pair(op, &x, y)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Vergleicht einen Pfad, der mit einer Berechnung endet (`a/upper-case(b) = 'X'`). Der erste
    /// Treffer genügt; wie bei Saxon kommen die Knoten dahinter nicht mehr an die Reihe.
    fn general_path(
        &self,
        op: Cmp,
        (path, before, last): (&'a Path, &'a [Step], &'a Expr),
        b: &'a Expr,
        f: &Focus<'a>,
        vars: &mut Frame<'a>,
    ) -> Res<bool> {
        let nodes = self.steps(path, before, f, vars)?.into_nodes("Pfad")?;
        let mut right = None;
        for (k, &n) in nodes.iter().enumerate() {
            let focus = Focus { item: Some(Item::Node(n)), position: k + 1, size: nodes.len(), current: f.current };
            let left = self.eval(last, &focus, vars)?;
            if left.is_empty() {
                continue;
            }
            if right.is_none() {
                right = Some(self.eval(b, f, vars)?);
            }
            if let Some(right) = &right
                && self.general(op, &left, right)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Höchstens eine Zahl; Text ohne Typ wird zu `xs:double`.
    fn numeric(&self, value: Value<'a>) -> Res<Option<Item<'a>>> {
        match self.atom(value, "an arithmetic operand")? {
            None => Ok(None),
            Some(i @ Item::Untyped(_)) => i.cast(Atomic::Double).map(Some),
            Some(i) if i.is_numeric() => Ok(Some(i)),
            Some(i) => {
                Err(XError::new("XPTY0004", format!("Arithmetic operator is not defined for {}", i.type_name())))
            }
        }
    }

    fn integer(&self, e: &'a Expr, f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<Option<i64>> {
        match self.atom(self.eval(e, f, vars)?, "an operand of 'to'")? {
            None => Ok(None),
            Some(i @ Item::Untyped(_)) => Ok(self.cast(i, Atomic::Integer)?.number().to_string().parse().ok()),
            Some(Item::Int(d)) => Ok(d.to_i64()),
            Some(i) => {
                Err(XError::new("XPTY0004", format!("Operand of 'to' must be xs:integer, not {}", i.type_name())))
            }
        }
    }

    /// Textargument einer Funktion; `None` bei leerer Folge.
    fn text(&self, e: &'a Expr, f: &Focus<'a>, vars: &mut Frame<'a>, func: Func) -> Res<Option<Cow<'a, str>>> {
        match self.atom(self.eval(e, f, vars)?, format_args!("an argument of {func:?}()"))? {
            None => Ok(None),
            Some(Item::Str(s) | Item::Untyped(s) | Item::Uri(s)) => Ok(Some(s)),
            Some(i) => Err(XError::new(
                "XPTY0004",
                format!("An argument of {func:?}() must be xs:string, not {}", i.type_name()),
            )),
        }
    }

    /// Zeichenwert des Arguments oder des Kontexts.
    fn text_or_context(&self, args: &'a [Expr], f: &Focus<'a>, vars: &mut Frame<'a>, func: Func) -> Res<Cow<'a, str>> {
        match args.first() {
            Some(e) => Ok(self.text(e, f, vars, func)?.unwrap_or(Cow::Borrowed(""))),
            None => Ok(self.atomize(self.context(f)?).into_text()),
        }
    }

    /// Knoten aus dem Argument oder dem Kontext.
    fn node_or_context(&self, args: &'a [Expr], f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<Option<Node>> {
        let Some(e) = args.first() else { return self.context_node(f).map(Some) };
        match self.eval(e, f, vars)?.into_nodes("Argument")?.as_slice() {
            [] => Ok(None),
            [n] => Ok(Some(*n)),
            _ => Err(XError::new("XPTY0004", "A sequence of more than one node is not allowed here")),
        }
    }

    fn regex(&self, pattern: &str, flags: &str) -> Res<Rc<regex::Regex>> {
        let key = (Box::from(pattern), Box::from(flags));
        if let Some(r) = self.regexes.borrow().get(&key) {
            return Ok(r.clone());
        }
        let regex = Rc::new(compile(pattern, flags, Flavor::XPath)?);
        self.regexes.borrow_mut().insert(key, regex.clone());
        Ok(regex)
    }

    fn call(&self, func: Func, args: &'a [Expr], f: &Focus<'a>, vars: &mut Frame<'a>) -> Res<Value<'a>> {
        let empty = || Cow::Borrowed("");
        Ok(match func {
            Func::Not | Func::Boolean | Func::Exists | Func::Empty | Func::True | Func::False => {
                let value = match func {
                    Func::Not => !self.ebv(&args[0], f, vars)?,
                    Func::Boolean => self.ebv(&args[0], f, vars)?,
                    Func::Exists => !self.is_empty(&args[0], f, vars)?,
                    Func::Empty => self.is_empty(&args[0], f, vars)?,
                    _ => func == Func::True,
                };
                Value::bool(value)
            }
            Func::Count => Value::int(self.eval(&args[0], f, vars)?.len()),
            Func::Position => Value::int(f.position),
            Func::Last => Value::int(f.size),
            Func::Current => match f.current {
                Some(n) => Value::One(Item::Node(n)),
                None => return Err(XError::new("XTDE1360", "current() is undefined here")),
            },
            Func::Cast(ty) => {
                match self.eval(&args[0], f, vars).and_then(|v| self.atom(v, format_args!("the argument of {ty}()")))? {
                    Some(item) => Value::One(self.cast(item, ty)?),
                    None => Value::Empty,
                }
            }
            Func::Abs | Func::Ceiling | Func::Floor | Func::Round => {
                match self.eval(&args[0], f, vars).and_then(|v| self.numeric(v))? {
                    None => Value::Empty,
                    Some(Item::Int(d)) => Value::One(Item::Int(if func == Func::Abs { d.abs() } else { d })),
                    Some(Item::Dec(d)) => Value::One(Item::Dec(match func {
                        Func::Abs => d.abs(),
                        Func::Ceiling => d.ceiling(),
                        Func::Floor => d.floor(),
                        _ => d.round(),
                    })),
                    Some(other) => {
                        let x = other.number();
                        Value::One(Item::Dbl(match func {
                            Func::Abs => x.abs(),
                            Func::Ceiling => x.ceil(),
                            Func::Floor => x.floor(),
                            _ => round_double(x),
                        }))
                    }
                }
            }
            Func::Number => {
                let item = match args.first() {
                    Some(e) => self.atom(self.eval(e, f, vars)?, "the argument of number()")?,
                    None => Some(self.atomize(self.context(f)?)),
                };
                Value::One(Item::Dbl(item.map_or(f64::NAN, |i| i.number())))
            }
            Func::Sum => {
                let mut total: Option<Item<'a>> = None;
                for item in self.atoms(self.eval(&args[0], f, vars)?) {
                    let next = match item {
                        Item::Untyped(_) => item.cast(Atomic::Double)?,
                        i if i.is_numeric() => i,
                        i => {
                            return Err(XError::new("FORG0006", format!("sum() is not defined for {}", i.type_name())));
                        }
                    };
                    total = Some(match total {
                        None => next,
                        Some(t) => arithmetic(Arith::Add, t, next)?,
                    });
                }
                match (total, args.get(1)) {
                    (Some(t), _) => Value::One(t),
                    (None, Some(zero)) => self.eval(zero, f, vars)?,
                    (None, None) => Value::int(0),
                }
            }
            Func::Min | Func::Max => {
                let want = if func == Func::Min { Ordering::Less } else { Ordering::Greater };
                let mut best: Option<Item<'a>> = None;
                let mut double = false;
                for item in self.atoms(self.eval(&args[0], f, vars)?) {
                    let next = if matches!(item, Item::Untyped(_)) { item.cast(Atomic::Double)? } else { item };
                    if matches!(next, Item::Dbl(d) if d.is_nan()) {
                        return Ok(Value::One(next));
                    }
                    double |= matches!(next, Item::Dbl(_));
                    best = match best {
                        Some(b)
                            if compare(&next, &b).map_err(|e| XError::new("FORG0006", e.message))? != Some(want) =>
                        {
                            Some(b)
                        }
                        _ => Some(next),
                    };
                }
                match best {
                    Some(i) if double => Value::One(i.cast(Atomic::Double)?),
                    best => best.map_or(Value::Empty, Value::One),
                }
            }
            Func::String => match args.first() {
                None => Value::str(self.string_of(self.context(f)?)),
                Some(e) => match self.eval(e, f, vars)? {
                    Value::Empty => Value::str(""),
                    Value::One(i) => Value::str(self.string_of(i)),
                    _ => return Err(XError::new("XPTY0004", "string() requires a single item")),
                },
            },
            Func::StringLength => Value::int(self.text_or_context(args, f, vars, func)?.chars().count()),
            Func::NormalizeSpace => Value::str(normalize_space(self.text_or_context(args, f, vars, func)?)),
            Func::UpperCase => {
                Value::str(self.text(&args[0], f, vars, func)?.map_or_else(empty, |s| Cow::Owned(s.to_uppercase())))
            }
            Func::LowerCase => {
                Value::str(self.text(&args[0], f, vars, func)?.map_or_else(empty, |s| Cow::Owned(s.to_lowercase())))
            }
            Func::Concat => {
                let mut out = String::new();
                for e in args {
                    if let Some(item) = self.atom(self.eval(e, f, vars)?, "an argument of concat()")? {
                        out.push_str(&item.into_text());
                    }
                }
                Value::str(out)
            }
            Func::StringJoin => {
                let items = self.atoms(self.eval(&args[0], f, vars)?);
                let sep = self.text(&args[1], f, vars, func)?.unwrap_or_else(empty);
                Value::str(items.into_iter().map(Item::into_text).collect::<Vec<_>>().join(&sep))
            }
            Func::Contains | Func::StartsWith | Func::EndsWith => {
                let text = self.text(&args[0], f, vars, func)?.unwrap_or_else(empty);
                let part = self.text(&args[1], f, vars, func)?.unwrap_or_else(empty);
                Value::bool(match func {
                    Func::Contains => text.contains(&*part),
                    Func::StartsWith => text.starts_with(&*part),
                    _ => text.ends_with(&*part),
                })
            }
            Func::SubstringBefore | Func::SubstringAfter => {
                let text = self.text(&args[0], f, vars, func)?.unwrap_or_else(empty);
                let part = self.text(&args[1], f, vars, func)?.unwrap_or_else(empty);
                Value::str(match (text.find(&*part), func) {
                    (Some(at), Func::SubstringBefore) => text[..at].to_string(),
                    (Some(at), _) => text[at + part.len()..].to_string(),
                    (None, _) => String::new(),
                })
            }
            Func::Substring => {
                let text = self.text(&args[0], f, vars, func)?.unwrap_or_else(empty);
                let mut bounds = [0.0, f64::INFINITY];
                for (bound, e) in bounds.iter_mut().zip(&args[1..]) {
                    let value = self.eval(e, f, vars)?;
                    let number = self.numeric(value)?.ok_or_else(|| {
                        XError::new("XPTY0004", "An empty sequence is not allowed as a position in substring()")
                    })?;
                    *bound = round_double(number.number());
                }
                Value::str(substring(&text, bounds[0], bounds[1]))
            }
            Func::Translate => {
                let text = self.text(&args[0], f, vars, func)?.unwrap_or_else(empty);
                let from = self.text(&args[1], f, vars, func)?.unwrap_or_else(empty);
                let to: Vec<char> = self.text(&args[2], f, vars, func)?.unwrap_or_else(empty).chars().collect();
                let from: Vec<char> = from.chars().collect();
                self.spend(text.len() * from.len() / 8)?;
                Value::str(
                    text.chars()
                        .filter_map(|c| match from.iter().position(|&x| x == c) {
                            None => Some(c),
                            Some(i) => to.get(i).copied(),
                        })
                        .collect::<String>(),
                )
            }
            Func::Matches => {
                let (text, regex) = self.regex_args(args, 2, f, vars, func)?;
                Value::bool(regex.is_match(&text))
            }
            Func::Replace => {
                let (text, regex) = self.regex_args(args, 3, f, vars, func)?;
                let with = self.text(&args[2], f, vars, func)?.unwrap_or_else(empty);
                if regex.is_match("") {
                    return Err(XError::new("FORX0003", "The regular expression must not match a zero-length string"));
                }
                Value::str(replace(&regex, &text, &with)?)
            }
            Func::Tokenize => {
                let (text, regex) = self.regex_args(args, 2, f, vars, func)?;
                if regex.is_match("") {
                    return Err(XError::new("FORX0003", "The regular expression must not match a zero-length string"));
                }
                if text.is_empty() {
                    return Ok(Value::Empty);
                }
                self.collect(regex.split(&text).map(|s| Item::Str(Cow::Owned(s.to_string()))))?
            }
            Func::StringToCodepoints => {
                let text = self.text(&args[0], f, vars, func)?.unwrap_or_else(empty);
                self.collect(text.chars().map(|c| Item::Int(Decimal::from_int(i64::from(c as u32)))))?
            }
            Func::CodepointsToString => {
                let mut out = String::new();
                for item in self.atoms(self.eval(&args[0], f, vars)?) {
                    let code = self.cast(item, Atomic::Integer)?.number();
                    let c = char::from_u32(code as u32).filter(|&c| code >= 1.0 && f64::from(c as u32) == code);
                    out.push(c.ok_or_else(|| XError::new("FOCH0001", format!("Invalid codepoint {code}")))?);
                }
                Value::str(out)
            }
            Func::Name | Func::LocalName | Func::NamespaceUri => {
                let Some(n) = self.node_or_context(args, f, vars)? else { return Ok(Value::str("")) };
                let doc = self.doc(n);
                match func {
                    Func::Name => Value::str(doc.raw_name(n.id)),
                    Func::LocalName => Value::str(doc.local_name(n.id)),
                    _ => Value::One(Item::Uri(Cow::Borrowed(doc.namespace(n.id)))),
                }
            }
            Func::Root => match self.node_or_context(args, f, vars)? {
                Some(n) => Value::One(Item::Node(Node { doc: n.doc, id: Document::ROOT })),
                None => Value::Empty,
            },
            Func::Document => {
                let name = self.text(&args[0], f, vars, func)?.unwrap_or_else(empty);
                match self.aux.iter().position(|a| **a == *name) {
                    Some(i) => Value::One(Item::Node(Node { doc: i as u32 + 1, id: Document::ROOT })),
                    None => return Err(XError::new("FODC0002", format!("Document {name} is not available"))),
                }
            }
            Func::Reverse => {
                let mut items = self.eval(&args[0], f, vars)?.into_items();
                items.reverse();
                Value::from_items(items)
            }
            Func::DistinctValues => {
                let mut out: Vec<Item<'a>> = Vec::new();
                for item in self.atoms(self.eval(&args[0], f, vars)?) {
                    self.compared(&item, out.len())?;
                    let seen = out.iter().any(|o| match (o, &item) {
                        (Item::Dbl(a), Item::Dbl(b)) if a.is_nan() && b.is_nan() => true,
                        _ => compare(o, &item) == Ok(Some(Ordering::Equal)),
                    });
                    if !seen {
                        out.push(item);
                    }
                }
                Value::from_items(out)
            }
            Func::IndexOf => {
                let items = self.atoms(self.eval(&args[0], f, vars)?);
                let wanted = self
                    .atom(self.eval(&args[1], f, vars)?, "the second argument of index-of()")?
                    .ok_or_else(|| XError::new("XPTY0004", "index-of() requires a value"))?;
                let hits = items.iter().enumerate().filter(|(_, i)| compare(i, &wanted) == Ok(Some(Ordering::Equal)));
                Value::from_items(hits.map(|(i, _)| Item::Int(Decimal::from_int(i as i64 + 1))).collect())
            }
        })
    }

    fn string_of(&self, item: Item<'a>) -> Cow<'a, str> {
        self.atomize(item).into_text()
    }

    /// Text und Muster aus den ersten beiden Argumenten, Schalter an der Stelle `flags`, falls angegeben.
    fn regex_args(
        &self,
        args: &'a [Expr],
        flags: usize,
        f: &Focus<'a>,
        vars: &mut Frame<'a>,
        func: Func,
    ) -> Res<(Cow<'a, str>, Rc<regex::Regex>)> {
        let text = self.text(&args[0], f, vars, func)?.unwrap_or(Cow::Borrowed(""));
        self.spend(text.len())?;
        let missing = || XError::new("XPTY0004", format!("{func:?}() requires a pattern"));
        let pattern = self.text(&args[1], f, vars, func)?.ok_or_else(missing)?;
        let flags = match args.get(flags) {
            Some(e) => self.text(e, f, vars, func)?.unwrap_or(Cow::Borrowed("")),
            None => Cow::Borrowed(""),
        };
        Ok((text, self.regex(&pattern, &flags)?))
    }
}

fn holds(op: Cmp, order: Option<Ordering>) -> bool {
    match order {
        Some(o) => op.holds(o),
        None => op == Cmp::Ne,
    }
}

fn general_pair<'a>(op: Cmp, a: &Item<'a>, b: &Item<'a>) -> Res<bool> {
    let order = match (a, b) {
        (Item::Untyped(s), other) if other.is_numeric() => compare_untyped(s, other)?,
        (other, Item::Untyped(s)) if other.is_numeric() => compare_untyped(s, other)?.map(Ordering::reverse),
        (Item::Untyped(_), Item::Bool(_)) => compare(&a.clone().cast(Atomic::Boolean)?, b)?,
        (Item::Bool(_), Item::Untyped(_)) => compare(a, &b.clone().cast(Atomic::Boolean)?)?,
        (Item::Untyped(_), Item::Date(_)) => compare(&a.clone().cast(Atomic::Date)?, b)?,
        (Item::Date(_), Item::Untyped(_)) => compare(a, &b.clone().cast(Atomic::Date)?)?,
        _ => compare(a, b)?,
    };
    Ok(holds(op, order))
}

/// Vergleicht einen Wert ohne Typ mit einer Zahl. Anders als XPath es vorsieht, steht −0 bei Saxon vor 0 und
/// NaN hinter allen Zahlen. Ist die Zahl selbst NaN, liest er den Wert gar nicht erst.
fn compare_untyped(text: &str, number: &Item<'_>) -> Res<Option<Ordering>> {
    let other = number.number();
    if other.is_nan() {
        return Ok(None);
    }
    let value = parse_double(text)
        .ok_or_else(|| XError::new("FORG0001", format!("Cannot convert string \"{text}\" to a double")))?;
    if value.is_nan() {
        return Ok(Some(Ordering::Greater));
    }
    // Zwei ganze Zahlen vergleicht er als solche, sofern der Text höchstens 15 Stellen hat. Dann gibt es kein −0.
    let digits = trim_xml(text).trim_start_matches('-');
    let whole = matches!(number, Item::Int(_)) && digits.len() <= 15 && digits.bytes().all(|b| b.is_ascii_digit());
    Ok(Some(if whole { value + 0.0 } else { value }.total_cmp(&other)))
}

/// Wahrheitswert einer Folge (`fn:boolean`).
fn truth(value: &Value<'_>) -> Res<bool> {
    let invalid = |what: &str| XError::new("FORG0006", format!("Effective boolean value is not defined for {what}"));
    match value {
        Value::Empty => Ok(false),
        Value::Nodes(_) => Ok(true),
        Value::Many(items) => match items.first() {
            Some(Item::Node(_)) => Ok(true),
            _ => Err(invalid("a sequence of two or more items starting with an atomic value")),
        },
        Value::One(item) => match item {
            Item::Node(_) => Ok(true),
            Item::Bool(b) => Ok(*b),
            Item::Str(s) | Item::Untyped(s) | Item::Uri(s) => Ok(!s.is_empty()),
            Item::Int(d) | Item::Dec(d) => Ok(!d.is_zero()),
            Item::Dbl(d) => Ok(*d != 0.0 && !d.is_nan()),
            Item::Date(_) => Err(invalid("xs:date")),
        },
    }
}

fn arithmetic<'a>(op: Arith, a: Item<'a>, b: Item<'a>) -> Res<Item<'a>> {
    let by_zero = || XError::new("FOAR0001", "Integer division by zero");
    if let (Item::Int(x) | Item::Dec(x), Item::Int(y) | Item::Dec(y)) = (&a, &b) {
        let integer = matches!((&a, &b), (Item::Int(_), Item::Int(_)));
        // Saxon rechnet auf 18 Stellen und auf mehr, wenn der Dividend mehr Nachkommastellen hat als
        // der Divisor. Nullen am Ende zählen dabei nur bei ganzen Zahlen mit.
        let quotient = || {
            let scale = |i: &Item<'_>, d: &Decimal| if matches!(i, Item::Int(_)) { 0 } else { d.stripped_scale() };
            let more = u32::try_from(scale(&a, x) - scale(&b, y)).unwrap_or(0);
            x.div(y, DIVIDE_PRECISION + more).ok_or_else(by_zero)
        };
        let result = match op {
            Arith::Add => x.add(y),
            Arith::Sub => x.sub(y),
            Arith::Mul => x.mul(y),
            Arith::Mod => x.rem(y).ok_or_else(by_zero)?,
            Arith::IDiv => return x.idiv(y).map(Item::Int).ok_or_else(by_zero),
            Arith::Div if integer && x.rem(y).is_some_and(|r| r.is_zero()) => quotient()?,
            Arith::Div => return quotient().map(Item::Dec),
        };
        return Ok(if integer { Item::Int(result) } else { Item::Dec(result) });
    }
    let (x, y) = (a.number(), b.number());
    Ok(Item::Dbl(match op {
        Arith::Add => x + y,
        Arith::Sub => x - y,
        Arith::Mul => x * y,
        Arith::Div => x / y,
        Arith::Mod => x % y,
        Arith::IDiv => {
            if y == 0.0 {
                return Err(by_zero());
            }
            return Item::Dbl(x / y).cast(Atomic::Integer);
        }
    }))
}

/// `fn:round` für Gleitkommazahlen: die Hälfte in Richtung +∞.
fn round_double(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    if (-0.5..0.0).contains(&x) {
        return -0.0;
    }
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

fn normalize_space(s: Cow<'_, str>) -> Cow<'_, str> {
    match s {
        Cow::Borrowed(text) => collapse(text),
        Cow::Owned(text) => Cow::Owned(collapse(&text).into_owned()),
    }
}

/// `fn:substring` mit bereits gerundeten Grenzen.
fn substring(text: &str, start: f64, length: f64) -> String {
    let end = start + length;
    text.chars()
        .enumerate()
        .filter(|&(i, _)| {
            let p = (i + 1) as f64;
            p >= start && p < end
        })
        .map(|(_, c)| c)
        .collect()
}

/// Ersetzung mit `$1`, `\$` und `\\`.
fn replace(regex: &regex::Regex, text: &str, with: &str) -> Res<String> {
    enum Piece {
        Text(String),
        Group(usize),
    }
    let mut pieces = Vec::new();
    let mut chars = with.chars().peekable();
    let mut literal = String::new();
    let invalid = || XError::new("FORX0004", "Invalid replacement string");
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(e @ ('\\' | '$')) => literal.push(e),
                _ => return Err(invalid()),
            },
            '$' => {
                let mut group = chars.next().and_then(|d| d.to_digit(10)).ok_or_else(invalid)? as usize;
                // Weitere Ziffern gehören dazu, solange es so viele Gruppen gibt.
                while let Some(d) = chars.peek().and_then(|d| d.to_digit(10)) {
                    let longer = group * 10 + d as usize;
                    if longer >= regex.captures_len() {
                        break;
                    }
                    group = longer;
                    chars.next();
                }
                pieces.push(Piece::Text(std::mem::take(&mut literal)));
                pieces.push(Piece::Group(group));
            }
            _ => literal.push(c),
        }
    }
    pieces.push(Piece::Text(literal));
    Ok(regex
        .replace_all(text, |caps: &regex::Captures<'_>| {
            pieces
                .iter()
                .map(|p| match p {
                    Piece::Text(t) => t.as_str(),
                    Piece::Group(g) => caps.get(*g).map_or("", |m| m.as_str()),
                })
                .collect::<String>()
        })
        .into_owned())
}
