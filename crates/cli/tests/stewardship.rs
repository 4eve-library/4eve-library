//! M3 stewardship through the documented CLI: corruption detection and repair (A08), budgeted
//! scrubbing, the permission matrix, planned handoff, and a successor collection after the
//! founder disappears with the private keys (A09).

use assert_cmd::Command;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

fn run_env(args: &[&str], time: Option<&str>) -> (i32, Value, String) {
    let mut c = Command::cargo_bin("4eve").expect("binary");
    c.args(args).env_remove("FOUR_EVE_ROOT").env_remove("FOUR_EVE_SIMULATED_TIME");
    if let Some(t) = time {
        c.env("FOUR_EVE_SIMULATED_TIME", t);
    }
    let out = c.output().expect("run");
    let json = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (out.status.code().unwrap_or(-1), json, String::from_utf8_lossy(&out.stderr).into_owned())
}

fn ok(args: &[&str]) -> Value {
    let (code, json, err) = run_env(args, None);
    assert_eq!(code, 0, "{args:?} failed: {err} {json}");
    json
}

fn fixture_hex(name: &str) -> String {
    let bytes = std::fs::read(repo().join("fixtures").join("recovery").join(name)).expect("fixture");
    four_eve_core::digest::Sha256Digest::of_bytes(&bytes).hex().to_owned()
}

fn object_in(root: &Path, name: &str) -> PathBuf {
    let hex = fixture_hex(name);
    root.join("objects").join("sha256").join(&hex[..2]).join(hex)
}

fn flip_byte(path: &Path) {
    let mut bytes = std::fs::read(path).expect("read");
    bytes[3] ^= 0x01;
    std::fs::write(path, &bytes).expect("write");
}

fn python() -> Option<String> {
    ["python", "python3"]
        .into_iter()
        .find(|p| std::process::Command::new(p).args(["-c", "import cryptography"]).output().is_ok_and(|o| o.status.success()))
        .map(str::to_owned)
}

/// Exit code of the independent Python verifier, when it is available.
fn python_verify(bundle: &Path, trust: &Path) -> Option<i32> {
    let py = python()?;
    let out = std::process::Command::new(py)
        .arg(repo().join("tools").join("recovery").join("four_eve_recovery.py"))
        .args(["verify", "--json"])
        .arg(bundle)
        .arg("--trust")
        .arg(trust)
        .output()
        .expect("python");
    Some(out.status.code().unwrap_or(-1))
}

fn error_codes(report: &Value) -> Vec<String> {
    report["findings"]
        .as_array()
        .map_or_else(Vec::new, |f| f.iter().filter(|x| x["severity"] == "error").filter_map(|x| x["code"].as_str().map(str::to_owned)).collect())
}

struct Lib {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    time: Option<String>,
}

impl Lib {
    fn r(&self) -> String {
        s(&self.root)
    }
    fn bundle(&self) -> PathBuf {
        self.root.join("collections").join("demo")
    }
    fn vault(&self) -> PathBuf {
        self.root.join("vault")
    }
    fn exec(&self, args: &[&str]) -> (i32, Value, String) {
        let r = self.r();
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        all.extend(["--root", r.as_str()]);
        run_env(&all, self.time.as_deref())
    }
    fn ok(&self, args: &[&str]) -> Value {
        let (code, json, err) = self.exec(args);
        assert_eq!(code, 0, "{args:?} failed: {err} {json}");
        json
    }
    fn code(&self, args: &[&str]) -> i32 {
        self.exec(args).0
    }
    fn items(&self, collection: &str) -> Vec<Value> {
        self.ok(&["review", "list", "--collection", collection]).as_array().expect("items").clone()
    }
    fn edition(&self, collection: &str, title: &str) -> String {
        self.items(collection).iter().find(|i| i["title"] == title).and_then(|i| i["edition_id"].as_str()).expect("edition").to_owned()
    }
    fn events(&self) -> Vec<Value> {
        self.ok(&["events", "--limit", "200"]).as_array().expect("events").clone()
    }
}

