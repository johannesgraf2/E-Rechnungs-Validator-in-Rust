//! Liest PDF-Dateien (ISO 32000-1).
//!
//! Alle Objekte werden sofort gelesen, denn PDF/A macht Vorgaben zu jedem einzelnen. Datenströme
//! werden erst entpackt, wenn sie jemand braucht. Beschädigte Dateien werden nicht repariert: Was andere Programme
//! vielleicht anders lesen, führt zu keinem Urteil. Dasselbe gilt für Dateien, die zu viel Zeit oder Speicher
//! kosten.

mod budget;
mod crypt;
mod filter;
pub mod lexer;
mod object;

pub use filter::Filter;
pub use object::{Dict, EMPTY, Hex, Key, NULL, Object, Stream, Text};

use crate::{Load, LoadError, bad};
use budget::Budget;
use crypt::Decryption;
use filter::{Predictor, decode};
use lexer::{Lexer, Token, is_eol, is_regular, is_space};
use memchr::memmem::{find, rfind};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ptr::from_ref;
use std::sync::OnceLock;

/// So viel Arbeit darf eine Datei machen, siehe [`File::spend`].
const MAX_STEPS: usize = 300_000_000;

/// So viel Speicher darf sie belegen, siehe [`File::store`].
const MAX_MEMORY: usize = 512 << 20;

/// Speicher für einen Wert (Zahl, Name, Verweis usw.) mit allem, was dazugehört.
const VALUE_SIZE: usize = 100;

/// Größere Objektnummern vergibt kein Programm.
const MAX_NUMBER: usize = 8_400_000;

/// So viele Objekte und so viele Abschnitte mit Querverweisen hat keine Rechnung.
const MAX_OBJECTS: usize = 1_000_000;
const MAX_SECTIONS: usize = 1_000;

/// Über so viele andere führt kein Verweis.
const MAX_REFERENCES: usize = 32;

/// Tiefer sind Seiten und Formularfelder nicht verschachtelt.
const MAX_ANCESTORS: usize = 500;

/// So viele Knoten hat kein Seitenbaum.
const MAX_PAGES: usize = 100_000;

/// Eine Datei beginnt mit `%PDF-`. Ältere Programme erlauben davor bis zu 1024 fremde Bytes.
const MAX_HEADER_OFFSET: usize = 1024;

/// Nur in den letzten Bytes der Datei sucht veraPDF nach `startxref`.
const TAIL: usize = 1023;

/// Warum sich ein PDF nicht öffnen lässt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfError {
    pub message: String,
    /// Es fehlt etwas, ohne das es kein PDF ist, oder es ist mit einem Kennwort geschützt. Sonst kann es in
    /// Ordnung sein, nur der Prüfkern liest es nicht.
    pub broken: bool,
}

pub struct File<'a> {
    pub data: &'a [u8],
    pub header: Header,
    /// Stehen `xref` und die folgende Zeile richtig getrennt da?
    pub xref_well_spaced: bool,
    /// Bytes hinter dem letzten `%%EOF`; -1, wenn es fehlt.
    pub trailing: i64,
    /// Der neueste Dateianhang (`trailer`).
    pub trailer: Dict,
    objects: BTreeMap<u32, Indirect>,
    decryption: Option<Decryption>,
    doubt: OnceLock<LoadError>,
    steps: Budget,
    memory: Budget,
}

/// Erste Zeile der Datei und die ersten Bytes des Kommentars darunter.
#[derive(Debug, PartialEq)]
pub struct Header {
    pub offset: usize,
    pub line: Vec<u8>,
    pub comment: [u8; 4],
}

/// Objekt mit Nummer.
pub struct Indirect {
    pub key: Key,
    pub object: Object,
    /// Stehen Nummern, `obj` und `endobj` so da, wie PDF/A es verlangt?
    pub well_spaced: bool,
}

/// Wo ein Objekt steht.
#[derive(Clone, Copy, Debug)]
enum Place {
    Free,
    /// Stelle in der Datei und Generation.
    At(usize, u32),
    /// Nummer des Objektstroms, in dem es steckt.
    In(u32),
}

/// Stand beim Zählen der Seiten.
struct Pages {
    /// Knoten auf dem Weg zum aktuellen.
    path: Vec<Key>,
    /// So viele Knoten sind schon vorgekommen.
    nodes: usize,
    /// Stimmt die Zahl der Seiten an jedem Knoten?
    consistent: bool,
}

/// Ein Abschnitt der Querverweise.
struct Section {
    places: Vec<(u32, Place)>,
    trailer: Dict,
    well_spaced: bool,
}

