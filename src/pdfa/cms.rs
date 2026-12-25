//! Liest aus einer elektronischen Unterschrift (CMS, RFC 5652), was PDF/A dazu verlangt.

/// Angaben zu einer Unterschrift. Lässt sie sich nicht lesen, bleibt alles leer.
#[derive(Debug, Default, PartialEq)]
pub struct Signature {
    pub signers: usize,
    pub has_certificate: bool,
}

const SEQUENCE: u8 = 0x30;
const SET: u8 = 0x31;
/// Feld mit der Nummer 0 in eckigen Klammern: erst der Inhalt selbst, darin die Zertifikate.
const FIELD_0: u8 = 0xA0;

pub fn read(data: &[u8]) -> Signature {
    signed_data(data).unwrap_or_default()
}

fn signed_data(data: &[u8]) -> Option<Signature> {
    let content_info = child(data, SEQUENCE)?;
    let signed = child(child(content_info, FIELD_0)?, SEQUENCE)?;
    let has_certificate = child(signed, FIELD_0).is_some_and(|certificates| elements(certificates).next().is_some());
    // Die Unterzeichner stehen am Ende, davor als erste Menge die Verfahren.
    let (tag, signers) = elements(signed).last()?;
    (tag == SET).then(|| Signature { signers: elements(signers).count(), has_certificate })
}

/// Inhalt des ersten Elements mit der Kennung `tag`.
fn child(data: &[u8], tag: u8) -> Option<&[u8]> {
    elements(data).find(|(found, _)| *found == tag).map(|(_, content)| content)
}

/// Alle Elemente hintereinander: Kennung und Inhalt. Hinter dem letzten darf Beliebiges stehen.
fn elements(mut data: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    std::iter::from_fn(move || {
        let (tag, content, rest) = element(data, 0)?;
        data = rest;
        Some((tag, content))
    })
}

fn element(data: &[u8], depth: usize) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, data) = data.split_first()?;
    let (&length, data) = data.split_first()?;
    // Längere Kennungen und tiefere Verschachtelung kommen in Unterschriften nicht vor.
    if tag == 0 || tag & 0x1F == 0x1F || depth > 32 {
        return None;
    }
    let (length, data) = match length {
        0..0x80 => (usize::from(length), data),
        // Ohne Länge: Der Inhalt reicht bis zu zwei Nullbytes.
        0x80 => {
            let mut rest = data;
            while !rest.starts_with(&[0, 0]) {
                rest = element(rest, depth + 1)?.2;
            }
            return Some((tag, &data[..data.len() - rest.len()], &rest[2..]));
        }
        _ => {
            let (bytes, data) = data.split_at_checked(usize::from(length & 0x7F))?;
            let length = bytes.iter().try_fold(0usize, |n, &b| n.checked_mul(256)?.checked_add(b.into()))?;
            (length, data)
        }
    };
    let (content, rest) = data.split_at_checked(length)?;
    Some((tag, content, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
        let content = parts.concat();
        [&[tag, 0x81, content.len() as u8], &*content].concat()
    }

    #[test]
    fn zaehlt_unterzeichner_und_zertifikate() {
        let signed = |certificates: &[u8], signers: &[u8]| {
            let version = [2, 1, 1];
            let parts = [&version, &*wrap(SET, &[]), &wrap(SEQUENCE, &[]), certificates, &wrap(SET, &[signers])];
            let data = wrap(FIELD_0, &[&wrap(SEQUENCE, &parts)]);
            [wrap(SEQUENCE, &[&[6, 1, 42], &data]), vec![0; 5]].concat()
        };
        let one = wrap(SEQUENCE, &[&[2, 1, 7]]);
        let read = |certificates: &[u8], signers: &[u8]| {
            let found = super::read(&signed(certificates, signers));
            (found.signers, found.has_certificate)
        };
        assert_eq!(read(&wrap(FIELD_0, &[&one]), &one), (1, true));
        assert_eq!(read(&wrap(FIELD_0, &[]), &[&*one, &*one].concat()), (2, false));
        assert_eq!(read(&[], &[]), (0, false));
        // Ohne Längenangabe
        assert_eq!(read(&[FIELD_0, 0x80, SEQUENCE, 0x80, 2, 1, 7, 0, 0, 0, 0], &one), (1, true));
    }

    #[test]
    fn unlesbares_zaehlt_nicht() {
        for data in [&b""[..], b"\x30", b"\x30\x05\x06", b"\x30\x84\xff\xff\xff\xff\x00", b"kein CMS"] {
            assert_eq!(read(data), Signature::default());
        }
    }
}
