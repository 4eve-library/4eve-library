//! Import adapters through the documented CLI (ING-02): a CSV catalog with files, MARC 21 records
//! in MARCXML, an OAI-PMH response carrying Dublin Core, OPDS 1 and OPDS 2 catalog feeds and IIIF
//! Presentation 2 and 3 manifests with their page images become import folders that stage, pass
//! review and publish like any other import; unsafe or incomplete input is refused. An OAI-PMH
//! repository on this machine is harvested page by page and the harvest converted offline.

mod support;

use assert_cmd::Command;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("fixtures").join("adapters")
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

/// Run `4eve --json <args>`: exit code, stdout JSON and stderr.
fn run(args: &[&str]) -> (i32, Value, String) {
    let mut c = Command::cargo_bin("4eve").expect("binary");
    c.arg("--json").args(args).env_remove("FOUR_EVE_ROOT");
    let out = c.output().expect("run");
    (out.status.code().unwrap_or(-1), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn ok(args: &[&str]) -> Value {
    let (code, json, err) = run(args);
    assert_eq!(code, 0, "{args:?} failed: {err} {json}");
    json
}

fn fails(args: &[&str]) -> String {
    let (code, json, err) = run(args);
    assert_ne!(code, 0, "{args:?} unexpectedly succeeded: {json}");
    json["error"]["code"].as_str().unwrap_or_else(|| panic!("{args:?}: no error code in {json} ({err})")).to_owned()
}

/// `4eve convert` with the fixtures' rights template and source.
fn convert(input: &Path, format: &str, files: Option<&Path>, output: &Path) -> Vec<String> {
    let mut args = vec![
        "convert".to_owned(),
        s(input),
        "--from".into(),
        format.into(),
        "--rights".into(),
        s(&fixtures().join("rights-test-only.json")),
        "--source-name".into(),
        "4Eve adapter fixtures".into(),
        "--source-terms".into(),
        "Records and texts written for the 4Eve Library tests. Test-only permission.".into(),
        "--output".into(),
        s(output),
    ];
    if let Some(f) = files {
        args.extend(["--files".into(), s(f)]);
    }
    args
}

fn strs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

fn manifest(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("4eve-import.json")).expect("manifest")).expect("json")
}

fn edition<'a>(m: &'a Value, key: &str) -> &'a Value {
    m["editions"].as_array().expect("editions").iter().find(|e| e["key"] == key).unwrap_or_else(|| panic!("no edition {key} in {m}"))
}

