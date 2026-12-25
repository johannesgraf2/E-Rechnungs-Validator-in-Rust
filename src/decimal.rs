//! Exakte Dezimalzahlen für `xs:decimal` und `xs:integer`.
//!
//! Beträge werden nie als Gleitkommazahl gerechnet, wenn die Regel `xs:decimal` verlangt. Kleine
//! Werte rechnen in `i128`; läuft etwas über, geht es ohne Genauigkeitsverlust in `BigInt` weiter.

use crate::{Load, bad};
use num_bigint::{BigInt, Sign};
use std::cmp::Ordering;

/// Mindestzahl an Nachkommastellen bei der Division (wie Saxon).
pub const DIVIDE_PRECISION: u32 = 18;
/// So viele Ziffern hat keine Zahl in einer Rechnung. Mit noch mehr zu rechnen dauert unverhältnismäßig lange.
const MAX_DIGITS: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Mantissa {
    Small(i128),
    Big(BigInt),
}
use Mantissa::{Big, Small};

/// Dezimalzahl `mantissa / 10^scale`, immer ohne überflüssige Nullen am Ende.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decimal {
    mantissa: Mantissa,
    scale: u32,
}

fn pow10(n: u32) -> Option<i128> {
    10i128.checked_pow(n)
}

fn big_pow10(n: u32) -> BigInt {
    BigInt::from(10u8).pow(n)
}

impl Mantissa {
    fn big(&self) -> BigInt {
        match self {
            Small(m) => BigInt::from(*m),
            Big(m) => m.clone(),
        }
    }

    fn from_big(m: BigInt) -> Mantissa {
        i128::try_from(&m).map_or(Big(m), Small)
    }
}

impl Decimal {
    pub const ZERO: Decimal = Decimal { mantissa: Small(0), scale: 0 };
    pub const ONE: Decimal = Decimal { mantissa: Small(1), scale: 0 };

    pub fn new(mantissa: i128, scale: u32) -> Decimal {
        Decimal { mantissa: Small(mantissa), scale }.normalized()
    }

    fn from_big(mantissa: BigInt, scale: u32) -> Decimal {
        Decimal { mantissa: Mantissa::from_big(mantissa), scale }.normalized()
    }

    pub fn from_int(value: i64) -> Decimal {
        Decimal { mantissa: Small(i128::from(value)), scale: 0 }
    }

    fn normalized(mut self) -> Decimal {
        match &mut self.mantissa {
            Small(m) => {
                while self.scale > 0 && *m % 10 == 0 {
                    *m /= 10;
                    self.scale -= 1;
                }
            }
            Big(m) => {
                // Alle Nullen auf einmal: Jede Teilung geht durch die ganze Zahl.
                let text = m.to_string();
                let zeros = ((text.len() - text.trim_end_matches('0').len()) as u32).min(self.scale);
                self.scale -= zeros;
                self.mantissa = Mantissa::from_big(&*m / big_pow10(zeros));
            }
        }
        self
    }

