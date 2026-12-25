"""Reproduzierbarer Abgleich mit den Werkzeugen und Regeldateien aus dem README."""

from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
from tempfile import mkdtemp
from urllib.request import urlopen
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from auswertung import evaluate
from varianten import SEED, attachment, embed, sources, variants

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
CACHE = REPO / "target" / "abgleich"
BIN = REPO / "target" / "release" / ("pruefkern.exe" if os.name == "nt" else "pruefkern")
KOSIT = CACHE / "validator-standalone.jar"
MUSTANG = CACHE / "Mustang-CLI.jar"
FILES = {
    KOSIT.name: (
        "https://github.com/itplr-kosit/validator/releases/download/v1.6.3/validator-1.6.3-standalone.jar",
        "799e64befca97d4080e03608c80b85dd5a5ecc5f4ae4f35d1116ec2855b9a7c9"),
    MUSTANG.name: (
        "https://github.com/ZUGFeRD/mustangproject/releases/download/core-2.26.0/Mustang-CLI-2.26.0.jar",
        "42d7868cb68264874a7b8cab4c3587b03b23ccc7cd72373da917f66758bb9736"),
    "xrechnung.zip": (
        "https://github.com/itplr-kosit/validator-configuration-xrechnung/releases/download/"
        "v2026-08-31/xrechnung-3.0.2-validator-configuration-2026-08-31.zip",
        "2530cd107c414511c5d0462ec10f886910395abfca820db82e83d70bf01221a8"),
    "tests.zip": (
        "https://codeload.github.com/itplr-kosit/xrechnung-testsuite/zip/refs/tags/v2026-08-31",
        "f31ba403a93223c2862af695cf0150f0a229bfc5ab0aa41736cf972f9944b69b"),
    "beispiel.pdf": (
        "https://raw.githubusercontent.com/ZUGFeRD/corpus/031269e9c4f15dc1ce79da7e4b3f7dd5d294f059/"
        "ZUGFeRDv2/correct/Mustangproject/MustangGnuaccountingBeispielRE-20201121_508.pdf",
        "ed0291114a1dae7070fb6c242e217705edccbefc006c750a79e028ddd99ccdb6"),
}


def prepare():
    CACHE.mkdir(parents=True, exist_ok=True)
    for name, (url, digest) in FILES.items():
        path = CACHE / name
        data = path.read_bytes() if path.exists() else urlopen(url, timeout=120).read()
        if sha256(data).hexdigest() != digest:
            raise ValueError(f"Unerwartete Prüfsumme für {path}")
        if not path.exists():
            path.write_bytes(data)
    run = Path(mkdtemp(prefix="mutation-", dir=CACHE))
    with ZipFile(CACHE / "xrechnung.zip") as archive:
        archive.extractall(run / "xrechnung")
    return run


def generate(run):
    for folder in ("xml", "pdf", "anhang"):
        (run / folder).mkdir()
    pdf_dir = run / "pdf"
    seen = set()
    with (run / "eingaben.jsonl").open("w", encoding="utf-8") as manifest:
        for name, original, pdf in sources(CACHE):
            xml_dir = run / ("anhang" if pdf else "xml")
            (xml_dir / f"{name}.xml").write_bytes(original)
            if pdf:
                if embed(pdf, original) != pdf:
                    raise ValueError("PDF-Vorlage lässt sich nicht verlustfrei zusammensetzen")
                (pdf_dir / f"{name}.pdf").write_bytes(pdf)
            for i, change in enumerate(variants(original, 700 if pdf else 400, SEED), 1):
                kind, field, a, b, after, xml = change
                stem = f"{name}-{i:03}"
                ET.fromstring(xml)
                digest = sha256(xml).hexdigest()
                if digest in seen:
                    raise ValueError(f"Doppelte Variante {stem}")
                seen.add(digest)
                (xml_dir / f"{stem}.xml").write_bytes(xml)
                if pdf:
                    data = embed(pdf, xml)
                    if attachment(data) != xml:
                        raise ValueError(stem)
                    (pdf_dir / f"{stem}.pdf").write_bytes(data)
                row = dict(id=stem, art=kind, feld=field, start=a, ende=b, neu=after.decode(), sha256=digest)
                print(json.dumps(row, ensure_ascii=False), file=manifest)
    if len(seen) < 10_000:
        raise ValueError("Zu wenige Varianten")
    for name, xml in reduced().items():
        (run / "xml" / f"klein-{name}.xml").write_text(xml, encoding="utf-8", newline="\n")


