//! Öffnet PDF-Dateien, auch beschädigte und verschlüsselte. Welche Schäden veraPDF nicht hinnimmt, ist mit
//! Sonden ermittelt (siehe `abgleich/README.md`).

mod gemeinsam;

use gemeinsam::{Pdf, append};
use pruefkern::pdf::{Dict, File, Hex, Key, NULL, Object, Text, latin1, text};
use std::collections::BTreeMap;

fn name(text: &str) -> Object {
    Object::Name(text.into())
}

fn string(text: &str) -> Object {
    Object::String(Text { bytes: text.into(), hex: None })
}

fn hex(text: &str, digits: usize, clean: bool) -> Object {
    Object::String(Text { bytes: text.into(), hex: Some(Hex { digits, clean }) })
}

fn reference(number: u32) -> Object {
    Object::Ref(Key { number, generation: 0 })
}

/// Objekt mit dieser Nummer.
fn object<'f>(file: &'f File, number: u32) -> &'f Object {
    file.objects().find(|object| object.key.number == number).map_or(&NULL, |object| &object.object)
}

/// Ersetzt eine Stelle durch etwas gleich Langes.
fn patched(file: &[u8], from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len(), "{from}");
    let at = file.windows(from.len()).position(|part| part == from.as_bytes()).expect(from);
    [&file[..at], to.as_bytes(), &file[at + from.len()..]].concat()
}

/// Stelle, an der laut Datei die Querverweise beginnen.
fn start(file: &[u8]) -> usize {
    let text = String::from_utf8_lossy(file);
    text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap()
}

/// Stelle des letzten `startxref`.
fn tail(file: &[u8]) -> usize {
    file.windows(9).rposition(|part| part == b"startxref").unwrap()
}

/// Setzt die Angabe, wo die Querverweise beginnen.
fn with_start(file: &[u8], start: usize) -> Vec<u8> {
    [&file[..tail(file)], format!("startxref\n{start}\n%%EOF\n").as_bytes()].concat()
}

/// Grund, warum sich eine Datei nicht öffnen lässt, und ob sie sicher kaputt ist.
fn error(file: &[u8]) -> Option<(String, bool)> {
    File::open(file).err().map(|error| (error.message, error.broken))
}

#[test]
fn liest_alle_arten_von_objekten() {
    let source = r"[true false null 5 -7 +3 .5 -.25 4. 99999999999999999999 /Name /mit#20Leer#zz / /a/b 3 0 R
        (a(b)c\)\n\101\7x\
y\q) <48 65 6C6> <4x> <> % Kommentar ]
        << /A 1 /B null /A 2 /C [] /C null /D<</E(x)>> >>]";
    let data = Pdf::new().object(5, source).build();
    let file = File::open(&data).unwrap();
    let entry = |key: &str, value| {
        let mut dict = Dict::default();
        dict.insert(key.into(), value);
        dict
    };
    let mut dict = entry("A", Object::Integer(2));
    dict.insert("D".into(), Object::Dict(entry("E", string("x"))));
    let want = [
        Object::Bool(true),
        Object::Bool(false),
        Object::Null,
        Object::Integer(5),
        Object::Integer(-7),
        Object::Integer(3),
        Object::Real(0.5),
        Object::Real(-0.25),
        Object::Real(4.0),
        Object::Integer(i64::MAX),
        name("Name"),
        name("mit Leer#zz"),
        name(""),
        name("a"),
        name("b"),
        reference(3),
        string("a(b)c)\nA\x07xyq"),
        hex("Hel`", 7, true),
        hex("@", 2, false),
        hex("", 0, true),
        Object::Dict(dict),
    ];
    let have = object(&file, 5).array().unwrap();
    have.iter().zip(&want).for_each(|(have, want)| assert_eq!(have, want));
    assert_eq!(have.len(), want.len());
}

