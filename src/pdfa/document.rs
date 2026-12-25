//! Dokument und Seiten: Ausgabebedingungen, Anmerkungen, Aktionen, Formulare, Ebenen, Unterschriften.

use super::color::{Scope, is_color_space};
use super::content::{Resources, State};
use super::{Kind, Label, Load, Value, Walk, cms, missing, too_deep};
use crate::pdf::lexer::Lexer;
use crate::pdf::{Dict, File, Key, Object, latin1, text};
use memchr::memmem::find;
use std::collections::{BTreeSet, HashSet};
use std::ptr::from_ref;

/// Tiefer verschachtelte Aktionen und Formularfelder kommen nicht vor.
const MAX_DEPTH: usize = 200;

/// Seite mit den Angaben, die sie aus dem Seitenbaum übernimmt.
pub(super) struct Page<'a> {
    pub key: Option<Key>,
    pub dict: &'a Dict,
    pub resources: Resources<'a>,
    media_box: Option<&'a [Object]>,
    crop_box: Option<&'a [Object]>,
}

impl<'a> Walk<'a> {
    pub(super) fn document(&mut self) -> Load<()> {
        let file = self.file;
        let catalog = file.catalog();
        let names = file.dict(catalog, "Names");
        self.associate(catalog.raw("AF"));
        let has_metadata = self.metadata_stream(catalog.raw("Metadata")).is_some();
        self.check(Kind::PDDocument, &|name| match name {
            "containsAA" => catalog.has("AA").into(),
            "containsMetadata" => has_metadata.into(),
            "containsStructTreeRoot" => file.get(catalog, "StructTreeRoot").plain_dict().is_some().into(),
            "containsAlternatePresentations" => names.is_some_and(|names| names.has("AlternatePresentations")).into(),
            other => missing(other),
        })?;
        self.output_intents(catalog)?;
        for (i, page) in self.pages(catalog)?.iter().enumerate() {
            self.page(i, page)?;
        }
        self.metadata(catalog.raw("Metadata"), true)?;
        self.interactive_form(catalog)?;
        self.additional_actions(catalog, &["WC", "WS", "DS", "WP", "DP"])?;
        self.action("OpenAction", 0, catalog.raw("OpenAction"), 0)?;
        self.outlines(catalog)?;
        self.optional_content(catalog)?;
        self.structure(catalog)?;
        self.language(catalog)?;
        if let Some(rights) = file.dict(catalog, "Perms") {
            self.at("Perms", 0, Label::None, |walk| walk.check(Kind::PDPerms, &|_| keys(rights).into()))?;
        }
        Ok(())
    }

    fn output_intents(&mut self, catalog: &'a Dict) -> Load<()> {
        let file = self.file;
        let intents = file.array(catalog, "OutputIntents").unwrap_or_default().iter();
        let intents: Vec<_> = intents.filter_map(|object| Some((object, file.resolve(object).dict()?))).collect();
        if intents.is_empty() {
            return Ok(());
        }
        // Es zählen nur Verweise.
        let profiles = intents.iter().filter_map(|(_, intent)| intent.raw("DestOutputProfile").key());
        let profiles: Vec<Key> = profiles.collect();
        self.at("outputIntents", 0, Label::None, |walk| {
            walk.check(Kind::OutputIntents, &|name| match name {
                "sameOutputProfileIndirect" => profiles.windows(2).all(|pair| pair[0] == pair[1]).into(),
                "outputProfileIndirects" => {
                    let mut seen = HashSet::new();
                    let profiles = profiles.iter().filter(|profile| seen.insert(**profile));
                    profiles.map(Key::to_string).collect::<Vec<_>>().join(",").into()
                }
                other => missing(other),
            })?;
            for (i, (object, intent)) in intents.into_iter().enumerate() {
                walk.once("outputIntents", i, object, "PDOutputIntent", |walk| walk.output_intent(intent))?;
            }
            Ok(())
        })
    }

