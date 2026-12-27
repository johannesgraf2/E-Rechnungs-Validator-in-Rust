//! Prüft, was der Prüfkern in einem PDF findet und wie er die Regeln eines Profils darauf anwendet.

mod gemeinsam;

use gemeinsam::{Pdf, compare, describe, outline, profile, tables};
use pruefkern::LoadError;
use pruefkern::pdf::{File, latin1};
use pruefkern::pdfa::{Outcome, Profile, check, trace};

/// Name der Sonde, aus der eine Seite stammt (siehe `tests/pdfa/README.md`).
fn probe(file: &File, step: &str) -> Option<String> {
    let number = step.strip_prefix("pages[")?.split_once('(')?.1.split(' ').next()?.parse().ok()?;
    let page = file.objects().find(|object| object.key.number == number)?.object.dict()?;
    file.get(file.dict(page, "Parent")?, "Sonde").string().map(latin1)
}

/// Beschreibt die Zeile aus [`describe`] ein Objekt, das mehr ist als eine Zahl, ein Name oder ein Text?
fn is_notable(line: &str) -> bool {
    let kind = line.split('\t').nth(1).unwrap();
    !matches!(kind, "CosInteger" | "CosReal" | "CosName" | "CosString") && !line.starts_with("root/indirectObjects")
}

/// Einzelne Zahlen, Namen und Texte zeigt nur das Beispiel `datei`.
#[test]
fn findet_was_verapdf_findet() {
    let fonts = ["schriften-1", "schriften-2", "schriften-3", "schriften-4", "schriften-5"];
    for name in ["datei", "dokument", "texte", "inhalt", "farben", "hilfsmittel", "muster"].into_iter().chain(fonts) {
        let data = std::fs::read(format!("tests/pdfa/{name}.pdf")).unwrap();
        let file = File::open(&data).unwrap();
        let trace = describe(name, &data);
        let lines = trace.lines().filter(|line| name == "datei" || is_notable(line));
        let have = outline(lines, |step| probe(&file, step).map_or(String::new(), |name| format!(" aus {name}")));
        compare(&format!("tests/pdfa/{name}.txt"), &have);
    }
}

