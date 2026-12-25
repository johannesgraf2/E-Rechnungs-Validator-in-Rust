//! Liest aus einer elektronischen Unterschrift (CMS, RFC 5652), was PDF/A dazu verlangt.
//!
//! Lässt sich eine Unterschrift oder ein Zertifikat darin nicht lesen, verstößt das PDF gegen PDF/A. Bei beschädigten
//! Daten hängt es aber vom Programm ab, was noch lesbar ist. Deshalb zählt hier nur, was Feld für Feld der Norm
//! entspricht und verbreitet ist, auch in den Zertifikaten (RFC 5280). Alles andere ist unklar.

use crate::xpath::value::Date;

/// Angaben zu einer Unterschrift.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Signature {
    pub signers: usize,
    pub has_certificate: bool,
}

// Arten von Feldern
const BOOLEAN: u8 = 0x01;
const INTEGER: u8 = 0x02;
const BIT_STRING: u8 = 0x03;
const OCTET_STRING: u8 = 0x04;
const NULL: u8 = 0x05;
const OID: u8 = 0x06;
const UTC_TIME: u8 = 0x17;
const GENERALIZED_TIME: u8 = 0x18;
const SEQUENCE: u8 = 0x30;
const SET: u8 = 0x31;
/// Felder, die in der Norm eine Nummer in eckigen Klammern tragen.
const FIELDS: [u8; 5] = [0xA0, 0xA1, 0xA2, 0xA3, 0xA4];

// Bezeichner (OID) oder ihr gemeinsamer Anfang
const SIGNED_DATA: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x07\x02";
const PKCS1: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x01";
const PKCS9: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x09";
const ADOBE_REVOCATION: &[u8] = b"\x2A\x86\x48\x86\xF7\x2F\x01\x01\x08";
const ECDSA: &[u8] = b"\x2A\x86\x48\xCE\x3D\x04";
const EC_KEY: &[u8] = b"\x2A\x86\x48\xCE\x3D\x02\x01";
const SHA1: &[u8] = b"\x2B\x0E\x03\x02\x1A";
const SHA2: &[u8] = b"\x60\x86\x48\x01\x65\x03\x04\x02";
const EXTENSION: &[u8] = b"\x55\x1D";

/// Elliptische Kurven (P-256, P-384, P-521) und die Länge einer Koordinate.
const CURVES: [(&[u8], usize); 3] =
    [(b"\x2A\x86\x48\xCE\x3D\x03\x01\x07", 32), (b"\x2B\x81\x04\x00\x22", 48), (b"\x2B\x81\x04\x00\x23", 66)];

/// So viele Erweiterungen hat kein Zertifikat und so viele Angaben keine Unterschrift.
const MAX_ENTRIES: usize = 50;

/// Tiefer sind Angaben nicht verschachtelt.
const MAX_DEPTH: usize = 20;

/// `None`, wenn unklar ist, was andere Programme daraus lesen.
pub fn read(data: &[u8]) -> Option<Signature> {
    if data.first() == Some(&SEQUENCE) {
        signed_data(data, true)
    } else {
        // Nichts oder lauter Nullen: der Platz für eine Unterschrift, die noch fehlt.
        Some(Signature::default())
    }
}

/// Felder, die hintereinanderstehen (DER, ITU-T X.690).
struct Fields<'a>(&'a [u8]);

fn check(is_clean: bool) -> Option<()> {
    is_clean.then_some(())
}

/// Liest den Inhalt eines Feldes; danach darf nichts übrig sein.
fn whole<'a, T>(content: &'a [u8], read: impl FnOnce(&mut Fields<'a>) -> Option<T>) -> Option<T> {
    let mut fields = Fields(content);
    let value = read(&mut fields)?;
    fields.0.is_empty().then_some(value)
}

/// Liest gleichartige Felder bis zum Ende und zählt sie.
fn each<'a>(content: &'a [u8], mut read: impl FnMut(&mut Fields<'a>) -> Option<()>) -> Option<usize> {
    let mut fields = Fields(content);
    let mut count = 0;
    while !fields.0.is_empty() {
        read(&mut fields)?;
        count += 1;
    }
    Some(count)
}

