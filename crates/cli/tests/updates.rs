//! M3 signed application updates through the documented CLI (ADR-0013): a k-of-n root signing
//! ceremony, publication, client verification of metadata and artifacts, rollback and freeze
//! protection, sanctioned and unsanctioned downgrades, staged rollout, routine timestamp renewal,
//! key rotation that installed clients follow without a new installer, and repositories read
//! over HTTP with the same verification.
//!
//! Every key here is a disposable test key; several holders on one machine exercise the
//! mechanism only (docs/GOVERNANCE.md).

use assert_cmd::Command;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const PLATFORM: &str = "test-os";

fn s(p: &Path) -> String {
    p.display().to_string()
}

/// Run `4eve --json <args>`: exit code, stdout JSON and stderr.
fn run<S: AsRef<str>>(args: &[S]) -> (i32, Value, String) {
    let mut c = Command::cargo_bin("4eve").expect("binary");
    c.arg("--json").args(args.iter().map(AsRef::as_ref)).env_remove("FOUR_EVE_ROOT");
    let out = c.output().expect("run");
    (out.status.code().unwrap_or(-1), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn ok<S: AsRef<str> + std::fmt::Debug>(args: &[S]) -> Value {
    let (code, json, err) = run(args);
    assert_eq!(code, 0, "{args:?} failed: {err} {json}");
    json
}

/// The stable error code of a command that must fail.
fn fails<S: AsRef<str> + std::fmt::Debug>(args: &[S]) -> String {
    let (code, json, err) = run(args);
    assert_ne!(code, 0, "{args:?} unexpectedly succeeded: {json}");
    json["error"]["code"].as_str().unwrap_or_else(|| panic!("{args:?}: no error code in {json} ({err})")).to_owned()
}

/// Disposable update keys: `<name>.pk8` (secret) and `<name>.pub.json` (public).
struct Keys(PathBuf);

impl Keys {
    fn new(dir: &Path, names: &[&str]) -> Keys {
        for name in names {
            let k = ok(&["dist", "keygen", "--output", &s(&dir.join(format!("{name}.pk8")))]);
            assert_eq!(k["key_id"].as_str().map(str::len), Some(64), "{k}");
        }
        Keys(dir.to_owned())
    }
    fn secret(&self, name: &str) -> String {
        s(&self.0.join(format!("{name}.pk8")))
    }
    fn public(&self, name: &str) -> String {
        s(&self.0.join(format!("{name}.pub.json")))
    }
    /// `--key` arguments for the given secret keys.
    fn signing(&self, names: &[&str]) -> Vec<String> {
        names.iter().flat_map(|n| ["--key".to_owned(), self.secret(n)]).collect()
    }
}

/// A publisher's repository.
struct Repo {
    dir: PathBuf,
}

impl Repo {
    fn path(&self) -> String {
        s(&self.dir)
    }
    fn publish(&self, artifact: &Path, version: &str, signing: &[String], extra: &[&str]) -> Vec<String> {
        let mut args: Vec<String> =
            ["dist", "publish", &self.path(), "--artifact", &s(artifact), "--version", version, "--platform", PLATFORM].map(str::to_owned).to_vec();
        args.extend(signing.iter().cloned());
        args.extend(extra.iter().map(|x| (*x).to_owned()));
        args
    }
    fn promote(&self, version: &str, signing: &[String], extra: &[&str]) -> Vec<String> {
        let mut args: Vec<String> = ["dist", "promote", &self.path(), "--version", version, "--platform", PLATFORM].map(str::to_owned).to_vec();
        args.extend(signing.iter().cloned());
        args.extend(extra.iter().map(|x| (*x).to_owned()));
        args
    }
}

/// An installation: its own update state and the root metadata it was shipped with.
struct Client {
    state: PathBuf,
    root: PathBuf,
}

impl Client {
    fn new(base: &Path, name: &str, root: &Path) -> Client {
        Client { state: base.join(name), root: root.to_owned() }
    }
    fn cmd(&self, cmd: &str, repo: &str, installed: &str, extra: &[&str]) -> Vec<String> {
        let mut args: Vec<String> =
            ["update", cmd, "--repo", repo, "--trusted-root", &s(&self.root), "--state", &s(&self.state), "--platform", PLATFORM, "--installed", installed]
                .map(str::to_owned)
                .to_vec();
        args.extend(extra.iter().map(|x| (*x).to_owned()));
        args
    }
}

fn artifact(base: &Path, version: &str) -> PathBuf {
    let path = base.join("builds").join(version).join("4eve.bin");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(&path, format!("4eve {version} test build").repeat(64)).expect("write");
    path
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("mkdir");
    for entry in std::fs::read_dir(from).expect("read").flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy");
        }
    }
}

