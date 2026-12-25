//! Rechnet eine Rechnung nach: Ergeben Mengen, Preise, Zu- und Abschläge und Steuersätze den
//! Zahlbetrag?
//!
//! Die offiziellen Regeln prüfen nur, ob die Summen zueinander passen, nicht ob eine Position richtig
//! gerechnet ist. Rechenweg und Wortlaut folgen Mustang. Das Ergebnis ist ein Hinweis, kein Fehler.

use crate::decimal::Decimal;
use crate::write::Quota;
use crate::xml::{Document, NodeId};
use crate::{Load, LoadError};
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap};

/// Position der Rechnung.
struct Line {
    id: Option<String>,
    parent: Option<String>,
    /// `DETAIL`, `GROUP` oder `INFORMATION`; nur bei Rechnungen mit Unterpositionen.
    status: Option<String>,
    /// Betrag nach Menge, Preis, Zu- und Abschlägen.
    net: Decimal,
    /// Steuersatz in Prozent.
    rate: Option<Decimal>,
}

impl Line {
    fn is(&self, status: &str) -> bool {
        self.status.as_deref() == Some(status)
    }

    /// Zählt die Position zur Summe? Gruppen und reine Angaben tun es nicht.
    fn counts(&self) -> bool {
        self.status.is_none() || self.is("DETAIL")
    }
}

/// Auffälligkeiten; keine, wenn eine nötige Zahl fehlt oder keine ist.
pub fn check(doc: &Document) -> Load<Vec<String>> {
    let invoice = Invoice { doc, refused: OnceCell::new() };
    let found = invoice.check().unwrap_or_default();
    invoice.refused.into_inner().map_or(Ok(found), Err)
}

fn cents(value: &Decimal) -> Decimal {
    value.round_half_up(2)
}

/// Mindestens zwei Nachkommastellen.
fn amount(value: &Decimal) -> String {
    value.to_fixed(value.scale().max(2))
}

struct Invoice<'d> {
    doc: &'d Document,
    /// Warum sich die Rechnung nicht nachrechnen lässt, obwohl alle Zahlen da sind.
    refused: OnceCell<LoadError>,
}

