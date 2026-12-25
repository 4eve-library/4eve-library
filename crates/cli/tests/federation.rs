//! M4 federation drills with isolated nodes (spec/v1/SYNC.md): a 90-day partition (A05),
//! conflicting releases from one source (A06), the loss of a provider that hosts two nodes
//! (A07), and an institution that disappears while the others keep reading, verifying and
//! publishing through a clean successor (A15, A09).
//! Each drill writes a JSON-lines verification log to `target/drills/<drill>.jsonl`.

mod support;

use assert_cmd::Command;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use support::{Node, free_port, get, start_on};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

const T0: &str = "2027-03-01T10:00:00Z";
const T1: &str = "2027-03-02T10:00:00Z";
const T20: &str = "2027-03-21T10:00:00Z";
const T45: &str = "2027-04-15T10:00:00Z";
const T90: &str = "2027-05-30T10:00:00Z";

/// One node's workspace, driven through the documented CLI.
struct Site {
    name: &'static str,
    root: PathBuf,
}

impl Site {
    fn exec(&self, time: Option<&str>, args: &[&str]) -> (i32, Value, String) {
        let mut c = Command::cargo_bin("4eve").expect("binary");
        c.arg("--json").args(args).arg("--root").arg(&self.root).env_remove("FOUR_EVE_ROOT").env_remove("FOUR_EVE_SIMULATED_TIME");
        if let Some(t) = time {
            c.env("FOUR_EVE_SIMULATED_TIME", t);
        }
        let out = c.output().expect("run");
        (out.status.code().unwrap_or(-1), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned())
    }
    fn ok(&self, time: &str, args: &[&str]) -> Value {
        let (code, json, err) = self.exec(Some(time), args);
        assert_eq!(code, 0, "{}: {args:?} failed: {err} {json}", self.name);
        json
    }
    fn expect(&self, time: &str, code: i32, args: &[&str]) -> Value {
        let (got, json, err) = self.exec(Some(time), args);
        assert_eq!(got, code, "{}: {args:?}: {err} {json}", self.name);
        json
    }
    fn edition(&self, collection: &str, title: &str) -> String {
        let items = self.ok(T0, &["review", "list", "--collection", collection]);
        items.as_array().expect("items").iter().find(|i| i["title"] == title).and_then(|i| i["edition_id"].as_str()).expect("edition").to_owned()
    }
    fn approve_all(&self, time: &str, collection: &str) {
        let items = self.ok(time, &["review", "list", "--collection", collection, "--state", "staged"]);
        for item in items.as_array().expect("items") {
            self.ok(time, &["review", "approve", item["item_id"].as_str().expect("id"), "--as", "reviewer-b", "--reason", "Test-only permission confirmed"]);
        }
    }
    fn events(&self, time: &str) -> Vec<Value> {
        let mut all = self.ok(time, &["events", "--limit", "500"]).as_array().expect("events").clone();
        all.reverse();
        all
    }
    fn mirror(&self, name: &str) -> PathBuf {
        self.root.join("mirrors").join(name)
    }
}

/// The verification log of one drill: one JSON object per step, rewritten after each step.
struct DrillLog {
    path: PathBuf,
    lines: Vec<String>,
}

impl DrillLog {
    fn new(name: &str) -> Self {
        let dir = repo().join("target").join("drills");
        std::fs::create_dir_all(&dir).expect("drill dir");
        Self { path: dir.join(format!("{name}.jsonl")), lines: Vec::new() }
    }
    fn step(&mut self, at: &str, node: &str, step: &str, detail: Value) {
        self.lines.push(json!({"at": at, "node": node, "step": step, "detail": detail}).to_string());
        std::fs::write(&self.path, self.lines.join("\n") + "\n").expect("write drill log");
    }
}

fn fixture_hex(name: &str) -> String {
    four_eve_core::digest::Sha256Digest::of_bytes(&std::fs::read(repo().join("fixtures").join("recovery").join(name)).expect("fixture")).hex().to_owned()
}

fn object(bundle: &Path, hex: &str) -> PathBuf {
    bundle.join("objects").join("sha256").join(&hex[..2]).join(hex)
}

fn python_verify(bundle: &Path, trust: &Path) -> Option<i32> {
    let py = ["python", "python3"]
        .into_iter()
        .find(|p| std::process::Command::new(p).args(["-c", "import cryptography"]).output().is_ok_and(|o| o.status.success()))?;
    let out = std::process::Command::new(py)
        .arg(repo().join("tools").join("recovery").join("four_eve_recovery.py"))
        .args(["verify", "--json"])
        .arg(bundle)
        .arg("--trust")
        .arg(trust.join("trust.json"))
        .output()
        .expect("python");
    Some(out.status.code().unwrap_or(-1))
}

/// Both verifiers accept `bundle` with `trust` (the Python one when it is installed).
fn verify_both(site: &Site, bundle: &Path, trust: &Path) -> Value {
    let report = site.ok(T90, &["verify", &s(bundle), "--trust", &s(trust)]);
    assert_eq!(report["outcome"], "valid", "{report}");
    if let Some(code) = python_verify(bundle, trust) {
        assert_eq!(code, 0, "the independent verifier accepts {}", bundle.display());
    }
    report
}

/// A publishing institution: curator, rights reviewer, and the recovery fixture released in
/// `demo` and in an unrelated `other` collection.
fn publisher(base: &Path) -> Site {
    let a = Site { name: "A", root: base.join("a") };
    a.ok(T0, &["init", "--demo"]);
    a.ok(T0, &["identity", "create", "curator-a", "--role", "curator"]);
    a.ok(T0, &["identity", "create", "reviewer-b", "--role", "rights-reviewer"]);
    let fixture = s(&repo().join("fixtures").join("recovery"));
    for (slug, title) in [("demo", "Recovery fixture"), ("other", "Unrelated collection")] {
        a.ok(T0, &["collection", "create", slug, "--title", title, "--curator", "curator-a", "--reviewer", "reviewer-b", "--separation-of-duties"]);
        a.ok(T0, &["import", &fixture, "--collection", slug, "--stage", "--as", "curator-a"]);
        a.approve_all(T0, slug);
        a.ok(T0, &["release", "create", "--collection", slug, "--as", "curator-a"]);
    }
    a
}

