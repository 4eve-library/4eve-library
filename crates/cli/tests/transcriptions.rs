//! Corrected transcriptions (AI-01, ING-12), in every build: a librarian corrects a text by hand
//! only when the rights permit text work; the correction is a new file derived from the text it
//! corrects, published by the next signed release, opened first and searched instead of the text
//! it replaces, which stays readable as history; comparisons are page and word level. OCR word
//! layers are validated at import.

use assert_cmd::Command;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn run(args: &[&str]) -> (i32, Value, String) {
    let out = Command::cargo_bin("4eve").expect("binary").args(args).env_remove("FOUR_EVE_ROOT").env_remove("FOUR_EVE_SIMULATED_TIME").output().expect("run");
    let json = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (out.status.code().unwrap_or(-1), json, String::from_utf8_lossy(&out.stdout).into_owned())
}

fn ok(args: &[&str]) -> Value {
    let (code, json, text) = run(args);
    assert_eq!(code, 0, "{args:?} failed: {text}");
    json
}

fn refused(args: &[&str]) -> (i32, String) {
    let (code, json, text) = run(args);
    assert_ne!(code, 0, "{args:?} should fail: {text}");
    (code, json["error"]["code"].as_str().unwrap_or_default().to_owned())
}

fn edition_titled(root: &str, title: &str) -> String {
    let items = ok(&["--json", "review", "list", "--collection", "demo", "--root", root]);
    let item = items.as_array().expect("items").iter().find(|i| i["title"] == title).unwrap_or_else(|| panic!("{title} is not in the demo library"));
    item["edition_id"].as_str().expect("edition").to_owned()
}

fn search_titles(root: &str, query: &str) -> Vec<String> {
    let found = ok(&["--json", "search", query, "--collection", "demo", "--root", root]);
    found["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .flat_map(|g| g["editions"].as_array().cloned().unwrap_or_default())
        .map(|e| e["title"].as_str().expect("title").to_owned())
        .collect()
}

fn versions(history: &Value) -> Vec<&Value> {
    history["versions"].as_array().expect("versions").iter().collect()
}

const MILL: &str = "Register of the Old Mill, 1887";
const CORRECTED: &str = "REGISTER OF THE OLD MILL\n1887 MARCH 3\nGRAIN RECEIVED: 14 SACKS\nFLOUR DELIVERED: 9 SACKS\nMILLER: I. VOICU, JOURNEYMAN\n";

fn version<'a>(history: &'a Value, id: &str) -> &'a Value {
    versions(history).into_iter().find(|v| v["artifact"]["id"] == id).unwrap_or_else(|| panic!("{id} is not in {history}"))
}