    fn output_intent(&mut self, intent: &'a Dict) -> Load<()> {
        let subtype = self.file.get(intent, "S").name().map(latin1);
        self.check(Kind::PDOutputIntent, &|name| match name {
            "S" => subtype.clone().into(),
            "containsDestOutputProfileRef" => intent.has("DestOutputProfileRef").into(),
            other => missing(other),
        })?;
        self.output_profile(intent, subtype.as_deref())
    }

    /// Alle Seiten in ihrer Reihenfolge.
    fn pages(&self, catalog: &'a Dict) -> Load<Vec<Page<'a>>> {
        let file = self.file;
        let mut pages = Vec::new();
        let mut seen = HashSet::new();
        let Some(root) = file.dict(catalog, "Pages") else { return Ok(pages) };
        let empty = |dict| Page { key: None, dict, resources: Resources::default(), media_box: None, crop_box: None };
        let mut open = vec![(root, catalog.raw("Pages"), empty(root))];
        let mut is_root = true;
        // Auch ein unbrauchbarer Eintrag hebt den aus dem übergeordneten Knoten auf.
        let sides = |dict: &'a Dict, key: &str, inherited| match dict.raw(key) {
            Object::Null => inherited,
            _ => file.array(dict, key),
        };
        while let Some((dict, object, parent)) = open.pop() {
            if object.key().is_some_and(|key| !seen.insert(key)) {
                continue;
            }
            let page = Page {
                key: object.key(),
                dict,
                resources: Resources::page(file, dict, parent.resources),
                media_box: sides(dict, "MediaBox", parent.media_box),
                crop_box: sides(dict, "CropBox", parent.crop_box),
            };
            if !std::mem::take(&mut is_root) && file.get(dict, "Type").is("Page") {
                pages.push(page);
                continue;
            }
            for kid in file.array(dict, "Kids").unwrap_or_default().iter().rev() {
                if let Some(dict) = file.resolve(kid).dict() {
                    open.push((dict, kid, Page { key: None, dict, ..page }));
                }
            }
        }
        Ok(pages)
    }

    fn page(&mut self, index: usize, page: &Page<'a>) -> Load<()> {
        let (file, dict) = (self.file, page.dict);
        let label = page.key.map_or(Label::None, |key| Label::Object(key, "PDPage"));
        self.at("pages", index, label, |walk| {
            walk.associate_page(page);
            let group = file.dict(dict, "Group");
            // Namen aus den Hilfsmitteln zählen hier nicht.
            let has_color_space = group.is_some_and(|group| is_color_space(file, group.raw("CS"), Scope::default(), 0));
            let transparent = walk.is_transparent(page)?;
            walk.check(Kind::PDPage, &|name| match name {
                "containsAA" => dict.has("AA").into(),
                "containsPresSteps" => dict.has("PresSteps").into(),
                "containsGroupCS" => has_color_space.into(),
                "containsTransparency" => transparent.into(),
                other => missing(other),
            })?;
            walk.additional_actions(dict, &["O", "C"])?;
            if matches!(file.get(dict, "Contents"), Object::Array(_) | Object::Stream(_)) {
                let state = State::new(file, page.resources);
                walk.content("contentStream", 0, dict.raw("Contents"), page.resources, state)?;
            }
            walk.annotations(page)?;
            walk.group(dict, page.resources)?;
            let own = |key: &str| file.array(dict, key);
            let boxes = [
                ("MediaBox", page.media_box),
                ("CropBox", page.crop_box),
                ("BleedBox", own("BleedBox")),
                ("TrimBox", own("TrimBox")),
                ("ArtBox", own("ArtBox")),
            ];
            for (link, sides) in boxes {
                let Some(sides) = sides else { continue };
                walk.at(link, 0, Label::None, |walk| walk.rectangle(sides))?;
            }
            walk.resources(page.resources)
        })
    }

    fn rectangle(&mut self, sides: &'a [Object]) -> Load<()> {
        let file = self.file;
        let side = |i: usize| sides.get(i).and_then(|side| file.resolve(side).plain_number());
        self.check(Kind::CosBBox, &|name| match name {
            "left" => side(0).into(),
            "bottom" => side(1).into(),
            "right" => side(2).into(),
            "top" => side(3).into(),
            other => missing(other),
        })?;
        self.elements(sides)
    }

