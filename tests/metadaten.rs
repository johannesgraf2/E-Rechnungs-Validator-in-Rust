//! Prüft, was der Prüfkern in den Metadaten eines PDF (XMP) findet.

mod gemeinsam;

use gemeinsam::{Pdf, compare, describe, outline};

const NAMESPACES: &str = "xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#' \
    xmlns:pdfaid='http://www.aiim.org/pdfa/ns/id/' xmlns:dc='http://purl.org/dc/elements/1.1/' \
    xmlns:xmp='http://ns.adobe.com/xap/1.0/' xmlns:tpg='http://ns.adobe.com/xap/1.0/t/pg/' \
    xmlns:q='http://fremd/' xmlns:b='http://beispiel/' \
    xmlns:pdfaExtension='http://www.aiim.org/pdfa/ns/extension/' \
    xmlns:pdfaSchema='http://www.aiim.org/pdfa/ns/schema#' \
    xmlns:pdfaProperty='http://www.aiim.org/pdfa/ns/property#'";
const TITLE: &str = "<dc:title><rdf:Alt><rdf:li xml:lang='x-default'>Rechnung</rdf:li></rdf:Alt></dc:title>";

fn rdf(content: &str) -> String {
    format!("<rdf:RDF {NAMESPACES}>{content}</rdf:RDF>")
}

/// Vollständige Metadaten mit diesem Inhalt.
fn packet(content: &str) -> String {
    let (head, tail) = ("<?xpacket begin='\u{feff}' id='W5M0MpCehiHzreSzNTczkc9d'?>", "<?xpacket end='w'?>");
    format!("{head}<x:xmpmeta xmlns:x='adobe:ns:meta/'>{}</x:xmpmeta>{tail}", rdf(content))
}

fn about(properties: &str) -> String {
    format!("<rdf:Description rdf:about=''>{properties}</rdf:Description>")
}

/// Was der Prüfkern in diesen Metadaten findet, je Objekt eine Zeile.
fn objects(name: &str, xmp: &[u8]) -> Vec<String> {
    let pdf = Pdf::new()
        .object(1, "<</Type /Catalog /Pages 2 0 R /Metadata 4 0 R>>")
        .stream(4, "/Type /Metadata /Subtype /XML", xmp)
        .build();
    let trace = describe(name, &pdf);
    let lines = trace.lines().filter_map(|line| {
        let line = line.strip_prefix("root/document[0]/metadata[0](4 0 obj PDMetadata)/")?;
        (!line.starts_with("stream")).then(|| line.into())
    });
    lines.collect()
}

fn found(name: &str, xmp: &[u8]) -> String {
    outline(objects(name, xmp).iter().map(String::as_str), |_| String::new())
}

/// Unterschiede zwischen zwei Ergebnissen: je Objekt die Eigenschaften, die sich ändern.
fn changes(before: &[String], after: &[String]) -> String {
    let find =
        |lines: &[String], place: &str| lines.iter().find(|line| line.split('\t').next() == Some(place)).cloned();
    let mut text = String::new();
    for line in before {
        let (place, properties) = line.split_once('\t').unwrap();
        let name = place.rsplit_once("]/").map_or(place, |(_, name)| name);
        match find(after, place) {
            None => text += &format!("- {name}\n"),
            Some(other) if other == *line => {}
            Some(other) => {
                let pairs = properties.split('\t').zip(other.split('\t').skip(1)).filter(|(a, b)| a != b);
                let pairs: Vec<_> = pairs.map(|(a, b)| format!("{a} -> {}", b.split_once('=').unwrap().1)).collect();
                text += &format!("{name}: {}\n", pairs.join(", "));
            }
        }
    }
    for line in after.iter().filter(|line| find(before, line.split('\t').next().unwrap()).is_none()) {
        text += &format!("+ {line}\n");
    }
    text
}