    /// Liest `xs:decimal` (`-12.50`, `.5`, `+3.`) ohne umgebende Leerzeichen; `None`, wenn der Text keine
    /// Zahl ist. Hat sie zu viele Ziffern, gibt es kein Prüfergebnis.
    pub fn parse(text: &str) -> Load<Option<Decimal>> {
        let negative = text.starts_with('-');
        let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
        if int.is_empty() && frac.is_empty() || !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()) {
            return Ok(None);
        }
        if int.len() + frac.len() > MAX_DIGITS {
            return bad(format!("Eine Zahl hat mehr als {MAX_DIGITS} Ziffern."));
        }
        let frac = frac.trim_end_matches('0');
        let scale = frac.len() as u32;
        if int.len() + frac.len() <= 38 {
            let mut m = 0i128;
            for b in int.bytes().chain(frac.bytes()) {
                m = m * 10 + i128::from(b - b'0');
            }
            return Ok(Some(Decimal { mantissa: Small(if negative { -m } else { m }), scale }));
        }
        let m = BigInt::parse_bytes([int, frac].concat().as_bytes(), 10).expect("nur Ziffern");
        Ok(Some(Decimal { mantissa: Mantissa::from_big(if negative { -m } else { m }), scale }))
    }

    /// Liest `xs:integer` ohne umgebende Leerzeichen, sonst wie [`Decimal::parse`].
    pub fn parse_integer(text: &str) -> Load<Option<Decimal>> {
        if text.contains('.') { Ok(None) } else { Decimal::parse(text) }
    }

    /// Exakter Wert einer Gleitkommazahl.
    pub fn from_f64(value: f64) -> Option<Decimal> {
        if !value.is_finite() {
            return None;
        }
        let bits = value.to_bits();
        let exponent = ((bits >> 52) & 0x7ff) as i32;
        let fraction = bits & ((1 << 52) - 1);
        let (m, e) = if exponent == 0 { (fraction, -1074) } else { (fraction | 1 << 52, exponent - 1075) };
        let mut m = BigInt::from(m);
        if value < 0.0 {
            m = -m;
        }
        Some(if e >= 0 {
            Decimal::from_big(m << e, 0)
        } else {
            // m / 2^k = m · 5^k / 10^k
            let k = e.unsigned_abs();
            Decimal::from_big(m * BigInt::from(5u8).pow(k), k)
        })
    }

    pub fn to_f64(&self) -> f64 {
        const POWERS: [f64; 23] = [
            1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18,
            1e19, 1e20, 1e21, 1e22,
        ];
        if let Small(m) = self.mantissa
            && m.unsigned_abs() < 1 << 53
            && self.scale <= 22
        {
            // Beide Zahlen sind exakt darstellbar; die eine Division rundet richtig.
            return m as f64 / POWERS[self.scale as usize];
        }
        self.to_string().parse().unwrap_or(f64::NAN)
    }

    pub fn to_i64(&self) -> Option<i64> {
        match (&self.mantissa, self.scale) {
            (Small(m), 0) => i64::try_from(*m).ok(),
            _ => None,
        }
    }

    pub fn is_zero(&self) -> bool {
        self.mantissa == Small(0)
    }

    pub fn is_negative(&self) -> bool {
        match &self.mantissa {
            Small(m) => *m < 0,
            Big(m) => m.sign() == Sign::Minus,
        }
    }

    pub fn is_integer(&self) -> bool {
        self.scale == 0
    }

    /// Nachkommastellen ohne Nullen am Ende.
    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// Alle Ziffern der Zahl ohne führende Nullen (`xs:totalDigits`).
    pub fn digits(&self) -> u32 {
        let text = self.to_string();
        let digits = text.bytes().filter(u8::is_ascii_digit).count();
        let leading = text.trim_start_matches('-').bytes().take_while(|&b| b == b'0' || b == b'.');
        (digits - leading.filter(|&b| b == b'0').count()) as u32
    }

    /// Beide Mantissen auf dieselbe Zahl Nachkommastellen bringen.
    fn aligned(&self, other: &Decimal) -> (Mantissa, Mantissa, u32) {
        let scale = self.scale.max(other.scale);
        let lift = |d: &Decimal| {
            let by = scale - d.scale;
            if by == 0 {
                return d.mantissa.clone();
            }
            if let Small(m) = d.mantissa
                && let Some(p) = pow10(by)
                && let Some(product) = m.checked_mul(p)
            {
                return Small(product);
            }
            Big(d.mantissa.big() * big_pow10(by))
        };
        (lift(self), lift(other), scale)
    }

    pub fn add(&self, other: &Decimal) -> Decimal {
        let (a, b, scale) = self.aligned(other);
        if let (Small(a), Small(b)) = (&a, &b)
            && let Some(sum) = a.checked_add(*b)
        {
            return Decimal::new(sum, scale);
        }
        Decimal::from_big(a.big() + b.big(), scale)
    }

    pub fn neg(&self) -> Decimal {
        let mantissa = match &self.mantissa {
            Small(m) => m.checked_neg().map_or_else(|| Big(-BigInt::from(*m)), Small),
            Big(m) => Mantissa::from_big(-m),
        };
        Decimal { mantissa, scale: self.scale }
    }

    pub fn sub(&self, other: &Decimal) -> Decimal {
        self.add(&other.neg())
    }

    pub fn mul(&self, other: &Decimal) -> Decimal {
        let scale = self.scale + other.scale;
        if let (Small(a), Small(b)) = (&self.mantissa, &other.mantissa)
            && let Some(product) = a.checked_mul(*b)
        {
            return Decimal::new(product, scale);
        }
        Decimal::from_big(self.mantissa.big() * other.mantissa.big(), scale)
    }

    /// Nachkommastellen; negativ, wenn die Zahl vor dem Komma auf Nullen endet (`700` → -2).
    pub fn stripped_scale(&self) -> i64 {
        let mut zeros = 0;
        if self.scale == 0 && !self.is_zero() {
            let text = self.to_string();
            zeros = text.len() - text.trim_end_matches('0').len();
        }
        i64::from(self.scale) - zeros as i64
    }

    /// Division auf so viele Nachkommastellen, die letzte „halb ab“ gerundet.
    pub fn div(&self, other: &Decimal, scale: u32) -> Option<Decimal> {
        if other.is_zero() {
            return None;
        }
        let scale = scale.max(self.scale.saturating_sub(other.scale));
        // self/other = (a · 10^(scale + sb - sa) / b) / 10^scale
        let shift = scale + other.scale - self.scale;
        if let (Small(a), Small(b)) = (&self.mantissa, &other.mantissa)
            && let Some(p) = pow10(shift)
            && let Some(numerator) = a.checked_mul(p)
            // Der kleinste Wert durch -1 passt nicht in 128 Bits.
            && let Some(q) = numerator.checked_div(*b)
        {
            let r = numerator % b;
            let up = r.unsigned_abs() > b.unsigned_abs() - r.unsigned_abs();
            let step = if (numerator < 0) != (*b < 0) { -1 } else { 1 };
            return Some(Decimal::new(if up { q + step } else { q }, scale));
        }
        let numerator = self.mantissa.big() * big_pow10(shift);
        let b = other.mantissa.big();
        let mut q = &numerator / &b;
        let r = &numerator % &b;
        if r.magnitude() * 2u8 > *b.magnitude() {
            q += if (numerator.sign() == Sign::Minus) == (b.sign() == Sign::Minus) { 1 } else { -1 };
        }
        Some(Decimal::from_big(q, scale))
    }

    /// Division auf genau so viele Nachkommastellen, die Hälfte weg von der Null gerundet
    /// (`RoundingMode.HALF_UP`).
    pub fn div_half_up(&self, other: &Decimal, digits: u32) -> Option<Decimal> {
        if other.is_zero() {
            return None;
        }
        let numerator = self.abs().mantissa.big() * big_pow10(digits + other.scale);
        let denominator = other.abs().mantissa.big() * big_pow10(self.scale);
        let rounded = Decimal::from_big((numerator * 2 + &denominator) / (denominator * 2), digits);
        Some(if self.is_negative() == other.is_negative() { rounded } else { rounded.neg() })
    }

    /// Ganzzahlige Division, zur Null hin abgeschnitten.
    pub fn idiv(&self, other: &Decimal) -> Option<Decimal> {
        if other.is_zero() {
            return None;
        }
        let (a, b, _) = self.aligned(other);
        Some(match (a, b) {
            (Small(a), Small(b)) if b != -1 => Decimal::new(a / b, 0),
            (a, b) => Decimal::from_big(a.big() / b.big(), 0),
        })
    }

    /// Rest mit dem Vorzeichen des Dividenden.
    pub fn rem(&self, other: &Decimal) -> Option<Decimal> {
        if other.is_zero() {
            return None;
        }
        let (a, b, scale) = self.aligned(other);
        Some(match (a, b) {
            (Small(a), Small(b)) if b != -1 => Decimal::new(a % b, scale),
            (a, b) => Decimal::from_big(a.big() % b.big(), scale),
        })
    }

    pub fn abs(&self) -> Decimal {
        if self.is_negative() { self.neg() } else { self.clone() }
    }

    /// Ganzer Anteil in Richtung Null.
    pub fn trunc(&self) -> Decimal {
        self.idiv(&Decimal::ONE).expect("Division durch eins")
    }

    pub fn floor(&self) -> Decimal {
        let t = self.trunc();
        if self.is_negative() && !self.is_integer() { t.sub(&Decimal::ONE) } else { t }
    }

    pub fn ceiling(&self) -> Decimal {
        self.neg().floor().neg()
    }

    /// `fn:round`: kaufmännisch, bei genau der Hälfte in Richtung +∞ (-2.5 wird -2).
    pub fn round(&self) -> Decimal {
        self.add(&Decimal::new(5, 1)).floor()
    }

    /// Runden auf `digits` Nachkommastellen, die Hälfte weg von der Null (`RoundingMode.HALF_UP`).
    pub fn round_half_up(&self, digits: u32) -> Decimal {
        if self.scale <= digits {
            return self.clone();
        }
        let lifted = self.abs().mul(&Decimal::from_big(big_pow10(digits), 0));
        let rounded = lifted.round();
        let mut result = Decimal { scale: digits, ..rounded }.normalized();
        if self.is_negative() {
            result = result.neg();
        }
        result
    }

    /// Text mit fester Zahl Nachkommastellen (für Meldungen).
    pub fn to_fixed(&self, digits: u32) -> String {
        let text = self.round_half_up(digits).to_string();
        if digits == 0 {
            return text;
        }
        let have = text.split_once('.').map_or(0, |(_, f)| f.len());
        let dot = if have == 0 { "." } else { "" };
        format!("{text}{dot}{}", "0".repeat(digits as usize - have))
    }
}