fn signed_data(data: &[u8], is_outermost: bool) -> Option<Signature> {
    let mut fields = Fields(data);
    let content = fields.next(SEQUENCE)?;
    // Nullen füllen den Platz, der für die Unterschrift vorgesehen war.
    check(fields.0.iter().all(|&byte| byte == 0))?;
    let content = whole(content, |fields| {
        check(fields.oid()? == SIGNED_DATA)?;
        whole(fields.next(FIELDS[0])?, |fields| fields.next(SEQUENCE))
    })?;
    whole(content, |fields| {
        check(matches!(fields.number()?, [1..=5]))?;
        each(fields.next(SET)?, Fields::digest)?;
        whole(fields.next(SEQUENCE)?, |content| {
            content.oid()?;
            content.optional(FIELDS[0])?.map_or(Some(()), |data| whole(data, |data| data.next(OCTET_STRING)).map(drop))
        })?;
        let certificates = fields.optional(FIELDS[0])?.map_or(Some(0), |list| each(list, certificate))?;
        let signers = each(fields.next(SET)?, |list| signer(list, is_outermost))?;
        Some(Signature { signers, has_certificate: certificates > 0 })
    })
}

fn certificate(list: &mut Fields) -> Option<()> {
    whole(list.next(SEQUENCE)?, |fields| {
        let method = whole(fields.next(SEQUENCE)?, |fields| {
            // Mit Erweiterungen ist es immer Version 3.
            check(whole(fields.next(FIELDS[0])?, Fields::number)? == [2])?;
            fields.integer()?;
            let method = fields.signature_method()?;
            fields.name()?;
            whole(fields.next(SEQUENCE)?, |validity| validity.time().and_then(|()| validity.time()))?;
            fields.name()?;
            fields.key()?;
            extensions(whole(fields.next(FIELDS[3])?, |list| list.next(SEQUENCE))?)?;
            Some(method)
        })?;
        check(fields.signature_method()? == method && !fields.bytes()?.is_empty())
    })
}

fn extensions(content: &[u8]) -> Option<()> {
    let mut known = Vec::new();
    each(content, |list| {
        whole(list.next(SEQUENCE)?, |fields| {
            let oid = fields.oid()?;
            check(!known.contains(&oid) && known.len() < MAX_ENTRIES)?;
            known.push(oid);
            let is_critical = fields.optional(BOOLEAN)?;
            let content = fields.next(OCTET_STRING)?;
            // Alle anderen darf ein Programm übergehen.
            is_critical.map_or(Some(()), |value| {
                check(value == [0xFF])?;
                whole(content, |fields| match oid.strip_prefix(EXTENSION)? {
                    // Verwendung des Schlüssels
                    [15] => check(matches!(fields.next(BIT_STRING)?, [0..=7, _] | [7, _, 0x80])),
                    // Aussteller anderer Zertifikate?
                    [19] => whole(fields.next(SEQUENCE)?, |fields| {
                        let is_issuer = fields.optional(BOOLEAN)?;
                        check(is_issuer.is_none_or(|value| value == [0xFF]))?;
                        check(fields.0.is_empty() || is_issuer.is_some() && fields.number()?.len() == 1)
                    }),
                    // Erweiterte Verwendung des Schlüssels
                    [37] => check(each(fields.next(SEQUENCE)?, |list| list.oid().map(drop))? > 0),
                    _ => None,
                })
            })
        })
    })
    .map(drop)
}

/// Angaben zu einem Unterzeichner. `is_outermost` gilt nicht für den Zeitstempel, der einer Unterschrift beiliegt.
fn signer(list: &mut Fields, is_outermost: bool) -> Option<()> {
    whole(list.next(SEQUENCE)?, |fields| {
        check(fields.number()? == [1])?;
        whole(fields.next(SEQUENCE)?, Fields::certificate_number)?;
        fields.digest()?;
        let signed = fields.optional(FIELDS[0])?;
        fields.signature_method()?;
        check(!fields.next(OCTET_STRING)?.is_empty())?;
        let unsigned = fields.optional(FIELDS[1])?;
        check(is_outermost || unsigned.is_none())?;
        [signed, unsigned].into_iter().flatten().try_for_each(attributes)
    })
}