/// A node operated by someone else: an empty workspace with an operator. Demo workspaces,
/// because the drills carry test-only fixtures that production workspaces refuse to publish.
fn operator_site(base: &Path, name: &'static str) -> Site {
    let site = Site { name, root: base.join(name.to_lowercase()) };
    site.ok(T0, &["init", "--demo"]);
    site.ok(T0, &["identity", "create", "op", "--role", "operator"]);
    site
}

fn write_bridge(dir: &Path) {
    std::fs::create_dir_all(dir).expect("bridge dir");
    std::fs::write(dir.join("bridge.txt"), "Bridge\n\nAn original text written for the federation drill of 4Eve Library. Test-only permission.\n")
        .expect("bridge");
    let grants = json!([{"actions": ["hold", "copy", "preserve", "index", "display_metadata", "offline_export"], "audience": "public", "territories": ["*"]},
        {"actions": ["read", "download"], "audience": "public", "territories": ["*"], "purposes": ["test", "demo"]}]);
    let manifest = json!({
        "schema": "4eve.import/1",
        "source": {"name": "4Eve Library federation drill", "terms": "Original text written for the 4Eve Library test suite. Test-only permission.", "provenance": "Written by crates/cli/tests/federation.rs."},
        "works": [{"key": "bridge", "titles": [{"value": "Bridge", "lang": "en"}], "contributors": [{"name": "4Eve Library Test Fixtures", "role": "author"}], "original_language": "en"}],
        "editions": [{"key": "bridge-en", "work": "bridge", "title": "Bridge", "language": "en", "date": {"value": "2027", "precision": "year"}, "publisher": "4Eve Library test fixtures",
            "files": [{"path": "bridge.txt", "media_type": "text/plain; charset=utf-8", "role": "original", "label": "bridge.txt", "text_access": "text"}],
            "rights": {"basis": "test-only", "statement": "Original test text. Test-only permission; not a public license.", "license": "LicenseRef-4eve-test-only", "attribution": "4Eve Library test fixture", "grants": grants}}]
    });
    std::fs::write(dir.join("4eve-import.json"), serde_json::to_string_pretty(&manifest).expect("json")).expect("manifest");
}

fn wait_for_release(node: &Node, slug: &str, sequence: u64) {
    for _ in 0..80 {
        let list = get(node, "/api/v1/catalogs").json();
        if list["catalogs"].as_array().into_iter().flatten().any(|c| c["slug"] == slug && c["release"]["sequence"] == sequence) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    panic!("the node did not serve {slug} release {sequence}");
}

fn result<'a>(sync: &'a Value, name: &str) -> &'a Value {
    sync["results"].as_array().expect("results").iter().find(|r| r["name"] == name).expect("feed result")
}

fn event_seq(events: &[Value], kind: &str) -> i64 {
    events.iter().rev().find(|e| e["kind"] == kind).and_then(|e| e["seq"].as_i64()).unwrap_or_else(|| panic!("no {kind} event"))
}

