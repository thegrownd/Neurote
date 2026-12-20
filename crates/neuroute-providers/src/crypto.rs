use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::Path;

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use neuroute_core::types::SecretString;
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

/// Errors returned by provider credential encryption and decryption operations.
#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("failed to read master key file: {0}")]
    KeyFileRead(#[source] std::io::Error),

    #[error("invalid master key material: {0}")]
    InvalidMasterKey(String),

    #[error("unknown encryption key version '{0}'")]
    UnknownKeyVersion(String),

    #[error("invalid nonce length: expected {NONCE_LEN} bytes")]
    InvalidNonceLength,

    #[error("authenticated encryption failed")]
    EncryptFailed,

    #[error("authenticated decryption failed (tampered ciphertext, wrong AAD, or wrong key)")]
    DecryptFailed,

    #[error("decrypted credential is not valid UTF-8")]
    InvalidUtf8,
}

/// Encrypted credential payload ready for persistence in `provider_credentials`.
#[derive(Clone)]
pub struct EncryptedBlob {
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub key_version: String,
}

impl fmt::Debug for EncryptedBlob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptedBlob")
            .field("ciphertext_len", &self.ciphertext.len())
            .field("nonce_len", &self.nonce.len())
            .field("key_version", &self.key_version)
            .finish()
    }
}

#[derive(Zeroize, ZeroizeOnDrop)]
struct KeyMaterial([u8; KEY_LEN]);

/// Versioned AES-256-GCM keyring loaded from `NEUROUTE_MASTER_KEY_FILE` (NFR-SEC-002, NFR-SEC-012).
///
/// Key material is zeroized from memory on drop and never printed in `Debug`.
pub struct MasterKeyRing {
    active_version: String,
    keys: HashMap<String, KeyMaterial>,
}

impl fmt::Debug for MasterKeyRing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut versions: Vec<&str> = self.keys.keys().map(String::as_str).collect();
        versions.sort_unstable();
        f.debug_struct("MasterKeyRing")
            .field("active_version", &self.active_version)
            .field("versions", &versions)
            .finish()
    }
}

impl MasterKeyRing {
    /// Loads a master key ring from `NEUROUTE_MASTER_KEY_FILE`.
    ///
    /// Supports both:
    /// - Single-key files (32+ raw bytes, hex, or base64), tagged with `default_version`.
    /// - Multi-version keyring files (`<version>:<hex_or_base64>` per non-comment line) for key
    ///   rotation; if `default_version` is present it becomes active, otherwise the first entry is
    ///   selected as active.
    ///
    /// # Errors
    /// Returns [`CryptoError`] if the file cannot be read or contains invalid key material.
    pub fn load_from_file(path: &Path, default_version: &str) -> Result<Self, CryptoError> {
        let raw = Zeroizing::new(fs::read(path).map_err(CryptoError::KeyFileRead)?);
        Self::from_bytes(&raw, default_version)
    }

    /// Parses a master key ring from in-memory bytes (useful for deterministic unit tests).
    ///
    /// # Errors
    /// Returns [`CryptoError::InvalidMasterKey`] if key material is empty or shorter than 32 bytes.
    pub fn from_bytes(raw: &[u8], default_version: &str) -> Result<Self, CryptoError> {
        let default_ver = default_version.trim();
        if default_ver.is_empty() {
            return Err(CryptoError::InvalidMasterKey(
                "default key version must not be empty".to_owned(),
            ));
        }

        let is_text_key = raw
            .iter()
            .all(|&b| (0x20..=0x7E).contains(&b) || matches!(b, b'\n' | b'\r' | b'\t'));

        if is_text_key {
            if let Ok(text) = std::str::from_utf8(raw) {
                let lines: Vec<&str> = text
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty() && !line.starts_with('#'))
                    .collect();

                if lines.is_empty() {
                    return Err(CryptoError::InvalidMasterKey(
                        "master key file is empty".to_owned(),
                    ));
                }

                if lines.iter().all(|line| line.contains(':')) {
                    let mut keys = HashMap::new();
                    let mut first_version: Option<String> = None;

                    for line in lines {
                        let (ver_raw, key_raw) = line.split_once(':').ok_or_else(|| {
                            CryptoError::InvalidMasterKey("malformed keyring entry".to_owned())
                        })?;
                        let ver = ver_raw.trim().to_owned();
                        if ver.is_empty() || ver.len() > 50 {
                            return Err(CryptoError::InvalidMasterKey(
                                "keyring version identifier must be 1..=50 characters".to_owned(),
                            ));
                        }
                        let material = decode_text_key_material(key_raw.trim())?;
                        if first_version.is_none() {
                            first_version = Some(ver.clone());
                        }
                        keys.insert(ver, material);
                    }

                    let active_version = if keys.contains_key(default_ver) {
                        default_ver.to_owned()
                    } else {
                        first_version.ok_or_else(|| {
                            CryptoError::InvalidMasterKey("no keys loaded from keyring".to_owned())
                        })?
                    };

                    return Ok(Self {
                        active_version,
                        keys,
                    });
                }

                let material = decode_text_key_material(text.trim())?;
                let mut keys = HashMap::new();
                keys.insert(default_ver.to_owned(), material);
                return Ok(Self {
                    active_version: default_ver.to_owned(),
                    keys,
                });
            }
        }

