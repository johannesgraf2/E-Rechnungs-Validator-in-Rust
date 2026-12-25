//! Zeichenkodierung einer XML-Datei erkennen und in UTF-8 umsetzen.

use super::{XmlError, is_space, position};
use memchr::memmem;
use std::borrow::Cow;

/// Bekannte Zeichenkodierungen.
enum Encoding {
    Utf8,
    /// `UTF8`. Unter diesem Namen ersetzt das JDK Ungültiges, statt es zu melden.
    LooseUtf8,
    Ascii,
    /// Ein Byte je Zeichen.
    Single(fn(u8) -> char),
    /// Zwei Bytes je Zeichen; `true` heißt, dass das höherwertige vorn steht.
    Utf16(Option<bool>),
    /// `ISO-10646-UCS-2`. Unter diesem Namen ergänzt Xerces ein fehlendes letztes Byte.
    LooseUtf16,
}

impl Encoding {
    fn named(name: &str) -> Option<Encoding> {
        Some(match name.to_ascii_uppercase().as_str() {
            "UTF-8" => Encoding::Utf8,
            "UTF8" => Encoding::LooseUtf8,
            "US-ASCII" | "ASCII" => Encoding::Ascii,
            "ISO-8859-1" | "ISO8859_1" | "ISO8859-1" | "LATIN1" => Encoding::Single(|b| b as char),
            "ISO-8859-15" | "ISO8859-15" => Encoding::Single(latin9),
            "WINDOWS-1252" | "CP1252" => Encoding::Single(cp1252),
            "UTF-16" => Encoding::Utf16(None),
            "UTF-16BE" => Encoding::Utf16(Some(true)),
            "UTF-16LE" => Encoding::Utf16(Some(false)),
            "ISO-10646-UCS-2" => Encoding::LooseUtf16,
            _ => return None,
        })
    }
}

/// Dekodiert eine Datei nach BOM und XML-Deklaration. Widersprechen sich die beiden, ist die Datei
/// wie bei Xerces fehlerhaft.
pub fn decode(bytes: &[u8]) -> Result<Cow<'_, str>, XmlError> {
    let (big_endian, rest) = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => (None, rest),
        [0xFE, 0xFF, rest @ ..] => (Some(true), rest),
        [0xFF, 0xFE, rest @ ..] => (Some(false), rest),
        [0, b'<', 0, b'?', ..] => (Some(true), bytes),
        [b'<', 0, b'?', 0, ..] => (Some(false), bytes),
        _ => (None, bytes),
    };
    let wide = big_endian.map(|big_endian| utf16(rest, big_endian));
    let plain = |wide: Option<(String, Option<usize>)>| match wide {
        None => utf8(rest),
        Some((text, None)) => Ok(text.into()),
        Some((text, Some(at))) => {
            let place = position(text.as_bytes(), at);
            Err(XmlError::malformed("Die Datei ist nicht gültig in UTF-16 kodiert.", place))
        }
    };
    let Some(name) = declared_encoding(wide.as_ref().map_or(rest, |(text, _)| text.as_bytes())) else {
        return plain(wide);
    };
    match (Encoding::named(&name), wide) {
        (Some(Encoding::Utf16(order)), wide @ Some(_)) if order.is_none() || order == big_endian => plain(wide),
        (Some(Encoding::Utf8), None) => utf8(rest),
        (Some(Encoding::LooseUtf8), wide @ None) | (Some(Encoding::LooseUtf16), wide @ Some(_)) => {
            plain(wide).map_err(|e| XmlError::unsupported(e.message))
        }
        (Some(Encoding::Ascii), None) => match rest.iter().position(|b| !b.is_ascii()) {
            None => utf8(rest),
            Some(i) => {
                let message = format!("Byte \"{}\" is not a member of the (7-bit) ASCII character set.", rest[i]);
                Err(XmlError::malformed(message, position(rest, i)))
            }
        },
        (Some(Encoding::Single(char)), None) => Ok(rest.iter().map(|&b| char(b)).collect::<String>().into()),
        (Some(_), _) => {
            let message =
                format!("Die Deklaration nennt die Zeichenkodierung \"{name}\", die Datei ist aber anders kodiert.");
            Err(XmlError::malformed(message, (1, 1)))
        }
        // Einen unsinnigen Namen meldet der Parser an seiner Stelle.
        (None, wide) if !is_encoding_name(&name) => plain(wide),
        (None, _) => Err(XmlError::unsupported(format!("Die Zeichenkodierung \"{name}\" ist nicht bekannt."))),
    }
}

