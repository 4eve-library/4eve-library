//! M3 multi-party authority through the documented CLI: k-of-n custodian signatures, a custodian
//! signing on their own device, stale proposals, custodian changes that verify under both the
//! previous and the next trust reference, and delegated routine publishing with expiry and
//! revocation. Every published state is checked by the Rust verifier and, when available, by
//! the independent Python verifier.
//!
//! Several identities in one test workspace exercise the mechanisms only; they are not
//! institutionally independent signers (docs/GOVERNANCE.md).

use assert_cmd::Command;
use serde_json::Value;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

const T0: &str = "2026-03-01T10:00:00Z";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn s(p: &Path) -> String {
    p.display().to_string()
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

/// The same trust reference without a pinned release or rollback floor: a reader who relies on
/// the custodians' keys alone, so signatures or a delegation (never the pin) must authenticate.
fn keys_only(trust: &Path) -> PathBuf {
    let mut doc: Value = serde_json::from_slice(&std::fs::read(trust).expect("trust")).expect("json");
    for anchor in doc["anchors"].as_array_mut().expect("anchors") {
        let a = anchor.as_object_mut().expect("anchor");
        a.remove("pinned_release");
        a.remove("min_sequence");
    }
    let out = trust.with_file_name("trust-keys-only.json");
    std::fs::write(&out, serde_json::to_vec_pretty(&doc).expect("json")).expect("write");
    out
}

/// One workspace (a library, or a custodian's own device) with a controllable simulated clock.
struct Lib {
    root: PathBuf,
    time: RefCell<String>,
}

impl Lib {
    fn new(base: &Path, name: &str) -> Lib {
        let lib = Lib { root: base.join(name), time: RefCell::new(T0.to_owned()) };
        lib.ok(&["init", "--demo"]);
        lib
    }
    fn at(&self, time: &str) {
        *self.time.borrow_mut() = time.to_owned();
    }
    fn exec(&self, args: &[&str]) -> (i32, Value, String) {
        let root = s(&self.root);
        let mut c = Command::cargo_bin("4eve").expect("binary");
        c.arg("--json").args(args).args(["--root", root.as_str()]).env_remove("FOUR_EVE_ROOT").env("FOUR_EVE_SIMULATED_TIME", self.time.borrow().as_str());
        let out = c.output().expect("run");
        let json = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        (out.status.code().unwrap_or(-1), json, String::from_utf8_lossy(&out.stderr).into_owned())
    }
    fn ok(&self, args: &[&str]) -> Value {
        let (code, json, err) = self.exec(args);
        assert_eq!(code, 0, "{args:?} failed: {err} {json}");
        json
    }
    fn code(&self, args: &[&str]) -> i32 {
        self.exec(args).0
    }
    fn bundle(&self) -> PathBuf {
        self.root.join("collections").join("joint")
    }
    /// Export the collection's trust reference into a fresh directory; returns trust.json.
    fn trust(&self, dir: &Path) -> PathBuf {
        self.ok(&["trust", "export", "--collection", "joint", "--output", &s(dir)]);
        dir.join("trust.json")
    }
    fn verify(&self, bundle: &Path, trust: &Path) -> (i32, Value) {
        let (code, json, _) = self.exec(&["verify", &s(bundle), "--trust", &s(trust)]);
        (code, json)
    }
    fn edition(&self, title: &str) -> String {
        let items = self.ok(&["review", "list", "--collection", "joint"]);
        items.as_array().expect("items").iter().find(|i| i["title"] == title).and_then(|i| i["edition_id"].as_str()).expect("edition").to_owned()
    }
    fn proposal_id(value: &Value) -> String {
        value["proposal"]["proposal_id"].as_str().expect("proposal id").to_owned()
    }
}

/// A demo workspace whose collection `joint` holds the recovery fixture, approved and ready to
/// release. `setup` runs first (for example to import external custodians); curators that do not
/// exist afterwards are created with local keys.
fn provision(base: &Path, curators: &[&str], threshold: u32, extra: &[(&str, &str)], setup: impl FnOnce(&Lib)) -> Lib {
    let lib = Lib::new(base, "library");
    setup(&lib);
    let existing: Vec<String> =
        lib.ok(&["identity", "list"]).as_array().expect("identities").iter().filter_map(|i| i["name"].as_str().map(str::to_owned)).collect();
    for c in curators.iter().filter(|c| !existing.iter().any(|e| e == **c)) {
        lib.ok(&["identity", "create", c, "--role", "curator"]);
    }
    lib.ok(&["identity", "create", "reviewer-r", "--role", "rights-reviewer"]);
    for (name, role) in extra {
        lib.ok(&["identity", "create", name, "--role", role]);
    }
    let t = threshold.to_string();
    let mut args = vec!["collection", "create", "joint", "--title", "Joint stewardship", "--reviewer", "reviewer-r", "--threshold", t.as_str()];
    for c in curators {
        args.extend(["--curator", *c]);
    }
    lib.ok(&args);
    let fixture = s(&repo().join("fixtures").join("recovery"));
    lib.ok(&["import", &fixture, "--collection", "joint", "--stage", "--as", curators[0]]);
    for item in lib.ok(&["review", "list", "--collection", "joint"]).as_array().expect("items") {
        lib.ok(&["review", "approve", item["item_id"].as_str().expect("id"), "--as", "reviewer-r", "--reason", "Test-only permission confirmed"]);
    }
    lib
}

fn assert_valid(lib: &Lib, bundle: &Path, trust: &Path) -> Value {
    let (code, report) = lib.verify(bundle, trust);
    assert_eq!((code, &report["outcome"]), (0, &Value::from("valid")), "{report}");
    if let Some(py) = python_verify(bundle, trust) {
        assert_eq!(py, 0, "the independent verifier agrees");
    }
    report
}

#[test]
fn two_of_three_custodians_sign_before_anything_is_published() {
    let tmp = tempfile::tempdir().expect("tmp");
    let lib = provision(tmp.path(), &["ana", "bob", "cy"], 2, &[], |_| {});
    assert_eq!(
        lib.code(&["collection", "create", "solo", "--title", "Solo", "--curator", "ana", "--threshold", "2"]),
        2,
        "the threshold cannot exceed the curators"
    );

    let p = lib.ok(&["release", "create", "--collection", "joint", "--as", "ana"]);
    assert_eq!(p["status"], "proposed");
    assert_eq!(p["proposal"]["signers"].as_array().map(Vec::len), Some(1));
    let id = Lib::proposal_id(&p);
    assert!(!lib.bundle().join("releases").join("1").exists(), "nothing is published with 1 of 2 signatures");
    assert_eq!(lib.code(&["proposal", "sign", &id, "--as", "ana"]), 6, "a custodian signs once");
    assert_eq!(lib.code(&["proposal", "sign", &id, "--as", "reviewer-r"]), 5, "only custodians sign");
    assert_eq!(lib.code(&["release", "create", "--collection", "joint", "--as", "bob"]), 6, "one release proposal at a time");
    let shown = lib.ok(&["proposal", "show", &id]);
    assert!(shown["still_needed"].as_str().expect("needed").contains("1 more of the current custodians"), "{shown}");

    let done = lib.ok(&["proposal", "sign", &id, "--as", "bob"]);
    assert_eq!(done["proposal"]["state"], "published");
    assert_eq!(done["release"]["sequence"], 1);
    assert_eq!(done["release"]["signer"], "ana+bob");
    let trust = keys_only(&lib.trust(&tmp.path().join("trust-1")));
    let report = assert_valid(&lib, &lib.bundle(), &trust);
    assert_eq!(report["authentication"]["method"], "signatures");
    assert_eq!((report["authentication"]["valid_signers"].as_u64(), report["authentication"]["threshold"].as_u64()), (Some(2), Some(2)));

    // A copy carrying only one of the two signatures does not authenticate.
    let copy = tmp.path().join("one-signature");
    lib.ok(&["export", "--collection", "joint", "--output", &s(&copy)]);
    let sigs = copy.join("releases").join("1").join("signatures");
    let first = std::fs::read_dir(&sigs).expect("signatures").next().expect("one").expect("entry").path();
    std::fs::remove_file(first).expect("remove");
    let (code, report) = lib.verify(&copy, &trust);
    assert_eq!(code, 3);
    assert!(error_codes(&report).contains(&"SIGNATURE_THRESHOLD_NOT_MET".to_owned()), "{report}");
    if let Some(py) = python_verify(&copy, &trust) {
        assert_eq!(py, 3);
    }

    // A proposal whose bytes no longer match the workspace is refused and must be proposed again.
    let stale = Lib::proposal_id(&lib.ok(&["release", "create", "--collection", "joint", "--as", "cy"]));
    lib.ok(&["withdraw", &lib.edition("River"), "--reason-code", "RIGHTS_WITHDRAWN", "--as", "ana"]);
    let (code, _, err) = lib.exec(&["proposal", "sign", &stale, "--as", "ana"]);
    assert_eq!(code, 6, "{err}");
    assert!(err.contains("PROPOSAL_STALE"), "{err}");
    assert_eq!(lib.ok(&["proposal", "show", &stale])["state"], "stale");
    assert_eq!(lib.code(&["export", "--collection", "joint", "--output", &s(&tmp.path().join("early"))]), 5, "the withdrawal is not signed yet");
    let fresh = Lib::proposal_id(&lib.ok(&["release", "create", "--collection", "joint", "--as", "cy"]));
    let done = lib.ok(&["proposal", "sign", &fresh, "--as", "ana"]);
    assert_eq!((done["release"]["sequence"].as_u64(), done["release"]["withdrawn"].as_u64()), (Some(2), Some(1)));
    lib.ok(&["proposal", "discard", &stale, "--as", "bob", "--reason", "Superseded by a fresh proposal"]);
    assert_eq!(lib.ok(&["proposal", "list", "--collection", "joint", "--state", "open"]).as_array().map(Vec::len), Some(0));
    let events = lib.ok(&["events", "--limit", "200"]);
    for kind in ["proposal.opened", "proposal.signed", "proposal.stale", "proposal.discarded"] {
        assert!(events.as_array().expect("events").iter().any(|e| e["kind"] == kind), "{kind} is audited");
    }
}

#[test]
fn a_custodian_signs_on_their_own_device() {
    let tmp = tempfile::tempdir().expect("tmp");
    // Dan keeps his key in his own workspace and shares only the public part.
    let device = Lib::new(tmp.path(), "dan-device");
    device.ok(&["identity", "create", "dan", "--role", "curator"]);
    device.ok(&["identity", "create", "eve", "--role", "curator"]);
    let public = tmp.path().join("dan.public.json");
    device.ok(&["identity", "export", "dan", "--output", &s(&public)]);
    assert!(!std::fs::read_to_string(&public).expect("public").contains("secret"), "only the public key leaves the device");
    let lib = provision(tmp.path(), &["ana", "dan"], 2, &[], |lib| {
        let imported = lib.ok(&["identity", "import", "dan", "--from", &s(&public), "--role", "curator"]);
        assert_eq!(imported["kind"], "external");
    });

    let p = lib.ok(&["release", "create", "--collection", "joint", "--as", "ana"]);
    assert_eq!(p["status"], "proposed");
    let id = Lib::proposal_id(&p);
    assert_eq!(p["proposal"]["kind"], "release");
    let (code, _, err) = lib.exec(&["proposal", "sign", &id, "--as", "dan"]);
    assert_eq!(code, 11, "dan's key is not in this workspace: {err}");

    let out = tmp.path().join("proposal");
    lib.ok(&["proposal", "export", &id, "--output", &s(&out)]);
    let tampered = tmp.path().join("tampered");
    lib.ok(&["proposal", "export", &id, "--output", &s(&tampered)]);
    let mut bytes = std::fs::read(tampered.join("release.json")).expect("manifest");
    let at = bytes.iter().position(|b| *b == b'J').expect("a letter");
    bytes[at] = b'K';
    std::fs::write(tampered.join("release.json"), bytes).expect("tamper");
    assert_eq!(device.code(&["sign", &s(&tampered), "--as", "dan"]), 3, "a document that differs from proposal.json is never signed");
    assert_eq!(std::fs::read_dir(tampered.join("signatures")).expect("dir").count(), 0);

    let signed = device.ok(&["sign", &s(&out), "--as", "dan"]);
    assert!(signed["review"].as_array().expect("review").iter().any(|l| l.as_str().is_some_and(|l| l.contains("Lamp"))), "{signed}");
    let done = lib.ok(&["proposal", "attach", &id, "--from", &s(&out)]);
    assert_eq!(done["release"]["sequence"], 1);
    assert_eq!(done["proposal"]["state"], "published");
    let trust = keys_only(&lib.trust(&tmp.path().join("trust")));
    let report = assert_valid(&lib, &lib.bundle(), &trust);
    assert_eq!(report["authentication"]["valid_signers"], 2);

    // A key that is not registered here is refused, even on an exported proposal.
    let next = Lib::proposal_id(&lib.ok(&["release", "create", "--collection", "joint", "--as", "ana"]));
    let out2 = tmp.path().join("proposal-2");
    lib.ok(&["proposal", "export", &next, "--output", &s(&out2)]);
    device.ok(&["sign", &s(&out2), "--as", "eve"]);
    let (code, _, err) = lib.exec(&["proposal", "attach", &next, "--from", &s(&out2)]);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("SIGNATURE_UNTRUSTED_KEY"), "{err}");
    let other = tmp.path().join("dan-2.json");
    device.ok(&["sign", &s(&out2), "--as", "dan", "--output", &s(&other)]);
    let done = lib.ok(&["proposal", "attach", &next, "--signature", &s(&other)]);
    assert_eq!(done["release"]["sequence"], 2);
}

