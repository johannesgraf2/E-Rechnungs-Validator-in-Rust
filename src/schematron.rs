//! Führt kompilierte Schematron-Regeln aus.
//!
//! Die Herausgeber liefern ihre Regeln als XSLT, erzeugt von einem von zwei Übersetzern: SchXslt
//! (KoSIT) oder dem ISO-„Skeleton“ (Factur-X, ältere XRechnung). Beide erzeugen sehr regelmäßige
//! Dateien. Statt XSLT allgemein auszuführen, liest dieses Modul daraus die Regeln selbst:
//! Kontext, Bedingungen, Kennung und Text. Jede Abweichung vom bekannten Aufbau ist ein Fehler
//! beim Laden, damit keine Regel unbemerkt ausfällt.

use crate::outline::{self, XSL};
use crate::write::Quota;
use crate::xml::{Document, Kind, NodeId};
use crate::xpath::ast::SeqType;
use crate::xpath::eval::{Bound, Content, Env, Focus, Frame, Function, Global, Instr, frame};
use crate::xpath::parse::{Locals, Names, Static, is_plain_condition, parse, parse_type};
use crate::xpath::pattern::{Pattern, Target};
use crate::xpath::value::{Node, Res, XError};
use crate::{Load, LoadError, bad};
use std::collections::HashMap;
use std::rc::Rc;

const SVRL: &str = "http://purl.oclc.org/dsdl/svrl";
const SCHXSLT: &str = "https://doi.org/10.5281/zenodo.1495494";

/// Statt eines Platzes: Kein Geschwister heißt gleich.
const ONLY: u32 = u32::MAX;

/// Schreibweise der Fundstelle; jeder Übersetzer hat seine eigene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocationStyle {
    /// `/Q{urn:…}Invoice[1]/Q{urn:…}ID[1]`
    Braced,
    /// `/*:Invoice[namespace-uri()='urn:…'][1]`
    Wildcard,
    /// `/*[local-name()='Invoice']/*[local-name()='ID'][2]`
    LocalName,
    /// `/ubl:Invoice/cbc:ID[2]`; die Nummer nur, wenn gleichnamige Elemente davor stehen.
    Prefixed,
    /// `/ubl:Invoice/cbc:ID[1]`; die Nummer überall außer am Wurzelelement.
    PrefixedNumbered,
}

/// Vorlagen und Funktionen, die Fundstellen schreiben, als Bauplan (siehe `outline`).
const LOCATIONS: [(&str, LocationStyle); 5] = [
    (
        "apply-templates mode=schematron-get-full-path select=parent::*|/|choose|when test=namespace-uri()=''|\
         value-of select=name()|otherwise|*:|value-of select=local-name()|[namespace-uri()='|\
         value-of select=namespace-uri()|']|variable name=preceding select=count(preceding-sibling::*\
         [local-name()=local-name(current()) and namespace-uri() = namespace-uri(current())])|[|\
         value-of select=1+ $preceding|]",
        LocationStyle::Wildcard,
    ),
    (
        "apply-templates mode=schematron-get-full-path select=parent::*|/|choose|when test=namespace-uri()=''|\
         value-of select=name()|variable name=p_1 select=1+ count(preceding-sibling::*[name()=name(current())])|\
         if test=$p_1>1 or following-sibling::*[name()=name(current())]|[|value-of select=$p_1|]|otherwise|\
         *[local-name()='|value-of select=local-name()|']|\
         variable name=p_2 select=1+ count(preceding-sibling::*[local-name()=local-name(current())])|\
         if test=$p_2>1 or following-sibling::*[local-name()=local-name(current())]|[|value-of select=$p_2|]",
        LocationStyle::LocalName,
    ),
    (
        "for-each select=ancestor-or-self::*|/|value-of select=name(.)|\
         if test=preceding-sibling::*[name(.)=name(current())]|[|\
         value-of select=count(preceding-sibling::*[name(.)=name(current())])+1|]|\
         if test=not(self::*)|/@|value-of select=name(.)",
        LocationStyle::Prefixed,
    ),
    (
        "for-each select=ancestor-or-self::*|/|value-of select=name(.)|if test=parent::*|[|\
         value-of select=count(preceding-sibling::*[name(.)=name(current())])+1|]|\
         if test=not(self::*)|/@|value-of select=name(.)",
        LocationStyle::PrefixedNumbered,
    ),
    (
        "param as=node() name=node|variable as=xs:string* name=segments|\
         for-each select=($node/ancestor-or-self::node())|variable name=position|number level=single|choose|\
         when test=. instance of element()|\
         value-of select=concat('Q{', namespace-uri(.), '}', local-name(.), '[', $position, ']')|\
         when test=. instance of attribute()|\
         value-of select=concat('@Q{', namespace-uri(.), '}', local-name(.))|\
         when test=. instance of processing-instruction()|\
         value-of select=concat('processing-instruction(\"', name(.), '\")[', $position, ']')|\
         when test=. instance of comment()|value-of select=concat('comment()[', $position, ']')|\
         when test=. instance of text()|value-of select=concat('text()[', $position, ']')|otherwise|\
         value-of select=concat('/', string-join($segments, '/'))",
        LocationStyle::Braced,
    ),
];

/// Verstoß gegen eine Regel oder Hinweis daraus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub id: Option<String>,
    pub flag: Option<String>,
    pub role: Option<String>,
    /// Bedingung wie in der Regeldatei.
    pub test: String,
    pub text: String,
    pub location: String,
    pub node: NodeId,
    /// `successful-report` statt `failed-assert`.
    pub report: bool,
}

/// Ergebnis einer Regeldatei.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// So oft meldet die Regeldatei, dass eine Regel zutraf. Manche Dateien melden es nie.
    pub fired: usize,
    /// Zahl aller Verstöße und Hinweise.
    pub failed: usize,
    /// Die Verstöße und Hinweise. Werden es zu viele, steht am Ende zu jeder Regel, wie viele fehlen.
    pub findings: Vec<Finding>,
}

#[derive(Debug)]
enum Statement {
    Compute(Instr),
    Check(Box<Check>),
}

#[derive(Debug)]
struct Check {
    /// Der Verstoß gilt, wenn die Bedingung diesen Wert hat.
    violated_when: bool,
    condition: crate::xpath::ast::Expr,
    test: String,
    id: Option<String>,
    flag: Option<String>,
    role: Option<String>,
    text: Vec<Piece>,
    report: bool,
}