/// A demo workspace with the recovery fixture approved and released as `demo` release 1.
fn provision(extra: &[(&str, &str)], time: Option<&str>) -> Lib {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path().to_path_buf();
    let lib = Lib { root: base.join("library"), base, time: time.map(str::to_owned), _tmp: tmp };
    lib.ok(&["init", "--demo"]);
    lib.ok(&["identity", "create", "curator-a", "--role", "curator"]);
    lib.ok(&["identity", "create", "reviewer-b", "--role", "rights-reviewer"]);
    for (name, role) in extra {
        lib.ok(&["identity", "create", name, "--role", role]);
    }
    lib.ok(&["collection", "create", "demo", "--title", "Recovery fixture", "--curator", "curator-a", "--reviewer", "reviewer-b", "--separation-of-duties"]);
    let fixture = s(&repo().join("fixtures").join("recovery"));
    lib.ok(&["import", &fixture, "--collection", "demo", "--stage", "--as", "curator-a"]);
    for item in lib.items("demo") {
        lib.ok(&["review", "approve", item["item_id"].as_str().expect("id"), "--as", "reviewer-b", "--reason", "Test-only permission confirmed"]);
    }
    lib.ok(&["release", "create", "--collection", "demo", "--as", "curator-a"]);
    lib
}

fn action<'a>(report: &'a Value, location: &str, file: &str) -> &'a Value {
    let hex = fixture_hex(file);
    report["actions"].as_array().expect("actions").iter().find(|a| a["location"] == location && a["sha256"] == hex.as_str()).expect("action")
}