        let material = derive_key_bytes(raw)?;
        let mut keys = HashMap::new();
        keys.insert(default_ver.to_owned(), material);
        Ok(Self {
            active_version: default_ver.to_owned(),
            keys,
        })
    }

    #[must_use]
    pub fn active_version(&self) -> &str {
        &self.active_version
    }

    /// Encrypts a provider credential using AES-256-GCM with a fresh random 96-bit nonce and AAD
    /// bound to `(provider_id, credential_name, key_version)`.
    ///
    /// # Errors
    /// Returns [`CryptoError`] if encryption fails.
    pub fn encrypt(
        &self,
        provider_id: Uuid,
        credential_name: &str,
        plaintext: &SecretString,
    ) -> Result<EncryptedBlob, CryptoError> {
        let key_version = &self.active_version;
        let key_material = self
            .keys
            .get(key_version)
            .ok_or_else(|| CryptoError::UnknownKeyVersion(key_version.clone()))?;

        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key_material.0));
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let aad = build_aad(provider_id, credential_name, key_version);

        let ciphertext = cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext.expose_secret().as_bytes(),
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| CryptoError::EncryptFailed)?;

        Ok(EncryptedBlob {
            ciphertext,
            nonce: nonce.to_vec(),
            key_version: key_version.clone(),
        })
    }

    /// Decrypts a persisted provider credential and verifies its authentication tag and AAD.
    ///
    /// # Errors
    /// Returns [`CryptoError`] if the key version is unknown, nonce length is invalid, or
    /// authentication verification fails.
    pub fn decrypt(
        &self,
        provider_id: Uuid,
        credential_name: &str,
        key_version: &str,
        ciphertext: &[u8],
        nonce_bytes: &[u8],
    ) -> Result<SecretString, CryptoError> {
        if nonce_bytes.len() != NONCE_LEN {
            return Err(CryptoError::InvalidNonceLength);
        }

        let key_material = self
            .keys
            .get(key_version)
            .ok_or_else(|| CryptoError::UnknownKeyVersion(key_version.to_owned()))?;

        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key_material.0));
        let nonce = Nonce::from_slice(nonce_bytes);
        let aad = build_aad(provider_id, credential_name, key_version);

        let plaintext_bytes = Zeroizing::new(
            cipher
                .decrypt(
                    nonce,
                    Payload {
                        msg: ciphertext,
                        aad: aad.as_bytes(),
                    },
                )
                .map_err(|_| CryptoError::DecryptFailed)?,
        );

        let plaintext =
            String::from_utf8(plaintext_bytes.to_vec()).map_err(|_| CryptoError::InvalidUtf8)?;
        Ok(SecretString::new(plaintext))
    }

    /// Re-encrypts an existing credential under the currently active master key version (`NFR-SEC-012`).
    ///
    /// # Errors
    /// Returns [`CryptoError`] if decryption under `old_key_version` or re-encryption fails.
    pub fn rotate(
        &self,
        provider_id: Uuid,
        credential_name: &str,
        old_key_version: &str,
        ciphertext: &[u8],
        nonce_bytes: &[u8],
    ) -> Result<EncryptedBlob, CryptoError> {
        let secret = self.decrypt(
            provider_id,
            credential_name,
            old_key_version,
            ciphertext,
            nonce_bytes,
        )?;
        self.encrypt(provider_id, credential_name, &secret)
    }
}

fn build_aad(provider_id: Uuid, credential_name: &str, key_version: &str) -> String {
    format!("neuroute:provider_credential:{provider_id}:{credential_name}:{key_version}")
}

fn decode_text_key_material(trimmed: &str) -> Result<KeyMaterial, CryptoError> {
    if trimmed.is_empty() {
        return Err(CryptoError::InvalidMasterKey(
            "key entry must not be empty".to_owned(),
        ));
    }

    if let Ok(decoded) = hex::decode(trimmed) {
        if decoded.len() >= KEY_LEN {
            let decoded = Zeroizing::new(decoded);
            return derive_key_bytes(&decoded);
        }
    }

    if let Ok(decoded) = STANDARD
        .decode(trimmed)
        .or_else(|_| URL_SAFE.decode(trimmed))
        .or_else(|_| URL_SAFE_NO_PAD.decode(trimmed))
    {
        if decoded.len() >= KEY_LEN {
            let decoded = Zeroizing::new(decoded);
            return derive_key_bytes(&decoded);
        }
    }

    derive_key_bytes(trimmed.as_bytes())
}

