# Tests

`cargo test` braucht weder Java noch Netz noch die offiziellen Regeldateien. An deren Stelle treten hier kleine eigene
Regeldateien und erfundene Rechnungen. Echte Rechnungen liegen nicht in diesem Repo.

Wie gut der Prüfkern mit den offiziellen Regeldateien und den Java-Werkzeugen übereinstimmt, zeigt der
[Abgleich](../abgleich/README.md).

| Test | Geprüft wird | Beispiele | Sollwerte |
|---|---|---|---|
| `regeln.rs` | Schematron-Regeln | `regeln/` | von Saxon |
| `schema.rs` | XML Schema | `schema/` | von Xerces |
| `kosit.rs` | Prüfung wie beim KoSIT-Validator | `kosit/`, Regeldateien in `regeln/` | vom KoSIT-Validator 1.6.3 |
| `mustang.rs` | Prüfung wie bei Mustang, Rechnung als XML | `mustang/` | von Mustang 2.27.0 |
| `zugferd.rs` | Prüfung wie bei Mustang, Rechnung im PDF | baut der Test selbst | von Mustang 2.27.0 (`mustang/pdf.txt`) |
| `pdf.rs` | PDF-Dateien öffnen, auch beschädigte und verschlüsselte | baut der Test selbst, dazu `pdf/` | im Test |
| `pdfa.rs`, `metadaten.rs` | was der Prüfkern in einem PDF und in seinen Metadaten findet | `pdfa/` | siehe [pdfa/README.md](pdfa/README.md) |
| `cli.rs` | Kommandozeile und Rückgabewerte | aus `kosit/` und `mustang/` | im Test |

Weitere Tests stehen neben dem Code in `src/`. Zwei davon lesen ihre Beispiele aus [`abgleich`](../abgleich):
fehlerhafte XML-Dokumente (`dokumente.tsv`, Sollwerte von Xerces) und XPath-Ausdrücke (`ausdruecke.tsv`, Sollwerte von
Saxon).

## Herkunft der Dateien

Alle Beispiele sind für dieses Paket geschrieben oder gebaut. Fremd ist nur, was auch [NOTICE](../NOTICE) nennt:

- `regeln/default-report.xsl` und `regeln/xrechnung-report.xsl` sind unveränderte Kopien der Berichtsvorlagen aus der
  Prüfkonfiguration der KoSIT (`v2026-08-31`).
- `regeln/skeleton.xsl`, `regeln/schxslt.xsl` und `mustang/regeln.xsl` enthalten Vorlagen, die Übersetzer für
  Schematron in jede Regeldatei schreiben.
- `pdfa/font/` enthält gekürzte Auszüge aus Tabellen von Adobe.

## Sollwerte ändern

Sollwerte, die von einem Java-Werkzeug stammen, schreibt man nie von Hand um. Liefert der Prüfkern etwas anderes, ist
zuerst zu klären, wer recht hat.

`pdfa/*.txt` und `mustang/pdf.txt` schreiben die Tests selbst neu, wenn die Umgebungsvariable `PRUEFKERN_SOLLWERTE`
einen Ordner nennt. Danach gehören sie mit den Java-Werkzeugen verglichen. Wie das geht und woher die übrigen
Sollwerte kommen, steht unter [Sollwerte erneuern](../abgleich/README.md#sollwerte-erneuern).