#[test]
fn library_exports_become_import_folders_that_stage_review_and_publish() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let root = base.join("library");
    let r = s(&root);
    ok(&["init", "--demo", "--root", &r]);
    ok(&["identity", "create", "ana", "--role", "curator", "--root", &r]);
    ok(&["identity", "create", "radu", "--role", "rights-reviewer", "--root", &r]);
    ok(&["collection", "create", "adapted", "--title", "Adapted records", "--curator", "ana", "--reviewer", "radu", "--root", &r]);
    let files = fixtures().join("files");

    // A spreadsheet: two editions of one work (an original and a translation) and a catalog record without files.
    let csv_dir = base.join("from-csv");
    let summary = ok(&strs(&convert(&fixtures().join("catalog.csv"), "csv", Some(&files), &csv_dir)));
    assert_eq!((&summary["records"], &summary["editions"], &summary["works"], &summary["files"]), (&json!(3), &json!(3), &json!(2), &json!(2)), "{summary}");
    let m = manifest(&csv_dir);
    let harbor = m["works"].as_array().expect("works").iter().find(|w| w["key"] == "harbor").expect("harbor work");
    assert_eq!(
        (&harbor["titles"][0]["value"], &harbor["original_language"]),
        (&json!("The Harbor at Dawn"), &json!("en")),
        "the work is titled in its original language: {harbor}"
    );
    let ro = edition(&m, "harbor-ro");
    assert_eq!(ro["contributors"], json!([{"name": "Ioana Testwriter", "role": "author"}, {"name": "Mihai Translator", "role": "translator"}]));
    assert_eq!(ro["date"], json!({"value": "1923-05", "precision": "month", "approximate": false}));
    assert_eq!(ro["files"][0]["path"], "files/harbor-ro.txt");
    let orchard = edition(&m, "orchard");
    assert_eq!(orchard["identifiers"], json!([{"scheme": "isbn", "value": "9780306406157"}]));
    assert_eq!(orchard["files"], json!([]), "a record without files stays a catalog record");
    assert_eq!(orchard["description"], "A catalog record without files: \"metadata only\".");
    assert_eq!(
        orchard["rights"]["statement"],
        json!(
            std::fs::read_to_string(fixtures().join("rights-test-only.json"))
                .map(|t| serde_json::from_str::<Value>(&t).expect("rights")["statement"].clone())
                .expect("rights")
        ),
        "every edition carries the template's rights"
    );
    assert!(csv_dir.join("files").join("harbor.txt").is_file(), "files are copied next to the manifest");
    let staged = ok(&["import", &s(&csv_dir), "--collection", "adapted", "--stage", "--as", "ana", "--root", &r]);
    assert_eq!((staged["staged"].as_array().map(Vec::len), staged["rejected"].as_array().map(Vec::len)), (Some(3), Some(0)), "{staged}");

    // MARC 21 records: ISBD punctuation removed, codes mapped, a relative 856 link taken as a file.
    let marc_dir = base.join("from-marc");
    let summary = ok(&strs(&convert(&fixtures().join("records.marcxml"), "marcxml", Some(&files), &marc_dir)));
    assert_eq!((&summary["editions"], &summary["files"]), (&json!(2), &json!(1)), "{summary}");
    let m = manifest(&marc_dir);
    let mountains = edition(&m, "marc-fx-0001");
    assert_eq!(mountains["title"], "Drumuri de munte: însemnări de călătorie");
    assert_eq!(
        (&mountains["language"], &mountains["place"], &mountains["publisher"], &mountains["edition_statement"]),
        (&json!("ro"), &json!("Sibiu"), &json!("Tipografia Fixture"), &json!("Ediția a doua"))
    );
    assert_eq!(mountains["date"], json!({"value": "1911", "precision": "year", "approximate": true}), "[1911?] is a questionable year");
    assert_eq!(
        mountains["contributors"],
        json!([{"name": "Elena Popescu", "role": "author", "sort_name": "Popescu, Elena"}, {"name": "Radu Ionescu", "role": "illustrator", "sort_name": "Ionescu, Radu"}])
    );
    assert_eq!(mountains["subjects"], json!([{"value": "Mountains -- Romania -- Travel notes", "scheme": "lcsh"}]));
    assert_eq!(mountains["identifiers"], json!([{"scheme": "isbn", "value": "9780306406157"}]));
    assert_eq!(mountains["alternate_titles"], json!([{"value": "Mountain roads", "kind": "alternative"}]));
    assert!(mountains["provenance"].as_str().expect("provenance").contains("Rights note in the source: Public domain in Romania"), "{mountains}");
    let work = m["works"].as_array().expect("works").iter().find(|w| w["key"] == mountains["work"]).expect("work");
    assert_eq!(work["original_language"], "de", "041 $h names the original language");
    let ledger = edition(&m, "marc-fx-0002");
    assert_eq!(
        (&ledger["language"], &ledger["date"]["value"], &ledger["files"][0]["text_access"]),
        (&json!("en"), &json!("1898"), &json!("text")),
        "008 gives language and date"
    );
    assert_eq!(ledger["contributors"][1], json!({"name": "Ana Petrescu", "role": "translator", "sort_name": "Petrescu, Ana"}));
    let staged = ok(&["import", &s(&marc_dir), "--collection", "adapted", "--stage", "--as", "ana", "--root", &r]);
    assert_eq!(staged["staged"].as_array().map(Vec::len), Some(2), "{staged}");

    // A harvested OAI-PMH response: deleted records are skipped and the resumption token reported.
    let oai_dir = base.join("from-oai");
    let summary = ok(&strs(&convert(&fixtures().join("oai-pmh-dc.xml"), "oai-pmh", None, &oai_dir)));
    assert_eq!((&summary["records"], &summary["editions"], &summary["resumption_token"]), (&json!(3), &json!(2), &json!("fx-token-2")), "{summary}");
    assert_eq!(summary["skipped"], json!([{"record": "oai:repository.example:fx-102", "reason": "deleted at the source"}]));
    let m = manifest(&oai_dir);
    let songs = edition(&m, "oai-oai-repository.example-fx-101");
    assert_eq!(
        (&songs["language"], &songs["date"]["value"], &songs["alternate_titles"][0]["value"]),
        (&json!("ro"), &json!("1934-06"), &json!("Cântecele morii de pe râu"))
    );
    let weaving = edition(&m, "oai-oai-repository.example-fx-103");
    assert_eq!((&weaving["language"], &weaving["date"]), (&json!("ro"), &json!({"value": "1900", "precision": "year", "approximate": true})));
    let staged = ok(&["import", &s(&oai_dir), "--collection", "adapted", "--stage", "--as", "ana", "--root", &r]);
    assert_eq!(staged["staged"].as_array().map(Vec::len), Some(2), "{staged}");
    // The same records read as plain Dublin Core.
    assert_eq!(ok(&strs(&convert(&fixtures().join("oai-pmh-dc.xml"), "dc", None, &base.join("from-dc"))))["editions"], 2);

    // Review and publication are unchanged: a different person approves each item, then a release publishes them.
    let items = ok(&["review", "list", "--collection", "adapted", "--state", "staged", "--root", &r]);
    assert_eq!(items.as_array().map(Vec::len), Some(7), "{items}");
    for item in items.as_array().expect("items") {
        ok(&["review", "approve", item["item_id"].as_str().expect("id"), "--as", "radu", "--reason", "Test-only permission confirmed", "--root", &r]);
    }
    let release = ok(&["release", "create", "--collection", "adapted", "--as", "ana", "--root", &r]);
    assert_eq!((&release["sequence"], &release["editions"]), (&json!(1), &json!(7)), "{release}");
    assert_eq!(release["objects_included"], 3, "the three files; the other four are catalog records: {release}");

    // Refusals: an occupied output, a file outside the folder, missing columns, a DTD, incomplete rights.
    assert_eq!(fails(&strs(&convert(&fixtures().join("catalog.csv"), "csv", Some(&files), &csv_dir))), "DESTINATION_EXISTS");
    let escaping = base.join("escaping.csv");
    std::fs::write(&escaping, "title,language,files\nOutside,en,../catalog.csv\nInside,en,harbor.txt\nMissing,en,no-such-file.txt\n").expect("csv");
    let summary = ok(&strs(&convert(&escaping, "csv", Some(&files), &base.join("from-escaping"))));
    assert_eq!(summary["editions"], 1, "{summary}");
    assert!(
        summary["skipped"][0]["reason"].as_str().is_some_and(|r| r.starts_with("../catalog.csv")),
        "a reference outside the files folder is refused: {summary}"
    );
    assert!(summary["skipped"][1]["reason"].as_str().is_some_and(|r| r.starts_with("no-such-file.txt is not a file")), "{summary}");
    let no_language = base.join("no-language.csv");
    std::fs::write(&no_language, "title\nUntitled language\n").expect("csv");
    assert_eq!(fails(&strs(&convert(&no_language, "csv", None, &base.join("from-no-language")))), "IMPORT_INVALID");
    let dtd = base.join("dtd.xml");
    std::fs::write(&dtd, "<?xml version=\"1.0\"?><!DOCTYPE collection SYSTEM \"file:///etc/passwd\"><collection/>").expect("xml");
    assert_eq!(fails(&strs(&convert(&dtd, "marcxml", None, &base.join("from-dtd")))), "IMPORT_INVALID");
    assert!(!base.join("from-dtd").exists(), "nothing is written for refused input");
    let rights = base.join("no-statement.json");
    std::fs::write(&rights, r#"{"basis": "test-only"}"#).expect("rights");
    let mut args = convert(&fixtures().join("catalog.csv"), "csv", Some(&files), &base.join("from-bad-rights"));
    args[5] = s(&rights);
    assert_eq!(fails(&strs(&args)), "IMPORT_INVALID");
}

