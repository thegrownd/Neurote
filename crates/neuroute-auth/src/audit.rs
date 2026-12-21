use serde_json::{Map, Value};

const SENSITIVE_KEY_MARKERS: &[&str] = &[
    "secret",
    "password",
    "passwd",
    "token",
    "api_key",
    "apikey",
    "authorization",
    "credential",
    "ciphertext",
    "nonce",
    "raw_key",
    "key_hash",
    "prompt",
    "messages",
    "content",
    "cookie",
    "csrf",
];

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_KEY_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

fn looks_like_secret_value(val: &str) -> bool {
    let trimmed = val.trim();
    trimmed.starts_with("nrk_")
        || trimmed.starts_with("nrs_")
        || trimmed.starts_with("sk-")
        || trimmed.starts_with("Bearer ")
        || trimmed.starts_with("bearer ")
        || trimmed.starts_with("$argon2")
}

/// Recursively strips/redacts secrets, tokens, passwords, credentials, and prompt bodies from
/// audit log metadata before persistence (`NFR-PRIV-002`, `FR-OBS-004`, `AC-029`).
#[must_use]
pub fn sanitize_audit_metadata(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut clean = Map::with_capacity(map.len());
            for (k, v) in map {
                if is_sensitive_key(&k) {
                    clean.insert(k, Value::String("[REDACTED]".to_owned()));
                } else {
                    clean.insert(k, sanitize_audit_metadata(v));
                }
            }
            Value::Object(clean)
        }
        Value::Array(items) => {
            Value::Array(items.into_iter().map(sanitize_audit_metadata).collect())
        }
        Value::String(s) if looks_like_secret_value(&s) => Value::String("[REDACTED]".to_owned()),
        other => other,
    }
}
