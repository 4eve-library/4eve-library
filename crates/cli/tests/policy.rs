//! Collection policy (PR-01, UX-09): curators edit a draft; nothing changes until a release
//! signed under the collection's own rule publishes it, a delegate never publishes one, and the
//! published policy travels inside the signed release and sets the custody verification window
//! and the due dates of offline copies (UX-08: an unreachable medium is unknown, never lost).

use assert_cmd::Command;
use serde_json::Value;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

const T0: &str = "2026-03-01T00:00:00Z";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

struct Lib {
    root: PathBuf,
    time: RefCell<String>,
}

impl Lib {
    fn exec(&self, args: &[&str]) -> (i32, Value) {
        let out = Command::cargo_bin("4eve")
            .expect("binary")
            .arg("--json")
            .args(args)
            .arg("--root")
            .arg(&self.root)
            .env_remove("FOUR_EVE_ROOT")
            .env("FOUR_EVE_SIMULATED_TIME", self.time.borrow().as_str())
            .output()
            .expect("run");
        (out.status.code().unwrap_or(-1), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null))
    }
    fn ok(&self, args: &[&str]) -> Value {
        let (code, json) = self.exec(args);
        assert_eq!(code, 0, "{args:?} failed: {json}");
        json
    }
    fn refused(&self, args: &[&str]) -> (i32, String) {
        let (code, json) = self.exec(args);
        assert_ne!(code, 0, "{args:?} should fail: {json}");
        (code, json["error"]["code"].as_str().unwrap_or_default().to_owned())
    }
    fn items(&self, collection: &str) -> Vec<(String, String)> {
        let list = self.ok(&["review", "list", "--collection", collection]);
        list.as_array()
            .expect("items")
            .iter()
            .map(|i| (i["title"].as_str().expect("title").to_owned(), i["item_id"].as_str().expect("id").to_owned()))
            .collect()
    }
    fn policy_file(&self, collection: &str, sequence: u64) -> Value {
        let dir = self.root.join("collections").join(collection).join("releases").join(sequence.to_string());
        let path = walk(&dir).into_iter().find(|p| p.ends_with("collection-policy.json")).expect("policy file in the release");
        serde_json::from_slice(&std::fs::read(path).expect("read")).expect("json")
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() { out.extend(walk(&path)) } else { out.push(path) }
    }
    out
}

fn fields(view: &Value) -> Vec<String> {
    view["changes"].as_array().expect("changes").iter().filter_map(|c| c["field"].as_str().map(str::to_owned)).collect()
}

