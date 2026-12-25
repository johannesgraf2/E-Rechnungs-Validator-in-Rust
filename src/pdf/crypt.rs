//! Entschlüsselt PDF-Dateien, die sich ohne Kennwort öffnen lassen (ISO 32000-1, 7.6, und
//! ISO 32000-2, 7.6.4). Viele Programme setzen so nur Rechte wie „Drucken erlaubt“.

use super::object::{Dict, Key, Object};
use crate::{Load, bad};
use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use aes::{Aes128, Aes256};
use md5::Md5;
use sha2::{Digest, Sha256, Sha384, Sha512};

const PADDING: &[u8; 32] = b"\x28\xBF\x4E\x5E\x4E\x75\x8A\x41\x64\x00\x4E\x56\xFF\xFA\x01\x08\
\x2E\x2E\x00\xB6\xD0\x68\x3E\x80\x2F\x0C\xA9\xFE\x64\x53\x69\x7A";
const BLOCK: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Method {
    None,
    Rc4,
    /// AES mit einem Schlüssel je Objekt.
    Aes128,
    /// AES mit dem Schlüssel der Datei.
    Aes256,
}

pub struct Decryption {
    key: Vec<u8>,
    strings: Method,
    streams: Method,
    /// Sind auch die Metadaten (XMP) verschlüsselt?
    pub metadata: bool,
}

impl Decryption {
    /// `encrypt` ist das Wörterbuch `/Encrypt`, `id` der erste Teil der Dateikennung.
    pub fn new(encrypt: &Dict, id: &[u8]) -> Load<Decryption> {
        let int = |name: &str| encrypt.raw(name).integer();
        let (version, revision) = (int("V").unwrap_or(0), int("R").unwrap_or(0));
        if !encrypt.raw("Filter").is("Standard") || !matches!(version, 1 | 2 | 4 | 5) {
            return bad("Diese Verschlüsselung des PDFs wird nicht unterstützt.");
        }
        let method = |which: &str| -> Load<Method> {
            if version < 4 {
                return Ok(Method::Rc4);
            }
            let Some(name) = encrypt.raw(which).name().and_then(|n| str::from_utf8(n).ok()) else {
                return Ok(Method::None);
            };
            let filter = encrypt.raw("CF").dict().and_then(|filters| filters.raw(name).dict());
            match filter.and_then(|f| f.raw("CFM").name()) {
                Some(b"V2") => Ok(Method::Rc4),
                Some(b"AESV2") => Ok(Method::Aes128),
                Some(b"AESV3") => Ok(Method::Aes256),
                Some(b"None") => Ok(Method::None),
                None if name == "Identity" => Ok(Method::None),
                _ => bad("Diese Verschlüsselung des PDFs wird nicht unterstützt."),
            }
        };
        let metadata = encrypt.raw("EncryptMetadata").bool() != Some(false);
        let key = if version == 5 { key_aes256(encrypt, revision) } else { key_md5(encrypt, revision, id, metadata) };
        let Some(key) = key else { return bad("Das PDF ist mit einem Kennwort geschützt.") };
        Ok(Decryption { key, strings: method("StrF")?, streams: method("StmF")?, metadata })
    }

    pub fn stream(&self, key: Key, data: &[u8]) -> Vec<u8> {
        self.decrypt(self.streams, key, data)
    }

    /// Entschlüsselt alle Zeichenketten in einem Objekt.
    pub fn strings(&self, key: Key, object: &mut Object) {
        match object {
            Object::String(text) => text.bytes = self.decrypt(self.strings, key, &text.bytes),
            Object::Array(items) => items.iter_mut().for_each(|item| self.strings(key, item)),
            Object::Dict(dict) => {
                // Eine Unterschrift selbst ist nie verschlüsselt.
                let signature = dict.has("ByteRange");
                for (_, value) in dict.iter_mut().filter(|(name, _)| !(signature && *name == b"Contents")) {
                    self.strings(key, value);
                }
            }
            Object::Stream(stream) => stream.dict.iter_mut().for_each(|(_, value)| self.strings(key, value)),
            _ => {}
        }
    }

    fn decrypt(&self, method: Method, key: Key, data: &[u8]) -> Vec<u8> {
        let object_key = |salt: &[u8]| {
            let number = &key.number.to_le_bytes()[..3];
            let generation = &key.generation.to_le_bytes()[..2];
            let hash = Md5::digest([&self.key, number, generation, salt].concat());
            hash[..(self.key.len() + 5).min(16)].to_vec()
        };
        match method {
            Method::None => data.to_vec(),
            Method::Rc4 => rc4(&object_key(b""), data),
            Method::Aes128 => aes_text(&object_key(b"sAlT"), data),
            Method::Aes256 => aes_text(&self.key, data),
        }
    }
}

/// Schlüssel nach MD5 (Revision 2 bis 4) für das leere Kennwort; `None`, wenn es nicht stimmt.
fn key_md5(encrypt: &Dict, revision: i64, id: &[u8], metadata: bool) -> Option<Vec<u8>> {
    let owner = encrypt.raw("O").string()?.get(..32)?;
    let user = encrypt.raw("U").string()?;
    let rights = encrypt.raw("P").integer()? as i32;
    let bits = encrypt.raw("Length").integer().unwrap_or(40);
    let length = match (revision, encrypt.raw("V").integer()) {
        (2, _) | (_, Some(1)) => 5,
        (_, Some(4)) => 16,
        _ => usize::try_from(bits / 8).ok().filter(|n| (5..=16).contains(n))?,
    };
    let mut hash = Md5::new();
    hash.update(PADDING);
    hash.update(owner);
    hash.update(rights.to_le_bytes());
    hash.update(id);
    if revision >= 4 && !metadata {
        hash.update([0xff; 4]);
    }
    let mut key = hash.finalize();
    if revision >= 3 {
        for _ in 0..50 {
            key = Md5::digest(&key[..length]);
        }
    }
    let key = key[..length].to_vec();
    let expected = if revision == 2 {
        rc4(&key, PADDING)
    } else {
        let first = Md5::digest([PADDING.as_slice(), id].concat()).to_vec();
        (0..20u8).fold(first, |text, round| rc4(&key.iter().map(|b| b ^ round).collect::<Vec<_>>(), &text))
    };
    user.starts_with(&expected).then_some(key)
}

