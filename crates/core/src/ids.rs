//! Stable scoped identifiers.
//!
//! Identifiers have the form `<prefix>_<26 lowercase base32 characters>` and are
//! scoped to a collection. Global references combine the collection identifier
//! and the local identifier. External identifiers such as ISBN or DOI are aliases,
//! never content identity.

use crate::error::{Code, Error, Result};
use sha2::{Digest, Sha256};

const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Encode bytes as unpadded lowercase RFC 4648 base32.
pub fn base32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for &b in bytes {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            out.push(char::from(ALPHABET[((buffer >> (bits - 5)) & 31) as usize]));
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(char::from(ALPHABET[((buffer << (5 - bits)) & 31) as usize]));
    }
    out
}

/// Known identifier prefixes.
pub mod prefix {
    pub const COLLECTION: &str = "col";
    pub const WORK: &str = "wrk";
    pub const EDITION: &str = "edn";
    pub const ARTIFACT: &str = "art";
    pub const RIGHTS: &str = "rgt";
    pub const WITHDRAWAL: &str = "wdr";
    pub const IMPORT: &str = "imp";
    pub const ITEM: &str = "itm";
    pub const DECISION: &str = "dec";
    pub const OPERATION: &str = "op";
    pub const CASE: &str = "cas";
    pub const PROPOSAL: &str = "prp";
    pub const DELEGATION: &str = "dlg";
    pub const SESSION: &str = "ses";
}

/// Generate a random identifier using the operating system's secure random source.
pub fn random_id(prefix: &str) -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error::new(Code::Internal, format!("secure random source failed: {e}")))?;
    Ok(format!("{prefix}_{}", base32(&bytes)))
}

/// Random bytes from the operating system's secure source (tokens and one-time codes).
pub fn random_bytes(len: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).map_err(|e| Error::new(Code::Internal, format!("secure random source failed: {e}")))?;
    Ok(bytes)
}

/// Derive a deterministic identifier from stable parts (used for idempotent imports).
pub fn derived_id(prefix: &str, parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"4eve/id/v1");
    for part in parts {
        hasher.update([0u8]);
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    format!("{prefix}_{}", base32(&digest[..16]))
}

/// Validate a scoped identifier.
pub fn validate_id(id: &str) -> Result<()> {
    let ok = match id.split_once('_') {
        Some((p, rest)) => {
            (2..=8).contains(&p.len())
                && p.bytes().all(|b| b.is_ascii_lowercase())
                && rest.len() == 26
                && rest.bytes().all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
        }
        None => false,
    };
    if ok { Ok(()) } else { Err(Error::new(Code::SchemaInvalid, format!("invalid identifier: {id:.80}"))) }
}

/// Validate a short machine slug (collection slugs, identity names): `[a-z0-9][a-z0-9-]{0,62}`.
pub fn validate_slug(slug: &str) -> Result<()> {
    let ok = !slug.is_empty()
        && slug.len() <= 63
        && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-')
        && !slug.ends_with('-');
    if ok { Ok(()) } else { Err(Error::new(Code::Usage, format!("invalid name {slug:?}: use lowercase letters, digits and hyphens"))) }
}

/// Validate a BCP 47 language tag syntactically (not against the registry).
pub fn validate_language_tag(tag: &str) -> Result<()> {
    let mut parts = tag.split('-');
    let primary = parts.next().unwrap_or("");
    let primary_ok = (2..=8).contains(&primary.len()) && primary.bytes().all(|b| b.is_ascii_alphabetic());
    let rest_ok = parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()));
    if primary_ok && rest_ok && tag.len() <= 35 { Ok(()) } else { Err(Error::new(Code::SchemaInvalid, format!("invalid BCP 47 language tag: {tag:.40}"))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_matches_rfc4648_vectors() {
        assert_eq!(base32(b""), "");
        assert_eq!(base32(b"f"), "my");
        assert_eq!(base32(b"fo"), "mzxq");
        assert_eq!(base32(b"foo"), "mzxw6");
        assert_eq!(base32(b"foobar"), "mzxw6ytboi");
    }

    #[test]
    fn ids_validate() {
        let id = random_id(prefix::WORK).expect("random");
        validate_id(&id).expect("valid");
        let d1 = derived_id(prefix::EDITION, &["col_x", "river"]);
        assert_eq!(d1, derived_id(prefix::EDITION, &["col_x", "river"]));
        assert_ne!(d1, derived_id(prefix::EDITION, &["col_xr", "iver"]));
        validate_id(&d1).expect("valid");
        assert!(validate_id("wrk_ABC").is_err());
        assert!(validate_id("../etc").is_err());
    }

    #[test]
    fn language_tags() {
        for ok in ["en", "ro", "ro-RO", "sr-Latn-RS", "zh-Hant"] {
            validate_language_tag(ok).expect(ok);
        }
        for bad in ["", "e", "en_US", "toolongprimary", "en--US"] {
            assert!(validate_language_tag(bad).is_err(), "{bad}");
        }
    }
}