impl Check {
    fn finding(&self, text: String, location: String, node: NodeId) -> Finding {
        Finding {
            id: self.id.clone(),
            flag: self.flag.clone(),
            role: self.role.clone(),
            test: self.test.clone(),
            text,
            location,
            node,
            report: self.report,
        }
    }
}

#[derive(Debug)]
enum Piece {
    Text(String),
    Value(crate::xpath::ast::Expr),
}

#[derive(Debug)]
struct Rule {
    context: Pattern,
    priority: f64,
    statements: Vec<Statement>,
    size: u32,
    /// Meldet die Regeldatei, dass die Regel zutraf (`svrl:fired-rule`)?
    announced: bool,
}

/// Ein Schematron-Muster: Je Knoten feuert höchstens die erste passende Regel.
#[derive(Debug, Default)]
struct Group {
    /// Höchster Vorrang zuerst.
    rules: Vec<Rule>,
    /// Besucht der Durchlauf auch Attribute?
    attributes: bool,
    /// Besucht der Durchlauf auch Text, Kommentare und Verarbeitungsanweisungen?
    others: bool,
}

/// Geladene Regeldatei; unveränderlich und beliebig oft verwendbar.
#[derive(Debug)]
pub struct RuleSet {
    names: Names,
    globals: Vec<Global>,
    functions: Vec<Function>,
    groups: Vec<Group>,
    aux_names: Vec<String>,
    aux: Vec<Document>,
    style: LocationStyle,
}

impl RuleSet {
    /// Lädt eine kompilierte Regeldatei. `read` liefert die Codelisten, auf die sie verweist.
    pub fn load(bytes: &[u8], read: &dyn Fn(&str) -> std::io::Result<Vec<u8>>) -> Load<RuleSet> {
        let doc = Document::parse(bytes).map_err(|e| LoadError(e.to_string()))?;
        let mut aux_names = Vec::new();
        let mut aux = Vec::new();
        for name in referenced_documents(doc.source()) {
            let bytes = read(&name).map_err(|e| LoadError(format!("{name}: {e}")))?;
            aux.push(Document::parse_indexed(&bytes).map_err(|e| LoadError(format!("{name}: {e}")))?);
            aux_names.push(name);
        }
        let mut loader = Loader::new(&doc);
        loader.load()?;
        Ok(RuleSet {
            names: loader.names,
            globals: loader.globals,
            functions: loader.functions,
            groups: loader.groups,
            aux_names,
            aux,
            style: loader.style,
        })
    }

    /// Anzahl der Regeln (Kontexte).
    pub fn rule_count(&self) -> usize {
        self.groups.iter().map(|g| g.rules.len()).sum()
    }

    /// Wendet alle Regeln an. Hinweise aus `sch:report` zählen nur mit `reports` auch dann, wenn die Regel
    /// ihnen keine Gewichtung gibt.
    ///
    /// Ein Fehler bricht die Prüfung ab, wie es der XSLT-Prozessor täte. Mit der Kennung
    /// [`XError::REFUSED`] gibt es stattdessen kein Ergebnis.
    pub fn run(&self, doc: &Document, reports: bool) -> Res<Outcome> {
        let mut run = Run::new(self, doc, reports);
        let result = self.groups.iter().try_for_each(|group| run.group(group));
        run.env.finish(result)?;
        for (check, count) in run.omitted {
            let text = format!("Weitere Meldungen zu dieser Regel sind nicht aufgeführt (Anzahl: {count}).");
            run.outcome.findings.push(check.finding(text, "/".into(), Document::ROOT));
        }
        Ok(run.outcome)
    }
}

/// Prüfung eines Dokuments.
struct Run<'a> {
    env: Env<'a>,
    doc: &'a Document,
    style: LocationStyle,
    reports: bool,
    /// Je Knoten sein Platz in der Fundstelle, siehe [`Run::place`]; 0, solange er nicht ermittelt ist.
    places: Vec<u32>,
    quota: Quota,
    /// Bedingungen, deren weitere Verstöße der Bericht nicht mehr einzeln aufführt, und deren Zahl.
    omitted: Vec<(&'a Check, usize)>,
    outcome: Outcome,
}

