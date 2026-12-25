# Mutationstest mit KoSIT und Mustang

**Zehn von 10.668 Varianten nimmt der Prüfkern an, obwohl das Java-Vorbild sie ablehnt.**
Alle zehn betreffen negative Null in CII. Acht davon fallen in beiden Prüfungen auf.
Nach Abzug der [bereits beschriebenen Unterschiede](../README.md#prüfberichte) gibt es keine
fälschliche Ablehnung und keinen Fall ohne Prüfergebnis. Die Stichprobe enthält absichtlich
viele Grenzfälle. Aus ihr lässt sich keine Fehlerquote für den Rechnungseingang ableiten.

## Wiederholen

Im Wurzelordner des Repos mit Rust ab 1.88, JDK 21 und Python ab 3.10 ohne Zusatzpakete ausführen.

```bash
python -B abgleich/mutationen/lauf.py
```

Der Befehl baut den Prüfkern und das Beispiel `berichte`. Er lädt fünf Dateien nach
`target/abgleich` und prüft bei jedem Lauf die [festen SHA-256-Prüfsummen](lauf.py).
Jeder Lauf bekommt dort einen eigenen Ordner `mutation-…`. Etwa 2 GB Platz vorsehen.
Alle Rechnungen sind öffentliche Testdateien oder erfundene Beispiele.

- KoSIT-Validator 1.6.3 und `pruefkern kosit` verwenden XRechnung 3.0.2 vom 31.08.2026.
  KoSIT verarbeitet beide XML-Ordner in einer JVM. Bei einem PDF erhalten beide Prüfer die
  identischen Bytes der eingebetteten Rechnung.
- Mustang 2.26.0 und `pruefkern mustang` verwenden dasselbe CLI-JAR. [Mustang.java](../Mustang.java)
  ruft wie `validate --no-notices` den Validator für jede Datei neu auf. Eine JVM verarbeitet
  die XML-Rechnungen, eine zweite die vollständigen PDFs einschließlich PDF/A und Metadaten.
- Die 25 unveränderten Vorlagen müssen alle vier Prüfungen bestehen und paarweise dieselben
  Meldungen ergeben. Sie und die zwölf verkleinerten Beispiele und Kontrollen zählen separat.
  Bei fehlendem Java-Bericht bricht der Vergleich ab. Ein fehlender Rust-Bericht zählt
  als „kein Ergebnis“.

## Ergebnis vom 25. Dezember 2026

Jede Zeile zählt alle 10.668 Varianten. FP bedeutet, dass nur der Prüfkern ablehnt,
FN, dass nur Java ablehnt. „Meldungen“ zählt ausschließlich abweichende Befunde bei gleichem Urteil.
Die [Liste aller 166 verbliebenen Vergleiche](befunde.tsv) umfasst 156 verschiedene Varianten.
Eine Zeile nennt jeweils die zusätzlichen Meldungen der beiden Seiten.

| Vergleich | Gleich | FP | FN | Meldungen | Kein Ergebnis | Aussortiert |
|---|---:|---:|---:|---:|---:|---:|
| KoSIT gesamt | 10.579 | 0 | 10 | 79 | 0 | 0 |
| KoSIT bereinigt | 10.579 | 0 | 10 | 2 | 0 | 77 |
| Mustang gesamt | 9.260 | 13 | 8 | 1.387 | 0 | 0 |
| Mustang bereinigt | 9.260 | 0 | 8 | 146 | 0 | 1.254 |

Die [Berichtsauswertung](../../examples/berichte.rs) vergleicht die KoSIT-Empfehlung
(`accept` oder `reject`) und bei Mustang die `summary`-Urteile. Bei PDF müssen beide Teile gültig sein.
Sie übernimmt die [Normalisierung des Abgleichs](../../examples/gemeinsam/aussagen.rs), behält für
die Rohzählung aber auch `PROCESSING_ERROR`. Kennung, Einstufung, Stelle, Text und Häufigkeit der
Meldungen zählen. Reihenfolge, Laufzeit und Darstellung bleiben außen vor.

Die [Filter](auswertung.py) erkennen 77 KoSIT-Regelabbrüche. Bei Mustang entfallen 890 Fälle auf
abgebrochene Regeln, darunter sämtliche 13 FP. Weitere 75 betreffen Java-Ausnahmen, 285 die
Klammern im Attribut `criterion` und vier den Wortlaut bei leerem Profil. Eine Ausnahme 22 allein
genügt nicht zum Aussortieren. So bleiben die erfolgreich ausgewerteten Java-Datumsregeln sichtbar.

## Was nach dem Aussortieren bleibt

### Negative Null im XPath-Vergleich · [Issue #9](https://github.com/viz-johannes-graf/E-Rechnungs-Validator-in-Rust/issues/9)

| Variante | Einzige Änderung | Zusätzliche Java-Regel | Auswirkung |
|---|---|---|---|
| `cii04-405…407` | `CalculatedAmount` auf `-0`, `-0.0` oder `-0.00` | BR-CO-14, bei Nachkommastellen auch BR-O-09 | 3 FN je Prüfer |
| `cii04-409…411` | `TaxTotalAmount` auf dieselben Werte | BR-CO-14 | 3 FN je Prüfer |
| `pdf-714/715` | `ChargeTotalAmount` auf `-0.0` oder `-0.00` | BR-CO-12 | 2 FN bei KoSIT |
| `pdf-718/719` | `AllowanceTotalAmount` auf `-0.0` oder `-0.00` | BR-CO-11 | 2 FN je Prüfer |
| `cii04-020/311` | `CalculatedAmount` auf `-0.0049` oder `-0.005` | BR-CO-14 | 2 andere Meldungen je Prüfer |

Im [kleinen CII-Beispiel](beispiele/null.xml) genügt `0` statt `-0.0` für vier positive Urteile.
Bei `-0.0` unterscheiden sich die allgemeinen XPath-Vergleiche mit untypisierten
XML-Werten. Saxons `UntypedNumericComparer` unterscheidet im Gleitkommazweig die Vorzeichen der Null.
Der [Prüfkern](../../src/xpath/eval.rs) konvertiert den Text in `f64` und [vergleicht](../../src/xpath/value.rs)
beide Nullen als gleich. Auch das Runden eines negativen Betrags kann `-0` liefern.
Die vier Fälle aus PDFs bleiben als reines XML mit dem jeweiligen Summenfeld nachvollziehbar.

### Zeitzone bei Rechnungszeiträumen · [Issue #10](https://github.com/viz-johannes-graf/E-Rechnungs-Validator-in-Rust/issues/10)

Zehn UBL-Rechnungen mit `+14:01` scheitern bei beiden Schema-Prüfern. In Mustang führt Saxon
`xs:date` trotzdem aus. [Date::parse](../../src/xpath/value.rs) verwirft den Wert bereits bei der
Konvertierung. Der Prüfkern meldet Ausnahme 22 bei BR-29 im Kopf (achtmal) oder BR-30 an der
Position (zweimal). Bei `ubl14-295` meldet nur Java zusätzlich BR-29. Das [kleine Beispiel](beispiele/zeitraum.xml)
enthält nur die erforderlichen Elemente für diesen Unterschied. Das Kürzen erzeugt weitere
Pflichtfeldfehler. Bei `+14:00` stimmen die Meldungen überein.

### Rundung des Positionsbetrags · [bereits als Issue #3 erfasst](https://github.com/viz-johannes-graf/E-Rechnungs-Validator-in-Rust/issues/3)

Von 170 Preisänderungen mit 18 Nachkommastellen zeigt keine einen Unterschied. Bei 19 Stellen
weichen die Meldungen in 134 von 170 Fällen ab (66 UBL, 66 CII, zwei PDF). 55-mal warnt nur
Java, 55-mal nur Rust und 24-mal nennen beide unterschiedliche Summen in Warnung 10. Alle Urteile
stimmen überein. Mustangs `LineCalculator` rundet bei der Division auf 18 Stellen mit `HALF_UP`,
dann auf Cent. [Decimal::div](../../src/decimal.rs) kann bei der [Nachrechnung](../../src/mustang/arithmetic.rs)
mehr als 18 Nachkommastellen behalten. Die drei Beispiele `klein-preis*.xml` zeigen alle drei Fälle.

## Stichprobe und Dateien

Die [KoSIT-Testsuite v2026-08-31](https://github.com/itplr-kosit/xrechnung-testsuite/tree/v2026-08-31/src/test/business-cases/standard)
liefert zwölf Rechnungspaare. `ubl04` und `cii04` stehen etwa für `01.04a-INVOICE_ubl.xml` und
`01.04a-INVOICE_uncefact.xml`. Das [ZUGFeRD-Beispiel](https://raw.githubusercontent.com/ZUGFeRD/corpus/031269e9c4f15dc1ce79da7e4b3f7dd5d294f059/ZUGFeRDv2/correct/Mustangproject/MustangGnuaccountingBeispielRE-20201121_508.pdf)
stammt aus dem Schnellstart. Insgesamt entstehen 4.972 UBL-, 4.972 CII- und 724 PDF-Varianten.

[varianten.py](varianten.py) ersetzt genau einen Bytebereich der jeweiligen Vorlage. Möglich sind
Entfernen und Doppeln, Vertauschen benachbarter Elemente, Leerwerte, lokale Namensräume,
Codelisten, Datumsformate, Steuersatz, Steuerkategorie, ±0,01 und Beträge um die Rundungsgrenze.
Die Auswahl wechselt zwischen den Arten und sortiert innerhalb jeder Art nach einem Hash mit
Seed `20260831`. Zu 400 Varianten je XML und 700 im PDF kommen alle 28 Null- und 340 Preisproben.
Die geänderten XML-Inhalte sind wohlgeformt und paarweise verschieden. Im PDF werden außerdem
die Länge, die Größenangabe und die Querverweise an den geänderten Anhang angepasst.

- `eingaben.jsonl` enthält je Variante die Kennung, die Änderung mit Bytepositionen und den XML-Hash.
- `xml/`, `anhang/` und `pdf/` enthalten die Eingaben, `kosit/`, `mustang/`, `rust-k/` und `rust-m/` die Berichte.
- `ergebnis.md` zeigt die Anzahlen. `abweichungen.jsonl` enthält alle Differenzen samt Filtergrund
  und `befunde.tsv` die verbleibenden Fälle. Die Zahl in Klammern bei Warnung 10 ist der errechnete Zahlbetrag.
- `xml/klein-*.xml` und `beispiele.tsv` enthalten die verkleinerten Fälle und ihre Ergebnisse.
  Die [Ableitungen](lauf.py) teilen sich zwei erfundene XML-Vorlagen. Bei der Verkleinerung blieben
  die abweichende Regel und bei den FN auch die unterschiedlichen Urteile erhalten.