fn file_url(path: &Path) -> String {
    let p = s(path).replace('\\', "/");
    if p.starts_with('/') { format!("file://{p}") } else { format!("file:///{p}") }
}

/// A repository with one root key, published 0.2.0 (recommended) and a client trusting root 1.
fn simple(base: &Path) -> (Keys, Repo, PathBuf) {
    let keys = Keys::new(base, &["root", "targets", "snapshot", "timestamp"]);
    let repo = Repo { dir: base.join("repo") };
    ok(&[
        "dist",
        "init",
        &repo.path(),
        "--root-key",
        &keys.secret("root"),
        "--targets-key",
        &keys.public("targets"),
        "--snapshot-key",
        &keys.public("snapshot"),
        "--timestamp-key",
        &keys.public("timestamp"),
    ]);
    let all = keys.signing(&["targets", "snapshot", "timestamp"]);
    ok(&repo.publish(&artifact(base, "0.2.0"), "0.2.0", &all, &["--recommend"]));
    let trusted = base.join("shipped-root.json");
    std::fs::copy(repo.dir.join("metadata").join("1.root.json"), &trusted).expect("copy root");
    (keys, repo, trusted)
}

#[test]
fn a_threshold_root_signs_before_publication_and_clients_verify_every_artifact() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let keys = Keys::new(base, &["root-a", "root-b", "targets", "snapshot", "timestamp"]);
    let repo = Repo { dir: base.join("repo") };
    // Holder A creates the repository; holder B is known only by a public key file.
    let init = ok(&[
        "dist",
        "init",
        &repo.path(),
        "--root-key",
        &keys.secret("root-a"),
        "--root-key",
        &keys.public("root-b"),
        "--root-threshold",
        "2",
        "--targets-key",
        &keys.public("targets"),
        "--snapshot-key",
        &keys.public("snapshot"),
        "--timestamp-key",
        &keys.public("timestamp"),
    ]);
    assert_eq!((&init["signatures"], &init["threshold"], &init["complete"]), (&json!(1), &json!(2), &json!(false)), "{init}");
    let all = keys.signing(&["targets", "snapshot", "timestamp"]);
    let build = artifact(base, "0.2.0");
    assert_eq!(fails(&repo.publish(&build, "0.2.0", &all, &["--recommend"])), "UPDATE_ROOT_INCOMPLETE");
    assert_eq!(fails(&["dist", "sign-root", &repo.path(), "--key", &keys.secret("targets")]), "USAGE", "only root keys sign root metadata");
    assert_eq!(fails(&["dist", "sign-root", &repo.path(), "--key", &keys.public("root-b")]), "USAGE", "signing needs the secret key");
    let signed = ok(&["dist", "sign-root", &repo.path(), "--key", &keys.secret("root-b")]);
    assert_eq!((&signed["signatures"], &signed["complete"]), (&json!(2), &json!(true)), "{signed}");
    let again = ok(&["dist", "sign-root", &repo.path(), "--key", &keys.secret("root-b")]);
    assert_eq!(again["signatures"], 2, "a holder's second signature does not count twice");

    let published = ok(&repo.publish(&build, "0.2.0", &all, &["--recommend"]));
    assert_eq!((&published["targets_version"], &published["root_version"], &published["info"]["recommended"]), (&json!(1), &json!(1), &json!(true)));
    assert_eq!(fails(&repo.publish(&build, "0.2.0", &all, &[])), "DESTINATION_EXISTS", "published versions are immutable");
    let status = ok(&["dist", "status", &repo.path()]);
    assert_eq!(status["targets"].as_array().map(Vec::len), Some(1), "{status}");
    assert_eq!(status["published"]["verified_under_root"], 1);

    // The installation trusts root version 1, obtained separately from the repository.
    let shipped = base.join("shipped-root.json");
    std::fs::copy(repo.dir.join("metadata").join("1.root.json"), &shipped).expect("copy root");
    let client = Client::new(base, "client", &shipped);
    let check = ok(&client.cmd("check", &repo.path(), "0.1.0", &[]));
    assert_eq!((&check["action"], &check["recommended"]["version"], &check["expiry_enforced"]), (&json!("update"), &json!("0.2.0"), &json!(true)), "{check}");
    let out = base.join("fetched.bin");
    let fetched = ok(&client.cmd("fetch", &repo.path(), "0.1.0", &["--output", &s(&out)]));
    assert_eq!(std::fs::read(&out).expect("fetched"), std::fs::read(&build).expect("build"));
    assert_eq!(fetched["sanctioned_rollback"], false);
    assert_eq!(fails(&client.cmd("fetch", &repo.path(), "0.1.0", &["--output", &s(&out)])), "DESTINATION_EXISTS");
    let id = std::fs::read_to_string(client.state.join("installation-id")).expect("installation id");
    assert_eq!(id.trim().len(), 32);
    // Removable media are read through a file:// URL just the same.
    let via_url = ok(&client.cmd("check", &file_url(&repo.dir), "0.2.0", &[]));
    assert_eq!(via_url["action"], "up-to-date", "{via_url}");
    assert_eq!(std::fs::read_to_string(client.state.join("installation-id")).expect("id"), id, "the installation keeps its identifier");

    // A mirror that altered the artifact: the metadata verify, the artifact does not, nothing is written.
    let mirror = base.join("mirror");
    copy_dir(&repo.dir, &mirror);
    let stored = std::fs::read_dir(mirror.join("targets")).expect("targets").flatten().map(|e| e.path()).find(|p| s(p).ends_with("4eve.bin")).expect("stored");
    let mut bytes = std::fs::read(&stored).expect("stored");
    bytes[10] ^= 0x01;
    std::fs::write(&stored, bytes).expect("tamper");
    let fresh = Client::new(base, "client-mirror", &shipped);
    let refused = base.join("refused.bin");
    assert_eq!(fails(&fresh.cmd("fetch", &s(&mirror), "0.1.0", &["--output", &s(&refused)])), "UPDATE_VERIFICATION_FAILED");
    assert!(!refused.exists(), "a refused artifact is never written");
    // A mirror that altered signed metadata.
    let altered = base.join("altered");
    copy_dir(&repo.dir, &altered);
    let timestamp = altered.join("metadata").join("timestamp.json");
    let text = std::fs::read_to_string(&timestamp).expect("timestamp");
    std::fs::write(&timestamp, text.replacen("\"version\": 1", "\"version\": 7", 1)).expect("alter");
    assert_eq!(fails(&Client::new(base, "client-altered", &shipped).cmd("check", &s(&altered), "0.1.0", &[])), "UPDATE_VERIFICATION_FAILED");
    // A root that does not belong to this repository.
    let strangers = Keys::new(&base.join("strangers"), &["root", "targets", "snapshot", "timestamp"]);
    let other = base.join("other");
    ok(&[
        "dist",
        "init",
        &s(&other),
        "--root-key",
        &strangers.secret("root"),
        "--targets-key",
        &strangers.public("targets"),
        "--snapshot-key",
        &strangers.public("snapshot"),
        "--timestamp-key",
        &strangers.public("timestamp"),
    ]);
    let stranger = Client::new(base, "client-stranger", &other.join("metadata").join("1.root.json"));
    assert_eq!(fails(&stranger.cmd("check", &repo.path(), "0.1.0", &[])), "UPDATE_VERIFICATION_FAILED");
}