#[test]
fn neuere_objekte_ersetzen_aeltere() {
    let mut data = Pdf::new().object(5, "(alt)").object(6, "(bleibt)").object(7, "(geht)").build();
    let previous = format!("/Prev {}", start(&data));
    append(&mut data, &BTreeMap::from([(5, b"(neu)".to_vec())]), &previous);
    // Nummer 7 ist jetzt frei.
    let previous = format!("/Prev {}", start(&data));
    let at = data.len();
    data.extend(format!("xref\n7 1\n0000000000 00001 f \ntrailer\n<</Size 8 /Root 1 0 R {previous}>>\n").bytes());
    data.extend(format!("startxref\n{at}\n%%EOF\n").bytes());
    let file = File::open(&data).unwrap();
    let [updated, kept, freed] = [5, 6, 7].map(|number| object(&file, number));
    assert_eq!((updated, kept, freed), (&string("neu"), &string("bleibt"), &NULL));
    assert_eq!(file.trailer.raw("Prev").integer(), Some(start(&data[..at]) as i64));
}

/// Datei, in der die Querverweise als Datenstrom stehen und die Objekte 1 bis 3 in einem Objektstrom.
fn packed_file(widths: [usize; 3], in_table: bool) -> Vec<u8> {
    let pages = "<</Type /Pages /Count 1 /Kids [3 0 R]>>";
    let objects = ["<</Type /Catalog /Pages 2 0 R>>", pages, "<</Type /Page /Parent 2 0 R>>"];
    let (mut directory, mut content) = (String::new(), String::new());
    for (number, object) in (1..).zip(objects) {
        directory += &format!("{number} {} ", content.len());
        content += &format!("{object} ");
    }
    let mut data = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let stream = |data: &mut Vec<u8>, number, entries: &str, content: &[u8]| {
        let at = data.len();
        data.extend(format!("{number} 0 obj\n<<{entries} /Length {}>>\nstream\n", content.len()).bytes());
        data.extend([content, b"\nendstream\nendobj\n"].concat());
        at
    };
    let entries = format!("/Type /ObjStm /N 3 /First {}", directory.len());
    let container = stream(&mut data, 4, &entries, (directory + &content).as_bytes());
    let xref = data.len();
    let row = |fields: [usize; 3]| {
        let fields = fields.into_iter().zip(widths);
        fields.flat_map(|(value, width)| value.to_be_bytes()[8 - width..].to_vec()).collect::<Vec<u8>>()
    };
    let mut rows = vec![row([0, 0, 0]), row([2, 4, 0]), row([2, 4, 1]), row([2, 4, 2])];
    if !in_table {
        rows.extend([row([1, container, 0]), row([1, xref, 0]), row([9, 0, 0])]);
    }
    let root = if in_table { "" } else { "/Root 1 0 R" };
    let index = format!("/Index [0 {}]", rows.len());
    let entries = format!("/Type /XRef /Size 7 {root} {index} /W [{} {} {}]", widths[0], widths[1], widths[2]);
    stream(&mut data, 5, &entries, &rows.concat());
    let mut start = xref;
    if in_table {
        // Die Tabelle nennt nur die Ströme; was darin steht, ergänzt der Strom mit den Querverweisen.
        start = data.len();
        let table = format!("xref\n4 2\n{container:010} 00000 n \n{xref:010} 00000 n \n");
        data.extend(format!("{table}trailer\n<</Size 6 /Root 1 0 R /XRefStm {xref}>>\n").bytes());
    }
    data.extend(format!("startxref\n{start}\n%%EOF\n").bytes());
    data
}

