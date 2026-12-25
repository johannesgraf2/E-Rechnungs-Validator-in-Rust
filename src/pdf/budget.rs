//! Vorrat für den Aufwand, den eine Datei machen darf. Ein PDF von einem Kilobyte kann so gebaut sein, dass es
//! entpackt den Speicher füllt oder dass es auf Millionen Wegen immer wieder zum selben Objekt führt.

use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

#[derive(Debug)]
pub struct Budget(AtomicI64);

impl Budget {
    pub fn new(amount: usize) -> Budget {
        Budget(AtomicI64::new(amount as i64))
    }

    /// Nimmt etwas weg; `false`, wenn der Vorrat nicht reicht.
    pub fn take(&self, amount: usize) -> bool {
        self.0.fetch_sub(amount as i64, Relaxed) >= amount as i64
    }

    pub fn left(&self) -> usize {
        self.0.load(Relaxed).max(0) as usize
    }
}