impl Invoice<'_> {
    fn check(&self) -> Option<Vec<String>> {
        const SUMS: [&str; 3] = [
            "SpecifiedTradeSettlementHeaderMonetarySummation",
            "SpecifiedTradeSettlementMonetarySummation",
            "LegalMonetaryTotal",
        ];
        let lines = self.all(&["IncludedSupplyChainTradeLineItem", "InvoiceLine", "CreditNoteLine"]);
        let lines = lines.map(|id| self.line(id)).collect::<Option<Vec<_>>>()?;
        if lines.is_empty() {
            return None;
        }
        let sum = |of: &[&str], name: &[&str]| self.all(of).find_map(|s| self.child(s, name));
        let due = sum(&[SUMS[0], SUMS[2]], &["DuePayableAmount", "PayableAmount"]);
        let due = due.or_else(|| sum(&SUMS, &["GrandTotalAmount", "TaxInclusiveAmount"]))?;
        let due = cents(&self.number(due)?);
        let rounding = sum(&[SUMS[0], SUMS[2]], &["RoundingAmount", "PayableRoundingAmount"]);
        let prepaid = match self.all(&["TotalPrepaidAmount", "PrepaidAmount"]).next() {
            Some(id) => cents(&self.number(id)?),
            None => Decimal::ZERO,
        };

        // Bemessungsgrundlage je Steuersatz.
        let mut rates: BTreeMap<Decimal, Decimal> = BTreeMap::new();
        let mut total = Decimal::ZERO;
        for line in lines.iter().filter(|l| l.counts()) {
            total = total.add(&line.net);
            if let Some(rate) = &line.rate {
                let basis = rates.entry(rate.clone()).or_default();
                *basis = basis.add(&line.net);
            }
        }
        let (mut charges, mut allowances) = (Decimal::ZERO, Decimal::ZERO);
        for id in self.surcharges() {
            let Some(charge) = self.is_charge(id, false) else { continue };
            let (value, rate) = self.surcharge(id)?;
            let side = if charge { &mut charges } else { &mut allowances };
            *side = side.add(&value);
            if let Some(rate) = rate {
                let basis = rates.entry(rate).or_default();
                *basis = cents(&if charge { basis.add(&value) } else { basis.sub(&value) });
            }
        }
        let basis = cents(&total.add(&cents(&charges)).sub(&cents(&allowances)));
        let percent = Decimal::new(1, 2);
        let tax = rates.iter().map(|(rate, basis)| cents(&basis.mul(rate).mul(&percent)));
        let mut calculated = tax.fold(basis.clone(), |sum, tax| sum.add(&tax)).sub(&prepaid);
        if let Some(rounding) = rounding {
            calculated = calculated.add(&self.number(rounding)?);
        }
        if calculated == due {
            return Some(groups(&lines));
        }
        // Mustang zählt hier auch Gruppen und reine Angaben auf. Dann stimmt die Gleichung nicht.
        let mut nets: Vec<String> = lines.iter().filter(|l| l.counts()).map(|l| amount(&l.net)).collect();
        if nets.is_empty() {
            nets.push(amount(&total));
        }
        let rounding = rounding.map(|id| format!(" and rounding amount {}", self.text(id).trim_start_matches('+')));
        Some(vec![format!(
            "Arithmetical issue:Payable total in XML is {}, but calculated total is {} with tax basis {} and with \
             positions {} = {}{}",
            amount(&due),
            amount(&calculated),
            amount(&basis),
            amount(&total),
            nets.join(" + "),
            rounding.unwrap_or_default(),
        )])
    }

    fn line(&self, id: NodeId) -> Option<Line> {
        let find = |path: &[&[&str]]| path.iter().try_fold(id, |id, names| self.child(id, names));
        let number = |path: &[&[&str]], missing| find(path).map_or(Some(missing), |id| self.number(id));
        let document = |name: &str| find(&[&["AssociatedDocumentLineDocument"], &[name]]).map(|id| self.raw(id));
        let price: &[&str] = &["NetPriceProductTradePrice"];
        let agreement: &[&str] = &["SpecifiedLineTradeAgreement", "SpecifiedSupplyChainTradeAgreement"];
        let delivery: &[&str] = &["SpecifiedLineTradeDelivery", "SpecifiedSupplyChainTradeDelivery"];
        let settlement: &[&str] = &["SpecifiedLineTradeSettlement", "SpecifiedSupplyChainTradeSettlement"];

        let price_of = |cii: &str, ubl: &str, missing| match find(&[agreement, price, &[cii]]) {
            Some(id) => self.number(id),
            None => number(&[&["Price"], &[ubl]], missing),
        };
        let price = price_of("ChargeAmount", "PriceAmount", Decimal::ZERO)?;
        let quantity = find(&[delivery, &["BilledQuantity"]]);
        let quantity = quantity.or_else(|| find(&[&["InvoicedQuantity", "CreditedQuantity"]]));
        let quantity = quantity.map_or(Some(Decimal::ZERO), |id| self.number(id))?;
        let mut per = price_of("BasisQuantity", "BaseQuantity", Decimal::ONE)?;
        if per.is_zero() {
            per = Decimal::ONE;
        }

        let mut deducted = Decimal::ZERO;
        let holder = find(&[settlement]).unwrap_or(id);
        for surcharge in self.children(holder, &["SpecifiedTradeAllowanceCharge", "AllowanceCharge"]) {
            let Some(charge) = self.is_charge(surcharge, true) else { continue };
            let (value, _) = self.surcharge(surcharge)?;
            deducted = if charge { deducted.sub(&value) } else { deducted.add(&value) };
        }
        let mut net = cents(&quantity.mul(&price).div_half_up(&per, 18)?.sub(&cents(&deducted)));

        let status = document("LineStatusReasonCode");
        if status.as_deref() == Some("GROUP") && net.is_zero() {
            net = number(
                &[settlement, &["SpecifiedTradeSettlementLineMonetarySummation"], &["LineTotalAmount"]],
                net.clone(),
            )?;
        }
        let rate = find(&[settlement, &["ApplicableTradeTax"], &["RateApplicablePercent", "ApplicablePercent"]]);
        let rate = rate.or_else(|| find(&[&["Item"], &["ClassifiedTaxCategory"], &["Percent"]]));
        let rate = rate.map(|id| self.number(id)).map_or(Some(None), |rate| rate.map(Some))?;
        Some(Line { id: document("LineID"), parent: document("ParentLineID"), status, net, rate })
    }

    /// Zu- und Abschläge auf die ganze Rechnung.
    fn surcharges(&self) -> impl Iterator<Item = NodeId> {
        let cii = self.all(&["ApplicableHeaderTradeSettlement"]);
        let ubl = self.doc.child_elements(Document::ROOT);
        let names = &["SpecifiedTradeAllowanceCharge", "SpecifiedLogisticsServiceCharge", "AllowanceCharge"];
        cii.chain(ubl).flat_map(|id| self.children(id, names))
    }

    /// Zuschlag statt Abschlag? `None`: Mustang übergeht den Eintrag.
    ///
    /// Erlaubt sind nur `true` und `false`. Alles andere liest Mustang in CII und UBL und bei Positionen (`line`)
    /// und der ganzen Rechnung verschieden.
    fn is_charge(&self, id: NodeId, line: bool) -> Option<bool> {
        let cii = self.doc.local_name(id) == "SpecifiedTradeAllowanceCharge";
        let find = |id, name| {
            let mut found = self.children(id, name);
            if line { found.next() } else { found.last() }
        };
        let outer = find(id, &["ChargeIndicator"]);
        let inner = outer.and_then(|id| find(id, &["Indicator"]));
        if line && cii && inner.is_none() {
            return None;
        }
        let text = inner.or(outer).map_or_else(String::new, |id| self.raw(id));
        Some(match (line, cii) {
            (true, _) => !text.eq_ignore_ascii_case("false"),
            (false, true) => matches!(text.trim(), "true" | ""),
            (false, false) => text.trim() != "false",
        })
    }

    /// Betrag und Steuersatz eines Zu- oder Abschlags.
    fn surcharge(&self, id: NodeId) -> Option<(Decimal, Option<Decimal>)> {
        let logistics = self.doc.local_name(id) == "SpecifiedLogisticsServiceCharge";
        let value = self.number(self.child(id, &["ActualAmount", "Amount", "AppliedAmount"])?)?;
        let tax = self.child(id, &["CategoryTradeTax", "TaxCategory", "AppliedTradeTax"]);
        let rate = tax.and_then(|tax| self.child(tax, &["RateApplicablePercent", "ApplicablePercent", "Percent"]));
        let rate = match rate {
            Some(rate) => Some(self.number(rate)?),
            None => (!logistics).then_some(Decimal::ZERO),
        };
        Some((value, rate))
    }

    /// Alle Elemente mit einem dieser Namen, gleich in welchem Namensraum.
    fn all(&self, names: &[&str]) -> impl Iterator<Item = NodeId> {
        let doc = self.doc;
        (0..doc.len()).filter(move |&id| doc.is_element(id) && names.contains(&doc.local_name(id)))
    }

    fn children(&self, id: NodeId, names: &[&str]) -> impl Iterator<Item = NodeId> {
        self.doc.child_elements(id).filter(move |&c| names.contains(&self.doc.local_name(c)))
    }

    fn child(&self, id: NodeId, names: &[&str]) -> Option<NodeId> {
        self.children(id, names).next()
    }

    fn raw(&self, id: NodeId) -> String {
        self.doc.string_value(id).into()
    }

    fn text(&self, id: NodeId) -> String {
        self.doc.string_value(id).trim().into()
    }

    fn number(&self, id: NodeId) -> Option<Decimal> {
        Decimal::parse(self.doc.string_value(id).trim()).unwrap_or_else(|e| {
            self.refused.get_or_init(|| e);
            None
        })
    }
}