#[test]
fn liest_objektstroeme() {
    for (widths, in_table) in [([1, 2, 1], false), ([1, 3, 2], false), ([1, 4, 1], true)] {
        let data = packed_file(widths, in_table);
        let file = File::open(&data).unwrap();
        assert!(file.dict(file.catalog(), "Pages").unwrap().raw("Kids").array().is_some());
        assert_eq!(file.objects().map(|object| object.key.number).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
    }
    // Ohne Breite für die Art stehen alle Objekte direkt in der Datei.
    let data = Pdf::new().build();
    let places: Vec<u8> = (1..4u8)
        .flat_map(|number| {
            let object = format!("\n{number} 0 obj");
            let at = data.windows(object.len()).position(|part| part == object.as_bytes()).unwrap() + 1;
            (at as u16).to_be_bytes()
        })
        .collect();
    let xref = start(&data);
    let head =
        format!("4 0 obj\n<</Type /XRef /Size 4 /Root 1 0 R /Index [1 3] /W [0 2 0] /Length {}>>\n", places.len());
    let tail = format!("\nendstream\nendobj\nstartxref\n{xref}\n%%EOF\n");
    let data = [&data[..xref], head.as_bytes(), b"stream\n", &places, tail.as_bytes()].concat();
    assert_eq!(File::open(&data).unwrap().objects().count(), 3);

    // Ist der Objektstrom kaputt oder nennt er eine Nummer mehrfach, liest ein anderes Programm vielleicht mehr.
    let good = packed_file([1, 2, 1], false);
    let missing = format!("1 0 2 {} ", "<</Type /Catalog /Pages 2 0 R>> ".len());
    for (from, to) in
        [("/N 3", "/N 9"), ("/N 3", "/N 2"), (missing.as_str(), missing.replace("1 0 2", "2 0 2").as_str())]
    {
        let damaged = "Der Objektstrom 4 im PDF ist beschädigt.";
        let (message, broken) = error(&patched(&good, from, to)).unwrap();
        assert!(!broken && (message == damaged || from == "/N 3"), "{to}: {message}");
    }
}

#[test]
fn schaeden_die_niemand_hinnimmt() {
    let good = Pdf::new().object(5, "(x)").build();
    let at = start(&good);
    assert_eq!(error(&good), None);
    for shift in [at - 1, at + 1] {
        assert_eq!(error(&with_start(&good, shift)), None, "ein Zeichen daneben");
    }
    let mut circle = good.clone();
    append(&mut circle, &BTreeMap::new(), &format!("/Prev {}", good.len()));
    // Hinter `startxref` darf noch etwas stehen, aber nicht viel.
    let longer = |length| [good.as_slice(), &vec![b' '; length - (good.len() - tail(&good))]].concat();
    assert_eq!(error(&longer(1023)), None);
    let elsewhere = "Im PDF stehen die Querverweise nicht dort, wo sie stehen sollen.";
    let pages = "Der Seitenbaum im PDF ist beschädigt.";
    let no_start = "Am Ende des PDFs fehlt \"startxref\".";
    let cases = [
        ("kein PDF", patched(&good, "%PDF-", "%PDFX"), "Die Datei ist kein PDF."),
        ("ohne startxref", patched(&good, "startxref", "startxxxx"), no_start),
        ("abgeschnitten", good[..good.len() - 40].to_vec(), no_start),
        ("startxref nicht am Ende", longer(1024), no_start),
        ("zwei Zeichen zu früh", with_start(&good, at - 2), elsewhere),
        ("zwei Zeichen zu spät", with_start(&good, at + 2), elsewhere),
        ("hinter dem Ende", with_start(&good, good.len() + 9), elsewhere),
        ("xref verschrieben", patched(&good, "\nxref\n", "\nxrff\n"), elsewhere),
        ("ohne Stammverzeichnis", patched(&good, "/Root", "/Rxxt"), "Im PDF fehlt das Stammverzeichnis (/Root)."),
        ("ohne Seitenbaum", patched(&good, "/Pages 2", "/Pagxs 2"), "Im PDF fehlt der Seitenbaum."),
        ("Seite ohne Art", patched(&good, "/Type /Page ", "/Typx /Page "), pages),
        ("im Kreis", circle, "Die Querverweise im PDF führen im Kreis."),
    ];
    for (case, data, message) in cases {
        assert_eq!(error(&data), Some((message.into(), true)), "{case}");
    }
}

#[test]
fn schaeden_die_andere_programme_vielleicht_verstehen() {
    let good = Pdf::new().object(5, "(x)").object(6, "[5 0 R]").build();
    let entry = |number: u32, shift: i64| {
        let object = format!("\n{number} 0 obj");
        let at = good.windows(object.len()).position(|part| part == object.as_bytes()).unwrap() as i64 + 1;
        patched(&good, &format!("{at:010} 00000 n"), &format!("{:010} 00000 n", at + shift))
    };
    let place = |number| format!("Im PDF steht das Objekt {number} nicht dort, wo es stehen soll.");
    let other = "Im PDF steht das Objekt 9 0 dort, wo 5 0 stehen soll.";
    for (data, message) in [
        // Was für den Seitenbaum nötig ist
        (entry(1, 4), place(1)),
        (entry(3, -4), place(3)),
        (patched(&good, "trailer\n", "trailxx\n"), "Die Querverweise im PDF sind beschädigt.".into()),
        // Ein Objekt am Rand
        (entry(5, 4), place(5)),
        (patched(&good, "5 0 obj\n(x)", "9 0 obj\n(x)"), other.into()),
        (patched(&good, "(x)", "(x "), "Eine Zeichenkette im PDF hat kein Ende.".into()),
    ] {
        assert_eq!(error(&data), Some((message, false)));
    }
}

/// Manche Programme nehmen, was im neuesten Dateianhang fehlt, aus einem älteren.
#[test]
fn der_neueste_anhang_muss_vollstaendig_sein() {
    let entries = ["/Root 1 0 R ", "/Encrypt <<>> "];
    for missing in entries {
        let mut data = Pdf::new().build();
        let previous = start(&data);
        append(&mut data, &BTreeMap::new(), &format!("/Encrypt <<>> /Prev {previous}"));
        let (previous, at) = (start(&data), data.len());
        let newest: String = entries.into_iter().filter(|entry| *entry != missing).collect();
        data.extend(format!("xref\n0 0\ntrailer\n<</Size 4 {newest} /Prev {previous}>>\n").bytes());
        data.extend(format!("startxref\n{at}\n%%EOF\n").bytes());
        let key = missing.split(' ').next().unwrap();
        assert_eq!(error(&data), Some((format!("Im neuesten Dateianhang des PDFs fehlt {key}."), false)));
    }
}

/// Steht fest, dass es zu einer Datei kein Urteil geben kann, liefert sie nichts mehr.
#[test]
fn zweifel_an_verweisen() {
    let chain = |length: u32| (0..length).fold(Pdf::new(), |pdf, i| pdf.object(10 + i, &format!("{} 0 R", 11 + i)));
    for (name, data, start, readable) in [
        ("kurze Kette", chain(30).object(40, "(Ende)").build(), reference(10), true),
        ("lange Kette", chain(40).object(50, "(Ende)").build(), reference(10), false),
        ("im Kreis", Pdf::new().object(5, "6 0 R").object(6, "5 0 R").build(), reference(5), false),
        (
            "andere Generation",
            Pdf::new().object(5, "(x)").build(),
            Object::Ref(Key { number: 5, generation: 1 }),
            false,
        ),
    ] {
        let file = File::open(&data).unwrap();
        assert!(!file.resolve(&reference(1)).is_null(), "{name}");
        assert_eq!(!file.resolve(&start).is_null(), readable, "{name}");
        assert_eq!(!file.resolve(&reference(1)).is_null(), readable, "{name}");
    }
}

#[test]
fn zaehlt_die_seiten() {
    const BROKEN: Option<(&str, bool)> = Some(("Der Seitenbaum im PDF ist beschädigt.", true));
    const FEW: Option<(&str, bool)> = Some(("Dem PDF fehlen Seiten.", true));
    const NONE: Option<(&str, bool)> = Some(("Das PDF nennt keine Seiten.", true));
    const WRONG: Option<(&str, bool)> = Some(("Im PDF ist die Zahl der Seiten falsch angegeben.", false));
    const TEXT: Option<(&str, bool)> = Some(("Im Aufbau des PDFs steht ein Text statt einer Zahl.", false));
    let inner = "<</Type /Pages /Parent 2 0 R /Count 1 /Kids [3 0 R]>>";
    let cases = [
        // Seitenbaum, weiterer Knoten, Fehler
        ("/Type /Pages /Count 1 /Kids [3 0 R]", "null", None),
        ("/Count 1 /Kids [3 0 R]", "null", None),
        ("/Type /Pages /Count 2 /Kids [3 0 R 3 0 R]", "null", None),
        ("/Type /Pages /Count 2 /Kids [3 0 R 5 0 R]", inner, None),
        ("/Type /Pages /Count 1.0 /Kids [<</Type /Page>>]", "null", None),
        ("/Type /Pages /Count 1 /Kids [3 0 R 5 0 R]", inner, WRONG),
        ("/Type /Pages /Count -1 /Kids [3 0 R]", "null", WRONG),
        ("/Type /Pages /Count (1) /Kids [3 0 R]", "null", TEXT),
        ("/Type /Pages /Count 2 /Kids [3 0 R]", "null", FEW),
        ("/Type /Pages /Count 1 /Kids []", "null", FEW),
        ("/Type /Pages /Count 1", "null", FEW),
        ("/Type /Pages /Count 0 /Kids [3 0 R]", "null", NONE),
        ("/Type /Pages /Count 0.9 /Kids [3 0 R]", "null", NONE),
        ("/Type /Pages /Kids [3 0 R]", "null", NONE),
        ("/Type /Pages /Count /x /Kids [3 0 R]", "null", NONE),
        ("/Type /Pages /Count 1 /Kids [3 0 R null]", "null", BROKEN),
        ("/Type /Pages /Count 1 /Kids [3 0 R 7]", "null", BROKEN),
        ("/Type /Pages /Count 1 /Kids [2 0 R]", "null", BROKEN),
        ("/Type /Pages /Count 1 /Kids [5 0 R]", "<</Type /Pages /Count 1 /Kids [2 0 R]>>", BROKEN),
        ("/Type /Pages /Count 1 /Kids [5 0 R]", "<</Count 1 /Kids [3 0 R]>>", BROKEN),
        ("/Type /Pages /Count 1 /Kids [5 0 R]", "<</Type /Template>>", BROKEN),
    ];
    for (root, node, want) in cases {
        let data = Pdf::new().object(2, &format!("<<{root}>>")).object(5, node).build();
        assert_eq!(error(&data), want.map(|(message, broken)| (message.into(), broken)), "{root}");
    }
    let no_tree = Pdf::new().object(1, "<</Type /Catalog /Pages [2 0 R]>>").build();
    assert_eq!(error(&no_tree), Some(("Im PDF fehlt der Seitenbaum.".into(), true)));
}

/// Ein Datenstrom: Text hinter dem Wörterbuch, dann Inhalt, Länge und ob er richtig beginnt, endet und
/// ordentlich dasteht.
type StreamCase<'t> = (&'t str, &'t str, &'t str, usize, [bool; 3]);