/// Approve everything staged in `collection` as `reviewer`, then publish a release as `curator`.
fn approve_and_release(r: &str, collection: &str, curator: &str, reviewer: &str) -> Value {
    let items = ok(&["review", "list", "--collection", collection, "--state", "staged", "--root", r]);
    for item in items.as_array().expect("items") {
        ok(&["review", "approve", item["item_id"].as_str().expect("id"), "--as", reviewer, "--reason", "Test-only permission confirmed", "--root", r]);
    }
    ok(&["release", "create", "--collection", collection, "--as", curator, "--root", r])
}

#[test]
fn opds_feeds_and_iiif_manifests_become_import_folders_without_downloading_anything() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let root = base.join("library");
    let r = s(&root);
    ok(&["init", "--demo", "--root", &r]);
    ok(&["identity", "create", "ana", "--role", "curator", "--root", &r]);
    ok(&["identity", "create", "radu", "--role", "rights-reviewer", "--root", &r]);
    ok(&["collection", "create", "shelves", "--title", "Converted shelves", "--curator", "ana", "--reviewer", "radu", "--root", &r]);
    let files = fixtures().join("files");

    // OPDS 1: a navigation entry is skipped; only relative open acquisition links become files, a
    // remote one an address, and a sale or a path on the source's server is only noted.
    let opds_dir = base.join("from-opds");
    let summary = ok(&strs(&convert(&fixtures().join("catalog.opds.xml"), "opds", Some(&files), &opds_dir)));
    assert_eq!((&summary["records"], &summary["editions"], &summary["files"]), (&json!(4), &json!(3), &json!(2)), "{summary}");
    assert_eq!(summary["skipped"][0]["record"], "urn:uuid:5f0c4c9e-0000-4000-8000-000000000002");
    assert!(summary["skipped"][0]["reason"].as_str().is_some_and(|r| r.starts_with("a navigation entry")), "{summary}");
    let m = manifest(&opds_dir);
    let ledger = edition(&m, "opds-urn-uuid-5f0c4c9e-0000-4000-8000-000000000003");
    assert_eq!(
        (&ledger["title"], &ledger["language"], &ledger["date"]["value"], &ledger["publisher"]),
        (&json!("The Lighthouse Keeper's Ledger"), &json!("en"), &json!("1898"), &json!("Fixture Press (fictional)"))
    );
    assert_eq!(ledger["contributors"], json!([{"name": "Margaret Whitlow", "role": "author"}, {"name": "Ana Petrescu", "role": "contributor"}]));
    assert_eq!(
        ledger["identifiers"],
        json!([{"scheme": "isbn", "value": "9783161484100"}, {"scheme": "url", "value": "https://repository.example/books/ledger.txt"}]),
        "the entry's urn:uuid is not the book's identifier; the remote copy is an address, not a download"
    );
    assert_eq!(ledger["subjects"], json!([{"value": "Literary fiction", "scheme": "http://www.bisg.org/standards/bisac_subject/"}]));
    assert_eq!(ledger["description"], "Nightly entries of a lighthouse keeper & the ships that passed.");
    assert_eq!((&ledger["files"][0]["path"], &ledger["files"][0]["text_access"]), (&json!("files/ledger.txt"), &json!("text")));
    assert!(ledger["provenance"].as_str().is_some_and(|p| p.contains("Rights note in the source: Public domain according to the source shelf")), "{ledger}");
    let orchard = edition(&m, "opds-https-repository.example-books-orchard-2");
    assert_eq!((&orchard["language"], &orchard["date"]["value"]), (&json!("en"), &json!("1931-03-01")), "a language name and an Atom date");
    assert_eq!(orchard["description"], "A catalog record whose book is only sold by the source.");
    assert_eq!(orchard["files"], json!([]), "a sale is not a file");
    assert!(orchard["provenance"].as_str().is_some_and(|p| p.contains("Offered by the source (buy) at https://shop.example/orchard-2")), "{orchard}");
    let harbor = edition(&m, "opds-urn-uuid-5f0c4c9e-0000-4000-8000-000000000004");
    assert_eq!(harbor["files"][0]["path"], "files/harbor-ro.txt", "harbor%2Dro.txt names harbor-ro.txt");
    assert!(harbor["provenance"].as_str().is_some_and(|p| p.contains("Offered by the source (sample) at /samples/harbor-ro.txt")), "{harbor}");
    let staged = ok(&["import", &s(&opds_dir), "--collection", "shelves", "--stage", "--as", "ana", "--root", &r]);
    assert_eq!((staged["staged"].as_array().map(Vec::len), staged["rejected"].as_array().map(Vec::len)), (Some(3), Some(0)), "{staged}");

    // OPDS 2: a title in two languages, a subtitle, roles with sort names, subjects with a scheme.
    let opds2_dir = base.join("from-opds2");
    let summary = ok(&strs(&convert(&fixtures().join("catalog.opds2.json"), "opds", Some(&files), &opds2_dir)));
    assert_eq!((&summary["editions"], &summary["files"]), (&json!(1), &json!(1)), "{summary}");
    let m = manifest(&opds2_dir);
    let dawn = edition(&m, "opds-urn-isbn-978-1-4028-9462-6");
    assert_eq!(dawn["title"], "The Harbor at Dawn: A fixture text");
    assert_eq!(dawn["alternate_titles"], json!([{"value": "Portul în zori", "kind": "alternative"}]));
    assert_eq!(
        dawn["contributors"],
        json!([{"name": "Ioana Testwriter", "role": "author", "sort_name": "Testwriter, Ioana"}, {"name": "Mihai Translator", "role": "translator"}])
    );
    assert_eq!(dawn["subjects"], json!([{"value": "Harbors", "scheme": "https://repository.example/subjects"}, {"value": "Mornings"}]));
    assert_eq!((&dawn["identifiers"][0], &dawn["publisher"]), (&json!({"scheme": "isbn", "value": "9781402894626"}), &json!("Fixture Press (fictional)")));
    assert_eq!(dawn["description"], "An original fixture text about a harbor at dawn.");
    let staged = ok(&["import", &s(&opds2_dir), "--collection", "shelves", "--stage", "--as", "ana", "--root", &r]);
    assert_eq!(staged["staged"].as_array().map(Vec::len), Some(1), "{staged}");

    // IIIF Presentation 3: the remote images are not fetched; local scans, one per canvas in
    // natural name order, become the pages and take the canvas labels.
    let scans = base.join("map-scans");
    std::fs::create_dir_all(&scans).expect("dir");
    std::fs::write(scans.join("sheet-10.png"), support::png(60, 40, 120)).expect("png");
    std::fs::write(scans.join("sheet-2.png"), support::png(60, 40, 200)).expect("png");
    std::fs::write(scans.join("notes.txt"), "Scanned at 400 ppi.").expect("txt");
    let iiif_dir = base.join("from-iiif");
    let summary = ok(&strs(&convert(&fixtures().join("manifest.iiif3.json"), "iiif", Some(&scans), &iiif_dir)));
    assert_eq!((&summary["editions"], &summary["files"]), (&json!(1), &json!(2)), "{summary}");
    assert!(summary["findings"].as_array().expect("findings").iter().any(|f| f["message"] == "not PNG or JPEG images, so not pages: notes.txt"), "{summary}");
    let m = manifest(&iiif_dir);
    let map = edition(&m, "iiif-https-images.example-iiif-fx-map-manifest");
    assert_eq!(
        (&map["title"], &map["language"], &map["alternate_titles"]),
        (&json!("Harta morilor de pe râu"), &json!("ro"), &json!([{"value": "Map of the River Mills", "kind": "alternative"}])),
        "the language name Romanian picks the Romanian label as the title"
    );
    assert_eq!(map["date"], json!({"value": "1880", "precision": "year", "approximate": true}));
    assert_eq!(map["contributors"], json!([{"name": "Vasilescu, Teodor", "role": "author"}]));
    assert_eq!(map["subjects"], json!([{"value": "Mills"}, {"value": "Rivers"}]));
    assert_eq!(map["description"], "A fictional hand-drawn map, digitized in two sheets & written for the adapter tests.");
    assert_eq!(map["source_institution"], "Fixture Map Room (fictional)");
    assert_eq!(
        map["identifiers"],
        json!([
            {"scheme": "local", "value": "FX Map 17"},
            {"scheme": "iiif-manifest", "value": "https://images.example/iiif/fx-map/manifest"},
            {"scheme": "url", "value": "https://images.example/maps/fx-17"}
        ])
    );
    let pages: Vec<(&Value, &Value, &Value)> = map["files"].as_array().expect("files").iter().map(|f| (&f["path"], &f["label"], &f["text_access"])).collect();
    assert_eq!(
        pages,
        vec![
            (&json!("files/sheet-2.png"), &json!("Sheet 1 (north)"), &json!("image-only")),
            (&json!("files/sheet-10.png"), &json!("Sheet 2 (south)"), &json!("image-only"))
        ],
        "sheet-2 precedes sheet-10"
    );
    let provenance = map["provenance"].as_str().expect("provenance");
    assert!(provenance.contains("Rights note in the source: http://creativecommons.org/publicdomain/mark/1.0/; Fixture Map Room (fictional)"), "{provenance}");
    assert_eq!(map["rights"]["basis"], "test-only", "the rights come from the template, not from the manifest's rights statement");
    let staged = ok(&["import", &s(&iiif_dir), "--collection", "shelves", "--stage", "--as", "ana", "--root", &r]);
    assert_eq!((staged["staged"].as_array().map(Vec::len), staged["rejected"].as_array().map(Vec::len)), (Some(1), Some(0)), "{staged}");

    // IIIF Presentation 2 without scans: a catalog record that says its images were not included.
    let summary = ok(&strs(&convert(&fixtures().join("manifest.iiif2.json"), "iiif", None, &base.join("from-iiif2"))));
    assert_eq!((&summary["editions"], &summary["files"]), (&json!(1), &json!(0)), "{summary}");
    assert!(summary["findings"][0]["message"].as_str().is_some_and(|m| m.starts_with("2 canvas(es) described; their images are not included")), "{summary}");
    let m = manifest(&base.join("from-iiif2"));
    let psalter = edition(&m, "iiif-https-images.example-iiif-fx-psalter-manifest.json");
    assert_eq!(
        (&psalter["title"], &psalter["language"], &psalter["alternate_titles"][0]["value"]),
        (&json!("Fragmentum psalterii"), &json!("la"), &json!("Psalter fragment"))
    );
    assert_eq!(psalter["date"], json!({"precision": "unknown"}), "[12th century?] has no year");
    let staged = ok(&["import", &s(&base.join("from-iiif2")), "--collection", "shelves", "--stage", "--as", "ana", "--root", &r]);
    assert_eq!(staged["staged"].as_array().map(Vec::len), Some(1), "{staged}");

    let release = approve_and_release(&r, "shelves", "ana", "radu");
    assert_eq!((&release["sequence"], &release["editions"], &release["objects_included"]), (&json!(1), &json!(6), &json!(5)), "{release}");

    // Refusals: scans that do not match the canvases, a collection, a navigation-only feed, other JSON.
    std::fs::remove_file(scans.join("sheet-10.png")).expect("remove");
    let summary = run(&strs(&convert(&fixtures().join("manifest.iiif3.json"), "iiif", Some(&scans), &base.join("from-iiif-short"))));
    assert_eq!(summary.1["error"]["code"], "IMPORT_INVALID", "the only record is skipped, so nothing is converted: {summary:?}");
    assert!(summary.1["error"]["message"].as_str().is_some_and(|m| m.contains("holds 1 PNG or JPEG images for 2 canvases")), "{summary:?}");
    let collection = base.join("collection.json");
    std::fs::write(&collection, r#"{"id": "https://images.example/iiif/all", "type": "Collection", "label": {"en": ["All"]}, "items": []}"#).expect("json");
    assert_eq!(fails(&strs(&convert(&collection, "iiif", None, &base.join("from-collection")))), "IMPORT_INVALID");
    let navigation = base.join("navigation.json");
    std::fs::write(&navigation, r#"{"metadata": {"title": "Start"}, "navigation": [{"href": "new.json", "title": "New"}]}"#).expect("json");
    assert_eq!(fails(&strs(&convert(&navigation, "opds", None, &base.join("from-navigation")))), "IMPORT_INVALID");
    assert_eq!(fails(&strs(&convert(&fixtures().join("catalog.opds2.json"), "iiif", None, &base.join("from-wrong")))), "IMPORT_INVALID");
    for refused in ["from-iiif-short", "from-collection", "from-navigation", "from-wrong"] {
        assert!(!base.join(refused).exists(), "nothing is written for refused input ({refused})");
    }

    // A 4Eve node's own OPDS 2 feed converts too: its download links stay on that node and are only
    // noted, so the result is catalog records.
    let demo = base.join("demo");
    Command::cargo_bin("4eve").expect("bin").args(["demo", "--workdir"]).arg(&demo).assert().success();
    let node = support::start(&demo.join("library"), &[]);
    let feed = support::get(&node, "/api/v1/catalogs/demo/opds");
    drop(node);
    assert_eq!(feed.status, 200);
    let saved = base.join("node-feed.json");
    std::fs::write(&saved, &feed.body).expect("feed");
    let summary = ok(&strs(&convert(&saved, "opds", None, &base.join("from-node"))));
    let publications = feed.json()["publications"].as_array().map(Vec::len).expect("publications");
    assert_eq!((summary["editions"].as_u64(), summary["files"].as_u64()), (Some(publications as u64), Some(0)), "{summary}");
    let m = manifest(&base.join("from-node"));
    let editions = m["editions"].as_array().expect("editions");
    assert!(editions.iter().all(|e| e["identifiers"][0]["value"].as_str().is_some_and(|v| v.starts_with("4eve:"))), "{m}");
    assert!(
        editions
            .iter()
            .any(|e| e["provenance"].as_str().is_some_and(|p| p.contains("Acquisition link on the source's server: /api/v1/catalogs/demo/artifacts/"))),
        "{m}"
    );
}

/// An OAI-PMH response with this content.
fn oai(content: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<OAI-PMH xmlns=\"http://www.openarchives.org/OAI/2.0/\"><responseDate>2026-09-01T10:00:00Z</responseDate><request verb=\"ListRecords\">http://127.0.0.1/oai</request>{content}</OAI-PMH>"
    )
}

