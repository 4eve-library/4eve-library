//! Curator tools: editorial selections are curator-only, limited to reviewed editions and
//! published with the next signed release (never silently); descriptions from several sources
//! are compared side by side and grouped under one work reversibly.

use assert_cmd::Command;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn run(args: &[&str]) -> (i32, Value, String) {
    let out = Command::cargo_bin("4eve").expect("binary").args(args).env_remove("FOUR_EVE_ROOT").env_remove("FOUR_EVE_SIMULATED_TIME").output().expect("run");
    let json = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (out.status.code().unwrap_or(-1), json, String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn featured_selections_are_curator_only_reviewed_and_released() {
    let tmp = tempfile::tempdir().expect("tmp");
    let root = tmp.path().join("library");
    let r = root.display().to_string();
    let ok = |args: &[&str]| {
        let (code, json, err) = run(args);
        assert_eq!(code, 0, "{args:?} failed: {err} {json}");
        json
    };
    ok(&["--json", "init", "--root", &r, "--demo"]);
    ok(&["--json", "identity", "create", "curator-a", "--role", "curator", "--root", &r]);
    ok(&["--json", "identity", "create", "reviewer-b", "--role", "rights-reviewer", "--root", &r]);
    ok(&["--json", "collection", "create", "demo", "--title", "Fixture", "--curator", "curator-a", "--root", &r]);
    let fixture = repo().join("fixtures").join("recovery").display().to_string();
    ok(&["--json", "import", &fixture, "--collection", "demo", "--stage", "--as", "curator-a", "--root", &r]);
    let items = ok(&["--json", "review", "list", "--collection", "demo", "--root", &r]);
    let items: Vec<(String, String)> = items
        .as_array()
        .expect("items")
        .iter()
        .map(|i| (i["item_id"].as_str().expect("id").to_owned(), i["edition_id"].as_str().expect("edition").to_owned()))
        .collect();
    let (first_item, first) = &items[0];
    let (_, second) = &items[1];

    let (code, _, _) = run(&["--json", "collection", "feature", "demo", "--edition", first, "--as", "curator-a", "--root", &r]);
    assert_eq!(code, 5, "staged (unreviewed) editions cannot be featured");
    ok(&["--json", "review", "approve", first_item, "--as", "reviewer-b", "--reason", "ok", "--root", &r]);
    let (code, _, _) = run(&["--json", "collection", "feature", "demo", "--edition", first, "--as", "reviewer-b", "--root", &r]);
    assert_eq!(code, 5, "only curators choose editorial selections");
    let (code, _, _) = run(&["--json", "collection", "feature", "demo", "--edition", "edn_aaaaaaaaaaaaaaaaaaaaaaaaaa", "--as", "curator-a", "--root", &r]);
    assert_eq!(code, 11, "unknown editions are refused");
    let (code, _, _) = run(&["--json", "collection", "feature", "demo", "--edition", first, "--edition", first, "--as", "curator-a", "--root", &r]);
    assert_eq!(code, 2, "duplicates are refused");
    let row = ok(&["--json", "collection", "feature", "demo", "--edition", first, "--as", "curator-a", "--root", &r]);
    assert_eq!(row["featured"], serde_json::json!([first]));

    ok(&["--json", "release", "create", "--collection", "demo", "--as", "curator-a", "--root", &r]);
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(root.join("collections").join("demo").join("releases").join("1").join("release.json")).expect("manifest"))
            .expect("json");
    assert_eq!(manifest["collection"]["x-4eve-featured"], serde_json::json!([first]), "selections are part of the signed release");
    assert!(!manifest.to_string().contains(second.as_str()), "unapproved editions are not released at all");

    ok(&["--json", "collection", "feature", "demo", "--as", "curator-a", "--root", &r]);
    ok(&["--json", "release", "create", "--collection", "demo", "--as", "curator-a", "--root", &r]);
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(root.join("collections").join("demo").join("releases").join("2").join("release.json")).expect("manifest"))
            .expect("json");
    assert!(manifest["collection"].get("x-4eve-featured").is_none(), "cleared selections disappear from the next release");
}

