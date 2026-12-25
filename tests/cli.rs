//! Ruft das Programm so auf, wie es andere Programme tun.

mod gemeinsam;

use gemeinsam::{rule_file, zugferd};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pruefkern")).args(args).output().unwrap()
}

/// Leerer Ordner für die Berichte eines Tests.
fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn files(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> =
        std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn schreibt_berichte_und_meldet_das_ergebnis() {
    let target = folder("berichte");
    let kosit = ["kosit", "--scenarios", "tests/regeln/scenarios.xml", "--output-dir", target.to_str().unwrap()];
    let good = run(&[&kosit[..], &["tests/kosit/gut.xml"]].concat());
    assert_eq!(good.status.code(), Some(0));
    assert_eq!(String::from_utf8(good.stdout).unwrap(), "gut.xml: annehmen\n");
    assert_eq!(files(&target), ["gut-report.xml"]);

    let all = run(&[&kosit[..], &["--html", "tests/kosit"]].concat());
    assert_eq!(all.status.code(), Some(1));
    assert_eq!(files(&target).len(), 16);
    let html = std::fs::read_to_string(target.join("milde-report.html")).unwrap();
    assert!(html.starts_with("<!DOCTYPE html>"));
}

/// Ordner mit Regeldateien, aufgebaut wie das Programmarchiv von Mustang; nur für zwei Profile.
fn mustang_rules(name: &str) -> PathBuf {
    let rules = folder(name);
    for name in [
        "schema/ZF_250/EXTENDED/FACTUR-X_EXTENDED.xsd",
        "schema/UBL_21/maindoc/UBL-Invoice-2.1.xsd",
        "xslt/ZF_250/FACTUR-X_EXTENDED.xslt",
        "xslt/en16931schematron/EN16931-UBL-validation.xslt",
        "xslt/XR_30/XRechnung-UBL-validation.xslt",
        "org/verapdf/pdfa/validation/PDFA-3B.xml",
    ] {
        let target = rules.join(name);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, rule_file(name).unwrap()).unwrap();
    }
    rules
}

#[test]
fn prueft_mit_den_regeln_von_mustang() {
    let (rules, target) = (mustang_rules("mustang-regeln"), folder("mustang"));
    let mustang = ["mustang", "--rules", rules.to_str().unwrap(), "--output-dir", target.to_str().unwrap()];
    let good = run(&[&mustang[..], &["tests/mustang/gruppen.xml"]].concat());
    assert_eq!(good.status.code(), Some(0));
    assert_eq!(String::from_utf8(good.stdout).unwrap(), "gruppen.xml: gültig\n");

    // Zu `meldungen.xml` fehlen die Regeldateien; die übrigen Rechnungen kommen trotzdem an die Reihe.
    let files_given = ["tests/mustang/gruppen.xml", "tests/mustang/meldungen.xml", "tests/mustang/ubl.xml"];
    let all = run(&[&mustang[..], &files_given].concat());
    assert_eq!(all.status.code(), Some(2));
    assert_eq!(String::from_utf8(all.stdout).unwrap(), "gruppen.xml: gültig\nubl.xml: ungültig\n");
    let error = String::from_utf8(all.stderr).unwrap();
    assert!(error.contains("meldungen.xml: ") && error.contains("FACTUR-X_EN16931"), "{error}");
    assert_eq!(files(&target), ["gruppen-report.xml", "ubl-report.xml"]);
}

#[test]
fn nimmt_aus_einem_ordner_alle_rechnungen() {
    let (rules, target, invoices) = (mustang_rules("ordner-regeln"), folder("ordner-berichte"), folder("ordner"));
    let xml = std::fs::read("tests/mustang/gruppen.xml").unwrap();
    std::fs::write(invoices.join("A.XML"), &xml).unwrap();
    std::fs::write(invoices.join("b.pdf"), zugferd::good().build()).unwrap();
    std::fs::write(invoices.join("lies mich.txt"), "Text").unwrap();
    let [rules, target, invoices] = [&rules, &target, &invoices].map(|path| path.to_str().unwrap());
    let output = run(&["mustang", "--rules", rules, "--output-dir", target, invoices]);
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "A.XML: gültig\nb.pdf: gültig\n");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(files(Path::new(target)), ["A-report.xml", "b-report.xml"]);
    let report = std::fs::read_to_string(Path::new(target).join("b-report.xml")).unwrap();
    assert!(report.contains("flavour=3b"), "{report}");
}

/// Die Rechnung aus einem PDF gibt es auf Wunsch als eigene Datei.
#[test]
fn schreibt_die_rechnung_aus_einem_pdf() {
    let (rules, folder) = (mustang_rules("auszug-regeln"), folder("auszug"));
    let path = |name: &str| folder.join(name).to_str().unwrap().to_string();
    let xml = std::fs::read("tests/mustang/gruppen.xml").unwrap();
    let nameless = zugferd::attach(zugferd::good(), 5, "anders.xml", &xml);
    for (name, content) in
        [("a.xml", &xml), ("b.pdf", &zugferd::good().build()), ("c.pdf", &nameless.build()), ("b-invoice.xml", &xml)]
    {
        std::fs::write(path(name), content).unwrap();
    }
    let check = |options: &[&str], target: &str, invoices: &[&str]| {
        let paths: Vec<_> = [target].iter().chain(invoices).map(|name| path(name)).collect();
        let mut args = vec!["mustang", "--rules", rules.to_str().unwrap(), "--output-dir"];
        args.extend(paths.iter().map(String::as_str).chain(options.iter().copied()));
        let output = run(&args);
        (output.status.code(), String::from_utf8(output.stderr).unwrap())
    };
    assert_eq!(check(&["--extract"], "neu", &["a.xml", "b.pdf", "c.pdf"]), (Some(1), String::new()));
    // Zu einer XML-Datei gibt es nichts zu holen, und im letzten PDF heißt der Anhang anders.
    assert_eq!(files(&folder.join("neu")), ["a-report.xml", "b-invoice.xml", "b-report.xml", "c-report.xml"]);
    assert!(std::fs::read(path("neu/b-invoice.xml")).unwrap() == xml);

    // Auch diese Datei ersetzt keine Rechnung.
    let both = ["b.pdf", "b-invoice.xml"];
    let (code, error) = check(&["--extract"], ".", &both);
    assert!(code == Some(2) && error.contains("würde eine Rechnung ersetzen"), "{error}");
    assert_eq!(check(&[], ".", &both), (Some(0), String::new()));
}

