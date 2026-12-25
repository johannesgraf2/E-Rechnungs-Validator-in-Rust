//! Inhalt von Seiten, Formularen, Mustern und Zeichen: geht durch die Anweisungen und führt den
//! Grafikzustand mit.

use super::color::{Color, Overprint, Scope, is_color_space};
use super::font::FontUse;
use super::{Kind, Label, Later, Load, Value, Walk, missing};
use crate::bad;
use crate::pdf::lexer::{Lexer, Token, is_space};
use crate::pdf::{Dict, File, Object, latin1};
use std::borrow::Cow;
use std::collections::HashMap;

/// Tiefer verschachtelte Formulare und Muster kommen nicht vor.
const MAX_DEPTH: usize = 100;

/// Größer ist kein Inhalt.
const MAX_SIZE: usize = 64 << 20;

/// So viele Angaben gehören zu keiner Anweisung.
const MAX_OPERANDS: usize = 10_000;

/// So viele Zustände sind nie gleichzeitig gespeichert und so viele markierte Abschnitte nie gleichzeitig offen.
const MAX_OPEN: usize = 10_000;

/// Alle Anweisungen (ISO 32000-1, Anhang A) außer denen, mit denen ein Bild im Inhalt beginnt.
const OPERATORS: &str = "b B b* B* BDC BMC BT BX c cm CS cs d d0 d1 Do DP EI EMC ET EX f F f* G g gs h i j J K k l M m \
    MP n q Q re RG rg ri s S SC sc SCN scn sh T* Tc Td TD Tf Tj TJ TL Tm Tr Ts Tw Tz v w W W* y ' \"";

/// Hilfsmittel, auf die ein Inhalt über Namen zugreift: Schriften, Farbräume, Bilder usw.
#[derive(Clone, Copy, Default)]
pub(super) struct Resources<'a> {
    /// Gelten für den Inhalt selbst.
    pub own: Option<&'a Dict>,
    /// Der Eintrag, in dem sie stehen; `None` bei einer Seite, für die es auch weiter oben im Seitenbaum keinen
    /// gibt.
    pub entry: Option<&'a Object>,
    /// Gehören sie zur Seite selbst, nicht zu einem Formular, einem Muster oder einem Zeichen?
    is_page: bool,
    /// Stehen sie nicht bei der Seite, sondern weiter oben im Seitenbaum?
    pub inherited: bool,
    /// Hilfsmittel der Seite. Dort sucht auch alles, was auf ihr benutzt wird.
    page: Option<&'a Dict>,
    /// Seite, Formular, Muster oder Schrift, wozu der Inhalt gehört, und die Seite, auf der das alles steht.
    owner: Option<&'a Dict>,
    page_owner: Option<&'a Dict>,
    /// Wird der Inhalt nur durchgesehen, ohne ihn zu prüfen?
    passing: bool,
}

/// Ein Hilfsmittel und wo es steht.
pub(super) struct Resource<'a> {
    pub object: &'a Object,
    pub place: &'a Dict,
    /// Steht es nicht beim Inhalt selbst?
    pub is_inherited: bool,
}

/// Grafikzustand, soweit ihn die Regeln brauchen.
#[derive(Clone, Copy)]
pub(super) struct State<'a> {
    pub fill: Color<'a>,
    pub stroke: Color<'a>,
    /// Farben, mit denen die gewählten Muster beginnen.
    fill_base: Option<Color<'a>>,
    stroke_base: Option<Color<'a>>,
    /// Die Farben bestimmt, wer den Inhalt benutzt; eigene Angaben dazu gelten nicht.
    pub colorless: bool,
    pub font: Option<FontUse<'a>>,
    pub rendering_mode: i64,
    pub fill_overprint: bool,
    pub stroke_overprint: bool,
    pub overprint_mode: i64,
    /// Decken Flächen (`ca`) und Linien (`CA`) nicht ganz?
    pub fill_alpha: bool,
    pub stroke_alpha: bool,
    /// Mischt sich, was gemalt wird, mit dem Untergrund (`BM`)? Gilt eine Maske (`SMask`)?
    pub blended: bool,
    pub masked: bool,
}

/// Ein Inhalt, während seine Anweisungen an der Reihe sind.
pub(super) struct Content<'a> {
    pub resources: Resources<'a>,
    pub state: State<'a>,
    /// Zustand am Anfang. Mit ihm beginnen auch die Muster, die der Inhalt benutzt (ISO 32000-1, 8.7.3.1).
    start: State<'a>,
    is_settled: bool,
    /// Was für die Farbe gilt, die gerade an der Reihe ist.
    pub overprint: Overprint,
    saved: Vec<State<'a>>,
    /// Namen, die nur in den Hilfsmitteln der Umgebung stehen, und als wievielte sie vorkamen.
    inherited: HashMap<Vec<u8>, usize>,
    /// Markierte Abschnitte, die gerade offen sind.
    marks: Vec<Mark>,
    /// Nummer, unter der das Dokument die markierten Abschnitte dieses Inhalts aufzählt (`/StructParents`).
    pub parents: Option<i64>,
}