    fn annotations(&mut self, page: &Page<'a>) -> Load<()> {
        let file = self.file;
        for (i, (object, dict)) in plain_dicts(file, file.array(page.dict, "Annots")).enumerate() {
            let subtype = file.get(dict, "Subtype").name();
            let kind = match subtype {
                Some(b"Widget") => "PDWidgetAnnot",
                Some(b"Link") => "PDLinkAnnot",
                Some(b"Popup") => "PDPopupAnnot",
                _ => "PDAnnot",
            };
            self.once("annots", i, object, kind, |walk| walk.annotation(dict, subtype, page.resources))?;
        }
        Ok(())
    }

    fn annotation(&mut self, dict: &'a Dict, subtype: Option<&[u8]>, resources: Resources<'a>) -> Load<()> {
        let file = self.file;
        let sides = file.array(dict, "Rect").unwrap_or_default();
        let size = |from: usize, to: usize| {
            let side = |i: usize| file.resolve(sides.get(i)?).number();
            Some(side(to)? - side(from)?)
        };
        let appearance = file.get(dict, "AP").plain_dict();
        let normal = appearance.map(|ap| file.get(ap, "N"));
        let forms = self.appearances(dict);
        let kind = if subtype == Some(b"Widget") { Kind::PDWidgetAnnot } else { Kind::PDAnnot };
        self.check(kind, &|name| match name {
            "Subtype" => subtype.map(latin1).into(),
            "F" => file.get(dict, "F").integer().into(),
            "AP" => appearance.map(keys).into(),
            "N_type" => match normal {
                Some(Object::Stream(_)) => "Stream".into(),
                Some(Object::Dict(_)) => "Dict".into(),
                _ => Value::Null,
            },
            "FT" => file.inherited(dict, "FT").name().map(latin1).into(),
            "containsAppearances" => (!forms.is_empty()).into(),
            "width" => size(0, 2).into(),
            "height" => size(1, 3).into(),
            "containsA" => dict.has("A").into(),
            "containsAA" => dict.has("AA").into(),
            "entries" => keys(dict).into(),
            other => missing(other),
        })?;
        for (i, object) in forms.into_iter().enumerate() {
            let Some(form) = file.resolve(object).dict() else { continue };
            let resources = resources.inner(file, form);
            self.form("appearance", i, object, resources, State::new(file, resources))?;
        }
        self.action("A", 0, dict.raw("A"), 0)?;
        self.additional_actions(dict, &["E", "X", "D", "U", "Fo", "Bl", "PO", "PC", "PV", "PI"])?;
        self.structure_language(dict)
    }

