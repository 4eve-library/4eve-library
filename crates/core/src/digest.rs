//! SHA-256 fixity over exact bytes with streaming I/O.

use crate::error::{Code, Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::io::Read;
use std::path::Path;

const BUFFER: usize = 1024 * 1024;

/// A lowercase hexadecimal SHA-256 digest of exact bytes.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Sha256Digest(String);

impl Sha256Digest {
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            Ok(Self(text.to_owned()))
        } else {
            Err(Error::new(Code::SchemaInvalid, format!("not a lowercase SHA-256 hex digest: {text:.80}")))
        }
    }

    pub fn of_bytes(bytes: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        Self(hex::encode(hasher.finalize()))
    }

    pub fn hex(&self) -> &str {
        &self.0
    }

    /// Relative object path inside a bundle: `objects/sha256/<first-two-hex>/<full-hex>`.
    pub fn object_path(&self) -> String {
        format!("objects/sha256/{}/{}", &self.0[..2], self.0)
    }
}

impl fmt::Debug for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sha256:{}", self.0)
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for Sha256Digest {
    type Error = Error;
    fn try_from(value: String) -> Result<Self> {
        Self::parse(&value)
    }
}

impl From<Sha256Digest> for String {
    fn from(value: Sha256Digest) -> Self {
        value.0
    }
}

/// Hash a reader to the end, returning the digest and byte count.
pub fn hash_reader(mut reader: impl Read) -> std::io::Result<(Sha256Digest, u64)> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; BUFFER];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        total += n as u64;
    }
    Ok((Sha256Digest(hex::encode(hasher.finalize())), total))
}

pub fn hash_file(path: &Path) -> std::io::Result<(Sha256Digest, u64)> {
    hash_reader(std::fs::File::open(path)?)
}

/// Result of checking a file against an expected digest and size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileCheck {
    Valid,
    Missing,
    SizeMismatch,
    DigestMismatch,
    Unreadable,
}

/// Check a file without trusting its name: size first (cheap), then the full digest.
pub fn check_file(path: &Path, expected: &Sha256Digest, expected_len: u64) -> FileCheck {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return FileCheck::Missing,
        Err(_) => return FileCheck::Unreadable,
    };
    if !meta.is_file() {
        return FileCheck::Unreadable;
    }
    if meta.len() != expected_len {
        return FileCheck::SizeMismatch;
    }
    match hash_file(path) {
        Ok((digest, len)) if len == expected_len && &digest == expected => FileCheck::Valid,
        Ok((_, len)) if len != expected_len => FileCheck::SizeMismatch,
        Ok(_) => FileCheck::DigestMismatch,
        Err(_) => FileCheck::Unreadable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vector() {
        assert_eq!(Sha256Digest::of_bytes(b"abc").hex(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let (d, n) = hash_reader(&b"abc"[..]).expect("hash");
        assert_eq!(n, 3);
        assert_eq!(d, Sha256Digest::of_bytes(b"abc"));
    }

    #[test]
    fn parse_rejects_uppercase_and_short() {
        assert!(Sha256Digest::parse("BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD").is_err());
        assert!(Sha256Digest::parse("abc").is_err());
    }

    #[test]
    fn object_path_layout() {
        let d = Sha256Digest::of_bytes(b"abc");
        assert_eq!(d.object_path(), format!("objects/sha256/ba/{}", d.hex()));
    }
}
