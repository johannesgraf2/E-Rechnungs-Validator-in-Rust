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

/// Kategorie der Steuer, z. B. `S`, und ihr Satz in Prozent. Mustang rundet die Steuer je Paar einmal.
type Tax = (String, Decimal);

/// Position der Rechnung.
struct Line {
    id: Option<String>,
    parent: Option<String>,
    /// `DETAIL`, `GROUP` oder `INFORMATION`; nur bei Rechnungen mit Unterpositionen.
    status: Option<String>,
    /// Betrag nach Menge, Preis, Zu- und Abschlägen. Fehlen sie einer Gruppe, der angegebene.
    net: Decimal,
    /// Mit so vielen Nachkommastellen nennt ihn Mustang.
    digits: u32,
    tax: Option<Tax>,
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

/// Versandkosten.
const LOGISTICS: &str = "SpecifiedLogisticsServiceCharge";
/// Kategorie der Steuer, wenn keine angegeben ist.
const STANDARD: &str = "S";

/// Auffälligkeiten; keine, wenn eine nötige Zahl fehlt oder keine ist.
pub fn check(doc: &Document) -> Load<Vec<String>> {
    let invoice = Invoice { doc, refused: OnceCell::new() };
    let found = invoice.check().unwrap_or_default();
    invoice.refused.into_inner().map_or(Ok(found), Err)
}

fn cents(value: &Decimal) -> Decimal {
    value.round_half_up(2)
}

fn amount(value: &Decimal) -> String {
    value.to_fixed(2)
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
        let rounding = match sum(&[SUMS[0], SUMS[2]], &["RoundingAmount", "PayableRoundingAmount"]) {
            Some(id) => Some((self.number(id)?, self.digits(id))),
            None => None,
        };
        let prepaid = match self.all(&["TotalPrepaidAmount", "PrepaidAmount"]).next() {
            Some(id) => cents(&self.number(id)?),
            None => Decimal::ZERO,
        };

        let mut taxable: BTreeMap<Tax, Decimal> = BTreeMap::new();
        let mut total = Decimal::ZERO;
        for line in lines.iter().filter(|l| l.counts()) {
            total = total.add(&line.net);
            if let Some(tax) = &line.tax {
                let basis = taxable.entry(tax.clone()).or_default();
                *basis = basis.add(&line.net);
            }
        }
        let (mut charges, mut allowances) = (Decimal::ZERO, Decimal::ZERO);
        for id in self.surcharges() {
            let Some(charge) = self.is_charge(id, false) else { continue };
            let (value, tax) = self.surcharge(id)?;
            // Nur Versandkosten rundet Mustang nicht einzeln.
            let value = if self.doc.local_name(id) == LOGISTICS { value } else { cents(&value) };
            let side = if charge { &mut charges } else { &mut allowances };
            *side = side.add(&value);
            if let Some(tax) = tax {
                let basis = taxable.entry(tax).or_default();
                *basis = if charge { basis.add(&value) } else { basis.sub(&value) };
            }
        }
        let basis = cents(&total.add(&cents(&charges)).sub(&cents(&allowances)));
        let percent = Decimal::new(1, 2);
        let tax = taxable.iter().map(|((_, rate), basis)| cents(&basis.mul(rate).mul(&percent)));
        let mut calculated = tax.fold(basis.clone(), |sum, tax| sum.add(&tax)).sub(&prepaid);
        let mut digits = 2;
        if let Some((rounding, written)) = &rounding {
            calculated = calculated.add(rounding);
            digits = digits.max(*written);
        }
        // Mustang vergleicht die Texte. Mit `0.000` als Rundungsbetrag stimmt deshalb nie etwas.
        if calculated == due && digits == 2 {
            return Some(groups(&lines));
        }
        // Mustang zählt hier auch Gruppen und reine Angaben auf. Dann stimmt die Gleichung nicht.
        let mut nets: Vec<String> = lines.iter().filter(|l| l.counts()).map(|l| amount(&l.net)).collect();
        if nets.is_empty() {
            nets.push(amount(&total));
        }
        let rounding = rounding.map(|(value, digits)| format!(" and rounding amount {}", value.to_fixed(digits)));
        Some(vec![format!(
            "Arithmetical issue:Payable total in XML is {}, but calculated total is {} with tax basis {} and with \
             positions {} = {}{}",
            amount(&due),
            calculated.to_fixed(digits),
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
        let (mut net, mut digits) = (cents(&quantity.mul(&price).div_half_up(&per, 18)?.sub(&cents(&deducted))), 2);

        let status = document("LineStatusReasonCode");
        let given = find(&[settlement, &["SpecifiedTradeSettlementLineMonetarySummation"], &["LineTotalAmount"]]);
        if let Some(id) = given.filter(|_| status.as_deref() == Some("GROUP") && net.is_zero()) {
            net = self.number(id)?;
            digits = digits.max(self.digits(id));
        }
        let rate = find(&[settlement, &["ApplicableTradeTax"], &["RateApplicablePercent", "ApplicablePercent"]]);
        let rate = rate.or_else(|| find(&[&["Item"], &["ClassifiedTaxCategory"], &["Percent"]]));
        let tax = match rate {
            // In UBL übergeht Mustang die Kategorie.
            Some(rate) => Some((find(&[settlement, &["ApplicableTradeTax"], &["CategoryCode"]]), self.number(rate)?)),
            None => None,
        };
        let tax = tax.map(|(category, rate)| (category.map_or_else(|| STANDARD.into(), |id| self.raw(id)), rate));
        Some(Line { id: document("LineID"), parent: document("ParentLineID"), status, net, digits, tax })
    }

    /// Zu- und Abschläge auf die ganze Rechnung.
    fn surcharges(&self) -> impl Iterator<Item = NodeId> {
        let cii = self.all(&["ApplicableHeaderTradeSettlement"]);
        let ubl = self.doc.child_elements(Document::ROOT);
        let names = &["SpecifiedTradeAllowanceCharge", LOGISTICS, "AllowanceCharge"];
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
        let text = if line { &*text } else { text.trim() };
        Some(if line || !cii {
            !text.eq_ignore_ascii_case("false")
        } else {
            text.is_empty() || text.eq_ignore_ascii_case("true")
        })
    }

    /// Betrag und Steuer eines Zu- oder Abschlags.
    fn surcharge(&self, id: NodeId) -> Option<(Decimal, Option<Tax>)> {
        let logistics = self.doc.local_name(id) == LOGISTICS;
        let value = self.number(self.child(id, &["ActualAmount", "Amount", "AppliedAmount"])?)?;
        let tax = self.child(id, &["CategoryTradeTax", "TaxCategory", "AppliedTradeTax"]);
        let rate = tax.and_then(|tax| self.child(tax, &["RateApplicablePercent", "ApplicablePercent", "Percent"]));
        // Ohne Satz fällt keine Steuer an.
        let Some(rate) = rate else { return Some((value, None)) };
        let category = tax.and_then(|tax| self.child(tax, &["CategoryCode", "ID"])).filter(|_| !logistics);
        let category = category.map_or_else(|| STANDARD.into(), |id| self.text(id));
        Some((value, Some((category, self.number(rate)?))))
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

    /// Nachkommastellen, wie sie dastehen, auch Nullen.
    fn digits(&self, id: NodeId) -> u32 {
        self.text(id).split_once('.').map_or(0, |(_, digits)| digits.len() as u32)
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
    let mut sums: HashMap<&str, (Decimal, u32)> = HashMap::new();
    for part in lines.iter().filter(|l| l.is("DETAIL") || l.is("GROUP")) {
        if let Some(parent) = &part.parent {
            let (sum, digits) = sums.entry(parent).or_default();
            *sum = sum.add(&part.net);
            *digits = part.digits.max(*digits);
        }
    }
    let (mut out, mut quota, mut omitted) = (Vec::new(), Quota::default(), 0);
    for group in lines.iter().filter(|l| l.is("GROUP")) {
        let Some(id) = &group.id else { continue };
        // Ohne Unterpositionen ist die Summe `0`.
        let (sum, digits) = sums.get(&**id).unwrap_or(&(Decimal::ZERO, 0));
        if *sum == group.net {
            continue;
        }
        if quota.is_full() {
            omitted += 1;
            continue;
        }
        out.push(format!(
            "Sub invoice line hierarchy mismatch: GROUP line {id} has total {} but sum of child lines is {}",
            group.net.to_fixed(group.digits),
            sum.to_fixed(*digits)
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

    /// Zuschlag (11) oder Abschlag (9)? Die Sollwerte stammen von Mustang 2.27.0.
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

    /// Die Steuer wird je Kategorie und Satz einmal gerundet. Die Sollwerte stammen von Mustang 2.27.0.
    #[test]
    fn rundet_die_steuer_je_kategorie_und_satz() {
        let charge = |category: &str, rate: &str| {
            format!(
                "<SpecifiedTradeAllowanceCharge><ChargeIndicator>true</ChargeIndicator>\
                 <ActualAmount>0.04</ActualAmount><CategoryTradeTax><CategoryCode>{category}</CategoryCode>\
                 <RateApplicablePercent>{rate}</RateApplicablePercent></CategoryTradeTax>\
                 </SpecifiedTradeAllowanceCharge>"
            )
        };
        // Zu 10,12 kommen 0,0228 Steuer oder, getrennt, 0,0152 und 0,0076.
        for (category, rate, want) in [("S", "19", "10.14"), ("S", "19.00", "10.14"), ("K", "19", "10.15")] {
            let header = charge("S", "19").repeat(2) + &charge(category, rate);
            assert_eq!(calculated(cii("10", "", &header)), want, "{category} {rate}");
        }
    }

    /// Mustang übernimmt die Nachkommastellen des Rundungsbetrags und vergleicht den Zahlbetrag als Text.
    #[test]
    fn rundungsbetrag() {
        for (rounding, due, want) in [
            ("+0.5", "10.50", None),
            ("-0.02", "9.98", None),
            ("-0", "11", Some(("11.00", "10.00", "0"))),
            ("0.004", "10", Some(("10.00", "10.004", "0.004"))),
            ("0.000", "10", Some(("10.00", "10.000", "0.000"))),
        ] {
            let sums = format!("<RoundingAmount>{rounding}</RoundingAmount><DuePayableAmount>{due}</DuePayableAmount>");
            let xml = cii("10", "", "").replace("<DuePayableAmount>0</DuePayableAmount>", &sums);
            let found = check(&Document::parse_str(xml).unwrap()).unwrap();
            let want = want.map(|(due, calculated, rounding)| {
                format!(
                    "Arithmetical issue:Payable total in XML is {due}, but calculated total is {calculated} with tax basis \
                     10.00 and with positions 10.00 = 10.00 and rounding amount {rounding}"
                )
            });
            assert_eq!(found, want.into_iter().collect::<Vec<_>>(), "{rounding}");
        }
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
            digits: 2,
            tax: None,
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