#[test]
fn rollback_freeze_downgrade_and_staged_rollout_are_enforced() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let (keys, repo, shipped) = simple(base);
    let all = keys.signing(&["targets", "snapshot", "timestamp"]);
    let client = Client::new(base, "client", &shipped);
    assert_eq!(ok(&client.cmd("check", &repo.path(), "0.2.0", &[]))["action"], "up-to-date");
    let stale = base.join("stale-mirror");
    copy_dir(&repo.dir, &stale);
    ok(&repo.publish(&artifact(base, "0.3.0"), "0.3.0", &all, &["--recommend"]));
    let check = ok(&client.cmd("check", &repo.path(), "0.2.0", &[]));
    assert_eq!((&check["action"], &check["recommended"]["version"]), (&json!("update"), &json!("0.3.0")), "{check}");
    assert_eq!(check["available"].as_array().map(Vec::len), Some(2));
    // A stale or malicious mirror cannot take this installation back to metadata it has outgrown.
    assert_eq!(fails(&client.cmd("check", &s(&stale), "0.2.0", &[])), "UPDATE_ROLLBACK");

    // A downgrade the signed metadata does not recommend needs an explicit operator decision.
    let older = base.join("older.bin");
    assert_eq!(fails(&client.cmd("fetch", &repo.path(), "0.3.0", &["--version", "0.2.0", "--output", &s(&older)])), "UPDATE_DOWNGRADE_REFUSED");
    assert!(!older.exists());
    let forced = ok(&client.cmd("fetch", &repo.path(), "0.3.0", &["--version", "0.2.0", "--allow-downgrade", "--output", &s(&older)]));
    assert_eq!(forced["sanctioned_rollback"], false);
    assert_eq!(std::fs::read(&older).expect("older"), std::fs::read(artifact(base, "0.2.0")).expect("build"));
    assert_eq!(fails(&client.cmd("fetch", &repo.path(), "0.3.0", &["--version", "9.9.9", "--output", &s(&base.join("none.bin"))])), "UPDATE_NOT_FOUND");

    // The trusted rollback procedure: the publisher recommends 0.2.0 again.
    ok(&repo.promote("0.2.0", &all, &[]));
    let rollback = ok(&client.cmd("check", &repo.path(), "0.3.0", &[]));
    assert_eq!(rollback["action"], "sanctioned-rollback", "{rollback}");
    let back = base.join("back.bin");
    let fetched = ok(&client.cmd("fetch", &repo.path(), "0.3.0", &["--output", &s(&back)]));
    assert_eq!((&fetched["version"], &fetched["sanctioned_rollback"]), (&json!("0.2.0"), &json!(true)));
    // A defective build is retracted: no installation can fetch it any more, even explicitly.
    let retract = |version: &str| {
        let mut args: Vec<String> = ["dist", "retract", &repo.path(), "--version", version, "--platform", PLATFORM].map(str::to_owned).to_vec();
        args.extend(all.iter().cloned());
        args
    };
    assert_eq!(fails(&retract("0.2.0")), "INVALID_STATE", "the recommended version stays until another is promoted");
    let retracted = ok(&retract("0.3.0"));
    assert_eq!(retracted["file_removed"], true, "{retracted}");
    let after = ok(&client.cmd("check", &repo.path(), "0.2.0", &[]));
    assert_eq!(after["available"].as_array().map(Vec::len), Some(1), "{after}");
    assert_eq!(fails(&client.cmd("fetch", &repo.path(), "0.2.0", &["--version", "0.3.0", "--output", &s(&base.join("retracted.bin"))])), "UPDATE_NOT_FOUND");
    assert_eq!(fails(&retract("0.3.0")), "UPDATE_NOT_FOUND");

    // Freeze protection: expired metadata are refused unless the operator accepts them explicitly.
    ok(&repo.publish(&artifact(base, "0.4.0"), "0.4.0", &all, &["--timestamp-expires", "2020-01-01T00:00:00Z"]));
    assert_eq!(fails(&client.cmd("check", &repo.path(), "0.2.0", &[])), "UPDATE_EXPIRED");
    let offline = ok(&client.cmd("check", &repo.path(), "0.2.0", &["--allow-expired"]));
    assert_eq!((&offline["expiry_enforced"], &offline["action"]), (&json!(false), &json!("up-to-date")), "{offline}");
    // Routine renewal with the timestamp key alone restores service.
    let renewed = ok(&["dist", "refresh", &repo.path(), "--key", &keys.secret("timestamp")]);
    assert_eq!((&renewed["scope"], &renewed["targets_version"]), (&json!("timestamp"), &offline["targets_version"]), "{renewed}");
    assert_eq!(ok(&client.cmd("check", &repo.path(), "0.2.0", &[]))["action"], "up-to-date");
    assert_eq!(fails(&["dist", "refresh", &repo.path(), "--key", &keys.secret("snapshot")]), "USAGE", "a snapshot key alone renews nothing");

    // Staged rollout: at 0% no installation receives the version unless it is chosen explicitly.
    ok(&repo.promote("0.4.0", &all, &["--rollout-percent", "0"]));
    let staged = ok(&client.cmd("check", &repo.path(), "0.2.0", &[]));
    assert_eq!((&staged["action"], &staged["recommended"]["in_rollout"]), (&json!("not-in-rollout"), &json!(false)), "{staged}");
    assert_eq!(fails(&client.cmd("fetch", &repo.path(), "0.2.0", &["--output", &s(&base.join("staged.bin"))])), "UPDATE_NOT_IN_ROLLOUT");
    ok(&client.cmd("fetch", &repo.path(), "0.2.0", &["--version", "0.4.0", "--output", &s(&base.join("chosen.bin"))]));
    ok(&repo.promote("0.4.0", &all, &["--rollout-percent", "100"]));
    assert_eq!(ok(&client.cmd("check", &repo.path(), "0.2.0", &[]))["action"], "update");
}

