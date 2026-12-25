# Mutationstest mit KoSIT und Mustang

**In allen 10.668 Varianten urteilt der Prüfkern wie der KoSIT-Validator. Von Mustang weicht er in 13
Fällen ab: Dort bricht Mustang eine Regel ab und hält die Rechnung trotzdem für gültig.** Auch bei den
Meldungen bleiben nur die [bereits beschriebenen Unterschiede](../README.md#prüfberichte).

Der erste Lauf zeigte drei Fehler im Prüfkern. [Sie sind behoben.](#was-der-erste-lauf-zeigte)
Die Stichprobe enthält absichtlich viele Grenzfälle. Aus ihr lässt sich keine Fehlerquote für den
Rechnungseingang ableiten.

## Wiederholen

Im Wurzelordner des Repos mit Rust ab 1.88, JDK 21 und Python ab 3.10 ohne Zusatzpakete ausführen.

```bash
python -B abgleich/mutationen/lauf.py
```

Der Befehl baut den Prüfkern und das Beispiel `berichte`. Er lädt fünf Dateien nach
`target/abgleich` und prüft bei jedem Lauf die [festen SHA-256-Prüfsummen](lauf.py).
Jeder Lauf bekommt dort einen eigenen Ordner `mutation-…`. Etwa 2 GB Platz vorsehen.
Unter Windows darf der Pfad zum Repo höchstens etwa 110 Zeichen lang sein, sonst werden einzelne
Dateinamen zu lang.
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
Aussortiert sind die bereits beschriebenen Unterschiede.

| Vergleich | Gleich | FP | FN | Meldungen | Kein Ergebnis | Aussortiert |
|---|---:|---:|---:|---:|---:|---:|
| KoSIT gesamt | 10.591 | 0 | 0 | 77 | 0 | 0 |
| KoSIT bereinigt | 10.591 | 0 | 0 | 0 | 0 | 77 |
| Mustang gesamt | 9.414 | 13 | 0 | 1.241 | 0 | 0 |
| Mustang bereinigt | 9.414 | 0 | 0 | 0 | 0 | 1.254 |

Die [Berichtsauswertung](../../examples/berichte.rs) vergleicht die KoSIT-Empfehlung
(`accept` oder `reject`) und bei Mustang die `summary`-Urteile. Bei PDF müssen beide Teile gültig sein.
Sie übernimmt die [Normalisierung des Abgleichs](../../examples/gemeinsam/aussagen.rs), behält für
die Rohzählung aber auch `PROCESSING_ERROR`. Kennung, Einstufung, Stelle, Text und Häufigkeit der
Meldungen zählen. Reihenfolge, Laufzeit und Darstellung bleiben außen vor.

Die [Filter](auswertung.py) erkennen 77 KoSIT-Regelabbrüche. Bei Mustang entfallen 890 Fälle auf
abgebrochene Regeln, darunter sämtliche 13 FP. Weitere 75 betreffen Java-Ausnahmen, 285 die
Klammern im Attribut `criterion` und vier den Wortlaut bei leerem Profil. Eine Ausnahme 22 allein
genügt nicht zum Aussortieren. So fällt auf, wenn der Prüfkern eine Regel abbricht, die Java auswertet.

## Was der erste Lauf zeigte

Nach dem Aussortieren blieben 166 Unterschiede. Sie gingen auf drei Fehler im Prüfkern zurück, die seither
behoben sind. Die Rundung war schon vorher bekannt. Die [damalige Liste](https://github.com/viz-johannes-graf/E-Rechnungs-Validator-in-Rust/blob/9f579ed1f42f4bf37c245d1f0e97d18dfbbaaebc/abgleich/mutationen/befunde.tsv)
nennt jeden einzeln.

| Fehler | Was falsch war | Unterschiede |
|---|---|---|
| Negative Null, [Issue #9](https://github.com/viz-johannes-graf/E-Rechnungs-Validator-in-Rust/issues/9) | Rechnungen in CII mit einem Betrag wie `-0.00` nahm der Prüfkern an. Beide Java-Werkzeuge lehnen sie ab, z. B. nach BR-CO-14. | 18 falsche Annahmen in 10 Varianten, 4 andere Meldungen |
| Zeitzone, [Issue #10](https://github.com/viz-johannes-graf/E-Rechnungs-Validator-in-Rust/issues/10) | Bei einem Datum mit `+14:01` brach er BR-29 und BR-30 ab. Mustang wertet sie aus. | 10 andere Meldungen |
| Rundung, [Issue #3](https://github.com/viz-johannes-graf/E-Rechnungs-Validator-in-Rust/issues/3) | Bei Stückpreisen knapp neben einem halben Cent fehlte Warnung 10, kam zusätzlich oder nannte eine andere Summe. | 134 andere Meldungen |

- **Negative Null:** Vergleicht eine Regel einen Wert aus der Rechnung mit einer Zahl, steht −0 bei Saxon
  vor 0 (`UntypedNumericComparer`). Zwischen zwei Zahlen sind beide gleich. Auch das Runden eines negativen
  Betrags kann −0 ergeben. Im [kleinen CII-Beispiel](beispiele/null.xml) genügt `0` statt `-0.0`, damit
  alle vier Prüfungen die Rechnung annehmen.
- **Zeitzone:** Die Schema-Prüfer lehnen `+14:01` ab, Saxon liest es trotzdem als Datum, bis `+14:59`. Das
  [kleine Beispiel](beispiele/zeitraum.xml) enthält nur, was dafür nötig ist, deshalb fehlen ihm Pflichtfelder.
- **Rundung:** Mustang rundet einen Positionsbetrag erst auf 18 Nachkommastellen, dann auf Cent. Bei
  Stückpreisen mit 18 Stellen gab es deshalb keinen Unterschied, bei 19 Stellen in 134 von 170 Fällen.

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
  und `befunde.tsv` die verbleibenden Fälle, zurzeit also nur die Überschrift. Die Zahl in Klammern bei
  Warnung 10 ist der errechnete Zahlbetrag.
- `xml/klein-*.xml` und `beispiele.tsv` enthalten die verkleinerten Fälle und ihre Ergebnisse.
  Die [Ableitungen](lauf.py) teilen sich zwei erfundene XML-Vorlagen. Jeder verkleinerte Fall zeigte vor der
  Korrektur noch denselben Fehler wie die ganze Rechnung.
