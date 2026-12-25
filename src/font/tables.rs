//! Tabellen, auf die sich Schriften in PDF-Dateien verlassen: Texte zu Zeichennamen und vordefinierte CMaps.
//! Mustang bringt sie mit; gelesen werden sie erst, wenn ein PDF sie braucht.

use super::cmap::CMap;
use super::encoding::GlyphList;
use crate::library::{Read, Shelf, get};
use crate::{Load, LoadError};
use std::io;
use std::sync::Arc;

pub struct Tables<'r> {
    read: Read<'r>,
    glyph_lists: Shelf<GlyphList>,
    cmaps: Shelf<CMap>,
}

impl<'r> Tables<'r> {
    /// `read` liefert den Inhalt einer Datei; die Namen sind Pfade wie im Programmarchiv von Mustang.
    pub fn new(read: impl Fn(&str) -> io::Result<Vec<u8>> + Send + Sync + 'r) -> Tables<'r> {
        Tables { read: Box::new(read), glyph_lists: Shelf::default(), cmaps: Shelf::default() }
    }

    pub fn glyph_list(&self) -> Load<Arc<GlyphList>> {
        get(&self.glyph_lists, "font/AdobeGlyphList.txt", |path| Ok(GlyphList::read(&self.text(path)?)))
    }

    /// Vordefinierte CMap; `None`, wenn es sie nicht gibt.
    pub fn cmap(&self, name: &str) -> Load<Option<Arc<CMap>>> {
        // Der Name kommt aus dem PDF und darf nicht auf andere Dateien zeigen.
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Ok(None);
        }
        // Was es nicht gibt, bleibt nicht im Speicher.
        let mut is_known = true;
        let map = get(&self.cmaps, &format!("font/cmap/{name}"), |path| match name {
            "Identity-H" | "Identity-V" => Ok(CMap::identity(name)),
            _ => match (self.read)(path) {
                Ok(data) => CMap::read(&data, None, &|name| self.cmap(name)),
                Err(e) => {
                    is_known = e.kind() != io::ErrorKind::NotFound;
                    Err(LoadError(format!("{path}: {e}")))
                }
            },
        });
        if is_known { map.map(Some) } else { Ok(None) }
    }

    fn text(&self, path: &str) -> Load<String> {
        let data = (self.read)(path).map_err(|e| LoadError(format!("{path}: {e}")))?;
        Ok(String::from_utf8_lossy(&data).into_owned())
    }
}