#[test]
fn corrections_are_released_opened_first_and_searched_instead_of_the_text_they_replace() {
    let tmp = tempfile::tempdir().expect("tmp");
    let workdir = tmp.path().join("demo");
    ok(&["demo", "--workdir", &workdir.display().to_string()]);
    let root = workdir.join("library");
    let r = root.display().to_string();
    let mill = edition_titled(&r, MILL);

    // The demo already corrected the checked transcription once; every file derives from the scan.
    let history = ok(&["--json", "ocr", "history", &mill, "--root", &r]);
    let roles: Vec<&str> = versions(&history).iter().map(|v| v["artifact"]["role"].as_str().expect("role")).collect();
    assert_eq!(roles, ["original", "ocr", "ocr-layer", "transcription", "transcription"], "{history}");
    let [scan, ocr, _, checked, first] =
        versions(&history).iter().map(|v| v["artifact"]["id"].as_str().expect("id").to_owned()).collect::<Vec<_>>().try_into().expect("five");
    assert_eq!(history["primary"], first.as_str());
    assert_eq!(version(&history, &checked)["superseded"], true);
    assert_eq!(version(&history, &first)["artifact"]["transformation"]["tool"], "manual-correction");
    assert_eq!(version(&history, &first)["depth"], 2);
    assert_eq!(version(&history, &ocr)["artifact"]["derived_from"], scan.as_str());

    // By default the text opened first is compared with the text it corrects.
    let compared = ok(&["--json", "ocr", "compare", &mill, "--root", &r]);
    assert_eq!((compared["from"]["artifact_id"].as_str(), compared["to"]["artifact_id"].as_str()), (Some(checked.as_str()), Some(first.as_str())));
    assert_eq!(compared["summary"]["changes"], 1, "only the remark was removed: {compared}");
    let compared = ok(&["--json", "ocr", "compare", &mill, "--from", &ocr, "--root", &r]);
    let changes = compared["comparison"]["pages"][0]["changes"].as_array().expect("changes");
    assert!(changes.iter().any(|c| c["a"] == "REG1STER" && c["b"] == "REGISTER"), "{compared}");

    ok(&["--json", "catalog", "build", "--collection", "demo", "--root", &r]);
    assert!(search_titles(&r, "corrections").is_empty(), "the replaced transcription is not searched");
    assert!(search_titles(&r, "journeyman").is_empty());

    let file = tmp.path().join("corrected.txt");
    std::fs::write(&file, CORRECTED).expect("write");
    let f = file.display().to_string();
    let note = "Added the miller's trade, written in the margin of the scan.";
    let correct =
        |text_file: &str, note: &str, actor: &str| run(&["--json", "ocr", "correct", &mill, "--file", text_file, "--note", note, "--as", actor, "--root", &r]);

    // Who may correct, what, and only where the rights permit text work.
    ok(&["--json", "identity", "create", "aud", "--role", "auditor", "--root", &r]);
    let (code, json, _) = correct(&f, note, "aud");
    assert_eq!((code, json["error"]["code"].as_str()), (5, Some("ROLE_REQUIRED")));
    let (code, json, _) = correct(&f, "", "radu-reviewer");
    assert_eq!((code, json["error"]["code"].as_str()), (2, Some("USAGE")), "a public note is required");
    let bad = tmp.path().join("bad.txt");
    std::fs::write(&bad, "REGISTER\u{1b}[31m OF THE OLD MILL\n").expect("write");
    let (_, json, _) = correct(&bad.display().to_string(), note, "radu-reviewer");
    assert_eq!(json["error"]["code"], "IMPORT_INVALID", "terminal escapes are refused");
    let letters = edition_titled(&r, "Letters from the Delta");
    let (code, code_name) = refused(&["--json", "ocr", "correct", &letters, "--file", &f, "--note", note, "--as", "radu-reviewer", "--root", &r]);
    assert_eq!((code, code_name.as_str()), (5, "POLICY_DENIED"), "reading permission is not permission to transform the text");

    let done = {
        let (code, json, text) = correct(&f, note, "radu-reviewer");
        assert_eq!(code, 0, "{text}");
        json
    };
    let second = done["artifact"]["id"].as_str().expect("id").to_owned();
    assert_eq!(done["state"], "approved", "a published edition waits for the next release");
    assert_eq!(done["corrects"], first.as_str(), "the text opened first is corrected by default");
    assert_eq!(done["artifact"]["role"], "transcription");
    assert_eq!(done["artifact"]["label"], "Corrected transcription 2");
    assert_eq!(done["artifact"]["derived_from"], first.as_str());
    assert_eq!(done["artifact"]["transformation"]["tool"], "manual-correction");
    assert_eq!(done["artifact"]["transformation"]["reviewer"], "radu-reviewer");
    assert_eq!(done["artifact"]["quality"]["note"], note);
    let (code, json, _) = correct(&f, note, "radu-reviewer");
    assert_eq!((code, json["error"]["code"].as_str()), (2, Some("USAGE")), "identical text is not a correction");

    let history = ok(&["--json", "ocr", "history", &mill, "--root", &r]);
    assert_eq!(history["primary"], second.as_str());
    assert_eq!(version(&history, &first)["superseded"], true, "kept as history");
    let new = version(&history, &second);
    assert_eq!((new["depth"].as_u64(), new["superseded"].as_bool()), (Some(3), Some(false)));
    assert_eq!(new["changes_from_parent"]["changes"], 1);
    let ids: Vec<&str> = versions(&history).iter().map(|v| v["artifact"]["id"].as_str().expect("id")).collect();
    assert_eq!(&ids[3..], [checked.as_str(), first.as_str(), second.as_str()], "each correction follows the text it corrects");
    assert!(history["notes"].as_array().expect("notes").iter().any(|n| n["field"] == "text" && n["summary"] == note));

    // Published by the next signed release, verified, opened first, searched instead.
    ok(&["--json", "release", "create", "--collection", "demo", "--as", "ana-curator", "--root", &r]);
    let read = ok(&["--json", "read", &mill, "--collection", "demo", "--root", &r]);
    assert_eq!((read["artifact"].as_str(), read["text"].as_str()), (Some(second.as_str()), Some(CORRECTED)));
    ok(&["--json", "catalog", "build", "--collection", "demo", "--root", &r]);
    assert_eq!(search_titles(&r, "journeyman"), [MILL]);
    let earlier = workdir.join("earlier.txt");
    ok(&["--json", "read", &mill, "--collection", "demo", "--root", &r, "--artifact", &checked, "--output", &earlier.display().to_string()]);
    assert!(std::fs::read_to_string(&earlier).expect("read").contains("Corrections:"), "a replaced text stays readable");
    let (code, json, _) = run(&["--json", "read", &mill, "--collection", "demo", "--root", &r, "--artifact", "art_aaaaaaaaaaaaaaaaaaaaaaaaaa"]);
    assert_eq!((code, json["error"]["code"].as_str()), (11, Some("NOT_FOUND")));
    let audit = ok(&["--json", "audit", "--collection", "demo", "--root", &r]);
    assert_eq!(audit["bundle"]["outcome"], "valid", "{}", audit["bundle"]["findings"]);
}
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("dir");
    for entry in std::fs::read_dir(from).expect("read dir").flatten() {
        let target: PathBuf = to.join(entry.file_name());
        if entry.path().is_dir() { copy_dir(&entry.path(), &target) } else { std::fs::copy(entry.path(), &target).map(|_| ()).expect("copy") }
    }
}

