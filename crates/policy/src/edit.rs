//! `policy set <path> <value>`: edit a policy by dotted path, then re-validate.
//!
//! Paths address mapping keys (`pricing.gpu_hour`) and rules by name or index
//! (`rules.commercial-ai.rate`, `rules.1.rate`). The edited policy is only
//! returned if it validates, so an invalid edit never reaches disk.
//! Note: YAML comments are not preserved by a structured edit.

use crate::schema::{Policy, PolicyError, ValidatedPolicy};
use serde_yaml_ng::{Mapping, Value};

/// Keys whose values are always stored as strings (money, names, durations).
const STRING_KEYS: &[&str] = &[
    "gpu_hour",
    "minimum_charge",
    "rate",
    "name",
    "currency",
    "ttl",
    "max_lease_duration",
    "max_duration",
    "requester_category",
    "requester_id",
    "start",
    "end",
];

fn typed_value(key: &str, raw: &str) -> Value {
    if STRING_KEYS.contains(&key) {
        return Value::String(raw.to_string());
    }
    match raw {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        "null" | "~" => return Value::Null,
        _ => {}
    }
    if let Ok(i) = raw.parse::<i64>() {
        return Value::Number(i.into());
    }
    Value::String(raw.to_string())
}

pub fn set_path(
    text: &str,
    path: &str,
    raw: &str,
) -> Result<(String, ValidatedPolicy), PolicyError> {
    let mut root: Value =
        serde_yaml_ng::from_str(text).map_err(|e| PolicyError::Parse(e.to_string()))?;
    let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    let Some((last, parents)) = segments.split_last() else {
        return Err(PolicyError::Invalid(vec!["empty path".into()]));
    };
    let mut node = &mut root;
    for seg in parents {
        node = step(node, seg, path)?;
    }
    let value = typed_value(last, raw);
    match node {
        Value::Mapping(m) => {
            m.insert(Value::String((*last).to_string()), value);
        }
        Value::Sequence(seq) => {
            let idx: usize = last
                .parse()
                .map_err(|_| PolicyError::Invalid(vec![format!("`{path}`: expected an index")]))?;
            let slot = seq.get_mut(idx).ok_or_else(|| {
                PolicyError::Invalid(vec![format!("`{path}`: index out of range")])
            })?;
            *slot = value;
        }
        _ => {
            return Err(PolicyError::Invalid(vec![format!(
                "`{path}`: parent is not a mapping"
            )]));
        }
    }
    let policy: Policy =
        serde_yaml_ng::from_value(root).map_err(|e| PolicyError::Parse(e.to_string()))?;
    let validated = policy.validate()?;
    Ok((validated.policy.to_yaml(), validated))
}

fn step<'a>(node: &'a mut Value, seg: &str, path: &str) -> Result<&'a mut Value, PolicyError> {
    match node {
        Value::Mapping(m) => {
            let key = Value::String(seg.to_string());
            if !m.contains_key(&key) {
                m.insert(key.clone(), Value::Mapping(Mapping::new()));
            }
            m.get_mut(&key).ok_or_else(|| {
                PolicyError::Invalid(vec![format!("`{path}`: cannot create `{seg}`")])
            })
        }
        Value::Sequence(seq) => {
            let pos = match seg.parse::<usize>() {
                Ok(i) if i < seq.len() => Some(i),
                _ => seq
                    .iter()
                    .position(|v| v.get("name").and_then(Value::as_str) == Some(seg)),
            };
            match pos {
                Some(i) => Ok(&mut seq[i]),
                None => Err(PolicyError::Invalid(vec![format!(
                    "`{path}`: no rule named or indexed `{seg}`"
                )])),
            }
        }
        _ => Err(PolicyError::Invalid(vec![format!(
            "`{path}`: `{seg}` is not a mapping or list"
        )])),
    }
}