#[test]
fn a_policy_draft_takes_effect_only_when_a_signed_release_publishes_it() {
    let tmp = tempfile::tempdir().expect("tmp");
    let lib = Lib { root: tmp.path().join("library"), time: RefCell::new(T0.to_owned()) };
    lib.ok(&["init", "--demo"]);
    lib.ok(&["identity", "create", "cyra", "--role", "curator", "--role", "rights-reviewer"]);
    lib.ok(&["identity", "create", "dan", "--role", "curator"]);
    lib.ok(&["identity", "create", "reviewer-b", "--role", "rights-reviewer"]);
    lib.ok(&["identity", "create", "pub-bot", "--role", "publisher"]);
    lib.ok(&["collection", "create", "solo", "--title", "Solo", "--curator", "cyra", "--separation-of-duties"]);
    let fixture = repo().join("fixtures").join("recovery").display().to_string();
    lib.ok(&["import", &fixture, "--collection", "solo", "--stage", "--as", "cyra"]);
    let items = lib.items("solo");
    lib.ok(&["review", "approve", &items[0].1, "--as", "reviewer-b", "--reason", "Test-only permission confirmed"]);
    lib.ok(&["release", "create", "--collection", "solo", "--as", "cyra"]);
    let first = lib.policy_file("solo", 1);
    assert_eq!(
        (&first["schema"], &first["version"], &first["separation_of_duties"]),
        (&Value::from("4eve.collection-policy/1"), &Value::from(1), &Value::from(true))
    );
    assert_eq!(first["preservation"]["class"], "standard", "the standard pilot policy until changed");

    // A draft changes nothing yet: separation of duties and the 90-day window still apply.
    assert_eq!(lib.refused(&["collection", "policy", "solo", "--copies", "1", "--as", "reviewer-b"]), (5, "ROLE_REQUIRED".into()), "curators only");
    assert_eq!(lib.refused(&["collection", "policy", "solo", "--operators", "4", "--as", "cyra"]).0, 2, "more operators than copies");
    let draft = lib.ok(&["collection", "policy", "solo", "--separation-of-duties", "false", "--verify-online-days", "30", "--as", "cyra"]);
    assert_eq!(fields(&draft), ["separation_of_duties", "preservation.verify_online_days"]);
    assert_eq!((&draft["active"]["version"], &draft["draft"]["settings"]["version"]), (&Value::from(1), &Value::from(2)));
    assert_eq!(
        lib.refused(&["review", "approve", &items[1].1, "--as", "cyra", "--reason", "Own import"]),
        (5, "SEPARATION_OF_DUTIES_REQUIRED".into()),
        "a draft is not in effect"
    );
    assert_eq!(lib.ok(&["custody", "status"])["max_age_days"], 90);

    // A delegate publishes routine releases only, never a policy change.
    lib.ok(&["collection", "delegate", "solo", "--to", "pub-bot", "--until", "2026-06-01T00:00:00Z", "--as", "cyra"]);
    lib.ok(&["review", "approve", &items[1].1, "--as", "reviewer-b", "--reason", "Test-only permission confirmed"]);
    assert_eq!(lib.refused(&["release", "create", "--collection", "solo", "--as", "pub-bot"]).1, "DELEGATION_SCOPE_EXCEEDED");

    // The curator previews the change, publishes it, and only then is it enforced.
    let preview = lib.ok(&["release", "preview", "--collection", "solo", "--as", "cyra"]);
    assert_eq!(fields(&serde_json::json!({"changes": preview["policy_changes"]})), ["separation_of_duties", "preservation.verify_online_days"]);
    lib.ok(&["release", "create", "--collection", "solo", "--as", "cyra"]);
    let published = lib.policy_file("solo", 2);
    assert_eq!(
        (&published["version"], &published["separation_of_duties"], &published["preservation"]["verify_online_days"]),
        (&Value::from(2), &Value::from(false), &Value::from(30))
    );
    let after = lib.ok(&["collection", "policy", "solo"]);
    assert_eq!((&after["active"]["version"], &after["published_in"], after["draft"].is_null()), (&Value::from(2), &Value::from(2), true));
    assert_eq!(lib.ok(&["custody", "status"])["max_age_days"], 30, "the strictest published window sets the default");
    lib.ok(&["review", "approve", &items[2].1, "--as", "cyra", "--reason", "Own import, now permitted by the published policy"]);
    let trust = tmp.path().join("trust");
    lib.ok(&["trust", "export", "--collection", "solo", "--output", &trust.display().to_string()]);
    let bundle = lib.root.join("collections").join("solo").display().to_string();
    assert_eq!(lib.ok(&["verify", &bundle, "--trust", &trust.join("trust.json").display().to_string()])["outcome"], "valid");

    // With two custodians, a change waits for both signatures; editing the draft after a
    // proposal opened makes that proposal stale.
    lib.ok(&["collection", "create", "joint", "--title", "Joint", "--curator", "cyra", "--curator", "dan", "--threshold", "2"]);
    lib.ok(&["import", &fixture, "--collection", "joint", "--stage", "--as", "dan"]);
    let joint = lib.items("joint");
    lib.ok(&["review", "approve", &joint[0].1, "--as", "reviewer-b", "--reason", "Test-only permission confirmed"]);
    lib.ok(&["collection", "policy", "joint", "--class", "priority", "--as", "cyra"]);
    let stale = lib.ok(&["release", "create", "--collection", "joint", "--as", "cyra"])["proposal"]["proposal_id"].as_str().expect("proposal").to_owned();
    assert_eq!(lib.ok(&["collection", "policy", "joint"])["active"]["preservation"]["class"], "standard", "one custodian alone changes nothing");
    lib.ok(&["collection", "policy", "joint", "--copies", "6", "--as", "dan"]);
    assert_eq!(lib.refused(&["proposal", "sign", &stale, "--as", "dan"]), (6, "PROPOSAL_STALE".into()), "custodians sign what is published");
    lib.ok(&["proposal", "discard", &stale, "--as", "cyra", "--reason", "The draft changed"]);
    let fresh = lib.ok(&["release", "create", "--collection", "joint", "--as", "cyra"])["proposal"]["proposal_id"].as_str().expect("proposal").to_owned();
    lib.ok(&["proposal", "sign", &fresh, "--as", "dan"]);
    let joint_policy = lib.ok(&["collection", "policy", "joint"]);
    assert_eq!(
        (&joint_policy["active"]["preservation"]["class"], &joint_policy["active"]["preservation"]["copies"]),
        (&Value::from("priority"), &Value::from(6))
    );

    let events = lib.ok(&["events", "--limit", "200"]);
    let kinds: Vec<&str> = events.as_array().expect("events").iter().filter_map(|e| e["kind"].as_str()).collect();
    for kind in ["collection.policy.draft", "collection.policy.published"] {
        assert!(kinds.contains(&kind), "{kind} recorded");
    }
}