#[test]
fn a08_corruption_is_detected_planned_repaired_and_recorded() {
    let lib = provision(&[("op", "operator"), ("aud", "auditor")], None);
    let export = lib.base.join("export");
    lib.ok(&["export", "--collection", "demo", "--output", &s(&export)]);
    let trust = lib.base.join("trusted");
    lib.ok(&["trust", "export", "--collection", "demo", "--output", &s(&trust)]);

    let river_vault = object_in(&lib.vault(), "river.txt");
    let good_river = std::fs::read(&river_vault).expect("river");
    flip_byte(&river_vault);
    let damaged_river = std::fs::read(&river_vault).expect("river");
    let lamp_bundle = object_in(&lib.bundle(), "lamp.txt");
    let lamp_len = std::fs::metadata(&lamp_bundle).expect("lamp").len();
    std::fs::remove_file(&lamp_bundle).expect("remove lamp");

    assert_ne!(lib.code(&["audit", "--collection", "demo", "--full"]), 0, "the audit detects both problems");

    let plan = lib.ok(&["repair", "plan", "--collection", "demo"]);
    assert_eq!(plan["mode"], "plan");
    assert_eq!(plan["outcome"], "repairable");
    assert_eq!(plan["actions"].as_array().map(Vec::len), Some(2));
    let vault_fix = action(&plan, "vault", "river.txt");
    assert_eq!(vault_fix["problem"], "digest_mismatch");
    assert_eq!(vault_fix["source"], "published bundle");
    assert_eq!(vault_fix["priority"], "last-verified-copy");
    assert!(vault_fix["described_as"][0].as_str().expect("desc").contains("River"));
    let bundle_fix = action(&plan, "bundle", "lamp.txt");
    assert_eq!(bundle_fix["problem"], "missing");
    assert_eq!(bundle_fix["source"], "vault");
    assert_eq!(plan["bytes_to_write"].as_u64(), Some(good_river.len() as u64 + lamp_len));
    assert!(plan["space_required"].as_u64() > plan["bytes_to_write"].as_u64(), "space is reserved with headroom");
    assert_eq!(std::fs::read(&river_vault).expect("river"), damaged_river, "a plan writes nothing");
    assert!(!lamp_bundle.exists(), "a plan writes nothing");

    let (code, _, err) = lib.exec(&["repair", "run", "--collection", "demo", "--as", "aud"]);
    assert_eq!(code, 5, "an auditor has no write capability: {err}");
    assert_eq!(lib.code(&["repair", "run", "--collection", "demo"]), 2, "a repair names who carries it out");
    let (code, _, err) = lib.exec(&["repair", "run", "--collection", "demo", "--as", "op", "--test-available-bytes", "10"]);
    assert_eq!(code, 7, "{err}");
    assert!(err.contains("INSUFFICIENT_SPACE"), "{err}");
    assert_eq!(std::fs::read(&river_vault).expect("river"), damaged_river, "nothing is written without space");
    assert!(!lamp_bundle.exists(), "nothing is written without space");

    let run = lib.ok(&["repair", "run", "--collection", "demo", "--as", "op"]);
    assert_eq!(run["outcome"], "repaired");
    assert_eq!(run["bytes_written"], plan["bytes_to_write"]);
    assert_eq!(std::fs::read(&river_vault).expect("river"), good_river);
    assert!(lamp_bundle.exists());
    let evidence = action(&run, "vault", "river.txt")["quarantined"].as_str().expect("quarantined").to_owned();
    assert_eq!(std::fs::read(lib.root.join(&evidence)).expect("evidence"), damaged_river, "damaged bytes are kept as evidence");
    assert!(action(&run, "bundle", "lamp.txt")["quarantined"].is_null());
    lib.ok(&["audit", "--collection", "demo", "--full"]);
    let events = lib.events();
    assert!(events.iter().any(|e| e["kind"] == "repair.refused" && e["outcome"] == "insufficient_space"));
    assert!(events.iter().any(|e| e["kind"] == "repair.completed" && e["outcome"] == "repaired" && e["actor"] == "op"));

    // Both local copies damaged: no verified copy here, so the repair is incomplete until
    // another copy (the exported media) is supplied. Its bytes are accepted only by digest.
    let shelf_vault = object_in(&lib.vault(), "shelf.txt");
    let shelf_bundle = object_in(&lib.bundle(), "shelf.txt");
    flip_byte(&shelf_vault);
    std::fs::remove_file(&shelf_bundle).expect("remove shelf");
    let (code, report, err) = lib.exec(&["repair", "run", "--collection", "demo", "--as", "op"]);
    assert_eq!(code, 4, "{err}");
    assert!(err.contains("CUSTODY_UNREPAIRABLE"), "{err}");
    assert_eq!(report["outcome"], "incomplete");
    assert_eq!(report["actions"][0]["priority"], "unrepairable");
    assert_eq!(report["actions"][0]["rank"], 1);
    let fixed = lib.ok(&["repair", "run", "--collection", "demo", "--as", "op", "--source", &s(&export)]);
    assert_eq!(fixed["outcome"], "repaired");
    assert!(fixed["actions"].as_array().expect("actions").iter().all(|a| a["source"].as_str().expect("source").starts_with("source ")));
    lib.ok(&["audit", "--collection", "demo", "--full"]);

    // The signed manifest is replaced only by a copy with the digest recorded at signing.
    let manifest = lib.bundle().join("releases").join("1").join("release.json");
    flip_byte(&manifest);
    let (code, report, _) = lib.exec(&["repair", "plan", "--collection", "demo"]);
    assert_eq!(code, 4);
    assert_eq!(report["actions"][0]["path"], "releases/1/release.json");
    assert_eq!(report["actions"][0]["described_as"][0], "signed release manifest");
    lib.ok(&["repair", "run", "--collection", "demo", "--as", "curator-a", "--source", &s(&export)]);
    lib.ok(&["audit", "--collection", "demo", "--full"]);
    let again = lib.ok(&["repair", "run", "--collection", "demo", "--as", "op"]);
    assert_eq!(again["outcome"], "valid", "repair is idempotent");
    assert_eq!(again["actions"].as_array().map(Vec::len), Some(0));
    ok(&["--json", "verify", &s(&lib.bundle()), "--trust", &s(&trust)]);

    // A second writer cannot interleave with a running repair or release.
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(lib.root.join("state").join("workspace.lock")).expect("lock file");
    fs4::FileExt::try_lock(&lock).expect("the test holds the workspace lease");
    let (code, _, err) = lib.exec(&["repair", "run", "--collection", "demo", "--as", "op"]);
    assert_eq!(code, 6, "{err}");
    assert!(err.contains("WORKSPACE_BUSY"), "{err}");
    assert_eq!(lib.code(&["release", "create", "--collection", "demo", "--as", "curator-a"]), 6);
    lib.ok(&["repair", "plan", "--collection", "demo"]);
    fs4::FileExt::unlock(&lock).expect("unlock");
    drop(lock);
    lib.ok(&["repair", "run", "--collection", "demo", "--as", "op"]);
}