/// Markierter Abschnitt (`BMC` oder `BDC` bis `EMC`).
struct Mark {
    /// Kennung der Eigenschaften; 0, wenn der Abschnitt keine hat.
    id: usize,
    /// Nennt das PDF den Wortlaut (`/ActualText`), hier oder für einen Abschnitt darum herum?
    has_text: bool,
}

/// Liest die Anweisungen eines Inhalts der Reihe nach.
pub(super) struct Operators<'d> {
    file: &'d File<'d>,
    lexer: Lexer<'d>,
    /// Operanden der letzten Anweisung. Bei Bildern direkt im Inhalt (`BI`) sind es ihre Angaben.
    pub operands: Vec<Object>,
}

impl<'d> Operators<'d> {
    pub fn new(file: &'d File<'d>, data: &'d [u8]) -> Operators<'d> {
        Operators { file, lexer: Lexer::new(data, 0), operands: Vec::new() }
    }

    /// Name der nächsten Anweisung; `None` am Ende.
    pub fn next(&mut self) -> Load<Option<&'d [u8]>> {
        self.operands.clear();
        self.lexer.values = 0;
        let start = self.lexer.pos;
        while self.operands.len() < MAX_OPERANDS {
            match self.lexer.instruction()? {
                Token::End => {
                    self.file.spend((self.lexer.pos - start) / 2)?;
                    return Ok(None);
                }
                Token::Object(object) => self.operands.push(object),
                Token::Word(name) => {
                    if name == b"BI" {
                        self.operands = vec![Object::Dict(image_entries(&mut self.lexer)?)];
                    }
                    if name == b"BI" || name == b"ID" {
                        skip_image(self.file, &mut self.lexer)?;
                    }
                    self.file.spend(5 + (self.lexer.pos - start) / 2)?;
                    if !fits(name, &self.operands) {
                        return bad(format!(
                            "Im Inhalt einer Seite im PDF passen die Angaben zu {} nicht.",
                            latin1(name)
                        ));
                    }
                    return Ok(Some(name));
                }
            }
        }
        bad("Eine Anweisung im Inhalt einer Seite im PDF hat zu viele Angaben.")
    }
}

impl<'a> Resources<'a> {
    /// Hilfsmittel einer Seite, notfalls die von weiter oben im Seitenbaum. Auch ein unbrauchbarer Eintrag hebt
    /// den von oben auf.
    pub fn page(file: &'a File<'a>, page: &'a Dict, above: Resources<'a>) -> Resources<'a> {
        let entry = Some(page.raw("Resources")).filter(|entry| !entry.is_null());
        let inherited = entry.is_none() && above.entry.is_some();
        let entry = entry.or(above.entry);
        let own = entry.and_then(|entry| file.resolve(entry).dict());
        let owner = Some(page);
        Resources { own, entry, is_page: true, inherited, page: own, owner, page_owner: owner, passing: false }
    }

    /// Hilfsmittel für ein Formular, ein Muster oder ein Zeichen, das auf derselben Seite vorkommt.
    pub fn inner(self, file: &'a File<'a>, dict: &'a Dict) -> Resources<'a> {
        let entry = dict.raw("Resources");
        // Anders als bei Seiten zählt ein Datenstrom hier nicht.
        let own = file.resolve(entry).plain_dict();
        Resources { own, entry: Some(entry), is_page: false, inherited: false, owner: Some(dict), ..self }
    }

    /// Hilfsmittel für ein Zeichen einer Type-3-Schrift: seine eigenen oder die der Schrift.
    pub fn glyph(self, file: &'a File<'a>, font: &'a Dict, program: &'a Object) -> Resources<'a> {
        match file.resolve(program).dict() {
            Some(dict) if !dict.raw("Resources").is_null() => {
                Resources { own: file.dict(dict, "Resources"), ..self.inner(file, dict) }
            }
            _ => self.inner(file, font),
        }
    }

    /// Fehlen einer Seite die Hilfsmittel ganz? Dann gibt es dort für veraPDF auch keine Farbräume.
    fn is_missing(self) -> bool {
        self.is_page && self.entry.is_none()
    }

    /// Dieselben Hilfsmittel für einen Inhalt, der nur durchgesehen wird.
    pub fn passing(self) -> Resources<'a> {
        Resources { passing: true, ..self }
    }

    /// Sucht erst beim Inhalt selbst, dann bei der Seite. Was unbrauchbar ist, gilt als nicht vorhanden.
    pub fn find(self, file: &'a File<'a>, category: &str, name: &[u8]) -> Option<Resource<'a>> {
        [(self.own, self.inherited), (self.page, true)].into_iter().find_map(|(place, is_inherited)| {
            let place = place?;
            let object = file.dict(place, category)?.get(name)?;
            is_usable(file, category, object, place).then_some(Resource { object, place, is_inherited })
        })
    }
}

