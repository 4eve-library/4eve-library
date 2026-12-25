//! The local node's HTTP API, exercised against a real server process.

mod support;

use assert_cmd::Command as Cmd;
use serde_json::Value;
use std::path::Path;
use std::sync::OnceLock;
use support::{Node, get, request, start};
fn demo() -> &'static Path {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIR.get_or_init(|| {
        let tmp = tempfile::tempdir().expect("tmp");
        Cmd::cargo_bin("4eve").expect("bin").args(["demo", "--workdir"]).arg(tmp.path().join("demo")).assert().success();
        tmp
    })
    .path()
}

fn edition_id(node: &Node, title: &str) -> String {
    let body = format!("{{\"query\": \"\\\"{title}\\\"\", \"page_size\": 50}}");
    let reply = request(node, "POST", "/api/v1/catalogs/demo/search", &[], Some(&body));
    let r = reply.json();
    let found = r["groups"].as_array().map(|g| g.iter().flat_map(|g| g["editions"].as_array().cloned().unwrap_or_default()).find(|e| e["title"] == title));
    match found.flatten() {
        Some(e) => e["edition_id"].as_str().expect("edition_id").to_owned(),
        None => panic!("{title} not found: status {} body {}", reply.status, String::from_utf8_lossy(&reply.body)),
    }
}