/// Weitere Angaben zu einer Unterschrift (RFC 2985, RFC 5035).
fn attributes(content: &[u8]) -> Option<()> {
    let mut known = Vec::new();
    each(content, |list| {
        whole(list.next(SEQUENCE)?, |fields| {
            let oid = fields.oid()?;
            check(!known.contains(&oid) && known.len() < MAX_ENTRIES)?;
            known.push(oid);
            let value = fields.next(SET)?;
            if oid == ADOBE_REVOCATION {
                return any(value, 0);
            }
            whole(value, |value| match oid.strip_prefix(PKCS9)? {
                // Art des Inhalts
                [3] => value.oid().map(drop),
                // Prüfsumme
                [4] => check(!value.next(OCTET_STRING)?.is_empty()),
                // Zeitpunkt
                [5] => value.time(),
                // Verfahren, die der Unterzeichner versteht
                [15] => any(value.next(SEQUENCE)?, 0),
                // Verwendetes Zertifikat, in zwei Fassungen
                [16, 2, 12 | 47] => whole(value.next(SEQUENCE)?, |fields| {
                    each(fields.next(SEQUENCE)?, |list| whole(list.next(SEQUENCE)?, Fields::certificate_digest))
                        .map(drop)
                }),
                // Zeitstempel
                [16, 2, 14] => signed_data(std::mem::take(&mut value.0), false).map(drop),
                _ => None,
            })
        })
    })
    .map(drop)
}

/// Felder, deren Bedeutung keine Rolle spielt. Nur ihr Aufbau muss stimmen.
fn any(content: &[u8], depth: usize) -> Option<()> {
    each(content, |list| match list.0.first()? {
        0x20..=0x3F | 0xA0..=0xBF if depth < MAX_DEPTH => any(list.field()?.1, depth + 1),
        &OID => list.oid().map(drop),
        &INTEGER => list.integer().map(drop),
        &NULL => check(list.field()?.1.is_empty()),
        &UTC_TIME | &GENERALIZED_TIME => list.time(),
        &BOOLEAN => check(matches!(list.field()?.1, [0 | 0xFF])),
        &BIT_STRING => check(matches!(list.field()?.1, [0] | [0..=7, _, ..])),
        &OCTET_STRING | 0x0A | 0x80..=0x9E => list.field().map(drop),
        _ => list.text(),
    })
    .map(drop)
}

impl<'a> Fields<'a> {
    /// Nächstes Feld: Art und Inhalt.
    fn field(&mut self) -> Option<(u8, &'a [u8])> {
        let (&[tag, length], rest) = self.0.split_first_chunk()?;
        let (length, rest) = match length {
            0..0x80 => (usize::from(length), rest),
            // Größere Längen stehen dahinter, in so wenigen Bytes wie möglich.
            0x81..=0x84 => {
                let (bytes, rest) = rest.split_at_checked(usize::from(length & 0x7F))?;
                let length = bytes.iter().fold(0, |length, &byte| length << 8 | usize::from(byte));
                check(bytes[0] > 0 && length >= 0x80)?;
                (length, rest)
            }
            // Ohne Länge (0x80) oder unmöglich
            0x80 | 0x85.. => return None,
        };
        let content;
        (content, self.0) = rest.split_at_checked(length)?;
        Some((tag, content))
    }