impl<'a> File<'a> {
    pub fn open(data: &'a [u8]) -> Result<File<'a>, PdfError> {
        let header = Header::read(data)?;
        let mut file = File {
            data,
            header,
            xref_well_spaced: true,
            trailing: trailing(data),
            trailer: Dict::default(),
            objects: BTreeMap::new(),
            decryption: None,
            doubt: OnceLock::new(),
            steps: Budget::new(MAX_STEPS),
            memory: Budget::new(MAX_MEMORY),
        };
        let read = file.read();
        // Vielleicht liest ein anderes Programm etwas anderes, auch wenn hier etwas fehlt.
        file.certain()?;
        read.map(|()| file)
    }

    fn read(&mut self) -> Result<(), PdfError> {
        let places = self.places()?;
        for (&number, &place) in &places {
            if let Place::At(offset, generation) = place {
                let indirect = self.indirect(offset, Key { number, generation })?;
                self.objects.insert(number, indirect);
            }
        }
        self.finish_streams(|_| true)?;
        self.unlock()?;
        self.unpack(&places)?;
        // Manche Längen stehen selbst in einem Objektstrom.
        self.finish_streams(|length| length.is_some_and(|key| matches!(places.get(&key.number), Some(Place::In(_)))))?;
        self.check_pages()
    }

    /// Stellt fest, dass es zu der Datei kein Urteil geben kann: Andere Programme lesen daraus vielleicht etwas
    /// anderes, oder sie macht zu viel Arbeit. Dann zählen auch Verstöße nicht, die schon gefunden sind.
    pub(crate) fn suspect(&self, message: impl Into<String>) -> LoadError {
        self.doubt.get_or_init(|| LoadError(message.into())).clone()
    }

    /// Ein Fehler, sobald feststeht, dass es kein Urteil geben kann, siehe [`File::suspect`]. Weiter zu prüfen hat
    /// dann keinen Sinn, und was die Prüfung noch findet, kann falsch sein.
    pub(crate) fn certain(&self) -> Load<()> {
        self.doubt.get().map_or(Ok(()), |doubt| Err(doubt.clone()))
    }

    /// Zählt Arbeit, die von der Datei abhängt. Einem Verweis zu folgen ist ein Schritt.
    pub(crate) fn spend(&self, steps: usize) -> Load<()> {
        self.certain()?;
        if self.steps.take(steps) { Ok(()) } else { Err(self.suspect("Die Prüfung des PDFs ist zu aufwendig.")) }
    }

    /// Zählt Speicher in Bytes, der bis zum Ende der Prüfung belegt sein kann.
    pub(crate) fn store(&self, bytes: usize) -> Load<()> {
        if self.memory.take(bytes) {
            Ok(())
        } else {
            Err(self.suspect("Die Prüfung des PDFs braucht zu viel Speicher."))
        }
    }

    /// Alle Objekte nach ihrer Nummer.
    pub fn objects(&self) -> impl DoubleEndedIterator<Item = &Indirect> {
        self.objects.values()
    }

    pub fn is_encrypted(&self) -> bool {
        self.trailer.has("Encrypt")
    }

    /// Folgt Verweisen bis zum Objekt. Ein Verweis ins Leere steht für `null`.
    pub fn resolve<'o>(&'o self, object: &'o Object) -> &'o Object {
        let mut object = object;
        for _ in 0..=MAX_REFERENCES {
            if self.spend(1).is_err() {
                return &NULL;
            }
            let Object::Ref(key) = object else { return object };
            let Some(indirect) = self.objects.get(&key.number) else { return &NULL };
            if indirect.key != *key {
                self.suspect(format!("Ein Verweis im PDF nennt das Objekt {key}, gelesen ist {}.", indirect.key));
                return &NULL;
            }
            object = &indirect.object;
        }
        self.suspect("Ein Verweis im PDF führt über zu viele andere.");
        &NULL
    }

    /// Wert in einem Wörterbuch, Verweise aufgelöst.
    pub fn get<'o>(&'o self, dict: &'o Dict, key: &str) -> &'o Object {
        self.resolve(dict.raw(key))
    }

    pub fn dict<'o>(&'o self, dict: &'o Dict, key: &str) -> Option<&'o Dict> {
        self.get(dict, key).dict()
    }

    pub fn array<'o>(&'o self, dict: &'o Dict, key: &str) -> Option<&'o [Object]> {
        self.get(dict, key).array()
    }

    /// Wert eines Eintrags, notfalls von einem übergeordneten Formularfeld (`/Parent`).
    pub fn inherited<'o>(&'o self, dict: &'o Dict, key: &str) -> &'o Object {
        let mut dict = dict;
        for _ in 0..MAX_ANCESTORS {
            let value = self.get(dict, key);
            if !value.is_null() {
                return value;
            }
            let Some(parent) = self.dict(dict, "Parent") else { return &NULL };
            dict = parent;
        }
        self.suspect("Formularfelder im PDF sind zu tief verschachtelt.");
        &NULL
    }

    /// Ganze Zahl im Aufbau der Datei. Einen Text an ihrer Stelle zählt veraPDF mit seiner Länge, andere Programme
    /// übergehen ihn: Dann gibt es kein Urteil.
    fn whole(&self, object: &Object) -> Option<i64> {
        if object.string().is_some() {
            self.suspect("Im Aufbau des PDFs steht ein Text statt einer Zahl.");
        }
        object.integer()
    }

    /// Werte eines Namensbaums. Kommt ein Name in einem Knoten mehrfach vor, zählt der letzte.
    pub fn name_tree<'o>(&'o self, root: &'o Object) -> Vec<&'o Object> {
        let name = |object: &Object| {
            let object = self.resolve(object);
            let name = object.string().or(object.name())?;
            self.store(VALUE_SIZE + name.len()).ok()?;
            Some(text(name))
        };
        let node = |entries: &'o [[Object; 2]]| -> BTreeMap<String, &'o Object> {
            entries.iter().filter_map(|[key, value]| Some((name(key)?, value))).collect()
        };
        self.tree(root, "Names").into_iter().flat_map(|entries| node(entries).into_values()).collect()
    }

    /// Zahlen und Werte eines Zahlenbaums.
    pub fn number_tree<'o>(&'o self, root: &'o Object) -> HashMap<i64, &'o Object> {
        let entries = self.tree(root, "Nums").into_iter().flatten();
        entries.filter_map(|[number, value]| Some((self.resolve(number).integer()?, value))).collect()
    }

    /// Einträge aller Knoten eines Namens- oder Zahlenbaums, jeweils Schlüssel und Wert; sie stehen unter `key`.
    fn tree<'o>(&'o self, root: &'o Object, key: &str) -> Vec<&'o [[Object; 2]]> {
        let mut nodes = Vec::new();
        let mut open = vec![std::slice::from_ref(root).iter()];
        let mut seen = HashSet::new();
        while let Some(kids) = open.last_mut() {
            let Some(object) = kids.next() else {
                open.pop();
                continue;
            };
            let Some(node) = self.resolve(object).dict() else { continue };
            // Auch ein Knoten ohne Nummer kann über eine Liste mit Nummer wieder zu sich selbst führen.
            if seen.insert(from_ref(node)) {
                nodes.push(self.array(node, key).unwrap_or_default().as_chunks().0);
                open.push(self.array(node, "Kids").unwrap_or_default().iter());
            }
        }
        nodes
    }

    /// Elemente einer Liste; ein einzelner Wert steht für eine Liste mit einem Element.
    pub fn list<'o>(&'o self, object: &'o Object) -> Vec<&'o Object> {
        match self.resolve(object) {
            Object::Array(items) => items.iter().map(|o| self.resolve(o)).collect(),
            Object::Null => Vec::new(),
            single => vec![single],
        }
    }

    /// Wurzel des Dokuments (`/Root`); leer, wenn sie fehlt.
    pub fn catalog(&self) -> &Dict {
        self.dict(&self.trailer, "Root").unwrap_or(&EMPTY)
    }

    /// Filter eines Datenstroms in der Reihenfolge des Entpackens.
    pub fn filters(&self, dict: &Dict) -> Vec<Filter> {
        let either = |long: &str, short: &str| match self.get(dict, long) {
            Object::Null => self.list(self.get(dict, short)),
            found => self.list(found),
        };
        let parameters = either("DecodeParms", "DP");
        let names = either("Filter", "F").into_iter().filter_map(Object::name);
        let filter = |(i, name)| {
            let parameters = parameters.get(i).and_then(|o: &&Object| o.dict());
            let int = |key: &str, default: i64| {
                parameters
                    .and_then(|p| self.whole(self.get(p, key)))
                    .filter(|n| (0..1 << 24).contains(n))
                    .unwrap_or(default)
            };
            Filter {
                name: latin1(name),
                predictor: Predictor {
                    kind: int("Predictor", 1),
                    colors: int("Colors", 1) as usize,
                    bits: int("BitsPerComponent", 8) as usize,
                    columns: int("Columns", 1) as usize,
                },
                early_change: int("EarlyChange", 1) != 0,
            }
        };
        names.enumerate().map(filter).collect()
    }

    /// Entpackte Daten eines Datenstroms. Geht das nicht, gibt es zu der Datei kein Urteil.
    pub fn content(&self, stream: &Stream) -> Load<Cow<'a, [u8]>> {
        let filters = self.filters(&stream.dict);
        self.unpacked(self.packed(stream, &filters)?, &filters)
    }

