//! Compute Toll authorization protocol (version 1) and lease lifecycle.

pub mod lease;
pub mod messages;

pub use lease::{LeaseState, TransitionError};
pub use messages::*;

#[cfg(test)]
mod tests {
    use super::*;
    use compute_toll_core::clock::{Timestamp, add, sub, ts};
    use compute_toll_core::{RequesterId, ResourceKind};
    use std::time::Duration;

    fn req() -> (ComputeRequest, Timestamp) {
        let now = ts("2026-12-02T12:00:00Z");
        let claim = RequesterClaim {
            id: RequesterId::new("acme").unwrap(),
            claimed_category: None,
        };
        (
            ComputeRequest::new(claim, ResourceKind::Gpu, 1, Duration::from_secs(3600), now),
            now,
        )
    }

    #[test]
    fn valid_request_passes() {
        let (r, now) = req();
        r.validate(now).unwrap();
    }

    #[test]
    fn rejects_expired_and_far_future() {
        let (mut r, now) = req();
        r.expires_at = sub(now, Duration::from_secs(1));
        assert!(matches!(r.validate(now), Err(RequestError::Expired(_))));
        r.expires_at = add(now, Duration::from_secs(7200));
        assert_eq!(r.validate(now), Err(RequestError::ExpiryTooFar));
    }

    #[test]
    fn rejects_bad_fields() {
        let (r, now) = req();
        let mut a = r.clone();
        a.version = 2;
        assert!(a.validate(now).is_err());
        let mut b = r.clone();
        b.quantity = 0;
        assert!(b.validate(now).is_err());
        let mut c = r.clone();
        c.nonce = "short".into();
        assert!(c.validate(now).is_err());
        let mut d = r;
        d.purpose = Some("x\u{7}".into());
        assert!(d.validate(now).is_err());
    }

    /// Regression (v0.1.1): claimed categories are bounded and printable.
    #[test]
    fn rejects_hostile_claimed_category() {
        let (mut r, now) = req();
        r.requester.claimed_category = Some("evil\u{1b}[2J".into());
        assert!(r.validate(now).is_err());
        r.requester.claimed_category = Some("a".repeat(65));
        assert!(r.validate(now).is_err());
        r.requester.claimed_category = Some("verified_academic".into());
        assert!(r.validate(now).is_ok());
        r.purpose = Some("ok\u{202e}gnp.exe".into());
        assert!(r.validate(now).is_err());
    }

    #[test]
    fn hash_is_stable_and_sensitive() {
        let (r, _) = req();
        assert_eq!(r.canonical_hash(), r.clone().canonical_hash());
        let mut r2 = r.clone();
        r2.quantity = 2;
        assert_ne!(r.canonical_hash(), r2.canonical_hash());
    }

    #[test]
    fn json_round_trip_rejects_unknown_fields() {
        let (r, _) = req();
        let mut v = serde_json::to_value(&r).unwrap();
        let back: ComputeRequest = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(back, r);
        v["surprise"] = serde_json::json!(1);
        assert!(serde_json::from_value::<ComputeRequest>(v).is_err());
    }
}

#[cfg(test)]
mod example_tests {
    #[test]
    fn example_request_parses() {
        let r: crate::ComputeRequest =
            serde_json::from_str(include_str!("../../../examples/request.json")).unwrap();
        assert_eq!(r.version, crate::PROTOCOL_VERSION);
        assert_eq!(r.duration.to_string(), "45m");
    }
}