#[test]
fn custody_scrub_reads_the_least_recently_verified_copies_within_a_budget() {
    let t0 = "2031-03-01T10:00:00Z";
    let mut lib = provision(&[], Some(t0));
    let status = lib.ok(&["custody", "status"]);
    assert_eq!(status["objects"], 3);
    assert_eq!(status["never_verified"], 0, "approval reads and records every custody copy");
    assert_eq!(status["due"], 0);

    lib.time = Some("2031-06-15T10:00:00Z".into());
    assert_eq!(lib.ok(&["custody", "status"])["due"], 3, "older than 90 days");
    let first = lib.ok(&["custody", "scrub", "--max-objects", "1"]);
    assert_eq!((first["checked"].as_u64(), first["due_before"].as_u64(), first["due_after"].as_u64()), (Some(1), Some(3), Some(2)));
    let rest = lib.ok(&["custody", "scrub"]);
    assert_eq!((rest["checked"].as_u64(), rest["due_after"].as_u64()), (Some(2), Some(0)));
    assert_eq!(lib.ok(&["custody", "scrub"])["checked"], 0, "nothing is due");

    lib.time = Some("2031-10-01T10:00:00Z".into());
    let budget = lib.ok(&["custody", "scrub", "--max-bytes", "1"]);
    assert_eq!(budget["checked"], 1, "a pass always reads at least one copy");
    flip_byte(&object_in(&lib.vault(), "lamp.txt"));
    let (code, report, _) = lib.exec(&["custody", "scrub", "--all"]);
    assert_eq!(code, 3);
    assert_eq!(report["problems"].as_array().map(Vec::len), Some(1));
    assert_eq!(report["problems"][0]["code"], "OBJECT_DIGEST_MISMATCH");
    assert_eq!(report["affected_collections"], serde_json::json!(["demo"]));
    let status = lib.ok(&["custody", "status"]);
    assert!(status["last_scrub"].is_string());
    assert_eq!(status["damaged"], 1, "damage is reported separately from verification age");
    lib.ok(&["repair", "run", "--collection", "demo", "--as", "curator-a"]);
    let status = lib.ok(&["custody", "status"]);
    assert_eq!((status["damaged"].as_u64(), status["due"].as_u64(), status["quarantined"].as_u64()), (Some(0), Some(0), Some(1)));
}

#[test]
fn permissions_follow_the_capability_matrix_and_collection_scope() {
    let lib = provision(&[("curator-z", "curator"), ("reviewer-z", "rights-reviewer"), ("aud", "auditor"), ("op", "operator")], None);
    lib.ok(&["collection", "create", "other", "--title", "Other", "--curator", "curator-z", "--reviewer", "reviewer-z"]);
    let fixture = s(&repo().join("fixtures").join("recovery"));
    for actor in ["curator-z", "aud", "reviewer-b", "op"] {
        assert_eq!(lib.code(&["import", &fixture, "--collection", "demo", "--stage", "--as", actor]), 5, "{actor} may not stage into demo");
    }
    lib.ok(&["import", &fixture, "--collection", "other", "--stage", "--as", "curator-z"]);
    let item = lib.items("other")[0]["item_id"].as_str().expect("id").to_owned();
    for actor in ["reviewer-b", "curator-z", "aud"] {
        assert_eq!(lib.code(&["review", "approve", &item, "--as", actor, "--reason", "x"]), 5, "{actor} is not a reviewer of other");
    }
    lib.ok(&["review", "approve", &item, "--as", "reviewer-z", "--reason", "Test-only permission confirmed"]);
    assert_eq!(lib.code(&["release", "create", "--collection", "other", "--as", "curator-a"]), 5);
    assert_eq!(lib.code(&["release", "create", "--collection", "other", "--as", "op"]), 5);
    lib.ok(&["release", "create", "--collection", "other", "--as", "curator-z"]);

    let river = lib.edition("demo", "River");
    assert_eq!(lib.code(&["correct", &river, "--field", "title", "--value", "X", "--summary", "s", "--as", "curator-z"]), 5);
    assert_eq!(lib.code(&["collection", "feature", "demo", "--edition", &river, "--as", "curator-z"]), 5);
    for actor in ["curator-z", "reviewer-z", "aud", "op"] {
        assert_eq!(lib.code(&["withdraw", &river, "--reason-code", "TEST", "--as", actor]), 5, "{actor} may not withdraw from demo");
    }
    for actor in ["aud", "curator-z", "reviewer-b"] {
        assert_eq!(lib.code(&["repair", "run", "--collection", "demo", "--as", actor]), 5, "{actor} may not repair demo");
    }
    lib.ok(&["repair", "run", "--collection", "demo", "--as", "op"]);
    lib.ok(&["repair", "run", "--collection", "demo", "--as", "curator-a"]);
    assert_eq!(lib.code(&["collection", "handoff", "demo", "--to", "curator-z", "--as", "reviewer-b"]), 5);
    assert_eq!(lib.code(&["collection", "handoff", "demo", "--to", "curator-z", "--as", "curator-z"]), 5);
    assert_eq!(lib.code(&["collection", "handoff", "demo", "--to", "aud", "--as", "curator-a"]), 5, "the incoming identity must be a curator");
    assert_eq!(lib.code(&["collection", "create", "bad", "--title", "Bad", "--curator", "curator-a", "--reviewer", "aud"]), 5);
    // The collection's own rights reviewer may withdraw: a safety action that stops serving at once.
    lib.ok(&["withdraw", &river, "--reason-code", "RIGHTS_WITHDRAWN", "--as", "reviewer-b"]);
    let matrix = lib.ok(&["identity", "capabilities"]);
    assert!(matrix.as_array().is_some_and(|m| m.len() >= 10 && m.iter().all(|r| r["roles"].is_array() && r["scope"].is_string())));
}

