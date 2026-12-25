"""Kleine Prüfungen ohne Downloads oder Java."""

from collections import Counter
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from xml.etree import ElementTree as ET

from auswertung import compare, known
from lauf import reduced
from varianten import SEED, changes, variants


class Mutationen(unittest.TestCase):
    def test_ein_eingriff(self):
        xml = b"""<a:B xmlns:a="urn:a"><a:C/><a:D><a:PriceAmount currencyID="EUR">1.00</a:PriceAmount>
          <a:Percent>7</a:Percent><a:CategoryCode>S</a:CategoryCode><a:IssueDate>2026-01-01</a:IssueDate>
          </a:D><a:E/></a:B>"""
        kinds = set()
        for kind, field, a, b, after in changes(xml):
            ET.fromstring(xml[:a] + after + xml[b:])
            kinds.add(kind)
            if field == "a:D" and kind == "entfernen":
                self.assertEqual(xml[:a] + xml[b:], b'<a:B xmlns:a="urn:a"><a:C/><a:E/></a:B>')
        self.assertEqual(kinds, {"entfernen", "doppeln", "Cent", "Rundung", "Preis", "Steuersatz",
                                 "Steuerkategorie", "Codeliste", "Datum", "Leerwert", "Reihenfolge", "Namensraum"})
        batch = list(variants(xml, 20, SEED))
        self.assertEqual(batch, list(variants(xml, 20, SEED)))
        self.assertNotEqual(batch, list(variants(xml, 20, SEED + 1)))
        self.assertEqual(len({xml, *(v[-1] for v in batch)}), len(batch) + 1)
        for _, _, a, b, after, data in batch:
            self.assertEqual(data, xml[:a] + after + xml[b:])

    def test_kleine_beispiele(self):
        cases = reduced()
        for xml in cases.values():
            ET.fromstring(xml)
        self.assertIn("<CalculatedAmount>-0.0<", cases["null"])
        self.assertIn("<ChargeAmount>0.0049999999999999999<", cases["preis"])
        self.assertIn("<CalculatedAmount>0<", cases["preis-rust"])
        self.assertIn("<a:InvoiceLine>", cases["position"])
        self.assertIn("+14:00", cases["zeitzone"])

    def test_urteile_und_mehrfache_meldungen(self):
        good = True, Counter(["Hinweis"])
        bad = False, Counter(["Fehler"])
        self.assertEqual(compare(good, bad)[0], "FP")
        self.assertEqual(compare(bad, good)[0], "FN")
        self.assertEqual(compare(bad, None)[0], "kein Ergebnis")
        self.assertEqual(compare(good, good)[0], "gleich")
        self.assertEqual(compare(good, (True, Counter(["Hinweis"] * 2))), ("Meldungen", [], ["Hinweis"]))

    def test_keine_pauschale_ausnahme_fuer_meldung_22(self):
        with TemporaryDirectory() as tmp:
            report = Path(tmp) / "bericht.xml"
            extra = ["exception type=22"]
            report.write_text("<validation><xml/></validation>")
            self.assertEqual(known("mustang", report, "FP", [], extra), "Mustang-Regelabbruch")
            self.assertFalse(known("mustang", report, "Meldungen", ["BR-29"], extra))
            report.write_text("<validation><xml><info><rules><fired>1</fired></rules></info></xml></validation>")
            self.assertFalse(known("mustang", report, "Meldungen", [], extra))

    def test_nur_bekannte_differenz_ausblenden(self):
        rust = ["error criterion=[0-9]{2} location=/a type=24 [ID A]"]
        java = ["error criterion=[0-9]2 location=/a type=24 [ID A]"]
        self.assertEqual(known("mustang", None, "Meldungen", java, rust), "Klammern im criterion")
        self.assertFalse(known("mustang", None, "Meldungen", java, rust + ["error type=18"]))
        self.assertFalse(known("kosit", None, "Meldungen", ["BR-CO-14"], ["message code=PROCESSING_ERROR ..."]))