#[test]
fn custodian_changes_verify_under_both_the_old_and_the_new_reference() {
    let tmp = tempfile::tempdir().expect("tmp");
    let lib = provision(tmp.path(), &["ana"], 1, &[("bob", "curator"), ("cy", "curator"), ("dan", "curator")], |_| {});
    lib.ok(&["release", "create", "--collection", "joint", "--as", "ana"]);
    let old = lib.trust(&tmp.path().join("trust-old"));

    assert_eq!(lib.code(&["collection", "custodians", "joint", "--add", "bob", "--threshold", "3", "--as", "ana"]), 2, "3 of 2 is impossible");
    let p = lib.ok(&["collection", "custodians", "joint", "--add", "bob", "--add", "cy", "--threshold", "2", "--as", "ana"]);
    let id = Lib::proposal_id(&p);
    assert_eq!(p["proposal"]["requirement"]["must_sign"], serde_json::json!(["bob", "cy"]));
    assert_eq!(lib.ok(&["proposal", "sign", &id, "--as", "bob"])["proposal"]["state"], "open", "cy must also prove possession of her key");
    let done = lib.ok(&["proposal", "sign", &id, "--as", "cy"]);
    assert_eq!(done["release"]["sequence"], 2);
    let new = keys_only(&lib.trust(&tmp.path().join("trust-new")));
    let report = assert_valid(&lib, &lib.bundle(), &old);
    assert_eq!(report["authentication"]["method"], "signatures", "the old reference pins release 1 only; release 2 needs ana's signature");
    let report = assert_valid(&lib, &lib.bundle(), &new);
    assert_eq!((report["authentication"]["threshold"].as_u64(), report["authentication"]["valid_signers"].as_u64()), (Some(2), Some(3)));

    // One custodian alone can no longer publish.
    let solo = lib.ok(&["release", "create", "--collection", "joint", "--as", "bob"]);
    assert_eq!(solo["status"], "proposed");
    lib.ok(&["proposal", "discard", &Lib::proposal_id(&solo), "--as", "bob", "--reason", "Not needed"]);

    // A handoff under a threshold of 2: current and next rule, and the incoming key, must sign.
    let h = lib.ok(&["collection", "handoff", "joint", "--to", "dan", "--as", "ana"]);
    assert_eq!(h["status"], "proposed");
    let id = Lib::proposal_id(&h);
    let done = lib.ok(&["proposal", "sign", &id, "--as", "bob"]);
    assert_eq!(done["release"]["sequence"], 3);
    let after = lib.ok(&["collection", "list"]);
    let joint = after.as_array().expect("list").iter().find(|c| c["slug"] == "joint").expect("joint").clone();
    assert_eq!(joint["curators"], serde_json::json!(["bob", "cy", "dan"]));
    assert_eq!(joint["threshold"], 2);
    let handed = lib.trust(&tmp.path().join("trust-handoff"));
    let trust: Value = serde_json::from_slice(&std::fs::read(&handed).expect("trust")).expect("json");
    let ana = trust["anchors"][0]["keys"].as_array().expect("keys").iter().find(|k| k["name"] == "ana").expect("ana").clone();
    assert_eq!(ana["valid_until"], done["release"]["created"], "the outgoing key stays valid only up to the transition");
    assert_valid(&lib, &lib.bundle(), &new);
    assert_valid(&lib, &lib.bundle(), &keys_only(&handed));
}