def reduced():
    """Reduzierte Gegenbeispiele und Kontrollen, getrennt von der Stichprobe."""
    examples = HERE / "beispiele"
    zero = (examples / "null.xml").read_text(encoding="utf-8")
    control = zero.replace("-0.0", "0")
    # Nur BR-CO-14 braucht den Steuerbetrag in der Summenzeile.
    simple = control.replace('    <TaxTotalAmount currencyID="EUR">0</TaxTotalAmount>\n', '')
    one = simple.replace(">0<", ">1<").replace("<CalculatedAmount>1", "<CalculatedAmount>0")
    period = (examples / "zeitraum.xml").read_text(encoding="utf-8")
    start = "<a:InvoicePeriod>"
    end = "</a:InvoicePeriod>"
    # Ohne Zahlbetrag bricht Java beim Nachrechnen der Position mit einer weiteren Ausnahme ab.
    total = "<a:LegalMonetaryTotal><b:PayableAmount>0</b:PayableAmount></a:LegalMonetaryTotal>"
    line = period.replace(start, total + "\n <a:InvoiceLine>" + start).replace(end, end + "</a:InvoiceLine>")
    cases = {
        "null": zero,
        "kontrolle": control,
        "rundung": zero.replace("-0.0", "-0.005"),
        "steuersumme": control.replace('currencyID="EUR">0', 'currencyID="EUR">-0'),
        "preis": simple.replace("<ChargeAmount>0", "<ChargeAmount>0.0049999999999999999"),
        "preis-rust": one.replace("<ChargeAmount>1", "<ChargeAmount>0.9949999999999999999"),
        "preis-beide": simple.replace("<ChargeAmount>0", "<ChargeAmount>1.0049999999999999999"),
        "zeitraum": period,
        "position": line,
        "zeitzone": period.replace("+14:01", "+14:00"),
    }
    for field in ("ChargeTotalAmount", "AllowanceTotalAmount"):
        cases[field] = simple.replace("<TaxBasisTotalAmount>", f"<{field}>-0.0</{field}><TaxBasisTotalAmount>")
    return cases


def validate(run):
    # KoSIT sieht alle XML-Dateien. Mustang bekommt für jede PDF-Variante nur das PDF.
    java = ["java", "-Xmx2g", "-Duser.timezone=UTC", "-Duser.language=en", "-Dfile.encoding=UTF-8"]
    config = run / "xrechnung"
    jobs = {
        "kosit": java + ["-jar", KOSIT, "-s", config / "scenarios.xml", "-r", config, "-o", "kosit", "xml", "anhang"],
        "mustang": java + ["-cp", MUSTANG, HERE.parent / "Mustang.java", "xml", "mustang"],
        "mustang-pdf": java + ["-cp", MUSTANG, HERE.parent / "Mustang.java", "pdf", "mustang"],
        "rust-k": [BIN, "kosit", "--scenarios", config / "scenarios.xml", "--output-dir", "rust-k", "xml", "anhang"],
        "rust-m": [BIN, "mustang", "--rules", MUSTANG, "--output-dir", "rust-m", "xml", "pdf"],
    }
    for name in ("kosit", "mustang", "rust-k", "rust-m"):
        (run / name).mkdir()

    def check(name):
        log = run / f"{name}.log"
        with log.open("wb") as out:
            result = subprocess.run(jobs[name], cwd=run, input=b"", stdout=out, stderr=subprocess.STDOUT)
        print(name, result.returncode, log, flush=True)
        # KoSIT gibt die Zahl der Ablehnungen zurück (auf Unix nur das niederwertige Byte).
        # Ob alle Berichte vorliegen, prüft die Auswertung gegen die Eingabeliste.
        if name == "kosit":
            if b"Rejected:" not in log.read_bytes():
                raise RuntimeError(log)
        elif result.returncode not in ((0, 1, 2) if name.startswith("rust-") else (0,)):
            raise RuntimeError(log)

    with ThreadPoolExecutor(max_workers=5) as pool:
        list(pool.map(check, jobs))


if __name__ == "__main__":
    subprocess.run(["cargo", "build", "--release", "--locked", "--bin", "pruefkern", "--example", "berichte"],
                   cwd=REPO, check=True)
    directory = prepare()
    print(directory, flush=True)
    generate(directory)
    validate(directory)
    evaluate(directory, BIN.with_name("examples") / ("berichte" + BIN.suffix))
