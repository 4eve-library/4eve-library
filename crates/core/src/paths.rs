//! Portable relative path rules for bundle contents.
//!
//! Incoming names are data, never filesystem commands. A valid path is
//! relative, `/`-separated, NFC-normalized, free of traversal, control
//! characters, Windows-reserved names and characters, and unique after
//! Unicode case folding.

use crate::error::{Code, Error, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use unicode_normalization::{UnicodeNormalization, is_nfc};

pub const MAX_PATH_BYTES: usize = 512;
pub const MAX_COMPONENT_BYTES: usize = 200;

const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7",
    "lpt8", "lpt9",
];

/// A validated portable relative path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelPath(String);

impl RelPath {
    pub fn parse(text: &str) -> Result<Self> {
        let err = |code: Code, why: &str| Err(Error::new(code, format!("{why}: {text:.120}")).with_subject(text.to_owned()));
        if text.is_empty() {
            return err(Code::PathInvalid, "empty path");
        }
        if text.len() > MAX_PATH_BYTES {
            return err(Code::PathInvalid, "path too long");
        }
        if text.starts_with('/') || text.contains('\\') || text.contains(':') {
            return err(Code::PathTraversal, "absolute, drive-qualified or backslash path");
        }
        for component in text.split('/') {
            if component == ".." {
                return err(Code::PathTraversal, "parent-directory component");
            }
            if component.is_empty() || component == "." {
                return err(Code::PathInvalid, "empty or current-directory component");
            }
            if component.len() > MAX_COMPONENT_BYTES {
                return err(Code::PathInvalid, "component too long");
            }
            if component.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*')) {
                return err(Code::PathInvalid, "forbidden character");
            }
            if component.ends_with('.') || component.ends_with(' ') || component.starts_with(' ') {
                return err(Code::PathInvalid, "leading/trailing space or trailing dot");
            }
            let stem = component.split('.').next().unwrap_or("").to_ascii_lowercase();
            if RESERVED.contains(&stem.as_str()) {
                return err(Code::PathInvalid, "reserved device name");
            }
        }
        if !is_nfc(text) {
            return err(Code::PathNoncanonical, "path is not NFC-normalized");
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Key used to detect collisions on case-insensitive or normalizing filesystems.
    pub fn collision_key(&self) -> String {
        caseless::default_case_fold_str(&self.0.nfc().collect::<String>()).nfc().collect()
    }

    /// Join under a root. Safe because the path was validated.
    pub fn under(&self, root: &Path) -> PathBuf {
        self.0.split('/').fold(root.to_path_buf(), |acc, c| acc.join(c))
    }
}

impl std::fmt::Display for RelPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Return pairs of distinct paths that collide after normalization and case folding.
pub fn find_collisions<'a>(paths: impl IntoIterator<Item = &'a RelPath>) -> Vec<(RelPath, RelPath)> {
    let mut seen: BTreeMap<String, &RelPath> = BTreeMap::new();
    let mut out = Vec::new();
    for path in paths {
        let key = path.collision_key();
        // Also detect a file colliding with a directory prefix of another path.
        if let Some(first) = seen.get(&key) {
            out.push(((*first).clone(), path.clone()));
        } else {
            seen.insert(key, path);
        }
    }
    let keys: Vec<(String, &RelPath)> = seen.into_iter().collect();
    for (i, (key, path)) in keys.iter().enumerate() {
        let prefix = format!("{key}/");
        for (other_key, other) in keys.iter().skip(i + 1) {
            if other_key.starts_with(&prefix) {
                out.push(((*path).clone(), (*other).clone()));
            } else if !other_key.starts_with(key.as_str()) {
                break;
            }
        }
    }
    out
}

/// Sanitize free text (a title) into a safe single path component for human-readable exports.
pub fn sanitize_component(text: &str, fallback: &str) -> String {
    let mut out = String::new();
    for c in text.nfc() {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else if (c.is_whitespace() || matches!(c, '.' | ',' | '\'')) && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 80 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() || RelPath::parse(&trimmed).is_err() { fallback.to_owned() } else { trimmed }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(text: &str) -> Code {
        RelPath::parse(text).expect_err(text).code
    }

    #[test]
    fn accepts_normal_paths() {
        for ok in ["README.txt", "recovery/RECOVERY.txt", "objects/sha256/ab/abcd", "licenses/înțeles.txt"] {
            RelPath::parse(ok).expect(ok);
        }
    }

    #[test]
    fn rejects_traversal_and_unsafe_names() {
        assert_eq!(code("../x"), Code::PathTraversal);
        assert_eq!(code("a/../../x"), Code::PathTraversal);
        assert_eq!(code("/etc/passwd"), Code::PathTraversal);
        assert_eq!(code("C:/x"), Code::PathTraversal);
        assert_eq!(code("a\\b"), Code::PathTraversal);
        assert_eq!(code("a//b"), Code::PathInvalid);
        assert_eq!(code("./a"), Code::PathInvalid);
        assert_eq!(code("CON.txt"), Code::PathInvalid);
        assert_eq!(code("a/b."), Code::PathInvalid);
        assert_eq!(code("a\u{7}b"), Code::PathInvalid);
        assert_eq!(code("a\u{0306}"), Code::PathNoncanonical);
    }

    #[test]
    fn detects_case_and_normalization_collisions() {
        let a = RelPath::parse("licenses/A.txt").expect("a");
        let b = RelPath::parse("licenses/a.txt").expect("b");
        let c = RelPath::parse("licenses/b.txt").expect("c");
        let collisions = find_collisions([&a, &b, &c]);
        assert_eq!(collisions.len(), 1);
        let d = RelPath::parse("x").expect("d");
        let e = RelPath::parse("X/y").expect("e");
        assert_eq!(find_collisions([&d, &e]).len(), 1);
    }

    #[test]
    fn sanitizes_titles() {
        assert_eq!(sanitize_component("Târgu Jiu: a walk", "item"), "Târgu-Jiu-a-walk");
        assert_eq!(sanitize_component("../../", "item"), "item");
        assert_eq!(sanitize_component("CON", "item"), "item");
    }
}
