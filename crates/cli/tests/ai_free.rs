//! The mandatory AI-free release test: built without the optional intelligence feature
//! (`cargo test -p four_eve_cli --no-default-features`), the assistant commands report
//! FEATURE_UNAVAILABLE (the assistant, OCR recognition and the knowledge graph) and nothing else
//! depends on them (the rest of the suite runs too).
#![cfg(not(feature = "intelligence"))]

use assert_cmd::Command;
use serde_json::Value;

#[test]
fn assistant_commands_report_the_missing_feature() {
    for args in [
        vec!["--json", "ask", "When is the lamp cleaned?"],
        vec!["--json", "semantic", "build"],
        vec!["--json", "ocr", "prepare", "scans", "--output", "recognized"],
        vec!["--json", "graph", "export"],
    ] {
        let out = Command::cargo_bin("4eve").expect("binary").args(&args).env_remove("FOUR_EVE_ROOT").output().expect("run");
        assert_eq!(out.status.code(), Some(9), "{args:?}");
        let json: Value = serde_json::from_slice(&out.stdout).expect("json error");
        assert_eq!(json["error"]["code"], "FEATURE_UNAVAILABLE");
    }
}