#[test]
fn findet_was_verapdf_findet() {
    let id = "<pdfaid:part>3</pdfaid:part><pdfaid:conformance>B</pdfaid:conformance>";
    let wide = |text: &str, big: bool| -> Vec<u8> {
        text.encode_utf16().flat_map(|unit| if big { unit.to_be_bytes() } else { unit.to_le_bytes() }).collect()
    };
    let wider = |text: &str, big: bool| -> Vec<u8> {
        text.chars().flat_map(|c| if big { u32::from(c).to_be_bytes() } else { u32::from(c).to_le_bytes() }).collect()
    };
    let label = packet(&about("<xmp:Label>x</xmp:Label>"));
    let head = |head: &str| format!("{head}{}", rdf("")).into_bytes();
    let property = |text: &str| packet(&about(text)).into_bytes();
    let raw = |text: &str| packet(text).into_bytes();
    let mut old = property("<xmp:Label>Gr@n</xmp:Label>");
    let at = old.iter().position(|&b| b == b'@').unwrap();
    old[at] = 0xFC;
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("leer", Vec::new()),
        ("kein XML", b"%PDF".to_vec()),
        ("nicht geschlossen", b"<a>".to_vec()),
        ("kein RDF", b"<a/>".to_vec()),
        ("RDF in anderem Namensraum", b"<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax'/>".to_vec()),
        ("RDF ohne Inhalt", raw("")),
        ("RDF tiefer im XML", format!("<a><b>{}</b></a>", rdf("")).into_bytes()),
        (
            "nur der Inhalt von xmpmeta zählt",
            format!("<a><x:xmpmeta xmlns:x='adobe:ns:meta/'/>{}</a>", rdf("")).into_bytes(),
        ),
        ("alter Name xapmeta", format!("<x:xapmeta xmlns:x='adobe:ns:meta/'>{}</x:xapmeta>", rdf("")).into_bytes()),
        // Kodierung
        ("UTF-8 mit Kennung", [b"\xEF\xBB\xBF", label.as_bytes()].concat()),
        ("UTF-16BE", wide(&label, true)),
        ("UTF-16BE mit Kennung", wide(&format!("\u{feff}{label}"), true)),
        ("UTF-16LE", wide(&label, false)),
        ("UTF-16LE mit Kennung", wide(&format!("\u{feff}{label}"), false)),
        ("UTF-32BE", wider(&label, true)),
        ("UTF-32BE mit Kennung", wider(&format!("\u{feff}{label}"), true)),
        ("UTF-32LE", wider(&label, false)),
        ("UTF-32LE mit Kennung", wider(&format!("\u{feff}{label}"), false)),
        ("Windows-1252", old),
        ("Kodierung in der Deklaration zählt nicht", head("<?xml version='1.0' encoding='ISO-8859-1'?>")),
        ("Steuerzeichen", property("<xmp:Label>a\u{1}b&#2;c&#x3;d&#65;</xmp:Label>")),
        ("Nullen hinter dem Ende", format!("{label}\n\0\0").into_bytes()),
        // Kopf
        ("bytes und encoding im Kopf", head("<?xpacket begin='' bytes='99' encoding = \"UTF-8\"?>")),
        ("bytes und encoding leer", head("<?xpacket begin='' bytes='' encoding=''?>")),
        ("Anführungszeichen passen nicht", head("<?xpacket begin='' bytes='1\" encoding='y'?>")),
        ("der letzte Kopf zählt", head("<?xpacket bytes='1' encoding='a'?><?xpacket encoding='b'?>")),
        // Kennung als PDF/A
        ("Kennung", property(id)),
        ("Kennung als Attribute", raw("<rdf:Description rdf:about='' pdfaid:part='3' pdfaid:conformance='B'/>")),
        ("Kennung mit anderem Präfix", String::from_utf8(property(id)).unwrap().replace("pdfaid", "a").into_bytes()),
        ("Kennung nur amd", property("<pdfaid:amd>x</pdfaid:amd>")),
        ("Kennung nur corr", property("<pdfaid:corr>x</pdfaid:corr>")),
        ("Kennung mit fremdem Eintrag", property("<pdfaid:rev>2020</pdfaid:rev>")),
        ("Kennung mit krummen Werten", property("<pdfaid:part>drei</pdfaid:part><pdfaid:conformance/>")),
        (
            "Kennung negativ",
            property("<pdfaid:part>-3</pdfaid:part><pdfaid:conformance><rdf:Bag/></pdfaid:conformance>"),
        ),
        // Werte
        ("Sprachen", property(TITLE)),
        ("Sprachen ohne Angabe", property("<dc:title>Rechnung</dc:title>")),
        ("alter Namensraum von Dublin Core", property("<d:format xmlns:d='http://purl.org/dc/1.1/'>a/b</d:format>")),
        ("unbekannte Eigenschaft", property("<xmp:Farbe>rot</xmp:Farbe><q:x>1</q:x>")),
        ("nach Namensräumen geordnet", property("<xmp:Label>a</xmp:Label><q:x/><xmp:Rating>1</xmp:Rating>")),
        (
            "Struktur",
            property(
                "<tpg:MaxPageSize rdf:parseType='Resource' xmlns:d='http://ns.adobe.com/xap/1.0/sType/Dimensions#'><d:w>1.5</d:w><d:unit>mm</d:unit></tpg:MaxPageSize>",
            ),
        ),
        (
            "Struktur mit falschem Feld",
            property(
                "<tpg:MaxPageSize rdf:parseType='Resource' xmlns:d='http://ns.adobe.com/xap/1.0/sType/Dimensions#'><d:w>breit</d:w></tpg:MaxPageSize>",
            ),
        ),
        // Schreibweisen für dasselbe
        ("Wert in resource", property("<xmp:BaseURL rdf:resource='a'/>")),
        ("Wert in value", property("<xmp:Rating rdf:value='1' q:b='2'/>")),
        ("Wert in resource und value", property("<xmp:Rating rdf:resource='a' rdf:value='1'/>")),
        ("Wert als Struktur mit value", property("<xmp:Rating><rdf:Description rdf:value='1' q:b='2'/></xmp:Rating>")),
        (
            "Wert mit Angaben",
            property("<xmp:Rating rdf:parseType='Resource'><rdf:value>1</rdf:value><q:b>2</q:b></xmp:Rating>"),
        ),
        ("Wert mit Datentyp", property("<xmp:Label rdf:datatype='a'>x</xmp:Label>")),
        ("Wert mit Kommentar", property("<xmp:Label>a<!-- b -->c</xmp:Label>")),
        ("Knoten mit eigenem Namen", property("<q:s><q:Art><q:a>1</q:a></q:Art></q:s>")),
        ("nodeID", property("<xmp:Label rdf:nodeID='b'/>")),
        (
            "Rest eines alten Programms",
            property("<iX:changes xmlns:iX='a'><rdf:Bag/></iX:changes><xmp:Label>x</xmp:Label>"),
        ),
        ("breites Leerzeichen dazwischen", property("\u{2003}<xmp:Label>x</xmp:Label>")),
        // Falsches RDF
        ("Text dazwischen", property("Text")),
        ("geschütztes Leerzeichen dazwischen", property("\u{a0}<xmp:Label>x</xmp:Label>")),
        ("CDATA", property("<xmp:Label><![CDATA[x]]></xmp:Label>")),
        ("Anweisung im RDF", property("<?a b?>")),
        ("etwas anderes als Beschreibungen", raw("<rdf:li>x</rdf:li>")),
        ("Beschreibung in der Beschreibung", property("<rdf:Description/>")),
        ("zwei verschiedene Dokumente", raw("<rdf:Description rdf:about='a'/><rdf:Description rdf:about='b'/>")),
        (
            "dasselbe Dokument, einmal ohne Namen",
            raw("<rdf:Description rdf:about='a'/><rdf:Description rdf:about=''/><rdf:Description about='a'/>"),
        ),
        ("aboutEach", raw("<rdf:Description rdf:aboutEach='a'/>")),
        ("about und ID", raw("<rdf:Description rdf:about='' rdf:ID='a'/>")),
        ("rdf:about als Eigenschaft", property("<rdf:about>x</rdf:about>")),
        ("Eigenschaft zweimal", property("<xmp:Label>a</xmp:Label><xmp:Label>a</xmp:Label>")),
        ("Attribut ohne Namensraum", raw("<rdf:Description rdf:about='' x='1'/>")),
        ("Element ohne Namensraum", property("<x>1</x>")),
        ("Attribut und Inhalt", property("<xmp:Label q:a='1'>x</xmp:Label>")),
        ("zwei Knoten", property("<dc:subject><rdf:Bag/><rdf:Bag/></dc:subject>")),
        ("resource und nodeID", property("<xmp:Label rdf:resource='a' rdf:nodeID='b'/>")),
        ("unbekanntes parseType", property("<xmp:Label rdf:parseType='Literal'>x</xmp:Label>")),
        ("value außerhalb einer Struktur", property("<rdf:value>x</rdf:value>")),
        ("Eintrag außerhalb einer Liste", property("<rdf:li>x</rdf:li>")),
        (
            "Sprache zweimal",
            property(
                "<xmp:Label rdf:parseType='Resource' xml:lang='de'><rdf:value xml:lang='en'>x</rdf:value></xmp:Label>",
            ),
        ),
        // Erweiterungsschemata
        (
            "bekannte Eigenschaft anders erklärt",
            property(
                "<dc:format>1</dc:format><pdfaExtension:schemas><rdf:Bag><rdf:li rdf:parseType='Resource'><pdfaSchema:namespaceURI>http://purl.org/dc/elements/1.1/</pdfaSchema:namespaceURI><pdfaSchema:property><rdf:Seq><rdf:li rdf:parseType='Resource'><pdfaProperty:name>format</pdfaProperty:name><pdfaProperty:valueType>Integer</pdfaProperty:valueType></rdf:li></rdf:Seq></pdfaSchema:property></rdf:li></rdf:Bag></pdfaExtension:schemas>",
            ),
        ),
        ("Schemata leer", property("<pdfaExtension:schemas/>")),
        ("Schemata als Seq", property("<pdfaExtension:schemas><rdf:Seq><rdf:li/></rdf:Seq></pdfaExtension:schemas>")),
        (
            "Schema ohne Namensraum",
            property(
                "<pdfaExtension:schemas><rdf:Bag><rdf:li rdf:parseType='Resource'><pdfaSchema:prefix>b</pdfaSchema:prefix><q:x/></rdf:li></rdf:Bag></pdfaExtension:schemas>",
            ),
        ),
    ];
    let text: String = cases.iter().map(|(name, xmp)| format!("== {name}\n{}", found(name, xmp))).collect();
    compare("tests/pdfa/metadaten.txt", &text);
}