#[test]
fn demo_collection_audits_as_valid_after_withdrawal() {
    let out = Cmd::cargo_bin("4eve")
        .expect("bin")
        .args(["--json", "audit", "--collection", "demo", "--root"])
        .arg(demo().join("demo").join("library"))
        .output()
        .expect("run");
    let v: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(v["bundle"]["outcome"], "valid", "withdrawn bytes must leave the public bundle: {}", v["bundle"]["findings"]);
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn api_enforces_policy_ranges_and_visibility() {
    let node = start(&demo().join("demo").join("library"), &[]);
    let health = get(&node, "/api/v1/health");
    assert_eq!(health.status, 200);
    assert_eq!(health.header("referrer-policy"), Some("no-referrer"));
    let h = health.json();
    assert!(h["catalogs"].as_array().expect("c").iter().all(|c| c["outcome"] == "valid"));
    assert_eq!(h["ready"], true);
    assert!(h["storage"]["available_bytes"].as_u64().is_some_and(|b| b > 0));
    assert!(h["custody"]["objects"].as_u64().is_some_and(|n| n > 0), "aggregate custody metrics for a workspace: {h}");
    assert_eq!(h["custody"]["damaged"], 0);
    assert!(!h.to_string().contains("vault"), "no storage paths are exposed");
    assert_eq!(get(&node, "/api/v1/ready").status, 200);
    let url = format!("http://{}", node.addr);
    let probe = Cmd::cargo_bin("4eve").expect("bin").args(["--json", "probe", "--ready", "--url", &url]).output().expect("probe");
    assert_eq!(probe.status.code(), Some(0), "probe answers without other tools: {}", String::from_utf8_lossy(&probe.stderr));
    let answer: Value = serde_json::from_slice(&probe.stdout).expect("probe json");
    assert_eq!(answer["http_status"], 200);
    let gone = Cmd::cargo_bin("4eve").expect("bin").args(["probe", "--url", &format!("http://127.0.0.1:{}", support::free_port())]).output().expect("probe");
    assert_eq!(gone.status.code(), Some(10), "an unreachable node is exit 10");

    assert_eq!(request(&node, "GET", "/api/v1/health", &[("Host", "evil.example")], None).status, 421, "DNS-rebinding guard");
    assert_eq!(
        request(&node, "POST", "/api/v1/catalogs/demo/search", &[("Origin", "http://evil.example")], Some("{}")).status,
        403,
        "cross-origin writes refused"
    );

    let lighthouse = edition_id(&node, "The Lighthouse Keeper's Almanac (large print, reading-room copy)");
    let detail = get(&node, &format!("/api/v1/catalogs/demo/editions/{lighthouse}")).json();
    let restricted = &detail["artifacts"][0];
    assert_eq!(restricted["actions"]["read"]["allowed"], false);
    assert_eq!(restricted["actions"]["read"]["reason_code"], "RIGHTS_AUDIENCE");
    let digest = restricted["sha256"].as_str().expect("sha").to_owned();
    let original =
        detail["other_editions"].as_array().expect("others").iter().find(|e| e["edition_statement"] == "First edition").expect("first edition")["id"]
            .as_str()
            .expect("id")
            .to_owned();
    let original_detail = get(&node, &format!("/api/v1/catalogs/demo/editions/{original}")).json();
    let public_art = &original_detail["artifacts"][0];
    assert_eq!(public_art["sha256"], digest.as_str(), "the large print copy shares the first edition's exact bytes");
    let raw = |artifact: &str| get(&node, &format!("/api/v1/catalogs/demo/objects/sha256/{digest}?artifact={artifact}")).status;
    assert_eq!(raw(restricted["id"].as_str().expect("id")), 403, "A03: identical public bytes never authorize the restricted edition");
    assert_eq!(raw(public_art["id"].as_str().expect("id")), 200);
    assert_eq!(get(&node, &format!("/api/v1/catalogs/demo/objects/sha256/{digest}")).status, 400, "raw access must name its authorizing artifact");

    let content = format!("/api/v1/catalogs/demo/artifacts/{}/content", public_art["id"].as_str().expect("id"));
    let full = get(&node, &content);
    assert_eq!(full.status, 200);
    assert_eq!(full.header("x-4eve-sha256"), Some(digest.as_str()));
    let part = request(&node, "GET", &content, &[("Range", "bytes=4-13")], None);
    assert_eq!(part.status, 206);
    assert_eq!(part.body, full.body[4..14].to_vec());
    assert_eq!(request(&node, "GET", &content, &[("Range", "bytes=99999-")], None).status, 416);
    let etag = full.header("etag").expect("etag").to_owned();
    assert_eq!(request(&node, "GET", &content, &[("If-None-Match", &etag)], None).status, 304);

    let atlas = get(&node, &format!("/api/v1/catalogs/demo/editions/{}", edition_id(&node, "Atlas of Unbuilt Bridges"))).json();
    assert_eq!(atlas["actions"]["read"]["reason_code"], "NO_FILES", "metadata-only listing explains why reading is unavailable");
    let delta = get(&node, &format!("/api/v1/catalogs/demo/editions/{}", edition_id(&node, "Letters from the Delta"))).json();
    assert_eq!(delta["actions"]["read"]["allowed"], true, "time-limited loan readable before expiry");
    assert_eq!(delta["actions"]["save_offline"]["allowed"], false, "never saved offline: the grant expires");

    let search = request(&node, "POST", "/api/v1/catalogs/demo/search", &[], Some("{\"query\": \"Archivist Withdrawn\"}")).json();
    assert_eq!(search["total_editions"], 0, "held and withdrawn items are invisible");
    let hits = request(&node, "POST", "/api/v1/catalogs/demo/search", &[], Some("{\"query\": \"winter bees\"}")).json();
    let hit = &hits["groups"][0]["editions"][0];
    assert!(hit["license"].is_string() && hit.get("source").is_some(), "hits name their rights and source: {hit}");

    let catalog = get(&node, "/api/v1/catalogs/demo").json();
    let featured: Vec<&str> = catalog["featured"].as_array().expect("featured").iter().filter_map(|e| e["title"].as_str()).collect();
    assert_eq!(featured.len(), 4, "editorial selections are published with the release: {featured:?}");
    assert!(!featured.contains(&"The Withdrawn Map"));
    let first: Vec<&Value> = catalog["recent"].as_array().expect("recent").iter().map(|e| &e["first_release"]).collect();
    assert!(!first.is_empty() && first.iter().all(|n| **n == 1), "editions first published in release 1 keep that number in release 2: {first:?}");

    let mill = get(&node, &format!("/api/v1/catalogs/demo/editions/{}", edition_id(&node, "Register of the Old Mill, 1887"))).json();
    let picked = mill["actions"]["read"]["artifact"].as_str().expect("readable");
    let scan = mill["artifacts"].as_array().expect("artifacts").iter().find(|a| a["id"] == picked).expect("picked artifact");
    assert!(
        scan["derived_from"].is_null() && scan["media_type"].as_str().is_some_and(|m| m.starts_with("image/")),
        "the original scan opens first, not its OCR"
    );

    assert!(get(&node, "/api/v1/catalogs/demo/opds").json()["publications"].as_array().expect("p").len() >= 10);
    let bib = get(&node, &format!("/api/v1/catalogs/demo/editions/{original}/citation?format=bibtex&locator=page%3D2"));
    assert!(String::from_utf8_lossy(&bib.body).contains("@book{"));
}

#[test]
fn configured_host_names_and_https_origins_are_accepted_and_nothing_else() {
    let node = support::start_with(&demo().join("demo").join("library"), &["--host-name", "Library.Example:8443"], &[]);
    assert_eq!(request(&node, "GET", "/api/v1/health", &[("Host", "library.example:8443")], None).status, 200, "a configured name");
    assert_eq!(request(&node, "GET", "/api/v1/health", &[("Host", "library.example")], None).status, 421, "names match exactly, port included");
    let search = r#"{"q":"river"}"#;
    let path = "/api/v1/catalogs/demo/search";
    let via_proxy = [("Host", "library.example:8443"), ("Origin", "https://library.example:8443"), ("Content-Type", "application/json")];
    assert_eq!(request(&node, "POST", path, &via_proxy, Some(search)).status, 200, "a browser behind an HTTPS proxy may search");
    let own = format!("http://{}", node.addr);
    assert_eq!(request(&node, "POST", path, &[("Origin", own.as_str()), ("Content-Type", "application/json")], Some(search)).status, 200);
    let forged = [("Host", "library.example:8443"), ("Origin", "https://evil.example"), ("Content-Type", "application/json")];
    assert_eq!(request(&node, "POST", path, &forged, Some(search)).status, 403, "another site cannot write");
    let bad = Cmd::cargo_bin("4eve").expect("bin").args(["serve", "--host-name", "https://library.example/"]).output().expect("serve");
    assert_eq!(bad.status.code(), Some(2), "a URL is not a host name");
}

#[test]
fn expiry_is_enforced_with_a_simulated_clock() {
    // A separate workspace: the node persists the clock high-water mark, so a simulated future
    // date would (correctly) make later real-time requests on the same workspace fail closed.
    let tmp = tempfile::tempdir().expect("tmp");
    Cmd::cargo_bin("4eve").expect("bin").args(["demo", "--workdir"]).arg(tmp.path().join("demo")).assert().success();
    let node = start(&tmp.path().join("demo").join("library"), &[("FOUR_EVE_SIMULATED_TIME", "2027-02-15T00:00:00Z")]);
    let id = edition_id(&node, "Letters from the Delta");
    let delta = get(&node, &format!("/api/v1/catalogs/demo/editions/{id}")).json();
    assert_eq!(delta["actions"]["read"]["allowed"], false);
    assert_eq!(delta["actions"]["read"]["reason_code"], "RIGHTS_EXPIRED");
    let art = delta["artifacts"][0]["id"].as_str().expect("id").to_owned();
    assert_eq!(get(&node, &format!("/api/v1/catalogs/demo/artifacts/{art}/content")).status, 403);
}

#[cfg(feature = "intelligence")]
#[test]
fn research_assistant_is_opt_in_validated_and_answers_only_from_permitted_passages() {
    let library = demo().join("demo").join("library");
    let off = start(&library, &[]);
    let refused = request(&off, "POST", "/api/v1/catalogs/demo/ask", &[], Some(r#"{"question": "When is the lamp cleaned?"}"#));
    assert_eq!(refused.status, 501, "not offered unless the operator enables it");
    assert_eq!(refused.json()["code"], "FEATURE_UNAVAILABLE");
    assert_eq!(get(&off, "/api/v1/catalogs/demo").json()["assistant"], false);
    drop(off);

    let node = support::start_with(&library, &["--assistant"], &[]);
    let listed = get(&node, "/api/v1/catalogs").json();
    assert!(listed["catalogs"].as_array().expect("catalogs").iter().all(|c| c["assistant"] == true));
    let ask = |body: &str| request(&node, "POST", "/api/v1/catalogs/demo/ask", &[], Some(body));
    let lamp = ask(r#"{"question": "When is the lamp cleaned?"}"#);
    assert_eq!(lamp.status, 200);
    assert_eq!(lamp.header("cache-control"), Some("no-store"), "answers are never cached");
    let lamp = lamp.json();
    assert_eq!(lamp["status"], "answered", "{lamp}");
    assert_eq!(lamp["statements"][0]["quote"], "The lamp is cleaned at four.");
    assert!(lamp["statements"][0]["citation"]["locator"].as_str().is_some_and(|l| l.starts_with("4eve:col_") && l.contains("#passage=")));
    // Reading permission is not machine-processing permission (Letters from the Delta).
    let ferry = ask(r#"{"question": "How often does the ferry run?"}"#).json();
    assert_eq!(ferry["status"], "abstained", "{ferry}");
    let april = ask(r#"{"question": "Who replaced the keeper in April?"}"#).json();
    assert_eq!(april["statements"][0]["citation"]["title"], "The Lighthouse Keeper's Almanac", "the revised public edition answers: {april}");
    let large_print =
        ask(r#"{"question": "When is the lamp cleaned?", "sources": ["The Lighthouse Keeper's Almanac (large print, reading-room copy)"]}"#).json();
    assert_eq!(large_print["status"], "abstained", "a listed but restricted copy yields nothing: {large_print}");
    for bad in [
        "{}".to_owned(),
        r#"{"question": "  "}"#.to_owned(),
        r#"{"question": "x", "verbose": true}"#.to_owned(),
        r#"{"question": "x", "k": 0}"#.to_owned(),
        r#"{"question": "x", "max_quotes": 9}"#.to_owned(),
        format!(r#"{{"question": "{}"}}"#, "a".repeat(501)),
    ] {
        let r = ask(&bad);
        assert_eq!(r.status, 400, "{bad}");
        assert_eq!(r.json()["code"], "QUESTION_INVALID");
    }
    assert_eq!(request(&node, "POST", "/api/v1/catalogs/demo/ask", &[("Origin", "http://evil.example")], Some(r#"{"question": "x"}"#)).status, 403);
    assert_eq!(request(&node, "POST", "/api/v1/catalogs/nope/ask", &[], Some(r#"{"question": "x"}"#)).status, 404);
}

/// A node keeps serving when whoever started it stops reading its output: a parent that closed
/// the pipe after reading the address, or `4eve serve | head -1`. It used to panic on its
/// start-up report ("failed printing to stdout") and exit, leaving its followers unreachable.
#[test]
fn a_node_keeps_serving_when_nobody_reads_its_output() {
    use std::io::{Read, Write};
    let library = demo().join("demo").join("library");
    let addr = format!("127.0.0.1:{}", support::free_port());
    let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin("4eve"))
        .args(["--json", "serve", "--listen", &addr, "--root"])
        .arg(&library)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn");
    drop(child.stdout.take());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
    let mut answered = false;
    while !answered && std::time::Instant::now() < deadline {
        if let Ok(Some(status)) = child.try_wait() {
            panic!("the node ended when nobody read its output: {status}");
        }
        if let Ok(mut stream) = std::net::TcpStream::connect(&addr) {
            let _ = write!(stream, "GET /api/v1/health HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
            let mut text = String::new();
            let _ = stream.read_to_string(&mut text);
            answered = text.starts_with("HTTP/1.1 200");
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let still_running = matches!(child.try_wait(), Ok(None));
    let _ = child.kill();
    let _ = child.wait();
    assert!(answered && still_running, "answered {answered}, still running {still_running}");
}
/// Requests take a snapshot of the release they serve: a slow request (here a question that takes
/// four seconds, through a debug-build test hook) holds up no other reader of the catalog.
#[cfg(all(feature = "intelligence", debug_assertions))]
#[test]
fn a_slow_question_never_holds_up_other_readers() {
    let library = demo().join("demo").join("library");
    let node = support::start_with(&library, &["--assistant"], &[("FOUR_EVE_TEST_ASK_DELAY_MS", "4000")]);
    assert_eq!(get(&node, "/api/v1/catalogs/demo/search?q=lighthouse").status, 200, "warm the index");
    std::thread::scope(|s| {
        let asking = s.spawn(|| request(&node, "POST", "/api/v1/catalogs/demo/ask", &[], Some(r#"{"question": "When is the lamp cleaned?"}"#)));
        std::thread::sleep(std::time::Duration::from_millis(500));
        let started = std::time::Instant::now();
        let search = get(&node, "/api/v1/catalogs/demo/search?q=lighthouse");
        let catalog = get(&node, "/api/v1/catalogs/demo");
        let waited = started.elapsed();
        assert_eq!((search.status, catalog.status), (200, 200));
        assert!(waited < std::time::Duration::from_millis(2000), "readers waited {waited:?} behind a question");
        assert_eq!(asking.join().expect("ask").status, 200);
    });
}
