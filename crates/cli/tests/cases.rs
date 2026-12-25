//! Rights cases and immediate restrictions (M3). Withdrawals and interim restrictions take
//! effect at once for node search, listings and content, CLI search and exports; reader reports
//! open cases; decisions are reasoned and visible to the reporter through a token; a review needs
//! a second reviewer and is the only way to reinstate a withdrawal; private case data is erasable.

mod support;

use assert_cmd::Command;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use support::{Node, get, request, start};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

fn run(args: &[&str], time: Option<&str>) -> (i32, Value, String) {
    let mut c = Command::cargo_bin("4eve").expect("binary");
    c.args(args).env_remove("FOUR_EVE_ROOT").env_remove("FOUR_EVE_SIMULATED_TIME");
    if let Some(t) = time {
        c.env("FOUR_EVE_SIMULATED_TIME", t);
    }
    let out = c.output().expect("run");
    (out.status.code().unwrap_or(-1), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned())
}

struct Lib {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
}

impl Lib {
    fn exec(&self, args: &[&str]) -> (i32, Value, String) {
        let r = s(&self.root);
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        all.extend(["--root", r.as_str()]);
        run(&all, None)
    }
    fn ok(&self, args: &[&str]) -> Value {
        let (code, json, err) = self.exec(args);
        assert_eq!(code, 0, "{args:?} failed: {err} {json}");
        json
    }
    fn code(&self, args: &[&str]) -> i32 {
        self.exec(args).0
    }
    fn item(&self, title: &str) -> Value {
        self.ok(&["review", "list", "--collection", "demo"]).as_array().expect("items").iter().find(|i| i["title"] == title).cloned().expect("item")
    }
    fn edition(&self, title: &str) -> String {
        self.item(title)["edition_id"].as_str().expect("edition").to_owned()
    }
    fn collection_id(&self) -> String {
        self.ok(&["collection", "list"]).as_array().expect("list")[0]["collection_id"].as_str().expect("id").to_owned()
    }
    /// The releases recorded in a case as carrying its outcomes: (effect, release sequence).
    fn published(&self, case: &str) -> Vec<(String, u64)> {
        self.ok(&["case", "show", case])["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .filter(|e| e["kind"] == "published")
            .map(|e| (e["detail"]["effect"].as_str().expect("effect").to_owned(), e["detail"]["release"]["sequence"].as_u64().expect("sequence")))
            .collect()
    }
}

/// The recovery fixture released once in a collection with two assigned reviewers.
fn provision() -> Lib {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path().to_path_buf();
    let lib = Lib { root: base.join("library"), base, _tmp: tmp };
    lib.ok(&["init", "--demo"]);
    for (name, role) in
        [("curator-a", "curator"), ("reviewer-b", "rights-reviewer"), ("reviewer-c", "rights-reviewer"), ("outsider", "rights-reviewer"), ("aud", "auditor")]
    {
        lib.ok(&["identity", "create", name, "--role", role]);
    }
    lib.ok(&["collection", "create", "demo", "--title", "Case fixture", "--curator", "curator-a", "--reviewer", "reviewer-b", "--separation-of-duties"]);
    assert_eq!(
        lib.code(&["collection", "reviewers", "demo", "--reviewer", "reviewer-b", "--reviewer", "aud", "--as", "curator-a"]),
        5,
        "reviewers need the role"
    );
    assert_eq!(lib.code(&["collection", "reviewers", "demo", "--reviewer", "reviewer-c", "--as", "reviewer-b"]), 5, "curators assign reviewers");
    lib.ok(&["collection", "reviewers", "demo", "--reviewer", "reviewer-b", "--reviewer", "reviewer-c", "--as", "curator-a"]);
    let fixture = s(&repo().join("fixtures").join("recovery"));
    lib.ok(&["import", &fixture, "--collection", "demo", "--stage", "--as", "curator-a"]);
    for item in lib.ok(&["review", "list", "--collection", "demo"]).as_array().expect("items") {
        lib.ok(&["review", "approve", item["item_id"].as_str().expect("id"), "--as", "reviewer-b", "--reason", "Test-only permission confirmed"]);
    }
    lib.ok(&["release", "create", "--collection", "demo", "--as", "curator-a"]);
    lib
}

fn search_total(node: &Node, query: &str) -> u64 {
    let r = request(node, "POST", "/api/v1/catalogs/demo/search", &[], Some(&json!({ "query": query }).to_string())).json();
    r["total_editions"].as_u64().expect("total")
}

fn object_in(bundle: &Path, name: &str) -> PathBuf {
    let bytes = std::fs::read(repo().join("fixtures").join("recovery").join(name)).expect("fixture");
    let hex = four_eve_core::digest::Sha256Digest::of_bytes(&bytes).hex().to_owned();
    bundle.join("objects").join("sha256").join(&hex[..2]).join(hex)
}

#[test]
fn restrictions_apply_at_once_and_exports_wait_for_a_release() {
    let lib = provision();
    let (river, lamp) = (lib.edition("River"), lib.edition("Lamp"));
    let node = start(&lib.root, &[]);
    assert_eq!(search_total(&node, "river"), 1);
    let lamp_art = get(&node, &format!("/api/v1/catalogs/demo/editions/{lamp}")).json()["artifacts"][0]["id"].as_str().expect("artifact").to_owned();

    lib.ok(&["withdraw", &river, "--reason-code", "RIGHTS_WITHDRAWN", "--as", "curator-a"]);
    assert_eq!(search_total(&node, "river"), 0, "a withdrawal leaves node search at once, before any release");
    let gone = get(&node, &format!("/api/v1/catalogs/demo/editions/{river}"));
    assert_eq!((gone.status, gone.json()["code"].clone()), (410, json!("WITHDRAWN")));
    assert_eq!(get(&node, "/api/v1/catalogs/demo").json()["counts"]["editions"], 2);
    assert_eq!(lib.ok(&["search", "river", "--collection", "demo"])["total_editions"], 0, "and CLI search");
    let export = lib.base.join("export");
    let (code, _, err) = lib.exec(&["export", "--collection", "demo", "--output", &s(&export)]);
    assert_eq!(code, 5, "{err}");
    assert!(err.contains("RESTRICTIONS_UNPUBLISHED"), "{err}");
    assert!(!export.exists(), "nothing is exported while the release still holds withdrawn bytes");

    let case = lib.ok(&[
        "case",
        "open",
        "--collection",
        "demo",
        "--target",
        &lamp,
        "--kind",
        "rights",
        "--summary",
        "The rights holder says the permission letter was revoked",
        "--interim",
        "--as",
        "curator-a",
    ]);
    let case_id = case["case_id"].as_str().expect("case").to_owned();
    assert_eq!(case["restriction"], "disputed");
    let disputed = get(&node, &format!("/api/v1/catalogs/demo/editions/{lamp}"));
    assert_eq!((disputed.status, disputed.json()["code"].clone()), (403, json!("RIGHTS_DISPUTED")));
    assert_eq!(get(&node, &format!("/api/v1/catalogs/demo/artifacts/{lamp_art}/content")).status, 404, "no content while disputed");
    assert_eq!(search_total(&node, "lamp"), 0);
    drop(node);

    let r2 = lib.ok(&["release", "create", "--collection", "demo", "--as", "curator-a"]);
    assert_eq!(r2["withdrawn"], 1);
    assert!(r2["not_listed"].as_array().expect("not listed").iter().any(|f| f["subject"] == lamp.as_str()), "a disputed edition is not released");
    assert_eq!(lib.published(&case_id), vec![("restriction".to_owned(), 2)], "the case records the release that carries its restriction");
    lib.ok(&["export", "--collection", "demo", "--output", &s(&export)]);
    let trust = lib.base.join("trust");
    lib.ok(&["trust", "export", "--collection", "demo", "--output", &s(&trust)]);
    let (code, _, err) = run(&["--json", "verify", &s(&export), "--trust", &s(&trust)], None);
    assert_eq!(code, 0, "{err}");
    assert!(!object_in(&export, "river.txt").exists() && !object_in(&export, "lamp.txt").exists(), "restricted bytes are not redistributed");

    let decide = |actor: &str| {
        lib.exec(&["case", "decide", &case_id, "--outcome", "rejected", "--reason", "The permission letter on file is still valid.", "--as", actor])
    };
    assert_eq!(decide("curator-a").0, 5, "curators do not decide cases");
    assert_eq!(decide("outsider").0, 5, "only reviewers assigned to the collection decide");
    assert_eq!(decide("reviewer-b").0, 0);
    let r3 = lib.ok(&["release", "create", "--collection", "demo", "--as", "curator-a"]);
    assert_eq!(r3["editions"], 2, "the rejected concern lifts the restriction; the next release lists Lamp again");
    assert_eq!(lib.published(&case_id), vec![("restriction".to_owned(), 2)], "a decision without action leaves nothing more to publish");
    let node = start(&lib.root, &[]);
    assert_eq!(get(&node, &format!("/api/v1/catalogs/demo/editions/{lamp}")).status, 200);
    assert_eq!(get(&node, &format!("/api/v1/catalogs/demo/editions/{river}")).status, 410, "withdrawn in a signed release");
}

#[test]
fn reader_report_reasoned_decision_second_reviewer_and_erasure() {
    let lib = provision();
    let shelf = lib.edition("Shelf");
    let token = "rdr-0123456789abcdefghijklmnopqrstuv";
    let report = lib.base.join("report.json");
    let body = json!({"schema": "4eve.case-report/1", "request": "report", "token": token, "kind": "correction", "collection_id": lib.collection_id(),
        "edition_id": shelf, "description": "The title page reads Shelf, revised.", "evidence": "Photo of the title page", "contact": "reader-contact-secret"});
    std::fs::write(&report, body.to_string()).expect("report");
    let case = lib.ok(&["case", "open", "--collection", "demo", "--from-report", &s(&report), "--as", "curator-a"]);
    let id = case["case_id"].as_str().expect("case").to_owned();
    assert_eq!((case["tracking"].clone(), case["kind"].clone(), case["reporter"].clone()), (json!(true), json!("correction"), json!("reader-contact-secret")));
    assert!(case["summary"].as_str().expect("summary").contains("Photo of the title page"));
    assert_eq!(lib.code(&["case", "open", "--collection", "demo", "--from-report", &s(&report), "--as", "curator-a"]), 12, "a report is registered once");
    let other = lib.base.join("other.json");
    let mut wrong = body.clone();
    wrong["collection_id"] = json!("col_aaaaaaaaaaaaaaaaaaaaaaaaaa");
    wrong["token"] = json!("rdr-zzzzzzzzzzzzzzzzzzzzzzzzzzzzzz");
    std::fs::write(&other, wrong.to_string()).expect("other");
    assert_eq!(lib.code(&["case", "open", "--collection", "demo", "--from-report", &s(&other), "--as", "curator-a"]), 12);
    let open_as = |actor: &str, target: &str| {
        lib.code(&["case", "open", "--collection", "demo", "--target", target, "--kind", "rights", "--summary", "x", "--as", actor])
    };
    assert_eq!(open_as("aud", &shelf), 5);
    assert_eq!(open_as("outsider", &shelf), 5, "a reviewer not assigned to the collection");
    assert_eq!(open_as("curator-a", "edn_aaaaaaaaaaaaaaaaaaaaaaaaaa"), 11);

    let node = start(&lib.root, &[]);
    let status = |t: &str| request(&node, "POST", "/api/v1/case-status", &[], Some(&json!({ "token": t }).to_string()));
    let st = status(token);
    assert_eq!((st.status, st.json()["state"].clone(), st.json()["decisions"].clone()), (200, json!("open"), json!([])));
    assert_eq!(status("unknown-token-000000000000000000").status, 404);
    assert_eq!(status("bad").status, 400);
    assert_eq!(request(&node, "POST", "/api/v1/case-status", &[("Origin", "http://evil.example")], Some(&json!({ "token": token }).to_string())).status, 403);

    let decision =
        ["--outcome", "upheld", "--action", "correct", "--field", "title", "--value", "Shelf, revised", "--summary", "Title corrected from the title page"];
    let decide = |actor: &str, extra: &[&str]| {
        let mut args = vec!["case", "decide", id.as_str()];
        args.extend_from_slice(&decision);
        args.extend(["--reason", "The title page confirms the reported title.", "--as", actor]);
        args.extend_from_slice(extra);
        lib.exec(&args)
    };
    assert_eq!(decide("curator-a", &[]).0, 5, "curators do not decide");
    let (code, decided, err) = decide("reviewer-b", &["--note", "private-note-secret"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(decided["state"], "decided");
    assert_eq!(lib.item("Shelf, revised")["state"], "approved", "the correction returns the edition to review before the next release");
    assert!(lib.published(&id).is_empty(), "nothing is published before a release");
    lib.ok(&["release", "create", "--collection", "demo", "--as", "curator-a"]);
    assert_eq!(lib.published(&id), vec![("correction".to_owned(), 2)], "release 2 carries the public correction note");
    let st = status(token);
    let public = st.json();
    assert_eq!(public["decisions"][0]["outcome"], "upheld");
    assert_eq!(public["decisions"][0]["reason"], "The title page confirms the reported title.");
    assert_eq!(public["review_possible"], true);
    let text = String::from_utf8_lossy(&st.body).into_owned();
    for secret in ["reader-contact-secret", "private-note-secret", "title page reads"] {
        assert!(!text.contains(secret), "the public status leaks {secret}");
    }

    let review = lib.base.join("review.json");
    std::fs::write(
        &review,
        json!({"schema": "4eve.case-report/1", "request": "review", "token": token, "case_id": id, "grounds": "The subtitle was also wrong."}).to_string(),
    )
    .expect("review");
    assert_eq!(lib.ok(&["case", "appeal", "--from-report", &s(&review), "--as", "curator-a"])["state"], "appealed");
    assert_eq!(status(token).json()["review_requested"], true);
    assert_eq!(lib.code(&["case", "appeal", &id, "--grounds", "again", "--as", "curator-a"]), 6, "one review per case");
    let (code, _, err) = lib.exec(&["case", "decide", &id, "--outcome", "upheld", "--reason", "x", "--as", "reviewer-b"]);
    assert_eq!(code, 5);
    assert!(err.contains("SEPARATION_OF_DUTIES_REQUIRED"), "{err}");
    lib.ok(&["case", "decide", &id, "--outcome", "partially-upheld", "--reason", "The subtitle is correct as printed.", "--as", "reviewer-c"]);
    let public = status(token).json();
    assert_eq!((public["decisions"][1]["stage"].clone(), public["review_possible"].clone()), (json!("review"), json!(false)));

    assert_eq!(lib.code(&["case", "ack", &id, "--partner", "mirror-node", "--as", "curator-a"]), 6, "nothing to acknowledge yet");
    lib.ok(&["case", "notify", &id, "--partner", "mirror-node", "--channel", "signed letter", "--as", "curator-a"]);
    assert_eq!(lib.ok(&["case", "show", &id])["pending_acknowledgments"], json!(["mirror-node"]));
    lib.ok(&["case", "ack", &id, "--partner", "mirror-node", "--as", "curator-a"]);
    assert_eq!(lib.code(&["case", "redact", &id, "--as", "curator-a"]), 6, "close before erasing");
    assert_eq!(lib.ok(&["case", "close", &id, "--as", "curator-a"])["pending_acknowledgments"], json!([]));
    let redacted = lib.ok(&["case", "redact", &id, "--as", "curator-a"]);
    assert_eq!((redacted["summary"].clone(), redacted["reporter"].clone()), (json!("[redacted]"), Value::Null));
    let file = redacted.to_string();
    for secret in ["reader-contact-secret", "private-note-secret", "subtitle was also", "Photo of the title page"] {
        assert!(!file.contains(secret), "redaction left {secret}");
    }
    assert_eq!(status(token).json()["decisions"].as_array().map(Vec::len), Some(2), "outcomes and public reasons remain");
    let events = lib.ok(&["events", "--limit", "500"]).to_string();
    for secret in ["reader-contact-secret", "private-note-secret", "title page reads", "subtitle"] {
        assert!(!events.contains(secret), "audit events carry private case text: {secret}");
    }
}

#[test]
fn a_withdrawal_is_reinstated_only_by_a_second_reviewer_on_review() {
    let lib = provision();
    let river = lib.edition("River");
    let item = lib.item("River")["item_id"].as_str().expect("item").to_owned();
    let case =
        lib.ok(&["case", "open", "--collection", "demo", "--target", &river, "--kind", "rights", "--summary", "Claimed infringement", "--as", "curator-a"]);
    let id = case["case_id"].as_str().expect("case").to_owned();
    let reinstate = |actor: &str| {
        lib.exec(&["case", "decide", &id, "--outcome", "rejected", "--action", "reinstate", "--reason", "A new permission letter covers it.", "--as", actor])
    };
    assert_eq!(reinstate("reviewer-b").0, 6, "nothing to reinstate in a first decision");
    lib.ok(&["case", "decide", &id, "--outcome", "upheld", "--action", "withdraw", "--reason", "The permission was revoked.", "--as", "reviewer-b"]);
    assert_eq!(lib.item("River")["state"], "withdrawn");
    assert_eq!(lib.code(&["review", "approve", &item, "--as", "reviewer-c", "--reason", "x"]), 6, "review approval never undoes a withdrawal");
    assert_eq!(lib.ok(&["release", "create", "--collection", "demo", "--as", "curator-a"])["withdrawn"], 1);
    assert_eq!(lib.published(&id), vec![("withdrawal".to_owned(), 2)]);
    lib.ok(&["case", "appeal", &id, "--grounds", "A new permission letter dated 2026-12-01", "--as", "curator-a"]);
    assert_eq!(reinstate("reviewer-b").0, 5, "the first reviewer cannot decide the review");
    lib.ok(&[
        "case",
        "decide",
        &id,
        "--outcome",
        "rejected",
        "--action",
        "reinstate",
        "--reason",
        "A new permission letter covers this edition.",
        "--as",
        "reviewer-c",
    ]);
    assert_eq!(lib.item("River")["state"], "approved");
    let r3 = lib.ok(&["release", "create", "--collection", "demo", "--as", "curator-a"]);
    assert_eq!((r3["editions"].clone(), r3["withdrawn"].clone()), (json!(3), json!(0)), "the reinstatement is published by a new signed release");
    assert_eq!(lib.published(&id), vec![("withdrawal".to_owned(), 2), ("reinstatement".to_owned(), 3)]);
    let node = start(&lib.root, &[]);
    assert_eq!(get(&node, &format!("/api/v1/catalogs/demo/editions/{river}")).status, 200);
    assert!(lib.ok(&["events", "--limit", "100"]).as_array().expect("events").iter().any(|e| e["kind"] == "item.reinstated" && e["actor"] == "reviewer-c"));
}

#[test]
fn expiring_grants_are_listed_before_and_after_their_deadline() {
    let tmp = tempfile::tempdir().expect("tmp");
    let (code, _, err) = run(&["demo", "--workdir", &s(&tmp.path().join("demo"))], None);
    assert_eq!(code, 0, "{err}");
    let root = s(&tmp.path().join("demo").join("library"));
    let (code, list, err) = run(&["--json", "rights", "expiring", "--within-days", "400", "--root", &root], Some("2026-12-24T00:00:00Z"));
    assert_eq!(code, 0, "{err}");
    let delta: Vec<&Value> = list.as_array().expect("list").iter().filter(|g| g["title"] == "Letters from the Delta").collect();
    assert!(!delta.is_empty() && delta.iter().all(|g| g["status"] == "expiring" && g["valid_until"] == "2027-01-31T23:59:59Z"), "{list}");
    let (_, list, _) = run(&["--json", "rights", "expiring", "--within-days", "1", "--root", &root], Some("2026-12-24T00:00:00Z"));
    assert!(list.as_array().expect("list").is_empty(), "nothing within one day: {list}");
    let (_, list, _) = run(&["--json", "rights", "expiring", "--root", &root], Some("2027-03-01T00:00:00Z"));
    assert!(list.as_array().expect("list").iter().any(|g| g["title"] == "Letters from the Delta" && g["status"] == "expired"), "{list}");
}
