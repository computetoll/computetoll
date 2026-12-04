//! Optional payments.
//!
//! Compute Toll runs without any payment credentials. v0.1 provides:
//!
//! * [`NoPayments`] — the default; any non-zero authorisation fails with
//!   [`PaymentError::Disabled`].
//! * [`MockPayments`] — a clearly labelled simulation. No money moves.
//!
//! Real adapters (Stripe, Shopify, custom webhooks) are future work and must
//! use OS credential storage; secrets never belong in config, Git or logs.
//! A request for compute never creates an enforceable debt.

use compute_toll_core::Money;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PaymentError {
    #[error("payments are disabled (payments.adapter = none)")]
    Disabled,
    #[error("payment declined: {0}")]
    Declined(String),
    #[error("capture of {requested} exceeds authorised {authorized}")]
    OverCapture { requested: Money, authorized: Money },
    #[error("currency mismatch between authorisation and capture")]
    CurrencyMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Authorization {
    pub id: String,
    pub amount: Money,
    pub adapter: String,
    pub simulated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capture {
    pub id: String,
    pub authorization_id: String,
    pub amount: Money,
    pub simulated: bool,
}

/// A payment adapter. Every call takes an idempotency key; repeating a call
/// with the same key must not create a second charge.
pub trait PaymentAdapter: Send + Sync {
    fn name(&self) -> &'static str;
    fn is_simulated(&self) -> bool;
    fn authorize(
        &self,
        idempotency_key: &str,
        amount: Money,
    ) -> Result<Authorization, PaymentError>;
    /// Capture up to the authorised amount. Capturing zero releases the hold.
    fn capture(
        &self,
        idempotency_key: &str,
        auth: &Authorization,
        amount: Money,
    ) -> Result<Capture, PaymentError>;
    fn cancel(&self, idempotency_key: &str, auth: &Authorization) -> Result<(), PaymentError>;
}

/// No payments configured.
pub struct NoPayments;

impl PaymentAdapter for NoPayments {
    fn name(&self) -> &'static str {
        "none"
    }
    fn is_simulated(&self) -> bool {
        false
    }
    fn authorize(&self, _key: &str, _amount: Money) -> Result<Authorization, PaymentError> {
        Err(PaymentError::Disabled)
    }
    fn capture(
        &self,
        _key: &str,
        _auth: &Authorization,
        _amount: Money,
    ) -> Result<Capture, PaymentError> {
        Err(PaymentError::Disabled)
    }
    fn cancel(&self, _key: &str, _auth: &Authorization) -> Result<(), PaymentError> {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MockOutcome {
    #[default]
    Approve,
    Decline,
}

/// Simulated payments. Deterministic ids derived from idempotency keys make
/// repeated calls idempotent without stored state.
pub struct MockPayments {
    pub outcome: MockOutcome,
}

fn mock_id(prefix: &str, key: &str) -> String {
    let h = hex::encode(Sha256::digest(key.as_bytes()));
    format!("{prefix}_{}", &h[..24])
}

impl PaymentAdapter for MockPayments {
    fn name(&self) -> &'static str {
        "mock"
    }
    fn is_simulated(&self) -> bool {
        true
    }
    fn authorize(&self, key: &str, amount: Money) -> Result<Authorization, PaymentError> {
        if self.outcome == MockOutcome::Decline {
            return Err(PaymentError::Declined(
                "mock adapter configured to decline".into(),
            ));
        }
        Ok(Authorization {
            id: mock_id("mock_auth", key),
            amount,
            adapter: "mock".into(),
            simulated: true,
        })
    }
    fn capture(
        &self,
        key: &str,
        auth: &Authorization,
        amount: Money,
    ) -> Result<Capture, PaymentError> {
        if amount.currency() != auth.amount.currency() {
            return Err(PaymentError::CurrencyMismatch);
        }
        if amount
            .exceeds(auth.amount)
            .map_err(|_| PaymentError::CurrencyMismatch)?
        {
            return Err(PaymentError::OverCapture {
                requested: amount,
                authorized: auth.amount,
            });
        }
        Ok(Capture {
            id: mock_id("mock_cap", key),
            authorization_id: auth.id.clone(),
            amount,
            simulated: true,
        })
    }
    fn cancel(&self, _key: &str, _auth: &Authorization) -> Result<(), PaymentError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compute_toll_core::Currency;

    fn usd(minor: i64) -> Money {
        Money::from_minor(minor, Currency::Usd).unwrap()
    }

    #[test]
    fn no_payments_refuses() {
        assert_eq!(
            NoPayments.authorize("k", usd(500)),
            Err(PaymentError::Disabled)
        );
    }

    #[test]
    fn mock_is_idempotent_and_labelled() {
        let m = MockPayments {
            outcome: MockOutcome::Approve,
        };
        let a = m.authorize("lease-1", usd(500)).unwrap();
        let b = m.authorize("lease-1", usd(500)).unwrap();
        assert_eq!(a, b);
        assert!(a.simulated);
        let c = m.capture("lease-1:capture", &a, usd(250)).unwrap();
        assert_eq!(c.amount, usd(250));
    }

    #[test]
    fn mock_decline_and_over_capture() {
        let d = MockPayments {
            outcome: MockOutcome::Decline,
        };
        assert!(matches!(
            d.authorize("k", usd(1)),
            Err(PaymentError::Declined(_))
        ));
        let m = MockPayments {
            outcome: MockOutcome::Approve,
        };
        let a = m.authorize("k", usd(100)).unwrap();
        assert!(matches!(
            m.capture("k2", &a, usd(101)),
            Err(PaymentError::OverCapture { .. })
        ));
    }
}
