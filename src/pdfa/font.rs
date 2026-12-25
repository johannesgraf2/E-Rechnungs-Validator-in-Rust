//! Schriften und die Zeichen, die mit ihnen dastehen.
//!
//! Zu fehlerhaften Schriften sagt die Norm oft nicht, wie sie zu lesen sind. Dann hält sich der Prüfkern an
//! veraPDF, damit beide zum selben Urteil kommen.

use super::content::Content;
use super::{Kind, Label, Load, Value, Walk, missing};
use crate::font::cff::Cff;
use crate::font::cmap::{CMap, Predefined};
use crate::font::encoding::{Encoding, GlyphList, MAC_EXPERT, MAC_OS, MAC_ROMAN, STANDARD, WIN_ANSI};
use crate::font::truetype::{TrueType, outlines};
use crate::font::type1::Type1;
use crate::font::{NO_WIDTH, Tables};
use crate::pdf::lexer::{Lexer, Token};
use crate::pdf::{Dict, EMPTY, File, Key, Object, Stream, latin1, text};
use crate::{LoadError, bad};
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ptr::from_ref;
use std::rc::Rc;
use std::sync::Arc;

/// Die 14 Schriften, die jedes Anzeigeprogramm kennt (ISO 32000-1, 9.6.2.2).
const STANDARD_FONTS: [&str; 14] = [
    "Courier",
    "Courier-Bold",
    "Courier-BoldOblique",
    "Courier-Oblique",
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-BoldOblique",
    "Helvetica-Oblique",
    "Symbol",
    "Times-Bold",
    "Times-BoldItalic",
    "Times-Italic",
    "Times-Roman",
    "ZapfDingbats",
];

/// CMaps, die ein PDF beim Namen nennen darf: Zeichensammlung von Adobe, ihr Stand und die Namen
/// (ISO 32000-1, Tabellen 118 und 119).
const PREDEFINED: [(&str, i64, &str); 14] = [
    ("Identity", 0, "Identity-H Identity-V"),
    ("GB1", 0, "GB-EUC-H GB-EUC-V GBpc-EUC-H GBpc-EUC-V"),
    ("GB1", 2, "GBK-EUC-H GBK-EUC-V GBKp-EUC-H GBKp-EUC-V"),
    ("GB1", 4, "GBK2K-H GBK2K-V UniGB-UCS2-H UniGB-UCS2-V UniGB-UTF16-H UniGB-UTF16-V"),
    ("CNS1", 0, "B5pc-H B5pc-V ETen-B5-H ETen-B5-V ETenms-B5-H ETenms-B5-V CNS-EUC-H CNS-EUC-V"),
    ("CNS1", 3, "HKscs-B5-H HKscs-B5-V UniCNS-UCS2-H UniCNS-UCS2-V"),
    ("CNS1", 4, "UniCNS-UTF16-H UniCNS-UTF16-V"),
    ("Japan1", 1, "83pv-RKSJ-H 90pv-RKSJ-H Add-RKSJ-H Add-RKSJ-V EUC-H EUC-V H V"),
    ("Japan1", 2, "90ms-RKSJ-H 90ms-RKSJ-V 90msp-RKSJ-H 90msp-RKSJ-V Ext-RKSJ-H Ext-RKSJ-V"),
    ("Japan1", 4, "UniJIS-UCS2-H UniJIS-UCS2-V UniJIS-UCS2-HW-H UniJIS-UCS2-HW-V"),
    ("Japan1", 5, "UniJIS-UTF16-H UniJIS-UTF16-V"),
    ("Korea1", 0, "KSC-EUC-H KSC-EUC-V KSCpc-EUC-H"),
    ("Korea1", 1, "KSCms-UHC-H KSCms-UHC-V KSCms-UHC-HW-H KSCms-UHC-HW-V UniKS-UCS2-H UniKS-UCS2-V"),
    ("Korea1", 2, "UniKS-UTF16-H UniKS-UTF16-V"),
];

/// Länger sind Ketten von CMaps, die einander ergänzen, nicht.
const MAX_BASES: usize = 8;

/// So viel Speicher braucht eine Schrift ohne ihr Schriftprogramm, so viel ein Zeichen oder ein anderer Eintrag, den
/// sich die Prüfung merkt, und so viele Schritte (siehe [`File::spend`]) kosten sie ungefähr.
const FONT_SIZE: usize = 8 << 10;
const FONT_STEPS: usize = 500;
const ENTRY_SIZE: usize = 200;
const WIDTH_SIZE: usize = 50;
const GLYPH_STEPS: usize = 50;

/// So lang ist der Name keiner bekannten Zeichensammlung.
const MAX_COLLECTION: usize = 100;

/// Eine CMap braucht gelesen höchstens so viel Mal mehr Speicher als ihre Daten.
const CMAP_FACTOR: usize = 12;

/// Schrift, die ein Inhalt benutzt, und wo sie eingetragen ist.
#[derive(Clone, Copy)]
pub(super) struct FontUse<'a> {
    pub object: &'a Object,
    /// Seite, Formular, Muster, Schrift oder Grafikzustand, in dessen Hilfsmitteln sie steht.
    pub owner: Option<&'a Dict>,
    /// Gehört der Inhalt zu einem Muster, das nur durchgesehen wird?
    pub passing: bool,
}

/// Welche Schriften schon gelesen sind, siehe [`Walk::read_font`].
#[derive(Default)]
pub(super) struct Readings {
    /// Schriften mit dem Textmodus (`Tr`), in dem sie dastanden.
    used: HashSet<(Key, i64)>,
    /// Einträge, über die eine Schrift gelesen wurde.
    entries: HashSet<Entry>,
}

type Entry = (*const Object, Option<*const Dict>, bool);

/// Woran sich gleiche Zeichen erkennen lassen: Schrift, Code, Textmodus, markierter Abschnitt und Nummer des
/// Inhalts in der Struktur.
pub(super) type GlyphId = (*const Dict, u32, i64, Option<usize>, i64);

/// Schrift aus den Hilfsmitteln eines Inhalts.
pub(super) struct Font<'a> {
    pub dict: &'a Dict,
    kind: FontType<'a>,
    /// Von hier kommen Name und Schriftprogramm: bei zusammengesetzten Schriften aus der, die darin steckt.
    main: &'a Dict,
    descriptor: Option<&'a Dict>,
    is_symbolic: bool,
    /// Schriftprogramm, das im PDF steckt und zur Schrift passt.
    program: Option<Program<'a>>,
    /// Texte zu den Codes, sobald eine Regel danach fragt. Manche Profile brauchen sie nicht.
    texts: OnceCell<Load<Texts>>,
    /// Zeichen, nach denen schon jemand gefragt hat.
    glyphs: RefCell<HashMap<u32, Rc<Glyph>>>,
}

