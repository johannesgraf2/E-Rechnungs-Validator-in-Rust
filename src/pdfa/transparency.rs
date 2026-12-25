//! Sucht auf einer Seite nach Durchscheinendem (ISO 32000-1, 11).
//!
//! Durchgesehen wird jede Seite, auch wenn keine Regel danach fragt: Der Gang legt mit fest, über welche
//! Einträge die Schriften gelesen sind (siehe [`Walk::read_font`]).

use super::color::Color;
use super::content::{Content, Operators, Resources, State, content_data, shown};
use super::document::Page;
use super::{Walk, too_deep};
use crate::Load;
use crate::pdf::{Dict, File, Object};
use std::collections::HashMap;
use std::ptr::from_ref;

/// Tiefer verschachtelte Inhalte kommen nicht vor.
const MAX_DEPTH: usize = 100;

/// So viel Speicher braucht ein durchgesehener Inhalt.
const VISIT_SIZE: usize = 200;

struct Search<'w, 'a> {
    walk: &'w mut Walk<'a>,
    /// Inhalte, die schon durchgesehen sind, und ob darin etwas durchscheint.
    known: HashMap<Visit, bool>,
    depth: usize,
}

/// Inhalt und der Zustand, in dem er benutzt wird, soweit es darauf ankommt.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Visit {
    content: *const Object,
    font: Option<(*const Object, Option<*const Dict>)>,
    mode: i64,
    patterns: [Option<*const Object>; 2],
    flags: [bool; 6],
}

impl<'a> Walk<'a> {
    /// Scheint auf der Seite etwas durch? Auch alle Darstellungen der Anmerkungen zählen.
    pub(super) fn is_transparent(&mut self, page: &Page<'a>) -> Load<bool> {
        let file = self.file;
        let mut search = Search { walk: self, known: HashMap::new(), depth: 0 };
        let mut found = search.content(page.dict.raw("Contents"), page.resources, State::new(file, page.resources))?;
        for annotation in file.array(page.dict, "Annots").unwrap_or_default() {
            let Some(annotation) = file.resolve(annotation).dict() else { continue };
            for form in search.walk.appearances(annotation) {
                let Some(dict) = file.resolve(form).dict() else { continue };
                let state = State::new(file, page.resources.inner(file, dict));
                found |= search.form(form, dict, page.resources, state)?;
            }
        }
        Ok(found)
    }
}

impl<'a> Search<'_, 'a> {
    fn content(&mut self, object: &'a Object, resources: Resources<'a>, state: State<'a>) -> Load<bool> {
        let file = self.walk.file;
        let visit = Visit::new(file, object, &state);
        if let Some(&known) = self.known.get(&visit) {
            return Ok(known);
        }
        if self.depth == MAX_DEPTH {
            return too_deep();
        }
        // Benutzt sich der Inhalt selbst, ist hier Schluss.
        file.store(VISIT_SIZE)?;
        self.known.insert(visit, false);
        self.depth += 1;
        let mut content = Content::new(file, resources, state);
        let mut found = false;
        let data = content_data(file, object)?;
        let mut operators = Operators::new(file, &data);
        while let Some(name) = content.next(file, &mut operators)? {
            found |= self.operator(name, &operators.operands, &mut content)?;
        }
        self.depth -= 1;
        self.known.insert(visit, found);
        Ok(found)
    }

    fn operator(&mut self, name: &[u8], operands: &[Object], content: &mut Content<'a>) -> Load<bool> {
        let file = self.walk.file;
        let state = content.state;
        Ok(match name {
            b"f" | b"F" | b"f*" => self.fill(content)?,
            b"S" | b"s" => self.stroke(content)?,
            b"B" | b"B*" | b"b" | b"b*" => self.fill(content)? | self.stroke(content)?,
            b"Tj" | b"'" | b"\"" | b"TJ" => self.text(&shown(operands), content)?,
            b"sh" => state.fill_alpha || state.blended || state.masked,
            // Ob es das Bild oder Formular gibt, spielt dafür keine Rolle.
            b"Do" if state.fill_alpha || state.blended || state.masked => true,
            b"Do" => {
                let object =
                    operands.last().and_then(Object::name).and_then(|name| content.find(file, "XObject", name));
                let Some(object) = object else { return Ok(false) };
                let Some(dict) = file.resolve(object).dict() else { return Ok(false) };
                match file.get(dict, "Subtype").name() {
                    Some(b"Image") => {
                        file.get(dict, "SMask").stream().is_some()
                            || file.get(dict, "SMaskInData").integer().is_some_and(|value| value > 0)
                    }
                    Some(b"Form") => self.form(object, dict, content.resources, state)?,
                    _ => false,
                }
            }
            _ => false,
        })
    }

    /// Formular; `resources` sind die Hilfsmittel des Inhalts, der es benutzt.
    fn form(&mut self, object: &'a Object, dict: &'a Dict, resources: Resources<'a>, state: State<'a>) -> Load<bool> {
        let file = self.walk.file;
        let is_group = file.dict(dict, "Group").is_some_and(|group| file.get(group, "S").is("Transparency"));
        Ok(self.content(object, resources.inner(file, dict), state)? | is_group)
    }

    fn fill(&mut self, content: &Content<'a>) -> Load<bool> {
        self.paint(content.state.fill, content.state.fill_alpha, content)
    }

    fn stroke(&mut self, content: &Content<'a>) -> Load<bool> {
        self.paint(content.state.stroke, content.state.stroke_alpha, content)
    }

    fn paint(&mut self, color: Color<'a>, alpha: bool, content: &Content<'a>) -> Load<bool> {
        let file = self.walk.file;
        let state = content.state;
        if alpha || state.blended || state.masked {
            return Ok(true);
        }
        let Color::Pattern(object) = color else { return Ok(false) };
        let Some(dict) = file.resolve(object).dict().filter(|_| !state.colorless) else { return Ok(false) };
        if file.get(dict, "PatternType").integer() == Some(2) {
            return Ok(false);
        }
        let resources = content.resources.inner(file, dict).passing();
        self.content(object, resources, content.pattern(file, dict))
    }

    fn text(&mut self, texts: &[&[u8]], content: &Content<'a>) -> Load<bool> {
        let state = content.state;
        let mode = state.rendering_mode;
        let is_filled = matches!(mode, 0 | 2 | 4 | 6);
        let is_stroked = matches!(mode, 1 | 2 | 5 | 6);
        let mut found = false;
        if let Some(usage) = state.font {
            self.walk.read_font(usage, mode)?;
            if (is_filled || is_stroked)
                && let Some(font) = self.walk.font(usage)?
            {
                let file = self.walk.file;
                for program in texts.iter().flat_map(|text| font.char_procs(file, text)) {
                    found |= self.content(program, content.resources.glyph(file, font.dict, program), state)?;
                }
            }
        }
        Ok(found | (is_filled && self.fill(content)?) | (is_stroked && self.stroke(content)?))
    }
}

impl Visit {
    fn new<'a>(file: &'a File<'a>, content: &'a Object, state: &State<'a>) -> Visit {
        let pattern = |color| if let Color::Pattern(object) = color { Some(from_ref(object)) } else { None };
        Visit {
            content: file.resolve(content),
            font: state.font.map(|font| (from_ref(font.object), font.owner.map(from_ref))),
            mode: state.rendering_mode,
            patterns: [pattern(state.fill), pattern(state.stroke)],
            flags: [
                state.fill_alpha,
                state.stroke_alpha,
                state.blended,
                state.masked,
                state.colorless,
                matches!(state.fill, Color::Patterns(_)),
            ],
        }
    }
}
