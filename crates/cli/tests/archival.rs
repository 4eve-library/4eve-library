//! Archival adapters (`4eve package`, BagIt import): packages are built only from verified
//! bundles, read back exactly, and a bag is imported only after its manifests check out.
//! Independent validators (bagit-python, ocfl-py, the PREMIS 3.0 schema) run in
//! `tools/interop/check.py`.

use assert_cmd::Command;
use four_eve_core::archival::{bagit, ocfl};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

fn run(args: &[&str]) -> (i32, Value, String) {
    let out = Command::cargo_bin("4eve").expect("bin").args(args).env_remove("FOUR_EVE_ROOT").env_remove("FOUR_EVE_SIMULATED_TIME").output().expect("run");
    (out.status.code().unwrap_or(-1), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn ok(args: &[&str]) -> Value {
    let (code, json, err) = run(args);
    assert_eq!(code, 0, "{args:?}: {err}");
    json
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("mkdir");
    for entry in std::fs::read_dir(from).expect("read") {
        let entry = entry.expect("entry");
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&entry.path(), &to.join(entry.file_name()));
        } else {
            std::fs::copy(entry.path(), to.join(entry.file_name())).expect("copy");
        }
    }
}

/// An edition whose bytes the (verified) bundle includes, read from its artifact records.
fn included_edition(bundle: &Path) -> String {
    let pointer: Value = serde_json::from_slice(&std::fs::read(bundle.join("collection.json")).expect("pointer")).expect("json");
    let seq = pointer["active_release"]["sequence"].as_u64().expect("seq");
    let release: Value =
        serde_json::from_slice(&std::fs::read(bundle.join("releases").join(seq.to_string()).join("release.json")).expect("release")).expect("json");
    let segment = release["segments"].as_array().expect("segments").iter().find(|s| s["kind"] == "artifacts").expect("artifacts");
    let text = std::fs::read_to_string(bundle.join(segment["path"].as_str().expect("path"))).expect("segment");
    text.lines()
        .map(|l| serde_json::from_str::<Value>(l).expect("record"))
        .find(|r| r["included"] == true)
        .and_then(|r| r["edition_id"].as_str().map(str::to_owned))
        .expect("an included artifact")
}

#[test]
fn verified_bundles_become_bags_ocfl_versions_and_premis_records_that_read_back_exactly() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let lib = base.join("demo").join("library");
    ok(&["demo", "--workdir", &s(&base.join("demo"))]);
    let reference = base.join("reference");
    ok(&["trust", "export", "--collection", "demo", "--output", &s(&reference), "--root", &s(&lib)]);
    let trust = s(&reference.join("trust.json"));
    let first = base.join("export-1");
    ok(&["export", "--collection", "demo", "--output", &s(&first), "--root", &s(&lib)]);

    let bag = base.join("bag");
    let made = ok(&["--json", "package", "bagit", &s(&first), "--trust", &trust, "--output", &s(&bag)]);
    let checked = bagit::validate(&bag).expect("the bag validates");
    assert_eq!(made["payload_oxum"], format!("{}.{}", checked.payload.values().map(|(_, n)| n).sum::<u64>(), checked.payload.len()));
    assert!(!checked.payload.keys().any(|k| k.starts_with("local/")), "node-local files are not packaged");
    let restored_from_bag = base.join("from-bag");
    ok(&["restore", "--source", &s(&bag.join("data")), "--trust", &trust, "--output", &s(&restored_from_bag)]);
    let premis = std::fs::read_to_string(bag.join("metadata").join("premis.xml")).expect("premis");
    assert!(premis.contains(
        "<premis:eventType authority=\"eventType\" authorityURI=\"http://id.loc.gov/vocabulary/preservation/eventType\">fixity check</premis:eventType>"
    ));
    assert!(premis.contains(">packing<"), "the bag records its own packing event");
    let (code, _, _) = run(&["package", "bagit", &s(&first), "--trust", &trust, "--output", &s(&bag)]);
    assert_eq!(code, 8, "an existing bag is never overwritten");

    let store = base.join("ocfl");
    let v1 = ok(&["--json", "package", "ocfl", &s(&first), "--trust", &trust, "--storage-root", &s(&store)]);
    assert_eq!((v1["outcome"].as_str(), v1["head"].as_str()), (Some("created"), Some("v1")));
    let id = v1["object_id"].as_str().expect("id").to_owned();
    assert!(store.join("0=ocfl_1.1").is_file() && store.join(ocfl::object_path(&id)).join("0=ocfl_object_1.1").is_file());

    // A second release withdraws an edition: version 2 drops it, version 1 keeps the history.
    let restored = base.join("demo").join("restored");
    let damaged = base.join("damaged");
    copy_dir(&first, &damaged);
    let (code, _, _) = run(&["package", "ocfl", &s(&restored), "--trust", &trust, "--storage-root", &s(&store), "--object-id", &id]);
    assert_ne!(code, 0, "a bundle of another collection does not verify against this reference");
    let edition = included_edition(&first);
    ok(&["withdraw", &edition, "--reason-code", "RIGHTS_WITHDRAWN", "--as", "ana-curator", "--root", &s(&lib)]);
    ok(&["release", "create", "--collection", "demo", "--as", "ana-curator", "--root", &s(&lib)]);
    let second = base.join("export-2");
    ok(&["export", "--collection", "demo", "--output", &s(&second), "--root", &s(&lib)]);
    let v2 = ok(&["--json", "package", "ocfl", &s(&second), "--trust", &trust, "--storage-root", &s(&store)]);
    assert_eq!((v2["outcome"].as_str(), v2["head"].as_str()), (Some("updated"), Some("v2")));
    assert!(v2["new_content_files"].as_u64().expect("n") < v2["files"].as_u64().expect("n"), "unchanged files are not stored again: {v2}");
    let again = ok(&["--json", "package", "ocfl", &s(&second), "--trust", &trust, "--storage-root", &s(&store)]);
    assert_eq!(again["outcome"], "unchanged");
    for (version, expected) in [("v1", &first), ("v2", &second)] {
        let out = base.join(format!("checkout-{version}"));
        ok(&["package", "checkout", "--storage-root", &s(&store), "--object-id", &id, "--object-version", version, "--output", &s(&out)]);
        let verified = ok(&["--json", "verify", &s(&out), "--trust", &trust]);
        assert_eq!(verified["outcome"], "valid", "{version} reads back as a valid bundle");
        let want = ok(&["--json", "verify", &s(expected), "--trust", &trust]);
        assert_eq!(verified["active_release"], want["active_release"], "{version} is the release that was deposited");
    }

    std::fs::write(damaged.join("README.txt"), b"altered").expect("tamper");
    let (code, _, err) = run(&["package", "premis", &s(&damaged), "--trust", &trust, "--output", &s(&base.join("never.xml"))]);
    assert_ne!(code, 0, "an altered bundle is not packaged: {err}");
    assert!(!base.join("never.xml").exists());
}