enum FontType<'a> {
    Type1(Names),
    TrueType(Names),
    Type3(Names),
    Composite(Box<Composite<'a>>),
}

/// Name des Zeichens je Code, soweit ihn das PDF nennt.
type Names = Vec<Option<Cow<'static, str>>>;

/// Zusammengesetzte Schrift (Type 0): Eine CMap ordnet die Codes den Zeichen einer CID-Schrift zu.
struct Composite<'a> {
    /// Was als Schrift darin steht, und dasselbe, falls es eine CID-Schrift sein kann.
    descendant: &'a Dict,
    inner: Option<&'a Dict>,
    collection: Collection<'a>,
    cmap: Option<Arc<CMap>>,
    cmap_collection: Collection<'a>,
    /// Sind die Codes selbst die CIDs (`Identity-H`, `Identity-V`)?
    is_identity: bool,
    /// Zeichen der TrueType-Schrift je CID (`/CIDToGIDMap`).
    glyphs: Option<&'a [u8]>,
    widths: Widths,
}

/// Zeichensammlung: Sie sagt, für welches Zeichen eine CID steht (`/CIDSystemInfo`).
struct Collection<'a> {
    registry: Option<&'a [u8]>,
    ordering: Option<&'a [u8]>,
    supplement: i64,
}

/// Breiten je CID (`/W` und `/DW`).
struct Widths {
    single: HashMap<i64, f64>,
    ranges: Vec<(i64, i64, f64)>,
    default: f64,
}

enum Program<'a> {
    TrueType(TrueType<'a>),
    Cff(Box<Cff<'a>>),
    Type1(Type1),
}

/// Texte zu den Codes (`/ToUnicode`).
enum Texts {
    None,
    /// Der Code ist selbst schon das Zeichen.
    Identity,
    Map(CMap),
}

/// Was die Regeln über ein Zeichen wissen wollen.
struct Glyph {
    name: Option<String>,
    /// Fehlt, wenn kein passendes Schriftprogramm im PDF steckt.
    shape: Option<Shape>,
    /// Text dazu, sobald eine Regel danach fragt.
    text: OnceCell<Load<Option<String>>>,
}

/// Vergleich mit dem Schriftprogramm. Breiten in Tausendsteln der Schriftgröße.
struct Shape {
    width: f64,
    program_width: f64,
    is_present: bool,
}

impl FontUse<'_> {
    fn entry(&self) -> Entry {
        (self.object, self.owner.map(from_ref), self.passing)
    }
}

impl<'a> Program<'a> {
    /// Sucht das Schriftprogramm, das zur Art der Schrift passt (ISO 32000-1, 9.9, Tabelle 126).
    fn read(file: &'a File<'a>, descriptor: &'a Dict, kind: &FontType) -> Load<Option<Program<'a>>> {
        let data = |key: &str| file.get(descriptor, key).stream().map(|stream| file.kept(stream)).transpose();
        let subtype = file.get(descriptor, "FontFile3").stream().and_then(|s| file.get(&s.dict, "Subtype").name());
        let type1 = |data: Option<&[u8]>| {
            Ok(data.map(|data| Type1::read(file, data)).transpose()?.flatten().map(Program::Type1))
        };
        let truetype = |data: Option<&'a [u8]>| {
            Ok(data.map(|data| TrueType::read(file, data)).transpose()?.flatten().map(Program::TrueType))
        };
        let cff = |data: Option<&'a [u8]>| {
            let font = data.map(|data| Cff::read(file, data)).transpose()?.flatten();
            Ok(font.map(|font| Program::Cff(Box::new(font))))
        };
        match kind {
            FontType::Type1(_) => match (data("FontFile")?, subtype) {
                (data @ Some(_), _) => type1(data),
                (None, Some(b"Type1C")) => cff(data("FontFile3")?),
                (None, Some(b"OpenType")) => cff(data("FontFile3")?.and_then(outlines)),
                _ => Ok(None),
            },
            FontType::TrueType(_) => match (data("FontFile2")?, subtype) {
                (data @ Some(_), _) => truetype(data),
                (None, Some(b"OpenType")) => truetype(data("FontFile3")?),
                _ => Ok(None),
            },
            FontType::Type3(_) => Ok(None),
            FontType::Composite(font) => {
                let kind = font.inner.and_then(|font| file.get(font, "Subtype").name());
                match (kind, data("FontFile2")?, subtype) {
                    (Some(b"CIDFontType0"), _, Some(b"OpenType")) => cff(data("FontFile3")?.and_then(outlines)),
                    (Some(b"CIDFontType2"), data @ Some(_), _) => truetype(data),
                    (Some(b"CIDFontType2"), _, Some(b"OpenType")) => truetype(data("FontFile3")?),
                    (Some(b"CIDFontType0" | b"CIDFontType2"), _, Some(b"CIDFontType0C")) => cff(data("FontFile3")?),
                    _ => Ok(None),
                }
            }
        }
    }
}

impl Texts {
    fn read(file: &File, tables: &Tables, object: &Object) -> Load<Texts> {
        Ok(match object {
            Object::Name(name) if matches!(name.as_slice(), b"Identity-H" | b"Identity-V") => Texts::Identity,
            Object::Stream(stream) => {
                let base = read_cmap(file, tables, stream.dict.raw("UseCMap"), 1)?;
                // Nennt erst die Tabelle selbst eine andere, die sie ergänzt, gilt deren Text für veraPDF nicht.
                Texts::Map(embedded_cmap(file, stream, base, &|_| Ok(None))?)
            }
            _ => Texts::None,
        })
    }

    fn get(&self, code: u32) -> Load<Option<String>> {
        match self {
            Texts::None => Ok(None),
            Texts::Identity => Ok(Some(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER).into())),
            Texts::Map(map) => map.text(code),
        }
    }
}