/// Nimmt veraPDF das als Hilfsmittel dieser Art an? `place` sind die Hilfsmittel, in denen es steht.
fn is_usable<'a>(file: &'a File<'a>, category: &str, object: &Object, place: &'a Dict) -> bool {
    let value = file.resolve(object);
    let entry = |key: &str| value.dict().map_or(&Object::Null, |dict| file.get(dict, key));
    match category {
        "Font" => is_font(file, object),
        "XObject" => matches!(entry("Subtype").name(), Some(b"Image" | b"Form" | b"PS")),
        "Pattern" => matches!(entry("PatternType").integer(), Some(1 | 2)),
        "ColorSpace" => is_color_space(file, object, Scope::new(Some(place)), 0),
        // Bei den übrigen genügt, dass etwas dasteht, und sei es ein Verweis ins Leere.
        _ => !value.is_null() || object.key().is_some(),
    }
}

/// Ist das eine Schrift, wie sie ein Text wählen kann?
pub(super) fn is_font(file: &File, object: &Object) -> bool {
    let Object::Dict(font) = file.resolve(object) else { return false };
    matches!(file.get(font, "Subtype").name(), Some(b"Type0" | b"Type1" | b"MMType1" | b"Type3" | b"TrueType"))
}

impl<'a> State<'a> {
    /// Zustand am Anfang einer Seite oder der Darstellung einer Anmerkung.
    pub fn new(file: &'a File<'a>, resources: Resources<'a>) -> State<'a> {
        let gray = Color::Gray.or_default(file, Scope::new(resources.own));
        let color = if resources.is_missing() { Color::Unset } else { gray };
        State {
            fill: color,
            stroke: color,
            fill_base: None,
            stroke_base: None,
            colorless: false,
            font: None,
            rendering_mode: 0,
            fill_overprint: false,
            stroke_overprint: false,
            overprint_mode: 0,
            fill_alpha: false,
            stroke_alpha: false,
            blended: false,
            masked: false,
        }
    }
}

impl<'a> Content<'a> {
    pub fn new(file: &File, resources: Resources<'a>, state: State<'a>) -> Content<'a> {
        let parents = resources.owner.and_then(|owner| file.get(owner, "StructParents").integer());
        let (overprint, saved, inherited, marks) = (Overprint::default(), Vec::new(), HashMap::new(), Vec::new());
        Content { resources, state, start: state, is_settled: false, overprint, saved, inherited, marks, parents }
    }

    /// Nennt das PDF den Wortlaut des Texts, der gerade dasteht?
    pub fn has_actual_text(&self) -> bool {
        self.marks.last().is_some_and(|mark| mark.has_text)
    }

    /// Beginnt einen markierten Abschnitt.
    fn begin_mark(&mut self, id: usize, has_text: bool) -> Load<()> {
        if self.marks.len() == MAX_OPEN {
            return bad("Im Inhalt einer Seite im PDF sind zu viele markierte Abschnitte offen.");
        }
        self.marks.push(Mark { id, has_text: has_text || self.has_actual_text() });
        Ok(())
    }

    /// Kennung des innersten markierten Abschnitts.
    pub fn mark(&self) -> Option<usize> {
        self.marks.last().map(|mark| mark.id)
    }