#[test]
fn a05_a_ninety_day_partition_applies_restrictions_before_anything_new_is_distributed() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let mut log = DrillLog::new("a05-partition");
    let a = publisher(base);
    let reference = base.join("reference-demo");
    a.ok(T0, &["trust", "export", "--collection", "demo", "--output", &s(&reference)]);
    let river = a.edition("demo", "River");
    let river_hex = fixture_hex("river.txt");
    let port_a = free_port();
    let listen_a = format!("127.0.0.1:{port_a}");
    let node_a = start_on(&a.root, &listen_a, &["--share"], &[("FOUR_EVE_SIMULATED_TIME", T0)]);
    let source_a = format!("http://{listen_a}/bundle/v1/demo");
    log.step(T0, "A", "publisher shares demo release 1", json!({"source": source_a}));

    let b = operator_site(base, "B");
    let added = b.ok(T0, &["follow", "add", "--trust", &s(&reference), "--source", &source_a, "--name", "demo", "--as", "op", "--sync"]);
    assert_eq!(added["sync"][0]["report"]["outcome"], "updated", "{added}");
    assert!(object(&b.mirror("demo"), &river_hex).is_file());
    let node_b = start_on(&b.root, "127.0.0.1:0", &["--share"], &[("FOUR_EVE_SIMULATED_TIME", T0)]);
    let source_b = format!("http://{}/bundle/v1/demo", node_b.addr);
    log.step(T0, "B", "follows demo from A and shares its mirror", json!({"active": added["feed"]["active"], "source": source_b}));
    // A pins B's card: B is a partner whose signed inventory can acknowledge case notifications.
    let declared = b.ok(T0, &["node", "init", "--operator", "Archive B", "--url", &format!("http://{}/bundle/v1", node_b.addr), "--as", "op"]);
    let b_id = declared["card"]["node_id"].as_str().expect("node id").to_owned();
    let card_b = base.join("card-B.json");
    b.ok(T0, &["node", "card", "--output", &s(&card_b)]);
    a.ok(T0, &["identity", "create", "op-a", "--role", "operator"]);
    a.ok(T0, &["peer", "add", &s(&card_b), "--as", "op-a"]);

    let c = operator_site(base, "C");
    let added = c.ok(T0, &["follow", "add", "--trust", &s(&reference), "--source", &source_b, "--name", "demo", "--as", "op", "--sync"]);
    assert_eq!(added["sync"][0]["report"]["outcome"], "updated", "{added}");
    log.step(T0, "C", "follows demo from B's mirror", json!({"active": added["feed"]["active"]}));

    // The partition: A cannot be reached for 90 days while its curators keep publishing.
    drop(node_a);
    let partitioned = b.expect(T1, 10, &["follow", "sync"]);
    let report = &result(&partitioned, "demo")["report"];
    assert_eq!(report["outcome"], "unreachable", "{partitioned}");
    assert_eq!(report["active"]["sequence"], 1, "the last verified release stays in use");
    assert_eq!(get(&node_b, &format!("/api/v1/catalogs/demo/editions/{river}")).status, 200, "B keeps serving what it verified");
    log.step(T1, "B", "A unreachable: state unknown, not lost; release 1 stays in use", json!({"outcome": report["outcome"], "findings": report["findings"]}));

    // A rights complaint is upheld during the partition; B is notified as a partner.
    let case = a.ok(
        T20,
        &[
            "case",
            "open",
            "--collection",
            "demo",
            "--target",
            &river,
            "--kind",
            "rights",
            "--summary",
            "The rights holder withdrew permission",
            "--as",
            "curator-a",
        ],
    );
    let case_id = case["case_id"].as_str().expect("case").to_owned();
    a.ok(T20, &["case", "decide", &case_id, "--outcome", "upheld", "--action", "withdraw", "--reason", "The permission was withdrawn.", "--as", "reviewer-b"]);
    a.expect(T20, 11, &["case", "notify", &case_id, "--partner", "ed25519:00000000000000000000000000000000", "--as", "curator-a"]);
    a.ok(T20, &["case", "notify", &case_id, "--partner", &b_id, "--channel", "partners list", "--as", "curator-a"]);
    a.ok(T20, &["release", "create", "--collection", "demo", "--as", "curator-a"]);
    let file = a.ok(T20, &["case", "show", &case_id]);
    let published: Vec<&Value> = file["entries"].as_array().expect("entries").iter().filter(|e| e["kind"] == "published").collect();
    assert_eq!((published.len(), published[0]["detail"]["release"]["sequence"].clone()), (1, json!(2)), "release 2 carries the withdrawal: {file}");
    let checked = a.ok(T20, &["placement", "check"]);
    assert!(checked["peers"][0]["acknowledged"].is_null(), "B still holds release 1: {checked}");
    assert_eq!(a.ok(T20, &["case", "show", &case_id])["pending_acknowledgments"], json!([b_id]));
    log.step(T20, "A", "River withdrawn by a rights case in release 2 during the partition; partner B notified", json!({"edition": river, "case": case_id}));
    let bridge = base.join("bridge");
    write_bridge(&bridge);
    a.ok(T45, &["import", &s(&bridge), "--collection", "demo", "--stage", "--as", "curator-a"]);
    a.approve_all(T45, "demo");
    a.ok(T45, &["release", "create", "--collection", "demo", "--as", "curator-a"]);
    let bridge_hex = four_eve_core::digest::Sha256Digest::of_bytes(&std::fs::read(bridge.join("bridge.txt")).expect("bridge")).hex().to_owned();
    let plan = a.ok(T45, &["placement", "plan", "--collection", "demo"]);
    let bridge_bytes = std::fs::metadata(bridge.join("bridge.txt")).expect("bridge").len();
    assert_eq!(
        (&plan["collections"][0]["unique_works"], &plan["collections"][0]["unique_bytes"]),
        (&json!(1), &json!(bridge_bytes)),
        "only Bridge is not also in `other`: {plan}"
    );
    log.step(T45, "A", "Bridge added in release 3 during the partition", json!({}));

    // Reconnection after 90 days, with a transfer budget of one byte: the newest release is
    // authenticated and its withdrawals take effect before anything new arrives.
    let node_a = start_on(&a.root, &listen_a, &["--share"], &[("FOUR_EVE_SIMULATED_TIME", T90)]);
    // A dry run first: it authenticates and reports, and changes nothing.
    let planned = b.ok(T90, &["sync", "--collection", "demo", "--dry-run"]);
    let report = &result(&planned, "demo")["report"];
    assert_eq!(report["dry_run"], true, "{planned}");
    assert_eq!(report["newest"]["sequence"], 3);
    assert!(report["withdrawn"].as_array().expect("withdrawn").iter().any(|w| w == river.as_str()), "{report}");
    assert!(report["objects_removed"].as_u64().expect("removed") >= 1, "{report}");
    assert!(report["pending_files"].as_u64().expect("files") >= 1 && report["pending_bytes"].as_u64().expect("bytes") > 0, "{report}");
    assert!(object(&b.mirror("demo"), &river_hex).is_file(), "a dry run removes nothing");
    let feed = b.ok(T90, &["follow", "show", "demo"]);
    assert_eq!(feed["active"]["sequence"], 1);
    assert!(feed["pending"].is_null(), "a dry run records nothing: {feed}");
    log.step(
        T90,
        "B",
        "dry run after reconnection: what would be removed and fetched",
        json!({"pending_files": report["pending_files"], "pending_bytes": report["pending_bytes"], "objects_removed": report["objects_removed"]}),
    );
    let first = b.expect(T90, 4, &["follow", "sync", "demo", "--max-bytes", "1"]);
    let report = &result(&first, "demo")["report"];
    assert_eq!(report["outcome"], "incomplete", "{first}");
    assert_eq!(report["newest"]["sequence"], 3, "the newest release is authenticated first");
    assert!(report["withdrawn"].as_array().expect("withdrawn").iter().any(|w| w == river.as_str()), "{report}");
    assert!(report["objects_removed"].as_u64().expect("removed") >= 1);
    assert!(!object(&b.mirror("demo"), &river_hex).exists(), "River's bytes are gone before the new release is fetched");
    let feed = b.ok(T90, &["follow", "show", "demo"]);
    assert_eq!(feed["active"]["sequence"], 1, "release 1 stays active until release 3 is complete");
    assert_eq!(feed["pending"]["sequence"], 3);
    assert_eq!(get(&node_b, &format!("/api/v1/catalogs/demo/editions/{river}")).status, 410, "B stops serving River at once");
    let path = format!("/bundle/v1/demo/files/objects/sha256/{}/{river_hex}", &river_hex[..2]);
    assert_eq!(get(&node_b, &path).status, 404, "nor does it share River's bytes with other nodes");
    log.step(
        T90,
        "B",
        "restrictions of release 3 applied before any new content",
        json!({"withdrawn": report["withdrawn"], "objects_removed": report["objects_removed"], "active": 1, "pending": 3}),
    );
    let checked = a.ok(T90, &["placement", "check"]);
    assert!(checked["peers"][0]["acknowledged"].is_null(), "B's signed inventory still shows release 1, the evidence it gives: {checked}");

    let full = b.ok(T90, &["follow", "sync", "demo"]);
    let report = &result(&full, "demo")["report"];
    assert_eq!(report["outcome"], "updated", "{full}");
    assert_eq!(report["active"]["sequence"], 3);
    assert_eq!(report["history_added"], json!([2]), "the release missed in between is kept as authenticated history");
    assert!(object(&b.mirror("demo"), &bridge_hex).is_file());
    assert!(!object(&b.mirror("demo"), &river_hex).exists());
    let verified = verify_both(&b, &b.mirror("demo"), &reference);
    assert_eq!(verified["releases_present"], json!([1, 2, 3]));
    let events = b.events(T90);
    assert!(event_seq(&events, "feed.restrictions.applied") < event_seq(&events, "feed.synced"), "restrictions are recorded before the switch");
    wait_for_release(&node_b, "demo", 3);
    log.step(
        T90,
        "B",
        "release 3 fetched, verified by both verifiers and served",
        json!({"bytes": report["bytes_fetched"], "objects": report["objects_fetched"], "history": report["history_added"]}),
    );
    let checked = a.ok(T90, &["placement", "check"]);
    assert_eq!(checked["peers"][0]["acknowledged"], json!([case_id]), "{checked}");
    let file = a.ok(T90, &["case", "show", &case_id]);
    assert_eq!(file["pending_acknowledgments"], json!([]));
    let ack = file["entries"].as_array().expect("entries").iter().find(|e| e["kind"] == "acknowledgment").expect("acknowledgment");
    assert_eq!((ack["detail"]["automatic"].clone(), ack["detail"]["release"]["sequence"].clone()), (json!(true), json!(3)), "{ack}");
    assert!(a.ok(T90, &["placement", "check"])["peers"][0]["acknowledged"].is_null(), "acknowledged once");
    assert_eq!(
        a.ok(T90, &["case", "close", &case_id, "--as", "curator-a"])["entries"].as_array().expect("entries").last().expect("closed")["detail"]["unacknowledged"],
        json!([])
    );
    log.step(T90, "A", "B's signed inventory shows release 3: the case records B's acknowledgment", json!({"case": case_id, "partner": b_id}));

    let downstream = c.ok(T90, &["follow", "sync"]);
    let report = &result(&downstream, "demo")["report"];
    assert_eq!(report["outcome"], "updated", "{downstream}");
    assert_eq!(report["active"]["sequence"], 3);
    assert!(!object(&c.mirror("demo"), &river_hex).exists(), "the withdrawn item is never redistributed downstream");
    assert!(object(&c.mirror("demo"), &bridge_hex).is_file());
    verify_both(&c, &c.mirror("demo"), &reference);
    log.step(
        T90,
        "C",
        "release 3 from B; River removed, never redistributed",
        json!({"objects_removed": report["objects_removed"], "objects_fetched": report["objects_fetched"]}),
    );
    drop(node_a);
}

