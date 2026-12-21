use chrono::{DateTime, Utc};
use neuroute_core::auth::{ApiKeyRecord, ApiKeyScopeConstraints, AuthenticatedApiKey};
use neuroute_core::error::CoreError;
use neuroute_core::types::SecretString;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;
use zeroize::Zeroize;

/// Prefix identifying NEUROUTE Virtual API Keys (`FR-AUTH-002`).
pub const VIRTUAL_API_KEY_PREFIX: &str = "nrk_";

/// Prefix identifying NEUROUTE session tokens (`NFR-SEC-010`).
pub const SESSION_TOKEN_PREFIX: &str = "nrs_";

/// Length of the non-sensitive `key_prefix` stored alongside `key_hash` (`VARCHAR(20)`).
const STORED_PREFIX_LEN: usize = 12;

/// Generates a cryptographically random secret token with the given prefix and returns
/// `(raw_secret, key_prefix, sha256_hex_hash)`.
///
/// # Errors
/// Returns [`CoreError::Internal`] if the OS CSPRNG fails.
pub fn generate_prefixed_secret(prefix: &str) -> Result<(SecretString, String, String), CoreError> {
    let mut entropy = [0u8; 32];
    getrandom::getrandom(&mut entropy)
        .map_err(|err| CoreError::Internal(format!("OS CSPRNG unavailable: {err}")))?;
    let hex_body = hex::encode(entropy);
    entropy.zeroize();

    let raw = format!("{prefix}{hex_body}");
    let stored_prefix = raw.chars().take(STORED_PREFIX_LEN).collect::<String>();
    let key_hash = hash_secret_token(&raw);
    Ok((SecretString::new(raw), stored_prefix, key_hash))
}

/// Generates a new Virtual API Key (`nrk_<64 hex>`), its 12-char `key_prefix`, and SHA-256 `key_hash`.
///
/// # Errors
/// Returns [`CoreError::Internal`] if the OS CSPRNG fails.
pub fn generate_virtual_api_key() -> Result<(SecretString, String, String), CoreError> {
    generate_prefixed_secret(VIRTUAL_API_KEY_PREFIX)
}

/// Generates a random hex CSRF token (128 bits of CSPRNG entropy).
///
/// # Errors
/// Returns [`CoreError::Internal`] if the OS CSPRNG fails.
pub fn generate_csrf_token() -> Result<String, CoreError> {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes)
        .map_err(|err| CoreError::Internal(format!("OS CSPRNG unavailable: {err}")))?;
    let token = hex::encode(bytes);
    bytes.zeroize();
    Ok(token)
}

/// Computes the canonical lowercase hex SHA-256 digest of a high-entropy token.
#[must_use]
pub fn hash_secret_token(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    hex::encode(hasher.finalize())
}

/// Constant-time equality comparison for strings (secrets, hashes, CSRF tokens).
#[must_use]
pub fn constant_time_eq_str(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    ab.len() == bb.len() && bool::from(ab.ct_eq(bb))
}

/// Validates and normalizes Virtual API Key scopes on creation.
///
/// Supported scopes:
/// - `*`
/// - `chat:completions`
/// - `models:read`
/// - `model:<model_identifier>` (restricts allowed models)
/// - `provider:<provider_uuid>` (restricts allowed providers)
/// - `policy:<policy_ref>` (sets default routing policy)
/// - `rpm:<positive_integer>` (sets per-key RPM rate limit)
///
/// # Errors
/// Returns [`CoreError::InvalidRequest`] if any scope entry is malformed.
pub fn validate_and_normalize_scopes(raw_scopes: &[String]) -> Result<Vec<String>, CoreError> {
    if raw_scopes.is_empty() {
        return Ok(vec![
            "chat:completions".to_owned(),
            "models:read".to_owned(),
        ]);
    }

    let mut normalized = Vec::with_capacity(raw_scopes.len());
    for raw in raw_scopes {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > 200 {
            return Err(CoreError::InvalidRequest(
                "Each API key scope must be between 1 and 200 characters.".to_owned(),
            ));
        }

        let valid = match trimmed {
            "*" | "chat:completions" | "models:read" => true,
            _ if trimmed.starts_with("model:") => !trimmed["model:".len()..].trim().is_empty(),
            _ if trimmed.starts_with("provider:") => {
                Uuid::parse_str(trimmed["provider:".len()..].trim()).is_ok()
            }
            _ if trimmed.starts_with("policy:") => !trimmed["policy:".len()..].trim().is_empty(),
            _ if trimmed.starts_with("rpm:") => trimmed["rpm:".len()..]
                .trim()
                .parse::<u32>()
                .is_ok_and(|v| v > 0),
            _ => false,
        };

        if !valid {
            return Err(CoreError::InvalidRequest(format!(
                "Invalid API key scope '{trimmed}'. Allowed scopes: '*', 'chat:completions', 'models:read', 'model:<id>', 'provider:<uuid>', 'policy:<ref>', 'rpm:<positive_int>'."
            )));
        }

        if !normalized.iter().any(|s| s == trimmed) {
            normalized.push(trimmed.to_owned());
        }
    }

    Ok(normalized)
}