    /// Sucht ein Hilfsmittel und merkt sich, wenn es nicht beim Inhalt selbst steht.
    pub fn find(&mut self, file: &'a File<'a>, category: &str, name: &[u8]) -> Option<&'a Object> {
        let found = self.resources.find(file, category, name)?;
        if found.is_inherited {
            self.inherit(name);
        }
        Some(found.object)
    }

    /// Merkt sich den Namen eines Hilfsmittels, das nicht beim Inhalt selbst steht.
    pub fn inherit(&mut self, name: &[u8]) {
        if !self.inherited.contains_key(name) {
            self.inherited.insert(name.to_vec(), self.inherited.len());
        }
    }

    fn inherited_names(&self) -> String {
        let mut names = Vec::from_iter(&self.inherited);
        names.sort_unstable_by_key(|(_, place)| **place);
        names.into_iter().map(|(name, _)| latin1(name)).collect::<Vec<_>>().join(",")
    }

    fn font(&mut self, file: &'a File<'a>, name: &[u8]) -> Option<FontUse<'a>> {
        self.find(file, "Font", name)?;
        let Resource { object, is_inherited, .. } = self.resources.find(file, "Font", name)?;
        let Resources { owner, page_owner, passing, .. } = self.resources;
        Some(FontUse {
            object,
            owner: if is_inherited { page_owner } else { owner },
            passing: passing && !is_inherited,
        })
    }

    /// Die nächste Anweisung, die hier gilt. Der Grafikzustand ist danach schon der neue.
    pub fn next<'d>(&mut self, file: &'a File<'a>, operators: &mut Operators<'d>) -> Load<Option<&'d [u8]>> {
        while let Some(name) = operators.next()? {
            let operands = operators.operands.as_slice();
            if !self.state.colorless || !sets_color(name) || is_stencil(operands) {
                self.settle(file, operators.lexer.data, name, operands)?;
                self.apply(file, name, operands)?;
                return Ok(Some(name));
            }
        }
        Ok(None)
    }

    /// Führt den Grafikzustand nach, soweit eine Anweisung ihn ändert.
    fn apply(&mut self, file: &'a File<'a>, operator: &[u8], operands: &[Object]) -> Load<()> {
        match operator {
            b"q" if self.saved.len() == MAX_OPEN => {
                return bad("Im Inhalt einer Seite im PDF sind zu viele Zustände gespeichert.");
            }
            b"q" => self.saved.push(self.state),
            b"Q" => self.state = self.saved.pop().unwrap_or(self.state),
            b"gs" => {
                let object = operands.last().and_then(Object::name).and_then(|name| self.find(file, "ExtGState", name));
                if let Some(dict) = object.and_then(|object| file.resolve(object).dict()) {
                    self.state.apply(file, dict);
                }
            }
            b"Tf" => {
                if let [.., Object::Name(name), _] = operands {
                    self.state.font = self.font(file, name);
                }
            }
            b"Tr" => {
                // veraPDF rechnet mit 32 Bit. Was es nicht gibt, gilt als 0.
                let mode = operands.last().and_then(Object::integer).map(|mode| i64::from(mode as i32));
                self.state.rendering_mode = mode.filter(|mode| (0..=7).contains(mode)).unwrap_or(0);
            }
            // Zeichen, die ihre Farbe vom Text bekommen
            b"d1" => self.state.colorless = true,
            b"cs" | b"scn" | b"g" | b"rg" | b"k" => {
                if operator == b"scn" {
                    self.state.fill_base = self.state.fill.base(file);
                }
                self.state.fill = self.chosen(file, operator, operands, self.state.fill);
            }
            b"CS" | b"SCN" | b"G" | b"RG" | b"K" => {
                if operator == b"SCN" {
                    self.state.stroke_base = self.state.stroke.base(file);
                }
                self.state.stroke = self.chosen(file, operator, operands, self.state.stroke);
            }
            _ => {}
        }
        Ok(())
    }

    /// Stellt vor dem ersten Muster fest, mit welchen Farben die Muster dieses Inhalts beginnen. Nennt er
    /// mehrere, gelten wie bei veraPDF für alle Muster die letzten.
    fn settle(&mut self, file: &'a File<'a>, data: &[u8], operator: &[u8], operands: &[Object]) -> Load<()> {
        let chooses_pattern = matches!((operator, operands), (b"scn" | b"SCN", [.., Object::Name(_)]));
        if !chooses_pattern || std::mem::replace(&mut self.is_settled, true) {
            return Ok(());
        }
        let mut ahead = Content { is_settled: true, ..Content::new(file, self.resources, self.start) };
        let mut operators = Operators::new(file, data);
        while let Some(name) = ahead.next(file, &mut operators)? {
            let State { fill, stroke, fill_base, stroke_base, .. } = ahead.state;
            if matches!((name, fill, stroke), (b"scn", Color::Pattern(_), _) | (b"SCN", _, Color::Pattern(_))) {
                self.start.fill = fill_base.unwrap_or(self.start.fill);
                self.start.stroke = stroke_base.unwrap_or(self.start.stroke);
            }
        }
        Ok(())
    }

    /// Zustand, mit dem ein Muster beginnt, das dieser Inhalt benutzt.
    pub fn pattern(&self, file: &File, pattern: &Dict) -> State<'a> {
        let colorless = file.get(pattern, "PaintType").integer() == Some(2);
        let (fill_alpha, stroke_alpha, blended, masked) = (false, false, false, false);
        State { colorless, fill_alpha, stroke_alpha, blended, masked, ..self.start }
    }

    /// Farbe, die eine Anweisung wählt.
    fn chosen(&mut self, file: &'a File<'a>, operator: &[u8], operands: &[Object], current: Color<'a>) -> Color<'a> {
        let name = operands.last().and_then(Object::name);
        let scope = Scope::new(self.resources.own);
        match (operator.to_ascii_lowercase().as_slice(), name) {
            (b"cs", _) if self.resources.is_missing() => Color::Unset,
            (b"cs", name) => self.color_space(file, name.unwrap_or_default()).unwrap_or(Color::Unset),
            (b"scn", name) if matches!(current, Color::Patterns(_) | Color::Pattern(_)) => {
                let pattern = name.and_then(|name| self.find(file, "Pattern", name));
                pattern.map_or(Color::Unset, Color::Pattern)
            }
            (b"g", _) => Color::Gray.or_default(file, scope),
            (b"rg", _) => Color::Rgb.or_default(file, scope),
            (b"k", _) => Color::Cmyk.or_default(file, scope),
            _ => current,
        }
    }

    /// Farbraum, den der Inhalt oder ein Bild darin mit Namen nennt.
    pub fn color_space(&mut self, file: &'a File<'a>, name: &[u8]) -> Option<Color<'a>> {
        let (color, is_inherited) = Color::used(file, name, self.resources)?;
        if is_inherited {
            self.inherit(name);
        }
        Some(color)
    }
}