    /// Wie [`File::content`], aber für XML: Gelesen braucht es ein Vielfaches an Speicher und darf deshalb nur
    /// `limit` Bytes groß sein.
    pub fn xml(&self, stream: &Stream, limit: usize) -> Load<Cow<'a, [u8]>> {
        let data = self.content(stream)?;
        if data.len() > limit {
            return Err(self.suspect("XML-Daten im PDF sind zu groß."));
        }
        self.spend(data.len())?;
        Ok(data)
    }

    /// Wie [`File::content`], aber die Daten bleiben im Speicher.
    pub fn kept<'o>(&'o self, stream: &'o Stream) -> Load<&'o [u8]> {
        if let Some(data) = stream.kept.get() {
            return Ok(data);
        }
        Ok(match self.content(stream)? {
            Cow::Borrowed(data) => data,
            Cow::Owned(data) => stream.kept.get_or_init(|| data),
        })
    }

    /// Daten eines Datenstroms, wie sie gepackt sind, aber ohne Verschlüsselung.
    pub fn packed(&self, stream: &Stream, filters: &[Filter]) -> Load<Cow<'a, [u8]>> {
        let raw = &self.data[stream.data.clone()];
        let Some(decryption) = &self.decryption else { return Ok(Cow::Borrowed(raw)) };
        // Querverweise sind nie verschlüsselt, Metadaten auf Wunsch nicht. Der Filter `Crypt` steht
        // in der Praxis immer für „nicht verschlüsselt“ (Identity).
        let kind = stream.dict.raw("Type");
        let open = kind.is("XRef")
            || kind.is("Metadata") && !decryption.metadata
            || filters.first().is_some_and(|f| f.name == "Crypt");
        if open {
            return Ok(Cow::Borrowed(raw));
        }
        self.store(raw.len())?;
        Ok(Cow::Owned(decryption.stream(stream.key, raw)))
    }

    fn unpacked(&self, data: Cow<'a, [u8]>, filters: &[Filter]) -> Load<Cow<'a, [u8]>> {
        self.spend(data.len() / 16)?;
        decode(data, filters, &self.memory).map_err(|error| self.suspect(error.0))
    }

    /// Der Seitenbaum muss ein Baum sein, dessen Blätter Seiten sind. Stimmt nur die Zahl der Seiten nicht, zeigen
    /// Programme verschieden viele an.
    fn check_pages(&self) -> Result<(), PdfError> {
        let catalog = match self.get(&self.trailer, "Root") {
            Object::Dict(catalog) => catalog,
            _ => return Err(PdfError::broken("Im PDF fehlt das Stammverzeichnis (/Root).")),
        };
        let root = self.dict(catalog, "Pages").ok_or_else(|| PdfError::broken("Im PDF fehlt der Seitenbaum."))?;
        let path = Vec::from_iter(catalog.raw("Pages").key());
        let mut pages = Pages { path, nodes: 0, consistent: true };
        let count = self.count_pages(root, &mut pages, 0)?;
        match self.get(root, "Count") {
            Object::Null | Object::Name(_) => Err(PdfError::broken("Das PDF nennt keine Seiten.")),
            given if self.whole(given) == Some(0) => Err(PdfError::broken("Das PDF nennt keine Seiten.")),
            given if given.integer().is_some_and(|given| given > count) => {
                Err(PdfError::broken("Dem PDF fehlen Seiten."))
            }
            _ if !pages.consistent => Err(self.suspect("Im PDF ist die Zahl der Seiten falsch angegeben.").into()),
            _ => Ok(()),
        }
    }

    /// Zählt die Seiten unter einem Knoten.
    fn count_pages(&self, node: &Dict, pages: &mut Pages, depth: usize) -> Result<i64, PdfError> {
        let mut count = 0;
        for kid in self.array(node, "Kids").unwrap_or_default() {
            pages.nodes += 1;
            if pages.nodes > MAX_PAGES || depth == MAX_ANCESTORS {
                return Err(LoadError("Das PDF hat zu viele Seiten.".into()).into());
            }
            let dict = self.resolve(kid).dict().unwrap_or(&EMPTY);
            let kind = self.get(dict, "Type");
            let key = kid.key();
            if kind.is("Page") {
                count += 1;
            } else if kind.is("Pages") && !key.is_some_and(|key| pages.path.contains(&key)) {
                pages.path.extend(key);
                count += self.count_pages(dict, pages, depth + 1)?;
                key.and_then(|_| pages.path.pop());
            } else {
                return Err(PdfError::broken("Der Seitenbaum im PDF ist beschädigt."));
            }
        }
        pages.consistent &= self.whole(self.get(node, "Count")) == Some(count);
        Ok(count)
    }

    /// Liest alle Abschnitte der Querverweise, den neuesten zuerst.
    fn places(&mut self) -> Result<BTreeMap<u32, Place>, PdfError> {
        let tail = self.data.len().saturating_sub(TAIL);
        let start = rfind(&self.data[tail..], b"startxref");
        let start = start.ok_or_else(|| PdfError::broken("Am Ende des PDFs fehlt \"startxref\"."))?;
        let mut lexer = Lexer::new(self.data, tail + start + 9);
        let mut places = BTreeMap::new();
        let first = offset(&lexer.object()?)?;
        // Je Abschnitt, von wo der Weg zu ihm führt.
        let mut origins = HashMap::new();
        let mut open = vec![(first, usize::MAX)];
        let mut trailer = None;
        while let Some((at, origin)) = open.pop() {
            if origins.contains_key(&at) {
                if std::iter::successors(Some(origin), |at| origins.get(at).copied()).any(|passed| passed == at) {
                    return Err(PdfError::broken("Die Querverweise im PDF führen im Kreis."));
                }
                continue;
            }
            origins.insert(at, origin);
            if origins.len() > MAX_SECTIONS {
                return Err(LoadError("Das PDF hat zu viele Abschnitte mit Querverweisen.".into()).into());
            }
            let section = self.section(at)?;
            self.xref_well_spaced &= section.well_spaced;
            for (number, place) in section.places {
                places.entry(number).or_insert(place);
            }
            if places.len() > MAX_OBJECTS {
                return Err(LoadError("Das PDF hat zu viele Objekte.".into()).into());
            }
            // Zuerst gilt der ergänzende Strom, dann der vorige Abschnitt.
            for key in ["Prev", "XRefStm"] {
                match section.trailer.raw(key) {
                    Object::Null => {}
                    previous => open.push((offset(previous)?, at)),
                }
            }
            // Manche Programme nehmen, was im neuesten Anhang fehlt, aus einem älteren.
            let newest = trailer.get_or_insert_with(|| section.trailer.clone());
            for key in ["Root", "Encrypt"] {
                if section.trailer.has(key) && !newest.has(key) {
                    self.suspect(format!("Im neuesten Dateianhang des PDFs fehlt /{key}."));
                }
            }
        }
        self.trailer = trailer.unwrap_or_default();
        Ok(places)
    }

    fn section(&self, at: usize) -> Result<Section, PdfError> {
        // Fremde Bytes am Anfang verschieben manchmal alle Stellen, und manche liegen um ein Zeichen daneben.
        let shifted = at + self.header.offset;
        for start in [at, at.saturating_sub(1), shifted] {
            let mut lexer = Lexer::new(self.data, start);
            lexer.skip_space();
            if lexer.eat(b"xref") {
                return Ok(self.table(lexer)?);
            }
        }
        if self.numbered(at).or_else(|| self.numbered(shifted)).is_none() {
            return Err(PdfError::broken("Im PDF stehen die Querverweise nicht dort, wo sie stehen sollen."));
        }
        Ok(self.xref_stream(at)?)
    }

    /// Querverweise als Tabelle.
    fn table(&self, mut lexer: Lexer) -> Load<Section> {
        let gap = lexer.rest();
        let gap = gap.strip_prefix(b"\r\n").or(gap.strip_prefix(b"\n")).or(gap.strip_prefix(b"\r"));
        let well_spaced = gap.is_some_and(|rest| rest.first().is_some_and(u8::is_ascii_digit));
        let damaged = || bad("Die Querverweise im PDF sind beschädigt.");
        let mut places = Vec::new();
        loop {
            let first = match lexer.token()? {
                Token::Object(first) => offset(&first)?,
                Token::Word(b"trailer") => break,
                _ => return damaged(),
            };
            let count = offset(&lexer.object()?)?;
            if count > MAX_NUMBER || first > MAX_NUMBER {
                return damaged();
            }
            for number in first..first + count {
                let (at, generation) = (offset(&lexer.object()?)?, offset(&lexer.object()?)?);
                let place = match lexer.token()? {
                    // An Stelle 0 steht der Kopf der Datei; gemeint ist eine freie Nummer.
                    Token::Word(b"n") if at > 0 => Place::At(at, generation as u32),
                    Token::Word(b"n" | b"f") => Place::Free,
                    _ => return damaged(),
                };
                places.push((number as u32, place));
            }
        }
        match lexer.object()? {
            Object::Dict(trailer) => Ok(Section { places, trailer, well_spaced }),
            _ => damaged(),
        }
    }

    /// Querverweise als Datenstrom.
    fn xref_stream(&self, at: usize) -> Load<Section> {
        let damaged = || bad("Die Querverweise im PDF sind beschädigt.");
        let mut indirect = self.indirect(at, Key { number: u32::MAX, generation: 0 })?;
        let Object::Stream(stream) = &mut indirect.object else { return damaged() };
        self.finish(stream)?;
        let filters = self.filters(&stream.dict);
        let data = self.unpacked(self.data[stream.data.clone()].into(), &filters)?;
        let ints = |key| -> Option<Vec<usize>> {
            stream.dict.raw(key).array()?.iter().map(|o| usize::try_from(self.whole(o)?).ok()).collect()
        };
        let Some(widths) = ints("W").filter(|w| w.len() == 3 && w.iter().all(|&n| n <= 8)) else { return damaged() };
        let &Object::Integer(size) = stream.dict.raw("Size") else { return damaged() };
        let index = ints("Index").unwrap_or_else(|| vec![0, usize::try_from(size).unwrap_or(0)]);
        let mut rows = data.chunks_exact(widths.iter().sum::<usize>().max(1));
        if rows.len() > MAX_OBJECTS {
            return bad("Das PDF hat zu viele Objekte.");
        }
        let mut places = Vec::new();
        for &[first, count] in index.as_chunks::<2>().0 {
            for (number, row) in (first..).zip(rows.by_ref().take(count)) {
                let mut row = row;
                let mut field = |width: usize| {
                    let (value, rest) = row.split_at(width);
                    row = rest;
                    value.iter().fold(0u64, |n, &b| n << 8 | u64::from(b))
                };
                let kind = if widths[0] == 0 { 1 } else { field(widths[0]) };
                let (second, third) = (field(widths[1]), field(widths[2]));
                let place = match kind {
                    0 => Place::Free,
                    1 => Place::At(second as usize, third as u32),
                    2 => Place::In(second as u32),
                    _ => continue,
                };
                let Ok(number) = u32::try_from(number) else { return damaged() };
                places.push((number, place));
            }
        }
        Ok(Section { places, trailer: stream.dict.clone(), well_spaced: true })
    }

    /// Objekt an einer Stelle der Datei. Bei Datenströmen fehlt noch, wo die Daten enden.
    fn indirect(&self, at: usize, key: Key) -> Load<Indirect> {
        let found = self.numbered(at).or_else(|| self.numbered(at + self.header.offset));
        let Some((number, mut lexer, mut well_spaced)) = found else {
            return bad(format!("Im PDF steht das Objekt {} nicht dort, wo es stehen soll.", key.number));
        };
        let start = lexer.pos;
        if key.number != u32::MAX && number != key {
            return bad(format!("Im PDF steht das Objekt {number} dort, wo {key} stehen soll."));
        }
        let mut is_empty = false;
        let mut object = match lexer.token()? {
            Token::Object(object) => lexer.or_reference(object)?,
            // Ein unbekanntes Wort zählt wie `null`, auch gleich das Ende: `5 0 obj endobj`
            Token::Word(word) => {
                is_empty = word == b"endobj";
                Object::Null
            }
            Token::End => return bad(format!("Das Objekt {number} im PDF ist beschädigt.")),
        };
        if let Object::Integer(_) = object
            && let Token::Object(Object::Integer(_)) = word_behind(&mut lexer)?
        {
            // veraPDF sucht hinter einer Zahl den Rest eines Verweises und prüft erst, was danach kommt.
            word_behind(&mut lexer)?;
        }
        let mut ahead = Lexer::new(self.data, lexer.pos);
        ahead.skip_space();
        if ahead.eat(b"stream") {
            let Object::Dict(dict) = object else {
                return bad(format!("Das Objekt {number} im PDF ist beschädigt."));
            };
            lexer.pos = ahead.pos;
            let begins_well = lexer.eat(b"\r\n") || lexer.eat(b"\n");
            if !begins_well {
                lexer.eat(b"\r");
            }
            let data = lexer.pos..lexer.pos;
            let (length, ends_well, kept) = (0, false, OnceLock::new());
            object = Object::Stream(Box::new(Stream { key: number, dict, data, length, begins_well, ends_well, kept }));
        } else {
            well_spaced &= self.ends_well(&mut lexer, is_empty)?;
        }
        self.count(&lexer, start)?;
        Ok(Indirect { key: number, object, well_spaced })
    }

    /// Zählt ein Objekt, das von `start` an gelesen ist. In einer Datei können sich Objekte überlappen.
    fn count(&self, lexer: &Lexer, start: usize) -> Load<()> {
        let length = lexer.pos - start;
        self.spend(length / 8)?;
        self.store(length + VALUE_SIZE * (1 + lexer.values))
    }

    /// Liest `5 0 obj`: Nummer, Rest und ob die Abstände stimmen.
    fn numbered(&self, at: usize) -> Option<(Key, Lexer<'a>, bool)> {
        let mut lexer = Lexer::new(self.data, at);
        lexer.skip_space();
        let start = lexer.pos;
        let mut well_spaced = start == 0 || self.data.get(start - 1).is_some_and(|&b| is_eol(b));
        let mut number = |lexer: &mut Lexer<'a>| {
            let number = str::from_utf8(lexer.take(|b| b.is_ascii_digit())).ok()?.parse().ok()?;
            well_spaced &= lexer.take(is_space).len() == 1;
            Some(number)
        };
        let key = Key { number: number(&mut lexer)?, generation: number(&mut lexer)? };
        if !lexer.eat(b"obj") {
            return None;
        }
        well_spaced &= lexer.peek().is_some_and(is_eol);
        Some((key, lexer, well_spaced))
    }

    /// Steht `endobj` allein auf einer Zeile? veraPDF nimmt dafür jedes Schlüsselwort, das hinter dem Objekt folgt,
    /// hinter einem leeren alles andere. Dass `endobj` ganz fehlt, ist für veraPDF kein Verstoß.
    fn ends_well(&self, lexer: &mut Lexer, is_empty: bool) -> Load<bool> {
        lexer.take(is_space);
        let before = lexer.pos.checked_sub(1).and_then(|at| self.data.get(at));
        let is_keyword = match word_behind(lexer)? {
            Token::Word(word) => word.iter().all(|&b| is_regular(b)),
            Token::Object(object) => matches!(object, Object::Bool(_) | Object::Null),
            Token::End => false,
        };
        let ends = !is_keyword && !is_empty || lexer.peek().is_none_or(is_eol);
        Ok(ends && before.is_some_and(|&b| is_eol(b)))
    }

    /// Ermittelt, wo die Daten der Ströme enden. `wanted` wählt sie danach aus, in welchem Objekt die
    /// Länge steht (`None`: im Strom selbst).
    fn finish_streams(&mut self, wanted: impl Fn(Option<Key>) -> bool) -> Load<()> {
        let mut objects = std::mem::take(&mut self.objects);
        let places = objects.values().filter_map(|i| i.object.stream()?.dict.raw("Length").key());
        let lengths: HashMap<u32, i64> =
            places.filter_map(|key| Some((key.number, self.whole(&objects.get(&key.number)?.object)?))).collect();
        for indirect in objects.values_mut() {
            let Object::Stream(stream) = &mut indirect.object else { continue };
            let place = stream.dict.raw("Length").key();
            if wanted(place) {
                let length = place.and_then(|key| lengths.get(&key.number));
                stream.length = length.map_or(usize::MAX, |&n| n as usize);
                let mut lexer = self.finish(stream)?;
                indirect.well_spaced &= self.ends_well(&mut lexer, false)?;
            }
        }
        self.objects = objects;
        Ok(())
    }

    /// Setzt Ende und Länge eines Datenstroms und liefert die Stelle hinter `endstream`.
    fn finish(&self, stream: &mut Stream) -> Load<Lexer<'a>> {
        const END: &[u8] = b"endstream";
        let start = stream.data.start;
        let given = self.whole(stream.dict.raw("Length")).map_or(stream.length, |n| n as usize);
        let mut found = None;
        if let Some(end) = start.checked_add(given).filter(|&end| end <= self.data.len()) {
            let mut lexer = Lexer::new(self.data, end);
            if lexer.eat_eol() && lexer.eat(END) {
                (stream.data, stream.length, stream.ends_well) = (start..end, given, true);
                return Ok(lexer);
            }
            self.spend(lexer.take(is_space).len() / 32)?;
            found = self.data[lexer.pos..].starts_with(END).then_some(lexer.pos - start);
        }
        // Die angegebene Länge stimmt nicht. Zeigt sie aber nur auf Zwischenraum vor einem `endstream`, zählt dieses.
        let Some(length) = found.or_else(|| find(&self.data[start..], END)) else {
            return bad(format!("Der Datenstrom {} im PDF hat kein Ende.", stream.key));
        };
        self.spend(length / 64)?;
        let end = start + length;
        stream.ends_well = length > 0 && is_eol(self.data[end - 1]);
        stream.length = length - usize::from(stream.ends_well);
        stream.data = start..start + stream.length;
        Ok(Lexer::new(self.data, end + END.len()))
    }

    fn unlock(&mut self) -> Result<(), PdfError> {
        let encrypt = self.trailer.raw("Encrypt");
        if encrypt.is_null() {
            return Ok(());
        }
        let dict = self.resolve(encrypt).dict();
        let dict = dict.ok_or_else(|| PdfError::broken("Die Verschlüsselung des PDFs ist unlesbar."))?;
        // Verweise im Wörterbuch auflösen, dann reicht ein Blick auf die Werte.
        let mut resolved = Dict::default();
        dict.iter().for_each(|(key, value)| resolved.insert(key.to_vec(), self.resolve(value).clone()));
        ["Length", "P", "R", "V"].iter().for_each(|key| _ = self.whole(resolved.raw(key)));
        let id = self.array(&self.trailer, "ID").and_then(|id| self.resolve(id.first()?).string());
        let decryption = Decryption::new(&resolved, id.unwrap_or_default()).map_err(|e| PdfError::broken(e.0))?;
        let skip = encrypt.key();
        for (&number, indirect) in &mut self.objects {
            if skip.is_none_or(|key| key.number != number) {
                decryption.strings(indirect.key, &mut indirect.object);
            }
        }
        self.decryption = Some(decryption);
        Ok(())
    }

    /// Liest die Objekte aus den Objektströmen.
    fn unpack(&mut self, places: &BTreeMap<u32, Place>) -> Load<()> {
        let mut containers: BTreeMap<u32, HashSet<u32>> = BTreeMap::new();
        for (&number, place) in places {
            if let Place::In(container) = place {
                containers.entry(*container).or_default().insert(number);
            }
        }
        for (container, wanted) in containers {
            self.objects.append(&mut self.packed_objects(container, &wanted)?);
        }
        Ok(())
    }

    fn packed_objects(&self, container: u32, wanted: &HashSet<u32>) -> Load<BTreeMap<u32, Indirect>> {
        let damaged = || bad(format!("Der Objektstrom {container} im PDF ist beschädigt."));
        let Some(Object::Stream(stream)) = self.objects.get(&container).map(|i| &i.object) else { return damaged() };
        let (&Object::Integer(count), &Object::Integer(first)) =
            (self.get(&stream.dict, "N"), self.get(&stream.dict, "First"))
        else {
            return damaged();
        };
        let first = usize::try_from(first).unwrap_or(0);
        let data = self.content(stream)?;
        let mut directory = Lexer::new(&data, 0);
        let mut found = BTreeMap::new();
        for _ in 0..count {
            let (number, at) = (offset(&directory.object()?)? as u32, offset(&directory.object()?)?);
            if wanted.contains(&number) {
                let mut lexer = Lexer::new(&data, first + at);
                let object = lexer.object()?;
                self.count(&lexer, first + at)?;
                let indirect = Indirect { key: Key { number, generation: 0 }, object, well_spaced: true };
                // Steht eine Nummer mehrfach da, nimmt jedes Programm ein anderes Objekt.
                if found.insert(number, indirect).is_some() {
                    return damaged();
                }
            }
        }
        if found.len() < wanted.len() { damaged() } else { Ok(found) }
    }
}

