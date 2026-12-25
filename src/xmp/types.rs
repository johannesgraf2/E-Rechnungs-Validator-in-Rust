//! Typen der Werte und wie sie geschrieben sein müssen (XMP-Spezifikation von 2005 und ISO 19005-3, 6.6.2.3.2).

use super::{Content, Node, Order};
use regex::Regex;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

/// Typen, bei denen jeder Text gilt.
const TEXTS: [&str; 8] = ["text", "uri", "url", "rational", "agentname", "propername", "locale", "renditionclass"];

/// Typen, deren Werte einem Muster entsprechen müssen.
static PATTERNS: LazyLock<[(&str, Regex); 6]> = LazyLock::new(|| {
    let pattern = |text: &str| Regex::new(&format!("^(?:{text})$")).expect("Die Muster stehen im Code");
    [
        ("boolean", pattern("True|False")),
        ("integer", pattern("[+-]?[0-9]+")),
        ("real", pattern(r"[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)")),
        ("mimetype", pattern("[-+._0-9A-Za-z]+/[-+._0-9A-Za-z]+")),
        ("gpscoordinate", pattern(r"[0-9]{1,3},[0-9]{1,2}(?:,[0-9]{1,2}|\.[0-9]+)[NSEW]")),
        (
            "date",
            pattern(
                r"|-?[0-9]+(?:-[0-9]+(?:-[0-9]+(?:T[0-9]+(?::[0-9]+(?::[0-9]+(?:\.[0-9]+)?)?)?(?:Z|[+-][0-9]+(?::[0-9]+)?)?)?)?)?",
            ),
        ),
    ]
});

/// Felder einer Struktur: je Typ die Namen.
type Fields = &'static [(&'static str, &'static str)];

/// Strukturen: Name, Namensraum der Felder und die Felder. Keines muss vorkommen.
const STRUCTURES: [(&str, &str, Fields); 20] = [
    ("dimensions", "http://ns.adobe.com/xap/1.0/sType/Dimensions#", &[("real", "w h"), ("text", "unit")]),
    ("thumbnail", "http://ns.adobe.com/xap/1.0/g/img/", &[("text", "format image"), ("integer", "width height")]),
    (
        "resourceref",
        "http://ns.adobe.com/xap/1.0/sType/ResourceRef#",
        &[(
            "text",
            "documentID instanceID renditionClass renditionParams manager managerVariant manageTo manageUI versionID",
        )],
    ),
    (
        "resourceevent",
        "http://ns.adobe.com/xap/1.0/sType/ResourceEvent#",
        &[("text", "action instanceID parameters softwareAgent"), ("date", "when")],
    ),
    (
        "version",
        "http://ns.adobe.com/xap/1.0/sType/Version#",
        &[("text", "comments modifier version"), ("resourceevent", "event"), ("date", "modifyDate")],
    ),
    ("job", "http://ns.adobe.com/xap/1.0/sType/Job#", &[("text", "id name url")]),
    (
        "font",
        "http://ns.adobe.com/xap/1.0/sType/Font#",
        &[
            ("text", "fontFace fontFamily fontFileName fontName fontType versionString"),
            ("boolean", "composite"),
            ("seq text", "childFontFiles"),
        ],
    ),
    (
        "colorant",
        "http://ns.adobe.com/xap/1.0/g/",
        &[("text", "swatchName mode type"), ("real", "L cyan magenta yellow black"), ("integer", "A B red green blue")],
    ),
    ("flash", EXIF_NS, &[("boolean", "Fired Function RedEyeMode"), ("text", "Return Mode")]),
    ("cfapattern", EXIF_NS, &[("integer", "Columns Rows"), ("seq integer", "Values")]),
    ("oecf/sfr", EXIF_NS, &[("integer", "Columns Rows"), ("seq text", "Names"), ("seq rational", "Values")]),
    ("devicesettings", EXIF_NS, &[("integer", "Columns Rows"), ("seq text", "Settings")]),
    ("time", XMP_DM_NS, &[("text", "scale"), ("integer", "value")]),
    ("timecode", XMP_DM_NS, &[("text", "timeFormat timeValue")]),
    (
        "media",
        XMP_DM_NS,
        &[("text", "path track webStatement"), ("time", "startTime duration"), ("boolean", "managed")],
    ),
    ("marker", XMP_DM_NS, &[("text", "type comment location name target"), (ANYTHING, "startTime duration")]),
    ("projectlink", XMP_DM_NS, &[("text", "path type")]),
    (
        "beatsplicestretch",
        XMP_DM_NS,
        &[("boolean", "useFileBeatsMarker"), ("real", "riseInDecibel"), ("time", "riseInTimeDuration")],
    ),
    ("resamplestretch", XMP_DM_NS, &[("text", "quality")]),
    ("timescalestretch", XMP_DM_NS, &[("text", "quality"), ("real", "frameSize frameOverlappingPercentage")]),
];
const EXIF_NS: &str = "http://ns.adobe.com/exif/1.0/";
const XMP_DM_NS: &str = "http://ns.adobe.com/xmp/1.0/DynamicMedia/";
/// Kein Name eines Typs: Hier gilt jeder Wert.
const ANYTHING: &str = "*";