impl<'a> Walk<'a> {
    /// Prüft einen Inhalt. Er besteht aus einem Datenstrom oder bei Seiten aus einer Liste davon.
    pub(super) fn content(
        &mut self,
        link: &'static str,
        index: usize,
        object: &'a Object,
        resources: Resources<'a>,
        state: State<'a>,
    ) -> Load<()> {
        let file = self.file;
        self.once(link, index, object, "PDContentStream", |walk| {
            if walk.depth == MAX_DEPTH {
                return bad("Inhalte im PDF sind zu tief verschachtelt.");
            }
            let data = content_data(file, object)?;
            let mut content = Content::new(file, resources, state);
            walk.depth += 1;
            walk.operators(&data, &mut content)?;
            walk.depth -= 1;
            let names = content.inherited_names();
            file.store(names.len())?;
            walk.later.push(Later::Content(walk.checker.place()?, names));
            if resources.is_page { Ok(()) } else { walk.resources(resources) }
        })
    }

    /// Namen von Schriften und Farben in Hilfsmitteln.
    pub(super) fn resources(&mut self, resources: Resources<'a>) -> Load<()> {
        let file = self.file;
        let (Some(object), Some(resources)) = (resources.entry, resources.own) else { return Ok(()) };
        self.once("resources", 0, object, "PDResources", |walk| {
            let entries = |category| file.dict(resources, category).into_iter().flat_map(Dict::iter).map(|(_, o)| o);
            let mut names = Vec::new();
            for font in entries("Font").filter_map(|font| file.resolve(font).dict()) {
                // Bei zusammengesetzten Schriften zählt der Name der Schrift, die darin steckt.
                let inner = file.array(font, "DescendantFonts").and_then(|fonts| file.resolve(fonts.first()?).dict());
                names.push(file.get(inner.unwrap_or(font), "BaseFont"));
            }
            for space in entries("ColorSpace").filter_map(|space| file.resolve(space).array()) {
                let family = space.first().and_then(|family| file.resolve(family).name());
                match (family, space.get(1).map(|name| file.resolve(name))) {
                    (Some(b"Separation"), Some(name)) => names.push(name),
                    (Some(b"DeviceN"), Some(Object::Array(list))) => {
                        names.extend(list.iter().map(|name| file.resolve(name)));
                    }
                    _ => {}
                }
            }
            for (i, name) in names.into_iter().filter_map(Object::name).enumerate() {
                walk.at("resourcesNames", i, Label::None, |walk| walk.unicode_name(name))?;
            }
            Ok(())
        })
    }

    fn operators(&mut self, data: &[u8], content: &mut Content<'a>) -> Load<()> {
        let mut operators = Operators::new(self.file, data);
        let mut count = 0;
        while let Some(name) = content.next(self.file, &mut operators)? {
            let operands = operators.operands.as_slice();
            if let (b"BI", [Object::Dict(dict)]) = (name, operands) {
                self.at("operators", count + 1, Label::None, |walk| {
                    walk.at("inlineImageDictionary", 0, Label::None, |walk| walk.entries(dict))
                })?;
                self.at("operators", count + 2, Label::None, |walk| walk.inline_image(dict, content))?;
                count += 3;
                continue;
            }
            self.at("operators", count, Label::None, |walk| walk.operator(name, operands, content))?;
            count += 1;
        }
        Ok(())
    }

