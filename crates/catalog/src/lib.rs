//! 4Eve Library catalog: search normalization, audience-specific indexes,
//! lexical search with explanations, citations and text extraction.

pub mod cite;
pub mod extract;
pub mod index;
pub mod normalize;
pub mod search;

use std::path::{Path, PathBuf};

/// Location of a bundle's disposable index for an audience: `local/index/<audience>.sqlite`.
pub fn index_path(bundle_root: &Path, audience: &str) -> PathBuf {
    let safe: String = audience.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    bundle_root.join("local").join("index").join(format!("{safe}.sqlite"))
}
