//! Pricing and metering.
//!
//! # What is billed
//!
//! The MVP bills **reserved wall-clock time**: the time a lease holds whole
//! devices, from activation until completion or revocation, capped at the
//! authorised duration. It does *not* bill observed utilisation, energy or
//! memory. Sampled utilisation is not precise execution time and is not an
//! enforceable fractional allocation.
//!
//! # Arithmetic
//!
//! `charge = rate_per_hour × quantity × billable_ms / 3_600_000`, computed in
//! exact decimals and rounded once, half away from zero, to the currency's
//! minor unit. A minimum charge, when configured, applies to completed paid
//! leases. At USD 5.00/hour, 30 minutes costs USD 2.50.

use compute_toll_core::{Amount, Currency, Money, MoneyError};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const UNIT_GPU_HOUR_RESERVED: &str = "gpu_hour_reserved";
pub const BASIS_RESERVED_WALL_CLOCK: &str = "reserved_wall_clock";

/// The price terms attached to a quote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceTerms {
    pub currency: Currency,
    /// Price per unit per hour.
    pub rate_per_hour: Amount,
    pub unit: String,
    pub quantity: u32,
    pub duration_secs: u64,
    /// Charge if the lease runs for the full duration.
    pub estimate: Money,
    /// Upper bound the requester can be charged.
    pub max_charge: Money,
    pub minimum_charge: Option<Money>,
}

impl PriceTerms {
    pub fn is_free(&self) -> bool {
        self.max_charge.is_zero()
    }

    pub fn duration(&self) -> Duration {
        Duration::from_secs(self.duration_secs)
    }
}

/// Raw time-based charge, no minimum applied.
pub fn time_charge(
    rate: Amount,
    currency: Currency,
    quantity: u32,
    billable: Duration,
) -> Result<Money, MoneyError> {
    let ms = Decimal::from(u64::try_from(billable.as_millis()).map_err(|_| MoneyError::Overflow)?);
    let raw = rate
        .decimal()
        .checked_mul(Decimal::from(quantity))
        .and_then(|v| v.checked_mul(ms))
        .and_then(|v| v.checked_div(Decimal::from(3_600_000u64)))
        .ok_or(MoneyError::Overflow)?;
    Money::from_decimal_rounded(raw, currency)
}

/// Build price terms for a quote.
pub fn quote(
    rate: Amount,
    currency: Currency,
    quantity: u32,
    duration: Duration,
    minimum_charge: Option<Money>,
) -> Result<PriceTerms, MoneyError> {
    let estimate_raw = time_charge(rate, currency, quantity, duration)?;
    let minimum_charge = if rate.is_zero() { None } else { minimum_charge };
    let estimate = match minimum_charge {
        Some(min) => estimate_raw.max(min)?,
        None => estimate_raw,
    };
    Ok(PriceTerms {
        currency,
        rate_per_hour: rate,
        unit: UNIT_GPU_HOUR_RESERVED.into(),
        quantity,
        duration_secs: duration.as_secs(),
        estimate,
        max_charge: estimate,
        minimum_charge,
    })
}

pub fn free_terms(currency: Currency, quantity: u32, duration: Duration) -> PriceTerms {
    PriceTerms {
        currency,
        rate_per_hour: Amount::ZERO,
        unit: UNIT_GPU_HOUR_RESERVED.into(),
        quantity,
        duration_secs: duration.as_secs(),
        estimate: Money::zero(currency),
        max_charge: Money::zero(currency),
        minimum_charge: None,
    }
}

/// How a lease ended, which affects whether the minimum charge applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    /// Requester finished or reserved time ran out. Minimum charge applies.
    Completed,
    /// Owner revoked the lease. Only elapsed time is billed; no minimum.
    RevokedByOwner,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bill {
    pub basis: String,
    pub authorized_secs: u64,
    pub elapsed_ms: u64,
    pub billed_ms: u64,
    pub time_charge: Money,
    pub minimum_applied: bool,
    pub amount: Money,
}

/// Compute the final charge for a lease.
pub fn bill(terms: &PriceTerms, elapsed: Duration, end: EndReason) -> Result<Bill, MoneyError> {
    let billable = elapsed.min(terms.duration());
    let tc = time_charge(
        terms.rate_per_hour,
        terms.currency,
        terms.quantity,
        billable,
    )?;
    let mut amount = tc;
    let mut minimum_applied = false;
    if let (EndReason::Completed, Some(min)) = (end, terms.minimum_charge) {
        if min.exceeds(tc)? {
            amount = min;
            minimum_applied = true;
        }
    }
    // Never exceed what the requester accepted.
    amount = amount.min(terms.max_charge)?;
    Ok(Bill {
        basis: BASIS_RESERVED_WALL_CLOCK.into(),
        authorized_secs: terms.duration_secs,
        elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
        billed_ms: u64::try_from(billable.as_millis()).unwrap_or(u64::MAX),
        time_charge: tc,
        minimum_applied,
        amount,
    })
}