    fn operator(&mut self, name: &[u8], operands: &[Object], content: &mut Content<'a>) -> Load<()> {
        let file = self.file;
        match name {
            // Grafikzustand
            b"w" => self.number("lineWidth", operands, 0),
            b"J" => self.number("lineCap", operands, 0),
            b"j" => self.number("lineJoin", operands, 0),
            b"M" => self.number("miterLimit", operands, 0),
            b"d" => {
                if let [.., array @ Object::Array(_), _] = operands {
                    self.at("dashArray", 0, Label::None, |walk| walk.object(array))?;
                }
                self.number("dashPhase", operands, 0)
            }
            b"ri" => match operands.last() {
                Some(intent @ Object::Name(_)) => self.name("renderingIntent", Kind::CosRenderingIntent, intent),
                _ => Ok(()),
            },
            b"i" => self.number("flatness", operands, 0),
            b"gs" => {
                let Some(state) = operands.last().and_then(Object::name) else { return Ok(()) };
                let Some(object) = content.find(file, "ExtGState", state) else { return Ok(()) };
                self.graphics_state("extGState", object)
            }
            b"q" => self.check(Kind::Op_q_gsave, &|_| content.saved.len().into()),
            b"Q" => Ok(()),
            b"cm" => self.numbers("matrix", operands),

            // Pfade
            b"m" | b"l" => self.numbers("point", operands),
            b"c" | b"v" | b"y" => self.numbers("controlPoints", operands),
            b"re" => self.numbers("rectBox", operands),
            b"h" | b"n" | b"W" | b"W*" => Ok(()),
            b"f" | b"F" | b"f*" => self.fill(content),
            b"S" | b"s" => self.stroke(content),
            b"B" | b"B*" | b"b" | b"b*" => {
                self.fill(content)?;
                self.stroke(content)
            }

            // Text
            b"BT" | b"ET" | b"T*" | b"Tr" => Ok(()),
            b"Tc" => self.number("charSpace", operands, 0),
            b"Tw" => self.number("wordSpace", operands, 0),
            b"Tz" => self.number("scale", operands, 0),
            b"TL" => self.number("leading", operands, 0),
            b"Ts" => self.number("rise", operands, 0),
            b"Tf" => {
                self.number("size", operands, 0)?;
                match operands {
                    [.., font @ Object::Name(_), _] => self.name("fontName", Kind::CosName, font),
                    _ => Ok(()),
                }
            }
            b"Td" | b"TD" => {
                self.number("horizontalOffset", operands, 1)?;
                self.number("verticalOffset", operands, 0)
            }
            b"Tm" => self.numbers("controlPoints", operands),
            b"Tj" | b"'" | b"\"" => {
                if let Some(text @ Object::String(_)) = operands.last() {
                    self.at("showString", 0, Label::None, |walk| walk.object(text))?;
                }
                if name == b"\"" {
                    self.number("wordSpacing", operands, 2)?;
                    self.number("characterSpacing", operands, 1)?;
                    // Die Zeichen sieht sich veraPDF hier nicht an, nur die Schrift.
                    return self.show(&[], content);
                }
                self.show(operands, content)
            }
            b"TJ" => {
                if let Some(texts @ Object::Array(_)) = operands.last() {
                    self.at("specialStrings", 0, Label::None, |walk| walk.object(texts))?;
                }
                self.show(operands, content)
            }
            b"d0" => {
                self.number("horizontalDisplacement", operands, 1)?;
                self.number("verticalDisplacement", operands, 0)
            }
            b"d1" => self.numbers("controlPoints", operands),

            // Farben
            b"cs" | b"scn" | b"g" | b"rg" | b"k" => self.set_color(content.state.fill, operands, content),
            b"CS" | b"SCN" | b"G" | b"RG" | b"K" => self.set_color(content.state.stroke, operands, content),
            b"sc" | b"SC" => self.numbers("colorValues", operands),
            b"sh" => {
                let Some(name) = operands.last().and_then(Object::name) else { return Ok(()) };
                let Some(object) = content.find(file, "Shading", name) else { return Ok(()) };
                let place = content.resources.find(file, "Shading", name).map(|found| found.place);
                self.shading("shading", object, Scope::new(place), content.overprint)
            }

            // Bilder und Formulare
            b"Do" => {
                let Some(name) = operands.last().and_then(Object::name) else { return Ok(()) };
                let Some(object) = content.find(file, "XObject", name) else { return Ok(()) };
                self.external_object("xObject", object, content)
            }

            // Markierungen
            b"BMC" | b"MP" => {
                if name == b"BMC" {
                    content.begin_mark(0, false)?;
                }
                self.tag(operands.last())
            }
            b"BDC" | b"DP" => self.marked(name, operands, content),
            b"EMC" => {
                content.marks.pop();
                Ok(())
            }
            b"BX" | b"EX" => Ok(()),
            _ => self.check(Kind::Op_Undefined, &|_| latin1(name).into()),
        }
    }

    /// Eine Zahl unter den Operanden, gezählt vom letzten an.
    fn number(&mut self, link: &'static str, operands: &[Object], from_end: usize) -> Load<()> {
        match operands.iter().rev().nth(from_end) {
            Some(number @ (Object::Integer(_) | Object::Real(_))) => {
                self.at(link, 0, Label::None, |walk| walk.object(number))
            }
            _ => Ok(()),
        }
    }

    /// Alle Zahlen unter den Operanden.
    fn numbers(&mut self, link: &'static str, operands: &[Object]) -> Load<()> {
        let numbers = operands.iter().filter(|o| matches!(o, Object::Integer(_) | Object::Real(_)));
        for (i, number) in numbers.enumerate() {
            self.at(link, i, Label::None, |walk| walk.object(number))?;
        }
        Ok(())
    }

    pub(super) fn name(&mut self, link: &'static str, kind: Kind, object: &Object) -> Load<()> {
        let Some(name) = object.name() else { return Ok(()) };
        self.at(link, 0, Label::None, |walk| walk.check(kind, &|_| Value::Text(super::cos::name_text(name))))
    }

    /// Prüft, womit ein Text gezeigt wird.
    fn show(&mut self, operands: &[Object], content: &mut Content<'a>) -> Load<()> {
        self.text(&shown(operands), content)?;
        let mode = content.state.rendering_mode;
        if matches!(mode, 0 | 2 | 4 | 6) {
            self.fill(content)?;
        }
        if matches!(mode, 1 | 2 | 5 | 6) {
            self.stroke(content)?;
        }
        Ok(())
    }

    fn fill(&mut self, content: &mut Content<'a>) -> Load<()> {
        let state = content.state;
        self.paint("fillCS", state.fill, state.fill_overprint, content)
    }

    fn stroke(&mut self, content: &mut Content<'a>) -> Load<()> {
        let state = content.state;
        self.paint("strokeCS", state.stroke, state.stroke_overprint, content)
    }

    fn paint(&mut self, link: &'static str, color: Color<'a>, on: bool, content: &mut Content<'a>) -> Load<()> {
        if content.state.colorless {
            return Ok(());
        }
        content.overprint = Overprint { on, mode: content.state.overprint_mode };
        let done = self.color(link, color, content);
        content.overprint = Overprint::default();
        done
    }