/// Kodierung aus `<?xml … encoding="…"?>`. Ohne Leerraum hinter `<?xml` ist es eine andere Anweisung,
/// etwa `<?xml-stylesheet …?>`.
fn declared_encoding(bytes: &[u8]) -> Option<String> {
    let rest = bytes.strip_prefix(b"<?xml").filter(|rest| rest.first().copied().is_some_and(is_space))?;
    let declaration = std::str::from_utf8(&rest[..memmem::find(rest, b"?>")?]).ok()?;
    let rest = declaration[declaration.find("encoding")? + 8..].trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let rest = &rest[1..];
    Some(rest[..rest.find(quote)?].to_string())
}

pub(super) fn is_encoding_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn utf8(bytes: &[u8]) -> Result<Cow<'_, str>, XmlError> {
    std::str::from_utf8(bytes).map(Cow::Borrowed).map_err(|e| {
        let rest = &bytes[e.valid_up_to()..];
        let length = match rest[0] {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 1,
        };
        let (what, number) = match e.error_len() {
            None => ("Expected", rest.len() + 1),
            Some(good) => ("Invalid", (good + 1).min(length)),
        };
        let message = format!("{what} byte {number} of {length}-byte UTF-8 sequence.");
        XmlError::malformed(message, position(bytes, e.valid_up_to()))
    })
}