    /// Darstellungen einer Anmerkung (`N`, `D` und `R`, auch für mehrere Zustände).
    pub(super) fn appearances(&self, annotation: &'a Dict) -> Vec<&'a Object> {
        let file = self.file;
        let mut forms = Vec::new();
        let appearances = file.get(annotation, "AP").plain_dict().into_iter().flat_map(Dict::iter);
        for (_, object) in appearances.filter(|(key, _)| matches!(*key, b"N" | b"D" | b"R")) {
            match file.resolve(object) {
                Object::Stream(_) => forms.push(object),
                Object::Dict(states) => {
                    forms.extend(states.iter().map(|(_, o)| o).filter(|o| file.resolve(o).stream().is_some()));
                }
                _ => {}
            }
        }
        forms
    }

    /// Sprache einer Anmerkung oder eines Formularfeldes; sie steht beim zugehörigen Strukturelement.
    fn structure_language(&mut self, dict: &Dict) -> Load<()> {
        let number = self.file.get(dict, "StructParent").integer();
        let element = self.structure_parent(number).and_then(Object::dict);
        element.map_or(Ok(()), |element| self.language(element))
    }

    pub(super) fn language(&mut self, dict: &Dict) -> Load<()> {
        match self.file.get(dict, "Lang") {
            Object::String(lang) => self.at("Lang", 0, Label::None, |walk| walk.string(Kind::CosLang, lang)),
            _ => Ok(()),
        }
    }

    /// Aktionen, die Ereignisse auslösen (`/AA`); `events` nennt die Ereignisse, die es hier gibt.
    fn additional_actions(&mut self, dict: &'a Dict, events: &[&str]) -> Load<()> {
        let object = dict.raw("AA");
        let Some(actions) = self.file.resolve(object).dict() else { return Ok(()) };
        self.once("AA", 0, object, "PDAdditionalActions", |walk| {
            for (i, event) in events.iter().enumerate() {
                walk.action("Actions", i, actions.raw(event), 0)?;
            }
            Ok(())
        })
    }

    fn action(&mut self, link: &'static str, index: usize, object: &'a Object, depth: usize) -> Load<()> {
        match self.file.resolve(object) {
            Object::Dict(dict) => self.check_action(link, index, object, dict, depth),
            _ => Ok(()),
        }
    }

    fn check_action(
        &mut self,
        link: &'static str,
        index: usize,
        object: &'a Object,
        dict: &'a Dict,
        depth: usize,
    ) -> Load<()> {
        let file = self.file;
        if depth == MAX_DEPTH {
            return too_deep();
        }
        let subtype = file.get(dict, "S").name();
        let kind = match subtype {
            Some(b"GoTo") => "PDGoToAction",
            Some(b"GoToR") => "PDGoToRemoteAction",
            Some(b"Named") => "PDNamedAction",
            Some(b"Rendition") => "PDRenditionAction",
            _ => "PDAction",
        };
        self.once(link, index, object, kind, |walk| {
            let get = |name: &str| file.get(dict, name).name().map(latin1).into();
            walk.check(if kind == "PDNamedAction" { Kind::PDNamedAction } else { Kind::PDAction }, &get)?;
            let next = dict.raw("Next");
            let next = file.array(dict, "Next").unwrap_or(std::slice::from_ref(next));
            for (i, (action, _)) in plain_dicts(file, Some(next)).enumerate() {
                walk.action("Next", i, action, depth + 1)?;
            }
            Ok(())
        })
    }

    /// Lesezeichen.
    fn outlines(&mut self, catalog: &'a Dict) -> Load<()> {
        let file = self.file;
        let Some(root) = file.dict(catalog, "Outlines") else { return Ok(()) };
        let mut open = vec![root.raw("First")];
        let mut index = 0;
        let mut seen = HashSet::new();
        while let Some(object) = open.pop() {
            let Some(dict) = file.resolve(object).dict().filter(|dict| seen.insert(from_ref(*dict))) else { continue };
            let label = object.key().map_or(Label::None, |key| Label::Text(format!("outline {key}")));
            self.at("Outlines", index, label, |walk| {
                // Hier zählt auch ein Datenstrom.
                if let Some(action) = file.get(dict, "A").dict() {
                    walk.check_action("A", 0, dict.raw("A"), action, 0)?;
                }
                match file.get(dict, "Title") {
                    Object::String(title) => {
                        walk.at("Title", 0, Label::None, |walk| walk.string(Kind::CosString, title))
                    }
                    _ => Ok(()),
                }
            })?;
            index += 1;
            open.extend([dict.raw("Next"), dict.raw("First")]);
        }
        Ok(())
    }

    /// Ebenen, die sich ein- und ausblenden lassen.
    fn optional_content(&mut self, catalog: &'a Dict) -> Load<()> {
        let file = self.file;
        let Some(properties) = file.dict(catalog, "OCProperties") else { return Ok(()) };
        let groups = file.array(properties, "OCGs").unwrap_or_default().iter();
        let groups = groups.filter(|group| matches!(file.resolve(group), Object::Dict(_)));
        let groups: Vec<Option<String>> = groups.map(|group| group_name(file, group)).collect();
        self.once("OCProperties", 0, catalog.raw("OCProperties"), "PDOCProperties", |walk| {
            let mut names = HashSet::new();
            let default = plain_dicts(file, Some(std::slice::from_ref(properties.raw("D")))).map(|d| ("D", 0, d));
            let configs = plain_dicts(file, file.array(properties, "Configs")).enumerate();
            for (link, i, (object, config)) in default.chain(configs.map(|(i, config)| ("Configs", i, config))) {
                let name = file.get(config, "Name").string().map(text);
                let duplicate = name.as_ref().is_some_and(|name| names.contains(name));
                walk.once(link, i, object, "PDOCConfig", |walk| {
                    walk.optional_content_config(config, name.clone(), duplicate, &groups)
                })?;
                names.extend(name);
            }
            Ok(())
        })
    }

    fn optional_content_config(
        &mut self,
        config: &'a Dict,
        config_name: Option<String>,
        duplicate: bool,
        groups: &[Option<String>],
    ) -> Load<()> {
        let file = self.file;
        file.spend(5 * groups.len())?;
        let missing_groups = || {
            // Es zählen die Namen. Eine Ebene ohne Namen gilt als nicht aufgeführt.
            let mut listed = HashSet::new();
            let mut open = vec![file.array(config, "Order")?];
            let mut seen = HashSet::new();
            while let Some(items) = open.pop() {
                // Eine Liste kann sich über einen Verweis selbst enthalten.
                if !seen.insert(items.as_ptr()) {
                    continue;
                }
                for item in items {
                    match file.resolve(item) {
                        Object::Array(items) => open.push(items),
                        _ => listed.extend(group_name(file, item)),
                    }
                }
            }
            let missing = groups.iter().filter(|group| group.as_ref().is_none_or(|name| !listed.contains(name)));
            let missing: BTreeSet<&str> = missing.map(|group| group.as_deref().unwrap_or_default()).collect();
            (!missing.is_empty()).then(|| Vec::from_iter(missing).join(","))
        };
        self.check(Kind::PDOCConfig, &|name| match name {
            "Name" => config_name.clone().into(),
            "hasDuplicateName" => duplicate.into(),
            "OCGsNotContainedInOrder" => missing_groups().into(),
            "AS" => {
                let usages = plain_dicts(file, file.array(config, "AS"));
                let events = usages.filter_map(|(_, usage)| file.get(usage, "Event").name());
                config.has("AS").then(|| events.map(latin1).collect::<String>()).into()
            }
            other => missing(other),
        })
    }

    /// Interaktives Formular.
    fn interactive_form(&mut self, catalog: &'a Dict) -> Load<()> {
        let file = self.file;
        let object = catalog.raw("AcroForm");
        let Some(form) = file.resolve(object).dict() else { return Ok(()) };
        self.once("AcroForm", 0, object, "PDAcroForm", |walk| {
            walk.check(Kind::PDAcroForm, &|name| match name {
                // Was weder wahr noch falsch ist, gilt als wahr.
                "NeedAppearances" => {
                    let value = file.get(form, "NeedAppearances").bool().unwrap_or(true);
                    form.has("NeedAppearances").then_some(value).into()
                }
                "containsXFA" => form.has("XFA").into(),
                other => missing(other),
            })?;
            for (i, field) in file.array(form, "Fields").unwrap_or_default().iter().enumerate() {
                walk.field("formFields", i, field, 0)?;
            }
            Ok(())
        })
    }

    fn field(&mut self, link: &'static str, index: usize, object: &'a Object, depth: usize) -> Load<()> {
        let file = self.file;
        let Some(dict) = file.resolve(object).dict() else { return Ok(()) };
        if depth == MAX_DEPTH {
            return too_deep();
        }
        let kind = match file.inherited(dict, "FT").name() {
            Some(b"Tx") => "PDTextField",
            Some(b"Sig") => "PDSignatureField",
            _ => "PDFormField",
        };
        self.once(link, index, object, kind, |walk| {
            walk.check(Kind::PDFormField, &|_| dict.has("AA").into())?;
            if kind == "PDSignatureField" {
                walk.signature(dict.raw("V"))?;
            }
            walk.additional_actions(dict, &["K", "F", "V", "C"])?;
            walk.structure_language(dict)?;
            let kids = file.array(dict, "Kids").unwrap_or_default().iter();
            // Kinder ohne Namen sind nur Darstellungen des Feldes auf den Seiten.
            let fields = kids.filter(|kid| file.resolve(kid).dict().is_some_and(|kid| kid.has("T")));
            for (i, kid) in fields.enumerate() {
                walk.field("Kids", i, kid, depth + 1)?;
            }
            Ok(())
        })
    }

    fn signature(&mut self, object: &'a Object) -> Load<()> {
        let file = self.file;
        let Some(dict) = file.resolve(object).plain_dict() else { return Ok(()) };
        self.once("V", 0, object, "PDSignature", |walk| {
            file.spend(file.data.len() / 16)?;
            walk.check(Kind::PDSignature, &|_| covers_file(file, dict).into())?;
            if let Some(contents) = file.get(dict, "Contents").string() {
                file.spend(contents.len() / 4)?;
                let Some(found) = cms::read(contents) else {
                    return Err(file.suspect("Eine Unterschrift im PDF ist beschädigt oder ungewöhnlich."));
                };
                walk.at("Contents", 0, Label::None, |walk| {
                    walk.check(Kind::PKCSDataObject, &|name| match name {
                        "SignerInfoCount" => found.signers.into(),
                        "signingCertificatePresent" => found.has_certificate.into(),
                        other => missing(other),
                    })
                })?;
            }
            for (i, (_, reference)) in plain_dicts(file, file.array(dict, "Reference")).enumerate() {
                let rights = file.dict(file.catalog(), "Perms");
                walk.at("Reference", i, Label::None, |walk| {
                    walk.check(Kind::PDSigRef, &|name| match name {
                        "permsContainDocMDP" => rights.is_some_and(|rights| rights.has("DocMDP")).into(),
                        "entries" => keys(reference).into(),
                        other => missing(other),
                    })
                })?;
            }
            Ok(())
        })
    }
}

/// Alle Wörterbücher in einer Liste, je mit dem Eintrag, der zu ihnen führt.
fn plain_dicts<'a>(file: &'a File, list: Option<&'a [Object]>) -> impl Iterator<Item = (&'a Object, &'a Dict)> {
    list.unwrap_or_default().iter().filter_map(|object| Some((object, file.resolve(object).plain_dict()?)))
}