/// Prüft Werte daraufhin, ob sie zu einem Typ passen, und nennt die passenden. `values` sind Name und Element;
/// darin steht `*` für den Namen der Eigenschaft.
fn accepted(kind: &str, values: &[(&str, &str)]) -> String {
    let resource = |content: String| format!("<rdf:li rdf:parseType='Resource'>{content}</rdf:li>");
    let declared = (0..values.len()).map(|i| {
        let name = format!("<pdfaProperty:name>w{i}</pdfaProperty:name>");
        resource(format!("{name}<pdfaProperty:valueType>{kind}</pdfaProperty:valueType>"))
    });
    let schema = resource(format!(
        "<pdfaSchema:namespaceURI>http://beispiel/</pdfaSchema:namespaceURI><pdfaSchema:property><rdf:Seq>{}</rdf:Seq>\
         </pdfaSchema:property>",
        declared.collect::<String>()
    ));
    let used: String = values.iter().enumerate().map(|(i, (_, xml))| xml.replace('*', &format!("b:w{i}"))).collect();
    let schemas = format!("<pdfaExtension:schemas><rdf:Bag>{schema}</rdf:Bag></pdfaExtension:schemas>");
    let found = found(&format!("Typ {}", kind.replace('/', "-")), packet(&about(&(schemas + &used))).as_bytes());
    let fits = |i: usize| {
        let line = found.lines().find(|line| line.contains(&format!("(http://beispiel/ - b:w{i})"))).unwrap();
        line.contains(" +isValueTypeCorrect")
    };
    let fitting = (0..values.len()).filter(|&i| fits(i)).map(|i| format!(" {}", values[i].0));
    format!("{kind}:{}\n", fitting.collect::<String>())
}