impl<'a> Font<'a> {
    /// `None`, wenn das Objekt keine Schrift ist, die in Texten vorkommen kann.
    fn read(file: &'a File<'a>, tables: &Tables, dict: &'a Dict) -> Load<Option<Font<'a>>> {
        file.spend(FONT_STEPS)?;
        file.store(FONT_SIZE)?;
        let subtype = file.get(dict, "Subtype").name();
        let descriptor = file.dict(dict, "FontDescriptor");
        let flags = |descriptor: Option<&Dict>| descriptor.and_then(|d| file.get(d, "Flags").integer()).unwrap_or(0);
        let is_symbolic = flags(descriptor) & 4 != 0;
        let kind = match subtype {
            Some(b"Type1" | b"MMType1") => FontType::Type1(type1_names(file, dict, descriptor)?),
            Some(b"TrueType") => {
                FontType::TrueType(names(file, dict, if is_symbolic { None } else { Some(&STANDARD) })?)
            }
            Some(b"Type3") => FontType::Type3(names(file, dict, None)?),
            Some(b"Type0") => FontType::Composite(Box::new(Composite::read(file, tables, dict)?)),
            _ => return Ok(None),
        };
        let main = match &kind {
            FontType::Composite(font) => font.descendant,
            _ => dict,
        };
        let descriptor = file.dict(main, "FontDescriptor");
        let is_symbolic = flags(descriptor) & 4 != 0;
        let encoding = file.get(dict, "Encoding").name();
        let is_usable = match &kind {
            // Andere Namen darf eine TrueType-Schrift hier nicht nennen (ISO 32000-1, 9.6.6.4). Wie sie selbst heißt,
            // spielt für veraPDF nur bei den anderen Arten eine Rolle.
            FontType::TrueType(_) => {
                is_symbolic || matches!(encoding, None | Some(b"WinAnsiEncoding" | b"MacRomanEncoding"))
            }
            _ => file.get(main, "BaseFont").name().is_some(),
        };
        let program = match descriptor.filter(|_| is_usable) {
            Some(descriptor) => Program::read(file, descriptor, &kind)?,
            None => None,
        };
        let (texts, glyphs) = (OnceCell::new(), RefCell::default());
        Ok(Some(Font { dict, kind, main, descriptor, is_symbolic, program, texts, glyphs }))
    }

    /// Name der Schrift. Type-3-Schriften haben höchstens einen, unter dem sie der Inhalt anspricht.
    fn name(&self, file: &'a File<'a>) -> Option<&'a [u8]> {
        file.get(self.main, if matches!(self.kind, FontType::Type3(_)) { "Name" } else { "BaseFont" }).name()
    }

    /// Kennung der Schrift im Weg zu einem Objekt.
    fn label(&self, file: &'a File<'a>) -> Label {
        self.name(file).map_or(Label::None, |name| Label::Text(latin1(name)))
    }

    /// Codes der Zeichen in einem Text.
    fn codes(&self, file: &File, text: &[u8]) -> Load<Vec<u32>> {
        // Jedes Zeichen sucht die Prüfung danach unter denen, die sie schon kennt.
        file.spend(4 * text.len())?;
        let FontType::Composite(font) = &self.kind else { return Ok(text.iter().map(|&byte| byte.into()).collect()) };
        file.spend(text.len() * font.cmap.as_ref().map_or(0, |cmap| cmap.effort()))?;
        let mut codes = Vec::new();
        let mut rest = text;
        while let Some(cmap) = font.cmap.as_ref().filter(|_| !rest.is_empty()) {
            let (size, code) = cmap.next(rest)?;
            rest = &rest[size..];
            codes.push(code);
        }
        Ok(codes)
    }

    fn glyph(&self, file: &'a File<'a>, tables: &Tables, code: u32) -> Load<Rc<Glyph>> {
        if let Some(known) = self.glyphs.borrow().get(&code) {
            return Ok(known.clone());
        }
        file.spend(GLYPH_STEPS)?;
        file.store(ENTRY_SIZE)?;
        let glyph = Rc::new(match &self.kind {
            FontType::Composite(font) => self.composite_glyph(font, file, code)?,
            FontType::Type1(names) | FontType::TrueType(names) | FontType::Type3(names) => {
                self.simple_glyph(names, file, tables, code as u8)?
            }
        });
        self.glyphs.borrow_mut().insert(code, glyph.clone());
        Ok(glyph)
    }

    fn simple_glyph(&self, names: &Names, file: &'a File<'a>, tables: &Tables, code: u8) -> Load<Glyph> {
        let given = names[usize::from(code)].as_deref();
        let found = match (&self.kind, &self.program) {
            (FontType::Type3(names), _) => Some(self.type3_glyph(names, file, code)?),
            (_, None) => None,
            (_, Some(Program::TrueType(font))) => {
                file.spend(font.effort)?;
                let standard = STANDARD[usize::from(code)];
                let has_changes = file.get(self.dict, "Encoding").dict().is_some();
                Some(truetype_glyph(
                    font,
                    &*tables.glyph_list()?,
                    code,
                    match self.encoded(file, given) {
                        // Was so eine Kodierung offenlässt, füllt StandardEncoding (ISO 32000-1, 9.6.6.4).
                        Some(".notdef") if has_changes && !standard.is_empty() => Some(standard),
                        name => name,
                    },
                ))
            }
            (_, Some(Program::Cff(font))) if font.is_cid => Some((Some(0.0), code == 0)),
            (_, Some(Program::Cff(font))) => {
                let glyph = self.name_of(names, code).and_then(|name| font.named(&name));
                Some((font.width(glyph.unwrap_or(0))?, code == 0 || glyph.is_some()))
            }
            (_, Some(Program::Type1(font))) => {
                let name = self.name_of(names, code);
                let width = name.as_ref().and_then(|name| font.width(name));
                let is_present = code == 0 || width.is_some() && name.is_some_and(|name| name != ".notdef");
                Some((width, is_present))
            }
        };
        let shape = found.map(|(width, is_present)| Shape {
            width: self.listed_width(file, code),
            program_width: width.filter(|width| *width != NO_WIDTH).unwrap_or_else(|| self.missing_width(file)),
            is_present,
        });
        let name = match self.kind {
            FontType::TrueType(_) if unknown_encoding(file, self.dict) && !self.is_symbolic => Some(".notdef"),
            FontType::TrueType(_) => self.encoded(file, given).or(Some(" ")),
            _ => given,
        };
        file.store(name.map_or(0, str::len))?;
        Ok(Glyph { name: name.map(String::from), shape, text: OnceCell::new() })
    }

    /// Name eines Zeichens. Nennt das PDF keinen, gilt bei Type 1 die Kodierung im Schriftprogramm.
    fn name_of<'n>(&'n self, names: &'n Names, code: u8) -> Option<Cow<'n, str>> {
        match (&self.program, &names[usize::from(code)]) {
            (_, Some(name)) => Some(Cow::Borrowed(name)),
            (Some(Program::Cff(font)), None) if !font.is_cid => Some(font.name_of(code)),
            (Some(Program::Type1(font)), None) => font.name_of(code).map(Cow::Borrowed),
            _ => None,
        }
    }

