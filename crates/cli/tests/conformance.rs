//! Public test vectors: determinism (drift) and agreement between the Rust
//! verifier and the independent Python verifier.

use assert_cmd::Command;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn files(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read dir") {
            let entry = entry.expect("entry");
            if entry.file_type().expect("type").is_dir() {
                stack.push(entry.path());
            } else {
                let rel = entry.path().strip_prefix(root).expect("prefix").to_string_lossy().replace('\\', "/");
                out.push((rel, std::fs::read(entry.path()).expect("read")));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn vectors_are_deterministic_and_match_the_committed_copy() {
    let tmp = tempfile::tempdir().expect("tmp");
    let fresh = tmp.path().join("v1");
    Command::cargo_bin("4eve").expect("bin").args(["spec", "vectors", "--output"]).arg(&fresh).assert().success();
    let committed = files(&repo().join("spec").join("test-vectors").join("v1"));
    let generated = files(&fresh);
    assert_eq!(committed.len(), generated.len(), "number of files differs; regenerate spec/test-vectors/v1");
    for ((a_name, a), (b_name, b)) in committed.iter().zip(generated.iter()) {
        assert_eq!(a_name, b_name);
        assert!(a == b, "{a_name} drifted; regenerate with `4eve spec vectors --output <dir>` and review the change");
    }
}

#[test]
fn error_code_registry_matches_the_committed_copy() {
    let output = Command::cargo_bin("4eve").expect("bin").args(["spec", "error-codes"]).output().expect("run");
    let committed = std::fs::read(repo().join("spec").join("v1").join("error-codes.json")).expect("committed registry");
    assert!(output.stdout == committed, "spec/v1/error-codes.json drifted; regenerate with `4eve spec error-codes --output spec/v1/error-codes.json`");
}

fn python() -> Option<String> {
    ["python", "python3"]
        .into_iter()
        .find(|p| std::process::Command::new(p).args(["-c", "import cryptography"]).output().is_ok_and(|o| o.status.success()))
        .map(str::to_owned)
}

#[test]
fn rust_and_python_verifiers_agree_on_every_vector() {
    let vectors = repo().join("spec").join("test-vectors").join("v1");
    let py = python();
    if py.is_none() {
        eprintln!("WARNING: python with the 'cryptography' package was not found; only the Rust side of the comparison ran");
    }
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&vectors).expect("vectors").filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect();
    cases.sort();
    assert!(cases.len() >= 28, "expected at least 28 vectors");
    for case in cases {
        let expected: Value = serde_json::from_slice(&std::fs::read(case.join("expected.json")).expect("expected")).expect("json");
        let output = Command::cargo_bin("4eve")
            .expect("bin")
            .args(["--json", "verify"])
            .arg(case.join("bundle"))
            .arg("--trust")
            .arg(case.join("trust.json"))
            .output()
            .expect("run");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{}: no JSON report", case.display()));
        let codes: Vec<&str> =
            report["findings"].as_array().expect("findings").iter().filter(|f| f["severity"] == "error").filter_map(|f| f["code"].as_str()).collect();
        assert_eq!(report["outcome"], expected["outcome"], "{}: Rust outcome", case.display());
        let code = expected["code"].as_str().unwrap_or("");
        assert!(code.is_empty() || codes.contains(&code), "{}: Rust codes {codes:?} lack {code}", case.display());
        if let Some(py) = &py {
            let p = std::process::Command::new(py)
                .arg(repo().join("tools").join("recovery").join("four_eve_recovery.py"))
                .args(["verify", "--json"])
                .arg(case.join("bundle"))
                .arg("--trust")
                .arg(case.join("trust.json"))
                .output()
                .expect("python");
            let py_report: Value = serde_json::from_slice(&p.stdout).unwrap_or_else(|_| panic!("{}: python produced no JSON", case.display()));
            assert_eq!(py_report["outcome"], report["outcome"], "{}: implementations disagree on outcome", case.display());
            assert_eq!(p.status.code(), output.status.code(), "{}: implementations disagree on exit code", case.display());
        }
    }
}

/// Both restorers, given each vector's bundle as the only source (salvage allowed), end the same
/// way and, when they publish, publish the same bytes (apart from `format.json`'s generator).
#[test]
fn rust_and_python_restorers_agree_on_every_vector() {
    let Some(py) = python() else {
        eprintln!("WARNING: python with the 'cryptography' package was not found; restore agreement not checked");
        return;
    };
    let vectors = repo().join("spec").join("test-vectors").join("v1");
    let tmp = tempfile::tempdir().expect("tmp");
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&vectors).expect("vectors").filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect();
    cases.sort();
    let mut published = 0;
    for (i, case) in cases.iter().enumerate() {
        let (rust_out, py_out) = (tmp.path().join(format!("r{i}")), tmp.path().join(format!("p{i}")));
        let rust = Command::cargo_bin("4eve")
            .expect("bin")
            .arg("restore")
            .arg("--source")
            .arg(case.join("bundle"))
            .arg("--trust")
            .arg(case.join("trust.json"))
            .arg("--output")
            .arg(&rust_out)
            .arg("--salvage")
            .output()
            .expect("run");
        let python = std::process::Command::new(&py)
            .arg(repo().join("tools").join("recovery").join("four_eve_recovery.py"))
            .arg("restore")
            .arg("--source")
            .arg(case.join("bundle"))
            .arg("--trust")
            .arg(case.join("trust.json"))
            .arg("--output")
            .arg(&py_out)
            .arg("--salvage")
            .output()
            .expect("python");
        assert_eq!(rust.status.code(), python.status.code(), "{}: restorers disagree on the exit code", case.display());
        assert_eq!(rust_out.exists(), py_out.exists(), "{}: only one restorer published", case.display());
        if rust_out.exists() {
            published += 1;
            let keep = |files: Vec<(String, Vec<u8>)>| -> Vec<(String, Vec<u8>)> {
                files.into_iter().filter(|(name, _)| name != "format.json" && !name.starts_with("local/")).collect()
            };
            assert!(keep(files(&rust_out)) == keep(files(&py_out)), "{}: the restored bytes differ", case.display());
        }
    }
    assert!(published >= 10, "most vectors restore: {published}");
}