fn dc_record(id: &str, title: &str, language: &str) -> String {
    format!(
        "<record><header><identifier>{id}</identifier><datestamp>2026-09-01</datestamp></header><metadata><oai_dc:dc xmlns:oai_dc=\"http://www.openarchives.org/OAI/2.0/oai_dc/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{title}</dc:title><dc:creator>Fixture, Author</dc:creator><dc:date>1887</dc:date><dc:language>{language}</dc:language></oai_dc:dc></metadata></record>"
    )
}

/// The requests a test repository received: target and User-Agent.
type RequestLog = std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>;

/// A small OAI-PMH repository on this machine that answers by query: two pages, a busy moment
/// before the second, and protocol errors. It records each request with its User-Agent.
fn repository() -> (String, RequestLog) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let endpoint = format!("http://{}/oai", listener.local_addr().expect("addr"));
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = log.clone();
    std::thread::spawn(move || {
        let mut busy = true;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let mut agent = String::new();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("user-agent:") {
                    agent = value.trim().to_owned();
                }
            }
            let target = line.split_whitespace().nth(1).unwrap_or("").to_owned();
            seen.lock().expect("log").push((target.clone(), agent));
            let query = target.split_once('?').map_or("", |(_, q)| q);
            let first = format!(
                "<ListRecords>{}<record><header status=\"deleted\"><identifier>oai:fx.example:202</identifier><datestamp>2026-09-02</datestamp></header></record><resumptionToken completeListSize=\"3\" cursor=\"0\">tok-2</resumptionToken></ListRecords>",
                dc_record("oai:fx.example:201", "Register of the Mill", "ro")
            );
            let second = format!(
                "<ListRecords>{}<resumptionToken completeListSize=\"3\" cursor=\"2\"/></ListRecords>",
                dc_record("oai:fx.example:203", "Bridge Ledger", "English")
            );
            let take_busy = query == "verb=ListRecords&resumptionToken=tok-2" && std::mem::take(&mut busy);
            let (status, extra, body) = match query {
                _ if take_busy => (503, "Retry-After: 1\r\n", String::new()),
                "verb=ListRecords&metadataPrefix=oai_dc" => (200, "", oai(&first)),
                "verb=ListRecords&resumptionToken=tok-2" => (200, "", oai(&second)),
                "verb=ListRecords&metadataPrefix=mods" => (200, "", oai("<error code=\"cannotDisseminateFormat\">mods is not offered here</error>")),
                "verb=ListRecords&metadataPrefix=oai_dc&set=empty" => (200, "", oai("<error code=\"noRecordsMatch\">No records match</error>")),
                "verb=ListRecords&metadataPrefix=html" => (200, "", "<html><body>Down for maintenance</body></html>".to_owned()),
                _ => (404, "", String::new()),
            };
            let reason = match status {
                200 => "OK",
                503 => "Service Unavailable",
                _ => "Not Found",
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} {reason}\r\nContent-Type: text/xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
                body.len()
            );
        }
    });
    (endpoint, log)
}