#[test]
fn handoff_cosigns_a_transition_and_retires_the_outgoing_key() {
    let lib = provision(&[("curator-n", "curator")], None);
    let t1 = lib.base.join("t1");
    lib.ok(&["trust", "export", "--collection", "demo", "--output", &s(&t1)]);
    let old_copy = lib.base.join("release-1-copy");
    lib.ok(&["export", "--collection", "demo", "--output", &s(&old_copy)]);

    let h = lib.ok(&["collection", "handoff", "demo", "--to", "curator-n", "--as", "curator-a"]);
    assert_eq!(h["release"]["sequence"], 2);
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(lib.bundle().join("releases").join("2").join("release.json")).expect("manifest")).expect("json");
    let names: Vec<&str> = manifest["collection"]["curators"].as_array().expect("curators").iter().filter_map(|c| c["name"].as_str()).collect();
    assert_eq!(names, ["curator-a", "curator-n"]);
    assert_eq!(std::fs::read_dir(lib.bundle().join("releases").join("2").join("signatures")).expect("signatures").count(), 2);

    let t2 = lib.base.join("t2");
    lib.ok(&["trust", "export", "--collection", "demo", "--output", &s(&t2)]);
    let trust2: Value = serde_json::from_slice(&std::fs::read(t2.join("trust.json")).expect("trust")).expect("json");
    let keys = trust2["anchors"][0]["keys"].as_array().expect("keys");
    let outgoing = keys.iter().find(|k| k["name"] == "curator-a").expect("outgoing key");
    assert_eq!(outgoing["valid_until"], h["retired_key_valid_until"]);
    assert!(keys.iter().find(|k| k["name"] == "curator-n").expect("incoming key").get("valid_until").is_none());

    let bundle = s(&lib.bundle());
    ok(&["verify", &bundle, "--trust", &s(&t1)]);
    ok(&["verify", &bundle, "--trust", &s(&t2)]);
    if let Some(code) = python_verify(&lib.bundle(), &t2.join("trust.json")) {
        assert_eq!(code, 0, "the independent verifier accepts the co-signed transition");
    }

    assert_eq!(lib.code(&["release", "create", "--collection", "demo", "--as", "curator-a"]), 5, "the outgoing curator can no longer publish");
    assert_eq!(lib.code(&["collection", "handoff", "demo", "--to", "curator-a", "--as", "curator-n"]), 2, "a retired identity cannot return");
    lib.ok(&["release", "create", "--collection", "demo", "--as", "curator-n"]);
    let (code, report, _) = run_env(&["--json", "verify", &bundle, "--trust", &s(&t1)], None);
    assert_eq!(code, 3, "a release signed only by the new key does not verify with the old reference");
    assert!(error_codes(&report).contains(&"SIGNATURE_THRESHOLD_NOT_MET".to_owned()), "{report}");
    ok(&["verify", &bundle, "--trust", &s(&t2)]);

    // Rollback: the new reference refuses the older copy instead of silently accepting it.
    let (code, report, _) = run_env(&["--json", "verify", &s(&old_copy), "--trust", &s(&t2)], None);
    assert_eq!(code, 3);
    assert!(error_codes(&report).contains(&"RELEASE_ROLLBACK".to_owned()), "{report}");
    ok(&["verify", &s(&old_copy), "--trust", &s(&t1)]);
}