#[test]
fn findet_anweisungen_farben_und_raster_wie_verapdf() {
    let content = "1 i 0 0 m 1 2 3 4 5 6 c 1 2 3 4 v 1 2 3 4 y S /R gs \
                   BT /T 9 Tf 1 Tc 2 Tw 90 Tz 11 TL 3 Ts 1 2 Td 3 4 TD [(a) -20 (b)] TJ (c) ' 5 6 (d) \" ET \
                   /N cs 0.1 0.2 0.3 scn /A cs 0 0 1 1 re f /B cs 0 0 1 1 re f /C cs 0 0 1 1 re f /X cs 0 0 1 1 re f \
                   /I Do BI /W 1 /H 1 /BPC 8 /CS /G /F [/AHx /RL] ID 00> EI";
    let page = "/Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 4 0 R /Resources <</Font <</T 5 0 R>> \
                /ExtGState <</R <</HT 6 0 R>>>> /XObject <</I 9 0 R>> /ColorSpace <</N 7 0 R \
                /A [/Separation /Eins /DeviceGray 11 0 R] /B [/Separation /Eins /DeviceGray 12 0 R] \
                /C [/Separation /Eins /DeviceGray 13 0 R] /X [/Separation /Eins /DeviceRGB 11 0 R]>>>>";
    let function = "/FunctionType 4 /Domain [0 1] /Range [0 1]";
    let data = Pdf::new()
        .object(3, &format!("<<{page}>>"))
        .stream(4, "", content.as_bytes())
        // Zeichen, die keine eigene Farbe mitbringen
        .object(
            5,
            "<</Type /Font /Subtype /Type3 /FontBBox [0 0 9 9] /FontMatrix [0.1 0 0 0.1 0 0] /FirstChar 97 /LastChar 98 \
             /Widths [3 4] /Encoding <</Differences [97 /a /b]>> /CharProcs <</a 14 0 R /b 15 0 R>> \
             /Resources <</XObject <</I 9 0 R>>>>>>",
        )
        .object(
            6,
            "<</Type /Halftone /HalftoneType 5 /HalftoneName (Raster) /Default <</HalftoneType 1 /TransferFunction \
             /Identity>> /Eins <</HalftoneType 1 /TransferFunction 11 0 R>> /Zwei 16 0 R>>",
        )
        .object(
            7,
            "[/DeviceN [/Eins /Cyan /Drei] /DeviceCMYK 11 0 R <</Subtype /NChannel /Colorants <</Eins [/Separation \
             /Eins /DeviceGray 12 0 R]>> /Process <</ColorSpace /DeviceCMYK /Components [/Cyan /Magenta]>>>>]",
        )
        .stream(9, "/Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Alternates [<</Image \
                    10 0 R /DefaultForPrinting true>> 1]", b"0")
        .stream(10, "/Subtype /Image /Width 1 /Height 1 /BitsPerComponent 1 /ImageMask true", b"0")
        .stream(11, function, b"{}")
        .stream(12, function, b"{}")
        .stream(13, function, b"{1 exch sub}")
        .stream(14, "", b"3 0 0 0 9 9 d1 /I Do 1 0 0 rg 0 0 1 1 re f")
        .stream(15, "", b"4 0 d0 1 0 0 rg 0 0 1 1 re f")
        .stream(16, "/HalftoneType 6 /Width 1 /Height 1", b"0")
        .build();
    let trace = describe("anweisungen", &data);
    let lines = trace.lines().filter(|line| line.starts_with("root/document[0]/pages[0]") && is_notable(line));
    compare("tests/pdfa/anweisungen.txt", &outline(lines, |_| String::new()));
}

/// Eigenschaft `name` des ersten Objekts der Art `kind`.
fn property(data: &[u8], kind: &str, name: &str) -> String {
    let trace = trace(&File::open(data).unwrap(), &profile(), &tables()).unwrap();
    let mut line = trace.lines().find(|line| line.split('\t').nth(1) == Some(kind)).unwrap().split('\t');
    line.find_map(|property| property.strip_prefix(name)?.strip_prefix('=')).unwrap().to_string()
}

#[test]
fn deutet_werte_der_falschen_art_wie_verapdf() {
    let numbers = Pdf::new().object(5, "null").object(6, "true");
    for (value, needs_rendering, requirements) in [
        ("null", "false", "null"),
        ("true", "true", "null"),
        ("6 0 R", "true", "null"),
        // Ein Verweis auf `null` oder ins Leere ist etwas anderes als `null`.
        ("5 0 R", "null", "null"),
        ("99 0 R", "null", "null"),
        ("1", "null", "null"),
        ("[]", "null", "\"vorhanden\""),
        ("<<>>", "null", "null"),
    ] {
        let catalog = format!("<</Type /Catalog /Pages 2 0 R /NeedsRendering {value} /Requirements {value}>>");
        let data = numbers.clone().object(1, &catalog).build();
        let have = ["NeedsRendering", "Requirements"].map(|name| property(&data, "CosDocument", name));
        assert_eq!(have, [needs_rendering, requirements], "{value}");
    }
    for (value, file, filter) in [
        ("null", false, false),
        ("99 0 R", false, false),
        ("5", true, false),
        ("(x)", true, false),
        ("/Fl", true, true),
        ("[]", true, true),
    ] {
        let data = Pdf::new().stream(4, &format!("/F {value} /FFilter {value}"), b"").build();
        let have = ["F", "FFilter"].map(|name| property(&data, "CosStream", name) != "null");
        assert_eq!(have, [file, filter], "{value}");
    }
}