impl Default for Decimal {
    fn default() -> Decimal {
        Decimal::ZERO
    }
}

impl std::fmt::Display for Decimal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let digits = match &self.mantissa {
            Small(m) => m.unsigned_abs().to_string(),
            Big(m) => m.magnitude().to_string(),
        };
        if self.is_negative() {
            f.write_str("-")?;
        }
        let scale = self.scale as usize;
        if scale == 0 {
            return f.write_str(&digits);
        }
        // Als Breite in `format!` ginge höchstens 65.535.
        let digits = "0".repeat((scale + 1).saturating_sub(digits.len())) + &digits;
        let (int, frac) = digits.split_at(digits.len() - scale);
        write!(f, "{int}.{frac}")
    }
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.aligned(other) {
            (Small(a), Small(b), _) => a.cmp(&b),
            (a, b, _) => a.big().cmp(&b.big()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        Decimal::parse(s).unwrap().unwrap()
    }

    #[test]
    fn lesen_und_schreiben() {
        for (from, to) in [
            ("1.50", "1.5"),
            ("-0.0", "0"),
            (".5", "0.5"),
            ("3.", "3"),
            ("+7", "7"),
            ("007.010", "7.01"),
            ("-0.001", "-0.001"),
            ("123456789012345678901234567890123456789012.5", "123456789012345678901234567890123456789012.5"),
        ] {
            assert_eq!(d(from).to_string(), to);
        }
        for bad in ["", ".", "-", "+-1", "1,5", "1e3", " 1", "1.2.3", "١"] {
            assert_eq!(Decimal::parse(bad), Ok(None), "{bad:?}");
        }
        assert_eq!(Decimal::parse_integer("1.0"), Ok(None));
        assert_eq!(d("0.10"), d("0.1"));
    }

    #[test]
    fn sehr_lange_zahlen() {
        let digits = "7".repeat(MAX_DIGITS);
        assert_eq!(d(&digits).to_string(), digits);
        for long in [format!("{digits}0"), format!("-{digits}.0"), format!("0.{digits}")] {
            assert!(Decimal::parse(&long).is_err() && Decimal::parse(&(long + "x")) == Ok(None));
        }
        assert_eq!(Decimal::new(1, 70_000).to_string(), format!("0.{}1", "0".repeat(69_999)));
    }

    #[test]
    fn rechnen() {
        assert_eq!(d("0.1").add(&d("0.2")), d("0.3"));
        assert_eq!(d("1").sub(&d("1.01")), d("-0.01"));
        assert_eq!(d("19.99").mul(&d("3")), d("59.97"));
        assert_eq!(d("1").div(&d("3"), 18).unwrap().to_string(), "0.333333333333333333");
        assert_eq!(d("2").div(&d("3"), 18).unwrap().to_string(), "0.666666666666666667");
        assert_eq!(d("-2").div(&d("3"), 18).unwrap().to_string(), "-0.666666666666666667");
        assert_eq!(d("10").div(&d("4"), 18).unwrap(), d("2.5"));
        assert_eq!(d("1").div(&Decimal::ZERO, 18), None);
        assert_eq!((d("700").stripped_scale(), d("0").stripped_scale(), d("7.05").stripped_scale()), (-2, 0, 2));
        assert_eq!(d("7.5").idiv(&d("2")).unwrap(), d("3"));
        assert_eq!(d("-7").rem(&d("3")).unwrap(), d("-1"));
        assert_eq!(d("7.5").rem(&d("2")).unwrap(), d("1.5"));
    }

    /// Sollwerte aus `BigDecimal.divide(…, 18, HALF_UP)`.
    #[test]
    fn genau_teilen_und_aufrunden() {
        for (a, b, digits, want) in [
            ("1", "3", 18, "0.333333333333333333"),
            ("2", "3", 18, "0.666666666666666667"),
            ("0.0049999999999999999", "1", 18, "0.005"),
            ("0.0000000000000000005", "1", 18, "0.000000000000000001"),
            ("0.0000000000000000004999", "1", 18, "0"),
            ("-0.0000000000000000005", "1", 18, "-0.000000000000000001"),
            ("1", "-0.8", 0, "-1"),
            ("-3", "-2", 0, "2"),
            ("170141183460469231731687303715884105727", "0.5", 2, "340282366920938463463374607431768211454"),
        ] {
            assert_eq!(d(a).div_half_up(&d(b), digits), Some(d(want)), "{a} / {b}");
        }
        assert_eq!(d("1").div_half_up(&Decimal::ZERO, 18), None);
    }

    #[test]
    fn grosse_zahlen() {
        let a = d("99999999999999999999999999999999999999");
        let square = a.mul(&a);
        assert_eq!(square.to_string(), "9999999999999999999999999999999999999800000000000000000000000000000000000001");
        assert_eq!(square.div(&a, DIVIDE_PRECISION).unwrap(), a);
        assert_eq!(
            square.rem(&d("97")).unwrap(),
            a.rem(&d("97")).unwrap().mul(&a.rem(&d("97")).unwrap()).rem(&d("97")).unwrap()
        );
        assert_eq!(square.sub(&square), Decimal::ZERO);
        assert!(square > a && a.neg() > square.neg());
        let smallest = Decimal::new(i128::MIN, DIVIDE_PRECISION);
        assert_eq!(smallest.div(&d("-1"), DIVIDE_PRECISION), Some(smallest.neg()));
    }

    #[test]
    fn runden() {
        for (value, rounded) in [("2.5", "3"), ("-2.5", "-2"), ("2.4", "2"), ("-2.6", "-3"), ("-0.5", "0")] {
            assert_eq!(d(value).round(), d(rounded), "{value}");
        }
        assert_eq!(d("-1.2").floor(), d("-2"));
        assert_eq!(d("-1.2").ceiling(), d("-1"));
        assert_eq!(d("1.2").ceiling(), d("2"));
        assert_eq!(d("1.005").round_half_up(2), d("1.01"));
        assert_eq!(d("-1.005").round_half_up(2), d("-1.01"));
        assert_eq!(d("1.5").to_fixed(2), "1.50");
        assert_eq!(d("2").to_fixed(2), "2.00");
    }

    #[test]
    fn gleitkomma() {
        assert_eq!(Decimal::from_f64(0.5).unwrap(), d("0.5"));
        assert_eq!(Decimal::from_f64(-1024.0).unwrap(), d("-1024"));
        assert_eq!(
            Decimal::from_f64(0.1).unwrap().to_string(),
            "0.1000000000000000055511151231257827021181583404541015625"
        );
        assert_eq!(Decimal::from_f64(f64::NAN), None);
        assert_eq!(d("0.1").to_f64(), 0.1);
        assert_eq!(d("12345678901234567890.123456789").to_f64(), 12345678901234567890.123456789);
        assert_eq!(d("0.00123").digits(), 3);
        assert_eq!(d("120.5").digits(), 4);
    }
}
