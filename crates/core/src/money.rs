//! Currency and money arithmetic.
//!
//! Money is stored as integer minor units (`i64`) and every decimal value is
//! parsed from a string with [`rust_decimal`]. Floating point is never used for
//! currency: deserialising a YAML/JSON number into an [`Amount`] is rejected so
//! that `5.1` can never silently become `5.0999999`.

use rust_decimal::{Decimal, RoundingStrategy};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// ISO 4217 currencies supported by the MVP.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Currency {
    Usd,
    Eur,
    Gbp,
    Cad,
    Aud,
    Chf,
    Jpy,
}

impl Currency {
    pub const ALL: [Currency; 7] = [
        Currency::Usd,
        Currency::Eur,
        Currency::Gbp,
        Currency::Cad,
        Currency::Aud,
        Currency::Chf,
        Currency::Jpy,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Currency::Usd => "USD",
            Currency::Eur => "EUR",
            Currency::Gbp => "GBP",
            Currency::Cad => "CAD",
            Currency::Aud => "AUD",
            Currency::Chf => "CHF",
            Currency::Jpy => "JPY",
        }
    }

    /// Number of minor-unit decimal places (ISO 4217 exponent).
    pub fn exponent(self) -> u32 {
        match self {
            Currency::Jpy => 0,
            _ => 2,
        }
    }

    fn scale_factor(self) -> Decimal {
        Decimal::from(10i64.pow(self.exponent()))
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl FromStr for Currency {
    type Err = MoneyError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim();
        Currency::ALL
            .iter()
            .copied()
            .find(|c| c.code().eq_ignore_ascii_case(t))
            .ok_or_else(|| MoneyError::UnsupportedCurrency(t.to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MoneyError {
    #[error("unsupported currency `{0}` (supported: USD, EUR, GBP, CAD, AUD, CHF, JPY)")]
    UnsupportedCurrency(String),
    #[error("invalid decimal amount `{0}`")]
    InvalidAmount(String),
    #[error("amount must not be negative: `{0}`")]
    Negative(String),
    #[error("amount {amount} has more decimal places than {currency} allows ({exponent})")]
    TooPrecise {
        amount: String,
        currency: Currency,
        exponent: u32,
    },
    #[error("amount is out of range")]
    Overflow,
    #[error("currency mismatch: {0} vs {1}")]
    CurrencyMismatch(Currency, Currency),
}

/// A non-negative decimal quantity parsed from a string (prices, rates).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Amount(Decimal);

impl Amount {
    pub const ZERO: Amount = Amount(Decimal::ZERO);

    /// Parse a non-negative decimal string such as `"5.00"`.
    pub fn parse(s: &str) -> Result<Self, MoneyError> {
        let t = s.trim();
        if t.is_empty() || t.starts_with('+') || t.contains(['e', 'E', '_']) {
            return Err(MoneyError::InvalidAmount(t.to_string()));
        }
        let d = Decimal::from_str_exact(t).map_err(|_| MoneyError::InvalidAmount(t.to_string()))?;
        if d.is_sign_negative() && !d.is_zero() {
            return Err(MoneyError::Negative(t.to_string()));
        }
        // Reject absurd precision; rates beyond 6 dp are not meaningful.
        if d.scale() > 6 {
            return Err(MoneyError::InvalidAmount(t.to_string()));
        }
        Ok(Amount(d.abs()))
    }

    pub fn decimal(self) -> Decimal {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0.is_zero()
    }
}

impl fmt::Display for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl FromStr for Amount {
    type Err = MoneyError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Amount::parse(s)
    }
}

impl Serialize for Amount {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for Amount {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Amount;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a decimal amount as a quoted string, e.g. \"5.00\" \
                     (numbers are rejected to avoid floating-point rounding)",
                )
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Amount, E> {
                Amount::parse(v).map_err(E::custom)
            }
        }
        d.deserialize_str(V)
    }
}

/// An exact amount of money in integer minor units (e.g. cents).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "MoneyRepr", try_from = "MoneyRepr")]
pub struct Money {
    minor: i64,
    currency: Currency,
}

#[derive(Clone, Serialize, Deserialize)]
struct MoneyRepr {
    currency: Currency,
    minor_units: i64,
    /// Human-readable rendering; ignored on input.
    #[serde(default, skip_deserializing)]
    amount: String,
}

impl From<Money> for MoneyRepr {
    fn from(m: Money) -> Self {
        MoneyRepr {
            currency: m.currency,
            minor_units: m.minor,
            amount: m.to_decimal().to_string(),
        }
    }
}

impl TryFrom<MoneyRepr> for Money {
    type Error = MoneyError;
    fn try_from(r: MoneyRepr) -> Result<Self, Self::Error> {
        Money::from_minor(r.minor_units, r.currency)
    }
}

impl Money {
    pub fn zero(currency: Currency) -> Self {
        Money { minor: 0, currency }
    }

    pub fn from_minor(minor: i64, currency: Currency) -> Result<Self, MoneyError> {
        if minor < 0 {
            return Err(MoneyError::Negative(minor.to_string()));
        }
        Ok(Money { minor, currency })
    }

    /// Convert an exact amount; fails if it has sub-minor-unit precision.
    pub fn from_amount(amount: Amount, currency: Currency) -> Result<Self, MoneyError> {
        let scaled = amount
            .0
            .checked_mul(currency.scale_factor())
            .ok_or(MoneyError::Overflow)?;
        if !scaled.fract().is_zero() {
            return Err(MoneyError::TooPrecise {
                amount: amount.to_string(),
                currency,
                exponent: currency.exponent(),
            });
        }
        let minor = i64::try_from(scaled.trunc()).map_err(|_| MoneyError::Overflow)?;
        Money::from_minor(minor, currency)
    }

    /// Round a decimal to minor units, half away from zero.
    pub fn from_decimal_rounded(value: Decimal, currency: Currency) -> Result<Self, MoneyError> {
        if value.is_sign_negative() && !value.is_zero() {
            return Err(MoneyError::Negative(value.to_string()));
        }
        let scaled = value
            .checked_mul(currency.scale_factor())
            .ok_or(MoneyError::Overflow)?
            .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
        let minor = i64::try_from(scaled).map_err(|_| MoneyError::Overflow)?;
        Money::from_minor(minor, currency)
    }

    pub fn minor_units(self) -> i64 {
        self.minor
    }

    pub fn currency(self) -> Currency {
        self.currency
    }

    pub fn is_zero(self) -> bool {
        self.minor == 0
    }

    pub fn to_decimal(self) -> Decimal {
        Decimal::new(self.minor, self.currency.exponent())
    }

    fn same_currency(self, other: Money) -> Result<(), MoneyError> {
        if self.currency != other.currency {
            return Err(MoneyError::CurrencyMismatch(self.currency, other.currency));
        }
        Ok(())
    }

    pub fn checked_add(self, other: Money) -> Result<Money, MoneyError> {
        self.same_currency(other)?;
        let minor = self
            .minor
            .checked_add(other.minor)
            .ok_or(MoneyError::Overflow)?;
        Money::from_minor(minor, self.currency)
    }

    pub fn max(self, other: Money) -> Result<Money, MoneyError> {
        self.same_currency(other)?;
        Ok(if other.minor > self.minor {
            other
        } else {
            self
        })
    }

    pub fn min(self, other: Money) -> Result<Money, MoneyError> {
        self.same_currency(other)?;
        Ok(if other.minor < self.minor {
            other
        } else {
            self
        })
    }

    pub fn exceeds(self, other: Money) -> Result<bool, MoneyError> {
        self.same_currency(other)?;
        Ok(self.minor > other.minor)
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.currency, self.to_decimal())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_displays_amounts() {
        assert_eq!(Amount::parse("5.00").unwrap().to_string(), "5.00");
        assert_eq!(Amount::parse(" 0.5 ").unwrap().to_string(), "0.5");
        assert!(Amount::parse("-1").is_err());
        assert!(Amount::parse("1e3").is_err());
        assert!(Amount::parse("abc").is_err());
        assert!(Amount::parse("").is_err());
        assert!(Amount::parse("0.0000001").is_err());
    }

    #[test]
    fn money_exact_conversion_rejects_sub_cent() {
        let usd = Currency::Usd;
        assert_eq!(
            Money::from_amount(Amount::parse("2.50").unwrap(), usd)
                .unwrap()
                .minor_units(),
            250
        );
        assert!(Money::from_amount(Amount::parse("2.505").unwrap(), usd).is_err());
        assert_eq!(
            Money::from_amount(Amount::parse("500").unwrap(), Currency::Jpy)
                .unwrap()
                .to_string(),
            "JPY 500"
        );
    }

    #[test]
    fn rounding_is_half_away_from_zero() {
        let m = Money::from_decimal_rounded(Decimal::new(2505, 3), Currency::Usd).unwrap();
        assert_eq!(m.minor_units(), 251);
        let m = Money::from_decimal_rounded(Decimal::new(2504, 3), Currency::Usd).unwrap();
        assert_eq!(m.minor_units(), 250);
    }

    #[test]
    fn currency_mismatch_is_an_error() {
        let a = Money::zero(Currency::Usd);
        let b = Money::zero(Currency::Eur);
        assert!(a.checked_add(b).is_err());
    }

    #[test]
    fn amounts_reject_json_numbers() {
        assert!(serde_json::from_str::<Amount>("5.0").is_err());
        assert_eq!(
            serde_json::from_str::<Amount>("\"5.00\"")
                .unwrap()
                .to_string(),
            "5.00"
        );
    }

    #[test]
    fn money_serialises_with_minor_units() {
        let m = Money::from_minor(250, Currency::Usd).unwrap();
        let j = serde_json::to_value(m).unwrap();
        assert_eq!(j["minor_units"], 250);
        assert_eq!(j["amount"], "2.50");
        let back: Money = serde_json::from_value(j).unwrap();
        assert_eq!(back, m);
        assert_eq!(m.to_string(), "USD 2.50");
    }
}