#[test]
fn oai_pmh_repositories_are_harvested_page_by_page_and_converted_offline() {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = tmp.path();
    let (endpoint, log) = repository();
    let pages = base.join("harvest");
    let p = s(&pages);

    // The first page only: an unfinished harvest that records the token to continue from.
    let (code, first, err) = run(&["harvest", &endpoint, "--max-pages", "1", "--pause", "0", "--output", &p]);
    assert_eq!(code, 4, "an unfinished harvest exits 4: {first} {err}");
    assert_eq!((&first["pages"], &first["records"], &first["deleted"], &first["complete"]), (&json!(1), &json!(1), &json!(1), &json!(false)), "{first}");
    let record: Value = serde_json::from_slice(&std::fs::read(pages.join("harvest.json")).expect("record")).expect("json");
    assert_eq!(
        (&record["schema"], &record["next_token"], &record["pages"][0]["file"]),
        (&json!("4eve.harvest/1"), &json!("tok-2"), &json!("pages/000001.xml"))
    );

    // The same command continues from the token, waiting as the busy repository asks.
    let (code, done, err) = run(&["harvest", &endpoint, "--pause", "0", "--output", &p]);
    assert_eq!(code, 0, "{done} {err}");
    assert_eq!(
        (&done["continued"], &done["pages_fetched"], &done["pages"], &done["records"], &done["deleted"], &done["complete"]),
        (&json!(true), &json!(1), &json!(2), &json!(2), &json!(1), &json!(true)),
        "{done}"
    );
    let requests = log.lock().expect("log").clone();
    assert_eq!(
        requests.iter().map(|(target, _)| target.as_str()).collect::<Vec<_>>(),
        ["/oai?verb=ListRecords&metadataPrefix=oai_dc", "/oai?verb=ListRecords&resumptionToken=tok-2", "/oai?verb=ListRecords&resumptionToken=tok-2"],
        "the token alone continues the list; a 503 is asked again once"
    );
    assert!(requests.iter().all(|(_, agent)| agent.starts_with("4eve/")), "{requests:?}");
    assert_eq!(fails(&["harvest", &endpoint, "--output", &p]), "DESTINATION_EXISTS", "a finished harvest is not extended");

    // Converting the folder needs no network: the deleted record is skipped, the harvest is the provenance.
    let converted = base.join("converted");
    let summary = ok(&strs(&convert(&pages, "oai-pmh", None, &converted)));
    assert_eq!((&summary["records"], &summary["editions"], &summary["resumption_token"]), (&json!(3), &json!(2), &Value::Null), "{summary}");
    assert_eq!(summary["skipped"], json!([{"record": "oai:fx.example:202", "reason": "deleted at the source"}]));
    let m = manifest(&converted);
    let provenance = m["source"]["provenance"].as_str().expect("provenance");
    assert!(
        provenance.starts_with(&format!("Harvested with 4eve harvest from the OAI-PMH repository {endpoint} (ListRecords, metadataPrefix oai_dc) between ")),
        "{provenance}"
    );
    assert!(provenance.ends_with(": 2 page(s), 2 record(s), 1 deleted."), "{provenance}");
    assert_eq!(
        (&edition(&m, "oai-oai-fx.example-201")["title"], &edition(&m, "oai-oai-fx.example-203")["language"]),
        (&json!("Register of the Mill"), &json!("en"))
    );
    assert_eq!(fails(&strs(&convert(&pages, "marcxml", None, &base.join("folder-as-marc")))), "USAGE", "a folder is read only as a harvest");

    // A page changed after the harvest is noticed.
    let second = pages.join("pages").join("000002.xml");
    let original = std::fs::read(&second).expect("page");
    std::fs::write(&second, String::from_utf8(original.clone()).expect("utf8").replace("Bridge Ledger", "Forged Ledger")).expect("write");
    assert_eq!(fails(&strs(&convert(&pages, "oai-pmh", None, &base.join("from-altered")))), "OBJECT_DIGEST_MISMATCH");
    std::fs::write(&second, &original).expect("restore");

    // Nothing matched: a complete, empty harvest, from which no record converts.
    let (code, empty, err) = run(&["harvest", &endpoint, "--set", "empty", "--pause", "0", "--output", &s(&base.join("empty"))]);
    assert_eq!((code, &empty["records"], &empty["complete"]), (0, &json!(0), &json!(true)), "{empty} {err}");
    assert_eq!(fails(&strs(&convert(&base.join("empty"), "oai-pmh", None, &base.join("from-empty")))), "IMPORT_INVALID");

    // Refusals before anything is saved: a format the repository does not offer, an answer that is
    // not OAI-PMH, plain HTTP to another machine, a query in the base URL, an unreachable repository.
    let (code, refused, _) = run(&["harvest", &endpoint, "--metadata-prefix", "mods", "--output", &s(&base.join("mods"))]);
    assert_eq!((code, refused["error"]["code"].as_str()), (12, Some("HARVEST_REFUSED")), "{refused}");
    assert!(refused["error"]["message"].as_str().is_some_and(|m| m.contains("cannotDisseminateFormat") && m.contains("ListMetadataFormats")), "{refused}");
    assert_eq!(fails(&["harvest", &endpoint, "--metadata-prefix", "html", "--output", &s(&base.join("html"))]), "HARVEST_REFUSED");
    assert_eq!(fails(&["harvest", "http://repository.example/oai", "--output", &s(&base.join("plain"))]), "HTTP_NOT_ALLOWED");
    assert_eq!(fails(&["harvest", &format!("{endpoint}?verb=Identify"), "--output", &s(&base.join("query"))]), "USAGE");
    let closed = format!("http://127.0.0.1:{}/oai", support::free_port());
    assert_eq!(fails(&["harvest", &closed, "--output", &s(&base.join("closed"))]), "HARVEST_UNAVAILABLE");
    for refused in ["mods", "html", "plain", "query", "closed"] {
        assert!(!base.join(refused).exists(), "nothing is written when a harvest is refused ({refused})");
    }
}