impl PdfError {
    fn broken(message: impl Into<String>) -> PdfError {
        PdfError { message: message.into(), broken: true }
    }
}

impl From<LoadError> for PdfError {
    fn from(error: LoadError) -> PdfError {
        PdfError { message: error.0, broken: false }
    }
}

impl From<PdfError> for LoadError {
    fn from(error: PdfError) -> LoadError {
        LoadError(error.message)
    }
}

impl std::fmt::Display for PdfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PdfError {}

impl Header {
    fn read(data: &[u8]) -> Result<Header, PdfError> {
        let Some(offset) = find(&data[..data.len().min(MAX_HEADER_OFFSET)], b"%PDF-") else {
            return Err(PdfError::broken("Die Datei ist kein PDF."));
        };
        let mut lexer = Lexer::new(data, offset);
        let line = lexer.take(|b| !is_eol(b)).to_vec();
        lexer.eat_eol();
        let mut comment = [0; 4];
        if lexer.eat(b"%") {
            comment.iter_mut().zip(lexer.rest()).for_each(|(to, from)| *to = *from);
        }
        Ok(Header { offset, line, comment })
    }
}

/// Bytes hinter dem letzten `%%EOF` und seinem Zeilenende.
fn trailing(data: &[u8]) -> i64 {
    let Some(end) = rfind(data, b"%%EOF") else { return -1 };
    let mut lexer = Lexer::new(data, end + 5);
    lexer.eat_eol();
    lexer.rest().len() as i64
}

