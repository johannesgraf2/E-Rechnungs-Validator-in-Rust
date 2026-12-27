//! Aufbau der Datei: Kopf, Querverweise, Anhang (Trailer) und jedes einzelne Objekt.

use super::{Kind, Label, Later, Load, Value, Walk, missing};
use crate::pdf::{Dict, File, Object, Stream, Text, latin1};
use std::borrow::Cow;

impl<'a> Walk<'a> {
    pub(super) fn root(&mut self) -> Load<()> {
        let file = self.file;
        let header = &file.header;
        let catalog = file.catalog();
        let mark_info = file.dict(catalog, "MarkInfo");
        let count = file.objects().count();
        let id = file.array(&file.trailer, "ID").map(|id| {
            let parts = id.iter().filter_map(|part| file.resolve(part).string());
            latin1(&parts.collect::<Vec<_>>().concat())
        });
        self.check(Kind::CosDocument, &|name| match name {
            "nrIndirects" => count.into(),
            "headerOffset" => header.offset.into(),
            "header" => latin1(&header.line).into(),
            "headerByte1" => i64::from(header.comment[0]).into(),
            "headerByte2" => i64::from(header.comment[1]).into(),
            "headerByte3" => i64::from(header.comment[2]).into(),
            "headerByte4" => i64::from(header.comment[3]).into(),
            "lastID" => id.clone().into(),
            "postEOFDataSize" => file.trailing.into(),
            "NeedsRendering" => match catalog.raw(name) {
                Object::Null => false.into(),
                value => file.resolve(value).bool().into(),
            },
            "Marked" => mark_info.and_then(|info| file.get(info, "Marked").bool()).into(),
            "MarkInfo" => mark_info.map(|_| "vorhanden").into(),
            "Requirements" => file.array(catalog, name).map(|_| "vorhanden").into(),
            other => missing(other),
        })?;

        let names = file.dict(catalog, "Names");
        let files = names.map(|names| file.name_tree(names.raw("EmbeddedFiles"))).unwrap_or_default();
        for (i, object) in files.into_iter().enumerate() {
            let Some(dict) = file.resolve(object).dict() else { continue };
            self.at("EmbeddedFiles", i, Label::None, |walk| walk.file_specification(dict))?;
        }
        self.at("xref", 0, Label::None, |walk| walk.check(Kind::CosXRef, &|_| file.xref_well_spaced.into()))?;
        self.at("trailer", 0, Label::None, |walk| {
            walk.check(Kind::CosTrailer, &|_| file.is_encrypted().into())?;
            walk.entries(&file.trailer)
        })?;
        for (i, indirect) in file.objects().enumerate() {
            self.at("indirectObjects", i, Label::Number(indirect.key), |walk| {
                walk.check(Kind::CosIndirect, &|_| indirect.well_spaced.into())?;
                walk.at("directObject", 0, Label::None, |walk| walk.object(&indirect.object))
            })?;
        }
        self.at("document", 0, Label::None, Self::document)
    }

    /// Prüft ein Objekt mit allem, was darin steht. Verweisen folgt sie nicht: Jedes Objekt mit
    /// Nummer kommt von selbst an die Reihe.
    pub(super) fn object(&mut self, object: &Object) -> Load<()> {
        match object {
            Object::Null | Object::Bool(_) | Object::Ref(_) => Ok(()),
            Object::Integer(value) => self.check(Kind::CosInteger, &|_| (*value).into()),
            Object::Real(value) => self.check(Kind::CosReal, &|_| (*value).into()),
            Object::Name(name) => self.check(Kind::CosName, &|_| Value::Text(name_text(name))),
            Object::String(text) => self.string(Kind::CosString, text),
            Object::Array(items) => self.elements(items),
            Object::Dict(dict) if self.file.get(dict, "Type").is("Filespec") => self.file_specification(dict),
            Object::Dict(dict) => self.entries(dict),
            Object::Stream(stream) => self.stream(stream),
        }
    }

    pub(super) fn elements(&mut self, items: &[Object]) -> Load<()> {
        for (i, item) in items.iter().enumerate().filter(|(_, item)| !matches!(item, Object::Ref(_))) {
            self.at("elements", i, Label::None, |walk| walk.object(item))?;
        }
        Ok(())
    }

    /// Schlüssel, Werte und Metadaten eines Wörterbuchs.
    pub(super) fn entries(&mut self, dict: &Dict) -> Load<()> {
        for (i, (key, _)) in dict.iter().enumerate() {
            self.at("keys", i, Label::None, |walk| walk.check(Kind::CosName, &|_| Value::Text(name_text(key))))?;
        }
        for (i, (_, value)) in dict.iter().enumerate().filter(|(_, (_, value))| !matches!(value, Object::Ref(_))) {
            self.at("values", i, Label::None, |walk| walk.object(value))?;
        }
        // Die Metadaten des Dokuments kommen später an die Reihe.
        if self.file.get(dict, "Type").is("Catalog") { Ok(()) } else { self.metadata(dict.raw("Metadata"), false) }
    }