#[test]
fn keys_rotate_through_new_root_versions_that_installed_clients_follow() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let keys = Keys::new(base, &["root-a", "root-b", "root-c", "targets", "targets-2", "snapshot", "timestamp", "timestamp-2"]);
    let repo = Repo { dir: base.join("repo") };
    ok(&[
        "dist",
        "init",
        &repo.path(),
        "--root-key",
        &keys.secret("root-a"),
        "--root-key",
        &keys.secret("root-b"),
        "--root-threshold",
        "2",
        "--targets-key",
        &keys.public("targets"),
        "--snapshot-key",
        &keys.public("snapshot"),
        "--timestamp-key",
        &keys.public("timestamp"),
    ]);
    ok(&repo.publish(&artifact(base, "1.0.0"), "1.0.0", &keys.signing(&["targets", "snapshot", "timestamp"]), &["--recommend"]));
    let shipped = base.join("shipped-root.json");
    std::fs::copy(repo.dir.join("metadata").join("1.root.json"), &shipped).expect("copy root");
    let client = Client::new(base, "client", &shipped);
    assert_eq!(ok(&client.cmd("check", &repo.path(), "0.9.0", &[]))["action"], "update");
    let before_rotation = base.join("before-rotation");
    copy_dir(&repo.dir, &before_rotation);

    // The timestamp key is lost and root holder B leaves: draft root version 2.
    let draft = ok(&[
        "dist",
        "rotate",
        &repo.path(),
        "--root-key",
        &keys.public("root-a"),
        "--root-key",
        &keys.public("root-c"),
        "--timestamp-key",
        &keys.public("timestamp-2"),
    ]);
    assert_eq!((&draft["version"], &draft["draft"], &draft["signatures"], &draft["complete"]), (&json!(2), &json!(true), &json!(0), &json!(false)), "{draft}");
    assert_eq!(draft["previous"], json!({"version": 1, "signatures": 0, "threshold": 2}));
    assert!(repo.dir.join("root-draft").join("2.root.json").is_file());
    assert!(!repo.dir.join("metadata").join("2.root.json").exists(), "mirrors never see an unsigned root");
    assert_eq!(ok(&client.cmd("check", &repo.path(), "1.0.0", &[]))["root_version"], 1, "clients are unaffected while the draft is signed");
    assert_eq!(fails(&["dist", "rotate", &repo.path(), "--root-threshold", "1"]), "DESTINATION_EXISTS", "one draft at a time");
    let status = ok(&["dist", "status", &repo.path()]);
    assert_eq!(status["draft"]["version"], 2, "{status}");

    let a = ok(&["dist", "sign-root", &repo.path(), "--key", &keys.secret("root-a")]);
    assert_eq!((&a["signatures"], &a["previous"]["signatures"]), (&json!(1), &json!(1)), "{a}");
    let b = ok(&["dist", "sign-root", &repo.path(), "--key", &keys.secret("root-b")]);
    assert_eq!(
        (&b["signatures"], &b["previous"]["signatures"], &b["complete"]),
        (&json!(1), &json!(2), &json!(false)),
        "the retiring holder approves the handover: {b}"
    );
    assert_eq!(fails(&["dist", "sign-root", &repo.path(), "--key", &keys.secret("timestamp")]), "USAGE");
    let c = ok(&["dist", "sign-root", &repo.path(), "--key", &keys.secret("root-c")]);
    assert_eq!((&c["signatures"], &c["complete"], &c["draft"]), (&json!(2), &json!(true), &json!(false)), "{c}");
    assert!(repo.dir.join("metadata").join("2.root.json").is_file());
    assert!(!repo.dir.join("root-draft").exists());

    // Until the timestamp is signed with the new key, root 2 does not accept the repository.
    assert_eq!(fails(&client.cmd("check", &repo.path(), "1.0.0", &[])), "UPDATE_VERIFICATION_FAILED");
    assert_eq!(fails(&["dist", "refresh", &repo.path(), "--key", &keys.secret("timestamp")]), "USAGE", "the lost key signs nothing new");
    let renewed = ok(&["dist", "refresh", &repo.path(), "--key", &keys.secret("timestamp-2")]);
    assert_eq!((&renewed["scope"], &renewed["root_version"], &renewed["verified_under_root"]), (&json!("timestamp"), &json!(2), &json!(1)), "{renewed}");
    let followed = ok(&client.cmd("check", &repo.path(), "1.0.0", &[]));
    assert_eq!(
        (&followed["root_version"], &followed["action"]),
        (&json!(2), &json!("up-to-date")),
        "the client follows root 2 with its shipped root 1: {followed}"
    );
    // A mirror frozen before the rotation cannot hold the client on the retired timestamp key.
    assert_eq!(fails(&client.cmd("check", &s(&before_rotation), "1.0.0", &[])), "UPDATE_VERIFICATION_FAILED");
    assert_eq!(ok(&["dist", "status", &repo.path()])["published"]["verified_under_root"], 2);

    // Rotating the targets key needs every role re-signed before the next publication.
    ok(&["dist", "rotate", &repo.path(), "--targets-key", &keys.public("targets-2")]);
    ok(&["dist", "sign-root", &repo.path(), "--key", &keys.secret("root-a")]);
    let three = ok(&["dist", "sign-root", &repo.path(), "--key", &keys.secret("root-c")]);
    assert_eq!((&three["version"], &three["complete"]), (&json!(3), &json!(true)), "{three}");
    assert_eq!(fails(&["dist", "refresh", &repo.path(), "--key", &keys.secret("timestamp-2")]), "USAGE", "targets still carry the old key's signature");
    let new_keys = keys.signing(&["targets-2", "snapshot", "timestamp-2"]);
    assert_eq!(fails(&repo.publish(&artifact(base, "1.1.0"), "1.1.0", &keys.signing(&["targets", "snapshot", "timestamp-2"]), &[])), "USAGE");
    let all =
        ok(&["dist", "refresh", &repo.path(), "--key", &keys.secret("targets-2"), "--key", &keys.secret("snapshot"), "--key", &keys.secret("timestamp-2")]);
    assert_eq!((&all["scope"], &all["verified_under_root"], &all["root_version"]), (&json!("all"), &json!(2), &json!(3)), "{all}");
    ok(&repo.publish(&artifact(base, "1.1.0"), "1.1.0", &new_keys, &["--recommend"]));
    let latest = ok(&client.cmd("check", &repo.path(), "1.0.0", &[]));
    assert_eq!((&latest["root_version"], &latest["action"], &latest["recommended"]["version"]), (&json!(3), &json!("update"), &json!("1.1.0")), "{latest}");
    // A new installation shipped with root 1 walks the whole chain.
    let newcomer = Client::new(base, "newcomer", &shipped);
    assert_eq!(ok(&newcomer.cmd("check", &repo.path(), "1.0.0", &[]))["root_version"], 3);
    // Also over HTTP, where the next root version that does not exist yet answers 404.
    let remote = Client::new(base, "newcomer-http", &shipped);
    assert_eq!(ok(&remote.cmd("check", &serve(&repo.dir, None), "1.0.0", &[]))["root_version"], 3);
}

