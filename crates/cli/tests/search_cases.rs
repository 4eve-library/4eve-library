//! Search behavior required by the brief (SR-04), exercised on the demo collection.

use assert_cmd::Command;
use serde_json::Value;
use std::path::Path;
use std::sync::OnceLock;

fn library() -> &'static Path {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIR.get_or_init(|| {
        let tmp = tempfile::tempdir().expect("tmp");
        Command::cargo_bin("4eve").expect("bin").args(["demo", "--workdir"]).arg(tmp.path().join("demo")).assert().success();
        tmp
    })
    .path()
}

fn search(args: &[&str]) -> Value {
    let root = library().join("demo").join("library");
    let out = Command::cargo_bin("4eve")
        .expect("bin")
        .args(["--json", "search"])
        .args(args)
        .args(["--collection", "demo", "--root"])
        .arg(&root)
        .output()
        .expect("run");
    assert!(out.status.success(), "search {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("json")
}

fn titles(v: &Value) -> Vec<String> {
    v["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .flat_map(|g| g["editions"].as_array().expect("e").iter().map(|e| e["title"].as_str().unwrap_or("").to_owned()))
        .collect()
}

#[test]
fn diacritic_insensitive_and_romanian_variants() {
    let plain = search(&["Targu Jiu"]);
    let accented = search(&["Târgu Jiu"]);
    assert!(titles(&plain).iter().any(|t| t == "Drumul spre Târgu Jiu"), "{:?}", titles(&plain));
    assert_eq!(titles(&plain), titles(&accented));
    let comma = search(&["Țesătoarea"]);
    let cedilla = search(&["Ţesătoarea"]);
    assert_eq!(titles(&comma), vec!["Ţesătoarea din Şiria".to_owned()]);
    assert_eq!(titles(&comma), titles(&cedilla));
    let reason = &comma["groups"][0]["editions"][0]["reasons"];
    assert!(reason.to_string().contains("ignoring accents"), "explains the diacritic-insensitive match: {reason}");
}

#[test]
fn combining_characters_mixed_script_and_translations() {
    assert!(titles(&search(&["Cântec"])).iter().any(|t| t.starts_with("Ca\u{302}ntec")), "precomposed query finds decomposed title");
    assert!(titles(&search(&["αλφαβητο"])).iter().any(|t| t.contains("Αλφάβητο")), "Greek without accents");
    assert!(titles(&search(&["harbour alphabet"])).iter().any(|t| t.contains("Alphabet of the Harbour")));
    let lighthouse = search(&["lighthouse almanac"]);
    assert_eq!(lighthouse["groups"].as_array().map(Vec::len), Some(1), "editions grouped under one work");
    let editions = titles(&lighthouse);
    assert!(editions.len() >= 3, "original, revision, large print: {editions:?}");
    let ro = search(&["almanahul"]);
    assert_eq!(
        titles(&ro).first().map(String::as_str),
        Some("Almanahul paznicului de far"),
        "the translation ranks first; the translated work title also matches its other editions"
    );
}

#[test]
fn duplicate_isbns_rank_first_as_exact_identifiers() {
    let r = search(&["978-0-00-000001-9"]);
    let eds = r["groups"][0]["editions"].as_array().expect("editions");
    assert_eq!(eds.len(), 2, "both editions claiming the ISBN are kept");
    assert!(eds.iter().all(|e| e["reasons"][0]["field"] == "identifier"));
    let isbn10 = search(&["0-00-000001-9"]);
    assert_eq!(titles(&isbn10).len(), 2, "ISBN-10 form normalizes to the same ISBN-13");
}

#[test]
fn missing_dates_years_filters_typos_and_restricted_items() {
    let all = search(&["--sort", "year-asc", "--page-size", "100"]);
    let mut ranked: Vec<(u64, Value)> = all["groups"]
        .as_array()
        .expect("g")
        .iter()
        .flat_map(|g| g["editions"].as_array().expect("e").iter().map(|e| (e["rank"].as_u64().unwrap_or(0), e["year"].clone())))
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    let years: Vec<Value> = ranked.into_iter().map(|(_, y)| y).collect();
    let first_unknown = years.iter().position(Value::is_null).expect("some unknown dates");
    assert!(years[first_unknown..].iter().all(Value::is_null), "unknown dates sort last: {years:?}");
    let ranged = search(&["--year", "2019..2021"]);
    assert!(titles(&ranged).iter().all(|t| !t.contains("Quiet Rooms (reprint)")));
    let typo = search(&["lighthuose"]);
    assert_eq!(typo["corrected_query"], "lighthouse", "typo tolerance with a clear suggestion");
    assert!(titles(&search(&["Archivist"])).is_empty(), "held items with unknown rights never appear");
    assert!(titles(&search(&["Withdrawn Map"])).is_empty(), "withdrawn items never appear");
    assert_eq!(all["snapshot"]["release_sequence"], 2);
}