/// Schlüssel nach Revision 5 und 6 für das leere Kennwort.
fn key_aes256(encrypt: &Dict, revision: i64) -> Option<Vec<u8>> {
    let user = encrypt.raw("U").string()?.get(..48)?;
    let packed = encrypt.raw("UE").string()?.get(..32)?;
    let (hash, salts) = user.split_at(32);
    let digest = |salt: &[u8]| if revision == 5 { Sha256::digest(salt).to_vec() } else { hash_2b(salt) };
    (digest(&salts[..8]) == hash).then(|| aes_decrypt(&digest(&salts[8..]), &[0; BLOCK], packed))
}

/// Verfahren 2.B aus ISO 32000-2 für das leere Kennwort.
fn hash_2b(salt: &[u8]) -> Vec<u8> {
    let mut key = Sha256::digest(salt).to_vec();
    let mut round = 0;
    loop {
        let mut data = key.repeat(64);
        let cipher = Aes128::new_from_slice(&key[..BLOCK]).expect("16 Bytes");
        let mut previous = [0; BLOCK];
        previous.copy_from_slice(&key[BLOCK..2 * BLOCK]);
        for block in data.as_chunks_mut::<BLOCK>().0 {
            block.iter_mut().zip(previous).for_each(|(b, p)| *b ^= p);
            cipher.encrypt_block(block.into());
            previous = *block;
        }
        key = match data[..BLOCK].iter().map(|&b| u32::from(b)).sum::<u32>() % 3 {
            0 => Sha256::digest(&data).to_vec(),
            1 => Sha384::digest(&data).to_vec(),
            _ => Sha512::digest(&data).to_vec(),
        };
        round += 1;
        if round >= 64 && usize::from(*data.last().expect("nicht leer")) <= round - 32 {
            key.truncate(32);
            return key;
        }
    }
}

/// Daten mit vorangestelltem Startwert und aufgefülltem Ende.
fn aes_text(key: &[u8], data: &[u8]) -> Vec<u8> {
    let Some((start, data)) = data.split_first_chunk::<BLOCK>() else { return Vec::new() };
    let mut text = aes_decrypt(key, start, data);
    let padding = usize::from(text.last().copied().unwrap_or(0));
    if (1..=BLOCK).contains(&padding) && padding <= text.len() {
        text.truncate(text.len() - padding);
    }
    text
}

/// AES im Modus CBC; ein angefangener Block am Ende fällt weg.
fn aes_decrypt(key: &[u8], start: &[u8; BLOCK], data: &[u8]) -> Vec<u8> {
    fn run<C: BlockCipherDecrypt<BlockSize = aes::cipher::consts::U16>>(
        cipher: &C,
        start: &[u8; BLOCK],
        data: &[u8],
    ) -> Vec<u8> {
        let blocks = data.as_chunks::<BLOCK>().0;
        let previous = std::iter::once(start).chain(blocks);
        let mut out = Vec::with_capacity(data.len());
        for (block, previous) in blocks.iter().zip(previous) {
            let mut text = *block;
            cipher.decrypt_block((&mut text).into());
            out.extend(text.iter().zip(previous).map(|(a, b)| a ^ b));
        }
        out
    }
    match key.len() {
        16 => run(&Aes128::new_from_slice(key).expect("16 Bytes"), start, data),
        32 => run(&Aes256::new_from_slice(key).expect("32 Bytes"), start, data),
        _ => Vec::new(),
    }
}

fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut state: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
        state.swap(i, j.into());
    }
    let (mut i, mut j) = (0u8, 0u8);
    let next = |b: &u8| {
        i = i.wrapping_add(1);
        j = j.wrapping_add(state[usize::from(i)]);
        state.swap(i.into(), j.into());
        b ^ state[usize::from(state[usize::from(i)].wrapping_add(state[usize::from(j)]))]
    };
    data.iter().map(next).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc4_wie_in_den_beispielen() {
        assert_eq!(rc4(b"Key", b"Plaintext"), [0xBB, 0xF3, 0x16, 0xE8, 0xD9, 0x40, 0xAF, 0x0A, 0xD3]);
    }

    #[test]
    fn aes_text_ohne_auffuellung() {
        // FIPS 197, Anhang B: ein Block, Startwert 0
        let key = [0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f, 0x3c];
        let packed = [0x39, 0x25, 0x84, 0x1d, 0x02, 0xdc, 0x09, 0xfb, 0xdc, 0x11, 0x85, 0x97, 0x19, 0x6a, 0x0b, 0x32];
        let plain = [0x32, 0x43, 0xf6, 0xa8, 0x88, 0x5a, 0x30, 0x8d, 0x31, 0x31, 0x98, 0xa2, 0xe0, 0x37, 0x07, 0x34];
        assert_eq!(aes_decrypt(&key, &[0; 16], &packed), plain);
        assert_eq!(aes_text(&key, &[&[0; 16], packed.as_slice()].concat()), plain);
        assert!(aes_text(&key, b"kurz").is_empty());
    }
}
