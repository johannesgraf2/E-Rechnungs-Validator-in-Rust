# Beispiele zu PDF und PDF/A

Alle PDF-Dateien hier und in [`../pdf`](../pdf) sind selbst erzeugt. Sie enthalten keine echten
Rechnungen und keine fremden Schriften, Bilder oder Farbprofile. Viele verstoßen mit Absicht gegen die
Norm oder sind beschädigt: Gerade dann zeigt sich, ob der Prüfkern dasselbe findet wie veraPDF.

## PDF-Dateien

| Datei | Inhalt |
|---|---|
| `datei.pdf` | Schreibweise von Objekten, Zahlen, Texten, Namen und Datenströmen |
| `dokument.pdf` | was nicht im Seiteninhalt steht: Ausgabebedingungen, Anmerkungen, Aktionen, Formulare, Ebenen, Struktur, Unterschriften |
| `texte.pdf` | 75 Sonden dazu, wo ein Text für eine Zahl steht, wie Namen mit `#` zu lesen sind und welche Zeichen `/CharSet` nennt |
| `inhalt.pdf` | 100 Sonden zu Anweisungen, Farben, Bildern und Transparenz |
| `farben.pdf` | 56 Sonden dazu, wo der Name eines Farbraums gilt und wann ein anderer für eine Gerätefarbe einsteht (`/DefaultRGB`) |
| `hilfsmittel.pdf` | 94 Sonden dazu, welche Hilfsmittel (`/Resources`) gelten, was darin unbrauchbar ist und was gilt, wenn sie fehlen |
| `muster.pdf` | 61 Sonden zu Farben in Mustern und in Zeichen, die selbst keine Farbe haben |
| `schriften-1.pdf` bis `schriften-5.pdf` | 278 Sonden zu TrueType, OpenType, CFF, Type 1, Type 3 und Zeichentabellen (CMaps), darunter neun zu Bildern in JPEG 2000 |

Eine **Sonde** ist ein kleines PDF zu genau einer Frage, z. B. welche Breite ein Zeichen hat, das in der
Schrift fehlt. Für den Abgleich mit veraPDF gab es rund 50.000 davon. Hier liegt eine Auswahl, die
möglichst viele Fälle im Code abdeckt. Ein Skript hat ihre Seiten in wenige Dateien zusammengelegt. Jede
Seite hängt an einem eigenen Knoten im Seitenbaum, und dort steht der Name der Sonde:
`/Sonde (y20-matrix-nach-notice)`. In den Sollwerten steht er hinter der Seite:
`pages[9](97 0 obj PDPage) aus y20-matrix-nach-notice`.

Die Schriften heißen `Sonde` und haben nur wenige Zeichen mit einfachen Formen. Gebaut sind sie mit
[fontTools](https://github.com/fonttools/fonttools) oder Byte für Byte. Die Unterschriften in
`dokument.pdf` beruhen auf einem selbst ausgestellten Zertifikat (`CN=Beispiel`) und bestätigen nichts.

## Unterschriften

Die Dateien in `cms/` sind einzelne Unterschriften, wie sie in einem PDF unter `/Contents` stehen (CMS in DER). Die
Tests setzen sie in kleine PDF-Dateien ein und beschädigen sie. Erzeugt sind sie mit [OpenSSL](https://www.openssl.org/)
und selbst ausgestellten Zertifikaten auf erfundene Namen; auch sie bestätigen nichts.

| Datei | Inhalt |
|---|---|
| `p256.der` | ECDSA mit der Kurve P-256 |
| `rsa.der` | RSA |
| `pss.der` | RSASSA-PSS |
| `zeitstempel.der` | Zeitstempel (RFC 3161) |

## Verschlüsselte Dateien

Die Dateien in [`../pdf`](../pdf) haben alle denselben Inhalt. Verschlüsselt sind sie mit
[pypdf](https://github.com/py-pdf/pypdf) und [cryptography](https://github.com/pyca/cryptography). So
stammt das Verfahren nicht aus dem Code, den es prüfen soll.

| Datei | Verfahren | Kennwort zum Öffnen |
|---|---|---|
| `rc4-40.pdf`, `rc4-64.pdf`, `rc4-128.pdf` | RC4 mit 40, 64 und 128 Bit | keines |
| `v4-rc4.pdf` | RC4 als Filter (`/V2`), Metadaten unverschlüsselt | keines |
| `v4-nur-text.pdf` | nur Texte mit AES-128, Datenströme unverschlüsselt | keines |
| `aes-128.pdf`, `aes-256-r5.pdf`, `aes-256-r6.pdf` | AES-128 und AES-256 (Revision 5 und 6) | keines |
| `kennwort.pdf` (AES-256), `kennwort-rc4.pdf` | muss der Prüfkern ablehnen | `geheim` |

Das Kennwort des Eigentümers, das Änderungen erlaubt, ist bei allen `Eigentümer`.

## Sollwerte

| Datei | Inhalt |
|---|---|
| `NAME.txt` zu jeder PDF-Datei | die Objekte, die der Prüfkern findet, mit ihren Eigenschaften |
| `anweisungen.txt` | dasselbe zu einer Datei, die erst der Test baut |
| `metadaten.txt`, `metadaten-seite.txt`, `werte.txt` | Metadaten (XMP): Aufbau, Metadaten einzelner Seiten, Schreibweise der Werte |
| `erweiterung.xmp`, `erweiterung.txt` | Metadaten mit eigenen Eigenschaften und Typen, dazu die Ergebnisse vieler Abwandlungen |

Jedes Objekt steht eingerückt unter dem, zu dem es gehört. `+` heißt ja, `-` heißt nein. Was fehlt, steht
nicht da. Namen und Bedeutung stammen aus dem Modell, auf das sich die Prüfprofile von veraPDF beziehen.

Geschrieben hat die Sollwerte der Prüfkern selbst; verglichen sind sie mit veraPDF 1.30.4, das in
Mustang 2.27.0 steckt. Nennt die Umgebungsvariable `PRUEFKERN_SOLLWERTE` einen Ordner, schreibt
`cargo test` sie neu und legt dort die geprüften PDF-Dateien ab. Wie man sie danach wieder vergleicht,
steht unter [Sollwerte erneuern](../../abgleich/README.md#sollwerte-erneuern).

## Regeldateien

- `profil.xml` ist ein eigenes kleines Prüfprofil in der Schreibweise von veraPDF. Die echten Profile
  gehören nicht zu diesem Paket.
- `font/` enthält stark gekürzte Auszüge aus Tabellen von Adobe, mit denen PDF-Programme Zeichen
  bestimmen: die Adobe Glyph List und zehn CMaps. Die Dateien heißen wie die Originale. Copyright und
  Lizenz (BSD) stehen in [NOTICE](../../NOTICE).