fn group_name(file: &File, group: &Object) -> Option<String> {
    let name = file.get(file.resolve(group).dict()?, "Name").string()?;
    file.spend(10 + name.len() / 4).ok()?;
    Some(text(name))
}

/// Umfasst die Unterschrift alles außer sich selbst, was bis zum nächsten `%%EOF` in der Datei steht?
/// Was danach kommt, hat jemand später angehängt.
fn covers_file(file: &File, signature: &Dict) -> bool {
    let range = file.array(signature, "ByteRange").unwrap_or_default().iter();
    let range: Vec<usize> = range.filter_map(|n| usize::try_from(file.resolve(n).integer()?).ok()).collect();
    let &[0, start, after, rest] = range.as_slice() else { return false };
    let mut lexer = Lexer::new(file.data, start);
    let contents = lexer.peek() == Some(b'<') && lexer.object().is_ok_and(|o| o.string() == contents(signature));
    let Some(end) = file.data.get(after..).and_then(|rest| find(rest, b"%%EOF")) else { return false };
    let mut end = Lexer::new(file.data, after + end + 5);
    end.eat_eol();
    contents && lexer.pos == after && after.checked_add(rest) == Some(end.pos)
}

fn contents(signature: &Dict) -> Option<&[u8]> {
    signature.raw("Contents").string()
}

/// Alle Schlüssel, getrennt durch `&`.
pub(super) fn keys(dict: &Dict) -> String {
    dict.iter().map(|(key, _)| latin1(key)).collect::<Vec<_>>().join("&")
}