#[test]
fn a_bag_is_imported_only_after_its_manifests_check_out_and_without_contact_details() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let bag = base.join("bag");
    bagit::create(&bagit::BagRequest {
        payload: &repo().join("fixtures").join("recovery"),
        exclude: &[],
        output: &bag,
        info: vec![
            ("Source-Organization".into(), "Example Archive (test)".into()),
            ("External-Identifier".into(), "example-bag-2".into()),
            ("Contact-Email".into(), "someone@example.invalid".into()),
        ],
        tag_files: Vec::new(),
        date: four_eve_core::clock::Timestamp::parse("2026-12-24T09:00:00Z").expect("ts"),
        software: "test".into(),
    })
    .expect("bag");
    let ws = base.join("ws");
    let w = s(&ws);
    ok(&["init", "--root", &w, "--demo"]);
    ok(&["identity", "create", "cur", "--role", "curator", "--root", &w]);
    ok(&["collection", "create", "bags", "--title", "From bags", "--curator", "cur", "--root", &w]);

    let tampered = base.join("tampered");
    copy_dir(&bag, &tampered);
    std::fs::write(tampered.join("data").join("river.txt"), b"not the river").expect("tamper");
    let (code, _, err) = run(&["import", &s(&tampered), "--collection", "bags", "--stage", "--as", "cur", "--root", &w]);
    assert_eq!(code, 3, "a payload that differs from the manifest is refused: {err}");
    assert!(err.contains("OBJECT_DIGEST_MISMATCH"), "{err}");
    std::fs::write(tampered.join("data").join("river.txt"), std::fs::read(bag.join("data").join("river.txt")).expect("r")).expect("restore");
    std::fs::write(tampered.join("data").join("unlisted.txt"), b"x").expect("extra");
    let (code, _, err) = run(&["import", &s(&tampered), "--collection", "bags", "--stage", "--as", "cur", "--root", &w]);
    assert_eq!(code, 12, "a file the manifests do not list is refused: {err}");
    assert!(err.contains("BAG_INVALID"), "{err}");

    let staged = ok(&["--json", "import", &s(&bag), "--collection", "bags", "--stage", "--as", "cur", "--root", &w]);
    assert_eq!(staged["staged"].as_array().map(Vec::len), Some(3));
    let provenance = staged["provenance"].as_str().expect("provenance");
    assert!(provenance.contains("BagIt 1.0") && provenance.contains("example-bag-2") && provenance.contains("SHA-256 and SHA-512"), "{provenance}");
    assert!(!provenance.contains("example.invalid"), "contact details never reach public provenance");
}