    /// Inhalt des nächsten Feldes, wenn es von dieser Art ist.
    fn next(&mut self, tag: u8) -> Option<&'a [u8]> {
        self.field().filter(|(found, _)| *found == tag).map(|(_, content)| content)
    }

    /// Dasselbe für ein Feld, das fehlen darf.
    fn optional(&mut self, tag: u8) -> Option<Option<&'a [u8]>> {
        if self.0.first() == Some(&tag) { self.next(tag).map(Some) } else { Some(None) }
    }

    fn oid(&mut self) -> Option<&'a [u8]> {
        let oid = self.next(OID)?;
        // Jeder Teil endet mit einem Byte unter 80 und beginnt nicht mit 80.
        let is_padded = oid.split_inclusive(|&byte| byte < 0x80).any(|part| part[0] == 0x80);
        (!is_padded && *oid.last()? < 0x80 && oid.len() < 0x80).then_some(oid)
    }

    /// Ganze Zahl in so wenigen Bytes wie möglich.
    fn integer(&mut self) -> Option<&'a [u8]> {
        self.next(INTEGER).filter(|number| !matches!(number, [] | [0, 0..=0x7F, ..] | [0xFF, 0x80..=0xFF, ..]))
    }

    /// Ganze Zahl ab 0, ohne das Nullbyte für das Vorzeichen.
    fn number(&mut self) -> Option<&'a [u8]> {
        match self.integer()? {
            [0x80..=0xFF, ..] => None,
            [0, number @ ..] if !number.is_empty() => Some(number),
            number => Some(number),
        }
    }

    /// Bitfolge aus ganzen Bytes.
    fn bytes(&mut self) -> Option<&'a [u8]> {
        self.next(BIT_STRING)?.strip_prefix(&[0])
    }

    /// Zeitpunkt auf die Sekunde genau in UTC.
    fn time(&mut self) -> Option<()> {
        let (tag, time) = self.field()?;
        let time = std::str::from_utf8(time).ok()?.strip_suffix('Z')?;
        // Zweistellige Jahre reichen von 1950 bis 2049.
        let century = if *time.as_bytes().first()? < b'5' { "20" } else { "19" };
        let time = match tag {
            UTC_TIME => format!("{century}{time}"),
            GENERALIZED_TIME => time.into(),
            _ => return None,
        };
        check(time.len() == 14 && time.bytes().all(|byte| byte.is_ascii_digit()))?;
        Date::parse(&format!("{}-{}-{}", &time[..4], &time[4..6], &time[6..8]))?;
        check(&time[8..10] < "24" && &time[10..12] < "60" && &time[12..] < "60")
    }

    fn text(&mut self) -> Option<()> {
        let (tag, text) = self.field()?;
        match tag {
            // UTF8String
            0x0C => check(std::str::from_utf8(text).is_ok()),
            // PrintableString, IA5String
            0x13 | 0x16 => check(text.is_ascii()),
            // TeletexString
            0x14 => Some(()),
            _ => None,
        }
    }

    /// Name eines Inhabers oder Ausstellers.
    fn name(&mut self) -> Option<()> {
        let parts = each(self.next(SEQUENCE)?, |list| {
            let values = each(list.next(SET)?, |list| {
                whole(list.next(SEQUENCE)?, |fields| fields.oid().and_then(|_| fields.text()))
            })?;
            check(values > 0)
        })?;
        check(parts > 0)
    }

    /// Verfahren für Prüfsummen: SHA-1 oder SHA-2.
    fn digest(&mut self) -> Option<()> {
        whole(self.next(SEQUENCE)?, |fields| {
            let oid = fields.oid()?;
            check(oid == SHA1 || matches!(oid.strip_prefix(SHA2), Some([1..=4])))?;
            check(fields.optional(NULL)?.is_none_or(<[u8]>::is_empty))
        })
    }

    /// Verfahren für Unterschriften, gegebenenfalls mit dem für die Prüfsumme davor.
    fn signature_method(&mut self) -> Option<&'a [u8]> {
        let method = self.next(SEQUENCE)?;
        whole(method, |fields| {
            let oid = fields.oid()?;
            match (oid.strip_prefix(PKCS1), oid.strip_prefix(ECDSA)) {
                // RSASSA-PSS
                (Some([10]), _) => whole(fields.next(SEQUENCE)?, |fields| {
                    whole(fields.next(FIELDS[0])?, Fields::digest)?;
                    whole(fields.next(FIELDS[1])?, |fields| {
                        whole(fields.next(SEQUENCE)?, |mask| {
                            check(mask.oid()?.strip_prefix(PKCS1)? == [8])?;
                            mask.digest()
                        })
                    })?;
                    check(whole(fields.next(FIELDS[2])?, Fields::number)?.len() == 1)
                }),
                (Some([1 | 5 | 11..=14]), _) => check(fields.next(NULL)?.is_empty()),
                (_, Some([1] | [3, 1..=4])) => Some(()),
                _ => None,
            }
        })?;
        Some(method)
    }

    /// Öffentlicher Schlüssel.
    fn key(&mut self) -> Option<()> {
        whole(self.next(SEQUENCE)?, |fields| {
            let (method, key) = (fields.next(SEQUENCE)?, fields.bytes()?);
            whole(method, |method| {
                let oid = method.oid()?;
                if oid == EC_KEY {
                    let curve = method.oid()?;
                    let (_, size) = CURVES.iter().find(|(known, _)| *known == curve)?;
                    return check(key.len() == 1 + 2 * size && key[0] == 4);
                }
                check(oid.strip_prefix(PKCS1)? == [1] && method.next(NULL)?.is_empty())?;
                whole(key, |key| {
                    whole(key.next(SEQUENCE)?, |numbers| {
                        let (modulus, exponent) = (numbers.number()?, numbers.number()?);
                        check((128..=1024).contains(&modulus.len()) && modulus.last()? % 2 == 1)?;
                        check(matches!(exponent, [3] | [1, 0, 1]))
                    })
                })
            })
        })
    }

    /// Aussteller und Nummer eines Zertifikats.
    fn certificate_number(&mut self) -> Option<()> {
        self.name()?;
        self.integer().map(drop)
    }

    /// Prüfsumme eines Zertifikats, davor vielleicht das Verfahren, dahinter vielleicht Aussteller und Nummer.
    fn certificate_digest(&mut self) -> Option<()> {
        if self.0.first() == Some(&SEQUENCE) {
            self.digest()?;
        }
        check(!self.next(OCTET_STRING)?.is_empty())?;
        self.optional(SEQUENCE)?.map_or(Some(()), |fields| {
            whole(fields, |fields| {
                whole(fields.next(SEQUENCE)?, |names| whole(names.next(FIELDS[4])?, Fields::name))?;
                fields.integer().map(drop)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P256: &[u8] = include_bytes!("../../tests/pdfa/cms/p256.der");
    const RSA: &[u8] = include_bytes!("../../tests/pdfa/cms/rsa.der");
    const PSS: &[u8] = include_bytes!("../../tests/pdfa/cms/pss.der");
    const TIMESTAMP: &[u8] = include_bytes!("../../tests/pdfa/cms/zeitstempel.der");

    fn field(tag: u8, content: &[u8]) -> Vec<u8> {
        let [high, low] = (content.len() as u16).to_be_bytes();
        let length = match content.len() {
            0..0x80 => vec![low],
            0x80..0x100 => vec![0x81, low],
            _ => vec![0x82, high, low],
        };
        [&[tag], &length[..], content].concat()
    }

    /// Setzt die Unterschrift aus `P256` neu zusammen, mit anderen Zertifikaten und Unterzeichnern. Die Angaben davor
    /// sind immer dieselben.
    fn assemble(certificates: Option<&[u8]>, signers: &[u8]) -> Vec<u8> {
        let certificates = certificates.map(|list| field(FIELDS[0], list)).unwrap_or_default();
        let content = [&P256[23..54], &certificates, &field(SET, signers)].concat();
        field(SEQUENCE, &[&P256[4..15], &field(FIELDS[0], &field(SEQUENCE, &content))].concat())
    }

    #[test]
    fn liest_verbreitete_unterschriften() {
        for data in [P256, RSA, PSS, TIMESTAMP] {
            let found = Some(Signature { signers: 1, has_certificate: true });
            assert_eq!(read(data), found);
            assert_eq!(read(&[data, &[0; 9]].concat()), found);
            assert_eq!(read(&[data, &[0, 1]].concat()), None);
        }
    }

    #[test]
    fn zaehlt_unterzeichner_und_zertifikate() {
        let (certificate, signer) = (&P256[58..442], &P256[446..]);
        let read = |certificates, signers: &[&[u8]]| {
            read(&assemble(certificates, &signers.concat())).map(|found| (found.signers, found.has_certificate))
        };
        assert_eq!(read(Some(certificate), &[signer]), Some((1, true)));
        assert_eq!(read(None, &[signer, signer]), Some((2, false)));
        assert_eq!(read(Some(&[]), &[]), Some((0, false)));
        let twice = [certificate, certificate].concat();
        assert_eq!(read(Some(&twice), &[signer]), Some((1, true)));
        // Etwas anderes als ein Zertifikat, ein leerer Unterzeichner
        assert_eq!(read(Some(b"\x04\x01x"), &[signer]), None);
        assert_eq!(read(Some(certificate), &[b"\x30\0"]), None);
    }

    #[test]
    fn platz_fuer_eine_unterschrift() {
        for data in [&b""[..], &[0; 100], b"kein CMS"] {
            assert_eq!(read(data), Some(Signature::default()));
        }
    }

    /// Was auch immer mit einem Byte geschieht: Es kommt nie etwas anderes heraus als vorher, höchstens nichts.
    #[test]
    fn beschaedigtes_ergibt_nichts_falsches() {
        for data in [P256, RSA, PSS, TIMESTAMP] {
            let whole = read(data);
            for at in 1..data.len() {
                assert_eq!(read(&data[..at]), None, "Ende bei {at}");
                for value in [0, 1, 0x30, 0x7F, 0x80, 0xFF, data[at] ^ 1, data[at] ^ 0x20] {
                    let mut data = data.to_vec();
                    data[at] = value;
                    let found = read(&data);
                    assert!(found.is_none() || found == whole, "{value:X} bei {at}");
                }
            }
        }
    }

    #[test]
    fn ungewoehnliches_bleibt_unklar() {
        let replaced = |data: &[u8], from: &[u8], to: &[u8]| {
            let at = memchr::memmem::find(data, from).expect("kommt vor");
            read(&[&data[..at], to, &data[at + from.len()..]].concat())
        };
        assert!(replaced(P256, b"261224231421Z", b"280229235959Z").is_some());
        for time in
            ["261324231421Z", "261200231421Z", "270229231421Z", "261224241421Z", "261224236021Z", "261224231460Z"]
        {
            assert_eq!(replaced(P256, b"261224231421Z", time.as_bytes()), None, "{time}");
        }
        for (data, from, to) in [
            // Fremde Art von Daten, fremde Verfahren
            (P256, SIGNED_DATA, &b"\x2A\x86\x48\x86\xF7\x0D\x01\x07\x03"[..]),
            (P256, SHA2, b"\x60\x86\x48\x01\x65\x03\x04\x03"),
            (P256, CURVES[0].0, b"\x2A\x86\x48\xCE\x3D\x03\x01\x06"),
            (RSA, b"\x02\x03\x01\0\x01", b"\x02\x03\x01\0\0"),
            (PSS, b"\xA2\x03\x02\x01\x20", b"\xA2\x03\x04\x01\x20"),
            // Erweiterung für den Schlüssel: doppelt, nicht 1 für wahr, unbekannt und wichtig
            (P256, b"\x55\x1D\x23", b"\x55\x1D\x0E"),
            (P256, b"\x01\x01\xFF\x04", b"\x01\x01\x01\x04"),
            (P256, b"\x55\x1D\x13", b"\x55\x1D\x1E"),
            // Text, der kein UTF-8 ist
            (P256, b"\x0C\x08Beispiel", b"\x0C\x08Beispi\xFFl"),
            // Unbekannte Angabe zur Unterschrift
            (TIMESTAMP, b"\x09\x10\x02\x2F", b"\x09\x10\x02\x2E"),
        ] {
            assert_eq!(replaced(data, from, to), None, "{to:X?}");
        }
    }
}