    /// Text zu einem Code: aus `/ToUnicode`, sonst über den Namen oder die CID (ISO 32000-1, 9.10.2).
    fn text(&self, file: &File, tables: &Tables, code: u32) -> Load<Option<String>> {
        let texts = self.texts.get_or_init(|| Texts::read(file, tables, file.get(self.dict, "ToUnicode")));
        if let Some(text) = texts.as_ref().map_err(LoadError::clone)?.get(code)? {
            return Ok(Some(text));
        }
        match &self.kind {
            FontType::Composite(font) => font.known_text(tables, font.cid(code)),
            FontType::Type1(names) | FontType::TrueType(names) | FontType::Type3(names) => {
                let list = tables.glyph_list()?;
                Ok(self.name_of(names, code as u8).and_then(|name| list.text(&name).map(String::from)))
            }
        }
    }

    /// In TrueType-Schriften zählt der Name nur, wenn die Schrift gewöhnliche Zeichen enthält und eine Kodierung
    /// dabeisteht (ISO 32000-1, 9.6.6.4).
    fn encoded<'n>(&self, file: &File, name: Option<&'n str>) -> Option<&'n str> {
        let has_encoding = matches!(file.get(self.dict, "Encoding"), Object::Name(_) | Object::Dict(_));
        name.filter(|_| has_encoding && !self.is_symbolic)
    }

    /// Breite eines Zeichens laut `/Widths`.
    fn listed_width(&self, file: &File, code: u8) -> f64 {
        let limit = |key: &str| file.get(self.dict, key).number().map(|limit| limit as i64);
        let code = i64::from(code);
        match (limit("FirstChar"), limit("LastChar"), file.array(self.dict, "Widths")) {
            (Some(first), Some(last), Some(widths)) if (first..=last).contains(&code) => {
                widths.get((code - first) as usize).and_then(|width| file.resolve(width).number()).unwrap_or(0.0)
            }
            _ => self.missing_width(file),
        }
    }

    fn missing_width(&self, file: &File) -> f64 {
        self.descriptor.and_then(|descriptor| file.get(descriptor, "MissingWidth").number()).unwrap_or(0.0)
    }

    /// Breite und Vorhandensein eines Zeichens, das im PDF selbst als Inhalt beschrieben ist.
    fn type3_glyph(&self, names: &Names, file: &'a File<'a>, code: u8) -> Load<(Option<f64>, bool)> {
        let Some(program) = self.char_proc(names, file, code) else { return Ok((None, false)) };
        let data = file.resolve(program).stream().map(|stream| file.kept(stream)).transpose()?;
        Ok((declared_width(file, data.unwrap_or_default())?, true))
    }

    fn char_proc(&self, names: &Names, file: &'a File<'a>, code: u8) -> Option<&'a Object> {
        let name = names[usize::from(code)].as_deref()?;
        // Umkehrung von `latin1`
        file.dict(self.dict, "CharProcs")?.get(name.chars().map(|c| c as u8).collect::<Vec<_>>())
    }

    /// Inhalte, aus denen die Zeichen eines Texts bestehen, falls sie so beschrieben sind (Type 3).
    pub(super) fn char_procs(&self, file: &'a File<'a>, text: &[u8]) -> Vec<&'a Object> {
        match &self.kind {
            FontType::Type3(names) => text.iter().filter_map(|&code| self.char_proc(names, file, code)).collect(),
            _ => Vec::new(),
        }
    }

    fn composite_glyph(&self, font: &Composite, file: &File, code: u32) -> Load<Glyph> {
        let cid = font.cid(code);
        let (mut name, mut shape) = (None, None);
        if let Some(program) = &self.program {
            // In CFF-Schriften ohne CIDs ist die CID die Nummer des Zeichens.
            let is_numbered = matches!(program, Program::Cff(cff) if !cff.is_cid);
            let (is_known, width) = match program {
                Program::Cff(cff) => {
                    let number = Some(cid as usize).filter(|glyph| *glyph < cff.glyphs());
                    let glyph = if is_numbered { number } else { cff.with_cid(cid) };
                    (glyph.is_some(), glyph.map(|glyph| cff.width(glyph)).transpose()?.flatten())
                }
                Program::TrueType(truetype) => {
                    let glyph = font.glyph(cid);
                    // Zu CID 0 gehört hier immer das erste Zeichen.
                    let width = truetype.width(glyph.filter(|_| cid != 0).unwrap_or(0));
                    (glyph.is_some_and(|glyph| glyph < truetype.glyphs), Some(width))
                }
                Program::Type1(_) => (false, None),
            };
            if !is_known || cid == 0 && !is_numbered {
                name = Some(".notdef".to_string());
            }
            shape = Some(Shape {
                width: font.widths.get(file, cid)?,
                // Nennt das Schriftprogramm keine Breite, gilt für veraPDF die allgemeine aus dem PDF.
                program_width: width.unwrap_or(font.widths.default),
                is_present: code == 0 || (cid != 0 || is_numbered) && is_known,
            });
        }
        Ok(Glyph { name, shape, text: OnceCell::new() })
    }

    /// Nennt `/CharSet` genau die Zeichen, die es im Schriftprogramm gibt?
    fn lists_all_names(&self, file: &File, set: &[u8]) -> bool {
        let program: BTreeSet<Vec<u8>> = match &self.program {
            Some(Program::Type1(font)) => font.names().map(Into::into).collect(),
            Some(Program::Cff(font)) if !font.is_cid => font.names().map(Into::into).collect(),
            _ => return false,
        };
        // Reicht der Vorrat nicht, endet die Prüfung beim nächsten Objekt.
        if set.is_empty() || file.spend(20 * program.len() + 5 * set.len()).is_err() {
            return false;
        }
        let set = text(set);
        let mut lexer = Lexer::new(set.as_bytes(), 0);
        let mut listed = BTreeSet::new();
        loop {
            match lexer.word() {
                Ok(Token::Object(Object::Name(name))) if !name.is_empty() => listed.insert(name),
                Ok(Token::End) => break,
                _ => return false,
            };
        }
        let other = |name: &&Vec<u8>| *name != b".notdef";
        program.iter().filter(other).eq(listed.iter().filter(other))
    }

    /// Nennt `/CIDSet` genau die CIDs, die es im Schriftprogramm gibt? CID 0 zählt nicht. Ohne Angabe stimmt es.
    fn lists_all_cids(&self, file: &File, font: &Composite, set: Option<&[u8]>) -> bool {
        let Some(program) = &self.program else { return false };
        let Some(set) = set else { return true };
        let map = font.glyphs.filter(|_| matches!(program, Program::TrueType(_)));
        if file.spend(set.len() + map.map_or(0, <[u8]>::len) / 4).is_err() {
            return false;
        }
        let listed = set
            .iter()
            .zip(0u32..)
            .flat_map(|(byte, i)| (0..8).filter(move |bit| byte & 0x80 >> bit != 0).map(move |bit| 8 * i + bit))
            .filter(|cid| *cid != 0);
        match program {
            Program::Cff(font) if font.is_cid => {
                let known: BTreeSet<u32> = font.cids().filter(|cid| *cid != 0).collect();
                listed.eq(known)
            }
            Program::TrueType(truetype) => {
                let count = map.map_or(truetype.glyphs, |map| map.len().div_ceil(2));
                let is_known = |cid: &u32| font.glyph(*cid).is_some_and(|glyph| glyph < truetype.glyphs);
                listed.eq((1..count as u32).filter(is_known))
            }
            _ => listed.eq([]),
        }
    }

    /// Stehen alle Namen in `/Differences` in der Adobe Glyph List, und bringt die Schrift eine Zuordnung zu
    /// Unicode mit?
    fn has_unicode_names(&self, file: &File, list: &GlyphList) -> bool {
        let has_file = |key: &str| self.descriptor.is_some_and(|d| file.get(d, key).stream().is_some());
        if !has_file("FontFile2") && !has_file("FontFile3") {
            return true;
        }
        let Some(Program::TrueType(font)) = &self.program else { return false };
        let differences = file.dict(self.dict, "Encoding").and_then(|encoding| file.array(encoding, "Differences"));
        let mut names = differences.unwrap_or_default().iter().filter_map(|name| file.resolve(name).name());
        let is_known = |name: &[u8]| file.spend(name.len() / 8).is_ok() && list.text(&latin1(name)).is_some();
        font.map(3, 1).is_some() && names.all(is_known)
    }
}

