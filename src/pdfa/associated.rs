//! Zugehörige Dateien (`/AF`, ISO 19005-3, 6.8): Bei jeder eingebetteten Datei muss feststehen, wozu sie
//! gehört. In einer E-Rechnung ist das die XML-Datei, und sie gehört zum Dokument.

use super::Walk;
use super::document::Page;
use crate::pdf::{Dict, Object};
use std::collections::HashSet;
use std::ptr::from_ref;

impl<'a> Walk<'a> {
    /// Merkt sich die Dateien, die ein Objekt mit `/AF` als zugehörig nennt. Es zählen nur Verweise in einer Liste.
    pub(super) fn associate(&mut self, files: &'a Object) {
        let file = self.file;
        let files = file.resolve(files).array().unwrap_or_default().iter().filter(|item| item.key().is_some());
        self.associated.extend(files.filter_map(|item| file.resolve(item).dict()).map(from_ref));
    }

    /// Merkt sich die Dateien, die eine Seite, ihre Anmerkungen oder ihre Bilder und Formulare nennen. Bei
    /// Bildern und Formularen kommt es nicht darauf an, ob die Seite sie auch zeigt.
    pub(super) fn associate_page(&mut self, page: &Page<'a>) {
        let file = self.file;
        self.associate(page.dict.raw("AF"));
        let mut objects = Vec::new();
        for annotation in file.array(page.dict, "Annots").unwrap_or_default() {
            let Some(annotation) = file.resolve(annotation).dict() else { continue };
            self.associate(annotation.raw("AF"));
            objects.extend(self.appearances(annotation).into_iter().filter_map(|form| file.resolve(form).dict()));
        }
        let mut open = vec![page.resources.own];
        let mut seen = HashSet::new();
        loop {
            for object in objects.drain(..) {
                let subtype = file.get(object, "Subtype").name();
                if matches!(subtype, Some(b"Form" | b"Image" | b"PS")) {
                    self.associate(object.raw("AF"));
                }
                if subtype == Some(b"Form") {
                    open.push(file.get(object, "Resources").plain_dict());
                }
            }
            let Some(resources) = open.pop() else { return };
            let Some(resources) = resources.filter(|dict| seen.insert(from_ref(*dict))) else { continue };
            let entries = |category: &str| {
                let entries = file.dict(resources, category).into_iter().flat_map(Dict::iter);
                entries.filter_map(|(_, object)| file.resolve(object).dict())
            };
            objects.extend(entries("XObject"));
            let patterns = entries("Pattern").filter(|p| file.get(p, "PatternType").integer() == Some(1));
            let fonts = entries("Font").filter(|font| file.get(font, "Subtype").is("Type3"));
            open.extend(patterns.chain(fonts).map(|dict| file.get(dict, "Resources").plain_dict()));
        }
    }
}