#[test]
fn offline_copies_fall_due_by_policy_and_an_unreachable_medium_is_unknown_not_lost() {
    let tmp = tempfile::tempdir().expect("tmp");
    let lib = Lib { root: tmp.path().join("library"), time: RefCell::new(T0.to_owned()) };
    lib.ok(&["init", "--demo"]);
    lib.ok(&["identity", "create", "cyra", "--role", "curator"]);
    lib.ok(&["identity", "create", "reviewer-b", "--role", "rights-reviewer"]);
    lib.ok(&["collection", "create", "solo", "--title", "Solo", "--curator", "cyra"]);
    let fixture = repo().join("fixtures").join("recovery").display().to_string();
    lib.ok(&["import", &fixture, "--collection", "solo", "--stage", "--as", "cyra"]);
    for (_, item) in lib.items("solo") {
        lib.ok(&["review", "approve", &item, "--as", "reviewer-b", "--reason", "Test-only permission confirmed"]);
    }
    lib.ok(&["release", "create", "--collection", "solo", "--as", "cyra"]);
    let usb = tmp.path().join("usb-a");
    let exported = lib.ok(&["export", "--collection", "solo", "--output", &usb.display().to_string(), "--label", "USB stick A"]);
    assert_eq!(exported["outcome"], "complete");
    let media = lib.ok(&["custody", "media", "list"]);
    let m = &media[0];
    assert_eq!((&m["label"], &m["state"], &m["sequence"]), (&Value::from("USB stick A"), &Value::from("current"), &Value::from(1)), "{media}");
    assert_eq!(m["due"], "2026-08-28T00:00:00Z", "180 days after the verified write (standard pilot)");

    // Past its window the copy is overdue; the public health aggregate counts it.
    *lib.time.borrow_mut() = "2026-09-01T00:00:00Z".into();
    assert_eq!(lib.ok(&["custody", "media", "list"])[0]["state"], "overdue");

    // Not mounted: unknown, never lost.
    let moved = tmp.path().join("usb-a-elsewhere");
    std::fs::rename(&usb, &moved).expect("move");
    let (code, check) = lib.exec(&["custody", "media", "verify", "USB stick A"]);
    assert_eq!((code, &check["outcome"], &check["media"]["state"]), (4, &Value::from("unreachable"), &Value::from("unknown")), "{check}");
    let check = lib.ok(&["custody", "media", "verify", "USB stick A", "--path", &moved.display().to_string()]);
    assert_eq!(
        (&check["outcome"], &check["media"]["state"], &check["media"]["due"]),
        (&Value::from("valid"), &Value::from("current"), &Value::from("2027-02-28T00:00:00Z"))
    );

    // A shorter published window brings the due date forward.
    lib.ok(&["collection", "policy", "solo", "--verify-offline-days", "30", "--as", "cyra"]);
    lib.ok(&["release", "create", "--collection", "solo", "--as", "cyra"]);
    let m = lib.ok(&["custody", "media", "list"])[0].clone();
    assert_eq!((&m["due"], &m["superseded"]), (&Value::from("2026-10-01T00:00:00Z"), &Value::from(true)), "{m}");

    // Damage is told apart from absence; loss is a recorded determination by an authorized person.
    let objects = moved.join("objects").join("sha256");
    let victim =
        std::fs::read_dir(&objects).expect("objects").flatten().find_map(|d| std::fs::read_dir(d.path()).ok()?.flatten().next()).expect("object").path();
    std::fs::write(&victim, b"bit rot").expect("damage");
    let (code, check) = lib.exec(&["custody", "media", "verify", "USB stick A"]);
    assert_eq!((code, &check["media"]["state"]), (3, &Value::from("damaged")), "{check}");
    assert_eq!(
        lib.refused(&["custody", "media", "lost", "USB stick A", "--reason-code", "MEDIA_DESTROYED", "--as", "reviewer-b"]),
        (5, "ROLE_REQUIRED".into())
    );
    let lost = lib.ok(&["custody", "media", "lost", "USB stick A", "--reason-code", "MEDIA_DESTROYED", "--as", "cyra"]);
    assert_eq!((&lost["state"], &lost["lost_reason"]), (&Value::from("lost"), &Value::from("MEDIA_DESTROYED")));
    let kinds: Vec<String> =
        lib.ok(&["events", "--limit", "100"]).as_array().expect("events").iter().filter_map(|e| e["kind"].as_str().map(str::to_owned)).collect();
    for kind in ["media.registered", "media.checked", "media.lost"] {
        assert!(kinds.iter().any(|k| k == kind), "{kind} recorded");
    }
}
