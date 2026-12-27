# Abgleich mit den Java-Werkzeugen

Der Prüfkern soll zum selben Ergebnis kommen wie der KoSIT-Validator und Mustang. Verglichen sind die fertigen
Prüfberichte und außerdem die Bibliotheken dahinter, jede für sich: Xerces (XML und XML Schema), Saxon
(Schematron) und veraPDF (PDF/A).

Dieser Ordner enthält die Java-Programme dafür. Ihre Gegenstücke in Rust liegen in [`examples`](../examples). Diese
Seite nennt die Ergebnisse, die Befehle zum Nachmachen und alle bekannten Unterschiede.

## Ergebnisse

| Vergleich mit | Umfang | Unterschiede |
|---|---|---|
| KoSIT-Validator 1.6.3 | 19.979 Berichte | 3 Berichte, nur in der Schreibweise des Dateinamens |
| Mustang 2.27.0, Rechnung als XML | 10.362 Berichte | 1 anderes Urteil, [geklärt](#mustang-rechnung-als-xml); zu einer Datei gibt der Prüfkern keines ab |
| Mustang 2.27.0, Rechnung im PDF | 263 Berichte | kein anderes Urteil; zu 10 Dateien gibt der Prüfkern keines ab |
| veraPDF 1.30.4 | [Testsammlung von veraPDF](https://github.com/veraPDF/veraPDF-corpus): 2.907 Dateien, je drei Profile | kein anderes Urteil; zu 5 Dateien gibt der Prüfkern keines ab |

- Die XML-Dateien sind öffentliche Testrechnungen, erfundene Beispiele und maschinell veränderte Fassungen davon, die
  PDF-Dateien öffentliche und erfundene Beispiele. Echte Rechnungen sind zusätzlich verglichen, aber nur lokal: In
  diesem Repo liegt keine.
- Dazu kommen rund 50.000 **Sonden**: kleine PDF-Dateien zu je einer Frage, z. B. welche Breite ein Zeichen hat, das
  in der Schrift fehlt. So ist ermittelt, was veraPDF und Mustang in Zweifelsfällen tun. Verglichen sind sie mit
  veraPDF 1.30.2; die Auswahl bei den [Tests](../tests/pdfa/README.md) ist es auch mit 1.30.4.
- Außerdem haben veraPDF 1.30.2 und der Prüfkern über 60.000 **zufällig veränderte** PDF-Dateien und 33.000 zufällig
  veränderte Unterschriften geprüft. Fehler, die dabei auffielen, sind behoben. Seither war das Urteil immer dasselbe,
  wenn beide eines abgaben.
- In über 2 Millionen Läufen mit zufällig beschädigten Dateien stürzte der Prüfkern kein einziges Mal ab.

Ein [gesonderter Abgleich der Verarbeitungsempfehlung](entscheidung.md) untersucht an 1.851 Prüfungen,
wann `report.decision()` eine Rechnung zur manuellen Prüfung gibt. Er erklärt auch Unterschiede bei
Base64-Anhängen und zwei, die seither behoben sind: bei XML-Verarbeitungsanweisungen und Profilkennungen mit CDATA.

Der [Mutationstest](mutationen/README.md) prüft 10.668 Varianten öffentlicher Rechnungen, in denen je eine Angabe
verändert ist. Der erste Lauf zeigte drei Fehler, die seither behoben sind. Übrig sind nur Unterschiede, die auf dieser
Seite stehen. Ein einziger Befehl erzeugt die Varianten und vergleicht den Prüfkern mit beiden Java-Werkzeugen.

## Vorbereitung

Nötig sind Rust, ein JDK ab Version 21 und die beiden Java-Werkzeuge. Was beim Vergleich entsteht, kommt nach
`target/abgleich`; Git beachtet diesen Ordner nicht. **Alle Befehle auf dieser Seite laufen dort**, unter Windows in
Git Bash.

```bash
cargo install --path . --locked
mkdir -p target/abgleich && cd target/abgleich
curl -Lo validator-standalone.jar https://github.com/itplr-kosit/validator/releases/download/v1.6.3/validator-1.6.3-standalone.jar
curl -Lo Mustang-CLI.jar https://github.com/ZUGFeRD/mustangproject/releases/download/core-2.27.0/Mustang-CLI-2.27.0.jar
```

Die Java-Programme muss man nicht eigens übersetzen, das tut `java` beim Aufruf. Viele Befehle brauchen eine Liste
wie `rechnungen.txt`. Sie nennt je Zeile den Pfad einer Datei. Namen in Großbuchstaben sind Platzhalter:
`KONFIGURATION` ist der Ordner mit der Prüfkonfiguration der KoSIT; woher man sie bekommt, steht im
[Schnellstart](../README.md#schnellstart).

## XML-Dokumente

`dokumente.txt` enthält je Zeile ein kleines, meist fehlerhaftes XML-Dokument, `dokumente.tsv` dahinter die Meldung
von Xerces. Der Test `xml::parse::tests::meldet_fehler_wie_xerces` prüft Wortlaut und Stelle und nennt die Ausnahmen.
Nach Änderungen die Solldatei neu erzeugen:

```bash
java -Duser.language=en ../../abgleich/Dokumente.java ../../abgleich/dokumente.txt ../../abgleich/dokumente.tsv
```

## Ausdrücke

`ausdruecke.txt` enthält XPath-Ausdrücke, `ausdruecke.tsv` dahinter jeweils das Ergebnis von Saxon. Der Test
`xpath::tests::rechnet_wie_saxon` prüft, dass der Prüfkern dasselbe liefert. Nach Änderungen die Solldatei neu
erzeugen:

```bash
java -Duser.timezone=UTC -cp validator-standalone.jar ../../abgleich/Ausdruecke.java ../../abgleich/ausdruecke.xml ../../abgleich/ausdruecke.txt ../../abgleich/ausdruecke.tsv
```

Datumswerte ohne Zeitzone gelten im Prüfkern immer als UTC. Saxon nimmt die Zeitzone des Rechners, daher die Angabe
im Aufruf.

## Schematron-Regeln

`Regeln.java` wendet eine kompilierte Schematron-Datei auf viele Rechnungen an und schreibt je Rechnung eine Zeile
mit allen Befunden. `examples/abgleich.rs` schreibt dasselbe mit dem Prüfkern; beide Dateien müssen gleich sein.
`REGELN.xsl` ist z. B. `KONFIGURATION/resources/ubl/2.1/xsl/EN16931-UBL-validation.xsl`:

```bash
java -Xss32m -cp validator-standalone.jar ../../abgleich/Regeln.java REGELN.xsl rechnungen.txt saxon.tsv
cargo run --release --example abgleich -- REGELN.xsl rechnungen.txt pruefkern.tsv
diff saxon.tsv pruefkern.tsv
```

So entstehen auch die Sollwerte in [`tests/regeln`](../tests/regeln), je einmal mit `skeleton` und `schxslt`:

```bash
cp ../../tests/regeln/rechnung.xml . && echo rechnung.xml > rechnungen.txt
java -Xss32m -cp validator-standalone.jar ../../abgleich/Regeln.java ../../tests/regeln/skeleton.xsl rechnungen.txt ../../tests/regeln/skeleton.tsv
```

## XML Schema

`Schema.java` prüft viele Dateien mit dem Schema-Prüfer des JDK und schreibt je Datei eine Zeile mit allen Meldungen
samt Zeile und Spalte. `examples/schema.rs` schreibt dasselbe mit dem Prüfkern.

```bash
java -Duser.language=en ../../abgleich/Schema.java ORDNER/SCHEMA.xsd rechnungen.txt xerces.tsv
cargo run --release --example schema -- ORDNER/SCHEMA.xsd rechnungen.txt pruefkern.tsv
diff xerces.tsv pruefkern.tsv
```

`tests/schema/probe.xsd` enthält jede Eigenschaft, die der Prüfkern unterstützt. Die Solldatei `probe.txt` dazu hat
eine Meldung je Zeile:

```bash
echo ../../tests/schema/probe.xml > rechnungen.txt
java -Duser.language=en ../../abgleich/Schema.java ../../tests/schema/probe.xsd rechnungen.txt xerces.tsv
tr '\t' '\n' < xerces.tsv | sed 1d > ../../tests/schema/probe.txt
```

Bekannte Unterschiede:

- **DOCTYPE:** Der Prüfkern lehnt Rechnungen mit einer DTD ab, das JDK liest sie in der Grundeinstellung.
  KoSIT-Validator und Mustang verbieten sie ebenfalls.
- **Spalte bei alten Zeilenenden:** Endet eine Zeile nur mit einem Wagenrücklauf (CR ohne LF), zählt Xerces die Spalte
  der Folgezeile um eins zu niedrig. Der Prüfkern zählt richtig; die Zeile stimmt überein.

## Prüfberichte

Java-Werkzeug und Prüfkern prüfen dieselben Rechnungen; `examples/berichte.rs` vergleicht danach die Berichte aus
zwei Ordnern: Szenario oder Profil, Prüfschritte, jede Meldung mit Kennung, Einstufung, Stelle und Text, Angaben zur
Rechnung und Bewertung. Verglichen wird nicht, was sich unterscheiden muss (Zeitpunkt, Dauer, Name des Prüfprogramms)
oder nur der Darstellung dient (HTML).

### KoSIT-Validator

```bash
mkdir -p kosit pruefkern-kosit
java -Duser.language=en -jar validator-standalone.jar -s KONFIGURATION/scenarios.xml -r "$(cd KONFIGURATION && pwd)" -o kosit RECHNUNGEN
pruefkern kosit --scenarios KONFIGURATION/scenarios.xml --output-dir pruefkern-kosit RECHNUNGEN
cargo run --release --example berichte -- kosit pruefkern-kosit
```

`RECHNUNGEN` ist ein Ordner mit XML-Dateien. Hinter `-r` braucht der KoSIT-Validator den vollständigen Pfad. In
Skripten unter Windows gehört vor den Aufruf `printf "" |`, sonst bricht er ab.

Bekannte Unterschiede:

- **Abgebrochene Regeln:** Lässt sich eine Regel nicht auswerten, etwa weil ein Betrag doppelt vorkommt, weisen beide
  die Rechnung zurück. Der KoSIT-Validator lässt den Prüfschritt dabei als gültig und ohne Meldung stehen; der
  Prüfkern nennt Regel und Grund (`PROCESSING_ERROR`).
- **Unlesbares XML:** Der Prüfkern nennt Zeile und Spalte des Fehlers. Kein Ergebnis gibt es bei Zeichenkodierungen, die
  er nicht kennt, bei XML 1.1 und bei Namen, die mit einem Doppelpunkt beginnen. Manches davon liest das JDK.
- **Sehr große oder aufwendige Rechnungen:** Auch hier gibt es kein Ergebnis, siehe
  [Fremde Dateien](../README.md#fremde-dateien).
- **Angaben zur Datei:** Als Bezug steht nur der Dateiname im Bericht, nicht der ganze Pfad. Die Uhrzeit ist UTC.
  Die Prüfsumme gilt immer für die ganze Datei. Beim KoSIT-Validator fehlt darin der Rest, wenn er mitten in der Datei
  zu lesen aufhört.
- **HTML:** Eingebettete Anlagen erscheinen nicht als Text.

### Mustang: Rechnung als XML

Mustang prüft je Aufruf eine Datei. `RECHNUNGEN` ist ein Ordner mit XML- oder PDF-Dateien:

```bash
mkdir -p mustang pruefkern-mustang
for f in RECHNUNGEN/*; do name=$(basename "$f"); java -Duser.language=en -Dstdout.encoding=UTF-8 -jar Mustang-CLI.jar --action validate --no-notices --source "$f" > "mustang/${name%.*}-report.xml" < /dev/null; done
pruefkern mustang --rules Mustang-CLI.jar --output-dir pruefkern-mustang RECHNUNGEN
cargo run --release --example berichte -- mustang pruefkern-mustang
```

Von den 10.362 Berichten sind 9.162 völlig gleich. Ein Urteil weicht ab, denn Mustang liest UTF-16 nicht. Eine Datei
ist eine Bestellung, dazu gibt der Prüfkern kein Ergebnis. Alle Unterschiede gehen auf diese Punkte zurück:

- **Abgebrochene Regeln:** Lässt sich eine Regel nicht auswerten, etwa weil ein Betrag keine Zahl ist, weisen beide die
  Rechnung zurück und nennen den Grund, jeder mit eigenen Worten (`exception` mit der Nummer der Regeldatei: 4, 24 oder
  27). Mustang hört danach auf zu prüfen. Der Prüfkern wertet die übrigen Regeldateien noch aus und rechnet nach; er
  meldet dann manchmal mehr, und nur er nennt Profil und Zahl der Regeln (`info`).
- **Abstürze:** Fehlen das Profil, die Summen oder in UBL der Artikel einer Position, stürzt Mustang ab (Meldung 22).
  Der Prüfkern liefert dann ein Ergebnis.
- **Nachrechnen:** Eine unlesbare Zahl nimmt Mustang als 0, beim Zahlbetrag auch eine mit Leerraum davor oder dahinter.
  Der Prüfkern rechnet bei unlesbaren Zahlen nicht nach; die Regeln melden den Fehler ohnehin. Die Summe der Positionen
  in Meldung 10 geht bei Mustang nicht auf, wenn eine Rechnung Gruppen oder reine Angaben enthält, denn es zählt sie mit
  auf. Der Prüfkern nennt nur Positionen, die zur Summe gehören.
- **Geteilte Profilkennung:** Unterbricht ein CDATA-Abschnitt oder ein Kommentar die Kennung (BT-24), liest Mustang nur
  einen Teil davon und wählt danach die Regeln. Der Prüfkern gibt kein Ergebnis.
- **Unlesbares XML:** Mustang meldet dann, die Datei enthalte weder `%PDF` noch `<?xml`, auch wenn das nicht stimmt. Der
  Prüfkern nennt Zeile und Spalte des Fehlers (Meldung 8).
- **Bedingung im Bericht (`criterion`):** Geschweifte Klammern in einem Muster wie `[0-9]{2}` verliert Mustang. Der
  Prüfkern zeigt die Bedingung so, wie sie in der Regeldatei steht.
- **Falsches Profil (Meldung 25):** Besteht es nur aus Leerraum, endet die Meldung bei Mustang mit nichts, beim Prüfkern
  mit „(none given)“. Bei ZUGFeRD 1.0 bringt Mustang sie zweimal.
- **Kodierung:** Mustang liest jede Datei als UTF-8, der Prüfkern beachtet die Angabe in der Datei. Nur er kann deshalb
  Rechnungen in UTF-16 prüfen. Bytes, die kein UTF-8 sind, übergeht Mustang; der Prüfkern weist die Rechnung zurück, wie
  der KoSIT-Validator.
- **Bestellungen (Order-X)** prüft der Prüfkern nicht; er bricht ohne Ergebnis ab.

### Mustang: Rechnung im PDF

Die Befehle sind dieselben. In 243 der 263 Berichte stimmen das Urteil und alle Meldungen überein, zehn nennen bei
gleichem Urteil andere Meldungen. Zu den übrigen zehn Dateien gibt der Prüfkern kein Ergebnis: Eine ist eine
Bestellung, in neun haben die Zeichentabellen (CMaps) der Schriften einen Schreibfehler, den veraPDF hinnimmt
(`define resource` statt `defineresource`).

So geht Mustang mit einem PDF um, und der Prüfkern ebenso:

- **Art der Datei:** Beginnt sie genau mit `%PDF`, gilt sie als PDF, sonst als XML. Unter 32 Bytes ist sie zu klein
  (Meldung 5).
- **Stufe:** Sie ergibt sich aus `pdfaid:part` und `pdfaid:conformance` in den Metadaten, sonst aus der Angabe zu
  PDF/UA, sonst gilt PDF/A-1b. Nur bei PDF/A-3 prüft der Prüfkern auch das Format; alles andere ist ein Fehler
  (Meldung 23).
- **Angaben zur Rechnung in den Metadaten:** Die Werte müssen genau stimmen, auch in Groß- und Kleinschreibung. Es
  zählt nur der Name der Angabe, nicht ihr Namensraum oder ihre Stelle. Steht eine Angabe mehrfach da, genügt eine
  richtige.
- **Eingebettete Rechnung:** Mustang sucht sie nur in den oberen beiden Ebenen von `/EmbeddedFiles`. Von mehreren gilt
  die letzte. Ein fehlerhafter Eintrag beendet die Suche; was davor steht, zählt.
- **Name der Rechnung:** `factur-x.xml`, `zugferd-invoice.xml`, `ZUGFeRD-invoice.xml`, `xrechnung.xml`, `order-x.xml`
  oder `cida.xml`. Er steht in `/UF`, sonst in `/F`, `/DOS`, `/Mac` oder `/Unix`.
- **UBL:** Eine Rechnung in UBL ist im PDF ein Fehler (Meldung 17), auch wenn sie sonst stimmt.
- **Verstöße gegen PDF/A:** Der Bericht zeigt höchstens 100 Stellen je Regel; `failedChecks` nennt, wie viele es sind.

Bekannte Unterschiede:

- **Gesamturteil:** Das letzte `summary` im Bericht gilt beim Prüfkern für PDF und Rechnung zusammen. Bei Mustang
  steht dort nur das Urteil zur Rechnung.
- **Beschädigtes PDF:** Lässt sich eine Datei nicht öffnen, nennt der Prüfkern den Grund (Meldung 7) und sucht keine
  Rechnung darin. Mustang repariert die Datei dafür und prüft die Rechnung noch. Ungültig ist die Datei bei beiden.
- **Abgeschnittenes PDF:** Endet die neueste Fassung vor ihrem `%%EOF`, liest Mustang die davor, veraPDF aber die
  neueste. Der Prüfkern gibt dann kein Ergebnis. Mustang sucht nur in den letzten 2.048 Bytes; steht das `%%EOF` der
  vorigen Fassung weiter vorn, lesen alle die neueste.
- **Programm, das die Datei erzeugt hat (`signature`):** Mustang rät es aus dem PDF, der Prüfkern lässt es weg.
- **Zahl der bestandenen Prüfungen (`passedChecks`):** Sie weicht in den meisten Berichten etwas ab. Woran das liegt,
  steht unter [PDF/A](#pdfa).
- **Metadaten:** Sind sie kein richtiges XML, z. B. weil ein Präfix nicht erklärt ist, meldet der Prüfkern immer 28.
  Mustang meldet stattdessen manchmal, dass einzelne Angaben fehlen.
- **Eingebettete Rechnung:** Der Prüfkern liest auch UTF-16, Mustang bricht dabei ab (Meldung 22). Bei fehlerhaftem
  XML nennt er Zeile und Spalte statt des Java-Fehlers. Ist der Datenstrom beschädigt, gibt er kein Ergebnis.
- **Reihenfolge:** Verstöße gegen PDF/A stehen in anderer Folge im Bericht, und die Nummern in `EmbeddedFiles[…]`,
  `indirectObjects[…]` und `values[…]` sind andere. veraPDF nimmt sie aus einer Streutabelle, der Prüfkern aus der
  Datei.

## PDF/A

`Pdfa.java` zählt mit veraPDF, wie oft jede Regel eingehalten und wie oft sie verletzt ist. `examples/pdfa.rs` tut
dasselbe mit dem Prüfkern und braucht dazu die Prüfprofile und Tabellen aus Mustang:

```bash
mkdir amtlich && (cd amtlich && jar xf ../Mustang-CLI.jar font/ org/verapdf/pdfa/validation/ && cp -r org/verapdf/pdfa/validation profile)
```

`PDFS` ist ein Ordner mit PDF-Dateien:

```bash
ls PDFS/*.pdf > pdfs.txt
java -cp Mustang-CLI.jar ../../abgleich/Pdfa.java pdfs.txt verapdf.tsv
cargo run --release --example pdfa -- amtlich/profile pdfs.txt > pruefkern.tsv
diff verapdf.tsv pruefkern.tsv
```

Jede Zeile nennt Datei, Profil (`3a`, `3b` oder `3u`), Urteil und je Regel zwei Zahlen: eingehalten/verletzt. Bricht
eine Prüfung ab oder dauert sie bei veraPDF länger als 60 Sekunden, steht dort `FEHLER`.

In der Testsammlung von veraPDF stimmt jedes Urteil überein. In 6.528 der 8.721 Vergleiche sind auch alle Zahlen
gleich. Wo nur die Zahlen abweichen, liegt es fast immer hieran:

- **Angaben zum Dokument (`/Info`)** zählt veraPDF doppelt: beim Dateianhang (Trailer) und als eigenes Objekt
  (6.1.6-1, 6.1.6-2, 6.1.13-3, 6.1.13-4).
- **Querverweise als Datenstrom:** Der Prüfkern zählt die Einträge dieses Datenstroms auch beim Dateianhang, veraPDF
  nur einmal (6.1.13-1, 6.1.13-4).
- **Widersprüchliche Sonderfarben:** veraPDF bemängelt alle Stellen mit dieser Farbe, der Prüfkern nur die
  abweichenden (6.2.4.4-2).
- **Verweise auf Objekte, die es nicht gibt,** zählt veraPDF einmal mehr (6.1.9-1).

### Was der Prüfkern von veraPDF übernimmt

Die Norm (ISO 19005-3) lässt manches offen, und an einigen Stellen weicht veraPDF von ihr ab. Damit beide zum selben
Urteil kommen, hält sich der Prüfkern auch dann an veraPDF.

**Datei und Seiten**

- Ein Objekt mit eigener Nummer zählt nur einmal, auch wenn mehrere Stellen darauf verweisen. Steht dasselbe ohne
  Nummer an mehreren Stellen, zählt es jedes Mal.
- Ein Eintrag mit dem Wert `null` gilt als nicht vorhanden. Dasselbe gilt für ein unbekanntes Wort als Wert.
- Eine Zahl endet vor dem ersten Zeichen, das nicht dazugehört: `1-2` sind zwei Zahlen. Ein Vorzeichen ohne Ziffern
  und Angaben wie `1.2.3` zählen als Zahl außerhalb der erlaubten Grenzen (6.1.13-1, 6.1.13-2).
- Steht ein Text, wo eine Zahl stehen muss, zählt seine Länge in Bytes: `/BitsPerComponent (xxxxxxxx)` bedeutet 8. Keine
  Zahl ist ein Text in Rahmen wie `/MediaBox`, in `/DW`, `/W` und `/Differences` und vor `d0` und `d1`.
- In einem Namen steht `#` mit zwei Ziffern dahinter für ein Zeichen, sonst für sich selbst.
- `startxref` darf um ein Zeichen danebenliegen. Ein fehlendes `%%EOF` verstößt gegen 6.1.3-3, ein fehlendes `endobj`
  gegen nichts.
- Dieselbe Seite darf im Seitenbaum mehrfach stehen. Was sie von oben übernimmt (Seitengröße, Hilfsmittel), hebt auch
  ein unbrauchbarer eigener Eintrag auf, nur `null` nicht.
- Filter (6.1.7.2-1): `/Crypt` ohne Angaben bedeutet `Identity`. Hat ein Datenstrom mehrere Filter und dazu
  `/DecodeParms`, prüft veraPDF nur den ersten und, wenn dort keine Liste steht, gar keinen.
- **Gar nicht öffnen** lässt sich eine Datei in diesen Fällen: Sie beginnt nicht mit `%PDF-` oder ist abgeschnitten.
  `startxref`, die Querverweise oder der Dateianhang fehlen, stehen an der falschen Stelle oder führen im Kreis;
  `startxref` muss in den letzten 1.023 Bytes beginnen. Das Stammverzeichnis, der Seitenbaum oder `/Kids` fehlt oder
  ist unbrauchbar. Ein Knoten im Seitenbaum fehlt, hat keine Art (`/Type`) oder verweist im Kreis. `/Count` ist größer
  als die Zahl der Seiten, kleiner als 1 oder fehlt.

**Anweisungen im Inhalt**

- Zwischen Anweisung und Zahl darf der Zwischenraum fehlen: `0 0 m1 1 l`. Zeichen wie `%`, `)` und `>` gehören zum
  Wort, `g%c` ist also eine einzige, unbekannte Anweisung.
- Eine `]` ohne Anfang beendet den Inhalt ohne Meldung. Ein unbekanntes Wort, das mit `I` beginnt, macht ihn unlesbar.
  Steht `ID` nicht in einem Bild, zählt nichts mehr bis zum nächsten `EI`.
- Ein Bild direkt im Inhalt (`BI`) endet beim ersten `EI`, hinter dem es mit einem Operanden, einer bekannten
  Anweisung oder gar nicht mehr weitergeht. Folgen zwei Bilder unmittelbar aufeinander, zählt nur das erste.
- Bei Bildern im Inhalt gilt die kurze Form eines Eintrags vor der langen (`/CS` vor `/ColorSpace`). Abkürzungen für
  Farbräume gelten nur als einfacher Name, nicht in einer Liste.
- Zeichen, die mit der Anweisung `"` dastehen, prüft veraPDF nicht.
- Mischverfahren (`/BM`) und Maske (`/SMask`) gelten nur, bis `gs` den nächsten Zustand wählt. Als Mischverfahren zählt
  alles außer `/Normal`, auch ein Wert der falschen Art. `/ca` und `/CA` bleiben ohne Folgen, wenn dort keine Zahl
  steht.

**Hilfsmittel (`/Resources`)**

- Schriften, Bilder und Formulare ohne bekannte Art (`/Subtype`), Muster ohne `/PatternType 1` oder `2` und unbrauchbare
  Farbräume gelten als nicht vorhanden. Bei Formularen, Mustern und Zeichen sucht veraPDF den Namen dann auf der Seite.
  Unter `/ExtGState`, `/Shading` und `/Properties` zählt jeder Eintrag.
- Ein Datenstrom zählt als `/Resources` bei Seiten und Zeichen, nicht aber bei Formularen, Mustern, Schriften und
  Darstellungen von Anmerkungen.
- Geerbte Hilfsmittel (6.2.2-2): Nicht als geerbt zählen Farbräume, die eine Gerätefarbe bedeuten oder die es nicht
  gibt, und Namen, die nur ein Bild direkt im Inhalt benutzt. `/Pattern` zählt als geerbt, wenn die Seite ihre
  Hilfsmittel von oben hat.

**Farben**

- Wählt eine Anweisung einen Farbraum oder ein Muster, das es nicht gibt, ist keine Farbe gewählt. Gemalt wird dann in
  DeviceGray, auch wenn es dafür einen Ersatz gibt (`/DefaultGray`), und Masken (`/ImageMask`) haben keine Farbe.
- Sonderfarben (Separation, 6.2.4.4-2): Zwei Definitionen derselben Farbe müssen gleich geschrieben sein. Schon `1`
  statt `1.0`, ein anderer Filter oder ein Verweis statt des Werts ist ein Widerspruch. Nur in Listen darf ein Verweis
  stehen. Ist der Ersatzfarbraum ein Name, zählt der Farbraum, den er bedeutet. Ein Verweis ins Leere ist etwas anderes
  als einer auf `null`.
- `[/DeviceRGB]` bedeutet `/DeviceRGB`, und CalCMYK zählt wie DeviceCMYK.
- Ein unbekannter Farbraum bleibt bei Bildern, Verläufen und Gruppen ohne Folgen. Sonst zählt er als DeviceGray, z. B.
  bei der Anweisung `cs` und als Ersatzfarbraum.
- Steht unter `/DefaultGray`, `/DefaultRGB` oder `/DefaultCMYK` ein unbrauchbarer Farbraum, ist auch der Name der
  Gerätefarbe überall unbrauchbar, z. B. `/DeviceRGB`. Nur `g`, `rg` und `k` wählen sie weiterhin.
- Der Name eines Farbraums gilt in einem Verlauf dort, wo der Verlauf eingetragen ist, in einem Verlaufsmuster nie. In
  der Gruppe eines Formulars gilt er nur, wenn er in dessen eigenen Hilfsmitteln steht.

**Muster und Zeichen ohne eigene Farbe**

- Ein Kachelmuster beginnt mit dem Zustand, der am Anfang des Inhalts galt, der es benutzt: Farben, Schrift,
  Textmodus, Überdrucken. Nur die Einstellungen zum Durchscheinen übernimmt es nicht.
- Nennt der Farbraum des Musters eine Farbe (`[/Pattern /DeviceRGB]`), beginnt das Muster mit ihr. Kommen in einem
  Inhalt mehrere solche Farbräume vor, gilt der letzte für alle seine Muster, auch für die davor. Ein unbrauchbarer
  zählt nicht.
- In Mustern ohne eigene Farbe (`/PaintType 2`) und in Zeichen nach `d1` bleiben Anweisungen zur Farbe, Verläufe und
  Bilder direkt im Inhalt unbeachtet. Andere Bilder prüft veraPDF trotzdem. Masken haben die Farbe vom Anfang; direkt
  im Inhalt erkennt veraPDF sie nur am Eintrag `/IM true`.
- Hat ein Zeichen einer Type-3-Schrift eigene Hilfsmittel, gelten diese, sonst die der Schrift.

**Schriften**

- Breite und Vorhandensein eines Zeichens prüft veraPDF nur dort, wo es die Schrift zum ersten Mal liest. Steht sie
  auf einer anderen Seite über einen anderen Eintrag da, bleiben falsche Breiten dort unbemerkt.
- **TrueType, Aufbau:** Von einer Tabelle zählt nur, wo sie anfängt, nicht die angegebene Länge. Reicht `head`,
  `hhea`, `hmtx`, `maxp`, `cmap` oder `post` über das Ende der Datei, ist die Schrift unbrauchbar und gilt als nicht
  eingebettet; ebenso ohne `hhea` oder `hmtx` und bei Sammlungen (`ttcf`). Bei `post` in der Fassung 2.0 zählt dafür
  auch die angegebene Länge. Fehlt `head`, gelten 2048 Einheiten, fehlt `maxp`, so viele Zeichen wie Breiten. `glyf`,
  `loca`, `OS/2` und `name` liest veraPDF nicht.
- **TrueType, Breiten:** Zeichen ohne eigene Breite sind so breit wie das letzte mit einer; solche, die es gar nicht
  gibt, so breit wie das erste. In OpenType-Schriften mit CFF gelten die Breiten aus `hmtx`.
- **TrueType, Zuordnung:** `cmap` zählt in den Formaten 0, 4 und 6, `post` in den Fassungen 2.0 und 2.5. In 2.5 liest
  veraPDF die Abstände zwei Bytes zu früh. Kommt ein Code oder Name doppelt vor, gilt der letzte.
- **TrueType, Symbolschriften:** Gesucht wird in der Zuordnung (3,0), sonst in (1,0), sonst in allen. Das vordere Byte
  für (3,0) stammt vom ersten Code darin. Als vorhanden zählt ein Zeichen nur über (3,0) oder, wenn es die nicht gibt,
  (1,0).
- **TrueType, andere Schriften:** Der Name des Zeichens führt über (3,1), sonst (1,0), sonst `post` zum Zeichen.
- **CFF, Aufbau:** Eine abgeschnittene Zahl, ein Verzeichnis (INDEX), das über das Ende reicht, oder eine Strichstärke
  (`Weight`), deren Text es nicht gibt, macht die ganze Schrift unbrauchbar. Steht eine Angabe mehrfach da, gilt die
  letzte. Allgemeine Breiten kürzt veraPDF auf ganze Zahlen.
- **CFF, Zeichenprogramme:** Aufrufe von Unterprogrammen, die es nicht gibt, und ein `return` ohne Aufruf bewirken
  nichts. Hat eine Gruppe keine Unterprogramme, gelten die der Gruppe davor. Bei `CharstringType 1` steht die Breite
  in `hsbw` oder `sbw`, bei unbekannten Typen ist sie um 1 kleiner als die allgemeine.
- **CFF, Namen und CIDs:** Überzählige Namen zählen als vorhanden und sind so breit wie das erste Zeichen. Kommt ein
  Name oder eine CID doppelt vor, gilt das letzte Zeichen. Zeichen ohne Gruppe gehören zur ersten; gibt es ihre Gruppe
  nicht, gilt `/DW`. In CID-Schriften ist die Angabe zur Zeichenliste (charset) immer eine Stelle in der Datei, auch
  0, 1 und 2.
- **Type 1:** Das Schriftprogramm führt veraPDF als PostScript aus, kennt aber nur wenige Anweisungen und übergeht die
  übrigen. Passen die Angaben zu einer bekannten nicht, ist die ganze Schrift unbrauchbar. Sind Unterprogramme tiefer als
  zehnmal verschachtelt, gibt es keine Breite.
- **Type 3:** Ein Zeichen nennt seine Breite nur dann, wenn `d0` als drittes oder `d1` als siebtes Wort dasteht.
- **Zeichentabellen (CMaps):** Überschneiden sich zwei Bereiche, gilt der erste. Ist einer falsch aufgebaut, zählt keiner.
  Ein Kommentar endet auch bei einem Seitenvorschub (`0C`). Hinter einem leeren Abschnitt wie `0 beginbfchar`
  übergeht veraPDF das nächste Wort, egal was dort steht. Als leerer Abschnitt zählt sogar `0 begin`.
- **Kodierung:** In `/Differences` zählen nur ganze Zahlen als Code, `65.0` nicht.
- **Zeichenliste (`/CharSet`):** Zwischen den Namen dürfen Leerraum und Kommentare stehen. Ein leerer Name oder etwas
  anderes als ein Name macht die Liste falsch (6.2.11.4.2-1).
- **Name (`/BaseFont`, 6.1.8-1):** veraPDF wandelt ihn um, bevor es ihn prüft. Bemängelt wird deshalb gerade der Umlaut,
  der richtig in UTF-8 dasteht. Der falsch kodierte fällt nur unter `/Resources` auf.

**Metadaten (XMP)**

- `/Metadata` zählt nur als Datenstrom mit `/Type /Metadata` und `/Subtype /XML`. Geprüft werden auch die Metadaten
  einzelner Objekte. Sind die des Dokuments unlesbar, gelten alle anderen auch als fehlerhaft.
- veraPDF liest die Metadaten zuerst so, wie sie sind. Sind sie kein gültiges XML, versucht es das noch einmal mit einer
  berichtigten Fassung: Welche Kodierung gilt, sagen dann nur die ersten Bytes. Bytes, die kein UTF-8 sind, liest es als
  Windows-1252, Steuerzeichen als Leerzeichen.
- Steht vor dem RDF ein `x:xmpmeta` (oder `x:xapmeta`), zählt nur dessen Inhalt.
- Verarbeitungsanweisungen und CDATA im RDF sind Fehler, ebenso zwei verschiedene Angaben in `rdf:about`. Eine leere
  ist immer erlaubt.
- `bytes` und `encoding` zählen nur in der letzten `xpacket`-Anweisung vor dem RDF.
- Eine Eigenschaft wird je Dokument nur einmal geprüft, auch wenn sie in mehreren Metadaten steht.
- Eigene Typen ohne brauchbare Felder zählen als einfacher Text. Das Wort `choice` in einem Typ bleibt unbeachtet.

**Eingebettete Dateien (6.8)**

- `/AF` zählt nur als Liste von Verweisen. Gesucht wird am Dokument, an Seiten, Anmerkungen und Strukturelementen, an
  Bildern und Formularen aus den Hilfsmitteln und an Abschnitten mit der Marke `/AF`, nicht in Masken (`/SMask`) und
  unter `/ExtGState` oder `/Properties`.
- Steht ein Name in einem Knoten von `/EmbeddedFiles` doppelt, gilt der letzte Wert; steht er in zwei Knoten, zählen
  beide.
- In `/EF` zählen nur `/F`, `/UF`, `/DOS`, `/Mac` und `/Unix`.

**Struktur, Anmerkungen, Formulare, Ebenen**

- Als Strukturtypen gelten die 49 aus ISO 32000-1. Einer `/RoleMap` folgt veraPDF über mehrere Schritte. Ein
  Strukturelement darf ohne `/Type` dastehen; nennt es einen anderen Namen als `/StructElem`, zählt es nicht.
- Die Sprache einer Anmerkung oder eines Formularfelds zählt nur am eigenen Strukturelement (`/StructParent`).
- Aktionen, Anmerkungen, Einstellungen von Ebenen und Unterschriften zählen nur als Wörterbuch, nicht als Datenstrom.
  Allein die Aktion eines Lesezeichens darf auch ein Datenstrom sein. Von den Darstellungen (`/AP`) zählen `/N`, `/D`
  und `/R`.
- Ebenen vergleicht veraPDF über ihre Namen. Eine ohne Namen gilt als nicht aufgeführt (6.9-3).
- `/NeedAppearances` gilt als wahr, wenn dort etwas anderes als ein Wahrheitswert steht.
- Ausgabebedingungen (`/OutputIntents`) zählen nur, wenn in der Liste ein Wörterbuch steht.

**Bilder und Farbprofile**

- JPEG 2000: Den Kopf liest veraPDF nur, wenn das Bild mit dem Kasten `jP` beginnt; fehlende Angaben zählen als 0.
  Ohne brauchbaren `/ColorSpace` gilt die Farbangabe im Bild. `JPXDecode` zählt an jeder Stelle der Filterliste.
- Farbprofile (ICC): Jede Angabe am Anfang des Profils zählt für sich, soweit die Daten reichen. Hat der Name oder der
  Urheber (`desc`, `cprt`) eine unmögliche Länge, bricht veraPDF ab; der Prüfkern gibt dann auch kein Ergebnis.

### Wo der Prüfkern von veraPDF abweicht

**veraPDF bricht ab, der Prüfkern urteilt:**

- Kreise: im Strukturbaum, in `/EmbeddedFiles`, zwischen Formularfeldern und zwischen Namen von Farbräumen;
  Type-3-Schriften, deren `/Resources` sie selbst enthalten; Ersatzfarbräume wie `/DefaultGray [/Indexed /DeviceGray …]`,
  die auf ihrer eigenen Gerätefarbe beruhen
- Farben: Masken (`/ImageMask`), solange `/Pattern` ohne Muster gewählt ist; Gruppen, Verläufe und Bilder mit
  `/Pattern` als Farbraum; `/Pattern` oder eine Sonderfarbe unter `/DefaultRGB` und den anderen Ersatzfarbräumen; zwei
  Definitionen derselben Sonderfarbe, von denen eine keinen üblichen Ersatzfarbraum nennt
- Schriften: Type 0 ohne `/Encoding`, solange kein Text damit dasteht; manche CID-Schriften ohne `/BaseFont`; die CMap
  `UniGB-UTF32-V`; CFF-Schriften mit mehr Zeichen, als die vordefinierte Zeichenliste hat; CID-Schriftprogramme in einer
  einfachen Schrift, deren Kodierung weder WinAnsi noch MacRoman ist
- Unterschriften, deren `/ByteRange` fehlt oder weniger als vier Zahlen hat
- Namen, wo eine Zahl stehen muss (`/FirstChar`, `/LastChar`, `/Predictor`)
- Filterlisten, in denen etwas anderes als Namen steht. Manche davon nimmt veraPDF auch hin und prüft die Filter
  nicht.

**veraPDF urteilt, der Prüfkern gibt kein Ergebnis.** Das gilt auch, wenn er schon Verstöße gefunden hat, denn was er
nicht sicher lesen kann, könnte einen davon aufheben. Betroffen sind:

- **Objekte,** die nicht an der angegebenen Stelle stehen, eine andere Nummer tragen oder falsch geschrieben sind, auch
  wenn nichts auf sie verweist: Wörterbücher mit ungerader Zahl von Einträgen, `12abc` oder `1e5` als Zahl, Texte ohne
  Ende, Verweise mit negativen oder zu großen Nummern, ein einzelnes `>` hinter einem Objekt, Namen, die mit `#` oder
  `#4` enden
- **Texte statt Zahlen** im Aufbau der Datei, z. B. als `/Length`, `/Count` oder `/Predictor`
- **Datenströme** mit beschädigten Daten oder unbekanntem Packverfahren. Fehlt am Ende nur die Prüfsumme, zählen sie.
- **Inhalte von Seiten,** die beschädigt sind; veraPDF lässt sie ganz weg. Ebenso Anweisungen zu Schrift, Farbe, Text,
  Hilfsmitteln und Marken, deren Angaben fehlen oder nicht passen, z. B. `Tf` ohne Größe
- **Seitenbaum:** `/Count` ist zu klein, negativ oder keine Zahl. veraPDF prüft dann stillschweigend nur einen Teil der
  Seiten.
- **Dateianhang (Trailer):** Der neueste nennt kein `/Root` oder `/Encrypt`, ein älterer aber schon.
- **Schriften:** CMaps, die beschädigt sind, zwei verschiedene andere ergänzen, über mehr als acht Stufen aufeinander
  aufbauen, deren gültige Codes mit einem unmöglichen Bereich beginnen oder in denen vor einem Abschnitt mehrere Zahlen
  stehen; CFF-Schriften, deren Verzeichnisse (INDEX) durcheinander sind oder deren Zeichenliste nicht aufgeht;
  Type-1-Schriften, denen der Schluss fehlt; Breiten (`/W`), die keine Zahlen sind
- **Unterschriften,** die beschädigt oder ungewöhnlich aufgebaut sind: ohne feste Längen (BER statt DER), mit der Kennung
  des Schlüssels statt der Nummer des Zertifikats, mit eigenen Sperrlisten, unbekannten Angaben oder anderen Verfahren als
  RSA und ECDSA auf P-256, P-384 und P-521
- **Metadaten** mit einer DTD, in XML 1.1 oder in UTF-32 ohne Kennung am Anfang, außerdem solche, die den Typ `XPath`
  erklären
- alles, was eine der [Grenzen für fremde Dateien](../README.md#fremde-dateien) überschreitet

**Seltene Fälle mit anderem Befund.** Nur der Prüfkern meldet einen Verstoß:

- Filterlisten, in denen etwas anderes als Namen steht (6.1.7.2-1)
- Datenströme mit negativem `/Length` oder einem Kommentar vor `endstream` (6.1.7.1-1)
- `pdfaid:part` mit Ziffern anderer Schriften (6.6.4-2)
- manche Einträge mit der Zahl 2147483648, die nur Verweise aufnehmen, z. B. `/Parent` (6.1.13-1)

Nur veraPDF meldet einen Verstoß:

- Farbräume in 3D-Anmerkungen (6.2.4.3-2). In der Testsammlung verstößt die Datei dazu auch gegen andere Regeln.
- Type 1: `eexec` ohne Zwischenraum dahinter (6.2.11.7.2-2)

Beide melden einen Verstoß, aber nach verschiedenen Regeln:

- Datenströme, bei denen hinter `stream` gleich ein Buchstabe folgt: veraPDF nach 6.1.9-1, der Prüfkern nach 6.1.7.1-2
- manche beschädigten Schriftprogramme, wenn eine Kodierung (`/Encoding`) fehlt: Nur der Prüfkern bemängelt auch, dass
  sich ihre Zeichen nicht in Unicode übersetzen lassen (6.2.11.7.2-1).

## Sollwerte erneuern

Ändert sich mit Absicht, was der Prüfkern in einem PDF findet, sind die Sollwerte der Tests neu zu schreiben und
danach mit den Java-Werkzeugen zu vergleichen.

**1. Neu schreiben.** Nennt die Umgebungsvariable `PRUEFKERN_SOLLWERTE` einen Ordner, schreiben die Tests die Dateien
`tests/pdfa/*.txt` und `tests/mustang/pdf.txt` neu. Jedes geprüfte PDF legen sie in den Ordner. Der Befehl läuft im
Wurzelordner des Repos:

```bash
mkdir -p target/abgleich/pdfs
PRUEFKERN_SOLLWERTE=target/abgleich/pdfs cargo test
```

**2. Mit veraPDF vergleichen,** wie unter [PDF/A](#pdfa) beschrieben, mit `pdfs` als Ordner. Vier Dateien weichen
immer ab: `anweisungen.pdf`, `farben.pdf` und `hilfsmittel.pdf` nur in den Zahlen zu einzelnen Regeln, `unlesbar.pdf`
im Wortlaut des Fehlers.

**3. Mit Mustang vergleichen.** Die Tests benutzen eigene kleine Regeldateien. Damit Mustang dieselben nimmt, tauscht
man sie in einer Kopie seines Programmarchivs aus:

```bash
mkdir klein && (cd klein && jar xf ../Mustang-CLI.jar schema/ xslt/ org/verapdf/pdfa/validation/PDFA-3A.xml org/verapdf/pdfa/validation/PDFA-3B.xml org/verapdf/pdfa/validation/PDFA-3U.xml)
find klein -name '*.xsd' -exec cp ../../tests/mustang/rechnung.xsd {} \;
find klein -name '*.xsl*' -exec cp ../../tests/mustang/regeln.xsl {} \;
find klein -name 'PDFA-3?.xml' -exec cp ../../tests/pdfa/profil.xml {} \;
cp -r ../../tests/pdfa/font klein/
cp Mustang-CLI.jar klein.jar && jar uf klein.jar -C klein .
```

Dann beide Programme mit `klein.jar` aufrufen, wie unter [Mustang](#mustang-rechnung-als-xml) beschrieben. Zu prüfen
sind die Beispiele aus `tests/mustang`:

```bash
mkdir -p rechnungen && cp ../../tests/mustang/*.xml rechnungen/
grep '^== ' ../../tests/mustang/pdf.txt | cut -c4- | while read -r name; do cp "pdfs/$name.pdf" rechnungen/; done
```

**Einzelne Berichte.** Die übrigen Sollwerte in `tests/kosit` und `tests/mustang` stammen direkt aus Berichten der
Java-Werkzeuge. Dort sind die Regeldateien `tests/regeln/scenarios.xml` und `klein.jar`. Mit nur einem Bericht
schreibt das Beispiel `berichte` dessen Aussagen auf:

```bash
cargo run --release --example berichte -- kosit/gut-report.xml > ../../tests/kosit/gut.txt
cargo run --release --example berichte -- mustang/ubl-report.xml > ../../tests/mustang/ubl.txt
```

**Neue Berichtsvorlage der KoSIT.** Ändert die KoSIT ihre Vorlage für den Prüfbericht, lehnt der Prüfkern die
Prüfkonfiguration ab. Dann ist `src/kosit/report.rs` an die Änderung anzupassen und der Bauplan der beiden Vorlagen
neu zu schreiben:

```bash
cargo run --example vorlage -- KONFIGURATION/resources/default-report.xsl > ../../src/kosit/default-report.txt
cargo run --example vorlage -- KONFIGURATION/resources/xrechnung-report.xsl > ../../src/kosit/xrechnung-report.txt
```
