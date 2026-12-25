//! 4Eve Library portable core.
//!
//! Domain model, strict JSON, fixity, signatures, trust, the v1 bundle format,
//! verification, reconciliation and recovery. This crate has no network code
//! and no database: everything it needs is in the bundle and the trust reference.

pub mod archival;
pub mod bundle;
pub mod clock;
pub mod digest;
pub mod error;
pub mod fsutil;
pub mod ids;
pub mod legacy;
pub mod model;
pub mod ocr;
pub mod paths;
pub mod restore;
pub mod signing;
pub mod strict_json;
pub mod sync;
pub mod textdiff;
pub mod trust;
pub mod verify;
pub mod writer;

pub use error::{Code, Error, Finding, Result, Severity};

/// Identifier of this implementation for reports and generated files.
pub fn generator() -> String {
    format!("4eve {}", env!("CARGO_PKG_VERSION"))
}