#[test]
fn malformed_ocr_layers_are_refused_at_import() {
    let tmp = tempfile::tempdir().expect("tmp");
    let workdir = tmp.path().join("demo");
    ok(&["demo", "--workdir", &workdir.display().to_string()]);
    let source = tmp.path().join("source");
    copy_dir(&workdir.join("fixtures").join("demo-library"), &source);
    let layer_path = source.join("scans").join("mill-1887-page-1.ocr.json");
    let mut layer: Value = serde_json::from_slice(&std::fs::read(&layer_path).expect("layer")).expect("json");
    // A word box far outside its page.
    layer["pages"][0]["lines"][0]["words"][0]["bbox"] = serde_json::json!([0, 0, 90000, 90000]);
    std::fs::write(&layer_path, serde_json::to_vec(&layer).expect("json")).expect("write");

    let root = tmp.path().join("library");
    let r = root.display().to_string();
    ok(&["--json", "init", "--root", &r, "--demo"]);
    ok(&["--json", "identity", "create", "cur", "--role", "curator", "--root", &r]);
    ok(&["--json", "collection", "create", "c", "--title", "Layers", "--curator", "cur", "--root", &r]);
    let (code, summary, text) = run(&["--json", "import", &source.display().to_string(), "--collection", "c", "--stage", "--as", "cur", "--root", &r]);
    assert_eq!(code, 12, "a rejected edition makes the import incomplete: {text}");
    let rejected = summary["rejected"].as_array().expect("rejected");
    assert_eq!(rejected.len(), 1, "{summary}");
    assert_eq!(rejected[0]["title"], MILL);
    let errors: Vec<&Value> = rejected[0]["findings"].as_array().expect("findings").iter().filter(|f| f["severity"] == "error").collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0]["code"], "IMPORT_INVALID");
    assert!(errors[0]["subject"].as_str().is_some_and(|s| s.ends_with("mill-1887-page-1.ocr.json")), "{errors:?}");
}