/// Zeichen einer TrueType-Schrift: Breite, und ob es das Zeichen gibt (ISO 32000-1, 9.6.6.4).
fn truetype_glyph(font: &TrueType, list: &GlyphList, code: u8, name: Option<&str>) -> (Option<f64>, bool) {
    let mac = font.map(1, 0);
    let is_found = |glyph: &usize| *glyph != 0;
    let (glyph, is_present) = match name {
        Some(name) => {
            let unicode = font.map(3, 1).and_then(|map| map.glyph(list.text(name)?.chars().next()?.into()));
            let roman = || {
                let known = MAC_ROMAN.iter().position(|known| *known == name);
                let more = || MAC_OS.iter().find(|(known, _)| *known == name).map(|(_, code)| usize::from(*code));
                mac?.glyph(known.or_else(more)? as u32)
            };
            let glyph = unicode.filter(is_found).or_else(|| roman().filter(is_found)).or_else(|| font.named(name));
            let glyph = glyph.unwrap_or(0);
            (glyph, (1..font.glyphs).contains(&glyph))
        }
        None => {
            let code = u32::from(code);
            // Alle Codes haben dort dasselbe vordere Byte.
            let symbols = font.map(3, 0);
            let high = symbols.and_then(|map| map.first()).map(|first| first & 0xFF00);
            let high = high.filter(|high| matches!(high, 0 | 0xF000 | 0xF100 | 0xF200));
            let symbol = symbols.and_then(|map| map.glyph(high? | code)).filter(is_found);
            let is_present = symbol.is_some() || symbols.is_none() && mac.is_some();
            let glyph = symbol.or_else(|| match mac {
                Some(map) => map.glyph(code),
                None => font.maps.iter().find_map(|map| map.glyph(code)),
            });
            let glyph = glyph.unwrap_or(0);
            (glyph, is_present && glyph != 0)
        }
    };
    let width = if font.maps.is_empty() && glyph == 0 { 0.0 } else { font.width(glyph) };
    (Some(width), is_present || code == 0)
}

/// Breite, die ein Zeichen einer Type-3-Schrift mit seiner ersten Anweisung nennt (ISO 32000-1, 9.6.5). Für veraPDF
/// kommt es nur darauf an, dass `d0` an dritter oder `d1` an siebter Stelle steht.
fn declared_width(file: &File, program: &[u8]) -> Load<Option<f64>> {
    let mut lexer = Lexer::new(program, 0);
    let mut nth = |skip| (0..skip).try_for_each(|_| lexer.word().map(drop)).and_then(|()| lexer.word());
    let width = nth(0)?;
    let is_declared = matches!(nth(1)?, Token::Word(b"d0")) || matches!(nth(3)?, Token::Word(b"d1"));
    file.spend(lexer.pos)?;
    Ok(if let Token::Object(width) = width { width.plain_number().filter(|_| is_declared) } else { None })
}

/// Kodierung mit diesem Namen; `None`, wenn es sie nicht gibt.
fn table(name: Option<&[u8]>) -> Option<&'static Encoding> {
    match name? {
        b"WinAnsiEncoding" => Some(&WIN_ANSI),
        b"MacRomanEncoding" => Some(&MAC_ROMAN),
        b"MacExpertEncoding" => Some(&MAC_EXPERT),
        _ => None,
    }
}

/// Steht als Kodierung ein Name da, den es nicht gibt?
fn unknown_encoding(file: &File, dict: &Dict) -> bool {
    let name = file.get(dict, "Encoding").name();
    name.is_some() && table(name).is_none()
}

/// Namen der Zeichen nach `/Encoding`. Baut die Kodierung auf keiner bekannten auf, gilt dafür `default`.
/// Codes, die in einer Kodierung fehlen, heißen `.notdef`.
fn names(file: &File, dict: &Dict, default: Option<&'static Encoding>) -> Load<Names> {
    let encoding = file.get(dict, "Encoding");
    let base = match encoding {
        Object::Name(name) => table(Some(name)),
        Object::Dict(encoding) => table(file.get(encoding, "BaseEncoding").name()).or(default),
        _ => None,
    };
    let name = |code: usize| base.map(|base| Cow::Borrowed(if base[code].is_empty() { ".notdef" } else { base[code] }));
    let mut names: Names = (0..256).map(name).collect();
    let mut code = 0;
    for object in encoding.dict().and_then(|encoding| file.array(encoding, "Differences")).unwrap_or_default() {
        match file.resolve(object) {
            Object::Name(name) => {
                if let Some(entry) = names.get_mut(code) {
                    file.store(name.len())?;
                    *entry = Some(latin1(name).into());
                }
                code += 1;
            }
            &Object::Integer(given) => code = usize::try_from(given).unwrap_or(code),
            _ => {}
        }
    }
    Ok(names)
}

fn type1_names<'a>(file: &'a File<'a>, dict: &'a Dict, descriptor: Option<&'a Dict>) -> Load<Names> {
    let name = file.get(dict, "BaseFont").name().unwrap_or_default();
    if !is_standard(name) || descriptor.is_some_and(|descriptor| font_files(file, descriptor).next().is_some()) {
        return names(file, dict, None);
    }
    // Die Standardschriften bringen ihre Kodierung mit.
    let is_text = !matches!(name, b"Symbol" | b"ZapfDingbats");
    let mut names = names(file, dict, Some(&STANDARD))?;
    if is_text && names.iter().all(Option::is_none) {
        names =
            STANDARD.iter().map(|name| Some(Cow::Borrowed(if name.is_empty() { ".notdef" } else { name }))).collect();
    }
    Ok(names)
}

