//! Übersetzte XPath-Ausdrücke.

use super::functions::Func;
use crate::decimal::Decimal;

/// Ein Ausdruck. Namen sind Nummern in [`Names`](super::parse::Names), Variablen feste Plätze.
#[derive(Debug, Clone)]
pub enum Expr {
    Str(Box<str>),
    Int(Decimal),
    Dec(Decimal),
    Dbl(f64),
    Seq(Vec<Expr>),
    /// Variable der laufenden Regel, Funktion oder `for`-Schleife.
    Local(u32),
    /// Globale Variable der Regeldatei.
    Global(u32),
    /// `.`
    Context,
    /// `/`
    Root,
    Path(Box<Path>),
    /// Ausdruck mit Prädikaten, z. B. `(a | b)[1]`.
    Filter(Box<Expr>, Vec<Predicate>),
    Or(Vec<Expr>),
    And(Vec<Expr>),
    /// `=`, `<` …: wahr, wenn irgendein Paar passt.
    General(Cmp, Box<Expr>, Box<Expr>),
    /// `eq`, `lt` …: vergleicht genau zwei Werte.
    Value(Cmp, Box<Expr>, Box<Expr>),
    /// `is`, `<<`, `>>`.
    NodeCmp(NodeCmp, Box<Expr>, Box<Expr>),
    Arith(Arith, Box<Expr>, Box<Expr>),
    Neg(Box<Expr>),
    Plus(Box<Expr>),
    Range(Box<Expr>, Box<Expr>),
    Union(Box<Expr>, Box<Expr>),
    Intersect(Box<Expr>, Box<Expr>),
    Except(Box<Expr>, Box<Expr>),
    If(Box<[Expr; 3]>),
    For(u32, Box<Expr>, Box<Expr>),
    Some(u32, Box<Expr>, Box<Expr>),
    Every(u32, Box<Expr>, Box<Expr>),
    InstanceOf(Box<Expr>, SeqType),
    TreatAs(Box<Expr>, SeqType),
    /// Zieltyp und „leer erlaubt“ (`xs:date?`).
    CastAs(Box<Expr>, Atomic, bool),
    CastableAs(Box<Expr>, Atomic, bool),
    Call(Func, Vec<Expr>),
    /// Mit `xsl:function` vereinbarte Funktion.
    User(u32, Vec<Expr>),
}

#[derive(Debug, Clone)]
pub struct Path {
    /// Ausgangspunkt; ohne Angabe der Kontextknoten.
    pub start: Option<Expr>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone)]
pub enum Step {
    Axis(AxisStep),
    /// Beliebiger Ausdruck als Schritt, z. B. `a/substring(., 1, 2)`.
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub struct AxisStep {
    pub axis: Axis,
    pub test: NodeTest,
    pub predicates: Vec<Predicate>,
}

#[derive(Debug, Clone)]
pub struct Predicate {
    pub expr: Expr,
    /// Kann das Ergebnis von der Stelle in der Folge abhängen (`[1]`, `[last()]`, `[$i]`)?
    pub positional: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Child,
    Descendant,
    DescendantOrSelf,
    Attribute,
    Self_,
    Parent,
    Ancestor,
    AncestorOrSelf,
    FollowingSibling,
    PrecedingSibling,
    Following,
    Preceding,
}

impl Axis {
    /// Achsen, die gegen die Dokumentreihenfolge laufen; das zählt für Positionen.
    pub fn reverse(self) -> bool {
        matches!(self, Axis::Parent | Axis::Ancestor | Axis::AncestorOrSelf | Axis::PrecedingSibling | Axis::Preceding)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeTest {
    /// Name als Nummer in [`Names`](super::parse::Names).
    Name(u32),
    /// `*`
    AnyName,
    /// `cbc:*`
    Namespace(Box<str>),
    /// `*:ID`
    Local(Box<str>),
    /// `node()`
    Node,
    Text,
    Comment,
    Pi(Option<Box<str>>),
    /// `element()`
    Element,
    /// `attribute()`
    Attribute,
    /// `document-node()`
    Document,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Cmp {
    pub fn holds(self, order: std::cmp::Ordering) -> bool {
        match self {
            Cmp::Eq => order.is_eq(),
            Cmp::Ne => order.is_ne(),
            Cmp::Lt => order.is_lt(),
            Cmp::Le => order.is_le(),
            Cmp::Gt => order.is_gt(),
            Cmp::Ge => order.is_ge(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeCmp {
    Is,
    Before,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    IDiv,
    Mod,
}

/// Atomare Typen, die in den Regeldateien vorkommen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Atomic {
    Any,
    String,
    Untyped,
    Boolean,
    Integer,
    Decimal,
    Double,
    Date,
    AnyUri,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemType {
    /// `item()`
    Item,
    Atomic(Atomic),
    Node(NodeTest),
}

/// Wie viele Einträge erlaubt sind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Occurs {
    One,
    Optional,
    Many,
    OneOrMore,
}

/// Typ einer Folge, z. B. `xs:string?`; `None` steht für `empty-sequence()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeqType {
    pub item: Option<ItemType>,
    pub occurs: Occurs,
}
