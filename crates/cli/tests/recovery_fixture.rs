//! The mandatory small recovery fixture (river.txt, lamp.txt, shelf.txt), run
//! through the documented CLI commands with no network access.

use assert_cmd::Command;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn cli(args: &[&str]) -> Command {
    let mut c = Command::cargo_bin("4eve").expect("binary");
    c.args(args);
    c.env_remove("FOUR_EVE_ROOT");
    c.env_remove("FOUR_EVE_SIMULATED_TIME");
    c
}

fn run(args: &[&str]) -> (i32, Value, String) {
    let out = cli(args).output().expect("run");
    let json = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (out.status.code().unwrap_or(-1), json, String::from_utf8_lossy(&out.stderr).into_owned())
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).expect("mkdir");
    for entry in std::fs::read_dir(src).expect("read") {
        let entry = entry.expect("entry");
        let to = dst.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), &to).expect("copy");
        }
    }
}

fn object_path(bundle: &Path, name: &str) -> PathBuf {
    let bytes = std::fs::read(repo().join("fixtures").join("recovery").join(name)).expect("fixture");
    let hex = sha256_hex(&bytes);
    bundle.join("objects").join("sha256").join(&hex[..2]).join(hex)
}

fn sha256_hex(bytes: &[u8]) -> String {
    four_eve_core::digest::Sha256Digest::of_bytes(bytes).hex().to_owned()
}

struct Setup {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    export: PathBuf,
    trust: PathBuf,
}

/// Provision a workspace, import, approve, sign, export and publish the trusted reference.
fn setup() -> Setup {
    let tmp = tempfile::tempdir().expect("tmp");
    let root = tmp.path().join("library");
    let r = s(&root);
    let ok = |args: &[&str]| {
        let (code, json, err) = run(args);
        assert_eq!(code, 0, "{args:?} failed: {err} {json}");
        json
    };
    ok(&["--json", "init", "--root", &r, "--demo"]);
    ok(&["--json", "identity", "create", "curator-a", "--role", "curator", "--root", &r]);
    ok(&["--json", "identity", "create", "reviewer-b", "--role", "rights-reviewer", "--root", &r]);
    ok(&["--json", "collection", "create", "demo", "--title", "Recovery fixture", "--curator", "curator-a", "--separation-of-duties", "--root", &r]);
    let fixture = s(&repo().join("fixtures").join("recovery"));
    let staged = ok(&["--json", "import", &fixture, "--collection", "demo", "--stage", "--as", "curator-a", "--root", &r]);
    assert_eq!(staged["staged"].as_array().map(Vec::len), Some(3));
    let (code, _, err) = run(&["release", "create", "--collection", "demo", "--as", "curator-a", "--root", &r]);
    assert_eq!(code, 12, "nothing may be published before approval: {err}");
    let listed = ok(&["--json", "review", "list", "--collection", "demo", "--root", &r]);
    let ids: Vec<String> = listed.as_array().expect("list").iter().map(|i| i["item_id"].as_str().expect("id").to_owned()).collect();
    let (code, _, err) = run(&["review", "approve", &ids[0], "--as", "curator-a", "--reason", "self approval", "--root", &r]);
    assert_eq!(code, 5, "the importer may not approve under separation of duties: {err}");
    let mut approve = vec!["--json", "review", "approve"];
    approve.extend(ids.iter().map(String::as_str));
    approve.extend(["--as", "reviewer-b", "--reason", "Test-only permission confirmed", "--root", &r]);
    ok(&approve);
    ok(&["--json", "release", "create", "--collection", "demo", "--as", "curator-a", "--root", &r]);
    let trust = tmp.path().join("trusted-reference");
    ok(&["--json", "trust", "export", "--collection", "demo", "--output", &s(&trust), "--root", &r]);
    let export = tmp.path().join("export");
    ok(&["--json", "export", "--collection", "demo", "--output", &s(&export), "--root", &r]);
    Setup { root, export, trust: trust.join("trust.json"), _tmp: tmp }
}

fn damaged_copies(st: &Setup) -> (PathBuf, PathBuf) {
    let a = st.root.parent().expect("parent").join("copy-a");
    let b = st.root.parent().expect("parent").join("copy-b");
    copy_dir(&st.export, &a);
    copy_dir(&st.export, &b);
    std::fs::remove_file(object_path(&a, "river.txt")).expect("remove river from A");
    let lamp = object_path(&b, "lamp.txt");
    let mut bytes = std::fs::read(&lamp).expect("lamp");
    let len = bytes.len();
    bytes[7] ^= 0x01;
    std::fs::write(&lamp, &bytes).expect("write");
    assert_eq!(std::fs::metadata(&lamp).expect("meta").len() as usize, len, "size unchanged");
    (a, b)
}

