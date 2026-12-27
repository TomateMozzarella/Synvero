use std::num::NonZeroU32;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::EngineError;

pub const ENVELOPE_HEADER: &str = "SYNVERO-BACKUP-V1";
const KDF_NAME: &str = "pbkdf2-hmac-sha256";
const DEFAULT_ITERATIONS: u32 = 200_000;
const MIN_ITERATIONS: u32 = 100_000;
const MAX_ITERATIONS: u32 = 2_000_000;
const SALT_LEN: usize = 16;

#[derive(Debug, Serialize, Deserialize)]
struct EncryptedEnvelope {
    kdf: String,
    iterations: u32,
    salt: String,
    nonce: String,
    ciphertext: String,
}

/// Returns `true` if `raw` is a password-protected Synvero backup envelope.
pub fn is_encrypted_backup(raw: &str) -> bool {
    raw.trim_start().starts_with(ENVELOPE_HEADER)
}

/// Encrypts a plaintext backup using PBKDF2-HMAC-SHA256 + AES-256-GCM.
pub fn encrypt_backup(plaintext: &str, password: &str) -> Result<String, EngineError> {
    if password.is_empty() {
        return Err(EngineError::BackupCrypto(
            "Password must not be empty for encrypted export".to_string(),
        ));
    }

    let rng = SystemRandom::new();
    let mut salt = [0u8; SALT_LEN];
    rng.fill(&mut salt)
        .map_err(|_| EngineError::BackupCrypto("Failed to generate random salt".to_string()))?;

    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| EngineError::BackupCrypto("Failed to generate random nonce".to_string()))?;

    let mut key_bytes = [0u8; 32];
    let iterations = NonZeroU32::new(DEFAULT_ITERATIONS).expect("non-zero iterations");
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iterations,
        &salt,
        password.as_bytes(),
        &mut key_bytes,
    );

    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| EngineError::BackupCrypto("Failed to initialize AES-256-GCM key".to_string()))?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);

    let mut in_out = plaintext.as_bytes().to_vec();
    key.seal_in_place_append_tag(nonce, Aad::from(ENVELOPE_HEADER.as_bytes()), &mut in_out)
        .map_err(|_| EngineError::BackupCrypto("Failed to encrypt backup".to_string()))?;

    let envelope = EncryptedEnvelope {
        kdf: KDF_NAME.to_string(),
        iterations: DEFAULT_ITERATIONS,
        salt: B64.encode(salt),
        nonce: B64.encode(nonce_bytes),
        ciphertext: B64.encode(in_out),
    };
    let json = serde_json::to_string_pretty(&envelope)
        .map_err(|e| EngineError::BackupCrypto(format!("Failed to serialize backup: {e}")))?;

    Ok(format!("{ENVELOPE_HEADER}\n{json}\n"))
}

/// Decrypts a password-protected Synvero backup envelope.
pub fn decrypt_backup(raw: &str, password: &str) -> Result<String, EngineError> {
    if password.is_empty() {
        return Err(EngineError::BackupCrypto(
            "PASSWORD_REQUIRED: This backup is password-protected.".to_string(),
        ));
    }

    let trimmed = raw.trim_start();
    let rest = trimmed.strip_prefix(ENVELOPE_HEADER).ok_or_else(|| {
        EngineError::BackupCrypto("Unsupported backup envelope header".to_string())
    })?;

    let envelope: EncryptedEnvelope = serde_json::from_str(rest.trim())
        .map_err(|_| EngineError::BackupCrypto("Corrupted encrypted backup file".to_string()))?;

    if envelope.kdf != KDF_NAME {
        return Err(EngineError::BackupCrypto(format!(
            "Unsupported key derivation algorithm: {}",
            envelope.kdf
        )));
    }
    if !(MIN_ITERATIONS..=MAX_ITERATIONS).contains(&envelope.iterations) {
        return Err(EngineError::BackupCrypto(
            "Invalid KDF iteration count in backup file".to_string(),
        ));
    }

    let salt = B64
        .decode(envelope.salt.as_bytes())
        .map_err(|_| EngineError::BackupCrypto("Invalid salt in backup file".to_string()))?;
    let nonce_vec = B64
        .decode(envelope.nonce.as_bytes())
        .map_err(|_| EngineError::BackupCrypto("Invalid nonce in backup file".to_string()))?;
    let nonce_arr: [u8; NONCE_LEN] = nonce_vec
        .try_into()
        .map_err(|_| EngineError::BackupCrypto("Invalid nonce length in backup file".to_string()))?;
    let mut ciphertext = B64
        .decode(envelope.ciphertext.as_bytes())
        .map_err(|_| EngineError::BackupCrypto("Invalid ciphertext in backup file".to_string()))?;

    let mut key_bytes = [0u8; 32];
    let iterations = NonZeroU32::new(envelope.iterations).expect("validated non-zero iterations");
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iterations,
        &salt,
        password.as_bytes(),
        &mut key_bytes,
    );

    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| EngineError::BackupCrypto("Failed to initialize AES-256-GCM key".to_string()))?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_arr);

    let plaintext = key
        .open_in_place(nonce, Aad::from(ENVELOPE_HEADER.as_bytes()), &mut ciphertext)
        .map_err(|_| {
            EngineError::BackupCrypto(
                "Incorrect backup password or corrupted backup file.".to_string(),
            )
        })?;

    String::from_utf8(plaintext.to_vec())
        .map_err(|_| EngineError::BackupCrypto("Decrypted backup is not valid UTF-8".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypts_and_decrypts_roundtrip() {
        let sample = "schema_version = 1\n[preferences]\nlanguage = \"de\"\n";
        let encrypted = encrypt_backup(sample, "super-secret-pass").unwrap();
        assert!(is_encrypted_backup(&encrypted));
        assert!(!encrypted.contains("schema_version"));

        let decrypted = decrypt_backup(&encrypted, "super-secret-pass").unwrap();
        assert_eq!(decrypted, sample);
    }

    #[test]
    fn rejects_wrong_password_and_empty_password() {
        let encrypted = encrypt_backup("hello = \"world\"", "right-pw").unwrap();
        assert!(decrypt_backup(&encrypted, "wrong-pw").is_err());
        let err = decrypt_backup(&encrypted, "").unwrap_err().to_string();
        assert!(err.contains("PASSWORD_REQUIRED"));
    }

    #[test]
    fn detects_plain_toml_as_unencrypted() {
        assert!(!is_encrypted_backup("schema_version = 1\n"));
    }
}