fn is_standard(name: &[u8]) -> bool {
    STANDARD_FONTS.iter().any(|known| known.as_bytes() == name)
}

/// Alle Schriftprogramme zu einer Schrift, auch unpassende.
fn font_files<'a>(file: &'a File<'a>, descriptor: &'a Dict) -> impl Iterator<Item = &'a Stream> {
    ["FontFile", "FontFile2", "FontFile3"].iter().filter_map(|key| file.get(descriptor, key).stream())
}

impl<'a> Composite<'a> {
    fn read(file: &'a File<'a>, tables: &Tables, dict: &'a Dict) -> Load<Composite<'a>> {
        let encoding = dict.raw("Encoding");
        if file.resolve(encoding).is_null() {
            return bad("Einer zusammengesetzten Schrift fehlt die Zuordnung der Codes (/Encoding).");
        }
        let descendant = file.array(dict, "DescendantFonts").and_then(|fonts| file.resolve(fonts.first()?).dict());
        let descendant = descendant.unwrap_or(&EMPTY);
        let is_usable = !descendant.is_empty() && !file.get(descendant, "Subtype").is("Type0");
        let inner = is_usable.then_some(descendant);
        let map = file.get(descendant, "CIDToGIDMap").stream();
        Ok(Composite {
            descendant,
            inner,
            collection: Collection::read(file, inner),
            cmap: read_cmap(file, tables, encoding, 0)?,
            cmap_collection: Collection::of_cmap(file, file.resolve(encoding)),
            is_identity: matches!(file.resolve(encoding).name(), Some(b"Identity-H" | b"Identity-V")),
            glyphs: map.map(|map| file.kept(map)).transpose()?,
            widths: Widths::read(file, descendant)?,
        })
    }

    fn cid(&self, code: u32) -> u32 {
        self.cmap.as_ref().map_or(0, |cmap| cmap.cid(code))
    }

    /// Zeichen in einer TrueType-Schrift zu einer CID.
    fn glyph(&self, cid: u32) -> Option<usize> {
        let Some(map) = self.glyphs else { return Some(cid as usize) };
        let bytes = map.get(2 * cid as usize..)?;
        // Ein einzelnes Byte am Ende steht für sich.
        let glyph = bytes.iter().take(2).fold(0, |glyph, &byte| glyph << 8 | usize::from(byte));
        (!bytes.is_empty()).then_some(glyph)
    }

    /// Text zu einem Zeichen aus einer bekannten Zeichensammlung (ISO 32000-1, 9.10.2).
    fn known_text(&self, tables: &Tables, cid: u32) -> Load<Option<String>> {
        let collection = if self.is_identity { &self.collection } else { &self.cmap_collection };
        let (Some(registry), Some(ordering)) = (collection.registry, collection.ordering) else { return Ok(None) };
        if registry.len() + ordering.len() > MAX_COLLECTION {
            return Ok(None);
        }
        let name = format!("{}-{}-UCS2", latin1(registry), latin1(ordering));
        tables.cmap(&name)?.map_or(Ok(None), |map| map.text(cid))
    }
}

impl<'a> Collection<'a> {
    /// Angabe zu einer Schrift oder zu einer CMap, die im PDF steckt.
    fn read(file: &'a File<'a>, dict: Option<&'a Dict>) -> Collection<'a> {
        let info = dict.and_then(|dict| file.dict(dict, "CIDSystemInfo")).unwrap_or(&EMPTY);
        let text = |key: &str| file.get(info, key).string();
        let supplement = file.get(info, "Supplement").integer().unwrap_or(0);
        Collection { registry: text("Registry"), ordering: text("Ordering"), supplement }
    }

    fn of_cmap(file: &'a File<'a>, cmap: &'a Object) -> Collection<'a> {
        let known = |name: &[u8]| {
            let (ordering, supplement, _) =
                PREDEFINED.iter().find(|(.., names)| names.split(' ').any(|known| known.as_bytes() == name))?;
            Some(Collection { registry: Some(b"Adobe"), ordering: Some(ordering.as_bytes()), supplement: *supplement })
        };
        cmap.name().and_then(known).unwrap_or_else(|| Collection::read(file, cmap.stream().map(|stream| &stream.dict)))
    }
}

/// Zuordnung der Codes: der Name einer vordefinierten CMap oder eine eigene, die auf einer anderen aufbauen kann.
fn read_cmap(file: &File, tables: &Tables, object: &Object, depth: usize) -> Load<Option<Arc<CMap>>> {
    match file.resolve(object) {
        Object::Name(name) => match tables.cmap(&latin1(name))? {
            None if depth > 0 => bad("Eine CMap im PDF baut auf einer auf, die es nicht gibt."),
            cmap => Ok(cmap),
        },
        Object::Stream(_) if depth == MAX_BASES => bad("Eine CMap im PDF baut auf zu vielen anderen auf."),
        Object::Stream(stream) => {
            let base = read_cmap(file, tables, stream.dict.raw("UseCMap"), depth + 1)?;
            Ok(Some(Arc::new(embedded_cmap(file, stream, base, &|name| tables.cmap(name))?)))
        }
        _ => Ok(None),
    }
}

/// CMap, die im PDF steckt.
fn embedded_cmap(file: &File, stream: &Stream, base: Option<Arc<CMap>>, predefined: Predefined) -> Load<CMap> {
    let data = file.content(stream)?;
    file.spend(data.len())?;
    file.store(CMAP_FACTOR * data.len())?;
    CMap::read(&data, base, predefined)
}

impl Widths {
    /// Was in der Liste keinen Sinn ergibt, übergeht veraPDF teils, teils bricht es ab.
    fn read(file: &File, font: &Dict) -> Load<Widths> {
        let damaged = || bad("Die Breiten einer Schrift im PDF sind falsch angegeben.");
        let number = |object| file.resolve(object).plain_number();
        let default = number(font.raw("DW")).unwrap_or(1000.0);
        let mut widths = Widths { single: HashMap::new(), ranges: Vec::new(), default };
        let mut rest = file.array(font, "W").unwrap_or_default();
        while let [first, tail @ ..] = rest {
            rest = match (number(first), tail) {
                (Some(first), [list, tail @ ..]) if file.resolve(list).array().is_some() => {
                    let list = file.resolve(list).array().unwrap_or_default();
                    file.store(WIDTH_SIZE * list.len())?;
                    let list = (first as i64..).zip(list);
                    widths.single.extend(list.map(|(cid, width)| (cid, number(width).unwrap_or(default))));
                    tail
                }
                (Some(first), [last, width, tail @ ..]) => {
                    let (Some(last), Some(width)) = (number(last), number(width)) else { return damaged() };
                    file.store(WIDTH_SIZE)?;
                    widths.ranges.push((first as i64, last as i64, width));
                    tail
                }
                _ => return damaged(),
            }
        }
        Ok(widths)
    }

    fn get(&self, file: &File, cid: u32) -> Load<f64> {
        file.spend(self.ranges.len() / 8)?;
        let cid = i64::from(cid);
        let range = || self.ranges.iter().find(|(first, last, _)| (first..=last).contains(&&cid)).map(|range| &range.2);
        Ok(*self.single.get(&cid).or_else(range).unwrap_or(&self.default))
    }
}

impl<'a> Walk<'a> {
    /// Merkt sich, dass mit einer Schrift Text dasteht.
    ///
    /// veraPDF vergleicht Zeichen nur dann mit dem Schriftprogramm, wenn es die Schrift über genau diesen
    /// Eintrag in den Hilfsmitteln gelesen hat, und das tut es bei der ersten Benutzung je Schrift und Textmodus.
    /// Steht dieselbe Schrift später über einen anderen Eintrag da, etwa auf der nächsten Seite, bleiben
    /// falsche Breiten dort unbemerkt.
    pub(super) fn read_font(&mut self, font: FontUse<'a>, mode: i64) -> Load<()> {
        if let Some(key) = font.object.key()
            && self.font_readings.used.insert((key, mode))
        {
            self.file.store(ENTRY_SIZE)?;
            self.font_readings.entries.insert(font.entry());
        }
        Ok(())
    }

    /// Schrift aus den Hilfsmitteln. `None`, wenn dort keine steht.
    pub(super) fn font(&mut self, font: FontUse<'a>) -> Load<Option<Rc<Font<'a>>>> {
        let Some(dict) = self.file.resolve(font.object).dict() else { return Ok(None) };
        if let Some(known) = self.fonts.get(&from_ref(dict)) {
            return Ok(known.clone());
        }
        let font = Font::read(self.file, self.tables, dict)?.map(Rc::new);
        self.fonts.insert(dict, font.clone());
        Ok(font)
    }

    /// Prüft die Schrift, in der ein Text dasteht, und jedes Zeichen darin.
    pub(super) fn text(&mut self, texts: &[&[u8]], content: &mut Content<'a>) -> Load<()> {
        let Some(usage) = content.state.font else { return Ok(()) };
        let Some(font) = self.font(usage)? else { return Ok(()) };
        let mode = content.state.rendering_mode;
        self.read_font(usage, mode)?;
        if self.checked_fonts.insert(font.dict) {
            self.at("font", 0, font.label(self.file), |walk| walk.check_font(&font, content))?;
        }
        // Eine Schrift, die ohne Nummer dasteht, liest veraPDF jedes Mal.
        let is_read = matches!(font.kind, FontType::Type3(_))
            || usage.object.key().is_none()
            || self.font_readings.entries.contains(&usage.entry());
        let codes = texts.iter().map(|text| font.codes(self.file, text)).collect::<Load<Vec<_>>>()?;
        for (i, code) in codes.into_iter().flatten().enumerate() {
            let id = (from_ref(font.dict), code, mode, content.mark(), content.parents.unwrap_or(0));
            if !self.glyphs.insert(id) {
                continue;
            }
            self.file.store(ENTRY_SIZE)?;
            self.at("usedGlyphs", i, Label::None, |walk| {
                walk.check_glyph(&font, code, is_read, mode, content.has_actual_text())
            })?;
        }
        Ok(())
    }

    fn check_glyph(&mut self, font: &Font<'a>, code: u32, is_read: bool, mode: i64, has_actual_text: bool) -> Load<()> {
        let (file, tables) = (self.file, self.tables);
        let glyph = font.glyph(file, tables, code)?;
        let is_private =
            |c: char| matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}');
        let shape = glyph.shape.as_ref().filter(|_| is_read);
        let text = || glyph.text.get_or_init(|| font.text(file, tables, code)).as_ref().ok()?.as_deref();
        self.check(Kind::Glyph, &|name| match name {
            "name" => glyph.name.as_deref().into(),
            "widthFromDictionary" => shape.map(|shape| shape.width).into(),
            "widthFromFontProgram" => shape.map(|shape| shape.program_width).into(),
            "isGlyphPresent" => shape.map(|shape| shape.is_present).into(),
            "toUnicode" => text().into(),
            "renderingMode" => mode.into(),
            "unicodePUA" => text().is_some_and(|text| text.contains(is_private)).into(),
            "actualTextPresent" => has_actual_text.into(),
            other => missing(other),
        })?;
        // Was sich nicht lesen lässt, zeigt sich erst, wenn eine Regel danach fragt.
        match glyph.text.get() {
            Some(Err(error)) => Err(error.clone()),
            _ => Ok(()),
        }
    }

    fn check_font(&mut self, font: &Font<'a>, content: &mut Content<'a>) -> Load<()> {
        let file = self.file;
        let dict = font.dict;
        let mode = content.state.rendering_mode;
        let common = |name: &str, subtype: Option<&[u8]>| -> Value<'a> {
            match name {
                "Type" => file.get(font.main, name).name().map(latin1).unwrap_or_default().into(),
                "Subtype" => subtype.map(latin1).into(),
                "fontName" => font.name(file).map(latin1).into(),
                "renderingMode" => mode.into(),
                "containsFontFile" => font.program.is_some().into(),
                "fontFileSubtype" => {
                    let stream = font.descriptor.and_then(|descriptor| font_files(file, descriptor).next());
                    stream.and_then(|stream| file.get(&stream.dict, "Subtype").name()).map(latin1).into()
                }
                other => missing(other),
            }
        };
        let subtype = file.get(dict, "Subtype").name();
        let encoding = file.get(dict, "Encoding");
        let simple = |name: &str| match name {
            "isStandard" => {
                let is_type1 = matches!(font.kind, FontType::Type1(_));
                let name = font.name(file).unwrap_or_default();
                (is_type1 && font.program.is_none() && is_standard(name)).into()
            }
            "FirstChar" | "LastChar" => file.get(dict, name).integer().into(),
            "Widths_size" => file.array(dict, "Widths").map(<[Object]>::len).into(),
            other => common(other, subtype),
        };
        match &font.kind {
            FontType::Type1(_) => {
                let set = font.descriptor.and_then(|descriptor| file.get(descriptor, "CharSet").string());
                self.check(Kind::PDType1Font, &|name| match name {
                    "CharSet" => set.map(latin1).into(),
                    "charSetListsAllGlyphs" => set.is_some_and(|set| font.lists_all_names(file, set)).into(),
                    other => simple(other),
                })?;
            }
            FontType::TrueType(_) => {
                let list = self.tables.glyph_list()?;
                self.check(Kind::PDTrueTypeFont, &|name| match name {
                    "isSymbolic" => font.is_symbolic.into(),
                    "Encoding" => match encoding {
                        Object::Name(name) => latin1(name).into(),
                        Object::Dict(encoding) => file.get(encoding, "BaseEncoding").name().map(latin1).into(),
                        _ => Value::Null,
                    },
                    "containsDifferences" => encoding.dict().is_some_and(|encoding| encoding.has("Differences")).into(),
                    "differencesAreUnicodeCompliant" => font.has_unicode_names(file, &list).into(),
                    other => simple(other),
                })?;
            }
            FontType::Type3(_) => {
                self.check(Kind::PDSimpleFont, &simple)?;
                self.char_procs(dict, content)?;
            }
            FontType::Composite(composite) => self.check_composite(font, composite, &|name| common(name, subtype))?,
        }
        self.font_name(font)?;
        if let (FontType::TrueType(_), Some(Program::TrueType(program))) = (&font.kind, &font.program) {
            self.at("fontFile", 0, Label::None, |walk| {
                walk.check(Kind::TrueTypeFontProgram, &|name| match name {
                    "isSymbolic" => font.is_symbolic.into(),
                    "cmap30Present" => program.map(3, 0).is_some().into(),
                    "nrCmaps" => program.maps.len().into(),
                    other => missing(other),
                })
            })?;
        }
        Ok(())
    }

    /// Name der Schrift. Außer bei Type 3 liest veraPDF ihn als UTF-8 und prüft ihn danach in Latin-1, mit einem `?`
    /// für alles, was es dort nicht gibt. Deshalb fällt hier gerade der richtig geschriebene Umlaut auf, eine falsche
    /// Kodierung dagegen nur beim Namen in den Hilfsmitteln der Seite.
    fn font_name(&mut self, font: &Font<'a>) -> Load<()> {
        let Some(name) = font.name(self.file) else { return Ok(()) };
        if matches!(font.kind, FontType::Type3(_)) {
            return self.at("BaseFont", 0, Label::None, |walk| walk.unicode_name(name));
        }
        self.file.store(name.len())?;
        let name: Vec<u8> = String::from_utf8_lossy(name).chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect();
        self.at("BaseFont", 0, Label::None, |walk| walk.unicode_name(&name))
    }

    fn check_composite(
        &mut self,
        font: &Font<'a>,
        composite: &Composite<'a>,
        common: &dyn Fn(&str) -> Value<'a>,
    ) -> Load<()> {
        let file = self.file;
        let cmap = composite.cmap.as_deref();
        let encoding = file.get(font.dict, "Encoding");
        self.check(Kind::PDType0Font, &|name| match name {
            "cmapName" => cmap_name(file, encoding).into(),
            "CMapOrdering" => composite.cmap_collection.ordering.map(latin1).into(),
            "CMapRegistry" => composite.cmap_collection.registry.map(latin1).into(),
            "CMapSupplement" => composite.cmap_collection.supplement.into(),
            "CIDFontOrdering" => composite.collection.ordering.map(latin1).into(),
            "CIDFontRegistry" => composite.collection.registry.map(latin1).into(),
            "CIDFontSupplement" => composite.collection.supplement.into(),
            other => common(other),
        })?;
        if let Some(inner) = composite.inner.filter(|inner| self.checked_fonts.insert(from_ref(*inner))) {
            let set = font.descriptor.and_then(|descriptor| file.get(descriptor, "CIDSet").stream());
            let listed = set.map(|set| file.kept(set)).transpose()?;
            self.at("DescendantFonts", 0, font.label(file), |walk| {
                walk.check(Kind::PDCIDFont, &|name| match name {
                    "CIDToGIDMap" => match file.get(inner, name) {
                        Object::Name(name) if name == b"Identity" => "Identity".into(),
                        Object::Stream(_) => "Custom".into(),
                        _ => Value::Null,
                    },
                    "containsCIDSet" => set.is_some().into(),
                    "cidSetListsAllGlyphs" => font.lists_all_cids(file, composite, listed).into(),
                    "Subtype" => file.get(inner, name).name().map(latin1).into(),
                    other => common(other),
                })?;
                walk.font_name(font)
            })?;
        }
        self.cmap("Encoding", Kind::PDCMap, font.dict.raw("Encoding"), cmap)
    }

    fn cmap(&mut self, link: &'static str, kind: Kind, object: &'a Object, cmap: Option<&CMap>) -> Load<()> {
        let (file, tables) = (self.file, self.tables);
        let resolved = file.resolve(object);
        if resolved.name().is_none() && resolved.stream().is_none() {
            return Ok(());
        }
        self.at(link, 0, Label::None, |walk| {
            walk.check(kind, &|name| match name {
                "CMapName" => cmap_name(file, resolved).into(),
                "containsEmbeddedFile" => resolved.stream().is_some().into(),
                other => missing(other),
            })?;
            let (Some(stream), Some(cmap)) = (resolved.stream(), cmap) else { return Ok(()) };
            let base = stream.dict.raw("UseCMap");
            walk.cmap("UseCMap", Kind::PDReferencedCMap, base, read_cmap(file, tables, base, 0)?.as_deref())?;
            walk.at("embeddedFile", 0, Label::None, |walk| walk.check_cmap_file(stream, cmap))
        })
    }

    fn check_cmap_file(&mut self, stream: &Stream, cmap: &CMap) -> Load<()> {
        let file = self.file;
        self.check(Kind::CMapFile, &|name| match name {
            "WMode" => cmap.direction.into(),
            "dictWMode" => file.get(&stream.dict, "WMode").integer().unwrap_or(0).into(),
            "maximalCID" => cmap.highest().into(),
            other => missing(other),
        })
    }

    /// Inhalte, aus denen die Zeichen einer Type-3-Schrift bestehen.
    fn char_procs(&mut self, dict: &'a Dict, content: &mut Content<'a>) -> Load<()> {
        let file = self.file;
        for (i, (_, object)) in file.dict(dict, "CharProcs").into_iter().flat_map(Dict::iter).enumerate() {
            self.content("charStrings", i, object, content.resources.glyph(file, dict, object), content.state)?;
        }
        Ok(())
    }
}

/// Name einer CMap, wie er im PDF steht.
fn cmap_name(file: &File, cmap: &Object) -> String {
    let name = cmap.stream().map_or(cmap, |stream| file.get(&stream.dict, "CMapName")).name();
    name.map(latin1).unwrap_or_default()
}