#[test]
fn a_delegate_publishes_routine_releases_within_its_period_only() {
    let tmp = tempfile::tempdir().expect("tmp");
    let lib = provision(tmp.path(), &["ana", "bob"], 2, &[("pub-bot", "publisher")], |_| {});
    let first = Lib::proposal_id(&lib.ok(&["release", "create", "--collection", "joint", "--as", "ana"]));
    lib.ok(&["proposal", "sign", &first, "--as", "bob"]);
    // A reader's reference from release 1: later releases must authenticate by signatures.
    let trust = lib.trust(&tmp.path().join("trust-1"));

    assert_eq!(
        lib.code(&["collection", "delegate", "joint", "--to", "bob", "--until", "2026-04-30T00:00:00Z", "--as", "ana"]),
        5,
        "a delegate holds the publisher role"
    );
    assert_eq!(lib.code(&["collection", "delegate", "joint", "--to", "pub-bot", "--until", "2027-06-01T00:00:00Z", "--as", "ana"]), 2, "at most 366 days");
    let d = lib.ok(&["collection", "delegate", "joint", "--to", "pub-bot", "--until", "2026-04-30T00:00:00Z", "--as", "ana"]);
    assert_eq!(d["proposal"]["state"], "open");
    assert_eq!(lib.code(&["release", "create", "--collection", "joint", "--as", "pub-bot"]), 5, "not before the custodians sign");
    let granted = lib.ok(&["proposal", "sign", &Lib::proposal_id(&d), "--as", "bob"]);
    assert_eq!(granted["delegation"]["status"], "active");
    assert_eq!(granted["delegation"]["after_sequence"], 1);

    // A withdrawal reaches a signed release without convening the custodians.
    lib.at("2026-03-10T10:00:00Z");
    lib.ok(&["withdraw", &lib.edition("River"), "--reason-code", "RIGHTS_WITHDRAWN", "--as", "ana"]);
    let r = lib.ok(&["release", "create", "--collection", "joint", "--as", "pub-bot"]);
    assert_eq!((r["sequence"].as_u64(), r["signer"].as_str(), r["withdrawn"].as_u64()), (Some(2), Some("pub-bot (delegated)"), Some(1)));
    assert!(lib.bundle().join("releases").join("2").join("delegation").join("delegation.json").is_file());
    let report = assert_valid(&lib, &lib.bundle(), &trust);
    assert_eq!(report["authentication"]["method"], "delegation");
    assert_eq!(report["authentication"]["valid_signers"], 0, "no custodian signed release 2 itself");
    assert_eq!(report["authentication"]["delegation"]["custodian_signers"], 2);
    let copy = tmp.path().join("copy-2");
    lib.ok(&["export", "--collection", "joint", "--output", &s(&copy)]);
    assert_valid(&lib, &copy, &trust);

    // No manifest digest covers authentication files; repair restores them from the record the
    // workspace kept when it published the release.
    std::fs::remove_dir_all(lib.bundle().join("releases").join("2").join("delegation")).expect("remove the delegation");
    assert_ne!(lib.code(&["audit", "--collection", "joint", "--full"]), 0, "release 2 no longer authenticates");
    let plan = lib.ok(&["repair", "plan", "--collection", "joint"]);
    let actions = plan["actions"].as_array().expect("actions");
    assert_eq!(actions.len(), 3, "the delegation and its two custodian signatures: {plan}");
    assert!(actions.iter().all(|a| a["source"] == "workspace authentication record" && a["problem"] == "missing"), "{plan}");
    lib.ok(&["repair", "run", "--collection", "joint", "--as", "ana"]);
    lib.ok(&["audit", "--collection", "joint", "--full"]);
    assert_valid(&lib, &lib.bundle(), &trust);

    // After the period the delegate cannot publish.
    lib.at("2026-05-01T00:00:00Z");
    assert_eq!(lib.code(&["release", "create", "--collection", "joint", "--as", "pub-bot"]), 5, "the delegation has expired");
    let list = lib.ok(&["collection", "delegations", "joint"]);
    assert_eq!(list[0]["status"], "expired");

    // Renewed, used, then revoked: the custodians sign a fresh release and the key stops counting.
    let renewal = lib.ok(&["collection", "delegate", "joint", "--to", "pub-bot", "--until", "2026-06-30T00:00:00Z", "--as", "bob"]);
    lib.ok(&["proposal", "sign", &Lib::proposal_id(&renewal), "--as", "ana"]);
    lib.at("2026-05-02T00:00:00Z");
    assert_eq!(lib.ok(&["release", "create", "--collection", "joint", "--as", "pub-bot"])["sequence"], 3);
    assert_eq!(lib.code(&["collection", "undelegate", "joint", "--publisher", "pub-bot", "--reason-code", "key lost", "--as", "ana"]), 2);
    let rev = lib.ok(&["collection", "undelegate", "joint", "--publisher", "pub-bot", "--reason-code", "KEY_COMPROMISED", "--as", "ana"]);
    assert_eq!(rev["delegations_revoked"], 2, "the expired and the renewed delegation are both marked revoked");
    let fresh = rev["proposal"]["proposal_id"].as_str().expect("the active release was the delegate's; a fresh one is proposed").to_owned();
    assert_eq!(lib.code(&["release", "create", "--collection", "joint", "--as", "pub-bot"]), 5);
    assert_eq!(
        lib.code(&["collection", "delegate", "joint", "--to", "pub-bot", "--until", "2026-06-30T00:00:00Z", "--as", "ana"]),
        2,
        "a revoked delegate needs a new identity"
    );
    let done = lib.ok(&["proposal", "sign", &fresh, "--as", "bob"]);
    assert_eq!(done["release"]["sequence"], 4);
    let revoked_full = lib.trust(&tmp.path().join("trust-revoked"));
    let doc: Value = serde_json::from_slice(&std::fs::read(&revoked_full).expect("trust")).expect("json");
    let key = doc["anchors"][0]["keys"].as_array().expect("keys").iter().find(|k| k["name"] == "pub-bot").expect("delegate listed").clone();
    assert_eq!(key["roles"], serde_json::json!(["delegate"]));
    assert!(key["revoked_at"].is_string());
    let revoked = keys_only(&revoked_full);
    let report = assert_valid(&lib, &lib.bundle(), &revoked);
    assert_eq!(report["authentication"]["method"], "signatures");
    assert_valid(&lib, &lib.bundle(), &trust);
    // A copy whose active release is the delegate's no longer verifies with the new reference.
    let (code, report) = lib.verify(&copy, &revoked);
    assert_eq!(code, 3);
    assert!(error_codes(&report).contains(&"DELEGATION_REVOKED".to_owned()), "{report}");
    if let Some(py) = python_verify(&copy, &revoked) {
        assert_eq!(py, 3);
    }
    let events = lib.ok(&["events", "--limit", "200"]);
    for kind in ["collection.delegation_granted", "collection.delegation_revoked"] {
        assert!(events.as_array().expect("events").iter().any(|e| e["kind"] == kind), "{kind} is audited");
    }
}
