"""Urteil und Meldungen des vorhandenen Beispiels 'berichte' paarweise auswerten."""

from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import csv
import json
import re
import subprocess
from xml.etree import ElementTree as ET

PAIRS = (("kosit", "rust-k"), ("mustang", "rust-m"))
CATEGORIES = ("gleich", "FP", "FN", "Meldungen", "kein Ergebnis")
# Nummern der Meldungen von Mustang in der Reihenfolge der Schritte: drei Regeldateien, dann das Nachrechnen
STEPS = ("4", "24", "27", "10")


def reports(run, binary, name):
    path = run / f"{name}.tsv"
    with path.open("wb") as out:
        subprocess.run([binary, "--befunde", run / name], stdout=out, check=True)
    return read_reports(path)


def read_reports(path):
    results = {}
    with path.open(encoding="utf-8") as lines:
        for line in lines:
            stem, verdict, *messages = line.rstrip("\n").split("\t")
            if stem in results or verdict not in ("true", "false"):
                raise ValueError(f"{path}: {stem}")
            results[stem] = verdict == "true", Counter(messages)
    return results


def compare(java, rust):
    accepted, expected = java
    if rust is None:
        return "kein Ergebnis", [], []
    actual, found = rust
    missing = sorted((expected - found).elements())
    extra = sorted((found - expected).elements())
    if actual != accepted:
        kind = "FP" if accepted else "FN"
    else:
        kind = "Meldungen" if missing or extra else "gleich"
    return kind, missing, extra


def criterion(message):
    prefix, sep, rest = message.partition(" location=")
    # Mustang behandelt die Quantoren {n} und {m,n} als XSLT-Attributvorlagen.
    if sep and " criterion=" in prefix:
        prefix = re.sub(r"\{(\d+)(?:,(\d+))?\}", lambda m: " ".join(m.groups("")).strip(), prefix)
    return prefix + sep + rest


def known(tool, path, kind, missing, extra):
    """Nur die konkreten Muster aus abgleich/README.md ausnehmen."""
    if tool == "kosit":
        if kind == "Meldungen" and not missing and all(
            m.startswith("message code=PROCESSING_ERROR ") for m in extra
        ):
            steps = ET.parse(path).findall(".//{*}validationStepResult")
            empty = {s.get("id") for s in steps if s.get("valid") == "true" and s.find("{*}message") is None}
            if all(any(f"id={step}.processing-error " in m for step in empty) for m in extra):
                return "KoSIT-Regelabbruch"
        return ""
    if kind == "Meldungen":
        if missing == ["error type=25 Unsupported profile type"] and extra == [missing[0] + " (none given)"]:
            return "Leeres Profil"
        if missing and missing == sorted(map(criterion, extra)):
            return "Klammern im criterion"
        if missing == ["exception type=22"] and all(
            m.startswith(("warning type=10 ", "error type=25 ")) or "[ID BR-01]" in m for m in extra
        ):
            error = ET.parse(path).findtext(".//exception[@type='22']", "")
            if "java.lang.NullPointerException" in error or "java.lang.NumberFormatException" in error:
                return "Mustang-Ausnahme"
        if not missing:
            # Bricht eine Regeldatei ab, melden das beide. Danach hört Mustang auf, der Prüfkern macht weiter:
            # Nur er meldet dann etwas zu den Schritten, die noch folgen.
            aborted = [e.get("type") for e in ET.parse(path).iter("exception") if e.get("type") in STEPS]
            later = STEPS[STEPS.index(aborted[0]) + 1:] if aborted else ()
            numbers = [re.search(r" type=(\d+)", m) for m in extra]
            if all(number and number[1] in later for number in numbers):
                return "Mustang-Regelabbruch"
    return ""


def identify(row, kind, missing, extra):
    if row["art"] in ("Null", "Rundung") and row["neu"].startswith("-0") and missing and not extra and all(
        re.search(r"(?:code=|\[ID )BR-(?:CO-1[124]|O-09)\b", m) for m in missing
    ):
        return "Negative Null"
    if row["art"] == "Preis" and kind == "Meldungen" and all(
        m.startswith("warning type=10 ") for m in missing + extra
    ):
        return "Stückpreis"
    if row["art"] == "Datum" and row["neu"].endswith("+14:01") and any(
        m.startswith("exception ") for m in extra
    ):
        return "Zeitzone"
    return "offen"