/// A minimal HTTP server on this machine for the files under `dir` (GET, one request per
/// connection), or, with `redirect`, one that sends every request to another address.
fn serve(dir: &Path, redirect: Option<&str>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = format!("http://{}/", listener.local_addr().expect("addr"));
    let (dir, redirect) = (dir.to_owned(), redirect.map(str::to_owned));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (dir, redirect) = (dir.clone(), redirect.clone());
            std::thread::spawn(move || answer(stream, &dir, redirect.as_deref()));
        }
    });
    address
}

fn answer(mut stream: std::net::TcpStream, dir: &Path, redirect: Option<&str>) {
    use std::io::{BufRead, Write};
    let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
    let mut request = String::new();
    let _ = reader.read_line(&mut request);
    let mut header = String::new();
    while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
        header.clear();
    }
    let path = request.split_whitespace().nth(1).unwrap_or("/").trim_start_matches('/').to_owned();
    let file = if path.split('/').any(|p| p == "..") { None } else { std::fs::read(dir.join(&path)).ok() };
    let (head, body) = match (redirect, file) {
        (Some(to), _) => (format!("302 Found\r\nLocation: {to}{path}\r\nContent-Length: 0"), Vec::new()),
        (None, Some(bytes)) => (format!("200 OK\r\nContent-Length: {}", bytes.len()), bytes),
        (None, None) => ("404 Not Found\r\nContent-Length: 0".to_owned(), Vec::new()),
    };
    let _ = stream.write_all(format!("HTTP/1.1 {head}\r\nConnection: close\r\n\r\n").as_bytes());
    let _ = stream.write_all(&body);
}

