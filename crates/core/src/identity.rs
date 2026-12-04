//! Requester identity.
//!
//! A request carries a *claimed* identity. Claims are never trusted: the
//! category used by the policy engine comes only from a verification step
//! performed by the owner's side (in v0.1 the owner's local trust store).

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdentityError {
    #[error("invalid requester id `{0}`: use 1-128 characters from [A-Za-z0-9._:@-]")]
    InvalidId(String),
    #[error("invalid category `{0}`: use lowercase snake_case, e.g. verified_academic")]
    InvalidCategory(String),
}

/// Identifier a requester presents (e.g. `lab.example.edu`, `acme:prod`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RequesterId(String);

impl RequesterId {
    pub fn new(s: impl Into<String>) -> Result<Self, IdentityError> {
        let s = s.into();
        let ok = !s.is_empty()
            && s.len() <= 128
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '@' | '-'));
        if ok {
            Ok(RequesterId(s))
        } else {
            Err(IdentityError::InvalidId(s))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RequesterId {
    type Error = IdentityError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        RequesterId::new(s)
    }
}
impl From<RequesterId> for String {
    fn from(r: RequesterId) -> String {
        r.0
    }
}
impl fmt::Display for RequesterId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Owner-defined requester category such as `verified_academic`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Category(String);

impl Category {
    pub fn new(s: impl Into<String>) -> Result<Self, IdentityError> {
        let s = s.into();
        let mut chars = s.chars();
        let ok = s.len() <= 64
            && chars.next().is_some_and(|c| c.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if ok {
            Ok(Category(s))
        } else {
            Err(IdentityError::InvalidCategory(s))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Category {
    type Error = IdentityError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        Category::new(s)
    }
}
impl From<Category> for String {
    fn from(c: Category) -> String {
        c.0
    }
}
impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// How an identity was verified.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationMethod {
    /// The owner explicitly listed this requester in their local trust store.
    OwnerTrustStore,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum VerificationStatus {
    Verified { method: VerificationMethod },
    Unverified,
}

/// The identity the policy engine evaluates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedIdentity {
    pub requester_id: RequesterId,
    pub verification: VerificationStatus,
    /// Category assigned by the verifier. Always `None` when unverified.
    category: Option<Category>,
    /// What the requester said about itself. Recorded for audit, never used
    /// for decisions.
    pub claimed_category: Option<String>,
}

impl ResolvedIdentity {
    pub fn unverified(requester_id: RequesterId, claimed_category: Option<String>) -> Self {
        ResolvedIdentity {
            requester_id,
            verification: VerificationStatus::Unverified,
            category: None,
            claimed_category,
        }
    }

    pub fn verified(
        requester_id: RequesterId,
        method: VerificationMethod,
        category: Category,
        claimed_category: Option<String>,
    ) -> Self {
        ResolvedIdentity {
            requester_id,
            verification: VerificationStatus::Verified { method },
            category: Some(category),
            claimed_category,
        }
    }

    pub fn is_verified(&self) -> bool {
        matches!(self.verification, VerificationStatus::Verified { .. })
    }

    /// The verified category, if any. Self-asserted categories never appear here.
    pub fn verified_category(&self) -> Option<&Category> {
        if self.is_verified() {
            self.category.as_ref()
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ids_and_categories() {
        assert!(RequesterId::new("lab.example.edu").is_ok());
        assert!(RequesterId::new("bad id").is_err());
        assert!(RequesterId::new("").is_err());
        assert!(Category::new("verified_academic").is_ok());
        assert!(Category::new("Verified").is_err());
        assert!(Category::new("1abc").is_err());
    }

    #[test]
    fn unverified_identity_has_no_category_even_if_claimed() {
        let id = ResolvedIdentity::unverified(
            RequesterId::new("x").unwrap(),
            Some("verified_academic".into()),
        );
        assert!(!id.is_verified());
        assert!(id.verified_category().is_none());
    }
}
