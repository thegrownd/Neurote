use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use neuroute_core::error::CoreError;
use zeroize::Zeroize;

const MIN_PASSWORD_LENGTH: usize = 8;
const MAX_PASSWORD_LENGTH: usize = 256;

/// Hashes a user password using Argon2id with a 128-bit CSPRNG salt (`NFR-SEC-010`).
///
/// # Errors
/// Returns [`CoreError::InvalidRequest`] if the password fails length rules, or
/// [`CoreError::Internal`] if hashing fails.
pub fn hash_password(plain: &str) -> Result<String, CoreError> {
    if plain.len() < MIN_PASSWORD_LENGTH {
        return Err(CoreError::InvalidRequest(format!(
            "Password must be at least {MIN_PASSWORD_LENGTH} characters long."
        )));
    }
    if plain.len() > MAX_PASSWORD_LENGTH {
        return Err(CoreError::InvalidRequest(format!(
            "Password must not exceed {MAX_PASSWORD_LENGTH} characters."
        )));
    }

    let mut salt_bytes = [0u8; 16];
    getrandom::getrandom(&mut salt_bytes)
        .map_err(|err| CoreError::Internal(format!("OS CSPRNG unavailable: {err}")))?;
    let salt = SaltString::encode_b64(&salt_bytes)
        .map_err(|err| CoreError::Internal(format!("failed to encode password salt: {err}")))?;
    salt_bytes.zeroize();

    Argon2::default()
        .hash_password(plain.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|err| CoreError::Internal(format!("password hashing failed: {err}")))
}

/// Verifies a plaintext password against a stored Argon2id PHC hash string.
#[must_use]
pub fn verify_password(plain: &str, stored_phc_hash: &str) -> bool {
    let Ok(parsed_hash) = PasswordHash::new(stored_phc_hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(plain.as_bytes(), &parsed_hash)
        .is_ok()
}