/// Der Text und die Stelle des ersten Fehlers darin. Ungültiges ist durch U+FFFD ersetzt.
fn utf16(bytes: &[u8], big_endian: bool) -> (String, Option<usize>) {
    let (pairs, rest) = bytes.as_chunks::<2>();
    let unit = if big_endian { u16::from_be_bytes } else { u16::from_le_bytes };
    let mut text = String::with_capacity(pairs.len());
    let mut wrong = None;
    for c in char::decode_utf16(pairs.iter().map(|&pair| unit(pair))) {
        if c.is_err() {
            wrong = wrong.or(Some(text.len()));
        }
        text.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    if !rest.is_empty() {
        // Dem letzten Zeichen fehlt ein Byte.
        wrong = wrong.or(Some(text.len()));
    }
    (text, wrong)
}

fn latin9(b: u8) -> char {
    match b {
        0xA4 => '€',
        0xA6 => 'Š',
        0xA8 => 'š',
        0xB4 => 'Ž',
        0xB8 => 'ž',
        0xBC => 'Œ',
        0xBD => 'œ',
        0xBE => 'Ÿ',
        _ => b as char,
    }
}

pub(crate) fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

#[cfg(test)]
mod tests {
    use super::super::Document;

    fn wide(text: &str, unit: fn(u16) -> [u8; 2]) -> Vec<u8> {
        text.encode_utf16().flat_map(unit).collect()
    }

    #[test]
    fn erkennt_die_kodierung() {
        let with = |encoding: &str, content: &[u8]| {
            let mut file = format!("<?xml version='1.0' encoding='{encoding}'?><r>").into_bytes();
            file.extend(content);
            file.extend(b"</r>");
            file
        };
        let (le, be) = (u16::to_le_bytes, u16::to_be_bytes);
        let utf16 = "<?xml version='1.0' encoding='utf-16'?><r>€</r>";
        for (file, want) in [
            ("<r>ä</r>".into(), "ä"),
            ("\u{feff}<r>ä</r>".into(), "ä"),
            ("<?xml-stylesheet encoding='ISO-8859-1'?><r>ä</r>".into(), "ä"),
            (with("ISO-8859-1", b"\xE4"), "ä"),
            (with(&format!("ISO-8859-1'{}standalone='yes", " ".repeat(1000)), b"\xE4"), "ä"),
            (with("iso-8859-15", b"\xA4"), "€"),
            (with("windows-1252", b"\x80"), "€"),
            (with("us-ascii", b"a"), "a"),
            (with("utf8", "ä".as_bytes()), "ä"),
            (wide(utf16, le), "€"),
            (wide(&format!("\u{feff}{utf16}"), le), "€"),
            (wide(&format!("\u{feff}{utf16}"), be), "€"),
            (wide("\u{feff}<r>ä</r>", be), "ä"),
            (wide(&format!("\u{feff}{}", utf16.replace("utf-16", "ISO-10646-UCS-2")), le), "€"),
        ] {
            assert_eq!(Document::parse(&file).unwrap().string_value(0), want, "{file:?}");
        }
    }

    #[test]
    fn falsche_kodierung() {
        let bom = |text: &str| wide(&format!("\u{feff}{text}"), u16::to_le_bytes);
        let cases: [(&[u8], &str); 20] = [
            (b"<r>\n\xE4", "2:1 Expected byte 2 of 3-byte UTF-8 sequence."),
            (b"<r>\xE4</r>", "1:4 Invalid byte 2 of 3-byte UTF-8 sequence."),
            (b"<r>\xE2\x82</r>", "1:4 Invalid byte 3 of 3-byte UTF-8 sequence."),
            (b"<r>\xF0\x9F\x98</r>", "1:4 Invalid byte 4 of 4-byte UTF-8 sequence."),
            (b"<r>\xC3</r>", "1:4 Invalid byte 2 of 2-byte UTF-8 sequence."),
            (b"<r>\xED\xA0\x80</r>", "1:4 Invalid byte 2 of 3-byte UTF-8 sequence."),
            (b"<r>\x80</r>", "1:4 Invalid byte 1 of 1-byte UTF-8 sequence."),
            (
                b"<?xml version='1.0' encoding='US-ASCII'?><r>\xE4</r>",
                "1:45 Byte \"228\" is not a member of the (7-bit) ASCII character set.",
            ),
            (b"<?xml version='1.0' encoding='1x'?><r/>", "1:34 Invalid encoding name \"1x\"."),
            (
                b"<?xml version='1.0' encoding='utf-16'?><r/>",
                "1:1 Die Deklaration nennt die Zeichenkodierung \"utf-16\", die Datei ist aber anders kodiert.",
            ),
            (b"<?xmlfoo encoding='ISO-8859-1'?><r>\xE4</r>", "1:36 Invalid byte 2 of 3-byte UTF-8 sequence."),
            (
                &bom("<?xml version='1.0' encoding='UTF-8'?><r/>"),
                "1:1 Die Deklaration nennt die Zeichenkodierung \"UTF-8\", die Datei ist aber anders kodiert.",
            ),
            (
                b"<?xml version='1.0' encoding='ISO-10646-UCS-2'?><r/>",
                "1:1 Die Deklaration nennt die Zeichenkodierung \"ISO-10646-UCS-2\", die Datei ist aber anders kodiert.",
            ),
            (&bom("<?xml version='1.0' encoding='1x'?><r/>"), "1:34 Invalid encoding name \"1x\"."),
            (&bom("<r/>")[..9], "1:4 Die Datei ist nicht gültig in UTF-16 kodiert."),
            (&bom("<r>ä\n</r>\n")[..21], "2:5 Die Datei ist nicht gültig in UTF-16 kodiert."),
            (b"\xFF\xFE\x3D\xD8", "1:1 Die Datei ist nicht gültig in UTF-16 kodiert."),
            (b"\xFE\xFF\0<\0r\0>\0\n\xDC\0\xD8\0", "2:1 Die Datei ist nicht gültig in UTF-16 kodiert."),
            // Ohne BOM und Deklaration erkennt auch Xerces kein UTF-16.
            (b"<\0r\0/\0>\0", "1:2 The markup in the document preceding the root element must be well-formed."),
            (b"", "1:1 Premature end of file."),
        ];
        for (file, want) in cases {
            let e = Document::parse(file).unwrap_err();
            assert_eq!(format!("{}:{} {}", e.line, e.column, e.message), want);
            assert!(e.malformed);
        }
        for (encoding, malformed) in [("EBCDIC", false), ("utf8", false), ("utf-8", true)] {
            let file = [b"<?xml version='1.0' encoding='", encoding.as_bytes(), b"'?><r>\xE4</r>"].concat();
            assert_eq!(Document::parse(&file).unwrap_err().malformed, malformed, "{encoding}");
        }
        // Bei Dateien in UTF-16 fehlt hier das letzte Byte.
        for (encoding, malformed) in [("UTF-16", true), ("ISO-10646-UCS-2", false), ("UnicodeLittle", false)] {
            let file = bom(&format!("<?xml version='1.0' encoding='{encoding}'?><r/>\n"));
            assert_eq!(Document::parse(&file[..file.len() - 1]).unwrap_err().malformed, malformed, "{encoding}");
        }
    }
}
