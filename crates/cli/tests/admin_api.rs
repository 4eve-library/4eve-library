//! M3 web curator workspace API (`4eve serve --admin`): sign-in with a one-time code issued on
//! this machine, the session cookie and anti-forgery token, loopback-only answers, confirmation
//! of critical actions, authorization by the capability matrix, audit events, and a release
//! published through the workspace that the node serves at once.

mod support;

use assert_cmd::Command as Cmd;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use support::{Node, Reply, request, start, start_with};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn demo(dir: &Path) -> PathBuf {
    Cmd::cargo_bin("4eve").expect("bin").args(["demo", "--workdir"]).arg(dir.join("demo")).assert().success();
    dir.join("demo").join("library")
}

fn cli(root: &Path, args: &[&str]) -> Value {
    let out = Cmd::cargo_bin("4eve").expect("bin").arg("--json").args(args).arg("--root").arg(root).env_remove("FOUR_EVE_ROOT").output().expect("run");
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("json")
}

fn code(root: &Path, identity: &str) -> String {
    cli(root, &["admin", "code", "--as", identity])["code"].as_str().expect("code").to_owned()
}

/// A signed-in browser: the session cookie and the anti-forgery token.
struct Browser<'a> {
    node: &'a Node,
    cookie: String,
    csrf: String,
}

impl<'a> Browser<'a> {
    fn sign_in(node: &'a Node, code: &str) -> (Browser<'a>, Reply) {
        let reply = request(node, "POST", "/api/v1/admin/session", &[("Origin", &format!("http://{}", node.addr))], Some(&json!({"code": code}).to_string()));
        assert_eq!(reply.status, 200, "{}", reply.json());
        let set = reply.header("set-cookie").expect("cookie").to_owned();
        let cookie = set.split(';').next().expect("pair").to_owned();
        let csrf = reply.json()["csrf"].as_str().expect("csrf").to_owned();
        (Browser { node, cookie, csrf }, reply)
    }
    fn get(&self, path: &str) -> Reply {
        request(self.node, "GET", path, &[("Cookie", &self.cookie)], None)
    }
    fn send(&self, method: &str, path: &str, body: Value, confirm: Option<&str>) -> Reply {
        let origin = format!("http://{}", self.node.addr);
        let mut headers = vec![("Cookie", self.cookie.as_str()), ("x-4eve-csrf", self.csrf.as_str()), ("Origin", origin.as_str())];
        if let Some(code) = confirm {
            headers.push(("x-4eve-confirm", code));
        }
        request(self.node, method, path, &headers, Some(&body.to_string()))
    }
}