#[test]
fn a06_conflicting_releases_freeze_only_that_feed_keep_evidence_and_wait_for_a_person() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let mut log = DrillLog::new("a06-conflict");
    let a = publisher(base);
    let ref_demo = base.join("reference-demo");
    let ref_other = base.join("reference-other");
    a.ok(T0, &["trust", "export", "--collection", "demo", "--output", &s(&ref_demo)]);
    a.ok(T0, &["trust", "export", "--collection", "other", "--output", &s(&ref_other)]);
    let listen_a = format!("127.0.0.1:{}", free_port());
    let node_a = start_on(&a.root, &listen_a, &["--share"], &[]);
    let fork_1 = base.join("fork-copy-1");
    let fork_2 = base.join("fork-copy-2");
    let b = operator_site(base, "B");
    let url = |c: &str| format!("http://{listen_a}/bundle/v1/{c}");
    b.ok(
        T0,
        &[
            "follow",
            "add",
            "--trust",
            &s(&ref_demo),
            "--source",
            &url("demo"),
            "--source",
            &s(&fork_1),
            "--source",
            &s(&fork_2),
            "--name",
            "demo",
            "--as",
            "op",
        ],
    );
    b.ok(T0, &["follow", "add", "--trust", &s(&ref_other), "--source", &url("other"), "--name", "other", "--as", "op"]);
    let first = b.ok(T0, &["follow", "sync"]);
    assert_eq!(result(&first, "demo")["report"]["outcome"], "updated", "{first}");
    assert_eq!(result(&first, "other")["report"]["outcome"], "updated", "{first}");
    log.step(T0, "B", "follows demo (three sources) and other from A", json!({}));

    // Equivocation: a copy of the founding workspace, with the same curator key, publishes a
    // different release 2. Two sources carry that version, one carries A's: no vote decides.
    drop(node_a);
    let fork = Site { name: "A-fork", root: base.join("a-fork") };
    copy_dir(&a.root, &fork.root);
    let lamp = a.edition("demo", "Lamp");
    let shelf = a.edition("demo", "Shelf");
    a.ok(T20, &["withdraw", &lamp, "--reason-code", "RIGHTS_WITHDRAWN", "--as", "curator-a"]);
    a.ok(T20, &["release", "create", "--collection", "demo", "--as", "curator-a"]);
    let other_river = a.edition("other", "River");
    a.ok(T20, &["withdraw", &other_river, "--reason-code", "RIGHTS_WITHDRAWN", "--as", "curator-a"]);
    a.ok(T20, &["release", "create", "--collection", "other", "--as", "curator-a"]);
    fork.ok(T20, &["withdraw", &shelf, "--reason-code", "RIGHTS_WITHDRAWN", "--as", "curator-a"]);
    fork.ok(T20, &["release", "create", "--collection", "demo", "--as", "curator-a"]);
    fork.ok(T20, &["export", "--collection", "demo", "--output", &s(&fork_1)]);
    copy_dir(&fork_1, &fork_2);
    let digest = |root: &Path| {
        four_eve_core::digest::Sha256Digest::of_bytes(&std::fs::read(root.join("releases").join("2").join("release.json")).expect("manifest")).hex().to_owned()
    };
    let version_a = digest(&a.root.join("collections").join("demo"));
    let version_fork = digest(&fork_1);
    assert_ne!(version_a, version_fork);
    let node_a = start_on(&a.root, &listen_a, &["--share"], &[]);
    log.step(T20, "A, A-fork", "two different releases 2 signed by the same curator key", json!({"a": version_a, "fork": version_fork}));

    let frozen = b.expect(T20, 6, &["follow", "sync"]);
    let demo = result(&frozen, "demo");
    assert_eq!(demo["report"]["outcome"], "frozen", "{frozen}");
    assert_eq!(demo["state"], "frozen");
    let conflict = &demo["report"]["conflict"];
    assert_eq!(conflict["code"], "SIGNATURE_CONFLICT", "one key signed both versions: {conflict}");
    assert_eq!(conflict["sequence"], 2);
    let versions: Vec<&str> = conflict["versions"].as_array().expect("versions").iter().map(|v| v["sha256"].as_str().expect("sha")).collect();
    assert!(versions.contains(&version_a.as_str()) && versions.contains(&version_fork.as_str()));
    let evidence = PathBuf::from(demo["evidence"].as_str().expect("evidence"));
    for v in [&version_a, &version_fork] {
        assert!(evidence.join(v).join("releases").join("2").join("release.json").is_file(), "both versions are kept exactly as received");
    }
    assert!(evidence.join("conflict.json").is_file());
    assert_eq!(demo["report"]["active"]["sequence"], 1, "the last release before the conflict stays in use");
    verify_both(&b, &b.mirror("demo"), &ref_demo);
    let other = result(&frozen, "other");
    assert_eq!(other["report"]["outcome"], "updated", "an unrelated feed continues: {frozen}");
    assert_eq!(other["report"]["active"]["sequence"], 2);
    log.step(T20, "B", "demo frozen with evidence; other continues", json!({"conflict": conflict, "evidence": evidence, "other": other["report"]["active"]}));

    // A paused feed is not contacted; a quota smaller than the release keeps it from being fetched.
    b.ok(T20, &["follow", "pause", "other", "--as", "op"]);
    let paused = b.expect(T20, 6, &["follow", "sync"]);
    assert_eq!(result(&paused, "other")["report"]["outcome"], "paused");
    b.expect(T20, 6, &["follow", "pause", "demo", "--as", "op"]);
    b.ok(T20, &["follow", "resume", "other", "--as", "op"]);
    let small = operator_site(base, "Q");
    let limited = small.expect(
        T20,
        4,
        &["follow", "add", "--trust", &s(&ref_other), "--source", &url("other"), "--name", "other", "--quota-bytes", "10", "--as", "op", "--sync"],
    );
    assert!(limited["sync"][0]["report"]["findings"].as_array().expect("findings").iter().any(|f| f["code"] == "QUOTA_EXCEEDED"), "{limited}");
    assert!(!small.mirror("other").join("objects").exists(), "nothing is fetched beyond the quota");

    let again = b.expect(T20, 6, &["follow", "sync"]);
    assert!(result(&again, "demo")["report"]["findings"].as_array().expect("findings").iter().any(|f| f["code"] == "FEED_FROZEN"));
    assert_eq!(result(&again, "other")["report"]["outcome"], "up_to_date");
    b.ok(T20, &["identity", "create", "visitor", "--role", "auditor"]);
    b.expect(T20, 5, &["follow", "resolve", "demo", "--accept", &version_a, "--reason-code", "CONFIRMED_WITH_CURATORS", "--as", "visitor"]);
    b.expect(T20, 2, &["follow", "resolve", "demo", "--accept", &"0".repeat(64), "--reason-code", "CONFIRMED_WITH_CURATORS", "--as", "op"]);

    // After confirming with the curators through another channel, the operator accepts A's version.
    let resolved = b.ok(T20, &["follow", "resolve", "demo", "--accept", &version_a, "--reason-code", "CONFIRMED_WITH_CURATORS", "--as", "op"]);
    assert_eq!(resolved["state"], "following");
    let after = b.ok(T20, &["follow", "sync", "demo"]);
    let report = &result(&after, "demo")["report"];
    assert_eq!(report["outcome"], "updated", "{after}");
    assert_eq!(report["active"]["sha256"], version_a.as_str(), "the accepted version, not the one more sources carry");
    verify_both(&b, &b.mirror("demo"), &ref_demo);
    let events = b.events(T20);
    assert!(events.iter().any(|e| e["kind"] == "feed.frozen" && e["outcome"] == "SIGNATURE_CONFLICT"));
    assert!(events.iter().any(|e| e["kind"] == "feed.resolved" && e["actor"] == "op"));
    log.step(T20, "B", "resolved by the operator after review; A's version in use", json!({"active": report["active"]}));
    drop(node_a);
}