#[test]
fn repositories_served_over_http_are_verified_like_local_copies() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let (_keys, repo, shipped) = simple(base);
    let client = Client::new(base, "client", &shipped);
    let address = serve(&repo.dir, None);
    let check = ok(&client.cmd("check", &address, "0.1.0", &[]));
    assert_eq!((&check["action"], &check["recommended"]["version"], &check["repository"]), (&json!("update"), &json!("0.2.0"), &json!(address)), "{check}");
    let out = base.join("fetched.bin");
    ok(&client.cmd("fetch", &address, "0.1.0", &["--output", &s(&out)]));
    assert_eq!(std::fs::read(&out).expect("fetched"), std::fs::read(artifact(base, "0.2.0")).expect("build"));

    // A server that altered the artifact: the metadata verify, the artifact does not; nothing is written.
    let mirror = base.join("mirror");
    copy_dir(&repo.dir, &mirror);
    let stored = std::fs::read_dir(mirror.join("targets")).expect("targets").flatten().map(|e| e.path()).find(|p| s(p).ends_with("4eve.bin")).expect("stored");
    let mut bytes = std::fs::read(&stored).expect("stored");
    bytes[10] ^= 0x01;
    std::fs::write(&stored, bytes).expect("tamper");
    let refused = base.join("refused.bin");
    let tampered = Client::new(base, "client-tampered", &shipped);
    assert_eq!(fails(&tampered.cmd("fetch", &serve(&mirror, None), "0.1.0", &["--output", &s(&refused)])), "UPDATE_VERIFICATION_FAILED");
    assert!(!refused.exists(), "a refused artifact is never written");

    // Redirects are not followed: the address the operator gave is the address read.
    let redirected = Client::new(base, "client-redirected", &shipped);
    assert_eq!(fails(&redirected.cmd("check", &serve(&repo.dir, Some(&address)), "0.1.0", &[])), "UPDATE_UNAVAILABLE");
    // Plain HTTP beyond this machine needs an explicit decision, taken before anything is contacted.
    assert_eq!(fails(&client.cmd("check", "http://192.0.2.1/updates", "0.1.0", &[])), "HTTP_NOT_ALLOWED");
    // An address where nothing answers is unavailable, not invalid.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        format!("http://{}/", listener.local_addr().expect("addr"))
    };
    assert_eq!(fails(&client.cmd("check", &closed, "0.1.0", &[])), "UPDATE_UNAVAILABLE");
}