    /// Anweisungen, die eine Farbe wählen.
    fn set_color(&mut self, color: Color<'a>, operands: &[Object], content: &mut Content<'a>) -> Load<()> {
        self.color("colorSpace", color, content)?;
        if let Some(name) = operands.last() {
            self.name("patternName", Kind::CosName, name)?;
        }
        self.numbers("colorValues", operands)
    }

    /// Ein Verweis auf ein Bild oder Formular.
    fn external_object(&mut self, link: &'static str, object: &'a Object, content: &mut Content<'a>) -> Load<()> {
        let file = self.file;
        // Auch ein Wörterbuch ohne Daten zählt.
        let Some(dict) = file.resolve(object).dict() else { return Ok(()) };
        match file.get(dict, "Subtype").name() {
            Some(b"Image") => self.image(link, 0, object, "PDXImage", content),
            Some(b"Form") => self.form(link, 0, object, content.resources.inner(file, dict), content.state),
            Some(other) => {
                self.once(link, 0, object, "PDXObject", |walk| walk.check(Kind::PDXObject, &|_| latin1(other).into()))
            }
            None => Ok(()),
        }
    }

    /// Ein Formular (Form XObject), auch die Darstellung einer Anmerkung.
    pub(super) fn form(
        &mut self,
        link: &'static str,
        index: usize,
        object: &'a Object,
        resources: Resources<'a>,
        state: State<'a>,
    ) -> Load<()> {
        let file = self.file;
        let Some(dict) = file.resolve(object).dict() else { return Ok(()) };
        self.at(link, index, Label::None, |walk| {
            walk.check(Kind::PDXForm, &|name| match name {
                "Subtype" | "Subtype2" => file.get(dict, name).name().map(latin1).into(),
                "containsPS" => dict.has("PS").into(),
                "containsOPI" => dict.has("OPI").into(),
                "containsRef" => dict.has("Ref").into(),
                other => missing(other),
            })?;
            walk.content("contentStream", 0, object, resources, state)?;
            walk.group(dict, resources)
        })
    }

    /// Angaben zur Transparenz (`/Group`) einer Seite oder eines Formulars.
    pub(super) fn group(&mut self, dict: &'a Dict, resources: Resources<'a>) -> Load<()> {
        let object = dict.raw("Group");
        let Some(group) = self.file.resolve(object).dict() else { return Ok(()) };
        self.once("Group", 0, object, "PDGroup", |walk| {
            let (space, scope) = (group.raw("CS"), Scope::new(resources.own));
            walk.color_space("colorSpace", 0, space, scope, Overprint::default(), 0).map(|_| ())
        })
    }

    fn tag(&mut self, tag: Option<&Object>) -> Load<()> {
        tag.map_or(Ok(()), |tag| self.name("tag", Kind::CosName, tag))
    }

    /// Markierung mit Eigenschaften (`BDC`, `DP`).
    fn marked(&mut self, operator: &[u8], operands: &[Object], content: &mut Content<'a>) -> Load<()> {
        let file = self.file;
        let tag = operands.iter().rev().nth(1);
        self.tag(tag)?;
        // Eigenschaften, die direkt dastehen, gehören nur zu diesem Abschnitt; die aus den Hilfsmitteln können
        // mehrere teilen.
        let (properties, id) = match operands.last() {
            Some(Object::Dict(dict)) => {
                self.marks += 1;
                (Some(dict), self.marks)
            }
            Some(Object::Name(name)) => {
                let object = content.find(file, "Properties", name).unwrap_or(&crate::pdf::NULL);
                if operator == b"BDC" && tag.is_some_and(|tag| tag.is("AF")) {
                    self.associate(object);
                }
                let dict = file.resolve(object).dict();
                (dict, dict.map_or(0, |dict| std::ptr::from_ref(dict) as usize))
            }
            _ => (None, 0),
        };
        if operator == b"BDC" {
            let has_text = properties.is_some_and(|properties| {
                file.get(properties, "ActualText").string().is_some()
                    || file.get(properties, "MCID").integer().is_some_and(|mcid| self.names_text(content.parents, mcid))
            });
            content.begin_mark(id, has_text)?;
        }
        let Some(properties) = properties else { return Ok(()) };
        self.at("properties", 0, Label::None, |walk| walk.entries(properties))?;
        if operator == b"BDC" {
            self.language(properties)?;
        }
        self.texts(properties, &[("actualText", "ActualText"), ("alt", "Alt")])
    }