#[test]
fn a09_successor_continues_after_the_founder_disappears() {
    let lib = provision(&[], None);
    let river = lib.edition("demo", "River");
    lib.ok(&["withdraw", &river, "--reason-code", "RIGHTS_WITHDRAWN", "--as", "curator-a"]);
    lib.ok(&["release", "create", "--collection", "demo", "--as", "curator-a"]);
    let t1 = lib.base.join("t1");
    lib.ok(&["trust", "export", "--collection", "demo", "--output", &s(&t1)]);
    let media = lib.base.join("media");
    lib.ok(&["export", "--collection", "demo", "--output", &s(&media)]);
    let predecessor: Value = serde_json::from_slice(&std::fs::read(media.join("releases").join("2").join("release.json")).expect("manifest")).expect("json");
    let predecessor_id = predecessor["collection"]["id"].as_str().expect("id").to_owned();

    // The founder disappears with the private keys.
    std::fs::remove_dir_all(&lib.root).expect("remove founder workspace");
    let (code, _, _) = run_env(&["--json", "read", "Lamp", "--purpose", "test", "--root", &s(&media), "--trust", &s(&t1)], None);
    assert_eq!(code, 0, "the last trusted release remains readable");

    let next = Lib { _tmp: tempfile::tempdir().expect("tmp"), base: lib.base.clone(), root: lib.base.join("successor"), time: None };
    next.ok(&["init", "--demo"]);
    next.ok(&["identity", "create", "carol", "--role", "curator"]);
    next.ok(&["identity", "create", "dan", "--role", "rights-reviewer"]);
    let statement = "Carol continues the fixture collection after its founding curator became unreachable; approved by the custodians' meeting of 2026-07-01.";
    let (code, _, _) = next.exec(&[
        "collection",
        "succeed",
        "demo-continued",
        "--from",
        &s(&media),
        "--trust",
        &s(&lib.base.join("missing-trust")),
        "--title",
        "X",
        "--curator",
        "carol",
        "--statement",
        statement,
        "--as",
        "carol",
    ]);
    assert_ne!(code, 0, "a successor needs the predecessor's independently obtained trust reference");
    let summary = next.ok(&[
        "collection",
        "succeed",
        "demo-continued",
        "--from",
        &s(&media),
        "--trust",
        &s(&t1),
        "--title",
        "Recovery fixture (continued)",
        "--curator",
        "carol",
        "--reviewer",
        "dan",
        "--separation-of-duties",
        "--statement",
        statement,
        "--as",
        "carol",
    ]);
    assert_eq!(summary["staged"], 2);
    assert_eq!(summary["objects_carried"], 2);
    assert_eq!(summary["withdrawals_kept"], 1);
    assert_eq!(summary["successor_of"]["collection_id"], predecessor_id.as_str());
    assert_eq!(summary["successor_of"]["release"]["sequence"], 2);
    assert_ne!(summary["collection_id"], predecessor_id.as_str(), "the successor has its own identity");

    assert_eq!(next.code(&["release", "create", "--collection", "demo-continued", "--as", "carol"]), 12, "nothing is published before review");
    let items = next.items("demo-continued");
    assert_eq!(items.len(), 2);
    for item in &items {
        assert_eq!(item["rights_review"], "pending");
        assert!(item["findings"].as_array().expect("findings").iter().any(|f| f["code"] == "SUCCESSION_REVIEW_REQUIRED"));
        assert_ne!(item["title"], "River", "withdrawn items are not carried");
        assert_eq!(next.code(&["review", "approve", item["item_id"].as_str().expect("id"), "--as", "carol", "--reason", "x"]), 5);
        next.ok(&["review", "approve", item["item_id"].as_str().expect("id"), "--as", "dan", "--reason", "Rights re-confirmed for the successor"]);
    }
    next.ok(&["release", "create", "--collection", "demo-continued", "--as", "carol"]);
    let successor_bundle = next.root.join("collections").join("demo-continued");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(successor_bundle.join("releases").join("1").join("release.json")).expect("manifest")).expect("json");
    assert_eq!(manifest["successor_of"]["collection_id"], predecessor_id.as_str());
    assert_eq!(manifest["successor_of"]["statement"], statement);
    assert!(manifest["withdrawn"].as_array().expect("withdrawn").iter().any(|w| w["target"] == river.as_str()), "withdrawals stay in force");

    let t2 = next.base.join("t2");
    next.ok(&["trust", "export", "--collection", "demo-continued", "--output", &s(&t2)]);
    let (code, report, _) = run_env(&["--json", "verify", &s(&successor_bundle), "--trust", &s(&t1)], None);
    assert_eq!(code, 3, "readers must explicitly choose to trust the successor");
    assert!(error_codes(&report).contains(&"TRUST_NO_ANCHOR".to_owned()), "{report}");
    ok(&["verify", &s(&successor_bundle), "--trust", &s(&t2)]);
    if let Some(code) = python_verify(&successor_bundle, &t2.join("trust.json")) {
        assert_eq!(code, 0, "the independent verifier accepts the successor release");
    }
    ok(&["verify", &s(&media), "--trust", &s(&t1)]);
}