#[test]
fn unbekannte_art_text_zu_zeigen() {
    let page = "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font <</F 5 0 R>>>>>>";
    let file = Pdf::new().object(3, page).object(5, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>");
    // veraPDF rechnet mit 32 Bit und nimmt statt Unbekanntem 0.
    for (mode, meant) in [("3", "3"), ("7", "7"), ("8", "0"), ("-1", "0"), ("4294967299", "3")] {
        let data = file.clone().stream(4, "", format!("BT /F 9 Tf {mode} Tr (a) Tj ET").as_bytes()).build();
        assert_eq!(property(&data, "PDType1Font", "renderingMode"), meant, "{mode}");
    }
}

/// Dieselbe Datei zählt einmal, auch wenn sie unter mehreren Namen steht.
#[test]
fn eingebettete_dateien_zaehlen_nur_unter_ihren_namen() {
    for (entries, count) in [
        ("/F 6 0 R", 1),
        ("/UF 6 0 R /DOS 7 0 R /Mac 8 0 R /Unix 9 0 R", 4),
        ("/UF 6 0 R /DOS 6 0 R /Mac 7 0 R /Unix 6 0 R", 2),
        ("/f 6 0 R /Desc 6 0 R", 0),
        ("/F 5 0 R /UF null", 0),
    ] {
        let data = Pdf::new()
            .object(1, "<</Type /Catalog /Pages 2 0 R /Names <</EmbeddedFiles <</Names [(a) 5 0 R]>>>>>>")
            .object(5, &format!("<</F (a) /EF <<{entries}>>>>"))
            .stream(6, "/Type /EmbeddedFile", b"")
            .stream(7, "/Type /EmbeddedFile", b"")
            .stream(8, "/Type /EmbeddedFile", b"")
            .stream(9, "/Type /EmbeddedFile", b"")
            .build();
        let trace = trace(&File::open(&data).unwrap(), &profile(), &tables()).unwrap();
        let have = trace.lines().filter(|line| line.split('\t').nth(1) == Some("EmbeddedFile")).count();
        assert_eq!(have, count, "{entries}");
    }
}

/// Nur bei Lesezeichen darf eine Aktion auch das Wörterbuch eines Datenstroms sein.
#[test]
fn aktionen_als_datenstrom() {
    let page = "<</Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Annots [7 0 R] /AA <</O 8 0 R>>>>";
    let file = Pdf::new()
        .object(1, "<</Type /Catalog /Pages 2 0 R /Outlines 5 0 R /OpenAction 8 0 R>>")
        .object(3, page)
        .object(5, "<</First 6 0 R /Last 6 0 R>>")
        .object(6, "<</Title (x) /Parent 5 0 R /A 8 0 R>>")
        .object(7, "<</Type /Annot /Subtype /Link /Rect [0 0 1 1] /A 8 0 R>>");
    let actions = |file: Pdf| {
        let data = file.build();
        let trace = trace(&File::open(&data).unwrap(), &profile(), &tables()).unwrap();
        let places =
            trace.lines().filter_map(|line| line.split_once("\tPDAction\t").map(|(place, _)| place.to_string()));
        places.collect::<Vec<_>>()
    };
    let outline = "root/document[0]/Outlines[0](outline 6 0)/A[0](8 0 obj PDAction)";
    assert_eq!(actions(file.clone().stream(8, "/S /Launch", b"")), [outline]);
    // Dasselbe Objekt zählt nur dort, wo es zuerst vorkommt.
    let page = "root/document[0]/pages[0](3 0 obj PDPage)/AA[0]/Actions[0](8 0 obj PDAction)";
    assert_eq!(actions(file.object(8, "<</S /Launch>>")), [page]);
}

#[test]
fn ausgabeprofile_zaehlen_nur_als_verweis() {
    for (first, second, same, profiles) in [
        ("5 0 R", "5 0 R", "true", "5 0"),
        ("5 0 R", "6 0 R", "false", "5 0,6 0"),
        ("6 0 R", "null", "true", "6 0"),
        ("(x)", "6 0 R", "true", "6 0"),
        // Ein Verweis zählt auch, wenn er ins Leere geht.
        ("5 0 R", "99 0 R", "false", "5 0,99 0"),
    ] {
        let intents = [first, second].map(|profile| format!("<</S /GTS_PDFA1 /DestOutputProfile {profile}>>")).concat();
        let data = Pdf::new()
            .object(1, &format!("<</Type /Catalog /Pages 2 0 R /OutputIntents [{intents}]>>"))
            .stream(5, "/N 3", b"")
            .stream(6, "/N 4", b"")
            .build();
        let have =
            ["sameOutputProfileIndirect", "outputProfileIndirects"].map(|name| property(&data, "OutputIntents", name));
        assert_eq!(have, [same.to_string(), format!("\"{profiles}\"")], "{first} {second}");
    }
}

fn run(data: &[u8]) -> Result<Outcome, LoadError> {
    check(&File::open(data).unwrap(), &profile(), &tables())
}

#[test]
fn zaehlt_alles_und_nennt_nur_die_ersten_verstoesse() {
    let outcome = run(&Pdf::new()
        .object(3, "<</Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R>>")
        .stream(4, "", "q ".repeat(130).as_bytes())
        .build())
    .unwrap();
    assert_eq!((outcome.tallies[0].passed, outcome.tallies[0].failed), (28, 102));
    let failures: Vec<_> = outcome.failures.iter().filter(|failure| failure.rule == 0).collect();
    assert_eq!(failures.len(), 100);
    assert_eq!(failures[0].message, "Tiefe 29 statt höchstens 28");
    let place = "root/document[0]/pages[0](3 0 obj PDPage)/contentStream[0](4 0 obj PDContentStream)/operators[28]";
    assert_eq!(failures[0].place, place);
}

/// Verstöße als `Regel: Ort: Meldung`.
fn failures(outcome: &Outcome) -> Vec<String> {
    outcome.failures.iter().map(|f| format!("{}: {}: {}", f.rule, f.place, f.message)).collect()
}

#[test]
fn regeln_merken_sich_werte_und_warten_bis_zum_ende() {
    let page = "<</Type /Page /Parent 2 0 R /MediaBox [0 0 200 100.5]>>";
    let outcome = run(&Pdf::new()
        .object(
            1,
            "<</Type /Catalog /Pages 2 0 R /AF [6 0 R] \
             /Names <</EmbeddedFiles <</Names [(a) 5 0 R (b) 6 0 R]>> /AlternatePresentations ()>>>>",
        )
        .object(2, "<</Type /Pages /Count 3 /Kids [3 0 R 4 0 R 9 0 R]>>")
        .object(3, "<</Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Resources <</Font <</F 7 0 R>>>>>>")
        .object(4, page)
        .object(5, "<</Type /Filespec /F (a) /EF <</F 8 0 R>>>>")
        .object(6, "<</Type /Filespec /F (b) /EF <</F 8 0 R>>>>")
        .object(7, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique>>")
        .stream(8, "/Type /EmbeddedFile", b"")
        .object(9, page)
        .build())
    .unwrap();
    assert_eq!(
        failures(&outcome),
        [
            "3: root/indirectObjects[0](1 0)/directObject[0]/values[3]/keys[1]: Der Name AlternatePresentations ist zu \
             lang",
            "3: root/indirectObjects[6](7 0)/directObject[0]/values[2]: Der Name Helvetica-Oblique ist zu lang",
            // Die Regel zu Namen gilt auch für besondere Arten von Namen.
            "3: root/document[0]/pages[0](3 0 obj PDPage)/resources[0]/resourcesNames[0]: Der Name Helvetica-Oblique \
             ist zu lang",
            "2: root/document[0]/pages[2](9 0 obj PDPage)/MediaBox[0]: Rahmen auf Seite 3: 200 x 100.5",
            "1: root/EmbeddedFiles[0]: Kein Eintrag AF",
            "1: root/indirectObjects[4](5 0)/directObject[0]: Kein Eintrag AF",
        ]
    );
}

/// Auch dann nicht, wenn schon ein Verstoß gefunden ist: Was dahinter steht, kann ihn aufheben.
#[test]
fn zu_unlesbarem_gibt_es_kein_urteil() {
    let pdf = |content: &str| {
        let page = "<</Type /Page /Parent 2 0 R /Contents 4 0 R>>";
        run(&Pdf::new().object(3, page).stream(4, "", content.as_bytes()).build()).map(|found| found.failures.len())
    };
    assert_eq!(pdf("q Q"), Ok(0));
    assert_eq!(pdf(&"q ".repeat(29)), Ok(1));
    for start in ["q ".to_string(), "q ".repeat(29)] {
        for (rest, message) in [
            ("(offen", "Eine Zeichenkette im PDF hat kein Ende."),
            ("/A /B Tf", "Im Inhalt einer Seite im PDF passen die Angaben zu Tf nicht."),
        ] {
            assert_eq!(pdf(&format!("{start}{rest}")).unwrap_err().to_string(), message);
        }
    }
}

#[test]
fn unterschriften() {
    let pdf = |contents: &str| {
        run(&Pdf::new()
            .object(1, "<</Type /Catalog /Pages 2 0 R /AcroForm <</Fields [4 0 R]>>>>")
            .object(4, &format!("<</FT /Sig /T (x) /V <</Type /Sig /ByteRange [0 9 9 9] /Contents <{contents}>>>>>"))
            .build())
    };
    let signature = std::fs::read("tests/pdfa/cms/p256.der").unwrap();
    let signature: String = signature.iter().map(|byte| format!("{byte:02X}")).collect();
    assert!(pdf(&signature).is_ok() && pdf("00000000").is_ok());
    let error = pdf(&signature[..signature.len() - 2]).unwrap_err().to_string();
    assert_eq!(error, "Eine Unterschrift im PDF ist beschädigt oder ungewöhnlich.");
}

#[test]
fn profil_mit_unbekanntem_laedt_nicht() {
    let profile = std::fs::read_to_string("tests/pdfa/profil.xml").unwrap();
    for (from, to, message) in [
        ("ISO_19005_3", "ISO_19005_2", "Das Prüfprofil gilt für ISO_19005_2; bekannt ist nur ISO_19005_3."),
        (
            "object=\"CosBBox\"",
            "object=\"PDDestination\"",
            "Das Prüfprofil braucht PDDestination; das ermittelt der Prüfkern nicht.",
        ),
        (
            "isAssociatedFile ==",
            "Desc ==",
            "Das Prüfprofil braucht Desc von CosFileSpecification; das ermittelt der Prüfkern nicht.",
        ),
        (
            "<argument>seiten",
            "<argument>seite",
            "Das Prüfprofil braucht seite von CosBBox; das ermittelt der Prüfkern nicht.",
        ),
        ("seiten + 1", "seiten * 2", "Unbekannt ist \"* 2\" im Ausdruck \"seiten * 2\""),
        ("<references/>", "<ausnahme/>", "Unbekannt im Prüfprofil: ausnahme"),
        ("clause=\"1.1\"", "", "Im Prüfprofil fehlt das Attribut clause an id"),
        ("<value>seiten + 1</value>", "", "Im Prüfprofil ist eine Variable unvollständig."),
        ("ValidationProfile", "Profil", "Die Datei ist kein Prüfprofil für PDF/A."),
        ("</profile>", "", "Zeile 67, Spalte 1: XML document structures must start and end within the same entity."),
    ] {
        assert!(profile.contains(from), "{from}");
        let error = Profile::load(profile.replace(from, to).as_bytes()).err().expect(from).to_string();
        assert_eq!(error, message);
    }
}