#[test]
fn findet_das_ende_von_datenstroemen() {
    let cases: [StreamCase; 14] = [
        ("5", "\nstream\nabcde\nendstream", "abcde", 5, [true; 3]),
        ("6 0 R", "\nstream\r\nabcde\r\nendstream", "abcde", 5, [true; 3]),
        ("5", "stream\nabcde\rendstream", "abcde", 5, [true; 3]),
        ("5", "\nstream\rabcde\nendstream", "abcde", 5, [false, true, true]),
        ("5", "\nstreamabcde\nendstream", "abcde", 5, [false, true, true]),
        // Die Länge stimmt nicht, fehlt oder steht nirgends: Es zählt, wo `endstream` steht.
        ("3", "\nstream\nabcde\nendstream", "abcde", 5, [true; 3]),
        ("500", "\nstream\nabcde\nendstream", "abcde", 5, [true; 3]),
        ("-1", "\nstream\nabcde\nendstream", "abcde", 5, [true; 3]),
        ("9 0 R", "\nstream\nabcde\nendstream", "abcde", 5, [true; 3]),
        ("null", "\nstream\nabcdeendstream", "abcde", 5, [true, false, true]),
        ("0", "\nstream\nendstream", "", 0, [true, false, true]),
        // Zeigt sie auf Zwischenraum vor einem `endstream`, zählt dieses, auch wenn weiter vorn schon eines steht.
        ("16", "\nstream\nab\nendstream\ncde\n \nendstream", "ab\nendstream\ncde\n ", 18, [true; 3]),
        ("15", "\nstream\nab\nendstream\ncde\n \nendstream", "ab", 2, [true; 3]),
        ("5", "\nstream\nabcde\nendstream ", "abcde", 5, [true, true, true]),
    ];
    for (length, rest, content, size, [begins_well, ends_well, well_spaced]) in cases {
        let object = format!("<</Length {length}>>{rest}");
        let data = Pdf::new().object(5, &object).object(6, "5").build();
        let file = File::open(&data).unwrap();
        let indirect = file.objects().find(|object| object.key.number == 5).unwrap();
        let stream = indirect.object.stream().unwrap();
        assert_eq!(file.content(stream).unwrap(), content.as_bytes(), "{object}");
        let have = (stream.length, [stream.begins_well, stream.ends_well, indirect.well_spaced]);
        assert_eq!(have, (size, [begins_well, ends_well, well_spaced]), "{object}");
    }
    let endless = Pdf::new().object(5, "<</Length 5>>\nstream\nabcde").build();
    assert_eq!(error(&endless), Some(("Der Datenstrom 5 0 im PDF hat kein Ende.".into(), false)));
}

