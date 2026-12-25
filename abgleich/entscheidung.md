# Wann empfiehlt der Prüfkern eine manuelle Prüfung?

Eine konforme Rechnung irrtümlich zurückzuweisen ist für den Rechnungseingang besonders
problematisch. Deshalb haben wir geprüft, wie oft die zusätzliche Rust-Methode
[`report.decision()`](../README.md#wann-eine-rechnung-zur-manuellen-prüfung-geht) bei einem
positiven Referenzurteil eine Ablehnung empfiehlt.

**In 897 Prüfungen mit positivem Referenzurteil ergab sich keine automatische Ablehnung.**
Der Prüfkern empfahl 876-mal die Weiterverarbeitung und 21-mal eine manuelle Prüfung.
Diese 21 Fälle haben wir einzeln untersucht.

**Nachtrag:** Die Zahlen zeigen den Prüfkern, bevor Issue #1 und #2 behoben waren. Seither weist er im
KoSIT-Modus alle 20 Dateien mit einem Doppelpunkt im Namen einer Verarbeitungsanweisung zurück. Teilt ein
CDATA-Abschnitt die Profilkennung, gibt er im Mustang-Modus kein Ergebnis mehr und damit auch keine Empfehlung.

## Was gezählt wurde

Eine Prüfung ist ein Paar aus Datei und Prüfmodus. Die 878 XML-Dateien liefen jeweils durch
KoSIT und Mustang, die 95 PDF-Dateien nur durch Mustang. Das ergibt 1.851 Prüfungen.
Die Stichprobe enthält gezielt veränderte Testdateien. Aus den Zahlen lässt sich keine
Fehlerquote für den Rechnungseingang ableiten.

| Referenz und Urteil | Prüfungen | `Accept` | `Review` | `Reject` |
|---|---:|---:|---:|---:|
| KoSIT empfiehlt die Annahme | 437 | 417 | 20 | 0 |
| Mustang bewertet die XML-Rechnung als gültig | 430 | 429 | 1 | 0 |
| Mustang bewertet PDF und XML als gültig | 30 | 30 | 0 | 0 |
| **Mit positivem Referenzurteil** | **897** | **876** | **21** | **0** |
| KoSIT empfiehlt die Zurückweisung | 441 | 20 | 78 | 343 |
| Mustang bestätigt die Gültigkeit der XML-Rechnung nicht | 448 | 6 | 82 | 360 |
| Mustang meldet mindestens einen ungültigen oder fehlenden Teil im PDF | 65 | 1 | 15 | 49 |
| **Ohne positives Referenzurteil** | **954** | **27** | **175** | **752** |
| **Alle Prüfungen** | **1.851** | **903** | **196** | **752** |

Die Referenz ist bei KoSIT das Element `accept` im Bewertungsabschnitt. Der Bericht kann
zugleich `valid="false"` enthalten. Bei Mustang zählt für eine XML-Datei das Gesamturteil.
Bei einem PDF müssen sowohl der PDF-Teil als auch die eingebettete Rechnung gültig sein.
Ein positives Referenzurteil allein belegt deshalb keine vollständige Normkonformität.

## Was die 21 Fälle erklärt

Alle 21 Eingaben sind Varianten von zwei öffentlichen Beispielen aus der XRechnung-Testsuite,
je einem in [UBL](https://github.com/itplr-kosit/xrechnung-testsuite/blob/v2026-08-31/src/test/business-cases/standard/01.01a-INVOICE_ubl.xml)
und [CII](https://github.com/itplr-kosit/xrechnung-testsuite/blob/v2026-08-31/src/test/business-cases/standard/01.01a-INVOICE_uncefact.xml).
Für jede Eingabe haben wir auf einer Kopie nur die betreffende Änderung rückgängig gemacht.

### 20 KoSIT-Prüfungen mit abweichender Einstufung der Maßeinheit

In 18 Dateien war das Attribut `unitCode` leer, in zwei stand `xpp` statt `XPP`.
Je zehn Dateien verwendeten UBL und CII. Einige Varianten änderten zusätzlich das XML-Präfix
oder die betroffene Rechnungsposition.

Die [Spezifikation XRechnung 3.0.2, BT-130](https://xeinkauf.de/app/uploads/2024/07/302-XRechnung-2024-06-20.pdf#page=58)
verlangt einen Code aus den vorgegebenen Listen. Alle 20 Dateien verletzten die Regel
`BR-CL-23`. In der [KoSIT-Konfiguration](https://github.com/itplr-kosit/validator-configuration-xrechnung/blob/v2026-08-31/scenarios.xml)
steht für die betroffenen Szenarien die folgende Einstufung.

```xml
<customLevel level="warning">BR-CL-23</customLevel>
```

Damit lassen sich die unterschiedlichen Ergebnisse derselben Rechnung erklären.

| Frage | Ergebnis für alle 20 Dateien |
|---|---|
| Meldet die Regel einen Fehler? | Ja, `BR-CL-23` |
| Empfiehlt KoSIT die Annahme? | Ja, die Konfiguration toleriert diesen Fehler. |
| Wie entscheidet die Rust-Bibliothek im KoSIT-Modus? | `Review`, weil Regel und Konfiguration den Fehler unterschiedlich einstufen. |
| Wie bewertet Mustang die Rechnung? | Ungültig. Im Mustang-Modus ergibt sich in Rust `Reject`. |

Mit dem ursprünglichen Wert `XPP` bestanden alle 20 Kontrollkopien beide Prüfungen.
Bei einer echten Rechnung muss die Einheit zur abgerechneten Leistung passen. Ein leeres Feld
lässt sich daher nicht pauschal durch `XPP` ersetzen.

### Eine Mustang-Prüfung mit einem Zusatz in der Profilkennung

Beim UBL-Fall `u-split-08` enthielt das Feld `CustomizationID` (BT-24) den Zusatz `#other`.
Wir haben zusätzlich eine Variante mit demselben Textwert ohne [CDATA](https://www.w3.org/TR/xml/#sec-cdata-sect)
geprüft. Nur die Schreibweise änderte sich.

| Ende der Profilkennung im XML | Java-Mustang | KoSIT | `decision()` in beiden Rust-Modi |
|---|---|---|---|
| `xrechnung_3.0<![CDATA[#other]]>` | Gültig mit Warnung `BR-DE-21` | Kein passendes Szenario | `Review` |
| `xrechnung_3.0#other` | Version nicht unterstützt | Kein passendes Szenario | `Review` |
| `xrechnung_3.0` | Gültig | Annehmen | `Accept` |

Java-Mustang gab die Profilkennung im ersten Bericht ohne den Zusatz aus. Der Rust-Prüfer
las in beiden Schreibweisen den vollständigen Textwert. Ohne eindeutige Zuordnung zu einem
Prüfprofil bleibt die Konformität offen. Die Abweichung ist in
[Issue #2](https://github.com/viz-johannes-graf/E-Rechnungs-Validator-in-Rust/issues/2) beschrieben.

Insgesamt haben wir die 21 Eingaben, die 21 Kontrollkopien und die zusätzliche Schreibweise
in beiden Modi mit Java und Rust geprüft. Alle 21 Kontrollkopien bestanden die Prüfungen.
Keiner der untersuchten Fälle belegt eine fälschliche Ablehnung einer konformen Rechnung.

## Wo Rust trotz fehlender Bestätigung die Weiterverarbeitung empfiehlt

Die 27 Fälle in der Gegenrichtung verteilen sich auf drei Ursachen.

- **20 XML-Dateien** enthielten einen Doppelpunkt im Namen einer XML-Verarbeitungsanweisung.
  Java-KoSIT wies sie zurück, Rust nahm sie an. Siehe
  [Issue #1](https://github.com/viz-johannes-graf/E-Rechnungs-Validator-in-Rust/issues/1).
- **Vier XML-Dateien und ein PDF** enthielten CDATA in der Profilkennung. Die Prüfer wählten
  unterschiedliche Regeln. Diese Fälle gehören ebenfalls zu Issue #2.
- **Zwei XML-Dateien** enthielten Leerraum in Base64-Daten. Java-Mustang meldete beim
  Nachrechnen eine Ausnahme. Beide Rust-Modi und Java-KoSIT akzeptierten die Dateien.

Diese Unterschiede bestehen bereits in den zugrunde liegenden Prüfberichten.
Die [Lean-Beweise](../lean/README.md) betreffen die Entscheidung aus gegebenen Befunden.
Sie garantieren weder die richtige Wahl des Profils noch die korrekte Auswertung jeder Regel.

## Prüfstand und Wiederholung

Der Vergleich vom 25. Dezember 2026 verwendete Java 21,
[KoSIT 1.6.3](https://github.com/itplr-kosit/validator/releases/tag/v1.6.3),
[XRechnung 3.0.2, Konfiguration vom 31. August 2026](https://github.com/itplr-kosit/validator-configuration-xrechnung/releases/tag/v2026-08-31)
und [Mustang 2.26.0](https://github.com/ZUGFeRD/mustangproject/releases/tag/core-2.26.0).
Die vollständige Stichprobe und die erzeugten Berichte liegen außerhalb des Repositories.

Für eine gezielte Wiederholung genügt eines der oben verlinkten Beispiele. In einer Kopie
lässt sich das erste `unitCode="XPP"` durch `unitCode=""` oder `unitCode="xpp"` ersetzen.
Für den Profiltest wird im unveränderten UBL-Beispiel ausschließlich das Ende von
`CustomizationID` wie in der Tabelle variiert. Die [Anleitung zum Abgleich](README.md)
beschreibt die Aufrufe der Referenzwerkzeuge. Für die zusätzliche Empfehlung ist in der
Rust-Bibliothek [`report.decision()`](../README.md#wann-eine-rechnung-zur-manuellen-prüfung-geht)
auszuwerten. Die Kommandozeile gibt weiterhin das ursprüngliche Urteil aus.