impl<'a> Run<'a> {
    fn new(rules: &'a RuleSet, doc: &'a Document, reports: bool) -> Run<'a> {
        let docs = std::iter::once(doc).chain(&rules.aux).map(|d| Bound::new(d, &rules.names)).collect();
        Run {
            env: Env::new(docs, &rules.aux_names, &rules.functions, &rules.globals),
            doc,
            style: rules.style,
            reports,
            places: vec![0; doc.len() as usize],
            quota: Quota::default(),
            omitted: Vec::new(),
            outcome: Outcome::default(),
        }
    }

    fn group(&mut self, group: &'a Group) -> Res<()> {
        let doc = self.doc;
        // Regeln je Name; so prüft jeder Knoten nur die Regeln, die überhaupt passen können.
        let mut by_element: HashMap<u32, Vec<usize>> = HashMap::new();
        let mut by_attribute: HashMap<u32, Vec<usize>> = HashMap::new();
        let mut any: Vec<usize> = Vec::new();
        for (i, rule) in group.rules.iter().enumerate() {
            for target in rule.context.targets() {
                let (map, name) = match target {
                    Target::Element(n) => (&mut by_element, n),
                    Target::Attribute(n) => (&mut by_attribute, n),
                    Target::Any => {
                        any.push(i);
                        continue;
                    }
                };
                let list = map.entry(self.env.docs[0].name(name)).or_default();
                if list.last() != Some(&i) {
                    list.push(i);
                }
            }
        }
        by_element.remove(&crate::xml::NONE);
        by_attribute.remove(&crate::xml::NONE);
        if !any.is_empty() || (group.attributes && !by_attribute.is_empty()) || doc.elements_named(0).is_none() {
            for id in 0..doc.len() {
                let map = match doc.kind(id) {
                    Kind::Element => &by_element,
                    Kind::Attribute if group.attributes => &by_attribute,
                    Kind::Text | Kind::Comment | Kind::Pi if !group.others => continue,
                    Kind::Attribute => continue,
                    _ => &HashMap::new(),
                };
                let named = map.get(&doc.name_id(id)).map_or(&[][..], |v| v);
                if named.is_empty() && any.is_empty() {
                    continue;
                }
                let mut candidates = [named, &any].concat();
                candidates.sort_unstable();
                candidates.dedup();
                self.fire(group, &candidates, id)?;
            }
            return Ok(());
        }
        let mut nodes: Vec<(NodeId, &[usize])> = Vec::new();
        for (&name, rules) in &by_element {
            let list = doc.elements_named(name).unwrap_or(&[]);
            nodes.extend(list.iter().map(|&id| (id, rules.as_slice())));
        }
        nodes.sort_unstable_by_key(|n| n.0);
        nodes.into_iter().try_for_each(|(id, rules)| self.fire(group, rules, id))
    }

    /// Erste passende Regel auf einen Knoten anwenden.
    fn fire(&mut self, group: &'a Group, candidates: &[usize], id: NodeId) -> Res<()> {
        let node = Node { doc: 0, id };
        let Some(rule) = candidates.iter().map(|&i| &group.rules[i]).find(|r| r.context.matches(&self.env, node))
        else {
            return Ok(());
        };
        self.outcome.fired += usize::from(rule.announced);
        let focus = Focus::node(node);
        let mut vars: Frame<'a> = frame(rule.size);
        for statement in &rule.statements {
            match statement {
                Statement::Compute(instr) => {
                    self.env.run(std::slice::from_ref(instr), &focus, &mut vars, &mut Vec::new())?;
                }
                Statement::Check(check) => {
                    if check.report && check.flag.is_none() && !self.reports {
                        continue;
                    }
                    let violated = self.env.ebv(&check.condition, &focus, &mut vars).map_err(|e| {
                        let rule = check.id.as_deref().unwrap_or("ohne Kennung");
                        XError::new(e.code, format!("{} (Regel {rule}, {})", e.message, self.location(id)))
                    })?;
                    if violated != check.violated_when {
                        continue;
                    }
                    let mut text = String::new();
                    for piece in &check.text {
                        match piece {
                            Piece::Text(t) => text.push_str(t),
                            Piece::Value(e) => text.push_str(&self.env.value_of(e, &focus, &mut vars)?),
                        }
                    }
                    self.report(check, text, id);
                }
            }
        }
        Ok(())
    }

    fn report(&mut self, check: &'a Check, text: String, id: NodeId) {
        self.outcome.failed += 1;
        if self.quota.is_full() {
            match self.omitted.iter_mut().find(|(c, _)| std::ptr::eq(*c, check)) {
                Some((_, count)) => *count += 1,
                None => self.omitted.push((check, 1)),
            }
            return;
        }
        let location = self.location(id);
        self.quota.add(&[&text, &location, &check.test]);
        self.outcome.findings.push(check.finding(text, location, id));
    }

    /// Fundstelle in der Schreibweise des Übersetzers.
    fn location(&mut self, id: NodeId) -> String {
        // Die Vorlage des ISO-Skeletons kennt nur Elemente. Bei allem anderen greift die eingebaute
        // Vorlage von XSLT, und die schreibt den Wert.
        if self.style != LocationStyle::Braced && !self.doc.is_element(id) {
            return self.doc.string_value(id).into_owned();
        }
        let mut path = vec![id];
        while let Some(p) = self.doc.parent(path[path.len() - 1]) {
            path.push(p);
        }
        let mut out = String::new();
        for &n in path.iter().rev() {
            self.step(n, &mut out);
        }
        if out.is_empty() { "/".into() } else { out }
    }

    fn step(&mut self, n: NodeId, out: &mut String) {
        let doc = self.doc;
        let (ns, local, raw) = (doc.namespace(n), doc.local_name(n), doc.raw_name(n));
        out.push_str(&match (doc.kind(n), self.style) {
            (Kind::Root, _) => return,
            (Kind::Element, LocationStyle::Braced) => format!("/Q{{{ns}}}{local}[{}]", self.place(n)),
            (Kind::Element, LocationStyle::Wildcard) if ns.is_empty() => format!("/{raw}[{}]", self.place(n)),
            (Kind::Element, LocationStyle::Wildcard) => {
                format!("/*:{local}[namespace-uri()='{ns}'][{}]", self.place(n))
            }
            (Kind::Element, LocationStyle::LocalName) => {
                let step = if ns.is_empty() { raw.into() } else { format!("*[local-name()='{local}']") };
                match self.place(n) {
                    ONLY => format!("/{step}"),
                    place => format!("/{step}[{place}]"),
                }
            }
            (Kind::Element, LocationStyle::Prefixed) => match self.place(n) {
                1 => format!("/{raw}"),
                place => format!("/{raw}[{place}]"),
            },
            (Kind::Element, LocationStyle::PrefixedNumbered) if n == doc.root_element() => format!("/{raw}"),
            (Kind::Element, LocationStyle::PrefixedNumbered) => format!("/{raw}[{}]", self.place(n)),
            (Kind::Attribute, _) => format!("/@Q{{{ns}}}{local}"),
            (Kind::Text, _) => format!("/text()[{}]", self.place(n)),
            (Kind::Comment, _) => format!("/comment()[{}]", self.place(n)),
            (Kind::Pi, _) => format!("/processing-instruction(\"{local}\")[{}]", self.place(n)),
        });
    }

    /// Platz eines Knotens unter den Geschwistern, die der Schritt in der Fundstelle meint. Die Vorlagen der
    /// Übersetzer zählen teils nach dem geschriebenen Namen. Stehen dort zwei Präfixe für denselben Namensraum,
    /// führt ihre Fundstelle zum falschen Element, diese nicht.
    ///
    /// Gezählt werden immer alle Geschwister auf einmal: Bei vielen Fundstellen dauerte es sonst im Quadrat ihrer
    /// Zahl.
    fn place(&mut self, n: NodeId) -> u32 {
        let doc = self.doc;
        if self.places[n as usize] == 0
            && let Some(parent) = doc.parent(n)
        {
            let mut counts: HashMap<(Kind, &str, &str), u32> = HashMap::new();
            // Nach dieser Eigenschaft zählt der Knoten selbst, nach der zweiten zählt er für andere mit.
            let keys = |n: NodeId| {
                let (kind, ns, local) = (doc.kind(n), doc.namespace(n), doc.local_name(n));
                let (exact, by_local) = ((kind, ns, local), (kind, "*", local));
                match self.style {
                    LocationStyle::LocalName if ns.is_empty() => (exact, Some(by_local)),
                    LocationStyle::LocalName => (by_local, None),
                    _ => (exact, None),
                }
            };
            for c in doc.children(parent) {
                let (own, other) = keys(c);
                if let Some(other) = other {
                    *counts.entry(other).or_default() += 1;
                }
                let count = counts.entry(own).or_default();
                *count += 1;
                self.places[c as usize] = *count;
            }
            if self.style == LocationStyle::LocalName {
                for c in doc.children(parent).filter(|&c| counts[&keys(c).0] == 1) {
                    self.places[c as usize] = ONLY;
                }
            }
        }
        self.places[n as usize]
    }
}

