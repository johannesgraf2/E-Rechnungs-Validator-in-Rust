//! Schreibt XML für die Prüfberichte: eingerückt, maskiert und mit passenden Endtags.

use crate::xml::{escape_attr, escape_text};
use std::fmt::Write;

type Attributes<'a> = &'a [(&'a str, &'a str)];

pub const XML_DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";

/// So viele Meldungen führt der Bericht je Prüfschritt höchstens einzeln auf …
pub const MAX_MESSAGES: usize = 10_000;
/// … und so viel Text, in Bytes.
pub const MAX_TEXT: usize = if cfg!(test) { 500_000 } else { 50_000_000 };

/// Zählt mit, ob in den Bericht zu einem Prüfschritt noch eine Meldung passt. Sonst machte ein kleiner
/// Fehler, tausendfach wiederholt, den Bericht viel größer als die Rechnung.
#[derive(Default)]
pub struct Quota {
    messages: usize,
    bytes: usize,
}

impl Quota {
    pub fn is_full(&self) -> bool {
        self.messages >= MAX_MESSAGES || self.bytes >= MAX_TEXT
    }

    /// Zählt eine Meldung mit diesen Texten, und zwar so, wie sie im Bericht stehen: Maskiert sind sie bis
    /// zu fünfmal so lang.
    pub fn add(&mut self, texts: &[&str]) {
        self.messages += 1;
        self.bytes += texts.iter().map(|text| escape_attr(text).len()).sum::<usize>();
    }
}

/// Elemente mit Kindelementen stehen auf eigenen Zeilen, Elemente mit Text auf einer.
pub struct Writer {
    out: String,
    /// Name jedes offenen Elements und die Stelle hinter seinem öffnenden Tag.
    open: Vec<(String, usize)>,
    /// So viele der offenen Elemente zählen für die Einrückung nicht.
    margin: usize,
}

impl Writer {
    /// `start` steht in der ersten Zeile, etwa [`XML_DECLARATION`].
    pub fn new(start: &str) -> Writer {
        Writer { out: start.into(), open: Vec::new(), margin: 0 }
    }

    /// Bisher geschriebene Bytes.
    pub fn size(&self) -> usize {
        self.out.len()
    }

    /// Schreibt ein ganzes Dokument in das offene Element; seine Einrückung beginnt wieder am Rand.
    pub fn embed(&mut self, write: impl FnOnce(&mut Writer)) {
        let margin = std::mem::replace(&mut self.margin, self.open.len());
        write(self);
        self.margin = margin;
    }

    /// Beginnt ein Element, das weitere Elemente enthält.
    pub fn open(&mut self, name: &str, attributes: Attributes) {
        self.tag(name, attributes);
        self.out.push('>');
        self.open.push((name.into(), self.out.len()));
    }

    /// Beendet das zuletzt begonnene Element.
    pub fn close(&mut self) {
        let (name, start) = self.open.pop().expect("jedes Ende hat einen Anfang");
        if self.out.len() > start {
            self.line();
        }
        let _ = write!(self.out, "</{name}>");
    }

    /// Element mit Text.
    pub fn text(&mut self, name: &str, attributes: Attributes, text: &str) {
        self.raw(name, attributes, &escape_text(text));
    }

    /// Element mit fertigem Inhalt; Sonderzeichen darin sind schon maskiert.
    pub fn raw(&mut self, name: &str, attributes: Attributes, content: &str) {
        self.tag(name, attributes);
        let _ = write!(self.out, ">{content}</{name}>");
    }

    /// Element ohne Inhalt.
    pub fn empty(&mut self, name: &str, attributes: Attributes) {
        self.tag(name, attributes);
        self.out.push_str("/>");
    }

    /// Maskierter Text auf einer eigenen Zeile.
    pub fn insert(&mut self, content: &str) {
        self.out.push('\n');
        self.out.push_str(content);
    }

    pub fn finish(mut self) -> String {
        debug_assert!(self.open.is_empty(), "offene Elemente: {:?}", self.open);
        self.out.push('\n');
        self.out
    }

    fn line(&mut self) {
        self.out.push('\n');
        self.out.extend(std::iter::repeat_n("  ", self.open.len() - self.margin));
    }

    fn tag(&mut self, name: &str, attributes: Attributes) {
        self.line();
        let _ = write!(self.out, "<{name}");
        for (name, value) in attributes {
            let _ = write!(self.out, " {name}=\"{}\"", escape_attr(value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schreibt_wohlgeformtes_xml() {
        let mut w = Writer::new("<?xml version=\"1.0\"?>");
        w.open("a", &[("n", "1 < \"2\"")]);
        w.text("b", &[], "x & y");
        w.raw("p", &[], "<b>fett</b>");
        w.empty("c", &[("x", "")]);
        w.open("d", &[]);
        w.close();
        w.embed(|w| {
            w.open("e", &[]);
            w.empty("f", &[]);
            w.close();
        });
        w.close();
        let want = "<?xml version=\"1.0\"?>\n<a n=\"1 &lt; &#34;2&#34;\">\n  <b>x &amp; y</b>\n  <p><b>fett</b></p>\n  \
                    <c x=\"\"/>\n  <d></d>\n<e>\n  <f/>\n</e>\n</a>\n";
        assert_eq!(w.finish(), want);
    }

    #[test]
    fn begrenzt_meldungen_und_text() {
        let mut quota = Quota::default();
        for _ in 0..MAX_MESSAGES {
            assert!(!quota.is_full());
            quota.add(&["kurz"]);
        }
        assert!(quota.is_full());
        let mut quota = Quota::default();
        quota.add(&["", &"&".repeat(MAX_TEXT / 5 - 1)]);
        assert!(!quota.is_full());
        quota.add(&["&"]);
        assert!(quota.is_full());
    }
}
