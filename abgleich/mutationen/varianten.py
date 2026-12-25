"""Ein Eingriff in die Originalbytes einer öffentlichen Testrechnung je Variante."""

from collections import defaultdict
from dataclasses import dataclass
from decimal import Decimal
from hashlib import sha256
import re
from xml.parsers import expat
from zipfile import ZipFile

SEED = 20260831


@dataclass
class Element:
    name: str
    parent: str
    start: int
    end: int = 0


def elements(xml):
    # Expat liefert Bytepositionen. So bleiben auch Präfixe und Leerraum erhalten.
    parser = expat.ParserCreate()
    stack, nodes = [], []

    def start(name, attrs):
        node = Element(name, stack[-1].name if stack else "", parser.CurrentByteIndex)
        stack.append(node)
        nodes.append(node)

    def end(name):
        node = stack.pop()
        pos = parser.CurrentByteIndex
        empty = xml[pos - 2:pos] == b"/>" and xml.index(b">", node.start) == pos - 1
        node.end = pos if empty else xml.index(b">", pos) + 1

    parser.StartElementHandler = start
    parser.EndElementHandler = end
    parser.Parse(xml, True)
    return nodes


def changes(xml):
    nodes = elements(xml)
    by_start = {n.start: n for n in nodes}
    for node in nodes[1:]:
        a, b = node.start, node.end
        item = xml[a:b]
        yield "entfernen", node.name, a, b, b""
        yield "doppeln", node.name, b, b, item
        next_pos = b + len(xml[b:]) - len(xml[b:].lstrip())
        if other := by_start.get(next_pos):
            yield "Reihenfolge", node.name, a, other.end, xml[next_pos:other.end] + xml[b:next_pos] + item

        for attr in re.finditer(rb'(unitCode|currencyID|schemeID|listID|format)="([^"]+)"', item[:item.index(b">")]):
            for code in (b"ZZZ", b"xx", b"0"):
                yield "Codeliste", "@" + attr[1].decode(), a + attr.start(2), a + attr.end(2), code

        left, right = xml.index(b">", a) + 1, xml.rfind(b"</", a, b)
        if right < left or b"<" in xml[left:right]:
            continue
        prefix, name = node.name.split(":")
        yield "Namensraum", node.name, left - 1, left - 1, f' xmlns:{prefix}="urn:test"'.encode()
        value = xml[left:right].decode().strip()

        def replace(kind, values):
            for v in values:
                yield kind, node.name, left, right, str(v).encode()

        yield from replace("Leerwert", ["", " ", "  \t "])
        if name.endswith("Amount"):
            amount = Decimal(value)
            yield from replace("Cent", [amount + Decimal("0.01"), amount - Decimal("0.01")])
            yield from replace("Rundung", [amount + Decimal(d) for d in
                                           ("0.0049", "0.005", "0.0051", "-0.005", "-0.0049", "-0.0051")])
            if amount == 0:
                yield from replace("Null", ["-0", "-0.0", "-0.00", "+0"])
            if name == "PriceAmount" or (name == "ChargeAmount" and node.parent == "ram:NetPriceProductTradePrice"):
                # Jeweils einen Schritt unter einem halben Cent. Dort rundete der Prüfkern früher anders als Mustang.
                for sign in (-1, 1):
                    half = amount + sign * Decimal("0.005")
                    yield from replace("Preis", [half - Decimal("1e-18"), half - Decimal("1e-19")])
        elif name in ("Percent", "RateApplicablePercent"):
            yield from replace("Steuersatz", ["0", "7", "19", "-1", "19.005", "1.5", "100", "0.001", "0.00"])
        elif name == "CategoryCode" or (name == "ID" and node.parent.endswith("TaxCategory")):
            yield from replace("Steuerkategorie", ["S", "Z", "E", "AE", "O", "G", "K", "L", "M", "XX", "s", " S "])
        elif name.endswith("Code") or name == "CountryID":
            yield from replace("Codeliste", ["ZZZ", "xx", "0", "999", value.lower(), " " + value + " "])
        elif name.endswith("Date") or name == "DateTimeString":
            day = value.replace("-", "")
            iso = f"{day[:4]}-{day[4:6]}-{day[6:]}"
            yield from replace("Datum", [day, iso, iso + "Z", iso + "+02:00", iso + "T00:00:00",
                                         iso + "+14:01", "20230229", "2023-02-29", "0000-01-01",
                                         "00000101", "31.12.2025", " " + value + " "])


def variants(xml, count, seed):
    # Jede Art kommt zum Zug, auch wenn es viel mehr Elemente als Steuersätze gibt.
    groups = defaultdict(list)
    extra = []
    seen = {sha256(xml).digest()}
    for kind, field, a, b, after in changes(xml):
        changed = xml[:a] + after + xml[b:]
        digest = sha256(changed).digest()
        if digest in seen:
            continue
        seen.add(digest)
        if kind in ("Null", "Preis"):
            extra.append((kind, field, a, b, after, changed))
            continue
        rank = sha256(str(seed).encode() + digest).digest()
        groups[kind].append((rank, field, a, b, after))
    for group in groups.values():
        group.sort()
    for _ in range(count):
        kind = next(iter(groups))
        group = groups.pop(kind)
        _, field, a, b, after = group.pop()
        yield kind, field, a, b, after, xml[:a] + after + xml[b:]
        if group:
            groups[kind] = group
    yield from extra


def attachment(pdf):
    start = pdf.index(b"stream\r\n", pdf.index(b"/Type /EmbeddedFile\n")) + 8
    return pdf[start:pdf.index(b"\r\nendstream", start)]


def embed(pdf, xml):
    # Nur für das fest vorgegebene README-Beispiel, unkomprimiertes Objekt 107.
    # Größe (Objekt 239), Länge und alle verschobenen Querverweise nachführen.
    original = attachment(pdf)
    body, table = pdf.rsplit(b"\nxref\n", 1)
    body = body.replace(original, xml, 1)
    for key in (b"/Size ", b"/Length "):
        body = body.replace(key + str(len(original)).encode() + b"\n", key + str(len(xml)).encode() + b"\n", 1)
    offsets = {int(m[1]): m.start() for m in re.finditer(rb"(?m)^(\d+) 0 obj\n", body)}
    rows, trailer = table.split(b"trailer\n")
    entries = iter(range(1, len(offsets) + 1))
    rows = re.sub(rb"(?m)^\d{10}(?= 00000 n)", lambda m: b"%010d" % offsets[next(entries)], rows)
    trailer = re.sub(rb"startxref\n\d+", b"startxref\n%d" % (len(body) + 1), trailer)
    return body + b"\nxref\n" + rows + b"trailer\n" + trailer


def sources(folder):
    with ZipFile(folder / "tests.zip") as archive:
        for i in (1, 2, 3, 4, 5, 6, 8, 10, 12, 13, 14, 19):
            for fmt, ending in (("ubl", "ubl"), ("cii", "uncefact")):
                name = f"01.{i:02}a-INVOICE_{ending}.xml"
                yield fmt + f"{i:02}", archive.read(
                    "xrechnung-testsuite-2026-08-31/src/test/business-cases/standard/" + name
                ), None
    pdf = (folder / "beispiel.pdf").read_bytes()
    yield "pdf", attachment(pdf), pdf