/// Schreibt eine der Anweisungen Text (`xsl:value-of`, `xsl:text`)?
fn returns_text(body: &[Instr]) -> bool {
    body.iter().any(|i| match i {
        Instr::ValueOf(_) => true,
        Instr::Choose(branches, otherwise) => branches.iter().any(|b| returns_text(&b.1)) || returns_text(otherwise),
        Instr::Let(..) | Instr::Sequence(_) => false,
    })
}

/// Dateinamen aus `document('…')`.
fn referenced_documents(source: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (at, _) in source.match_indices("document('") {
        let rest = &source[at + 10..];
        if let Some(end) = rest.find('\'') {
            let name = &rest[..end];
            if !out.iter().any(|n| n == name) {
                out.push(name.into());
            }
        }
    }
    out
}

struct Loader<'d> {
    doc: &'d Document,
    names: Names,
    globals: Vec<Global>,
    functions: Vec<Function>,
    groups: Vec<Group>,
    style: LocationStyle,
    global_index: HashMap<Box<str>, u32>,
    conditions: Vec<bool>,
    function_index: HashMap<(Box<str>, Box<str>, u32), u32>,
    /// Zuletzt ermittelte Präfixe: Die meisten Stellen einer Datei teilen sie.
    namespaces: (u32, Rc<Vec<(String, String)>>),
}

impl<'d> Loader<'d> {
    fn new(doc: &'d Document) -> Loader<'d> {
        Loader {
            doc,
            names: Names::default(),
            globals: Vec::new(),
            functions: Vec::new(),
            groups: Vec::new(),
            style: LocationStyle::Wildcard,
            global_index: HashMap::new(),
            conditions: Vec::new(),
            function_index: HashMap::new(),
            namespaces: (u32::MAX - 1, Rc::default()),
        }
    }

    fn is(&self, id: NodeId, ns: &str, local: &str) -> bool {
        self.doc.is_element(id) && self.doc.local_name(id) == local && self.doc.namespace(id) == ns
    }

    fn xsl(&self, id: NodeId, local: &str) -> bool {
        self.is(id, XSL, local)
    }

    fn need_attr(&self, id: NodeId, name: &str) -> Load<&'d str> {
        match self.doc.attr(id, name) {
            Some(v) => Ok(v),
            None => bad(format!("{}: Attribut {name} fehlt an {}", self.place(id), self.doc.raw_name(id))),
        }
    }

    fn place(&self, id: NodeId) -> String {
        format!("Zeile {}", self.doc.start(id).0)
    }

    /// Kindelemente ohne Kommentare; anderer Text als Leerraum ist ein Fehler.
    fn elements(&self, id: NodeId) -> Load<Vec<NodeId>> {
        let mut out = Vec::new();
        for c in self.doc.children(id) {
            match self.doc.kind(c) {
                Kind::Element => out.push(c),
                Kind::Text if !self.doc.value(c).trim().is_empty() => {
                    return bad(format!("{}: unerwarteter Text in {}", self.place(c), self.doc.raw_name(id)));
                }
                _ => {}
            }
        }
        Ok(out)
    }

    fn location_style(&self, id: NodeId) -> Load<LocationStyle> {
        // Manche Fassungen schreiben `1 + $preceding`.
        let outline = outline::body(self.doc, id).replace("=1 + $", "=1+ $");
        match LOCATIONS.iter().find(|l| l.0 == outline) {
            Some(l) => Ok(l.1),
            None => bad(format!("{}: unbekannte Schreibweise der Fundstelle", self.place(id))),
        }
    }