#[test]
fn ohne_ergebnis_ein_fehler() {
    let target = folder("fehler");
    let target = target.to_str().unwrap();
    let scenarios = "tests/regeln/scenarios.xml";
    let cases: [(&[&str], &str); 11] = [
        (&[], "Aufruf:"),
        (&["unsinn"], "Aufruf:"),
        (&["kosit", "tests/kosit/gut.xml"], "Aufruf:"),
        (&["kosit", "--scenarios", scenarios], "Rechnungen fehlen"),
        (&["kosit", "--scenarios", scenarios, "--unsinn", "tests/kosit/gut.xml"], "Unbekannte Angabe --unsinn"),
        (&["kosit", "--scenarios", scenarios, "--extract", "tests/kosit/gut.xml"], "Unbekannte Angabe --extract"),
        (&["kosit", "--scenarios", scenarios, "--output-dir", target, "fehlt.xml"], "fehlt.xml: "),
        (&["kosit", "--scenarios", "tests/regeln/fehlt.xml", "tests/kosit/gut.xml"], "fehlt.xml: "),
        (&["mustang", "tests/mustang/ubl.xml"], "Aufruf:"),
        (&["mustang", "--rules", "tests/mustang", "--html", "tests/mustang/ubl.xml"], "Unbekannte Angabe --html"),
        (&["mustang", "--rules", "tests/mustang/regeln.xsl", "tests/mustang/ubl.xml"], "kein ZIP-Archiv"),
    ];
    for (args, message) in cases {
        let output = run(args);
        let error = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}: {error}");
        assert!(error.contains(message), "{args:?}: {error}");
        assert!(output.stdout.is_empty());
    }
    assert!(files(Path::new(target)).is_empty());
}

/// Was auch immer die Rechnungen und Ordner heißen: Kein Bericht geht verloren, und keine Rechnung.
#[test]
fn berichte_ersetzen_nichts_anderes() {
    let folder = folder("namen");
    let path = |name: &str| folder.join(name).to_str().unwrap().to_string();
    let content = std::fs::read("tests/kosit/gut.xml").unwrap();
    std::fs::create_dir(path("b")).unwrap();
    for name in ["x.xml", "x-report.xml", "b/X.xml"] {
        std::fs::write(path(name), &content).unwrap();
    }
    let run = |target: &str, invoices: &[&str]| {
        let mut args: Vec<_> =
            ["kosit", "--scenarios", "tests/regeln/scenarios.xml", "--output-dir"].map(String::from).into();
        args.push(path(target));
        args.extend(invoices.iter().map(|name| path(name)));
        let output = run(&args.iter().map(String::as_str).collect::<Vec<_>>());
        (output.status.code(), String::from_utf8(output.stderr).unwrap())
    };
    for (target, invoices, message) in [
        ("neu", ["x.xml", "b/X.xml"], "Zwei Rechnungen heißen X."),
        (".", ["x.xml", "x-report.xml"], "würde eine Rechnung ersetzen"),
    ] {
        let (code, error) = run(target, &invoices);
        assert!(code == Some(2) && error.contains(message), "{error}");
    }
    assert_eq!(std::fs::read(path("x-report.xml")).unwrap(), content);

    // Den Ordner für die Berichte legt das Programm selbst an. Lässt sich einer nicht schreiben, nennt es ihn.
    assert_eq!(run("neu/berichte", &["x.xml", "x-report.xml"]), (Some(0), String::new()));
    assert_eq!(files(&folder.join("neu/berichte")), ["x-report-report.xml", "x-report.xml"]);
    std::fs::create_dir(path("b/x-report.xml")).unwrap();
    let (code, error) = run("b", &["x.xml", "x-report.xml"]);
    assert!(code == Some(2) && error.contains(&path("x.xml")) && error.contains("x-report.xml: "), "{error}");
    assert!(folder.join("b/x-report-report.xml").exists());
    let (code, error) = run("x.xml", &["x.xml"]);
    assert!(code == Some(2) && error.contains(&path("x.xml")), "{error}");
}

/// Hört niemand mehr zu, zählt trotzdem das Ergebnis.
#[test]
fn geschlossene_ausgaben_schaden_nicht() {
    let target = folder("geschlossen");
    let mut command = Command::new(env!("CARGO_BIN_EXE_pruefkern"));
    command.args([
        "kosit",
        "--scenarios",
        "tests/regeln/scenarios.xml",
        "tests/kosit/gut.xml",
        "fehlt.xml",
        "--output-dir",
    ]);
    let mut child = command.arg(&target).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    drop((child.stdout.take(), child.stderr.take()));
    assert_eq!(child.wait().unwrap().code(), Some(2));
    assert_eq!(files(&target), ["gut-report.xml"]);
}

#[test]
fn nennt_die_version() {
    let output = run(&["--version"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), format!("pruefkern {}\n", env!("CARGO_PKG_VERSION")));
}