    pub(super) fn string(&mut self, kind: Kind, text: &Text) -> Load<()> {
        self.check(kind, &|name| match name {
            "value" => latin1(&text.bytes).into(),
            "isHex" => text.hex.is_some().into(),
            "containsOnlyHex" => text.hex.is_none_or(|hex| hex.clean).into(),
            "hexCount" => text.hex.map_or(0, |hex| hex.digits).into(),
            "unicodeValue" => crate::pdf::text(&text.bytes).into(),
            other => missing(other),
        })
    }

    pub(super) fn stream(&mut self, stream: &Stream) -> Load<()> {
        let (file, dict) = (self.file, &stream.dict);
        self.check(Kind::CosStream, &|name| match name {
            "Length" => file.get(dict, "Length").integer().into(),
            "realLength" => stream.length.into(),
            "F" | "FFilter" | "FDecodeParms" => match file.get(dict, name) {
                Object::Null => Value::Null,
                // Was weder Name noch Liste ist, ist kein Filter.
                other if name == "FFilter" && other.name().is_none() && other.array().is_none() => Value::Null,
                _ => "vorhanden".into(),
            },
            "keysString" => dict.iter().map(|(key, _)| latin1(key)).collect::<Vec<_>>().join("&").into(),
            "streamKeywordCRLFCompliant" => stream.begins_well.into(),
            "endstreamKeywordEOLCompliant" => stream.ends_well.into(),
            other => missing(other),
        })?;
        for (i, (filter, parameters)) in filters(file, dict).into_iter().enumerate() {
            self.at("filters", i, Label::None, |walk| {
                walk.check(Kind::CosFilter, &|name| match name {
                    "internalRepresentation" => Value::Text(name_text(filter)),
                    "decodeParms" => match (filter, parameters) {
                        // Ohne weitere Angaben verändert `/Crypt` die Daten nicht.
                        (b"Crypt", None) => "Identity".into(),
                        (b"Crypt", Some(parameters)) => file.get(parameters, "Name").name().map(latin1).into(),
                        (_, None) => "Default".into(),
                        (_, Some(_)) => "Custom".into(),
                    },
                    other => missing(other),
                })
            })?;
        }
        self.entries(dict)
    }

    pub(super) fn file_specification(&mut self, dict: &Dict) -> Load<()> {
        let file = self.file;
        let string = |key: &str| file.get(dict, key).string().map(latin1);
        let embedded = file.get(dict, "EF");
        self.check(Kind::CosFileSpecification, &|name| match name {
            "containsEF" => dict.has("EF").into(),
            "F" | "UF" => string(name).into(),
            "AFRelationship" => file.get(dict, name).name().map(latin1).into(),
            // Steht erst am Ende fest.
            "isAssociatedFile" => Value::Null,
            other => missing(other),
        })?;
        self.later.push(Later::FileSpecification(self.checker.place()?, dict));
        // Nur unter diesen Namen steht eine Datei (ISO 32000-1, Tabelle 45).
        let entries = embedded.dict().into_iter().flat_map(Dict::iter);
        let entries = entries.filter(|(key, _)| matches!(*key, b"F" | b"UF" | b"DOS" | b"Mac" | b"Unix"));
        let streams = entries.filter_map(|(_, value)| Some((value, file.resolve(value).stream()?)));
        for (i, (value, stream)) in streams.enumerate() {
            self.once("EF", i, value, "EmbeddedFile", |walk| {
                walk.check(Kind::EmbeddedFile, &|_| file.get(&stream.dict, "Subtype").name().map(latin1).into())
            })?;
        }
        self.entries(dict)
    }
}

impl Walk<'_> {
    /// Ein Name, der nach der Norm in UTF-8 geschrieben sein muss.
    pub(super) fn unicode_name(&mut self, name: &[u8]) -> Load<()> {
        self.file.spend(name.len() / 4)?;
        self.check(Kind::CosUnicodeName, &|property| match property {
            "isValidUtf8" => str::from_utf8(name).is_ok().into(),
            "internalRepresentation" | "unicodeValue" => Value::Text(name_text(name)),
            other => missing(other),
        })
    }
}

/// Filter eines Datenstroms, die veraPDF prüft, und die Angaben dazu. Gibt es für mehrere Filter auch Angaben
/// (`/DecodeParms`), ist das nur der erste; passen die Angaben nicht zur Liste, ist es keiner.
fn filters<'o>(file: &'o File, dict: &'o Dict) -> Vec<(&'o [u8], Option<&'o Dict>)> {
    let names: Vec<_> = file.list(dict.raw("Filter")).into_iter().filter_map(Object::name).collect();
    let parameters = dict.raw("DecodeParms");
    match names.as_slice() {
        [name] => {
            let first = parameters.array().map_or(Some(parameters), <[Object]>::first);
            vec![(name, first.and_then(Object::plain_dict))]
        }
        [name, _, ..] if !parameters.is_null() => {
            let first = file.resolve(parameters).array().and_then(<[Object]>::first);
            first.map(|first| (*name, first.plain_dict())).into_iter().collect()
        }
        _ => names.into_iter().map(|name| (name, None)).collect(),
    }
}

/// Ein Name als Text. Namen sollen UTF-8 sein; sonst zählt jedes Byte als Zeichen.
pub(super) fn name_text(name: &[u8]) -> Cow<'_, str> {
    str::from_utf8(name).map_or_else(|_| latin1(name).into(), Cow::Borrowed)
}
