//! Objekte einer PDF-Datei. Sie merken sich, wie sie in der Datei stehen, soweit PDF/A dazu Vorgaben
//! macht.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

/// Ab so vielen Einträgen sucht ein Wörterbuch nicht mehr der Reihe nach.
const MANY: usize = 64;

/// Nummer eines Objekts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    pub number: u32,
    pub generation: u32,
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.number, self.generation)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Object {
    Null,
    Bool(bool),
    Integer(i64),
    Real(f64),
    /// Name ohne `/`, `#xx` aufgelöst.
    Name(Vec<u8>),
    String(Text),
    Array(Vec<Object>),
    Dict(Dict),
    Stream(Box<Stream>),
    Ref(Key),
}

/// Zeichenkette.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub bytes: Vec<u8>,
    /// Steht sie in Hexadezimalschreibweise da?
    pub hex: Option<Hex>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hex {
    /// Zahl der Zeichen ohne Leerraum.
    pub digits: usize,
    /// Kommen nur Hexadezimalziffern und Leerraum vor?
    pub clean: bool,
}

/// Wörterbuch in der Reihenfolge der Datei. Steht ein Schlüssel doppelt da, gilt der letzte Wert.
#[derive(Clone, Debug, Default)]
pub struct Dict {
    /// `null` steht für einen Eintrag, den es nicht mehr gibt.
    entries: Vec<(Vec<u8>, Object)>,
    /// Stelle je Schlüssel, sobald es viele sind.
    #[expect(clippy::box_collection, reason = "hält `Object` klein")]
    places: Option<Box<HashMap<Vec<u8>, usize>>>,
}

/// Datenstrom.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub key: Key,
    pub dict: Dict,
    /// Wo die gepackten Daten in der Datei stehen.
    pub data: Range<usize>,
    /// Zahl der Bytes zwischen den Zeilenenden nach `stream` und vor `endstream`.
    pub length: usize,
    /// Steht nach `stream` genau ein Zeilenende (CR LF oder LF)?
    pub begins_well: bool,
    /// Steht vor `endstream` ein Zeilenende?
    pub ends_well: bool,
    /// Entpackte Daten, wenn sie noch gebraucht werden.
    pub kept: OnceLock<Vec<u8>>,
}

pub static NULL: Object = Object::Null;
pub static EMPTY: Dict = Dict { entries: Vec::new(), places: None };

impl Object {
    pub fn is_null(&self) -> bool {
        matches!(self, Object::Null)
    }

    pub fn name(&self) -> Option<&[u8]> {
        if let Object::Name(name) = self { Some(name) } else { None }
    }

    /// Ist das der Name `name`?
    pub fn is(&self, name: &str) -> bool {
        self.name() == Some(name.as_bytes())
    }

    pub fn string(&self) -> Option<&[u8]> {
        if let Object::String(text) = self { Some(&text.bytes) } else { None }
    }

    pub fn array(&self) -> Option<&[Object]> {
        if let Object::Array(items) = self { Some(items) } else { None }
    }

    /// Wörterbuch, das nicht zu einem Datenstrom gehört.
    pub fn plain_dict(&self) -> Option<&Dict> {
        if let Object::Dict(dict) = self { Some(dict) } else { None }
    }

    /// Wörterbuch, auch das eines Datenstroms.
    pub fn dict(&self) -> Option<&Dict> {
        match self {
            Object::Dict(dict) => Some(dict),
            Object::Stream(stream) => Some(&stream.dict),
            _ => None,
        }
    }

    pub fn stream(&self) -> Option<&Stream> {
        if let Object::Stream(stream) = self { Some(stream) } else { None }
    }

    pub fn bool(&self) -> Option<bool> {
        if let Object::Bool(value) = self { Some(*value) } else { None }
    }

    /// Ganze Zahl; Nachkommastellen fallen weg. Ein Text zählt bei veraPDF mit seiner Länge.
    pub fn integer(&self) -> Option<i64> {
        match self {
            Object::Integer(value) => Some(*value),
            Object::Real(value) => Some(*value as i64),
            Object::String(text) => Some(text.bytes.len() as i64),
            _ => None,
        }
    }

    /// Wie [`Object::number`], aber ein Text ist keine Zahl.
    pub fn plain_number(&self) -> Option<f64> {
        self.number().filter(|_| self.string().is_none())
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Object::Real(value) => Some(*value),
            _ => self.integer().map(|value| value as f64),
        }
    }

    pub fn key(&self) -> Option<Key> {
        if let Object::Ref(key) = self { Some(*key) } else { None }
    }
}

impl Dict {
    pub fn get(&self, key: impl AsRef<[u8]>) -> Option<&Object> {
        self.place(key.as_ref()).map(|place| &self.entries[place].1).filter(|value| !value.is_null())
    }

    /// Der Wert, wie er dasteht: Ein Verweis bleibt ein Verweis.
    pub fn raw(&self, key: &str) -> &Object {
        self.get(key).unwrap_or(&NULL)
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    fn place(&self, key: &[u8]) -> Option<usize> {
        match &self.places {
            Some(places) => places.get(key).copied(),
            None => self.entries.iter().position(|(known, _)| known == key),
        }
    }

    /// Trägt einen Wert ein. `null` bedeutet, dass es den Eintrag nicht gibt (ISO 32000-1, 7.3.7).
    pub fn insert(&mut self, key: Vec<u8>, value: Object) {
        if let Some(place) = self.place(&key) {
            self.entries[place].1 = value;
        } else if !value.is_null() {
            if let Some(places) = &mut self.places {
                places.insert(key.clone(), self.entries.len());
            }
            self.entries.push((key, value));
            if self.entries.len() == MANY {
                let places = self.entries.iter().enumerate().map(|(place, (key, _))| (key.clone(), place));
                self.places = Some(Box::new(places.collect()));
            }
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&[u8], &Object)> {
        self.entries.iter().filter(|(_, value)| !value.is_null()).map(|(key, value)| (key.as_slice(), value))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&[u8], &mut Object)> {
        self.entries.iter_mut().filter(|(_, value)| !value.is_null()).map(|(key, value)| (key.as_slice(), value))
    }

    pub fn len(&self) -> usize {
        self.iter().count()
    }

    pub fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }
}

impl PartialEq for Dict {
    fn eq(&self, other: &Dict) -> bool {
        self.iter().eq(other.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Davon hängt ab, wie viel Speicher eine Datei höchstens belegt.
    #[test]
    fn werte_sind_klein() {
        assert!(size_of::<Object>() <= 40, "{}", size_of::<Object>());
    }

    #[test]
    fn woerterbuecher_finden_auch_unter_vielen_eintraegen_den_letzten_wert() {
        let key = |number: i64| number.to_string().into_bytes();
        for count in [3, 200] {
            let mut dict = Dict::default();
            for number in 0..count {
                dict.insert(key(number), Object::Integer(number));
            }
            dict.insert(key(1), Object::Null);
            dict.insert(key(2), Object::Integer(-2));
            dict.insert(b"neu".to_vec(), Object::Null);
            assert_eq!((dict.len() as i64, dict.has("1"), dict.has("neu")), (count - 1, false, false));
            assert_eq!(dict.raw("2"), &Object::Integer(-2));
            assert!(dict.iter().map(|(key, _)| key).eq((0..count).filter(|&n| n != 1).map(key)));
            dict.insert(key(1), Object::Integer(1));
            assert!(dict.has("1"));
        }
    }
}