#[test]
fn steps_1_and_2_audit_restore_search_and_read_offline() {
    let st = setup();
    let (a, b) = damaged_copies(&st);
    let t = s(&st.trust);
    let (code, report, _) = run(&["--json", "audit", &s(&a), "--trust", &t]);
    assert_eq!(code, 4);
    assert_eq!(report["outcome"], "incomplete");
    assert!(report["missing"][0]["described_as"][0].as_str().expect("desc").contains("river.txt"));
    let (code, report, _) = run(&["--json", "audit", &s(&b), "--trust", &t]);
    assert_eq!(code, 3);
    assert!(report["corrupt"][0]["described_as"][0].as_str().expect("desc").contains("lamp.txt"));

    let out = st.root.parent().expect("p").join("restored");
    let (code, report, err) = run(&["--json", "restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&out)]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(report["outcome"], "complete");
    assert_eq!(report["final_verification"], "valid");
    let objects: Vec<&Value> = report["provenance"].as_array().expect("prov").iter().filter(|p| p["kind"] == "object").collect();
    let from = |name: &str| objects.iter().find(|p| p["described_as"][0].as_str().unwrap_or("").contains(name)).map(|p| p["source"].clone()).expect("object");
    assert_eq!(from("river.txt"), "B");
    assert_eq!(from("lamp.txt"), "A");
    assert!(objects.iter().all(|p| p["verified_after_write"] == true));
    for name in ["river.txt", "lamp.txt", "shelf.txt"] {
        let original = std::fs::read(repo().join("fixtures").join("recovery").join(name)).expect("original");
        assert_eq!(std::fs::read(object_path(&out, name)).expect("restored"), original, "{name} restored exactly");
    }
    let (code, _, _) = run(&["verify", &s(&out), "--trust", &t]);
    assert_eq!(code, 0);
    let (code, found, _) = run(&["--json", "search", "river", "--root", &s(&out)]);
    assert_eq!(code, 0);
    assert_eq!(found["groups"][0]["editions"][0]["title"], "River");
    let (code, read, err) = run(&["--json", "read", "River", "--purpose", "test", "--root", &s(&out)]);
    assert_eq!(code, 0, "{err}");
    assert!(read["text"].as_str().expect("text").starts_with("River\n\nThe river keeps no ledger"));
    let (code, _, err) = run(&["read", "River", "--root", &s(&out)]);
    assert_eq!(code, 5, "test-only permission must not cover ordinary reading: {err}");
}

#[test]
fn step_4_overwrite_interruption_space_and_read_only_sources() {
    let st = setup();
    let (a, b) = damaged_copies(&st);
    let t = s(&st.trust);
    let base = st.root.parent().expect("p").to_path_buf();

    let occupied = base.join("occupied");
    std::fs::create_dir_all(&occupied).expect("mkdir");
    std::fs::write(occupied.join("keep.txt"), b"user file").expect("write");
    let (code, _, _) = run(&["restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&occupied)]);
    assert_eq!(code, 8, "existing destinations are never overwritten");
    assert_eq!(std::fs::read(occupied.join("keep.txt")).expect("kept"), b"user file");

    let out = base.join("interrupted");
    let (code, _, _) = run(&["restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&out), "--test-interrupt-after", "3"]);
    assert_eq!(code, 10, "simulated interruption");
    assert!(!out.exists(), "nothing is published by an interrupted restore");
    let (code, _, _) = run(&["restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&out)]);
    assert_eq!(code, 8, "an interrupted restore must be resumed or discarded explicitly");
    let (code, report, err) = run(&["--json", "restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&out), "--resume"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(report["outcome"], "complete");

    let out2 = base.join("rolled-back");
    let (code, _, _) = run(&["restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&out2), "--test-interrupt-after", "2"]);
    assert_eq!(code, 10);
    let (code, _, _) = run(&["restore", "--output", &s(&out2), "--discard-staging"]);
    assert_eq!(code, 0);
    assert!(std::fs::read_dir(&base).expect("ls").all(|e| !e.expect("e").file_name().to_string_lossy().contains("rolled-back")), "rollback removes staging");

    let (code, _, _) =
        run(&["restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&base.join("no-space")), "--test-available-bytes", "4096"]);
    assert_eq!(code, 7, "insufficient space is detected before writing");
    assert!(!base.join("no-space").exists());

    let before: Vec<(PathBuf, Vec<u8>)> = walk(&a).into_iter().map(|p| (p.clone(), std::fs::read(&p).expect("r"))).collect();
    for (p, _) in &before {
        let mut perm = std::fs::metadata(p).expect("m").permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(p, perm).expect("ro");
    }
    let (code, _, err) = run(&["restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&base.join("from-read-only"))]);
    assert_eq!(code, 0, "read-only sources are fine: {err}");
    for (p, bytes) in &before {
        assert_eq!(&std::fs::read(p).expect("r"), bytes, "sources are never modified");
        let mut perm = std::fs::metadata(p).expect("m").permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        std::fs::set_permissions(p, perm).expect("rw");
    }

    let restored = base.join("interrupted");
    let (code, before_search, _) = run(&["--json", "search", "lamp", "--root", &s(&restored)]);
    assert_eq!(code, 0);
    let (code, _, _) = run(&["catalog", "build", "--root", &s(&restored), "--test-interrupt-after", "1"]);
    assert_eq!(code, 10, "simulated interruption of a catalog commit");
    let (code, after_search, _) = run(&["--json", "search", "lamp", "--root", &s(&restored)]);
    assert_eq!(code, 0, "the previous index survives an interrupted rebuild");
    assert_eq!(before_search["groups"], after_search["groups"]);
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).expect("read") {
        let entry = entry.expect("e");
        if entry.file_type().expect("t").is_dir() {
            out.extend(walk(&entry.path()));
        } else {
            out.push(entry.path());
        }
    }
    out
}

#[test]
fn step_5_final_copy_loss_fails_explicitly_and_salvage_is_labeled() {
    let st = setup();
    let (a, b) = damaged_copies(&st);
    std::fs::remove_file(object_path(&b, "river.txt")).expect("remove last river");
    let t = s(&st.trust);
    let out = st.root.parent().expect("p").join("never");
    let (code, report, _) = run(&["--json", "restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&out)]);
    assert_eq!(code, 4);
    assert_eq!(report["outcome"], "failed");
    assert!(report["missing"][0]["described_as"][0].as_str().expect("gap").contains("river.txt"));
    assert!(!out.exists(), "no complete snapshot is published");
    let salvage = st.root.parent().expect("p").join("salvage");
    let (code, report, _) = run(&["--json", "restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&salvage), "--salvage"]);
    assert_eq!(code, 4);
    assert_eq!(report["outcome"], "partial");
    let missing: Value = serde_json::from_slice(&std::fs::read(salvage.join("salvage").join("missing.json")).expect("missing list")).expect("json");
    assert_eq!(missing["missing"].as_array().map(Vec::len), Some(1));
    let (code, verify, _) = run(&["--json", "verify", &s(&salvage), "--trust", &t]);
    assert_eq!(code, 4);
    assert_eq!(verify["outcome"], "partial");
}

#[test]
fn step_3_altered_inventory_is_refused_and_another_copy_is_used() {
    let st = setup();
    let (a, b) = damaged_copies(&st);
    let manifest = a.join("releases").join("1").join("release.json");
    let text = std::fs::read_to_string(&manifest).expect("manifest");
    std::fs::write(&manifest, text.replacen("Recovery fixture", "Recovery fixture!", 1)).expect("tamper");
    let t = s(&st.trust);
    let (code, report, _) = run(&["--json", "verify", &s(&a), "--trust", &t]);
    assert_eq!(code, 3);
    assert_eq!(report["outcome"], "invalid");
    let out = st.root.parent().expect("p").join("restored");
    let (code, report, err) = run(&["--json", "restore", "--source", &s(&a), "--source", &s(&b), "--trust", &t, "--output", &s(&out)]);
    assert_eq!(code, 0, "{err}");
    assert!(report["sources"][0]["inventory"].as_str().expect("inv").starts_with("refused"), "copy A's altered inventory is refused");
}

fn python() -> Option<&'static str> {
    ["python", "python3"].into_iter().find(|p| std::process::Command::new(p).args(["-c", "import cryptography"]).output().is_ok_and(|o| o.status.success()))
}

/// Run the repository's independent tool; returns the exit code and parsed JSON output.
fn py_tool(py: &str, args: &[&str]) -> (i32, Value) {
    let out = std::process::Command::new(py).arg(repo().join("tools").join("recovery").join("four_eve_recovery.py")).args(args).output().expect("python");
    (out.status.code().unwrap_or(-1), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null))
}

/// Every file under a bundle except `local/`, with its SHA-256.
fn digests(root: &Path) -> std::collections::BTreeMap<String, String> {
    walk(root)
        .into_iter()
        .map(|p| (p.strip_prefix(root).expect("under").to_string_lossy().replace('\\', "/"), sha256_hex(&std::fs::read(&p).expect("read"))))
        .filter(|(rel, _)| !rel.starts_with("local/"))
        .collect()
}

#[test]
fn step_6_independent_verifier_accepts_the_restored_copy() {
    let Some(py) = python() else {
        eprintln!("WARNING: python with 'cryptography' not found; independent verification not executed");
        return;
    };
    let st = setup();
    let (a, b) = damaged_copies(&st);
    let out = st.root.parent().expect("p").join("restored");
    let (code, _, err) = run(&["restore", "--source", &s(&a), "--source", &s(&b), "--trust", &s(&st.trust), "--output", &s(&out)]);
    assert_eq!(code, 0, "{err}");
    // The verifier that travels inside the restored bundle, not the repository copy.
    let status = std::process::Command::new(py)
        .arg(out.join("recovery").join("four_eve_recovery.py"))
        .arg("verify")
        .arg(&out)
        .arg("--trust")
        .arg(&st.trust)
        .status()
        .expect("python");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn step_7_the_independent_tool_restores_the_same_bytes_and_extracts_files_for_other_systems() {
    let Some(py) = python() else {
        eprintln!("WARNING: python with 'cryptography' not found; independent restore not executed");
        return;
    };
    let st = setup();
    let (a, b) = damaged_copies(&st);
    let (a, b, t) = (s(&a), s(&b), s(&st.trust));
    let base = st.root.parent().expect("p").to_path_buf();
    let rust_out = base.join("rust-restored");
    let (code, _, err) = run(&["restore", "--source", &a, "--source", &b, "--trust", &t, "--output", &s(&rust_out)]);
    assert_eq!(code, 0, "{err}");
    let py_out = base.join("py-restored");
    let (code, report) = py_tool(py, &["restore", "--source", &a, "--source", &b, "--trust", &t, "--output", &s(&py_out), "--json"]);
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["outcome"], "complete");
    assert_eq!(report["objects_restored"], 3);
    let river = report["provenance"]
        .as_array()
        .expect("provenance")
        .iter()
        .find(|p| p["described_as"][0].as_str().is_some_and(|d| d.contains("river.txt")))
        .expect("river");
    assert_eq!(river["source"], "B", "river.txt is missing from A and taken from B: {river}");
    let (rust_files, py_files) = (digests(&rust_out), digests(&py_out));
    let differing: Vec<&String> = rust_files.keys().filter(|k| py_files.get(*k) != rust_files.get(*k)).collect();
    assert_eq!(differing, vec!["format.json"], "two implementations restore the same bytes; only the generator differs");
    assert_eq!(rust_files.len(), py_files.len());
    let (code, verified, err) = run(&["--json", "verify", &s(&py_out), "--trust", &t]);
    assert_eq!(code, 0, "the Rust verifier accepts the independent restore: {err}");
    assert_eq!(verified["outcome"], "valid");

    std::fs::remove_file(object_path(Path::new(&b), "river.txt")).expect("remove the last river");
    let never = base.join("py-never");
    let (code, report) = py_tool(py, &["restore", "--source", &a, "--source", &b, "--trust", &t, "--output", &s(&never), "--json"]);
    assert_eq!(code, 4, "{report}");
    assert_eq!(report["findings"].as_array().expect("findings").last().expect("finding")["code"], "RESTORE_INCOMPLETE");
    assert!(!never.exists(), "nothing is published without salvage");
    let salvage = base.join("py-salvage");
    let (code, report) = py_tool(py, &["restore", "--source", &a, "--source", &b, "--trust", &t, "--output", &s(&salvage), "--salvage", "--json"]);
    assert_eq!(code, 4);
    assert_eq!(report["outcome"], "partial");
    let missing: Value = serde_json::from_slice(&std::fs::read(salvage.join("salvage").join("missing.json")).expect("missing list")).expect("json");
    assert!(missing["missing"][0]["described_as"][0].as_str().expect("gap").contains("river.txt"), "{missing}");
    let (code, verified, _) = run(&["--json", "verify", &s(&salvage), "--trust", &t]);
    assert_eq!((code, verified["outcome"].as_str()), (4, Some("partial")), "the salvage is labeled partial for both tools");
    let (code, _) = py_tool(py, &["restore", "--source", &a, "--trust", &t, "--output", &s(&salvage)]);
    assert_eq!(code, 8, "an existing destination is never overwritten");

    let extracted = base.join("extracted");
    let (code, summary) = py_tool(py, &["extract", &s(&rust_out), "--trust", &t, "--output", &s(&extracted), "--json"]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["files"], 3);
    let catalog: Value = serde_json::from_slice(&std::fs::read(extracted.join("catalog.json")).expect("catalog")).expect("json");
    let fixtures: Vec<String> = ["river.txt", "lamp.txt", "shelf.txt"]
        .iter()
        .map(|n| sha256_hex(&std::fs::read(repo().join("fixtures").join("recovery").join(n)).expect("fixture")))
        .collect();
    for item in catalog["items"].as_array().expect("items") {
        assert!(!item["rights"].as_array().expect("rights").is_empty(), "rights travel with every item: {item}");
        for file in item["files"].as_array().expect("files") {
            let bytes = std::fs::read(extracted.join(file["path"].as_str().expect("path"))).expect("extracted file");
            assert!(fixtures.contains(&sha256_hex(&bytes)), "only original verified bytes are extracted");
        }
    }
    let csv = std::fs::read_to_string(extracted.join("catalog.csv")).expect("csv");
    assert_eq!(csv.lines().count(), 4, "a header and one row per file: {csv}");
    let (code, _) = py_tool(py, &["extract", &s(&rust_out), "--trust", &t, "--output", &s(&extracted)]);
    assert_eq!(code, 8);
}

#[test]
fn a04_rebuilding_only_the_index_gives_equivalent_results() {
    let st = setup();
    let r = s(&st.export);
    let t = s(&st.trust);
    let (code, _, _) = run(&["catalog", "build", "--root", &r, "--trust", &t]);
    assert_eq!(code, 0);
    let (_, first, _) = run(&["--json", "search", "the", "--root", &r]);
    std::fs::remove_dir_all(st.export.join("local").join("index")).expect("delete index");
    let (code, _, _) = run(&["search", "the", "--root", &r]);
    assert_eq!(code, 11, "a missing index is reported, not silently rebuilt");
    let (code, _, _) = run(&["catalog", "build", "--root", &r, "--trust", &t]);
    assert_eq!(code, 0);
    let (_, second, _) = run(&["--json", "search", "the", "--root", &r]);
    assert_eq!(first["groups"], second["groups"], "same identifiers, order and explanations");
    assert_eq!(first["total_editions"], second["total_editions"]);
}

#[test]
fn legacy_inventory_is_imported_read_only_with_rights_review() {
    let st = setup();
    let dir = st.root.parent().expect("p").join("legacy");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("sample.txt"), b"abc").expect("w");
    let inv = format!(
        "{{\"version\":1,\"items\":[{{\"file\":\"sample.txt\",\"title\":\"Sample\",\"author\":\"Example\",\"rights\":\"Review required\",\"bytes\":3,\"sha256\":\"{}\"}}]}}",
        sha256_hex(b"abc")
    );
    std::fs::write(dir.join("inventory.json"), &inv).expect("w");
    let r = s(&st.root);
    let (code, _, _) = run(&[
        "import",
        &s(&dir.join("inventory.json")),
        "--collection",
        "demo",
        "--stage",
        "--as",
        "curator-a",
        "--legacy-digest",
        &sha256_hex(b"wrong"),
        "--root",
        &r,
    ]);
    assert_eq!(code, 3, "an inventory that does not match its trusted digest is refused");
    let (code, json, err) = run(&[
        "--json",
        "import",
        &s(&dir.join("inventory.json")),
        "--collection",
        "demo",
        "--stage",
        "--as",
        "curator-a",
        "--legacy-digest",
        &sha256_hex(inv.as_bytes()),
        "--root",
        &r,
    ]);
    assert_eq!(code, 0, "{err}");
    let item = json["staged"][0]["item_id"].as_str().expect("item").to_owned();
    let (code, _, _) = run(&["review", "approve", &item, "--as", "reviewer-b", "--reason", "try", "--root", &r]);
    assert_eq!(code, 5, "free-text legacy rights cannot be approved without establishing rights");
    assert_eq!(std::fs::read(dir.join("inventory.json")).expect("r"), inv.as_bytes(), "source unchanged");
}