#[test]
fn werte_passen_zum_typ_wie_bei_verapdf() {
    let texts = [
        "",
        " ",
        "x",
        "a\nb",
        "0",
        "-1",
        "+1",
        " 1",
        "01",
        "--1",
        "99999999999999999999",
        "1.5",
        "+1.5",
        ".5",
        "5.",
        ".",
        "1e5",
        "1,5",
        "True",
        "False",
        "true",
        " True",
        "2020",
        "-2020",
        "2020-01",
        "2020-1-1",
        "2020-13-41",
        "2020-01-01T10",
        "2020-01-01T10Z",
        "2020-01-01T10:20",
        "2020-01-01T10:20:30",
        "2020-01-01T10:20:30.5Z",
        "2020-01-01T10:20:30+01:00",
        "2020-01-01T10:20:30+01",
        "2020-01-01T10:20:30.",
        "2020-01-01 10:20",
        "2020-01-01Z",
        "2020-",
        "T10:20",
        "10:20",
        "a/b",
        "a/b/c",
        "a/",
        "text/xml; charset=x",
        "a.b+c/d_e-f",
        "ä/b",
        "51,30.5N",
        "51,30,15N",
        "51,30",
        "51.5N",
        "999,99W",
        "1234,30N",
        "51,30.5n",
        "1/2",
        "http://a b",
    ];
    let texts = texts.map(|text| (format!("{text:?}"), format!("<*>{text}</*>")));
    let texts: Vec<_> = texts.iter().map(|(name, xml)| (name.as_str(), xml.as_str())).collect();
    let list = |order: &str, items: &str| format!("<*><rdf:{order}>{items}</rdf:{order}></*>");
    let shapes = [
        ("x", "<*>x</*>".into()),
        ("7", "<*>7</*>".into()),
        ("Struktur[]", "<* rdf:parseType='Resource'/>".into()),
        ("Struktur[fremd]", "<* rdf:parseType='Resource'><q:a>x</q:a></*>".into()),
        ("Struktur[w=1.5]", "<* xmlns:d='http://ns.adobe.com/xap/1.0/sType/Dimensions#' d:w='1.5'/>".into()),
        ("Struktur[w=x]", "<* xmlns:d='http://ns.adobe.com/xap/1.0/sType/Dimensions#' d:w='x'/>".into()),
        ("Bag[]", list("Bag", "")),
        ("Bag[x]", list("Bag", "<rdf:li>x</rdf:li>")),
        ("Bag[7]", list("Bag", "<rdf:li>7</rdf:li>")),
        ("Bag[7,x]", list("Bag", "<rdf:li>7</rdf:li><rdf:li>x</rdf:li>")),
        ("Bag[Bag[7]]", list("Bag", "<rdf:li><rdf:Bag><rdf:li>7</rdf:li></rdf:Bag></rdf:li>")),
        ("Bag[Seq[7]]", list("Bag", "<rdf:li><rdf:Seq><rdf:li>7</rdf:li></rdf:Seq></rdf:li>")),
        ("Bag[Struktur[]]", list("Bag", "<rdf:li rdf:parseType='Resource'/>")),
        ("Seq[]", list("Seq", "")),
        ("Seq[x]", list("Seq", "<rdf:li>x</rdf:li>")),
        ("Seq[7]", list("Seq", "<rdf:li>7</rdf:li>")),
        ("Alt[]", list("Alt", "")),
        ("Alt[7]", list("Alt", "<rdf:li>7</rdf:li>")),
        ("Alt[de:x]", list("Alt", "<rdf:li xml:lang='de'>x</rdf:li>")),
        ("Alt[7,de:x]", list("Alt", "<rdf:li>7</rdf:li><rdf:li xml:lang='de'>x</rdf:li>")),
    ];
    let shapes: Vec<_> = shapes.iter().map(|(name, xml): &(_, String)| (*name, xml.as_str())).collect();
    let mut text = String::new();
    for kind in ["Text", "integer", "REAL", "boolean", "date", "MIMEType", "GPSCoordinate"] {
        text += &accepted(kind, &texts);
    }
    text.push('\n');
    for kind in [
        "integer",
        "dimensions",
        "Dimensions",
        "marker",
        "oecf/sfr",
        "bag",
        "bag integer",
        "seq",
        "seq  integer",
        "alt integer",
        "lang alt",
        "bag bag integer",
        "bag seq integer",
        "bag dimensions",
        "bag lang alt",
        "closed Choice of integer",
        "open choice of bag integer",
        "Choice",
        "bag choice of integer",
        " integer ",
        "unbekannt",
        "bag unbekannt",
    ] {
        text += &accepted(kind, &shapes);
    }
    compare("tests/pdfa/werte.txt", &text);
}

