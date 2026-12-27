# Prüfkern für E-Rechnungen

> **In English:** A command-line program and Rust library that validates electronic invoices (XRechnung,
> ZUGFeRD, Factur-X), as XML or embedded in a PDF. It applies the official rule files just like the KoSIT
> validator and Mustang, but needs no Java: one check takes about 0.1 seconds instead of several.
> Documentation and messages are in German.

Der Prüfkern stellt fest, ob eine E-Rechnung (XRechnung, ZUGFeRD, Factur-X) den Vorgaben entspricht. Er wendet
dieselben offiziellen Regeldateien an wie die beiden verbreiteten Java-Werkzeuge. Wie gut die Ergebnisse
übereinstimmen und wo sie abweichen, zeigt der [Abgleich](abgleich/README.md).
Der Prüfkern ist ein einzelnes, in Rust geschriebenes Programm, das ohne Java auskommt, und braucht je Rechnung
rund eine Zehntelsekunde statt mehrerer Sekunden.

Es gibt zwei Prüfungen. Jede entspricht einem der Werkzeuge, und sie ergänzen sich:

| | `pruefkern kosit` | `pruefkern mustang` |
|---|---|---|
| **Vorbild (Java)** | [KoSIT-Validator](https://github.com/itplr-kosit/validator) 1.6.3 | [Mustang](https://github.com/ZUGFeRD/mustangproject) 2.27.0 mit [veraPDF](https://verapdf.org/) |
| **Rechnungen** | XRechnung und EN 16931, als XML | XRechnung und alle Profile von ZUGFeRD und Factur-X, als XML oder im PDF |
| **Geprüft wird** | Aufbau (XML Schema) und Regeln (Schematron) | Aufbau, Regeln und Beträge; beim PDF auch das Format PDF/A-3, die Metadaten und die eingebettete Rechnung |
| **Ergebnis** | Empfehlung nach den Vorgaben der KoSIT: annehmen oder zurückweisen | gültig oder ungültig |
| **Bericht** | wie beim KoSIT-Validator (VARL), auf Wunsch auch als HTML-Seite | wie bei Mustang |

Die KoSIT (Koordinierungsstelle für IT-Standards) gibt den Standard XRechnung heraus, Mustang ist ein freies
Werkzeug für ZUGFeRD und Factur-X. Alle drei Formate beruhen auf der europäischen Norm EN 16931.

## Schnellstart

Die Befehle sind für Linux, macOS und Git Bash unter Windows geschrieben.

**1. Programm bauen.** Nötig ist [Rust](https://rustup.rs/) ab Version 1.88. Im Ordner dieses Repos:

```bash
cargo install --path . --locked
```

Danach gibt es den Befehl `pruefkern`.

**2. Regeldateien holen,** in einen beliebigen Ordner. Sie gehören nicht zum Programm, sondern kommen von den
Herausgebern:

```bash
curl -LO https://github.com/itplr-kosit/validator-configuration-xrechnung/releases/download/v2026-08-31/xrechnung-3.0.2-validator-configuration-2026-08-31.zip
unzip xrechnung-3.0.2-validator-configuration-2026-08-31.zip -d xrechnung
curl -LO https://github.com/ZUGFeRD/mustangproject/releases/download/core-2.27.0/Mustang-CLI-2.27.0.jar
```

Das JAR ist das Programm von Mustang (59 MB). Der Prüfkern führt es nicht aus, er liest nur die Regeldateien
darin.

**3. Beispiele holen.** Eine XRechnung als XML und eine ZUGFeRD-Rechnung im PDF, beide öffentlich:

```bash
curl -Lo rechnung.xml https://raw.githubusercontent.com/itplr-kosit/xrechnung-testsuite/v2026-08-31/src/test/business-cases/standard/01.01a-INVOICE_ubl.xml
curl -Lo zugferd.pdf https://raw.githubusercontent.com/ZUGFeRD/corpus/031269e9c4f15dc1ce79da7e4b3f7dd5d294f059/ZUGFeRDv2/correct/Mustangproject/MustangGnuaccountingBeispielRE-20201121_508.pdf
```

**4. Prüfen.**

```bash
pruefkern kosit --scenarios xrechnung/scenarios.xml --html --output-dir berichte/kosit rechnung.xml
pruefkern mustang --rules Mustang-CLI-2.27.0.jar --output-dir berichte/mustang rechnung.xml zugferd.pdf
```

Auf dem Bildschirm steht nur das Ergebnis. Die Einzelheiten stehen in den Berichten:

```
rechnung.xml: annehmen
rechnung.xml: gültig
zugferd.pdf: gültig
```

## Tempo

Eine einzelne Rechnung prüft der Prüfkern rund 35- bis 95-mal so schnell wie die Java-Werkzeuge. So lange dauert ein
Aufruf, vom Start des Programms bis zum fertigen Bericht. **Fett** stehen die Zeiten des Prüfkerns, links daneben die
des Java-Werkzeugs, dem die Prüfung entspricht:

| Rechnung als XML | KoSIT-Validator<br>(Java) | Prüfkern (Rust)<br>`pruefkern kosit` | Mustang<br>(Java) | Prüfkern (Rust)<br>`pruefkern mustang` |
|---|--:|--:|--:|--:|
| Factur-X, Profil EN 16931 | 4,7 s | **0,05 s** | 1,9 s | **0,05 s** |
| XRechnung (CII) | 4,7 s | **0,05 s** | 1,7 s | **0,05 s** |
| XRechnung (UBL) | 4,7 s | **0,06 s** | 2,0 s | **0,05 s** |
| XRechnung (UBL) mit Fehlern | 4,7 s | **0,06 s** | 2,0 s | **0,05 s** |

| Rechnung im PDF | Mustang<br>(Java) | Prüfkern (Rust)<br>`pruefkern mustang` |
|---|--:|--:|
| Beispieldateien, rund 24 KB | 2,9 bis 3,4 s | **0,05 bis 0,07 s** |
| 263 öffentliche Beispiele | nicht gemessen | **0,05 s**; das langsamste 0,14 s |

Gemessen auf einem Notebook mit 8 Kernen unter Windows, mit Java 21. Jeder Aufruf ist ein eigener Prozess.
Angegeben ist der Median aus 21 Aufrufen, bei Java aus 3.

Der KoSIT-Validator braucht die meiste Zeit für den Start und das Übersetzen der Regeln. Beides fällt je Aufruf
nur einmal an: Acht kleine Rechnungen zusammen dauern kaum länger als eine. Auch der Prüfkern liest die
Regeldateien je Aufruf nur einmal; für alle 263 PDF-Dateien zusammen braucht er 3 s.

## Grundsätze

- **Die Regeln kommen aus den offiziellen Dateien.** XML Schema, Schematron und die Prüfprofile für PDF/A liest
  der Prüfkern erst beim Prüfen ein. Ändern die Herausgeber nur Regeln, genügt es, die Dateien auszutauschen.
  Fest im Programm steht, was auch bei Mustang Programmcode ist: welche Regeldateien zu welchem Profil gehören,
  das Nachrechnen der Beträge, die Angaben zu ZUGFeRD in den Metadaten eines PDF und die Suche nach der
  eingebetteten Rechnung. Nachgebildet ist außerdem der Prüfbericht der KoSIT mit seiner Bewertung. Die Vorlage
  dafür liegt der Prüfkonfiguration bei; weicht sie von der bekannten ab, bricht der Prüfkern ab.
- **Im Zweifel kein Urteil.** Enthält eine Regeldatei etwas, das der Prüfkern nicht kennt, oder kann er einen Teil
  der Rechnung nicht sicher lesen, lässt er das nicht stillschweigend aus. Statt eines Berichts gibt es dann eine
  Fehlermeldung mit dem Grund.
- **Abgleich mit den Vorbildern.** Verglichen sind rund 30.000 Prüfberichte zu XML-Rechnungen und, für das
  Format PDF/A-3, die ganze Testsammlung von veraPDF. Die Zahlen und alle bekannten Unterschiede stehen in
  [abgleich/README.md](abgleich/README.md).
- **Vorsichtig bei fremden Dateien.** Kein `unsafe` im eigenen Code, keine Netzzugriffe, keine DTD. Größe, Tiefe und
  Aufwand sind begrenzt, siehe [Fremde Dateien](#fremde-dateien).

## Umfang und Grenzen

| Regeldateien | Getestete Fassung |
|---|---|
| [Prüfkonfiguration XRechnung](https://github.com/itplr-kosit/validator-configuration-xrechnung/releases) der KoSIT | XRechnung 3.0.2, Ausgabe `v2026-08-31` |
| [Mustang-CLI](https://github.com/ZUGFeRD/mustangproject/releases) mit den Regeln für ZUGFeRD/Factur-X, XRechnung und PDF/A | 2.27.0 mit den Regeln für ZUGFeRD 2.6 (Factur-X 1.10) |

Nicht jede andere Fassung passt: Ältere Prüfkonfigurationen (getestet: `v2026-01-31` und `release-2025-07-10`)
enthalten eine andere Vorlage für den Prüfbericht, und in Mustang bis 2.26.0 heißen viele Regeldateien anders. Der
Prüfkern nennt dann den Grund und gibt kein Ergebnis aus.

- **Kein amtliches Prüfwerkzeug.** Der Prüfkern stammt nicht von den Herausgebern der Regeln. Im Zweifel gilt,
  was deren Werkzeuge melden. Auch ersetzt er keine Rechts- oder Steuerberatung: Eine gültige Rechnung ist
  richtig aufgebaut, sie kann aber trotzdem sachlich falsch sein.
- **PDF nur nach PDF/A-3**, Stufen A, B und U, denn so verlangen es ZUGFeRD und Factur-X. Ein PDF in einem anderen
  Format ist als Rechnung ungültig; nach dessen eigenen Vorgaben prüft der Prüfkern es nicht.
- **Beschädigte PDF-Dateien** repariert der Prüfkern nicht. Lässt sich eine Datei gar nicht öffnen, auch wegen
  eines Kennworts, ist sie ungültig, und der Bericht nennt den Grund. Kann er nur einen Teil nicht sicher lesen,
  gibt es kein Ergebnis, auch wenn schon Verstöße gefunden sind: Das Fehlende könnte sie aufheben.
- **Elektronische Unterschriften** prüft er nicht auf Echtheit, sondern nur auf die Form, die PDF/A verlangt. Ist
  eine Unterschrift beschädigt oder ungewöhnlich aufgebaut, gibt es kein Ergebnis.
- **Griechische USt-IdNr.:** Die Regeln der EN 16931 in Mustang 2.27.0 bemängeln Nummern mit dem Kürzel „EL“
  (BR-CO-09), weil es in ihrer Länderliste fehlt. Der Fehler ist
  [beim Herausgeber bekannt](https://github.com/ConnectingEurope/eInvoicing-EN16931/issues/532). Bis dessen nächste
  Fassung in Mustang steckt, nennt `pruefkern mustang` solche Rechnungen ungültig, genau wie Mustang.
  `pruefkern kosit` ist nicht betroffen.
- **Bestellungen (Order-X)** kennt er nicht.

Kommt der Prüfkern zu einem anderen Ergebnis als sein Vorbild und steht das nicht bei den
[bekannten Unterschieden](abgleich/README.md), ist das ein Fehler. Wer ihn meldet, nimmt dafür bitte eine
erfundene Rechnung, keine echte.

### Fremde Dateien

Rechnungen kommen von außen, und manche Datei ist so gebaut, dass ihre Prüfung sehr viel Zeit oder Speicher kostet.
Der Prüfkern hört deshalb auf und gibt kein Urteil ab, sobald eine Rechnung eine dieser Grenzen erreicht:

| Was | Grenze |
|---|---|
| Rechnung als XML | 5 Millionen Elemente, Attribute und Textstücke, 1.000 Ebenen |
| Rechenaufwand für die Regeln | 800 Millionen Schritte je Regeldatei, auf einem Notebook etwa 10 Sekunden |
| Meldungen zu einer Rechnung | 10.000 je Prüfschritt, zusammen 50 MB Text |
| Rechnung in einem PDF | 16 MB |
| Datenstrom in einem PDF, entpackt | 64 MB |
| alles, was von einem PDF im Speicher bleibt | rund 512 MB |
| Rechenaufwand für ein PDF | 300 Millionen Schritte, auf einem Notebook höchstens etwa 10 Sekunden |
| Verschachtelung | 2.000 Ebenen im PDF |

Echte Rechnungen bleiben weit darunter: Selbst ein PDF mit 1.100 dicht bedruckten Seiten ist in vier Sekunden geprüft.
Eine feste Zusage für jede denkbare Datei ist das trotzdem nicht. Wer Rechnungen von Unbekannten annimmt, startet den
Prüfkern als eigenen Prozess und begrenzt dessen Laufzeit und Speicher.

## Kommandozeile

```
pruefkern kosit --scenarios scenarios.xml [--html] [--output-dir ORDNER] RECHNUNG …
pruefkern mustang --rules Mustang-CLI.jar [--extract] [--output-dir ORDNER] RECHNUNG …
pruefkern --version
```

| Angabe | Bedeutung |
|---|---|
| `--scenarios DATEI` | `scenarios.xml` der Prüfkonfiguration. Die übrigen Regeldateien liegen daneben. |
| `--rules DATEI` | Programmarchiv von Mustang oder ein Ordner, in den es entpackt ist |
| `--output-dir ORDNER` | Ordner für die Berichte; fehlt er, wird er angelegt. Ohne diese Angabe ist es der aktuelle. |
| `--html` | schreibt den Bericht zusätzlich als HTML-Seite |
| `--extract` | schreibt die Rechnung, die in einem PDF steckt, zusätzlich als eigene Datei |
| `RECHNUNG` | Datei oder Ordner. Ein Ordner steht für alle `.xml` direkt darin, bei `mustang` auch für alle `.pdf`. |

Zu `NAME.xml` oder `NAME.pdf` entsteht der Bericht `NAME-report.xml`, mit `--html` auch `NAME-report.html`. Ein
älterer Bericht wird dabei ersetzt. Beide Prüfungen nennen ihn gleich und brauchen deshalb getrennte Ordner. Aus
demselben Grund dürfen in einem Aufruf keine zwei Rechnungen gleich heißen, auch nicht `a.xml` und `A.pdf`.
Verweist ein Ausgabename auf eine der Eingabedateien, auch über einen harten oder symbolischen Link, bricht
der Prüfkern vor der ersten Ausgabe ab.

Mit `--extract` schreibt der Prüfkern die Rechnung aus `NAME.pdf` als `NAME-invoice.xml`, bevor er den Bericht
schreibt. Gibt es keine eingebettete Rechnung, etwa bei einer XML-Eingabe, entsteht nur der Bericht. Liegt in
diesem Fall schon eine `NAME-invoice.xml` im Ausgabeordner, bleibt sie unverändert. Damit sie nicht mit der
gerade geprüften Rechnung verwechselt wird, gibt es für diese Eingabe keinen neuen Bericht und der Aufruf
endet mit Rückgabewert 2. Ein leerer Ordner hinter `--output-dir` vermeidet diesen Konflikt.

| Rückgabewert | Bedeutung |
|---|---|
| 0 | alle Rechnungen in Ordnung |
| 1 | mindestens eine nicht |
| 2 | mindestens eine Prüfung oder Ausgabe war nicht möglich. Der Grund steht auf der Fehlerausgabe. |

Scheitert die Prüfung oder Ausgabe einer einzelnen Rechnung, geht es mit der nächsten weiter.

### Die geprüfte Rechnung weiterverarbeiten

Ein PDF kann so gebaut sein, dass verschiedene Programme darin verschiedene Rechnungen finden, etwa wenn zwei
Anhänge denselben Namen tragen. Das Ergebnis gilt nur für die Rechnung, die der Prüfkern gefunden hat. Wer Rechnungen
aus PDF-Dateien weiterverarbeitet, nimmt deshalb am besten genau diese: mit `--extract`, in Rust aus
`report.invoice`. Wer sie selbst aus dem PDF liest, vergleicht beide; bis auf Leerzeilen am Ende müssen sie gleich
sein.

## Als Bibliothek

Das Paket steht noch nicht auf crates.io. Bis dahin bindet man es über die Adresse dieses Repos ein:

```toml
[dependencies]
erechnung-pruefkern = { git = "https://github.com/viz-johannes-graf/E-Rechnungs-Validator-in-Rust" }
```

Im Code heißt es kurz `pruefkern`:

```rust
use pruefkern::mustang::Validator;
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let validator = Validator::open(Path::new("Mustang-CLI-2.27.0.jar"))?;
    let report = validator.check("zugferd.pdf", &std::fs::read("zugferd.pdf")?)?;
    println!("{}", if report.valid() { "gültig" } else { "ungültig" });
    if let Some(invoice) = &report.xml {
        for message in &invoice.messages {
            println!("{:?}: {}", message.severity, message.text);
        }
    }
    std::fs::write("zugferd-report.xml", report.xml())?;
    Ok(())
}
```

Ein `Validator` liest jede Regeldatei nur einmal. Danach prüft er beliebig viele Rechnungen, auch aus mehreren
Threads. Die andere Prüfung steckt in `pruefkern::kosit::Validator`. Auch die Teile darunter lassen sich einzeln
nutzen, z. B. `pruefkern::xsd` für XML Schema oder `pruefkern::pdfa` für PDF/A. Alles Weitere zeigt
`cargo doc --no-deps --open`. Bis Version 1.0 kann sich die Schnittstelle noch ändern.

### Wann eine Rechnung zur manuellen Prüfung geht

Eine Rechnung kann eine Regel verletzen und nach der KoSIT-Konfiguration trotzdem zur Annahme empfohlen
sein. Wer in solchen Fällen eine automatische Ablehnung vermeiden will, kann in beiden Rust-Berichten
`report.decision()` auswerten. Im Beispiel oben steht die Entscheidung direkt nach `validator.check(...)?`
zur Verfügung.

```rust
use pruefkern::Decision;

let aktion = match report.decision() {
    Decision::Accept => "weiterverarbeiten",
    Decision::Reject => "zurückweisen",
    Decision::Review => "manuell prüfen",
};
```

Warnungen allein führen zur Weiterverarbeitung. Bricht eine Regel ab oder ist das Profil laut Bericht
unbekannt, geht die Rechnung zur manuellen Prüfung. Das gilt auch, wenn die KoSIT-Konfiguration einen
Fehler herabstuft oder eine Meldung zum Fehler hochstuft. Liefert `check` ein `Err`, gibt es keinen
Bericht und damit keine Grundlage für eine automatische Ablehnung.

Die Kommandozeile, die Berichte und die bisherigen Methoden `accepted()` und `valid()` bleiben unverändert.
Das [Lean-Modell](lean/README.md) beschreibt, welche Eigenschaften der Empfehlung bewiesen sind.
Beim [Abgleich mit 897 positiven Referenzurteilen](abgleich/entscheidung.md) empfahl die Methode
876-mal die Weiterverarbeitung, 21-mal eine manuelle Prüfung und kein einziges Mal die Ablehnung.

## Aufbau des Quellcodes

| Ort | Aufgabe |
|---|---|
| `src/main.rs` | Kommandozeile |
| `src/decision.rs`, `lean/` | zusätzliche Empfehlung für die Verarbeitung und Beweise für die Entscheidungslogik |
| `src/kosit/` | Prüfung wie beim KoSIT-Validator: Szenario erkennen, bewerten, Bericht schreiben |
| `src/mustang/` | Prüfung wie bei Mustang: Profil erkennen, Beträge nachrechnen, PDF und Metadaten, Bericht schreiben |
| `src/xml/`, `src/names.rs` | XML-Parser |
| `src/xsd/` | XML Schema 1.0, soweit die Rechnungsformate es nutzen |
| `src/schematron.rs`, `src/outline.rs` | liest Schematron-Regeln, die als XSLT vorliegen (SchXslt und ISO-Skeleton), und führt sie aus |
| `src/xpath/`, `src/decimal.rs` | XPath 2.0 und exakte Dezimalzahlen |
| `src/pdf/` | liest PDF-Dateien: Objekte, Packverfahren, Verschlüsselung |
| `src/pdfa/` | prüft PDF/A-3 nach den Profilen von veraPDF |
| `src/font/`, `src/xmp/` | Schriften und Metadaten in PDF-Dateien |
| `src/library.rs`, `src/zip.rs` | lädt Regeldateien, sobald eine Rechnung sie braucht, auch direkt aus dem Programmarchiv |
| `src/stamp.rs`, `src/write.rs` | Prüfsumme, Uhrzeit und XML-Ausgabe für die Berichte |
| `examples/`, `abgleich/` | Vergleich mit den Java-Werkzeugen |
| `tests/` | Tests mit eigenen kleinen Regeldateien und Rechnungen |

## Bauen und testen

```bash
cargo build --release
```

Das Programm liegt danach unter `target/release/pruefkern`.

```bash
cargo test
```

Die Tests brauchen weder Java noch die offiziellen Regeldateien. Woher ihre Beispiele stammen, steht in
[tests/README.md](tests/README.md). Wie man den Prüfkern mit den Java-Werkzeugen vergleicht, steht in
[abgleich/README.md](abgleich/README.md).

## Verwandte Projekte

Die Vorbilder, alle in Java:

- [KoSIT-Validator](https://github.com/itplr-kosit/validator) und die
  [Prüfkonfiguration XRechnung](https://github.com/itplr-kosit/validator-configuration-xrechnung)
- [Mustang](https://github.com/ZUGFeRD/mustangproject): liest, schreibt und prüft ZUGFeRD und Factur-X
- [veraPDF](https://verapdf.org/): prüft PDF/A und PDF/UA

Andere Projekte in Rust mit ähnlichem Ziel:

- [einvoice-validator](https://docs.rs/einvoice-validator): EN 16931 und Peppol BIS
- [einvoice-xsd](https://docs.rs/einvoice-xsd): XML Schema für UBL und CII
- [en16931](https://docs.rs/crate/en16931): Rechnungsmodell und Geschäftsregeln als Rust-Typen
- [xee-xpath](https://docs.rs/crate/xee-xpath/latest): XPath 3.1
- [xsd-schema](https://docs.rs/xsd-schema): XML Schema 1.0 und 1.1
- [pdf-compliance](https://docs.rs/pdf-compliance): PDF/A und PDF/UA

## Lizenz

Copyright 2026 Johannes Graf. Es gilt die Apache-Lizenz 2.0 wie beim KoSIT-Validator und bei Mustang, siehe
[LICENSE](LICENSE). Was auf fremder Arbeit beruht, nennt [NOTICE](NOTICE).

Die Regeldateien gehören nicht zu diesem Paket. Sie stehen unter den Lizenzen ihrer Herausgeber. Auch die
Rust-Pakete, die der Prüfkern verwendet, haben eigene Lizenzen; alle vertragen sich mit der Apache-Lizenz. Eine
Liste zeigt:

```bash
cargo tree --edges normal --prefix none --format "{l}  {p}"
```