/// The edition record of `edition` in a release, read from its signed segments.
fn released_edition(bundle: &Path, sequence: u64, edition: &str) -> Value {
    let segments = bundle.join("releases").join(sequence.to_string()).join("segments");
    for entry in std::fs::read_dir(&segments).expect("segments").flatten() {
        let text = std::fs::read_to_string(entry.path()).expect("segment");
        for line in text.lines() {
            let record: Value = serde_json::from_str(line).unwrap_or(Value::Null);
            if record["id"] == edition && record.get("work_id").is_some() {
                return record;
            }
        }
    }
    panic!("{edition} is not in release {sequence}");
}

#[test]
fn descriptions_from_two_sources_are_compared_and_grouped_reversibly() {
    let tmp = tempfile::tempdir().expect("tmp");
    let root = tmp.path().join("library");
    let r = root.display().to_string();
    let ok = |args: &[&str]| {
        let (code, json, err) = run(args);
        assert_eq!(code, 0, "{args:?} failed: {err} {json}");
        json
    };
    ok(&["--json", "init", "--root", &r, "--demo"]);
    ok(&["--json", "identity", "create", "curator-a", "--role", "curator", "--root", &r]);
    ok(&["--json", "identity", "create", "reviewer-b", "--role", "rights-reviewer", "--root", &r]);
    ok(&["--json", "identity", "create", "auditor-c", "--role", "auditor", "--root", &r]);
    ok(&["--json", "collection", "create", "demo", "--title", "Fixture", "--curator", "curator-a", "--root", &r]);
    let fixture = repo().join("fixtures").join("recovery");
    ok(&["--json", "import", &fixture.display().to_string(), "--collection", "demo", "--stage", "--as", "curator-a", "--root", &r]);

    // A second source describes River differently, with the same bytes, under its own work.
    let second = tmp.path().join("second-source");
    std::fs::create_dir_all(&second).expect("dir");
    std::fs::copy(fixture.join("river.txt"), second.join("river.txt")).expect("copy");
    let manifest = serde_json::json!({
        "schema": "4eve.import/1",
        "source": {"name": "Second test source", "terms": "Test-only permission for the purposes test and demo; not a public license.", "provenance": "Written for the curation test."},
        "works": [{"key": "river-b", "titles": [{"value": "River", "lang": "en"}], "contributors": [{"name": "A second cataloguer", "role": "author"}], "original_language": "en"}],
        "editions": [{
            "key": "river-b-en", "work": "river-b", "title": "River", "language": "en",
            "date": {"value": "2025", "precision": "year"}, "publisher": "Second test source",
            "files": [{"path": "river.txt", "media_type": "text/plain; charset=utf-8", "role": "original", "label": "river.txt", "text_access": "text"}],
            "rights": {"basis": "test-only", "statement": "Test-only permission; not a public license.", "license": "LicenseRef-4eve-test-only", "attribution": "Second test source",
                "grants": [{"actions": ["hold", "copy", "preserve", "index", "display_metadata", "offline_export"], "audience": "public", "territories": ["*"]}]}
        }]
    });
    std::fs::write(second.join("4eve-import.json"), serde_json::to_vec_pretty(&manifest).expect("json")).expect("write");
    let staged = ok(&["--json", "import", &second.display().to_string(), "--collection", "demo", "--stage", "--as", "curator-a", "--root", &r]);
    let second_item = staged["staged"][0]["item_id"].as_str().expect("staged item").to_owned();
    let second_edition = staged["staged"][0]["edition_id"].as_str().expect("staged edition").to_owned();
    let items = ok(&["--json", "review", "list", "--collection", "demo", "--root", &r]);
    let rivers: Vec<(String, String)> = items
        .as_array()
        .expect("items")
        .iter()
        .filter(|i| i["title"] == "River")
        .map(|i| (i["item_id"].as_str().expect("id").to_owned(), i["edition_id"].as_str().expect("edition").to_owned()))
        .collect();
    assert_eq!(rivers.len(), 2, "both descriptions are kept: {items}");
    let (first_item, first_edition) = rivers.iter().find(|(item, _)| *item != second_item).cloned().expect("the first River");
    let (second_item, second_edition) = (&second_item, &second_edition);
    let (first_item, first_edition) = (&first_item, &first_edition);
    let c = ok(&["--json", "review", "compare", second_item, "--root", &r]);
    let sides = c["sides"].as_array().expect("sides");
    assert_eq!(sides.len(), 2, "only the likely match is shown: {c}");
    assert_eq!(sides[1]["edition_id"], first_edition.as_str());
    assert_eq!(sides[1]["matches"], serde_json::json!(["same-bytes", "same-title"]), "exact bytes and the bibliographic match are told apart");
    let field = |c: &Value, name: &str| c["fields"].as_array().expect("fields").iter().find(|f| f["field"] == name).cloned().expect("field");
    assert_eq!(field(&c, "files")["same"], true);
    assert_eq!(field(&c, "publisher")["same"], false);
    assert_eq!(field(&c, "work")["same"], false);
    assert_eq!(field(&c, "source")["values"][1], "4Eve Library mandatory recovery fixture (Written for the 4eve-library repository (fixtures/recovery).)");

    // Grouping is for the collection's staff, and reversible.
    let (code, _, _) = run(&["--json", "review", "group", second_item, "--with", first_edition, "--as", "auditor-c", "--root", &r]);
    assert_eq!(code, 5, "auditors read; they do not regroup");
    let g = ok(&["--json", "review", "group", second_item, "--with", first_edition, "--as", "reviewer-b", "--root", &r]);
    let first_work = sides[1]["work_id"].as_str().expect("work").to_owned();
    let own_work = sides[0]["work_id"].as_str().expect("work").to_owned();
    assert_eq!((g["work_id"].as_str(), g["grouped_from"].as_str()), (Some(first_work.as_str()), Some(own_work.as_str())));
    let (code, _, _) = run(&["--json", "review", "group", second_item, "--with", first_edition, "--as", "reviewer-b", "--root", &r]);
    assert_eq!(code, 6, "already grouped");
    let c = ok(&["--json", "review", "compare", first_item, "--root", &r]);
    assert_eq!(c["sides"][1]["matches"], serde_json::json!(["same-bytes", "same-title", "same-work"]));
    assert_eq!(c["sides"][1]["grouped_from"], own_work.as_str());

    for (item, _) in &rivers {
        ok(&["--json", "review", "approve", item, "--as", "reviewer-b", "--reason", "Test-only permission confirmed", "--root", &r]);
    }
    ok(&["--json", "release", "create", "--collection", "demo", "--as", "curator-a", "--root", &r]);
    let bundle = root.join("collections").join("demo");
    assert_eq!(released_edition(&bundle, 1, second_edition)["work_id"], first_work.as_str(), "listed under one work");
    assert_eq!(released_edition(&bundle, 1, second_edition)["publisher"], "Second test source", "its own description is kept");

    let u = ok(&["--json", "review", "ungroup", second_item, "--as", "curator-a", "--root", &r]);
    assert_eq!(u["work_id"], own_work.as_str());
    let (code, _, _) = run(&["--json", "review", "ungroup", second_item, "--as", "curator-a", "--root", &r]);
    assert_eq!(code, 6, "nothing to undo");
    let preview = ok(&["--json", "release", "preview", "--collection", "demo", "--as", "curator-a", "--root", &r]);
    assert_eq!(preview["changed"][0]["edition_id"], second_edition.as_str(), "the preview shows the regrouped edition: {preview}");
    ok(&["--json", "release", "create", "--collection", "demo", "--as", "curator-a", "--root", &r]);
    assert_eq!(released_edition(&bundle, 2, second_edition)["work_id"], own_work.as_str(), "the grouping is undone in the next release");
    let events = ok(&["--json", "events", "--limit", "100", "--root", &r]);
    let kinds: Vec<&str> = events.as_array().expect("events").iter().filter_map(|e| e["kind"].as_str()).collect();
    assert!(kinds.contains(&"item.grouped") && kinds.contains(&"item.ungrouped"));
}