#[test]
fn rollback_never_restores_a_withdrawn_item() {
    let lib = provision(&[], None);
    let before = lib.base.join("before-withdrawal");
    lib.ok(&["export", "--collection", "demo", "--output", &s(&before)]);
    let river = lib.edition("demo", "River");
    let river_item = lib.items("demo").iter().find(|i| i["title"] == "River").and_then(|i| i["item_id"].as_str()).expect("item").to_owned();
    lib.ok(&["withdraw", &river, "--reason-code", "RIGHTS_WITHDRAWN", "--as", "curator-a"]);
    let (code, _, err) = lib.exec(&["review", "approve", &river_item, "--as", "reviewer-b", "--reason", "re-approve"]);
    assert_eq!(code, 6, "a withdrawn item cannot be approved again: {err}");
    let r2 = lib.ok(&["release", "create", "--collection", "demo", "--as", "curator-a"]);
    assert_eq!(r2["withdrawn"], 1);
    let trust = lib.base.join("t2");
    lib.ok(&["trust", "export", "--collection", "demo", "--output", &s(&trust)]);

    // The older copy still verifies as what it is, but not against the current reference.
    let (code, report, _) = run_env(&["--json", "verify", &s(&before), "--trust", &s(&trust)], None);
    assert_eq!(code, 3);
    assert!(error_codes(&report).contains(&"RELEASE_ROLLBACK".to_owned()), "{report}");
    if let Some(code) = python_verify(&before, &trust.join("trust.json")) {
        assert_eq!(code, 3, "the independent verifier refuses the rollback too");
    }

    // A restore from only the older copy is refused and writes nothing.
    let refused = lib.base.join("restored-refused");
    let (code, _, err) = run_env(&["--json", "restore", "--source", &s(&before), "--trust", &s(&trust), "--output", &s(&refused)], None);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("RELEASE_ROLLBACK"), "{err}");
    assert!(!refused.exists(), "nothing is written for a refused rollback");

    // With both copies the newest authenticated release wins; the withdrawal stays in force.
    let restored = lib.base.join("restored");
    ok(&["--json", "restore", "--source", &s(&before), "--source", &s(&lib.bundle()), "--trust", &s(&trust), "--output", &s(&restored)]);
    let active: Value = serde_json::from_slice(&std::fs::read(restored.join("collection.json")).expect("pointer")).expect("json");
    assert_eq!(active["active_release"]["sequence"], 2, "{active}");
    let (code, _, _) = run_env(&["--json", "read", &river, "--purpose", "test", "--root", &s(&restored)], None);
    assert_ne!(code, 0, "the withdrawn edition is not readable from the restored copy");
    let (code, _, _) = run_env(&["--json", "read", "Lamp", "--purpose", "test", "--root", &s(&restored)], None);
    assert_eq!(code, 0);
    assert!(!object_in(&restored, "river.txt").exists(), "withdrawn bytes are not redistributed");
}

#[test]
fn repair_takes_verified_copies_from_other_local_bundles() {
    let lib = provision(&[], None);
    lib.ok(&["collection", "create", "mirror", "--title", "Mirror", "--curator", "curator-a", "--reviewer", "reviewer-b"]);
    let fixture = s(&repo().join("fixtures").join("recovery"));
    lib.ok(&["import", &fixture, "--collection", "mirror", "--stage", "--as", "curator-a"]);
    for item in lib.items("mirror") {
        lib.ok(&["review", "approve", item["item_id"].as_str().expect("id"), "--as", "reviewer-b", "--reason", "Test-only permission confirmed"]);
    }
    lib.ok(&["release", "create", "--collection", "mirror", "--as", "curator-a"]);
    // Both local copies used by `demo` are gone or damaged; the sibling bundle still holds the bytes.
    std::fs::remove_file(object_in(&lib.bundle(), "river.txt")).expect("remove");
    flip_byte(&object_in(&lib.vault(), "river.txt"));
    let plan = lib.ok(&["repair", "plan", "--collection", "demo"]);
    assert_eq!(plan["outcome"], "repairable");
    assert_eq!(action(&plan, "bundle", "river.txt")["source"], "published bundle of mirror");
    assert_eq!(action(&plan, "vault", "river.txt")["source"], "published bundle of mirror");
    lib.ok(&["repair", "run", "--collection", "demo", "--as", "curator-a"]);
    lib.ok(&["audit", "--collection", "demo", "--full"]);
    lib.ok(&["audit", "--collection", "mirror", "--full"]);
}