/// Gruppen, deren Betrag nicht die Summe ihrer Unterpositionen ist.
fn groups(lines: &[Line]) -> Vec<String> {
    let mut sums: HashMap<&str, Decimal> = HashMap::new();
    for part in lines.iter().filter(|l| l.is("DETAIL") || l.is("GROUP")) {
        if let Some(parent) = &part.parent {
            let sum = sums.entry(parent).or_default();
            *sum = sum.add(&part.net);
        }
    }
    let (mut out, mut quota, mut omitted) = (Vec::new(), Quota::default(), 0);
    for group in lines.iter().filter(|l| l.is("GROUP")) {
        let Some(id) = &group.id else { continue };
        let sum = sums.get(&**id);
        if *sum.unwrap_or(&Decimal::ZERO) == group.net {
            continue;
        }
        if quota.is_full() {
            omitted += 1;
            continue;
        }
        let sum = sum.map_or("0".into(), amount);
        out.push(format!(
            "Sub invoice line hierarchy mismatch: GROUP line {id} has total {} but sum of child lines is {sum}",
            amount(&group.net)
        ));
        quota.add(&[&out[out.len() - 1]]);
    }
    if omitted > 0 {
        out.push(format!("Weitere Gruppen, deren Betrag nicht stimmt, sind nicht aufgeführt (Anzahl: {omitted})."));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Rechnung in CII mit einer Position. Zahlbetrag ist 0, damit immer eine Meldung kommt.
    fn cii(price: &str, line: &str, header: &str) -> String {
        format!(
            "<CrossIndustryInvoice><IncludedSupplyChainTradeLineItem><SpecifiedLineTradeAgreement>\
             <NetPriceProductTradePrice><ChargeAmount>{price}</ChargeAmount></NetPriceProductTradePrice>\
             </SpecifiedLineTradeAgreement><SpecifiedLineTradeDelivery><BilledQuantity>1</BilledQuantity>\
             </SpecifiedLineTradeDelivery><SpecifiedLineTradeSettlement>{line}</SpecifiedLineTradeSettlement>\
             </IncludedSupplyChainTradeLineItem><ApplicableHeaderTradeSettlement>{header}\
             <SpecifiedTradeSettlementHeaderMonetarySummation><DuePayableAmount>0</DuePayableAmount>\
             </SpecifiedTradeSettlementHeaderMonetarySummation></ApplicableHeaderTradeSettlement>\
             </CrossIndustryInvoice>"
        )
    }

    /// Dieselbe Rechnung in UBL.
    fn ubl(price: &str, line: &str, header: &str) -> String {
        format!(
            "<Invoice>{header}<LegalMonetaryTotal><PayableAmount>0</PayableAmount></LegalMonetaryTotal><InvoiceLine>\
             <InvoicedQuantity>1</InvoicedQuantity>{line}<Price><PriceAmount>{price}</PriceAmount></Price>\
             </InvoiceLine></Invoice>"
        )
    }

    /// Nachgerechneter Zahlbetrag aus der Meldung.
    fn calculated(xml: String) -> String {
        let found = check(&Document::parse_str(xml).unwrap()).unwrap();
        found
            .first()
            .map_or("0", |text| text.split("calculated total is ").nth(1).unwrap())
            .split(' ')
            .next()
            .unwrap()
            .into()
    }

    /// Stückpreise knapp unter einem halben Cent. Mustang rundet erst auf 18 Stellen, dann auf zwei.
    #[test]
    fn rundet_zweimal_wie_mustang() {
        for (price, want) in [
            ("0.004999999999999999", "0"),
            ("0.0049999999999999999", "0.01"),
            ("1.0049999999999999999", "1.01"),
            ("0.9949999999999999999", "1.00"),
            ("0.9949999999999999994", "0.99"),
        ] {
            for xml in [cii(price, "", ""), ubl(price, "", "")] {
                assert_eq!(calculated(xml), want, "{price}");
            }
        }
    }

    /// Zuschlag (11) oder Abschlag (9)? Die Sollwerte stammen von Mustang 2.26.0.
    #[test]
    fn schreibweisen_fuer_zuschlag_und_abschlag() {
        let entry = |value: Option<&str>| {
            let value = |tag: &str| value.map_or(String::new(), |v| format!("<{tag}>{v}</{tag}>"));
            let cii =
                format!("<ChargeIndicator>{}</ChargeIndicator><ActualAmount>1</ActualAmount>", value("Indicator"));
            let ubl = format!("{}<Amount>1</Amount>", value("ChargeIndicator"));
            [
                format!("<SpecifiedTradeAllowanceCharge>{cii}</SpecifiedTradeAllowanceCharge>"),
                format!("<AllowanceCharge>{ubl}</AllowanceCharge>"),
            ]
        };
        // Position und ganze Rechnung in CII, dann dasselbe in UBL.
        for (value, want) in [
            (Some("true"), ["11.00", "11.00", "11.00", "11.00"]),
            (Some("false"), ["9.00", "9.00", "9.00", "9.00"]),
            (Some("0"), ["11.00", "9.00", "11.00", "11.00"]),
            (Some("1"), ["11.00", "9.00", "11.00", "11.00"]),
            (Some("\n true "), ["11.00", "11.00", "11.00", "11.00"]),
            (Some("\n false "), ["11.00", "9.00", "11.00", "9.00"]),
            // Ohne Angabe übergeht Mustang den Eintrag bei Positionen in CII; in UBL stürzt es ab.
            (None, ["10.00", "11.00", "11.00", "11.00"]),
        ] {
            let [c, u] = entry(value);
            let found = [cii("10", &c, ""), cii("10", "", &c), ubl("10", &u, ""), ubl("10", "", &u)].map(calculated);
            assert_eq!(found, want, "{value:?}");
        }
        let twice = entry(Some("false</Indicator><Indicator>true"))[0].clone();
        assert_eq!([cii("10", &twice, ""), cii("10", "", &twice)].map(calculated), ["9.00", "11.00"]);
    }

    /// Zählt keine Position zur Summe, steht hinter dem Gleichheitszeichen trotzdem ein Betrag.
    #[test]
    fn nur_gruppen_und_angaben() {
        let status = "</SpecifiedLineTradeSettlement><AssociatedDocumentLineDocument><LineStatusReasonCode>INFORMATION\
                      </LineStatusReasonCode></AssociatedDocumentLineDocument><SpecifiedLineTradeSettlement>";
        let xml = cii("10", status, "").replace(">0</DuePayableAmount>", ">1</DuePayableAmount>");
        let found = check(&Document::parse_str(xml).unwrap()).unwrap();
        assert_eq!(
            found,
            ["Arithmetical issue:Payable total in XML is 1.00, but calculated total is 0.00 with tax basis 0.00 and \
              with positions 0.00 = 0.00"]
        );
    }

    /// Zu jeder Gruppe alle Positionen durchzugehen, dauert bei dieser Menge Minuten.
    #[test]
    fn sehr_viele_gruppen() {
        let start = Instant::now();
        let line = |status: &str, id: usize, parent: Option<usize>| Line {
            id: Some(id.to_string()),
            parent: parent.map(|parent| parent.to_string()),
            status: Some(status.into()),
            net: Decimal::ONE,
            rate: None,
        };
        let count = 50_000;
        let good = (0..count).flat_map(|i| [line("GROUP", i, None), line("DETAIL", count + i, Some(i))]);
        let mut lines: Vec<Line> = good.collect();
        assert!(groups(&lines).is_empty());
        lines.retain(|line| line.is("GROUP"));
        let found = groups(&lines);
        assert_eq!(
            found[0],
            "Sub invoice line hierarchy mismatch: GROUP line 0 has total 1.00 but sum of child lines is 0"
        );
        let listed = found.len() - 1;
        let missing = count - listed;
        assert_eq!(
            found[listed],
            format!("Weitere Gruppen, deren Betrag nicht stimmt, sind nicht aufgeführt (Anzahl: {missing}).")
        );
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    }
}
