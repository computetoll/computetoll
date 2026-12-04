//! The owner's local trust store (`identities.yaml`).
//!
//! In v0.1 the only way a requester becomes *verified* is for the owner to
//! list it here with a category. Requests that merely claim a category are
//! treated as unverified. Signed credentials are future work.

use compute_toll_core::{Category, RequesterId, ResolvedIdentity, VerificationMethod};
use compute_toll_protocol::RequesterClaim;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustStore {
    pub version: u32,
    #[serde(default)]
    pub identities: Vec<TrustedIdentity>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedIdentity {
    pub id: RequesterId,
    pub category: Category,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Default for TrustStore {
    fn default() -> Self {
        TrustStore {
            version: 1,
            identities: Vec::new(),
        }
    }
}

pub const TEMPLATE: &str = "\
# Requesters you trust, and the category your policy rules match on.
# Only identities listed here are treated as verified. Example:
#
# identities:
#   - id: lab.example.edu
#     category: verified_academic
#     note: University research group
version: 1
identities: []
";

impl TrustStore {
    pub fn resolve(&self, claim: &RequesterClaim) -> ResolvedIdentity {
        match self.identities.iter().find(|t| t.id == claim.id) {
            Some(t) => ResolvedIdentity::verified(
                claim.id.clone(),
                VerificationMethod::OwnerTrustStore,
                t.category.clone(),
                claim.claimed_category.clone(),
            ),
            None => ResolvedIdentity::unverified(claim.id.clone(), claim.claimed_category.clone()),
        }
    }

    pub fn to_yaml(&self) -> String {
        let body = serde_yaml_ng::to_string(self).unwrap_or_default();
        format!("# Requesters you trust. Managed by `compute-toll identities`.\n{body}")
    }
}
