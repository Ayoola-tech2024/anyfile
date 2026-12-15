use crate::{AnyfileError, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::path::Path;

const LICENSE_PREFIX: &str = "ANYFILE-";
const LICENSE_FILE: &str = "license.key";

/// Embedded Ed25519 public key for offline license verification.
/// Replace with your production public key before cutting a release tag.
pub const DEFAULT_PUBLIC_KEY: [u8; 32] = [
    0x3b, 0x6a, 0x27, 0xbc, 0xce, 0xb6, 0xa4, 0x2d, 0x62, 0xa3, 0xa8, 0xd0, 0x2a, 0x6f, 0x0d, 0x73,
    0x65, 0x32, 0x15, 0x77, 0x1d, 0xe2, 0x43, 0xa6, 0x3a, 0xc0, 0x48, 0xa1, 0x8b, 0x59, 0xda, 0x29,
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum LicenseTier {
    Free,
    ProLifetime,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LicensePayload {
    pub licensee_id: String,
    pub tier: LicenseTier,
    pub issued_unix: u64,
}

/// Signs a license payload with a 32-byte Ed25519 private key.
pub fn sign_license_key(payload: &LicensePayload, signing_key_bytes: &[u8; 32]) -> Result<String> {
    let signing_key = SigningKey::from_bytes(signing_key_bytes);
    let payload_bytes = postcard::to_allocvec(payload)?;
    let sig: Signature = signing_key.sign(&payload_bytes);

    let encoded_payload = URL_SAFE_NO_PAD.encode(&payload_bytes);
    let encoded_sig = URL_SAFE_NO_PAD.encode(sig.to_bytes());
    Ok(format!("{LICENSE_PREFIX}{encoded_payload}.{encoded_sig}"))
}

/// Verifies an offline license key (`ANYFILE-<payload>.<sig>`) using an Ed25519 public key.
pub fn verify_license_key(key: &str, pubkey_bytes: &[u8; 32]) -> Result<LicensePayload> {
    let body = key
        .trim()
        .strip_prefix(LICENSE_PREFIX)
        .ok_or_else(|| AnyfileError::InvalidLicense("missing ANYFILE- prefix".to_string()))?;

    let (payload_b64, sig_b64) = body
        .split_once('.')
        .ok_or_else(|| AnyfileError::InvalidLicense("malformed license key".to_string()))?;

    let payload_bytes = URL_SAFE_NO_PAD
        .decode(payload_b64)
        .map_err(|_| AnyfileError::InvalidLicense("invalid payload encoding".to_string()))?;
    let sig_bytes = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|_| AnyfileError::InvalidLicense("invalid signature encoding".to_string()))?;

    let sig_array: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| AnyfileError::InvalidLicense("invalid signature length".to_string()))?;
    let signature = Signature::from_bytes(&sig_array);

    let verifying_key = VerifyingKey::from_bytes(pubkey_bytes)
        .map_err(|e| AnyfileError::InvalidLicense(format!("invalid public key: {e}")))?;

    verifying_key
        .verify(&payload_bytes, &signature)
        .map_err(|_| AnyfileError::InvalidLicense("signature verification failed".to_string()))?;

    let payload: LicensePayload = postcard::from_bytes(&payload_bytes)?;
    Ok(payload)
}

/// Validates and persists a license key under `<index_dir>/license.key`.
pub fn activate_license(
    index_dir: &Path,
    key: &str,
    pubkey_bytes: &[u8; 32],
) -> Result<LicensePayload> {
    let payload = verify_license_key(key, pubkey_bytes)?;
    std::fs::create_dir_all(index_dir)?;
    std::fs::write(index_dir.join(LICENSE_FILE), key.trim())?;
    Ok(payload)
}

/// Loads the locally stored license tier, defaulting to `LicenseTier::Free`.
pub fn load_license_tier(index_dir: &Path, pubkey_bytes: &[u8; 32]) -> LicenseTier {
    let path = index_dir.join(LICENSE_FILE);
    let Ok(key) = std::fs::read_to_string(path) else {
        return LicenseTier::Free;
    };
    match verify_license_key(&key, pubkey_bytes) {
        Ok(payload) => payload.tier,
        Err(_) => LicenseTier::Free,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn verifies_signed_lifetime_key_and_rejects_tampering() {
        let secret: [u8; 32] = [7u8; 32];
        let signing = SigningKey::from_bytes(&secret);
        let pubkey = signing.verifying_key().to_bytes();

        let payload = LicensePayload {
            licensee_id: "usr_12345".to_string(),
            tier: LicenseTier::ProLifetime,
            issued_unix: 1_765_000_000,
        };

        let key = sign_license_key(&payload, &secret).expect("sign license");
        assert!(key.starts_with("ANYFILE-"));

        let verified = verify_license_key(&key, &pubkey).expect("verify license");
        assert_eq!(verified, payload);

        // Tamper with a single character in the payload.
        let mut tampered = key.clone();
        tampered.replace_range(9..10, if &key[9..10] == "A" { "B" } else { "A" });
        assert!(verify_license_key(&tampered, &pubkey).is_err());

        // Persist and reload from disk.
        let tmp = std::env::temp_dir().join(format!("anyfile_lic_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        assert_eq!(load_license_tier(&tmp, &pubkey), LicenseTier::Free);

        activate_license(&tmp, &key, &pubkey).expect("activate");
        assert_eq!(load_license_tier(&tmp, &pubkey), LicenseTier::ProLifetime);
        let _ = fs::remove_dir_all(&tmp);
    }
}