#[test]
fn a15_an_institution_disappears_and_the_others_keep_reading_verifying_and_publishing() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let mut log = DrillLog::new("a15-institution-loss");
    let a = publisher(base);
    let reference = base.join("reference-demo");
    a.ok(T0, &["trust", "export", "--collection", "demo", "--output", &s(&reference)]);
    let lamp = a.edition("demo", "Lamp");
    let node_a = start_on(&a.root, "127.0.0.1:0", &["--share"], &[]);
    let b = operator_site(base, "B");
    let synced = b.ok(
        T0,
        &["follow", "add", "--trust", &s(&reference), "--source", &format!("http://{}/bundle/v1/demo", node_a.addr), "--name", "demo", "--as", "op", "--sync"],
    );
    assert_eq!(synced["sync"][0]["report"]["outcome"], "updated");
    log.step(T0, "B", "mirrors demo from A", json!({}));

    // The institution behind A disappears: its node, workspace, keys and identities.
    drop(node_a);
    std::fs::remove_dir_all(&a.root).expect("remove A");
    let lost = b.expect(T1, 10, &["follow", "sync"]);
    assert_eq!(result(&lost, "demo")["report"]["outcome"], "unreachable");
    verify_both(&b, &b.mirror("demo"), &reference);
    let node_b = start_on(&b.root, "127.0.0.1:0", &["--share"], &[]);
    assert_eq!(get(&node_b, &format!("/api/v1/catalogs/demo/editions/{lamp}")).status, 200, "readers keep reading at B");
    log.step(T1, "B", "A is gone; B still verifies (two verifiers) and serves readers", json!({}));

    // Permitted publishing continues as a clearly identified successor with its own keys.
    b.ok(T1, &["identity", "create", "carol", "--role", "curator"]);
    b.ok(T1, &["identity", "create", "dan", "--role", "rights-reviewer"]);
    let statement = "Carol continues the fixture collection after its institution closed; agreed by the remaining custodians.";
    let summary = b.ok(
        T1,
        &[
            "collection",
            "succeed",
            "demo-continued",
            "--from",
            &s(&b.mirror("demo")),
            "--trust",
            &s(&reference),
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
        ],
    );
    assert_eq!(summary["staged"], 3, "{summary}");
    for item in b.ok(T1, &["review", "list", "--collection", "demo-continued"]).as_array().expect("items") {
        b.ok(T1, &["review", "approve", item["item_id"].as_str().expect("id"), "--as", "dan", "--reason", "Rights re-confirmed for the successor"]);
    }
    b.ok(T1, &["release", "create", "--collection", "demo-continued", "--as", "carol"]);
    let successor_ref = base.join("reference-continued");
    b.ok(T1, &["trust", "export", "--collection", "demo-continued", "--output", &s(&successor_ref)]);
    wait_for_release(&node_b, "demo-continued", 1);
    log.step(T1, "B", "successor collection published from the verified mirror", json!({"successor_of": summary["successor_of"]}));

    // A reader node never switches to the successor implicitly.
    let c = operator_site(base, "C");
    let view = |name: &str| format!("http://{}/bundle/v1/{name}", node_b.addr);
    let old = c.ok(
        T1,
        &["follow", "add", "--trust", &s(&reference), "--source", &view("demo-continued"), "--source", &view("demo"), "--name", "demo", "--as", "op", "--sync"],
    );
    let report = &old["sync"][0]["report"];
    assert_eq!(report["outcome"], "updated", "{old}");
    assert_eq!(report["collection_id"], summary["successor_of"]["collection_id"], "the predecessor's reference keeps the predecessor");
    assert!(
        report["findings"].as_array().expect("findings").iter().any(|f| f["code"] == "SOURCE_INVALID"),
        "the successor's releases are refused under the old reference: {report}"
    );
    let new = c.ok(T1, &["follow", "add", "--trust", &s(&successor_ref), "--source", &view("demo-continued"), "--name", "continued", "--as", "op", "--sync"]);
    assert_eq!(new["sync"][0]["report"]["outcome"], "updated", "{new}");
    verify_both(&c, &c.mirror("continued"), &successor_ref);
    let (code, report, _) = c.exec(Some(T1), &["verify", &s(&c.mirror("continued")), "--trust", &s(&reference)]);
    assert_eq!(code, 3, "the old reference does not authenticate the successor: {report}");
    log.step(T1, "C", "follows the successor only after choosing its new reference", json!({"successor": new["feed"]["collection_id"]}));
}

