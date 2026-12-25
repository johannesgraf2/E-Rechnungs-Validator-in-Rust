# Wann darf der Prüfkern eine Ablehnung empfehlen?

Das Modell [Pruefkern.lean](Pruefkern.lean) beginnt mit den Befunden einer Prüfung.
Es beschreibt die zusätzliche Methode `report.decision()` für KoSIT und Mustang.
Ziel ist, dass ein unklarer Befund keine automatische Ablehnung auslöst.

## Eingaben und Entscheidungen

Bei KoSIT muss genau ein Szenario passen. Bei Mustang muss der Bericht einen XML-Teil enthalten.
Fehlt diese Voraussetzung, lautet die Empfehlung `Review`. Andernfalls startet die Auswertung bei
`Accept` und berücksichtigt alle Meldungen, bei Mustang auch die Verstöße gegen PDF/A.

| Befund | Auswirkung |
|---|---|
| Hinweis oder Warnung ohne Hochstufung zum Fehler | Die Empfehlung bleibt gleich. |
| Die Regel meldet einen Fehler und die Konfiguration wertet ihn als Fehler. | `Reject`, sofern kein Grund für `Review` vorliegt |
| Nur eine der beiden Einstufungen lautet Fehler. | `Review` |
| Ein Prüfschritt ist unklar oder abgebrochen. | `Review` |

Bei KoSIT kommen die beiden Einstufungen aus `level` und `custom_level`. Ein `PROCESSING_ERROR`
steht für einen Abbruch. Bei Mustang gibt es nur eine Einstufung. Sie gilt für beide Angaben.
Ausnahmen und Fehlermeldungen über eine unbekannte Dokumentart, ein unbekanntes Profil oder
fehlende Regeltreffer (Typ 3, 25 oder 26) gelten als unklar. Ein PDF/A-Verstoß zählt als Fehler.
Einmal erreicht, bleibt `Review` unabhängig von allen weiteren Meldungen bestehen.

## Was ist bewiesen?

Lean prüft für beliebig lange Listen von Befunden folgende Aussagen.

- `reject_iff` verlangt für eine Ablehnung mindestens eine Meldung, die in beiden Einstufungen
  ein Fehler ist. Die Prüfung muss zugeordnet sein und alle Befunde müssen eindeutig sein.
  Zusammen reichen diese Bedingungen auch für eine Ablehnung aus.
- `accept_iff` erlaubt die Weiterverarbeitung genau dann, wenn die Zuordnung vorliegt und
  keine Meldung einen Fehler oder eine Unsicherheit enthält.
- `unclear_requires_review` zeigt, dass eine fehlende Zuordnung oder ein einzelner unklarer
  Befund zur manuellen Prüfung führt. Das gilt auch nach einem bereits gemeldeten Fehler.

Der [Rust-Test](../src/decision.rs) lässt Lean beide Startwerte und alle 15 Übergänge
(drei Zustände, fünf mögliche Befunde) anhand der Ergebnisse der Rust-Funktionen prüfen.
Die Übersetzung der Berichte in Befunde testen die Integrationstests für
[KoSIT](../tests/kosit.rs), [Mustang](../tests/mustang.rs) und [PDF](../tests/zugferd.rs).

Die Beweise gelten für das Modell. Die Auswahl der passenden Regeln, die Parser, die Auswertung
von XPath und die Übersetzung der Befunde in Rust sind nicht formal verifiziert. Ein fälschlich
gemeldeter Regelverstoß kann daher weiterhin zu einer falschen Ablehnung führen.

Wie sich diese Grenze in der Praxis auswirkt, zeigt die [Nachprüfung der 21 Fälle](../abgleich/entscheidung.md).
Bei 20 Prüfungen stufte die KoSIT-Konfiguration einen Fehler zur Warnung herab. Im letzten Fall
lasen die Prüfer dieselbe Profilkennung unterschiedlich. Beide Ursachen führten im jeweiligen
Vergleich zur Empfehlung `Review`.

Auch die Dezimalrechnung liegt vor der Entscheidung. Bei der Untersuchung trat in
[`Decimal::div`](../src/decimal.rs) ein Überlauf auf. Für `Decimal::new(i128::MIN, 18)` geteilt
durch `Decimal::from_int(-1)` mit 18 Nachkommastellen brach die Funktion mit einer Panic ab.
Der Grenzfall gehörte zu keinem der 21 Prüffälle. Er ist behoben, ein Test in `decimal.rs` deckt ihn ab.

## Lokal prüfen

[Elan](https://lean-lang.org/install/manual/) installiert beim ersten Aufruf im Ordner `lean` die Version
aus [lean-toolchain](lean-toolchain). Die folgenden Befehle beginnen im Stammordner des Repos.

```sh
cd lean
lake build
cd ..
cargo test --locked --lib decision::tests::abgleich_mit_lean -- --ignored --exact
```

Der [Workflow](../.github/workflows/pruefung.yml) führt den Lean-Abgleich in einem eigenen Job aus.
Der normale Rust-Build und `cargo test` benötigen kein Lean.