/// Einen Text statt einer Zahl zählt veraPDF mit seiner Länge, andere Programme übergehen ihn.
#[test]
fn texte_statt_zahlen() {
    const TEXT: &str = "Im Aufbau des PDFs steht ein Text statt einer Zahl.";
    let length = |length: &str| {
        let stream = format!("<</Length {length}>>\nstream\nabcde\nendstream");
        error(&Pdf::new().object(5, &stream).object(6, "(12345)").object(7, "5").build())
    };
    assert_eq!([length("5"), length("7 0 R")], [None, None]);
    assert_eq!([length("(12345)"), length("6 0 R")], [Some((TEXT.into(), false)), Some((TEXT.into(), false))]);

    let content = |parameters: &str| {
        let entries = format!("/Filter /ASCIIHexDecode /DecodeParms <<{parameters}>>");
        let data = Pdf::new().stream(5, &entries, b"41>").build();
        let file = File::open(&data).unwrap();
        file.content(object(&file, 5).stream().unwrap()).map(|data| latin1(&data)).map_err(|error| error.0)
    };
    assert_eq!([content("/Predictor 1"), content("/Predictor /x")], [Ok("A".into()), Ok("A".into())]);
    assert_eq!(content("/Predictor (1)"), Err(TEXT.into()));

    for key in ["V", "R", "P", "Length"] {
        let mut data = Pdf::new().build();
        let previous = start(&data);
        let encrypt = format!("/Encrypt <</Filter /Standard /V 1 /R 2 /P 0 /{key} (1)>> /Prev {previous}");
        append(&mut data, &BTreeMap::new(), &encrypt);
        assert_eq!(error(&data), Some((TEXT.into(), false)), "{key}");
    }
}