/// A follower that cannot verify a collection's new keys keeps serving the release it verified
/// and tells its readers why, until its operator obtains the new reference (UX-10).
#[test]
fn readers_of_a_copy_held_back_by_new_keys_are_told_why_until_its_operator_trusts_them() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let a = publisher(base);
    let reference = base.join("reference-demo");
    a.ok(T0, &["trust", "export", "--collection", "demo", "--output", &s(&reference)]);
    let node_a = start_on(&a.root, "127.0.0.1:0", &["--share"], &[("FOUR_EVE_SIMULATED_TIME", T0)]);
    let b = operator_site(base, "B");
    let source = format!("http://{}/bundle/v1/demo", node_a.addr);
    b.ok(T0, &["follow", "add", "--trust", &s(&reference), "--source", &source, "--name", "demo", "--as", "op", "--sync"]);
    let node_b = start_on(&b.root, "127.0.0.1:0", &[], &[("FOUR_EVE_SIMULATED_TIME", T0)]);
    let follow = |node: &Node| get(node, "/api/v1/catalogs/demo/trust").json()["follow"].clone();
    let shown = follow(&node_b);
    assert_eq!((&shown["state"], &shown["active"]), (&json!("following"), &json!(1)), "{shown}");
    assert!(follow(&node_a).is_null(), "a collection published on a node is not a followed copy there");

    // A planned handoff: the transition release, co-signed by the outgoing key, verifies under B's reference.
    a.ok(T1, &["identity", "create", "curator-c", "--role", "curator"]);
    a.ok(T1, &["collection", "handoff", "demo", "--to", "curator-c", "--as", "curator-a"]);
    wait_for_release(&node_a, "demo", 2);
    assert_eq!(result(&b.ok(T1, &["follow", "sync"]), "demo")["report"]["outcome"], "updated");
    // The next release carries only the new key: B keeps release 2 and says why.
    a.ok(T20, &["release", "create", "--collection", "demo", "--as", "curator-c"]);
    wait_for_release(&node_a, "demo", 3);
    let (code, held, _) = b.exec(Some(T20), &["follow", "sync"]);
    assert_ne!(code, 0, "{held}");
    assert_eq!(result(&held, "demo")["report"]["outcome"], "needs_trust", "{held}");
    wait_for_release(&node_b, "demo", 2);
    let shown = follow(&node_b);
    assert_eq!((&shown["state"], &shown["active"]), (&json!("needs_trust"), &json!(2)), "{shown}");
    assert!(!shown.to_string().contains(&node_a.addr.to_string()), "readers never learn where the copy comes from: {shown}");

    // The operator obtains the new reference through another channel; B follows again.
    let renewed = base.join("reference-demo-c");
    a.ok(T20, &["trust", "export", "--collection", "demo", "--output", &s(&renewed)]);
    b.ok(T20, &["follow", "trust", "demo", "--trust", &s(&renewed), "--as", "op"]);
    assert_eq!(result(&b.ok(T20, &["follow", "sync"]), "demo")["report"]["outcome"], "updated");
    let shown = follow(&node_b);
    assert_eq!((&shown["state"], &shown["active"]), (&json!("following"), &json!(3)), "{shown}");
}

fn placement_of<'a>(status: &'a Value, name: &str) -> &'a Value {
    status["collections"].as_array().expect("collections").iter().find(|c| c["name"] == name).expect("collection placement")
}