/// Struktur, die eine Datei selbst erklärt.
#[derive(Clone, Debug)]
pub struct OwnType {
    ns: String,
    /// Name jedes Feldes und sein Typ.
    fields: HashMap<String, String>,
}

impl OwnType {
    pub fn new(ns: &str, fields: impl Iterator<Item = (String, String)>) -> OwnType {
        OwnType { ns: ns.into(), fields: fields.map(|(name, kind)| (name, normal(&kind))).collect() }
    }
}

/// Eigene Typen je Name; steht einer mehrmals in der Datei, gilt der letzte.
pub type OwnTypes = HashMap<String, OwnType>;

/// Die Typen, die es an einer Stelle gibt: die allgemeinen und die der Datei. Die hinteren gehen vor.
#[derive(Clone, Copy)]
pub struct Types<'t>(pub &'t [Rc<OwnTypes>]);

impl Types<'_> {
    /// Gibt es einen Typ mit diesem Namen?
    pub fn know(self, name: &str) -> bool {
        self.know_normal(&normal(name))
    }

    fn know_normal(self, mut name: &str) -> bool {
        while !self.is_single(name) {
            let Some((_, item)) = list(name) else { return false };
            name = item;
        }
        true
    }

    fn is_single(self, name: &str) -> bool {
        name == "lang alt"
            || TEXTS.contains(&name)
            || PATTERNS.iter().any(|(n, _)| *n == name)
            || STRUCTURES.iter().any(|(n, ..)| *n == name)
            || self.own(name).is_some()
    }

    fn own(&self, name: &str) -> Option<&OwnType> {
        self.0.iter().rev().find_map(|types| types.get(name))
    }

    /// Passt der Wert zu diesem Typ?
    pub fn accept(self, name: &str, node: &Node) -> bool {
        self.accept_normal(&normal(name), node)
    }

    fn accept_normal(self, name: &str, node: &Node) -> bool {
        if let Some(own) = self.own(name) {
            // Ohne Felder ist es ein einfacher Typ.
            let Content::Structure(nodes) = &node.content else {
                return own.fields.is_empty() && node.text().is_some();
            };
            let accepted = |node: &Node| own.fields.get(&node.name).is_some_and(|kind| self.accept_normal(kind, node));
            return !own.fields.is_empty() && nodes.iter().all(|node| node.ns == own.ns && accepted(node));
        }
        if TEXTS.contains(&name) {
            return node.text().is_some();
        }
        if let Some((_, pattern)) = PATTERNS.iter().find(|(n, _)| *n == name) {
            return node.text().is_some_and(|text| pattern.is_match(text));
        }
        if let Some((_, ns, fields)) = STRUCTURES.iter().find(|(n, ..)| *n == name) {
            let Content::Structure(nodes) = &node.content else { return false };
            let kind_of = |name: &str| {
                fields.iter().find(|(_, names)| names.split(' ').any(|n| n == name)).map(|(kind, _)| *kind)
            };
            let accepted = |node: &Node| match kind_of(&node.name) {
                None => false,
                Some(kind) => kind == ANYTHING || Types(&[]).accept_normal(kind, node),
            };
            return nodes.iter().all(|node| node.ns == *ns && accepted(node));
        }
        match &node.content {
            Content::List(Order::Alt, items) if name == "lang alt" => {
                items.is_empty() || items.iter().any(Node::has_language)
            }
            Content::List(order, items) => list(name).is_some_and(|(wanted, item)| {
                *order == wanted && self.know_normal(item) && items.iter().all(|node| self.accept_normal(item, node))
            }),
            _ => false,
        }
    }
}

/// Zerlegt den Typ einer Liste in ihre Art und den Typ der Einträge.
fn list(name: &str) -> Option<(Order, &str)> {
    let (order, item) = [("bag", Order::Bag), ("seq", Order::Seq), ("alt", Order::Alt)]
        .into_iter()
        .find_map(|(word, order)| Some((order, name.strip_prefix(word)?)))?;
    // Ohne Angabe sind die Einträge Text.
    if item.is_empty() { Some((order, "text")) } else { Some((order, item.strip_prefix(' ')?)) }
}

/// Vereinheitlicht den Namen eines Typs. „Choice“ heißt nur, dass es für den Wert eine Auswahl gibt.
pub fn normal(name: &str) -> String {
    static CHOICE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:\b(?:open|closed) )?\bchoice\b(?: of | )?").expect("Das Muster steht im Code")
    });
    let name = name.to_lowercase();
    let name = if name.contains("choice") { CHOICE.replace_all(&name, "") } else { name.into() };
    let name = name.trim_matches(|c| c <= ' ');
    if name.is_empty() { "text".into() } else { name.into() }
}