    /// Texte, die in einem Wörterbuch stehen.
    pub(super) fn texts(&mut self, dict: &Dict, entries: &[(&'static str, &str)]) -> Load<()> {
        for &(link, key) in entries {
            if let Object::String(text) = self.file.get(dict, key) {
                self.at(link, 0, Label::None, |walk| walk.string(Kind::CosString, text))?;
            }
        }
        Ok(())
    }
}

/// Inhalt, der aus einem Datenstrom oder bei Seiten aus einer Liste davon besteht.
pub(super) fn content_data<'a>(file: &'a File<'a>, object: &'a Object) -> Load<Cow<'a, [u8]>> {
    let parts = file.list(object).into_iter().filter_map(Object::stream).map(|part| file.kept(part));
    let parts = parts.collect::<Load<Vec<_>>>()?;
    if let [part] = parts[..] {
        return Ok(part.into());
    }
    let size: usize = parts.iter().map(|part| part.len() + 1).sum();
    if size > MAX_SIZE {
        return bad("Der Inhalt einer Seite im PDF ist zu groß.");
    }
    file.spend(size / 64)?;
    // Zwischen zwei Teilen steht immer ein Trenner.
    Ok(parts.join(&b'\n').into())
}

/// Texte, die eine Anweisung zeigt.
pub(super) fn shown(operands: &[Object]) -> Vec<&[u8]> {
    match operands.last() {
        Some(Object::String(text)) => vec![&text.bytes],
        Some(Object::Array(items)) => items.iter().filter_map(Object::string).collect(),
        _ => Vec::new(),
    }
}

/// Anweisungen, die Farben wählen oder verwenden, ohne etwas zu füllen oder zu zeichnen. In Inhalten, die
/// ihre Farbe von außen bekommen, gelten sie nicht (ISO 32000-1, 8.7.3.3 und 9.6.5).
pub(super) fn sets_color(operator: &[u8]) -> bool {
    let choose = matches!(operator, b"cs" | b"CS" | b"sc" | b"SC" | b"scn" | b"SCN" | b"ri" | b"sh" | b"BI");
    choose || matches!(operator, b"g" | b"G" | b"rg" | b"RG" | b"k" | b"K")
}

/// Hat eine Anweisung, von der der Grafikzustand oder die Prüfung eines Hilfsmittels abhängt, die richtigen
/// Operanden? Falsche liest jedes Programm anders.
fn fits(operator: &[u8], operands: &[Object]) -> bool {
    let is_number = |object: &Object| matches!(object, Object::Integer(_) | Object::Real(_));
    match operator {
        b"Tf" => matches!(operands, [Object::Name(_), size] if is_number(size)),
        b"Tr" => matches!(operands, [Object::Integer(_)]),
        b"gs" | b"cs" | b"CS" | b"sh" | b"Do" | b"BMC" | b"MP" => matches!(operands, [Object::Name(_)]),
        b"scn" | b"SCN" => match operands {
            [numbers @ .., Object::Name(_)] => numbers.iter().all(is_number),
            numbers => numbers.iter().all(is_number),
        },
        b"Tj" | b"'" => matches!(operands, [Object::String(_)]),
        b"\"" => matches!(operands, [word, character, Object::String(_)] if is_number(word) && is_number(character)),
        b"TJ" => matches!(operands, [Object::Array(_)]),
        b"BDC" | b"DP" => matches!(operands, [Object::Name(_), Object::Name(_) | Object::Dict(_)]),
        _ => true,
    }
}

/// Gehören diese Operanden zu einem Bild direkt im Inhalt, das nur angibt, wo Farbe hinkommt?
fn is_stencil(operands: &[Object]) -> bool {
    matches!(operands, [Object::Dict(image)] if image.raw("IM").bool() == Some(true))
}

/// Liest die Angaben zu einem Bild, das direkt im Inhalt steht, vom Wort `BI` bis zum Wort `ID`.
fn image_entries(lexer: &mut Lexer) -> Load<Dict> {
    let mut dict = Dict::default();
    for _ in 0..MAX_OPERANDS {
        match lexer.instruction()? {
            Token::Word(b"ID") => return Ok(dict),
            Token::Object(Object::Name(key)) => match lexer.instruction()? {
                Token::Object(value) => dict.insert(key, value),
                // Ein unbekanntes Wort zählt wie `null`.
                Token::Word(word) if !matches!(word, b"BI" | b"ID") => {}
                _ => break,
            },
            _ => break,
        }
    }
    bad("Ein Bild im Inhalt einer Seite ist beschädigt.")
}

/// Überspringt die Daten eines Bildes hinter dem Wort `ID`. Sie enden wie bei veraPDF beim ersten `EI`,
/// hinter dem der Inhalt aufhört oder mit einem Operanden oder einer Anweisung weitergeht, sonst mit dem
/// Inhalt.
fn skip_image(file: &File, lexer: &mut Lexer) -> Load<()> {
    let (data, start) = (lexer.data, lexer.pos);
    lexer.pos = data.len();
    for end in memchr::memmem::find_iter(&data[start..], b"EI").map(|at| start + at + 2) {
        let mut ahead = Lexer::new(data, end);
        let goes_on = ahead.peek().is_none_or(is_space)
            && match ahead.instruction() {
                Ok(Token::Word(word)) => OPERATORS.split(' ').any(|name| name.as_bytes() == word),
                Ok(_) => true,
                Err(_) => false,
            };
        if goes_on {
            lexer.pos = end;
            break;
        }
        // Eine offene Klammer in den Daten kann bis zum Schluss reichen.
        file.spend((ahead.pos - end) / 2)?;
    }
    Ok(())
}