fn copy_state<'a>(placement: &'a Value, holder: &str) -> &'a str {
    placement["copies"].as_array().expect("copies").iter().find(|c| c["holder"] == holder).and_then(|c| c["state"].as_str()).unwrap_or("absent")
}

#[test]
fn a07_losing_a_provider_that_hosts_two_nodes_reports_correlated_loss_and_remaining_coverage() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let mut log = DrillLog::new("a07-correlated-loss");
    let a = publisher(base);
    a.ok(T0, &["identity", "create", "op-a", "--role", "operator"]);
    let reference = base.join("reference-demo");
    a.ok(T0, &["trust", "export", "--collection", "demo", "--output", &s(&reference)]);
    a.ok(T0, &["export", "--collection", "demo", "--output", &s(&base.join("usb-a")), "--label", "USB A"]);
    let node_a = start_on(&a.root, "127.0.0.1:0", &["--share"], &[]);
    let view_a = format!("http://{}/bundle/v1", node_a.addr);
    a.ok(T0, &["node", "init", "--operator", "Archive A", "--domain", "provider=selfhosted-a", "--domain", "site=a-1", "--url", &view_a, "--as", "op-a"]);

    // Two logical nodes run by different archives at one provider.
    let mut peers: Vec<(Site, Node, String)> = Vec::new();
    for (name, operator, site) in [("B", "Archive B", "cloudco-1"), ("C", "Archive C", "cloudco-2")] {
        let node_site = operator_site(base, name);
        node_site.ok(T0, &["follow", "add", "--trust", &s(&reference), "--source", &format!("{view_a}/demo"), "--name", "demo", "--as", "op", "--sync"]);
        let node = start_on(&node_site.root, "127.0.0.1:0", &["--share"], &[]);
        let declared = node_site.ok(
            T0,
            &[
                "node",
                "init",
                "--operator",
                operator,
                "--domain",
                "provider=cloudco",
                "--domain",
                &format!("site={site}"),
                "--url",
                &format!("http://{}/bundle/v1", node.addr),
                "--as",
                "op",
            ],
        );
        let card = base.join(format!("card-{name}.json"));
        node_site.ok(T0, &["node", "card", "--output", &s(&card)]);
        a.ok(T0, &["peer", "add", &s(&card), "--as", "op-a"]);
        let id = declared["card"]["node_id"].as_str().expect("node id").to_owned();
        peers.push((node_site, node, id));
    }
    let (b_id, c_id) = (peers[0].2.clone(), peers[1].2.clone());
    log.step(T0, "A", "pinned B and C (both declare provider cloudco) from their cards", json!({"b": b_id, "c": c_id}));

    let checked = a.ok(T0, &["placement", "check", "--sample", "2"]);
    let demo = placement_of(&checked, "demo");
    assert_eq!(demo["status"], "healthy", "{demo}");
    assert_eq!(demo["verified_copies"], 4, "this node, its offline medium, B and C: {demo}");
    assert_eq!(demo["independent_operators"], 3);
    assert_eq!(copy_state(demo, &b_id), "sampled");
    assert_eq!(copy_state(demo, "this node"), "fully_verified");
    assert_eq!(copy_state(demo, "medium:USB A"), "fully_verified");
    log.step(T0, "A", "placement checked: healthy with four verified copies", json!({"copies": demo["copies"]}));
    // Repairs across nodes: the collection held only here comes first; the healthy one needs nothing.
    let plan = a.ok(T0, &["placement", "plan"]);
    let order: Vec<&str> = plan["collections"].as_array().expect("plan").iter().map(|p| p["name"].as_str().expect("name")).collect();
    assert_eq!(order, ["other", "demo"], "{plan}");
    assert!(plan["collections"][0]["verified_copies"].as_u64().expect("copies") <= 1, "{plan}");
    assert!(!plan["collections"][0]["actions"].as_array().expect("actions").is_empty(), "{plan}");
    assert_eq!(plan["collections"][1]["actions"], json!([]), "a healthy collection needs nothing: {plan}");

    let loss = a.ok(T0, &["placement", "loss", "--domain", "provider", "--value", "cloudco"]);
    let scenario = &loss["scenarios"][0];
    assert_eq!(scenario["copies_removed"].as_array().expect("removed").len(), 2, "{loss}");
    let outcome = scenario["collections"].as_array().expect("collections").iter().find(|c| c["name"] == "demo").expect("demo");
    assert_eq!(outcome["verified_after"], 2);
    assert_eq!(outcome["objects"]["recoverable"], outcome["objects"]["total"]);
    assert_eq!(outcome["works"]["recoverable"], 3);
    assert_eq!(outcome["status_after"], "critical", "what remains is under one administration: {outcome}");
    let admin = a.ok(T0, &["placement", "loss", "--domain", "administration", "--value", "Archive A"]);
    let outcome = admin["scenarios"][0]["collections"].as_array().expect("collections").iter().find(|c| c["name"] == "demo").expect("demo");
    assert_eq!(outcome["status_after"], "critical", "B and C share their provider: {outcome}");
    assert_eq!(outcome["objects"]["recoverable"], outcome["objects"]["total"]);
    log.step(
        T0,
        "A",
        "correlated loss measured: losing cloudco leaves 2 copies under one administration",
        json!({"provider": scenario, "administration": admin["scenarios"][0]}),
    );

    // A damaged byte at B is found by reading B's copy in full, and B repairs from A.
    let lamp = fixture_hex("lamp.txt");
    let damaged = object(&peers[0].0.mirror("demo"), &lamp);
    let mut bytes = std::fs::read(&damaged).expect("read");
    bytes[2] ^= 0x20;
    std::fs::write(&damaged, &bytes).expect("damage");
    let full = a.ok(T0, &["placement", "check", "--full"]);
    let demo = placement_of(&full, "demo");
    assert_eq!(copy_state(demo, &b_id), "corrupt", "{demo}");
    assert_eq!(copy_state(demo, &c_id), "witnessed");
    assert_eq!(demo["status"], "below_target", "{demo}");
    peers[0].0.expect(T0, 3, &["audit", "--collection", "demo"]);
    // B pins A, then repairs only from A, as the spec's `4eve sync --peer <node>` does.
    let card_a = base.join("card-A.json");
    a.ok(T0, &["node", "card", "--output", &s(&card_a)]);
    peers[0].0.ok(T0, &["peer", "add", &s(&card_a), "--as", "op"]);
    let planned = peers[0].0.ok(T0, &["sync", "--peer", "Archive A", "--collection", "demo", "--dry-run"]);
    assert_eq!(result(&planned, "demo")["report"]["pending_files"], 1, "only the quarantined object is missing: {planned}");
    peers[0].0.expect(T0, 11, &["sync", "--peer", "Archive Z", "--collection", "demo"]);
    let repaired = peers[0].0.ok(T0, &["sync", "--peer", "Archive A", "--collection", "demo"]);
    assert_eq!(result(&repaired, "demo")["report"]["outcome"], "repaired", "{repaired}");
    let full = a.ok(T0, &["placement", "check", "--full"]);
    assert_eq!(copy_state(placement_of(&full, "demo"), &b_id), "witnessed");
    log.step(T0, "A, B", "damage at B detected by a full read, quarantined and repaired from A", json!({}));

    // The provider fails: both logical nodes disappear at once.
    let (b, c) = (peers.remove(0), peers.remove(0));
    drop(b.1);
    drop(c.1);
    let after = a.ok(T1, &["placement", "check"]);
    let demo = placement_of(&after, "demo");
    assert_eq!(copy_state(demo, &b_id), "inaccessible", "unreachable is unknown, not lost: {demo}");
    assert_eq!(copy_state(demo, &c_id), "inaccessible");
    assert_eq!(demo["status"], "critical", "{demo}");
    assert_eq!(demo["verified_copies"], 2);
    assert_eq!(demo["independent_operators"], 1);
    assert!(demo["reasons"].as_array().expect("reasons").iter().any(|r| r.as_str().is_some_and(|r| r.contains("one administration"))), "{demo}");
    assert!(
        demo["findings"].as_array().expect("findings").iter().any(|f| f["code"] == "one_administration" && f["values"]["operator"] == "Archive A"),
        "the same reason as a code, for interfaces in other languages: {demo}"
    );
    let health = get(&node_a, "/api/v1/health").json();
    assert_eq!(health["placement"]["critical"], 1, "{health}");
    assert_eq!(health["placement"]["peers"], 2);
    assert!(!health.to_string().contains("cloudco") && !health.to_string().contains(&b_id), "public health holds counts only");
    log.step(T1, "A", "cloudco lost: B and C inaccessible; demo critical with 2 verified copies at one operator", json!({"reasons": demo["reasons"]}));
    let plan = a.ok(T1, &["placement", "plan", "--collection", "demo"]);
    let ranked = &plan["collections"][0];
    assert_eq!(ranked["rank"], 2, "the collection held only here still comes first: {plan}");
    let worst = &ranked["worst_single_loss"];
    assert_eq!((&worst["domain"], &worst["value"], &worst["verified_after"]), (&json!("administration"), &json!("Archive A"), &json!(0)), "{ranked}");
    let has = |action: &str, text: &str| {
        ranked["actions"].as_array().expect("actions").iter().any(|a| a["action"] == action && a["detail"].as_str().is_some_and(|d| d.contains(text)))
    };
    assert!(has("reach", &b_id) && has("reach", &c_id), "B and C are unknown, not lost: {ranked}");
    assert!(has("add_independent_copy", "administration=Archive A"), "{ranked}");
    let steps = |code: &str| ranked["actions"].as_array().expect("actions").iter().filter(|a| a["step"] == code).cloned().collect::<Vec<Value>>();
    assert!(steps("unreachable").iter().any(|a| a["values"] == json!({"holder": b_id, "operator": "Archive B"}) && a["command"].is_null()), "{ranked}");
    assert!(
        steps("single_loss")
            .iter()
            .any(|a| a["values"] == json!({"domain": "administration", "value": "Archive A"}) && a["command"] == "4eve trust export --collection demo"),
        "{ranked}"
    );
    log.step(T1, "A", "repair plan: demo needs a copy outside Archive A; B and C need reaching", json!({"plan": plan}));

    // Independence comes back with a copy at another operator and provider.
    let d = operator_site(base, "D");
    d.ok(T1, &["follow", "add", "--trust", &s(&reference), "--source", &format!("{view_a}/demo"), "--name", "demo", "--as", "op", "--sync"]);
    let node_d = start_on(&d.root, "127.0.0.1:0", &["--share"], &[]);
    d.ok(
        T1,
        &[
            "node",
            "init",
            "--operator",
            "Archive D",
            "--domain",
            "provider=otherhost",
            "--domain",
            "site=d-1",
            "--url",
            &format!("http://{}/bundle/v1", node_d.addr),
            "--as",
            "op",
        ],
    );
    let card = base.join("card-D.json");
    d.ok(T1, &["node", "card", "--output", &s(&card)]);
    a.ok(T1, &["peer", "add", &s(&card), "--as", "op-a"]);
    let recovered = a.ok(T1, &["placement", "check", "--sample", "2"]);
    let demo = placement_of(&recovered, "demo");
    assert_eq!(demo["status"], "below_target", "two independent operators, three wanted: {demo}");
    assert_eq!(demo["independent_operators"], 2);
    log.step(T1, "A", "a new copy at another provider: below target instead of critical", json!({"reasons": demo["reasons"]}));
    let plan = a.ok(T1, &["placement", "plan", "--collection", "demo"]);
    let actions = plan["collections"][0]["actions"].as_array().expect("actions");
    assert!(actions.iter().all(|a| a["action"] != "add_copy"), "three verified copies meet the copy target: {plan}");
    assert!(
        actions.iter().any(|a| a["action"] == "add_independent_copy" && a["detail"].as_str().is_some_and(|d| d.contains("1 more independent operator"))),
        "{plan}"
    );
    drop(node_d);
    drop(node_a);
    drop(b.0);
    drop(c.0);
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("mkdir");
    for entry in std::fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else if entry.file_name() != "workspace.lock" {
            std::fs::copy(entry.path(), &target).expect("copy");
        }
    }
}