def short(message):
    """Regelkennung oder, bei Warnung 10, der nachgerechnete Betrag."""
    rule = re.search(r"(?:code=|\[ID )([^\] ]+)", message)
    if rule:
        return rule[1]
    amount = re.search(r"calculated total is ([^ ]+)", message)
    if amount:
        return f"10 ({amount[1]})"
    return message


def write_list(run, rows):
    inputs = {r["id"]: r for r in rows}
    with (run / "abweichungen.jsonl").open(encoding="utf-8") as log, \
            (run / "befunde.tsv").open("w", encoding="utf-8", newline="") as out:
        writer = csv.writer(out, delimiter="\t", lineterminator="\n")
        writer.writerow(["Variante", "Vergleich", "Kategorie", "Feld", "Wert", "Nur Java", "Nur Prüfkern", "Ursache"])
        for item in map(json.loads, log):
            if item["bekannt"]:
                continue
            row = inputs[item["id"]]
            value = row["neu"] if row["art"] not in ("Reihenfolge", "doppeln", "entfernen") else row["art"]
            writer.writerow([row["id"], item["vergleich"], item["kategorie"], row["feld"], value,
                             ", ".join(map(short, item["nur_java"])) or "-",
                             ", ".join(map(short, item["nur_pruefkern"])) or "-", item["ursache"]])


def evaluate(run, binary):
    with ThreadPoolExecutor(max_workers=4) as pool:
        names = [name for pair in PAIRS for name in pair]
        data = dict(zip(names, pool.map(lambda name: reports(run, binary, name), names)))
    summarize(run, data)


def summarize(run, data):
    rows = [json.loads(line) for line in (run / "eingaben.jsonl").read_text(encoding="utf-8").splitlines()]
    originals = {row["id"].split("-")[0] for row in rows}
    small = sorted(p.stem for p in (run / "xml").glob("klein-*.xml"))
    expected = originals | {row["id"] for row in rows} | set(small)
    table = ["| Vergleich | " + " | ".join(CATEGORIES) + " | bekannt |", "|---|---:|---:|---:|---:|---:|---:|"]
    with (run / "abweichungen.jsonl").open("w", encoding="utf-8") as log, \
            (run / "beispiele.tsv").open("w", encoding="utf-8") as examples:
        for tool, own in PAIRS:
            java, rust = data[tool], data[own]
            unexpected = (expected ^ java.keys()) | (rust.keys() - expected)
            if unexpected:
                raise ValueError(f"{tool}: Unerwartete oder fehlende Berichte: {unexpected}")
            for name in originals:
                if not java[name][0] or not rust[name][0] or java[name] != rust[name]:
                    raise ValueError(f"{tool}: Vorlage {name} ungültig oder abweichend")
            for name in small:
                kind, missing, extra = compare(java[name], rust.get(name))
                print(tool, name, kind, missing, extra, sep="\t", file=examples)
            raw, filtered, causes = Counter(), Counter(), Counter()
            for row in rows:
                stem = row["id"]
                kind, missing, extra = compare(java[stem], rust.get(stem))
                raw[kind] += 1
                if kind == "gleich":
                    filtered[kind] += 1
                    continue
                path = run / tool / f"{stem}-report.xml"
                reason = known(tool, path, kind, missing, extra)
                cause = reason or identify(row, kind, missing, extra)
                filtered["bekannt" if reason else kind] += 1
                causes[cause] += 1
                item = dict(id=stem, vergleich=tool, kategorie=kind, bekannt=bool(reason), ursache=cause,
                            java=java[stem][0], pruefkern=rust[stem][0] if stem in rust else None,
                            nur_java=missing, nur_pruefkern=extra)
                print(json.dumps(item, ensure_ascii=False), file=log)
            for label, totals in (("gesamt", raw), ("bereinigt", filtered)):
                values = " | ".join(str(totals[k]) for k in (*CATEGORIES, "bekannt"))
                table.append(f"| {tool} {label} | {values} |")
            print(tool, dict(causes))
    write_list(run, rows)
    report = "\n".join(table) + "\n"
    (run / "ergebnis.md").write_text(report, encoding="utf-8")
    print(report)