#[test]
fn erweiterungen_wie_bei_verapdf() {
    let base = std::fs::read_to_string("tests/pdfa/erweiterung.xmp").unwrap();
    let whole = objects("Erweiterung", base.as_bytes());
    let list = "<rdf:Seq><rdf:li>x</rdf:li></rdf:Seq>";
    let mut text = format!("== Beispiel\n{}", outline(whole.iter().map(String::as_str), |_| String::new()));
    for (name, from, to) in [
        ("Schemata als Alt", "rdf:Bag", "rdf:Alt"),
        ("anderes Präfix", "pdfaField", "f"),
        ("Schema mit fremdem Feld", "<pdfaSchema:schema>", "<pdfaSchema:foo/><q:bar/><pdfaSchema:schema>"),
        ("Schema mit Liste statt Text", "Beispiel<", &format!("{list}<")),
        ("Schema ohne Präfix", "<pdfaSchema:prefix>b</pdfaSchema:prefix>", ""),
        ("Schema für einen anderen Namensraum", "http://beispiel/</pdfaSchema", "http://anders/</pdfaSchema"),
        ("Schema mit Leerraum am Namensraum", "http://beispiel/</pdfaSchema", " http://beispiel/</pdfaSchema"),
        ("Listen als Bag", "rdf:Seq", "rdf:Bag"),
        ("Name als Liste", ">Zahl<", &format!(">{list}<")),
        ("Name fehlt", "<pdfaProperty:name>Zahl</pdfaProperty:name>", ""),
        ("Typ fehlt", "<pdfaProperty:valueType>Integer</pdfaProperty:valueType>", ""),
        ("Typ unbekannt", "Integer</pdfaProperty", "Ganzzahl</pdfaProperty"),
        ("Typ klein geschrieben", "Mass</pdfaProperty", "mass</pdfaProperty"),
        ("Typ mit Auswahl", "Mass</pdfaProperty", "closed Choice of Mass</pdfaProperty"),
        ("Typ als Liste", "Mass</pdfaProperty", "bag Mass</pdfaProperty"),
        ("Kategorie falsch geschrieben", "external<", "External<"),
        ("Kategorie mit Leerzeichen", "external<", " external<"),
        ("Kategorie als Liste", "external<", &format!("{list}<")),
        ("Kategorie fehlt", "<pdfaProperty:category>external</pdfaProperty:category>", ""),
        ("Beschreibung als Liste", "Eine Zahl<", &format!("{list}<")),
        ("Eigenschaft mit fremdem Feld", "<pdfaProperty:name>Zahl", "<q:foo/><pdfaProperty:name>Zahl"),
        ("Eigener Typ mit anderem Namensraum", "http://mass/</pdfaType", "http://anders/</pdfaType"),
        ("Eigener Typ ohne Namensraum", "<pdfaType:namespaceURI>http://mass/</pdfaType:namespaceURI>", ""),
        ("Eigener Typ ohne Namen", "<pdfaType:type>Mass</pdfaType:type>", ""),
        ("Eigener Typ mit bekanntem Namen", "Mass</pdfa", "Text</pdfa"),
        ("Eigener Typ mit Liste statt Text", "Zahl mit Einheit<", &format!("{list}<")),
        ("Eigener Typ mit fremdem Feld", "<pdfaType:type>", "<pdfaType:foo/><pdfaType:type>"),
        ("Eigener Typ ohne Felder", "pdfaType:field", "pdfaType:foo"),
        ("Feld mit falschem Typ", "Text</pdfaField", "Integer</pdfaField"),
        ("Feld mit unbekanntem Typ", "Text</pdfaField", "Wort</pdfaField"),
        ("Feld mit dem Typ, zu dem es gehört", "Text</pdfaField", "Mass</pdfaField"),
        ("Feld ohne Namen", "<pdfaField:name>Einheit</pdfaField:name>", ""),
        ("Feld mit Liste statt Text", "Die Einheit<", &format!("{list}<")),
        ("Wert falsch", "<b:Zahl>7", "<b:Zahl>sieben"),
        ("Wert mit unbekanntem Feld", "<m:Einheit>", "<m:Farbe/><m:Einheit>"),
        ("Wert ohne Felder", "<m:Wert>3</m:Wert>\n        <m:Einheit>mm</m:Einheit>", ""),
        (
            "Wert als Text",
            "<b:Rand rdf:parseType=\"Resource\">\n        <m:Wert>3</m:Wert>\n        <m:Einheit>mm</m:Einheit>",
            "<b:Rand>3",
        ),
    ] {
        assert!(base.contains(from), "{name}");
        text += &format!("== {name}\n{}", changes(&whole, &objects(name, base.replace(from, to).as_bytes())));
    }
    compare("tests/pdfa/erweiterung.txt", &text);
}