#[test]
fn merkt_sich_die_schreibweise() {
    let spaced = |object: &str| {
        let good = Pdf::new().object(5, "(x)").build();
        let data = patched(&good, "5 0 obj\n(x)\nendobj\n", object);
        let file = File::open(&data).unwrap();
        file.objects().find(|object| object.key.number == 5).map(|object| object.well_spaced)
    };
    let cases = [
        ("5 0 obj\n(x)\nendobj\n", true),
        ("5 0 obj\r(x)\rendobj\r", true),
        ("5 0 obj (x)\nendobj\n", false),
        ("5 0 obj\n(x) endobj\n", false),
        ("5  0obj\n(x)\nendobj\n", false),
        ("5 0 obj\n(x)\nendobj ", false),
    ];
    for (object, want) in cases {
        let object = format!("{object:19}");
        assert_eq!(spaced(&object), Some(want), "{object:?}");
    }

    let plain = Pdf::new().build();
    let header = |data: &[u8]| {
        let file = File::open(data).unwrap();
        (file.header.offset, latin1(&file.header.line), file.header.comment, file.trailing, file.xref_well_spaced)
    };
    let comment = [0xE2, 0xE3, 0xCF, 0xD3];
    assert_eq!(header(&plain), (0, "%PDF-1.7".into(), comment, 0, true));
    assert_eq!(header(&[b"\n\n", &plain[..], b"Rest"].concat()), (2, "%PDF-1.7".into(), comment, 4, true));
    let odd = patched(&patched(&plain, "%%EOF", "%%EOX"), "\nxref\n0", "\nxref 0");
    assert_eq!(header(&patched(&odd, "%PDF-1.7\n%", "%PDF-1.7\n ")), (0, "%PDF-1.7".into(), [0; 4], -1, false));
}