/// Found by the 100,000-record benchmark: a release whose editions carry no files has no
/// `objects/` directory, and pruning it failed the release after the bundle was written.
#[test]
fn a_collection_of_records_without_files_releases_and_verifies() {
    let tmp = tempfile::tempdir().expect("tmp");
    let root = tmp.path().join("library");
    let r = root.display().to_string();
    let ok = |args: &[&str]| {
        let (code, json, err) = run(args);
        assert_eq!(code, 0, "{args:?} failed: {err} {json}");
        json
    };
    ok(&["--json", "init", "--root", &r, "--demo"]);
    ok(&["--json", "identity", "create", "curator-a", "--role", "curator", "--root", &r]);
    ok(&["--json", "identity", "create", "reviewer-b", "--role", "rights-reviewer", "--root", &r]);
    ok(&["--json", "collection", "create", "listing", "--title", "Listing", "--curator", "curator-a", "--root", &r]);
    let dir = tmp.path().join("records");
    std::fs::create_dir_all(&dir).expect("dir");
    let grants = serde_json::json!([{"actions": ["hold", "copy", "preserve", "index", "display_metadata", "offline_export"], "audience": "public", "territories": ["*"]}]);
    let manifest = serde_json::json!({
        "schema": "4eve.import/1",
        "source": {"name": "Listing test", "terms": "Test-only permission for the purposes test and demo; not a public license.", "provenance": "Written for this test."},
        "works": [{"key": "w1", "titles": [{"value": "A Record Without Files", "lang": "en"}], "contributors": [{"name": "A. Cataloguer", "role": "author"}], "original_language": "en"}],
        "editions": [{
            "key": "e1", "work": "w1", "title": "A Record Without Files", "language": "en", "date": {"value": "1901", "precision": "year"}, "files": [],
            "rights": {"basis": "test-only", "statement": "Test-only permission; not a public license.", "license": "LicenseRef-4eve-test-only", "grants": grants}
        }]
    });
    std::fs::write(dir.join("4eve-import.json"), serde_json::to_vec_pretty(&manifest).expect("json")).expect("write");
    let staged = ok(&["--json", "import", &dir.display().to_string(), "--collection", "listing", "--stage", "--as", "curator-a", "--root", &r]);
    let item = staged["staged"][0]["item_id"].as_str().expect("item").to_owned();
    ok(&["--json", "review", "approve", &item, "--as", "reviewer-b", "--reason", "Test-only permission confirmed", "--root", &r]);
    let released = ok(&["--json", "release", "create", "--collection", "listing", "--as", "curator-a", "--root", &r]);
    assert_eq!((released["sequence"].as_u64(), released["objects_included"].as_u64()), (Some(1), Some(0)), "{released}");
    let bundle = root.join("collections").join("listing");
    assert!(!bundle.join("objects").exists());
    let (code, verified, err) =
        run(&["--json", "verify", &bundle.display().to_string(), "--trust", &root.join("state").join("trust").join("listing.json").display().to_string()]);
    assert_eq!((code, verified["outcome"].as_str()), (0, Some("valid")), "{err} {verified}");
    let again = ok(&["--json", "release", "create", "--collection", "listing", "--as", "curator-a", "--root", &r]);
    assert_eq!(again["sequence"], 2, "a second release after a file-less one");
}
