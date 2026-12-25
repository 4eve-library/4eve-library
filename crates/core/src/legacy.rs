//! Read-only importer for the legacy prototype inventory
//! `{"version":1,"items":[{"file","title","author","rights","bytes","sha256"}]}`.
//!
//! The inventory is accepted only if its bytes match a separately trusted
//! digest. Free-text rights always require review. The source is never modified.

use crate::digest::{FileCheck, Sha256Digest, check_file};
use crate::error::{Code, Error, Finding, Result};
use crate::paths::{RelPath, find_collisions};
use crate::strict_json::{self, Limits};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInventory {
    version: u32,
    items: Vec<RawItem>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawItem {
    file: String,
    title: String,
    author: String,
    rights: String,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Clone)]
pub struct LegacyItem {
    pub file: RelPath,
    pub path: PathBuf,
    pub title: String,
    pub author: String,
    /// Free text from the prototype. Never interpreted as a permission.
    pub rights_text: String,
    pub bytes: u64,
    pub sha256: Sha256Digest,
    pub check: FileCheck,
}

#[derive(Debug, Clone)]
pub struct LegacyInventory {
    pub inventory_sha256: Sha256Digest,
    pub items: Vec<LegacyItem>,
    pub findings: Vec<Finding>,
}

pub fn read_legacy(inventory: &Path, trusted: &Sha256Digest) -> Result<LegacyInventory> {
    let bytes = std::fs::read(inventory).map_err(|e| Error::io(inventory.display(), &e))?;
    let digest = Sha256Digest::of_bytes(&bytes);
    if &digest != trusted {
        return Err(Error::new(Code::LegacyDigestMismatch, format!("inventory digest {digest} does not match the trusted digest {trusted}")));
    }
    let raw: RawInventory = strict_json::parse_typed(&bytes, &Limits::DOCUMENT)?;
    if raw.version != 1 {
        return Err(Error::new(Code::SchemaUnsupportedVersion, format!("legacy inventory version {} is not supported", raw.version)));
    }
    let base = inventory.parent().unwrap_or(Path::new("."));
    let mut items = Vec::new();
    let mut findings = Vec::new();
    for raw_item in raw.items {
        let file = RelPath::parse(&raw_item.file)?;
        let sha256 = Sha256Digest::parse(&raw_item.sha256)?;
        let path = file.under(base);
        let check = check_file(&path, &sha256, raw_item.bytes);
        if check != FileCheck::Valid {
            findings.push(Finding::error(Code::ObjectDigestMismatch, file.as_str(), format!("file does not match the inventory: {check:?}")));
        }
        findings.push(Finding::info(Code::RightsReviewRequired, file.as_str(), format!("free-text rights {:?} require review", raw_item.rights)));
        items.push(LegacyItem {
            file,
            path,
            title: raw_item.title,
            author: raw_item.author,
            rights_text: raw_item.rights,
            bytes: raw_item.bytes,
            sha256,
            check,
        });
    }
    if let Some((a, b)) = find_collisions(items.iter().map(|i| &i.file)).into_iter().next() {
        return Err(Error::new(Code::PathCollision, format!("{a} collides with {b}")));
    }
    Ok(LegacyInventory { inventory_sha256: digest, items, findings })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_trusted_digest_and_rejects_traversal() {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::write(dir.path().join("sample.txt"), b"abc").expect("w");
        let sha = Sha256Digest::of_bytes(b"abc");
        let inv = format!(
            r#"{{"version":1,"items":[{{"file":"sample.txt","title":"Sample","author":"Example","rights":"Review required","bytes":3,"sha256":"{sha}"}}]}}"#
        );
        let path = dir.path().join("inventory.json");
        std::fs::write(&path, &inv).expect("w");
        let before = std::fs::read(&path).expect("r");
        let trusted = Sha256Digest::of_bytes(inv.as_bytes());
        let parsed = read_legacy(&path, &trusted).expect("ok");
        assert_eq!(parsed.items[0].check, FileCheck::Valid);
        assert!(parsed.findings.iter().any(|f| f.code == Code::RightsReviewRequired));
        assert_eq!(std::fs::read(&path).expect("r"), before, "source unchanged");
        let wrong = Sha256Digest::of_bytes(b"other");
        assert_eq!(read_legacy(&path, &wrong).expect_err("digest").code, Code::LegacyDigestMismatch);
        let evil = inv.replace("sample.txt", "../sample.txt");
        std::fs::write(&path, &evil).expect("w");
        assert_eq!(read_legacy(&path, &Sha256Digest::of_bytes(evil.as_bytes())).expect_err("traversal").code, Code::PathTraversal);
    }
}