/// A monotonic time source. Elapsed lease time is measured with this, never
/// by subtracting wall-clock timestamps, when a long-lived process holds the
/// lease (the v0.2 daemon).
pub trait Monotonic: Send + Sync {
    /// Time since an arbitrary fixed origin.
    fn now(&self) -> Duration;
}

pub struct StdMonotonic(Instant);

impl Default for StdMonotonic {
    fn default() -> Self {
        StdMonotonic(Instant::now())
    }
}

impl Monotonic for StdMonotonic {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

/// Deterministic monotonic source for tests and simulations.
#[derive(Default)]
pub struct ManualMonotonic(Mutex<Duration>);

impl ManualMonotonic {
    pub fn advance(&self, d: Duration) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *g += d;
    }
}

impl Monotonic for ManualMonotonic {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Measures reserved time for one lease.
pub struct Meter {
    started: Duration,
}

impl Meter {
    pub fn start(clock: &dyn Monotonic) -> Meter {
        Meter {
            started: clock.now(),
        }
    }
    pub fn elapsed(&self, clock: &dyn Monotonic) -> Duration {
        clock.now().saturating_sub(self.started)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usd(s: &str) -> Money {
        Money::from_amount(Amount::parse(s).unwrap(), Currency::Usd).unwrap()
    }
    fn rate(s: &str) -> Amount {
        Amount::parse(s).unwrap()
    }
    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn thirty_minutes_at_five_dollars_costs_two_fifty() {
        let c = time_charge(rate("5.00"), Currency::Usd, 1, 30 * MIN).unwrap();
        assert_eq!(c, usd("2.50"));
        assert_eq!(c.to_string(), "USD 2.50");
    }

    #[test]
    fn one_hour_at_five_dollars_quotes_five() {
        let t = quote(rate("5.00"), Currency::Usd, 1, 60 * MIN, Some(usd("0.50"))).unwrap();
        assert_eq!(t.estimate, usd("5.00"));
        assert_eq!(t.max_charge, usd("5.00"));
    }

    #[test]
    fn quantity_multiplies() {
        let c = time_charge(rate("5.00"), Currency::Usd, 2, 30 * MIN).unwrap();
        assert_eq!(c, usd("5.00"));
    }

    #[test]
    fn rounding_to_cents_is_half_up() {
        // 1 second at $5/h = 0.001388.. → 0.00
        assert_eq!(
            time_charge(rate("5.00"), Currency::Usd, 1, Duration::from_secs(1)).unwrap(),
            usd("0.00")
        );
        // 9 seconds at $1/h = 0.0025 → 0.00 (half rounds up only at .005)
        assert_eq!(
            time_charge(rate("1.00"), Currency::Usd, 1, Duration::from_secs(9)).unwrap(),
            usd("0.00")
        );
        // 18 seconds at $1/h = 0.005 → 0.01
        assert_eq!(
            time_charge(rate("1.00"), Currency::Usd, 1, Duration::from_secs(18)).unwrap(),
            usd("0.01")
        );
    }

    #[test]
    fn minimum_charge_applies_on_completion_not_owner_revocation() {
        let t = quote(rate("5.00"), Currency::Usd, 1, 60 * MIN, Some(usd("0.50"))).unwrap();
        let done = bill(&t, MIN, EndReason::Completed).unwrap();
        assert_eq!(done.time_charge, usd("0.08"));
        assert_eq!(done.amount, usd("0.50"));
        assert!(done.minimum_applied);
        let revoked = bill(&t, MIN, EndReason::RevokedByOwner).unwrap();
        assert_eq!(revoked.amount, usd("0.08"));
        assert!(!revoked.minimum_applied);
    }

    #[test]
    fn billing_is_capped_at_authorized_duration() {
        let t = quote(rate("5.00"), Currency::Usd, 1, 30 * MIN, None).unwrap();
        let b = bill(&t, 90 * MIN, EndReason::Completed).unwrap();
        assert_eq!(b.billed_ms, 30 * 60 * 1000);
        assert_eq!(b.amount, usd("2.50"));
    }

    #[test]
    fn free_rate_has_no_minimum() {
        let t = quote(Amount::ZERO, Currency::Usd, 1, 60 * MIN, Some(usd("0.50"))).unwrap();
        assert!(t.is_free());
        assert_eq!(
            bill(&t, 60 * MIN, EndReason::Completed).unwrap().amount,
            usd("0.00")
        );
    }

    #[test]
    fn zero_decimal_currency() {
        let c = time_charge(rate("750"), Currency::Jpy, 1, 30 * MIN).unwrap();
        assert_eq!(c.to_string(), "JPY 375");
    }

    #[test]
    fn meter_uses_monotonic_source() {
        let clock = ManualMonotonic::default();
        let m = Meter::start(&clock);
        clock.advance(30 * MIN);
        assert_eq!(m.elapsed(&clock), 30 * MIN);
    }
}
