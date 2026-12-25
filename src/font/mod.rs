//! Liest Schriften, die in PDF-Dateien stecken, soweit die Prüfung sie braucht: welche Zeichen es gibt,
//! wie sie heißen und wie breit sie sind. Umrisse bleiben unbeachtet.

pub mod cff;
pub mod cmap;
pub mod encoding;
mod postscript;
mod tables;
pub mod truetype;
pub mod type1;

pub use tables::Tables;

use crate::{Load, LoadError};

/// Diese Breite steht für veraPDF dafür, dass ein Zeichen keine nennt.
pub const NO_WIDTH: f64 = -1.0;

/// So viele Werte liegen beim Ausführen eines Programms in einer Schrift nie auf dem Stapel.
const MAX_STACK: usize = 10_000;

/// Warum sich eine Schrift oder eine Zeichentabelle nicht lesen lässt.
enum Flaw {
    /// Auch veraPDF verwirft sie.
    Broken,
    /// Was veraPDF daraus macht, ist offen. Dann gibt es kein Urteil.
    Unclear(LoadError),
}

type Parsed<T> = Result<T, Flaw>;

impl From<LoadError> for Flaw {
    fn from(error: LoadError) -> Flaw {
        Flaw::Unclear(error)
    }
}

fn unclear<T>(message: &str) -> Parsed<T> {
    Err(Flaw::Unclear(LoadError(message.into())))
}

/// Eine Schrift, die auch veraPDF verwirft, gilt als nicht eingebettet: `None`.
fn usable<T>(parsed: Parsed<T>) -> Load<Option<T>> {
    match parsed {
        Ok(font) => Ok(Some(font)),
        Err(Flaw::Broken) => Ok(None),
        Err(Flaw::Unclear(error)) => Err(error),
    }
}

/// Liest Zahlen und Abschnitte aus Schriftdaten. Alles steht dort mit dem höchsten Byte vorn. Enden die Daten zu früh,
/// ist die Schrift unbrauchbar.
#[derive(Clone, Copy)]
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8], pos: usize) -> Reader<'a> {
        Reader { data, pos }
    }

    fn take(&mut self, length: usize) -> Parsed<&'a [u8]> {
        let end = self.pos.saturating_add(length);
        let bytes = self.data.get(self.pos..end).ok_or(Flaw::Broken)?;
        self.pos = end;
        Ok(bytes)
    }

    /// Zahl aus `size` Bytes ohne Vorzeichen.
    fn uint(&mut self, size: usize) -> Parsed<usize> {
        Ok(self.take(size)?.iter().fold(0, |value, &byte| value << 8 | usize::from(byte)))
    }

    fn u8(&mut self) -> Parsed<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Parsed<u16> {
        Ok(self.uint(2)? as u16)
    }

    fn i16(&mut self) -> Parsed<i16> {
        Ok(self.u16()? as i16)
    }

    fn i32(&mut self) -> Parsed<i32> {
        Ok(self.uint(4)? as i32)
    }
}

/// Liest eine Zahl ab einer festen Stelle.
fn u16_at(data: &[u8], pos: usize) -> Parsed<u16> {
    Reader::new(data, pos).u16()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{Flaw, Parsed};
    use crate::pdf::File;

    /// Datei mit einer leeren Seite. Von ihrem Vorrat geht der Aufwand ab.
    pub fn empty() -> File<'static> {
        let data = b"%PDF-1.7\n\
            1 0 obj\n<</Pages <</Count 1 /Kids [<</Type /Page>>]>>>>\nendobj\n\
            xref\n0 2\n0000000000 65535 f \n0000000009 00000 n \n\
            trailer\n<</Size 2 /Root 1 0 R>>\nstartxref\n72\n%%EOF\n";
        File::open(data).unwrap()
    }

    /// Was herauskommt, oder warum nichts.
    pub(super) fn outcome(parsed: Parsed<String>) -> String {
        match parsed {
            Ok(text) => text,
            Err(Flaw::Broken) => "verworfen".into(),
            Err(Flaw::Unclear(error)) => format!("kein Urteil: {error}"),
        }
    }
}