/// Nächstes Wort hinter einem Objekt. Steht dort ein einzelnes `>`, lässt veraPDF das ganze Objekt weg.
fn word_behind<'a>(lexer: &mut Lexer<'a>) -> Load<Token<'a>> {
    match lexer.word()? {
        Token::Word(b">") => bad("Hinter einem Objekt im PDF steht ein einzelnes \">\"."),
        word => Ok(word),
    }
}

fn offset(object: &Object) -> Load<usize> {
    let offset = object.integer().filter(|_| object.string().is_none()).and_then(|n| usize::try_from(n).ok());
    let offset = offset.filter(|&n| n <= u32::MAX as usize);
    offset.map_or_else(|| bad("Die Querverweise im PDF sind beschädigt."), Ok)
}

/// Bytes als Text, jedes Byte ein Zeichen.
pub fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// Text eines PDFs (ISO 32000-1, 7.9.2.2): UTF-16 mit Kennung am Anfang, sonst PDFDocEncoding.
pub fn text(bytes: &[u8]) -> String {
    match bytes {
        [0xFE, 0xFF, rest @ ..] => {
            let units = rest.as_chunks::<2>().0.iter().map(|&pair| u16::from_be_bytes(pair));
            char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => latin1(bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_page() -> Vec<u8> {
        let mut data = b"%PDF-1.7\n".to_vec();
        let mut table = String::from("xref\n1 2\n");
        for object in ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Count 1/Kids[<</Type/Page>>]>>"] {
            table += &format!("{:010} 00000 n \n", data.len());
            data.extend(format!("{} 0 obj {object} endobj\n", table.matches(" n ").count()).bytes());
        }
        let start = data.len();
        data.extend(format!("{table}trailer <</Root 1 0 R>> startxref\n{start}\n%%EOF").bytes());
        data
    }

    /// Ab dann liefert die Datei nichts mehr, damit niemand aus einem halben Bild ein Urteil ableitet.
    #[test]
    fn mit_dem_vorrat_endet_die_pruefung() {
        let data = empty_page();
        for (steps, memory, message) in [
            (5, 1000, "Die Prüfung des PDFs ist zu aufwendig."),
            (1000, 5, "Die Prüfung des PDFs braucht zu viel Speicher."),
        ] {
            let mut file = File::open(&data).unwrap();
            (file.steps, file.memory) = (Budget::new(steps), Budget::new(memory));
            assert!(file.catalog().has("Pages") && file.store(3).is_ok() && file.certain().is_ok());
            assert!(file.spend(4).is_err() || file.store(4).is_err());
            for result in [file.certain(), file.spend(0), file.store(1000)] {
                assert_eq!(result.unwrap_err().to_string(), message);
            }
            assert!(!file.catalog().has("Pages"));
        }
    }
}