/// Was hinter dem Wert eines Objekts steht, sieht veraPDF Wort für Wort an. Ob es wirklich `endobj` heißt,
/// spielt keine Rolle.
#[test]
fn beurteilt_das_ende_eines_objekts_wie_verapdf() {
    let null = Object::Null;
    let cases = [
        ("(x)\nendobj\n", string("x"), true),
        ("(x)\rendobj\r", string("x"), true),
        ("(x) endobj\n", string("x"), false),
        ("(x)\nendobj ", string("x"), false),
        ("(x)\nendobj%\n", string("x"), false),
        ("(x)\n% y\nendobj\n", string("x"), true),
        ("(x) % y\nendobj\n", string("x"), false),
        // Ohne `endobj` zählt das nächste Schlüsselwort, aber kein anderes Objekt.
        ("(x)\n", string("x"), true),
        ("(x)\nfoo\nendobj\n", string("x"), true),
        ("(x)\nfoo endobj\n", string("x"), false),
        ("(x)\ntrue endobj\n", string("x"), false),
        ("(x)\n/B endobj\n", string("x"), true),
        ("(x)\n<</B 1>> endobj\n", string("x"), true),
        ("(x)\n>> endobj\n", string("x"), true),
        // Hinter einer Zahl hat veraPDF nach dem Rest eines Verweises gesucht und beginnt erst danach.
        ("7\nendobj\n", Object::Integer(7), true),
        ("7 endobj\n", Object::Integer(7), true),
        ("7 8 endobj\n", Object::Integer(7), true),
        ("7 8 9 endobj\n", Object::Integer(7), false),
        ("7 8\nfoo endobj\n", Object::Integer(7), false),
        ("7.5 endobj\n", Object::Real(7.5), false),
        ("3 0 R endobj\n", reference(3), false),
        // Unbekannte Wörter stehen für `null`. Ein leeres Objekt muss vor einem Wort enden, das allein steht.
        ("foo\nendobj\n", null.clone(), true),
        (">>\nendobj\n", null.clone(), true),
        ("endobj\n", null.clone(), false),
        ("endobj\nfoo\n", null, true),
    ];
    for (text, value, want) in cases {
        let good = Pdf::new().object(5, &"x".repeat(30)).object(6, "()").build();
        let data = patched(&good, &format!("{}\nendobj\n", "x".repeat(30)), &format!("{text:\n<38}"));
        let file = File::open(&data).unwrap();
        let found = file.objects().find(|object| object.key.number == 5).unwrap();
        assert_eq!((&found.object, found.well_spaced), (&value, want), "{text:?}");
    }
    // Hinter einem einzelnen `>` lässt veraPDF das ganze Objekt weg.
    for value in ["(x)", "(x)\n", "7", "7 8 "] {
        let data = Pdf::new().object(5, &format!("{value}> >>")).build();
        let message = "Hinter einem Objekt im PDF steht ein einzelnes \">\".";
        assert_eq!(error(&data), Some((message.into(), false)), "{value:?}");
    }
}

