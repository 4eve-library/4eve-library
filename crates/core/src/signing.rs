//! Detached Ed25519 signatures over exact manifest bytes.
//!
//! Signed message = UTF-8 `4eve/release-signature/v1` + LF + exact release.json bytes.
//! The context prefix provides domain separation; no custom cryptography is used.

use crate::clock::Timestamp;
use crate::digest::Sha256Digest;
use crate::error::{Code, Error, Result};
use crate::model::{SIGNATURE_CONTEXT, SignatureDoc, schema};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

pub struct KeyPair {
    signing: SigningKey,
}

impl KeyPair {
    /// Generate a new key from the operating system's secure random source.
    pub fn generate() -> Result<Self> {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|e| Error::new(Code::Internal, format!("secure random source failed: {e}")))?;
        Ok(Self::from_seed(seed))
    }

    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self { signing: SigningKey::from_bytes(&seed) }
    }

    /// Deterministic key for public test vectors only. Never use for real collections.
    pub fn test_only(label: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"4eve/test-vector-key/v1\0");
        hasher.update(label.as_bytes());
        let digest = hasher.finalize();
        let mut seed = [0u8; 32];
        seed.copy_from_slice(&digest);
        Self::from_seed(seed)
    }

    pub fn from_secret_hex(text: &str) -> Result<Self> {
        let bytes = hex::decode(text.trim()).map_err(|_| Error::new(Code::SchemaInvalid, "secret key is not hex"))?;
        let seed: [u8; 32] = bytes.try_into().map_err(|_| Error::new(Code::SchemaInvalid, "secret key must be 32 bytes"))?;
        Ok(Self::from_seed(seed))
    }

    pub fn secret_hex(&self) -> String {
        hex::encode(self.signing.to_bytes())
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    pub fn public_hex(&self) -> String {
        hex::encode(self.public_bytes())
    }

    pub fn key_id(&self) -> String {
        key_id_for(&self.public_bytes())
    }

    pub fn sign_manifest(&self, signed_path: &str, manifest: &[u8], created: Timestamp) -> SignatureDoc {
        self.sign_with_context(SIGNATURE_CONTEXT, signed_path, manifest, created)
    }

    /// Sign `context || LF || bytes`. Contexts separate release manifests from delegations, so a
    /// signature over one can never be replayed as the other.
    pub fn sign_with_context(&self, context: &str, signed_path: &str, bytes: &[u8], created: Timestamp) -> SignatureDoc {
        let signature: Signature = self.signing.sign(&signed_message_with(context, bytes));
        SignatureDoc {
            schema: schema::SIGNATURE.to_owned(),
            algorithm: "ed25519".to_owned(),
            context: context.to_owned(),
            key_id: self.key_id(),
            public_key: self.public_hex(),
            signed_path: signed_path.to_owned(),
            signed_sha256: Sha256Digest::of_bytes(bytes),
            signature: hex::encode(signature.to_bytes()),
            created,
            extensions: Default::default(),
        }
    }
}

/// `ed25519:` followed by the first 32 hex characters of SHA-256(public key bytes).
pub fn key_id_for(public: &[u8; 32]) -> String {
    let digest = Sha256Digest::of_bytes(public);
    format!("ed25519:{}", &digest.hex()[..32])
}

pub fn signed_message(manifest: &[u8]) -> Vec<u8> {
    signed_message_with(SIGNATURE_CONTEXT, manifest)
}

pub fn signed_message_with(context: &str, bytes: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(context.len() + 1 + bytes.len());
    message.extend_from_slice(context.as_bytes());
    message.push(b'\n');
    message.extend_from_slice(bytes);
    message
}

pub fn parse_public_key(text: &str) -> Result<[u8; 32]> {
    let bytes = hex::decode(text).map_err(|_| Error::new(Code::TrustInvalid, "public key is not hex"))?;
    let key: [u8; 32] = bytes.try_into().map_err(|_| Error::new(Code::TrustInvalid, "public key must be 32 bytes"))?;
    VerifyingKey::from_bytes(&key).map_err(|_| Error::new(Code::TrustInvalid, "public key is not a valid Ed25519 point"))?;
    Ok(key)
}

/// Verify a hex signature over the manifest using strict Ed25519 verification.
pub fn verify_manifest(public: &[u8; 32], signature_hex: &str, manifest: &[u8]) -> Result<()> {
    verify_with_context(public, signature_hex, SIGNATURE_CONTEXT, manifest)
}

/// Verify a hex signature over `context || LF || bytes` (strict Ed25519).
pub fn verify_with_context(public: &[u8; 32], signature_hex: &str, context: &str, bytes: &[u8]) -> Result<()> {
    let key = VerifyingKey::from_bytes(public).map_err(|_| Error::new(Code::SignatureInvalid, "invalid public key"))?;
    let raw = hex::decode(signature_hex).map_err(|_| Error::new(Code::SignatureInvalid, "signature is not hex"))?;
    let raw: [u8; 64] = raw.try_into().map_err(|_| Error::new(Code::SignatureInvalid, "signature must be 64 bytes"))?;
    let signature = Signature::from_bytes(&raw);
    key.verify_strict(&signed_message_with(context, bytes), &signature).map_err(|_| Error::new(Code::SignatureInvalid, "signature does not verify"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_and_verify_with_context() {
        let key = KeyPair::test_only("unit");
        let t = Timestamp::parse("2026-01-01T00:00:00Z").expect("t");
        let doc = key.sign_manifest("releases/1/release.json", b"{}\n", t);
        let public = parse_public_key(&doc.public_key).expect("pk");
        verify_manifest(&public, &doc.signature, b"{}\n").expect("verifies");
        assert_eq!(verify_manifest(&public, &doc.signature, b"{ }\n").expect_err("tampered").code, Code::SignatureInvalid);
        assert!(doc.key_id.starts_with("ed25519:"));
        assert_eq!(KeyPair::test_only("unit").public_hex(), key.public_hex(), "deterministic test keys");
        let restored = KeyPair::from_secret_hex(&key.secret_hex()).expect("restore");
        assert_eq!(restored.public_hex(), key.public_hex());
    }

    #[test]
    fn contexts_separate_releases_from_delegations() {
        let key = KeyPair::test_only("unit");
        let t = Timestamp::parse("2026-01-01T00:00:00Z").expect("t");
        let doc = key.sign_with_context(crate::model::DELEGATION_CONTEXT, "delegation.json", b"{}\n", t);
        let public = parse_public_key(&doc.public_key).expect("pk");
        verify_with_context(&public, &doc.signature, crate::model::DELEGATION_CONTEXT, b"{}\n").expect("verifies in its context");
        assert_eq!(verify_manifest(&public, &doc.signature, b"{}\n").expect_err("not a release signature").code, Code::SignatureInvalid);
    }
}