fn code_of(reply: &Reply) -> String {
    reply.json()["code"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn the_curator_workspace_needs_a_local_code_and_answers_only_this_machine() {
    let tmp = tempfile::tempdir().expect("tmp");
    let library = demo(tmp.path());
    {
        let public = start(&library, &[]);
        let r = request(&public, "GET", "/api/v1/admin/session", &[], None);
        assert_eq!((r.status, code_of(&r)), (404, "ADMIN_DISABLED".into()), "off unless --admin");
    }
    let bundle = Cmd::cargo_bin("4eve")
        .expect("bin")
        .args(["serve", "--admin", "--listen", "127.0.0.1:0", "--root"])
        .arg(library.join("collections").join("demo"))
        .output()
        .expect("run");
    assert_eq!(bundle.status.code(), Some(2), "--admin needs a workspace, not a bare bundle");

    let node = start_with(&library, &["--admin"], &[]);
    let r = request(&node, "GET", "/api/v1/admin/overview", &[], None);
    assert_eq!((r.status, code_of(&r)), (401, "ADMIN_SIGN_IN_REQUIRED".into()));
    let r = request(&node, "POST", "/api/v1/admin/session", &[], Some(r#"{"code":"AAAA-BBBB-CCCC-DDDD"}"#));
    assert_eq!((r.status, code_of(&r)), (401, "ADMIN_CODE_INVALID".into()));

    let reviewer_code = code(&library, "radu-reviewer");
    let (reviewer, started) = Browser::sign_in(&node, &reviewer_code);
    let set_cookie = started.header("set-cookie").expect("cookie");
    for attribute in ["HttpOnly", "SameSite=Strict", "Path=/api/v1/admin", "Max-Age=28800"] {
        assert!(set_cookie.contains(attribute), "{set_cookie}");
    }
    let token = reviewer.cookie.split_once('=').expect("token").1;
    assert!(!String::from_utf8_lossy(&started.body).contains(token), "the session token is never in a response body");
    assert_eq!(started.header("cache-control"), Some("no-store"));
    assert_eq!(started.json()["identity"], "radu-reviewer");
    let reused = request(&node, "POST", "/api/v1/admin/session", &[], Some(&json!({"code": reviewer_code}).to_string()));
    assert_eq!(code_of(&reused), "ADMIN_CODE_INVALID", "a code works once");

    let overview = reviewer.get("/api/v1/admin/overview").json();
    let demo_row = overview["collections"].as_array().expect("collections").iter().find(|c| c["slug"] == "demo").expect("demo").clone();
    assert_eq!(demo_row["relation"], json!(["reviewer"]), "{demo_row}");
    assert!(demo_row["items"]["held"].as_u64().unwrap_or(0) >= 1, "{demo_row}");
    let held = reviewer.get("/api/v1/admin/collections/demo/items?state=held").json();
    let item = held["items"][0]["item_id"].as_str().expect("held item").to_owned();

    // Writes need the session's anti-forgery token, a same-origin Origin and this machine.
    let decision = json!({"decision": "approve", "reason": "Checked the rights statement"}).to_string();
    let path = format!("/api/v1/admin/items/{item}/decision");
    let forged = request(&node, "POST", &path, &[("Cookie", &reviewer.cookie)], Some(&decision));
    assert_eq!((forged.status, code_of(&forged)), (403, "ADMIN_REQUEST_FORGERY".into()));
    let cross =
        request(&node, "POST", &path, &[("Cookie", &reviewer.cookie), ("x-4eve-csrf", &reviewer.csrf), ("Origin", "http://attacker.example")], Some(&decision));
    assert_eq!((cross.status, code_of(&cross)), (403, "ORIGIN_NOT_ALLOWED".into()));
    let relayed = request(&node, "GET", "/api/v1/admin/overview", &[("Cookie", &reviewer.cookie), ("X-Forwarded-For", "203.0.113.9")], None);
    assert_eq!((relayed.status, code_of(&relayed)), (403, "ADMIN_LOOPBACK_ONLY".into()));
    let unknown_rights = reviewer.send("POST", &path, json!({"decision": "approve", "reason": "Checked"}), None);
    assert_eq!((unknown_rights.status, code_of(&unknown_rights)), (403, "RIGHTS_REVIEW_REQUIRED".into()), "the storage rules apply unchanged");

    // The capability matrix decides, exactly as for the CLI.
    let preview = reviewer.get("/api/v1/admin/collections/demo/release-preview");
    assert_eq!((preview.status, code_of(&preview)), (403, "ROLE_REQUIRED".into()));
    let events = reviewer.get("/api/v1/admin/events?limit=50").json();
    let kinds: Vec<&str> = events["events"].as_array().expect("events").iter().filter_map(|e| e["kind"].as_str()).collect();
    assert!(kinds.contains(&"admin.sign-in") && kinds.contains(&"admin.request") && kinds.contains(&"admin.code.refused"), "{kinds:?}");
    let refused = events["events"].as_array().expect("events").iter().find(|e| e["kind"] == "admin.request" && e["outcome"] == "ADMIN_REQUEST_FORGERY");
    assert!(refused.is_some(), "a forged write is recorded with its session");
    assert!(!serde_json::to_string(&events).expect("json").contains(token), "no secret reaches the audit log");

    assert_eq!(cli(&library, &["admin", "sessions"]).as_array().map(Vec::len), Some(1));
    let out = reviewer.send("DELETE", "/api/v1/admin/session", json!({}), None);
    assert_eq!(out.status, 200);
    assert!(out.header("set-cookie").is_some_and(|c| c.contains("Max-Age=0")));
    let after = reviewer.get("/api/v1/admin/overview");
    assert_eq!((after.status, code_of(&after)), (401, "ADMIN_SESSION_EXPIRED".into()));
    assert_eq!(cli(&library, &["admin", "sessions"]).as_array().map(Vec::len), Some(0));
}

#[test]
fn a_reviewed_import_is_released_after_confirmation_and_served_at_once() {
    let tmp = tempfile::tempdir().expect("tmp");
    let library = demo(tmp.path());
    // Window 0: every critical action needs its own one-time code.
    let node = start_with(&library, &["--admin", "--admin-confirm-window", "0"], &[]);
    let (curator, _) = Browser::sign_in(&node, &code(&library, "ana-curator"));
    let (reviewer, _) = Browser::sign_in(&node, &code(&library, "radu-reviewer"));

    let relative = curator.send("POST", "/api/v1/admin/collections/demo/imports", json!({"path": "fixtures/recovery"}), None);
    assert_eq!(code_of(&relative), "USAGE", "server-side folders are absolute paths");
    let fixture = std::path::absolute(repo().join("fixtures").join("recovery")).expect("path");
    let staged = curator.send("POST", "/api/v1/admin/collections/demo/imports", json!({"path": fixture.display().to_string()}), None);
    assert_eq!(staged.status, 200, "{}", staged.json());
    assert_eq!(staged.json()["staged"].as_array().map(Vec::len), Some(3));

    let queue = reviewer.get("/api/v1/admin/collections/demo/items?state=staged").json();
    let items: Vec<String> = queue["items"].as_array().expect("items").iter().map(|i| i["item_id"].as_str().expect("id").to_owned()).collect();
    assert_eq!(items.len(), 3, "{queue}");
    for item in &items {
        let r = reviewer.send(
            "POST",
            &format!("/api/v1/admin/items/{item}/decision"),
            json!({"decision": "approve", "reason": "Test-only permission confirmed"}),
            None,
        );
        assert_eq!((r.status, r.json()["new_state"].clone()), (200, json!("approved")), "{}", r.json());
    }

    let preview = curator.get("/api/v1/admin/collections/demo/release-preview").json();
    assert_eq!((&preview["outcome"], &preview["previous_sequence"], &preview["summary"]["sequence"]), (&json!("publish"), &json!(2), &json!(3)), "{preview}");
    let mut added: Vec<&str> = preview["added"].as_array().expect("added").iter().filter_map(|e| e["title"].as_str()).collect();
    added.sort_unstable();
    assert_eq!(added, ["Lamp", "River", "Shelf"]);
    assert_eq!(preview["removed"].as_array().map(Vec::len), Some(0));

    let unconfirmed = curator.send("POST", "/api/v1/admin/collections/demo/releases", json!({}), None);
    assert_eq!((unconfirmed.status, code_of(&unconfirmed)), (403, "ADMIN_CONFIRMATION_REQUIRED".into()));
    let wrong = curator.send("POST", "/api/v1/admin/collections/demo/releases", json!({}), Some(&code(&library, "radu-reviewer")));
    assert_eq!((wrong.status, code_of(&wrong)), (401, "ADMIN_CODE_INVALID".into()), "a code confirms only its own identity");
    let published = curator.send("POST", "/api/v1/admin/collections/demo/releases", json!({}), Some(&code(&library, "ana-curator")));
    assert_eq!(published.status, 200, "{}", published.json());
    let body = published.json();
    assert_eq!((&body["outcome"], &body["release"]["sequence"], &body["served_release"]), (&json!("published"), &json!(3), &json!(3)), "{body}");

    // Readers see the new release without a restart.
    let catalog = request(&node, "GET", "/api/v1/catalogs/demo", &[], None).json();
    assert_eq!(catalog["release"]["sequence"], 3, "{catalog}");
    let hits = request(&node, "POST", "/api/v1/catalogs/demo/search", &[], Some(r#"{"query":"River"}"#)).json();
    let river =
        hits["groups"].as_array().expect("groups").iter().flat_map(|g| g["editions"].as_array().cloned().unwrap_or_default()).find(|e| e["title"] == "River");
    let river_id = river.expect("River is searchable at once")["edition_id"].as_str().expect("id").to_owned();

    // A case decided through the workspace; a withdrawal confirmed with its own code.
    let case = cli(
        &library,
        &["case", "open", "--collection", "demo", "--target", &river_id, "--kind", "correction", "--summary", "Date may be wrong", "--as", "ana-curator"],
    );
    let case_id = case["case_id"].as_str().expect("case").to_owned();
    let listed = reviewer.get("/api/v1/admin/collections/demo/cases").json();
    assert!(listed["cases"].as_array().expect("cases").iter().any(|c| c["case_id"] == case_id.as_str()));
    let decision = json!({"outcome": "rejected", "reason": "The title page gives 2026."});
    let path = format!("/api/v1/admin/cases/{case_id}/decision");
    assert_eq!(code_of(&reviewer.send("POST", &path, decision.clone(), None)), "ADMIN_CONFIRMATION_REQUIRED");
    let decided = reviewer.send("POST", &path, decision, Some(&code(&library, "radu-reviewer")));
    assert_eq!((decided.status, decided.json()["state"].clone()), (200, json!("decided")), "{}", decided.json());
    let withdrawn = curator.send(
        "POST",
        &format!("/api/v1/admin/editions/{river_id}/withdraw"),
        json!({"reason_code": "PUBLISHED_IN_ERROR"}),
        Some(&code(&library, "ana-curator")),
    );
    assert_eq!(withdrawn.status, 200, "{}", withdrawn.json());
    assert_eq!(request(&node, "GET", &format!("/api/v1/catalogs/demo/editions/{river_id}"), &[], None).status, 410, "serving stops at once");

    let plan = curator.get("/api/v1/admin/collections/demo/repair-plan");
    assert_eq!(plan.status, 200, "{}", plan.json());
    assert_eq!(curator.get("/api/v1/admin/proposals").json()["proposals"], json!([]));
    let events = curator.get("/api/v1/admin/events?limit=200").json();
    let routes: Vec<String> = events["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|e| e["kind"] == "admin.request" && e["outcome"] == "ok")
        .filter_map(|e| e["detail"]["route"].as_str().map(str::to_owned))
        .collect();
    for route in ["import.stage", "review.decision", "release.create", "case.decide", "edition.withdraw"] {
        assert!(routes.iter().any(|r| r == route), "{route} audited: {routes:?}");
    }

    // An operator ends a session from the command line (a lost device); an unused code issued
    // for the same identity is withdrawn with it.
    let spare = code(&library, "ana-curator");
    let ended = cli(&library, &["admin", "end", "--identity", "ana-curator"]);
    assert_eq!((ended["ended"].as_u64(), ended["codes_withdrawn"].as_u64()), (Some(1), Some(1)), "{ended}");
    assert_eq!(code_of(&curator.get("/api/v1/admin/overview")), "ADMIN_SESSION_EXPIRED");
    assert_eq!(reviewer.get("/api/v1/admin/overview").status, 200, "other sessions continue");
    let late = request(&node, "POST", "/api/v1/admin/session", &[], Some(&json!({"code": spare}).to_string()));
    assert_eq!(code_of(&late), "ADMIN_CODE_INVALID", "a withdrawn code signs no one in");
}

#[test]
fn policy_comparison_keys_and_exports_follow_the_same_rules_as_the_cli() {
    let tmp = tempfile::tempdir().expect("tmp");
    let library = demo(tmp.path());
    cli(&library, &["identity", "create", "bea", "--role", "curator"]);
    let node = start_with(&library, &["--admin", "--admin-confirm-window", "0"], &[]);
    let (curator, _) = Browser::sign_in(&node, &code(&library, "ana-curator"));
    let (reviewer, _) = Browser::sign_in(&node, &code(&library, "radu-reviewer"));

    // Policy: a draft changes nothing until a release publishes it; only curators edit it.
    let policy = curator.get("/api/v1/admin/collections/demo/policy").json();
    assert_eq!((&policy["active"]["version"], policy["draft"].is_null()), (&json!(1), true), "{policy}");
    let mut proposed = json!({"description": policy["active"]["description"], "languages": policy["active"]["languages"], "separation_of_duties": false,
        "preservation": {"class": "priority", "copies": 5, "operators": 3, "sites": 3, "max_copies_per_operator": 2, "offline_copies": 1, "verify_online_days": 90, "verify_offline_days": 180}});
    let denied = reviewer.send("PUT", "/api/v1/admin/collections/demo/policy", proposed.clone(), None);
    assert_eq!((denied.status, code_of(&denied)), (403, "ROLE_REQUIRED".into()));
    proposed["preservation"]["operators"] = json!(2);
    assert_eq!(code_of(&curator.send("PUT", "/api/v1/admin/collections/demo/policy", proposed.clone(), None)), "USAGE", "impossible targets are refused");
    proposed["preservation"]["operators"] = json!(3);
    let draft = curator.send("PUT", "/api/v1/admin/collections/demo/policy", proposed, None).json();
    assert_eq!(draft["draft"]["settings"]["version"], 2, "{draft}");
    assert!(draft["changes"].as_array().expect("changes").iter().any(|c| c["field"] == "separation_of_duties"));
    let preview = curator.get("/api/v1/admin/collections/demo/release-preview").json();
    assert!(!preview["policy_changes"].as_array().expect("policy changes").is_empty(), "the preview shows what the release would change");
    assert!(curator.send("DELETE", "/api/v1/admin/collections/demo/policy/draft", json!({}), None).json()["draft"].is_null());
    let assigned = curator.send("PUT", "/api/v1/admin/collections/demo/reviewers", json!({"reviewers": ["radu-reviewer"]}), None).json();
    assert_eq!(assigned["reviewers"], json!(["radu-reviewer"]));

    // Comparison and grouping: staff read and regroup; grouping is reversible.
    let fixture = std::path::absolute(repo().join("fixtures").join("recovery")).expect("path");
    curator.send("POST", "/api/v1/admin/collections/demo/imports", json!({"path": fixture.display().to_string()}), None);
    let staged = reviewer.get("/api/v1/admin/collections/demo/items?state=staged").json();
    let ids: Vec<(String, String)> = staged["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|i| (i["item_id"].as_str().expect("id").to_owned(), i["edition_id"].as_str().expect("edition").to_owned()))
        .collect();
    let comparison = reviewer.get(&format!("/api/v1/admin/items/{}/comparison", ids[0].0)).json();
    assert_eq!(comparison["sides"][0]["item_id"], ids[0].0.as_str(), "{comparison}");
    let grouped = reviewer.send("POST", &format!("/api/v1/admin/items/{}/group", ids[0].0), json!({"with": ids[1].1}), None).json();
    assert!(grouped["grouped_from"].is_string(), "{grouped}");
    let back = reviewer.send("POST", &format!("/api/v1/admin/items/{}/ungroup", ids[0].0), json!({}), None).json();
    assert!(back.get("grouped_from").is_none(), "{back}");

    // Exports: absolute folders only; the copy verifies with the exported trusted reference.
    let relative = reviewer.send("POST", "/api/v1/admin/collections/demo/exports", json!({"path": "copy"}), None);
    assert_eq!(code_of(&relative), "USAGE");
    let copy = tmp.path().join("media").join("demo-copy");
    let exported = reviewer.send("POST", "/api/v1/admin/collections/demo/exports", json!({"path": copy.display().to_string()}), None).json();
    assert_eq!(exported["outcome"], "complete", "{exported}");
    let trust_dir = tmp.path().join("independent-channel");
    let trust = reviewer.send("POST", "/api/v1/admin/collections/demo/trust-exports", json!({"path": trust_dir.display().to_string()}), None).json();
    let fingerprint = cli(&library, &["trust", "fingerprint", &trust_dir.join("trust.json").display().to_string()]);
    assert_eq!(fingerprint["fingerprint"], trust["fingerprint"], "{fingerprint} {trust}");
    let verified = cli(&library, &["verify", &copy.display().to_string(), "--trust", &trust_dir.join("trust.json").display().to_string()]);
    assert_eq!(verified["outcome"], "valid");

    // The export is an offline copy with a due date; loss is a confirmed determination.
    let media = reviewer.get("/api/v1/admin/media").json();
    let registered = media["media"].as_array().expect("media").iter().find(|m| m["label"] == "demo-copy").cloned().expect("registered export");
    assert_eq!(registered["state"], "current", "{media}");
    let id = registered["media_id"].as_str().expect("id").to_owned();
    assert_eq!(reviewer.send("POST", &format!("/api/v1/admin/media/{id}/verify"), json!({}), None).json()["outcome"], "valid");
    let lost = curator.send("POST", &format!("/api/v1/admin/media/{id}/lost"), json!({"reason_code": "MEDIA_DESTROYED"}), None);
    assert_eq!(code_of(&lost), "ADMIN_CONFIRMATION_REQUIRED");

    // The restore wizard: the reference's fingerprint, an audit of each copy, a verified restore.
    let reference = reviewer.send("POST", "/api/v1/admin/restore/trust", json!({"path": trust_dir.display().to_string()}), None).json();
    assert_eq!(reference["fingerprint"], trust["fingerprint"], "{reference}");
    let audit = reviewer
        .send("POST", "/api/v1/admin/restore/audit", json!({"trust": trust_dir.display().to_string(), "source": copy.display().to_string()}), None)
        .json();
    assert_eq!((&audit["outcome"], &audit["missing"]), (&json!("valid"), &json!(0)), "{audit}");
    let gone = reviewer.send(
        "POST",
        "/api/v1/admin/restore/audit",
        json!({"trust": trust_dir.display().to_string(), "source": tmp.path().join("absent").display().to_string()}),
        None,
    );
    assert_eq!(code_of(&gone), "NOT_FOUND", "an unreachable copy is reported, not judged");
    let restored = tmp.path().join("restored");
    let report = reviewer
        .send(
            "POST",
            "/api/v1/admin/restore",
            json!({"trust": trust_dir.display().to_string(), "sources": [copy.display().to_string()], "output": restored.display().to_string()}),
            None,
        )
        .json();
    assert_eq!(report["outcome"], "complete", "{report}");
    assert!(restored.join("local").join("trust.json").is_file() && restored.join("local").join("index").exists(), "ready to serve");

    // Readers see the trust settings and the published policy, without paths or secrets.
    let public = request(&node, "GET", "/api/v1/catalogs/demo/trust", &[], None).json();
    assert_eq!(
        (&public["source"], &public["policy"]["schema"], &public["authentication"]["method"]),
        (&json!("workspace"), &json!("4eve.collection-policy/1"), &json!("signatures")),
        "{public}"
    );
    assert!(!public.to_string().contains(library.display().to_string().replace('\\', "\\\\").as_str()), "no paths");

    // Keys: a handoff is critical, co-signed by both keys and served at once; the outgoing
    // curator's session keeps no authority over the collection.
    let keys = curator.get("/api/v1/admin/collections/demo/custodians").json();
    assert_eq!(keys["custodians"][0]["name"], "ana-curator", "{keys}");
    assert!(keys["curator_candidates"].as_array().expect("candidates").iter().any(|c| c == "bea"));
    let unconfirmed = curator.send("POST", "/api/v1/admin/collections/demo/handoff", json!({"to": "bea"}), None);
    assert_eq!((unconfirmed.status, code_of(&unconfirmed)), (403, "ADMIN_CONFIRMATION_REQUIRED".into()));
    let handed = curator.send("POST", "/api/v1/admin/collections/demo/handoff", json!({"to": "bea"}), Some(&code(&library, "ana-curator")));
    let body = handed.json();
    assert_eq!((handed.status, &body["outcome"], &body["handoff"]["to"]), (200, &json!("completed"), &json!("bea")), "{body}");
    assert_eq!(body["served_release"], body["handoff"]["release"]["sequence"], "readers see the transition release at once: {body}");
    let after = curator.get("/api/v1/admin/collections/demo/custodians");
    assert_eq!((after.status, code_of(&after)), (403, "ROLE_REQUIRED".into()));
    let (incoming, _) = Browser::sign_in(&node, &code(&library, "bea"));
    let keys = incoming.get("/api/v1/admin/collections/demo/custodians").json();
    assert_eq!((&keys["custodians"][0]["name"], &keys["retired"][0]["name"]), (&json!("bea"), &json!("ana-curator")), "{keys}");
}

fn placement_of<'a>(placement: &'a Value, name: &str) -> &'a Value {
    placement["collections"].as_array().expect("collections").iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("no {name} in {placement}"))
}

fn copy_of<'a>(collection: &'a Value, holder: &str) -> &'a Value {
    collection["copies"].as_array().expect("copies").iter().find(|c| c["holder"] == holder).unwrap_or_else(|| panic!("no copy at {holder} in {collection}"))
}

#[test]
fn placement_across_nodes_is_read_and_checked_through_the_workspace() {
    let tmp = tempfile::tempdir().expect("tmp");
    let library = demo(tmp.path());
    cli(&library, &["identity", "create", "op-a", "--role", "operator"]);
    cli(&library, &["identity", "create", "pat", "--role", "publisher"]);
    cli(&library, &["export", "--collection", "demo", "--output", &tmp.path().join("usb-a").display().to_string(), "--label", "USB A"]);
    let node = start_with(&library, &["--admin", "--share"], &[]);
    let (operator, _) = Browser::sign_in(&node, &code(&library, "op-a"));
    let (publisher, _) = Browser::sign_in(&node, &code(&library, "pat"));

    // Where the copies are, as of the last check: nothing is contacted to show it.
    let shown = operator.get("/api/v1/admin/placement");
    assert_eq!(shown.status, 200, "{}", shown.json());
    let shown = shown.json();
    assert!(shown.get("node").is_none() && shown["peers"] == json!([]), "no card and no peers yet: {shown}");
    let demo = placement_of(&shown, "demo");
    assert_eq!((&demo["own"], &demo["status"], &demo["verified_copies"]), (&json!(true), &json!("critical"), &json!(2)), "{demo}");
    assert_eq!(copy_of(demo, "this node")["state"], "fully_verified");
    let medium = copy_of(demo, "medium:USB A");
    assert_eq!((&medium["kind"], &medium["state"]), (&json!("offline"), &json!("fully_verified")), "{medium}");
    assert_eq!(medium["release"], demo["release"], "a medium names the release it holds: {medium}");
    assert_eq!(demo["findings"][0]["code"], "one_administration", "{demo}");
    assert_eq!(
        demo["reasons"][0],
        format!("every verified copy is under one administration ({})", demo["findings"][0]["values"]["operator"].as_str().expect("operator"))
    );
    let ranked = shown["plan"].as_array().expect("plan").iter().find(|p| p["name"] == "demo").expect("demo in the plan");
    let loss = ranked["actions"].as_array().expect("actions").iter().find(|a| a["step"] == "single_loss").expect("one administration is a single loss");
    assert_eq!((&loss["values"]["domain"], &loss["command"]), (&json!("administration"), &json!("4eve trust export --collection demo")), "{loss}");
    let denied = publisher.get("/api/v1/admin/placement");
    assert_eq!((denied.status, code_of(&denied)), (403, "ROLE_REQUIRED".into()));
    let denied = publisher.send("POST", "/api/v1/admin/placement/check", json!({}), None);
    assert_eq!((denied.status, code_of(&denied)), (403, "ROLE_REQUIRED".into()));

    // B, another operator's node, mirrors demo from this node's bundle view and is pinned here.
    let trust = tmp.path().join("reference-demo");
    cli(&library, &["trust", "export", "--collection", "demo", "--output", &trust.display().to_string()]);
    let site_b = tmp.path().join("site-b");
    cli(&site_b, &["init", "--demo"]);
    cli(&site_b, &["identity", "create", "op", "--role", "operator"]);
    let source = format!("http://{}/bundle/v1/demo", node.addr);
    cli(&site_b, &["follow", "add", "--trust", &trust.display().to_string(), "--source", &source, "--name", "demo", "--as", "op", "--sync"]);
    let node_b = start_with(&site_b, &["--share"], &[]);
    let view_b = format!("http://{}/bundle/v1", node_b.addr);
    let b = cli(&site_b, &["node", "init", "--operator", "Archive B", "--url", &view_b, "--as", "op"])["card"]["node_id"].as_str().expect("node id").to_owned();
    let card = tmp.path().join("card-b.json");
    cli(&site_b, &["node", "card", "--output", &card.display().to_string()]);
    cli(&library, &["peer", "add", &card.display().to_string(), "--as", "op-a"]);

    // A check from the workspace reads a sample, then every object, of B's copy.
    let checked = operator.send("POST", "/api/v1/admin/placement/check", json!({}), None);
    assert_eq!(checked.status, 200, "{}", checked.json());
    let checked = checked.json();
    let answer = &checked["checks"][0];
    assert_eq!((&answer["node_id"], &answer["reachable"]), (&json!(b), &json!(true)), "{checked}");
    let read = answer["collections"].as_array().expect("collections").iter().find(|c| c["name"] == "demo").expect("demo at B");
    assert_eq!((&read["objects_read"], &read["objects_ok"]), (&json!(4), &json!(true)), "four objects by default: {read}");
    let demo = placement_of(&checked, "demo");
    assert_eq!((copy_of(demo, &b)["state"].as_str(), copy_of(demo, &b)["operator"].as_str()), (Some("sampled"), Some("Archive B")), "{demo}");
    assert_eq!((&demo["independent_operators"], &checked["peers"][0]["operator"]), (&json!(2), &json!("Archive B")), "{checked}");
    let full = operator.send("POST", "/api/v1/admin/placement/check", json!({"full": true, "collection": "demo"}), None).json();
    assert_eq!(copy_of(placement_of(&full, "demo"), &b)["state"], "witnessed", "{full}");
    let unknown = operator.send("POST", "/api/v1/admin/placement/check", json!({"sample": 9}), None);
    assert_eq!((unknown.status, code_of(&unknown)), (400, "USAGE".into()));

    // B goes away: unknown, not lost, and the plan says to reach it.
    drop(node_b);
    let after = operator.send("POST", "/api/v1/admin/placement/check", json!({}), None).json();
    assert_eq!(after["checks"][0]["reachable"], false, "{after}");
    let demo = placement_of(&after, "demo");
    assert_eq!(copy_of(demo, &b)["state"], "inaccessible", "{demo}");
    let ranked = after["plan"].as_array().expect("plan").iter().find(|p| p["name"] == "demo").expect("demo in the plan");
    assert!(
        ranked["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .any(|a| a["step"] == "unreachable" && a["action"] == "reach" && a["values"]["holder"] == b.as_str()),
        "{ranked}"
    );
    let events = operator.get("/api/v1/admin/events?limit=20").json();
    assert!(
        events["events"]
            .as_array()
            .expect("events")
            .iter()
            .any(|e| e["kind"] == "admin.request" && e["actor"] == "op-a" && e["detail"]["route"] == "placement.check"),
        "every check from the workspace is in the audit log: {events}"
    );
}