/// Extracts operational constraints from a Virtual API Key's persisted scopes array.
#[must_use]
pub fn parse_scope_constraints(scopes: &[String]) -> ApiKeyScopeConstraints {
    let mut constraints = ApiKeyScopeConstraints::default();
    let mut allowed_models = Vec::new();
    let mut allowed_providers = Vec::new();

    for scope in scopes {
        let s = scope.trim();
        match s {
            "*" => {
                constraints.allow_all = true;
                constraints.can_chat_completions = true;
                constraints.can_read_models = true;
            }
            "chat:completions" => {
                constraints.can_chat_completions = true;
            }
            "models:read" => {
                constraints.can_read_models = true;
            }
            _ if s.starts_with("model:") => {
                let model = s["model:".len()..].trim();
                if !model.is_empty() {
                    allowed_models.push(model.to_owned());
                }
            }
            _ if s.starts_with("provider:") => {
                if let Ok(uuid) = Uuid::parse_str(s["provider:".len()..].trim()) {
                    allowed_providers.push(uuid);
                }
            }
            _ if s.starts_with("policy:") => {
                let policy = s["policy:".len()..].trim();
                if !policy.is_empty() && constraints.default_policy_ref.is_none() {
                    constraints.default_policy_ref = Some(policy.to_owned());
                }
            }
            _ if s.starts_with("rpm:") => {
                if let Ok(rpm) = s["rpm:".len()..].trim().parse::<u32>() {
                    if rpm > 0 {
                        constraints.rpm_limit = Some(rpm);
                    }
                }
            }
            _ => {}
        }
    }

    if !allowed_models.is_empty() {
        constraints.allowed_models = Some(allowed_models);
    }
    if !allowed_providers.is_empty() {
        constraints.allowed_providers = Some(allowed_providers);
    }

    constraints
}

/// Validates a persisted [`ApiKeyRecord`] against the presented raw key and current UTC time.
///
/// # Errors
/// Returns [`CoreError::Unauthorized`] for invalid/revoked/expired keys or [`CoreError::Forbidden`]
/// if the owning project or organization is disabled.
pub fn verify_api_key_record(
    raw_key: &str,
    record: &ApiKeyRecord,
    now: DateTime<Utc>,
) -> Result<AuthenticatedApiKey, CoreError> {
    let presented_hash = hash_secret_token(raw_key);
    if !constant_time_eq_str(&presented_hash, &record.key_hash) {
        return Err(CoreError::Unauthorized("Invalid API key.".to_owned()));
    }

    if record.revoked_at.is_some() {
        return Err(CoreError::Unauthorized(
            "API key has been revoked.".to_owned(),
        ));
    }

    if record.expires_at.is_some_and(|exp| exp <= now) {
        return Err(CoreError::Unauthorized("API key has expired.".to_owned()));
    }

    if !record.project_status.eq_ignore_ascii_case("active")
        || !record.organization_status.eq_ignore_ascii_case("active")
    {
        return Err(CoreError::Forbidden(
            "API key belongs to an inactive project or organization.".to_owned(),
        ));
    }

    let constraints = parse_scope_constraints(&record.scopes);

    Ok(AuthenticatedApiKey {
        api_key_id: record.id,
        project_id: record.project_id,
        organization_id: record.organization_id,
        key_prefix: record.key_prefix.clone(),
        name: record.name.clone(),
        scopes: record.scopes.clone(),
        constraints,
    })
}