/// Auch einzelne Seiten, Bilder usw. dürfen Metadaten haben. Was die des Dokuments erklären, gilt dort mit.
#[test]
fn metadaten_einer_seite_wie_bei_verapdf() {
    let own = std::fs::read_to_string("tests/pdfa/erweiterung.xmp").unwrap();
    let used = packet(&about(
        "<b:Zahl>7</b:Zahl><b:Rand>3</b:Rand><xmp:Label>x</xmp:Label><q:unbekannt/><pdfaid:part>2</pdfaid:part>",
    ));
    let marked = "/Type /Metadata /Subtype /XML";
    let mut text = String::new();
    for (name, main, page, entries) in [
        ("Dokument erklärt, Seite benutzt", Some(own.as_str()), used.as_str(), marked),
        ("Seite erklärt selbst", None, own.as_str(), marked),
        ("Seite erklärt, was die Metadaten des Dokuments benutzen", Some(used.as_str()), own.as_str(), marked),
        ("Metadaten des Dokuments kaputt", Some("<a>"), used.as_str(), marked),
        ("Metadaten der Seite kaputt", Some(own.as_str()), "<a>", marked),
        ("nicht als Metadaten gekennzeichnet", None, used.as_str(), "/Type /Metadata"),
    ] {
        let catalog = format!("<</Type /Catalog /Pages 2 0 R {}>>", main.map_or("", |_| "/Metadata 4 0 R"));
        let pdf = Pdf::new()
            .object(1, &catalog)
            .object(3, "<</Type /Page /Parent 2 0 R /Metadata 5 0 R>>")
            .stream(4, marked, main.unwrap_or_default().as_bytes())
            .stream(5, entries, page.as_bytes())
            .build();
        let trace = describe(name, &pdf);
        let lines = trace.lines().filter(|line| line.contains("/XMPPackage[0]") && !line.contains("ExtensionSchema"));
        text += &format!("== {name}\n{}", outline(lines, |_| String::new()));
    }
    compare("tests/pdfa/metadaten-seite.txt", &text);
}