fn derive_key_bytes(raw: &[u8]) -> Result<KeyMaterial, CryptoError> {
    if raw.len() < KEY_LEN {
        return Err(CryptoError::InvalidMasterKey(format!(
            "master key material must be at least {KEY_LEN} bytes"
        )));
    }

    let mut out = [0u8; KEY_LEN];
    if raw.len() == KEY_LEN {
        out.copy_from_slice(raw);
    } else {
        let digest = Sha256::digest(raw);
        out.copy_from_slice(&digest);
    }
    Ok(KeyMaterial(out))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_roundtrip_and_unique_nonces() {
        let ring = MasterKeyRing::from_bytes("a".repeat(64).as_bytes(), "v1").unwrap();
        let provider_id = Uuid::new_v4();
        let secret = SecretString::new("sk-live-secret-api-key-12345");

        let blob1 = ring.encrypt(provider_id, "default", &secret).unwrap();
        let blob2 = ring.encrypt(provider_id, "default", &secret).unwrap();

        assert_eq!(blob1.key_version, "v1");
        assert_eq!(blob1.nonce.len(), NONCE_LEN);
        assert_ne!(blob1.nonce, blob2.nonce, "nonces must never repeat");
        assert_ne!(blob1.ciphertext, blob2.ciphertext);
        assert!(
            !blob1
                .ciphertext
                .windows(secret.expose_secret().len())
                .any(|w| w == secret.expose_secret().as_bytes()),
            "ciphertext must never contain plaintext"
        );

        let decrypted = ring
            .decrypt(
                provider_id,
                "default",
                &blob1.key_version,
                &blob1.ciphertext,
                &blob1.nonce,
            )
            .unwrap();
        assert_eq!(decrypted.expose_secret(), secret.expose_secret());
    }

    #[test]
    fn rejects_tampered_ciphertext_or_wrong_provider_aad() {
        let ring = MasterKeyRing::from_bytes(&[11u8; 32], "v1").unwrap();
        let provider_a = Uuid::new_v4();
        let provider_b = Uuid::new_v4();
        let secret = SecretString::new("sk-ant-api03-test");

        let mut blob = ring.encrypt(provider_a, "default", &secret).unwrap();

        // Wrong provider AAD must fail authentication.
        let wrong_aad = ring.decrypt(
            provider_b,
            "default",
            &blob.key_version,
            &blob.ciphertext,
            &blob.nonce,
        );
        assert!(matches!(wrong_aad, Err(CryptoError::DecryptFailed)));

        // Mutated ciphertext must fail GCM tag verification.
        blob.ciphertext[0] ^= 0xFF;
        let tampered = ring.decrypt(
            provider_a,
            "default",
            &blob.key_version,
            &blob.ciphertext,
            &blob.nonce,
        );
        assert!(matches!(tampered, Err(CryptoError::DecryptFailed)));
    }

    #[test]
    fn supports_multi_version_keyring_and_key_rotation() {
        let key_v1 = hex::encode([1u8; 32]);
        let key_v2 = hex::encode([2u8; 32]);

        let ring_v1 = MasterKeyRing::from_bytes(key_v1.as_bytes(), "v1").unwrap();
        let provider_id = Uuid::new_v4();
        let secret = SecretString::new("AIza-gemini-secret-key");

        let old_blob = ring_v1.encrypt(provider_id, "default", &secret).unwrap();
        assert_eq!(old_blob.key_version, "v1");

        // Multi-version keyring file with v2 active and v1 retained for decryption.
        let keyring_file = format!("v2:{key_v2}\nv1:{key_v1}\n");
        let ring_v2 = MasterKeyRing::from_bytes(keyring_file.as_bytes(), "v2").unwrap();
        assert_eq!(ring_v2.active_version(), "v2");

        let rotated = ring_v2
            .rotate(
                provider_id,
                "default",
                &old_blob.key_version,
                &old_blob.ciphertext,
                &old_blob.nonce,
            )
            .unwrap();
        assert_eq!(rotated.key_version, "v2");

        let decrypted = ring_v2
            .decrypt(
                provider_id,
                "default",
                &rotated.key_version,
                &rotated.ciphertext,
                &rotated.nonce,
            )
            .unwrap();
        assert_eq!(decrypted.expose_secret(), secret.expose_secret());

        let debug_str = format!("{ring_v2:?}");
        assert!(!debug_str.contains(&key_v1));
        assert!(!debug_str.contains(&key_v2));
    }
}