    fn with_statics<T>(&mut self, id: NodeId, what: impl FnOnce(&mut Static<'_>) -> Result<T, String>) -> Load<T> {
        let scope = self.doc.scope(id);
        if self.namespaces.0 != scope {
            let list = self.doc.namespaces(id).into_iter().map(|(p, u)| (p.to_string(), u.to_string())).collect();
            self.namespaces = (scope, Rc::new(list));
        }
        let namespaces = self.namespaces.1.clone();
        let mut statics = Static {
            names: &mut self.names,
            namespaces: &namespaces,
            default_ns: "",
            globals: &self.global_index,
            conditions: &self.conditions,
            functions: &self.function_index,
        };
        what(&mut statics).map_err(|e| LoadError(format!("{}: {e}", self.place(id))))
    }

    fn expr(&mut self, id: NodeId, text: &str, locals: &mut Locals) -> Load<crate::xpath::ast::Expr> {
        self.with_statics(id, |s| parse(text, s, locals))
    }

    fn attr_expr(&mut self, id: NodeId, name: &str, locals: &mut Locals) -> Load<crate::xpath::ast::Expr> {
        let text = self.need_attr(id, name)?;
        self.expr(id, text, locals)
    }

    fn type_of(&mut self, id: NodeId) -> Load<Option<SeqType>> {
        match self.doc.attr(id, "as") {
            None => Ok(None),
            Some(t) => self.with_statics(id, |s| parse_type(t, s)).map(Some),
        }
    }

    fn load(&mut self) -> Load<()> {
        let doc = self.doc;
        let root = doc.root_element();
        if !(self.xsl(root, "stylesheet") || self.xsl(root, "transform")) {
            return bad("Das ist keine kompilierte Schematron-Datei (kein XSLT).");
        }
        if doc.attr(root, "xpath-default-namespace").is_some() {
            return bad("xpath-default-namespace wird nicht unterstützt.");
        }
        let children = self.elements(root)?;
        // Erst alle Namen, dann die Inhalte: Funktionen und Variablen dürfen vorgreifen.
        let mut globals = Vec::new();
        let mut functions = Vec::new();
        let mut templates = Vec::new();
        for &c in &children {
            match (doc.namespace(c), doc.local_name(c)) {
                (XSL, "template") => templates.push(c),
                (XSL, "function") => {
                    let name = self.need_attr(c, "name")?;
                    // Baut die Fundstelle; das macht hier `RuleSet::location`.
                    if doc.lookup_prefix(c, name.split(':').next().unwrap_or("")) == Some(SCHXSLT) {
                        continue;
                    }
                    let Some((prefix, local)) = name.split_once(':') else {
                        return bad(format!("{}: Funktion {name} ohne Präfix", self.place(c)));
                    };
                    let ns = doc.lookup_prefix(c, prefix).unwrap_or("");
                    let arity = doc.child_elements(c).filter(|&p| self.xsl(p, "param")).count() as u32;
                    let index = functions.len() as u32;
                    self.function_index.insert((ns.into(), local.into(), arity), index);
                    functions.push(c);
                }
                (XSL, "variable" | "param") => {
                    let name = self.need_attr(c, "name")?;
                    // Beschreibt nur den Aufruf der Regeldatei, nicht die Rechnung.
                    let technical = matches!(
                        name,
                        "schxslt.validate.initial-document-uri"
                            | "archiveDirParameter"
                            | "archiveNameParameter"
                            | "fileNameParameter"
                            | "fileDirParameter"
                            | "document-uri"
                    );
                    if !technical {
                        self.global_index.insert(name.into(), globals.len() as u32);
                        globals.push(c);
                    }
                }
                (XSL, "output") => {}
                (XSL, other) => return bad(format!("{}: xsl:{other} wird nicht unterstützt", self.place(c))),
                // Angaben zum Übersetzer und Titeltexte.
                _ => {}
            }
        }
        for c in functions {
            let function = self.function(c)?;
            self.functions.push(function);
        }
        for c in globals {
            let mut locals = Locals::default();
            let (ty, content) = self.variable(c, &mut locals)?;
            let name = self.need_attr(c, "name")?.to_string();
            let condition = match (&content, &ty) {
                (Content::Select(e), None) => is_plain_condition(e, &self.conditions),
                _ => false,
            };
            self.conditions.push(condition);
            self.globals.push(Global { name, ty, content, size: locals.size });
        }
        let schxslt = children.iter().find(|&&c| {
            self.xsl(c, "function")
                && doc
                    .attr(c, "name")
                    .is_some_and(|n| doc.lookup_prefix(c, n.split(':').next().unwrap_or("")) == Some(SCHXSLT))
        });
        if let Some(&location) = schxslt {
            self.style = self.location_style(location)?;
            self.schxslt(&templates)?;
        } else {
            self.style = self.skeleton_location(&templates)?;
            self.skeleton(&templates)?;
        }
        for group in &mut self.groups {
            // Bei gleichem Vorrang gewinnt in XSLT die Vorlage, die weiter hinten steht.
            group.rules.reverse();
            group.rules.sort_by(|a, b| b.priority.total_cmp(&a.priority));
        }
        if self.groups.iter().all(|g| g.rules.is_empty()) {
            return bad("Die Datei enthält keine Schematron-Regeln.");
        }
        Ok(())
    }

    fn function(&mut self, id: NodeId) -> Load<Function> {
        let mut locals = Locals::default();
        let mut params = Vec::new();
        let mut body = Vec::new();
        for c in self.elements(id)? {
            if self.xsl(c, "param") {
                locals.declare(self.need_attr(c, "name")?);
                params.push(self.type_of(c)?);
            } else {
                body.push(c);
            }
        }
        let body = self.instructions(&body, &mut locals)?;
        let name = self.need_attr(id, "name")?.to_string();
        let result = self.type_of(id)?;
        if result.is_none() && returns_text(&body) {
            // Das Ergebnis wäre ein Textknoten; den bildet die Auswertung nur mit Typangabe nach.
            return bad(format!("{}: Funktion {name} liefert Text ohne Typangabe", self.place(id)));
        }
        Ok(Function { name, params, result, body, size: locals.size })
    }

    /// Typ und Wert von `xsl:variable` oder `xsl:param`.
    fn variable(&mut self, id: NodeId, locals: &mut Locals) -> Load<(Option<SeqType>, Content)> {
        let ty = self.type_of(id)?;
        if self.doc.attr(id, "select").is_some() {
            return Ok((ty, Content::Select(self.attr_expr(id, "select", locals)?)));
        }
        let mark = locals.mark();
        let mut body = Vec::new();
        for c in self.doc.children(id) {
            match self.doc.kind(c) {
                Kind::Text if self.doc.value(c).trim().is_empty() => {}
                Kind::Text => {
                    let text = crate::xpath::ast::Expr::Str(self.doc.value(c).into());
                    body.push(Instr::ValueOf(text));
                }
                Kind::Element => body.extend(self.instructions(&[c], locals)?),
                _ => {}
            }
        }
        locals.forget(mark);
        Ok((ty, Content::Body(body)))
    }

    fn instructions(&mut self, ids: &[NodeId], locals: &mut Locals) -> Load<Vec<Instr>> {
        let mark = locals.mark();
        let mut out = Vec::new();
        for &c in ids {
            if self.doc.namespace(c) != XSL {
                return bad(format!("{}: {} wird nicht unterstützt", self.place(c), self.doc.raw_name(c)));
            }
            out.push(match self.doc.local_name(c) {
                "variable" => self.declaration(c, locals)?,
                "sequence" => Instr::Sequence(self.attr_expr(c, "select", locals)?),
                "value-of" if self.doc.attr(c, "separator").is_none() => {
                    Instr::ValueOf(self.attr_expr(c, "select", locals)?)
                }
                "text" => Instr::ValueOf(crate::xpath::ast::Expr::Str(self.doc.string_value(c).into())),
                "if" => {
                    let test = self.attr_expr(c, "test", locals)?;
                    let body = self.elements(c)?;
                    Instr::Choose(vec![(test, self.instructions(&body, locals)?)], Vec::new())
                }
                "choose" => {
                    let mut branches = Vec::new();
                    let mut otherwise = Vec::new();
                    for b in self.elements(c)? {
                        let body = self.elements(b)?;
                        if self.xsl(b, "when") {
                            let test = self.attr_expr(b, "test", locals)?;
                            branches.push((test, self.instructions(&body, locals)?));
                        } else {
                            otherwise = self.instructions(&body, locals)?;
                        }
                    }
                    Instr::Choose(branches, otherwise)
                }
                other => return bad(format!("{}: xsl:{other} wird nicht unterstützt", self.place(c))),
            });
        }
        locals.forget(mark);
        Ok(out)
    }

    fn declaration(&mut self, id: NodeId, locals: &mut Locals) -> Load<Instr> {
        let (ty, content) = self.variable(id, locals)?;
        let slot = locals.declare(self.need_attr(id, "name")?);
        Ok(Instr::Let(slot, ty, content))
    }

    fn context(&mut self, id: NodeId) -> Load<(Pattern, f64)> {
        let mut locals = Locals::default();
        let expr = self.attr_expr(id, "match", &mut locals)?;
        let pattern = Pattern::new(expr, locals.size).map_err(|e| {
            LoadError(format!("{}: {e} \"{}\"", self.place(id), self.doc.attr(id, "match").unwrap_or("")))
        })?;
        let priority = self.need_attr(id, "priority")?;
        match priority.trim().parse() {
            Ok(p) => Ok((pattern, p)),
            Err(_) => bad(format!("{}: ungültiger Vorrang {priority}", self.place(id))),
        }
    }

    // --- SchXslt -----------------------------------------------------------------------------

    fn schxslt(&mut self, templates: &[NodeId]) -> Load<()> {
        let doc = self.doc;
        // Reihenfolge der Schematron-Muster im Bericht.
        let mut order: Vec<&str> = Vec::new();
        for &t in templates {
            for d in doc.child_elements(t).filter(|&d| self.is(d, SCHXSLT, "document")) {
                for c in doc.child_elements(d) {
                    if self.is(c, SCHXSLT, "pattern") {
                        order.push(self.need_attr(c, "id")?);
                    } else if !(self.xsl(c, "apply-templates") && doc.attr(c, "select") == Some("root()")) {
                        return bad(format!("{}: unbekannter Aufbau (Dokument)", self.place(c)));
                    }
                }
            }
        }
        for _ in &order {
            self.groups.push(Group { attributes: true, others: true, ..Group::default() });
        }
        for &t in templates {
            let body = self.elements(t)?;
            if body
                .first()
                .is_none_or(|&p| !(self.xsl(p, "param") && doc.attr(p, "name") == Some("schxslt:patterns-matched")))
            {
                // Rahmen: Einstieg, Durchlauf über alle Knoten.
                let known = doc.attr(t, "name").is_some()
                    || matches!(doc.attr(t, "match"), Some("root()" | "/" | "*" | "text() | @*"));
                if !known {
                    return bad(format!("{}: unbekannte Vorlage", self.place(t)));
                }
                continue;
            }
            let (context, priority) = self.context(t)?;
            let mut locals = Locals::default();
            let mut statements = Vec::new();
            for &c in &body[1..body.len() - 1] {
                if !self.xsl(c, "variable") {
                    return bad(format!("{}: unbekannter Aufbau (Regel)", self.place(c)));
                }
                statements.push(Statement::Compute(self.declaration(c, &mut locals)?));
            }
            let choose = body[body.len() - 1];
            let branches = self.elements(choose)?;
            let [when, otherwise] = branches[..] else {
                return bad(format!("{}: unbekannter Aufbau (Auswahl)", self.place(choose)));
            };
            let inner = self.elements(otherwise)?;
            let &[rule, next] = inner.as_slice() else {
                return bad(format!("{}: unbekannter Aufbau (Regel)", self.place(otherwise)));
            };
            if !self.xsl(when, "when") || !self.is(rule, SCHXSLT, "rule") || !self.xsl(next, "next-match") {
                return bad(format!("{}: unbekannter Aufbau (Regel)", self.place(rule)));
            }
            let pattern = self.need_attr(rule, "pattern")?;
            let matched = format!("$schxslt:patterns-matched[. = '{pattern}']");
            let Some(group) =
                order.iter().position(|o| *o == pattern).filter(|_| doc.attr(when, "test") == Some(&matched))
            else {
                return bad(format!("{}: unbekanntes Muster {pattern}", self.place(rule)));
            };
            let mut announced = false;
            for c in self.elements(rule)? {
                if self.is(c, SVRL, "fired-rule") {
                    announced = true;
                    continue;
                }
                if self.xsl(c, "variable") {
                    statements.push(Statement::Compute(self.declaration(c, &mut locals)?));
                    continue;
                }
                let inner = if self.xsl(c, "if") { self.elements(c)? } else { Vec::new() };
                let &[result] = inner.as_slice() else {
                    return bad(format!("{}: unbekannter Aufbau (Bedingung)", self.place(c)));
                };
                let condition = self.attr_expr(c, "test", &mut locals)?;
                statements.push(Statement::Check(Box::new(self.check(result, condition, true, &mut locals)?)));
            }
            self.groups[group].rules.push(Rule { context, priority, statements, size: locals.size, announced });
        }
        Ok(())
    }

    // --- ISO-Skeleton ------------------------------------------------------------------------

    /// Folgt dem Verweis von der allgemeinen Vorlage auf die, die Fundstellen schreibt.
    fn skeleton_location(&self, templates: &[NodeId]) -> Load<LocationStyle> {
        let find = |mode: &str, matching: &[&str]| {
            let mut hits = templates.iter().copied().filter(|&t| {
                self.doc.attr(t, "mode") == Some(mode)
                    && self.doc.attr(t, "match").is_some_and(|m| matching.contains(&m))
            });
            hits.next().filter(|_| hits.next().is_none())
        };
        let Some(select) = find("schematron-select-full-path", &["*"]) else {
            return bad("Die Vorlage für Fundstellen fehlt.");
        };
        let outline = outline::body(self.doc, select);
        let target = outline.strip_prefix("apply-templates mode=").and_then(|o| o.strip_suffix(" select=."));
        match target.and_then(|mode| find(mode, &["*", "node() | @*"])) {
            Some(template) => self.location_style(template),
            None => bad(format!("{}: unbekannte Schreibweise der Fundstelle", self.place(select))),
        }
    }

    fn skeleton(&mut self, templates: &[NodeId]) -> Load<()> {
        let doc = self.doc;
        let mut order: Vec<&str> = Vec::new();
        for &t in templates {
            if (doc.attr(t, "match"), doc.attr(t, "mode")) != (Some("/"), None) {
                continue;
            }
            for o in doc.child_elements(t).filter(|&o| self.is(o, SVRL, "schematron-output")) {
                for c in doc.child_elements(o).filter(|&c| self.xsl(c, "apply-templates")) {
                    if doc.attr(c, "select") != Some("/") {
                        return bad(format!("{}: unbekannter Aufbau (Einstieg)", self.place(c)));
                    }
                    order.push(self.need_attr(c, "mode")?);
                }
            }
        }
        // `None`, solange noch keine Vorlage des Musters gelesen ist.
        let mut walks: Vec<Option<(bool, bool)>> = vec![None; order.len()];
        for _ in &order {
            self.groups.push(Group::default());
        }
        for &t in templates {
            let Some(mode) = doc.attr(t, "mode").filter(|m| {
                m.strip_prefix('M').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            }) else {
                continue;
            };
            let Some(group) = order.iter().position(|o| *o == mode) else {
                return bad(format!("{}: unbekanntes Muster {mode}", self.place(t)));
            };
            let body = self.elements(t)?;
            if doc.attr(t, "match") == Some("text()") && body.is_empty() {
                continue;
            }
            let mut rest = body.as_slice();
            if let Some((&last, before)) = body.split_last().filter(|(l, _)| self.xsl(**l, "apply-templates")) {
                let walk = match (doc.attr(last, "select"), doc.attr(last, "mode") == Some(mode)) {
                    (Some("@*|*"), true) => (true, false),
                    (Some("*"), true) => (false, false),
                    (Some("*|comment()|processing-instruction()"), true) => (false, true),
                    _ => return bad(format!("{}: unbekannter Durchlauf", self.place(last))),
                };
                if walks[group].is_some_and(|w| w != walk) {
                    return bad(format!("{}: uneinheitlicher Durchlauf in {mode}", self.place(last)));
                }
                walks[group] = Some(walk);
                if doc.attr(t, "match") == Some("@*|node()") && before.is_empty() {
                    continue;
                }
                rest = before;
            }
            let (context, priority) = self.context(t)?;
            // Unter Attributen steht nichts; nur dort darf der Durchlauf fehlen.
            if rest.len() == body.len() && !context.targets().iter().all(|t| matches!(t, Target::Attribute(_))) {
                return bad(format!("{}: Der Durchlauf fehlt", self.place(t)));
            }
            let mut locals = Locals::default();
            let mut statements = Vec::new();
            let mut announced = false;
            for &c in rest {
                if self.is(c, SVRL, "fired-rule") {
                    announced = true;
                    continue;
                }
                if self.xsl(c, "variable") {
                    statements.push(Statement::Compute(self.declaration(c, &mut locals)?));
                    continue;
                }
                let (condition, result, violated_when) = self.skeleton_check(c)?;
                let condition = self.attr_expr(condition, "test", &mut locals)?;
                statements.push(Statement::Check(Box::new(self.check(
                    result,
                    condition,
                    violated_when,
                    &mut locals,
                )?)));
            }
            self.groups[group].rules.push(Rule { context, priority, statements, size: locals.size, announced });
        }
        for (group, walk) in self.groups.iter_mut().zip(walks) {
            (group.attributes, group.others) = walk.unwrap_or_default();
        }
        Ok(())
    }

    /// `xsl:choose` (Bedingung erfüllt oder Verstoß) bzw. `xsl:if` (Hinweis): Element mit der
    /// Bedingung, Ergebnis und Wert der Bedingung, bei dem das Ergebnis gilt.
    fn skeleton_check(&self, id: NodeId) -> Load<(NodeId, NodeId, bool)> {
        let inner = self.elements(id)?;
        if self.xsl(id, "if")
            && let &[result] = inner.as_slice()
        {
            return Ok((id, result, true));
        }
        if self.xsl(id, "choose")
            && let &[when, otherwise] = inner.as_slice()
            && self.xsl(when, "when")
            && self.elements(when)?.is_empty()
            && self.xsl(otherwise, "otherwise")
            && let &[result] = self.elements(otherwise)?.as_slice()
        {
            return Ok((when, result, false));
        }
        bad(format!("{}: unbekannter Aufbau (Bedingung)", self.place(id)))
    }

    // --- gemeinsam ---------------------------------------------------------------------------

    /// `svrl:failed-assert` oder `svrl:successful-report`.
    fn check(
        &mut self,
        id: NodeId,
        condition: crate::xpath::ast::Expr,
        violated_when: bool,
        locals: &mut Locals,
    ) -> Load<Check> {
        let doc = self.doc;
        let report = match (doc.namespace(id), doc.local_name(id)) {
            (SVRL, "failed-assert") => false,
            (SVRL, "successful-report") => true,
            _ => return bad(format!("{}: unbekanntes Ergebnis {}", self.place(id), doc.raw_name(id))),
        };
        let mut values: [Option<String>; 4] = Default::default();
        let mut put = |name: &str, value: &str| {
            match name {
                "id" => values[0] = Some(value.into()),
                "flag" => values[1] = Some(value.into()),
                "role" => values[2] = Some(value.into()),
                "test" => values[3] = Some(value.into()),
                "location" => return value == "{schxslt:location(.)}",
                _ => return false,
            }
            // Berechnete Werte (`{…}`) gibt es nur in der Bedingung, und die wird nur angezeigt.
            name == "test" || !value.contains('{')
        };
        for a in doc.attributes(id) {
            if !put(doc.local_name(a), doc.value(a)) {
                return bad(format!("{}: unbekanntes Attribut {}", self.place(id), doc.raw_name(a)));
            }
        }
        let mut text = Vec::new();
        for c in self.elements(id)? {
            if self.xsl(c, "attribute") {
                let name = self.need_attr(c, "name")?;
                if name == "location"
                    && outline::body(doc, c) == "apply-templates mode=schematron-select-full-path select=."
                {
                    continue;
                }
                if !put(name, &doc.string_value(c)) {
                    return bad(format!("{}: unbekanntes Attribut", self.place(c)));
                }
            } else if self.is(c, SVRL, "text") {
                text = self.text(c, locals)?;
            } else {
                return bad(format!("{}: {} wird nicht unterstützt", self.place(c), doc.raw_name(c)));
            }
        }
        let [id_value, flag, role, test] = values;
        Ok(Check { violated_when, condition, test: test.unwrap_or_default(), id: id_value, flag, role, text, report })
    }

    fn text(&mut self, id: NodeId, locals: &mut Locals) -> Load<Vec<Piece>> {
        let mut out = Vec::new();
        for c in self.doc.children(id) {
            match self.doc.kind(c) {
                // Reiner Leerraum in der Regeldatei zählt nach XSLT nicht.
                Kind::Text if self.doc.value(c).trim().is_empty() => {}
                Kind::Text => out.push(Piece::Text(self.doc.value(c).into())),
                Kind::Element if self.xsl(c, "text") => out.push(Piece::Text(self.doc.string_value(c).into())),
                Kind::Element if self.xsl(c, "value-of") && self.doc.attr(c, "separator").is_none() => {
                    out.push(Piece::Value(self.attr_expr(c, "select", locals)?));
                }
                Kind::Element => {
                    return bad(format!("{}: {} im Text wird nicht unterstützt", self.place(c), self.doc.raw_name(c)));
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xpath::Query;
    use std::time::{Duration, Instant};

    /// Fundstellen der Knoten unter dem Wurzelelement; mit `others` auch die von Text und Kommentaren.
    fn locations(xml: &str, style: LocationStyle, others: bool) -> Vec<String> {
        let doc = Document::parse(xml.as_bytes()).unwrap();
        let rules = RuleSet {
            names: Names::default(),
            globals: Vec::new(),
            functions: Vec::new(),
            groups: Vec::new(),
            aux_names: Vec::new(),
            aux: Vec::new(),
            style,
        };
        let mut run = Run::new(&rules, &doc, false);
        let nodes = (doc.root_element() + 1..doc.len()).filter(|&id| others || doc.is_element(id));
        nodes.map(|id| run.location(id)).collect()
    }

    /// Die Sollwerte stammen von Saxon mit den Vorlagen der Übersetzer; hier steht nur der letzte Schritt. Wo die
    /// Vorlagen nach dem geschriebenen Namen zählen (die unteren drei), sind sie berichtigt.
    #[test]
    fn fundstellen_neben_gleichnamigen_geschwistern() {
        let xml = "<a xmlns:p='urn:p' xmlns:q='urn:q'>eins<b/><p:b/><!--x--><q:b/><b xmlns='urn:p'/>zwei<b/><p:b/><c/>\
                   <?z y?><d xmlns='urn:p'/><p:e/><e/><!--y--><?z y?></a>";
        for (style, want) in [
            (
                LocationStyle::Braced,
                "text()[1] Q{}b[1] Q{urn:p}b[1] comment()[1] Q{urn:q}b[1] Q{urn:p}b[2] text()[2] Q{}b[2] Q{urn:p}b[3] \
                 Q{}c[1] processing-instruction(\"z\")[1] Q{urn:p}d[1] Q{urn:p}e[1] Q{}e[1] comment()[2] \
                 processing-instruction(\"z\")[2]",
            ),
            (
                LocationStyle::Wildcard,
                "b[1] *:b[namespace-uri()='urn:p'][1] *:b[namespace-uri()='urn:q'][1] *:b[namespace-uri()='urn:p'][2] \
                 b[2] *:b[namespace-uri()='urn:p'][3] c[1] *:d[namespace-uri()='urn:p'][1] \
                 *:e[namespace-uri()='urn:p'][1] e[1]",
            ),
            (
                LocationStyle::LocalName,
                "b[1] *[local-name()='b'][2] *[local-name()='b'][3] *[local-name()='b'][4] b[2] \
                 *[local-name()='b'][6] c *[local-name()='d'] *[local-name()='e'][1] e",
            ),
            (LocationStyle::Prefixed, "b p:b q:b b[2] b[2] p:b[3] c d p:e e"),
            (LocationStyle::PrefixedNumbered, "b[1] p:b[1] q:b[1] b[2] b[2] p:b[3] c[1] d[1] p:e[1] e[1]"),
        ] {
            let found = locations(xml, style, style == LocationStyle::Braced);
            let steps: Vec<&str> = found.iter().map(|path| path.rsplit('/').next().unwrap()).collect();
            assert_eq!(steps.join(" "), want, "{style:?}");
        }
    }

    /// Als XPath gelesen, führt die Fundstelle zum gemeinten Element, auch wenn zwei Präfixe für denselben
    /// Namensraum stehen.
    #[test]
    fn fundstellen_fuehren_zum_element() {
        let xml = "<u:a xmlns:u='urn:u' xmlns:c='urn:c' xmlns:alt='urn:c'><c:z/><alt:z/><u:z/><z/><c:z><alt:y/><c:y/></c:z>\
                   <z/><alt:z/></u:a>";
        let doc = Document::parse_indexed(xml.as_bytes()).unwrap();
        let namespaces = [("u", "urn:u"), ("c", "urn:c"), ("alt", "urn:c")].map(|(p, uri)| (p.into(), uri.into()));
        for style in [
            LocationStyle::Wildcard,
            LocationStyle::LocalName,
            LocationStyle::Prefixed,
            LocationStyle::PrefixedNumbered,
        ] {
            for (id, path) in (doc.root_element() + 1..).zip(locations(xml, style, false)) {
                let found = Query::new(&path, &namespaces).unwrap().eval(&doc).unwrap().into_nodes("").unwrap();
                assert_eq!(found[0].id, id, "{style:?} {path}");
                // Beim jeweils ersten Element lässt diese Schreibweise die Nummer weg.
                assert!(found.len() == 1 || style == LocationStyle::Prefixed, "{style:?} {path}");
            }
        }
    }

    /// Zu jeder Fundstelle die Geschwister davor zu zählen, dauert bei dieser Menge Minuten.
    #[test]
    fn viele_geschwister_kosten_wenig() {
        let start = Instant::now();
        let found = locations(&format!("<a>{}</a>", "<b/>".repeat(100_000)), LocationStyle::Braced, false);
        assert_eq!(found.last().unwrap(), "/Q{}a[1]/Q{}b[100000]");
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    }
}