/// Die Dateien sind mit fremden Programmen verschlüsselt, siehe `pdfa/README.md`.
#[test]
fn oeffnet_verschluesselte_dateien_ohne_kennwort() {
    for name in ["rc4-40", "rc4-64", "rc4-128", "v4-rc4", "v4-nur-text", "aes-128", "aes-256-r5", "aes-256-r6"] {
        let data = std::fs::read(format!("tests/pdf/{name}.pdf")).unwrap();
        let file = File::open(&data).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(file.is_encrypted());
        let content = |number| file.content(object(&file, number).stream().unwrap()).unwrap();
        assert_eq!(content(4), b"Inhalt".as_slice(), "{name}");
        assert_eq!(content(5), b"<angaben/>".as_slice(), "{name}");
        let text = |dict: &Dict, key| dict.raw(key).string().map(latin1).unwrap_or_default();
        let texts = object(&file, 6).dict().unwrap();
        let [first, second] = texts.raw("Liste").array().unwrap() else { panic!("{name}") };
        let have = [text(texts, "Text"), latin1(first.string().unwrap()), text(second.dict().unwrap(), "Zwei")];
        assert_eq!(have, ["Geheim", "eins", "zwei"], "{name}");
        // Die Unterschrift selbst ist nie verschlüsselt.
        let signature = object(&file, 7).dict().unwrap();
        assert_eq!([text(signature, "Contents"), text(signature, "Name")], ["offen", "Name"], "{name}");
    }
    for name in ["kennwort", "kennwort-rc4"] {
        let data = std::fs::read(format!("tests/pdf/{name}.pdf")).unwrap();
        assert_eq!(error(&data), Some(("Das PDF ist mit einem Kennwort geschützt.".into(), true)), "{name}");
    }
    let data = std::fs::read("tests/pdf/aes-128.pdf").unwrap();
    for (from, to) in [("/Standard", "/Anderes_"), ("/V 4", "/V 3"), ("/AESV2", "/AESV9")] {
        let unknown = "Diese Verschlüsselung des PDFs wird nicht unterstützt.";
        assert_eq!(error(&patched(&data, from, to)), Some((unknown.into(), true)), "{to}");
    }
}

#[test]
fn sucht_in_baeumen_und_bei_den_eltern() {
    let data = Pdf::new()
        .object(5, "<</Kids [6 0 R 7 0 R 6 0 R 5 0 R] /Names [(z) 26]>>")
        .object(6, "<</Names [(b) 1 (a) 2 (b) 3 /n 4 5 6 (allein)] /Nums [2 (zwei) 1 (eins) /x 0]>>")
        .object(7, "<</Names [<FEFF0061> 7] /Nums [2 (neu)]>>")
        .object(8, "<</Parent 9 0 R /Eigen 1>>")
        .object(9, "<</Parent 8 0 R /Eigen 2 /Oben 6 0 R /Leer 99 0 R>>")
        .build();
    let file = File::open(&data).unwrap();
    // Je Knoten nach dem Namen geordnet.
    let root = reference(5);
    let names: Vec<_> = file.name_tree(&root).into_iter().map(Object::integer).collect();
    assert_eq!(names, [Some(26), Some(2), Some(3), Some(4), Some(7)]);
    let numbers = file.number_tree(&root);
    assert_eq!((numbers[&1], numbers[&2], numbers.len()), (&string("eins"), &string("neu"), 2));

    let child = object(&file, 8).dict().unwrap();
    assert_eq!(file.inherited(child, "Eigen").integer(), Some(1));
    assert!(file.inherited(child, "Oben").dict().is_some_and(|found| found.has("Nums")));
    // Die beiden sind sich gegenseitig übergeordnet. Was keines von ihnen hat, lässt sich nicht finden.
    assert!(file.inherited(child, "Fehlt").is_null() && file.resolve(&root).is_null());
}

#[test]
fn liest_text_in_jeder_kodierung() {
    assert_eq!(text(b"\xFE\xFF\x00a\x20\xAC\xD8\x00"), "a€\u{FFFD}");
    assert_eq!(text(b"\xEF\xBB\xBF\xE2\x82\xAC"), "€");
    assert_eq!(text(b"\xE4"), "ä");
}