#[test]
fn revocation_needs_another_curator_and_stops_the_key_counting() {
    let lib = provision(&[("curator-n", "curator")], None);
    lib.ok(&["collection", "create", "joint", "--title", "Joint", "--curator", "curator-a", "--curator", "curator-n", "--reviewer", "reviewer-b"]);
    let fixture = s(&repo().join("fixtures").join("recovery"));
    lib.ok(&["import", &fixture, "--collection", "joint", "--stage", "--as", "curator-a"]);
    for item in lib.items("joint") {
        lib.ok(&["review", "approve", item["item_id"].as_str().expect("id"), "--as", "reviewer-b", "--reason", "Test-only permission confirmed"]);
    }
    lib.ok(&["release", "create", "--collection", "joint", "--as", "curator-a"]);
    let t1 = lib.base.join("joint-t1");
    lib.ok(&["trust", "export", "--collection", "joint", "--output", &s(&t1)]);

    let revoke =
        |actor: &str, curator: &str| lib.exec(&["collection", "revoke", "joint", "--curator", curator, "--reason-code", "KEY_COMPROMISED", "--as", actor]);
    assert_eq!(revoke("curator-a", "curator-a").0, 5, "a key is revoked by a different curator");
    assert_eq!(revoke("reviewer-b", "curator-a").0, 5, "only curators of the collection revoke");
    assert_eq!(lib.exec(&["collection", "revoke", "joint", "--curator", "curator-a", "--reason-code", "lost key", "--as", "curator-n"]).0, 2);
    let (code, summary, err) = revoke("curator-n", "curator-a");
    assert_eq!(code, 0, "{err}");
    assert_eq!(summary["remaining_curators"], serde_json::json!(["curator-n"]));
    assert_eq!(summary["release"]["sequence"], 2, "a fresh release signed by the remaining curator");
    assert_eq!(revoke("curator-n", "curator-a").0, 6, "already revoked");
    assert_eq!(lib.code(&["release", "create", "--collection", "joint", "--as", "curator-a"]), 5);
    assert_eq!(lib.code(&["collection", "handoff", "joint", "--to", "curator-a", "--as", "curator-n"]), 2);

    let t2 = lib.base.join("joint-t2");
    lib.ok(&["trust", "export", "--collection", "joint", "--output", &s(&t2)]);
    let trust: Value = serde_json::from_slice(&std::fs::read(t2.join("trust.json")).expect("trust")).expect("json");
    let key = trust["anchors"][0]["keys"].as_array().expect("keys").iter().find(|k| k["name"] == "curator-a").expect("revoked key stays listed");
    assert!(key["revoked_at"].is_string());
    let bundle = lib.root.join("collections").join("joint");
    ok(&["verify", &s(&bundle), "--trust", &s(&t2)]);
    ok(&["verify", &s(&bundle), "--trust", &s(&t1)]);
    if let Some(code) = python_verify(&bundle, &t2.join("trust.json")) {
        assert_eq!(code, 0);
    }
    lib.ok(&["audit", "--collection", "joint", "--full"]);
    assert!(lib.events().iter().any(|e| e["kind"] == "collection.key_revoked" && e["actor"] == "curator-n"));

    // A restore keeps the history signed by the revoked key: release 2 vouches for its digest.
    let restored = lib.base.join("joint-restored");
    let report = ok(&["--json", "restore", "--source", &s(&bundle), "--trust", &s(&t2), "--output", &s(&restored)]);
    assert!(restored.join("releases").join("1").join("release.json").is_file(), "history kept: {report}");
    assert_eq!(report["sources"][0]["inventory"], "authenticated", "{report}");
    ok(&["verify", &s(&restored), "--trust", &s(&t2)]);
}
