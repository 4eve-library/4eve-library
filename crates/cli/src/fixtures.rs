//! Materialize fixtures into a directory. Everything is embedded in the binary,
//! so demos and tests need no repository checkout and no network.

use crate::demo_texts as t;
use crate::fixture_gen as gen_assets;
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Error, Result};
use four_eve_core::fsutil::write_new;
use serde_json::{Value, json};
use std::path::Path;

pub const RECOVERY_FILES: [(&str, &[u8]); 4] = [
    ("river.txt", include_bytes!("../../../fixtures/recovery/river.txt")),
    ("lamp.txt", include_bytes!("../../../fixtures/recovery/lamp.txt")),
    ("shelf.txt", include_bytes!("../../../fixtures/recovery/shelf.txt")),
    ("4eve-import.json", include_bytes!("../../../fixtures/recovery/4eve-import.json")),
];

/// Expected-at-release date limit for the lending example (fixed for reproducibility).
pub const DELTA_UNTIL: &str = "2027-01-31T23:59:59Z";
pub const ISBN_LIGHTHOUSE: &str = "978-0-00-000000-2";
pub const ISBN_QUIET: &str = "978-0-00-000001-9";

pub fn write_recovery(dir: &Path) -> Result<()> {
    for (name, bytes) in RECOVERY_FILES {
        write_new(&dir.join(name), bytes)?;
    }
    Ok(())
}

fn full_grants() -> Value {
    json!([
        {"actions": ["hold", "copy", "preserve", "index", "display_metadata", "offline_export"], "audience": "public", "territories": ["*"]},
        {"actions": ["read", "download", "machine_process"], "audience": "public", "territories": ["*"], "purposes": ["test", "demo"]}
    ])
}

/// The full grants plus OCR: the scanned register may be recognized and its text corrected.
fn scan_grants() -> Value {
    let mut grants = full_grants();
    if let Some(list) = grants.as_array_mut() {
        list.push(json!({"actions": ["ocr"], "audience": "public", "territories": ["*"], "purposes": ["test", "demo"]}));
    }
    grants
}

fn rights(statement: &str, grants: Value) -> Value {
    json!({"basis": "test-only", "statement": statement, "license": "LicenseRef-4eve-test-only", "attribution": "4Eve Library demo collection (original text, test-only permission)", "grants": grants})
}

fn text_file(path: &str, label: &str) -> Value {
    json!({"path": path, "media_type": "text/plain; charset=utf-8", "role": "original", "label": label, "text_access": "text"})
}

const STATEMENT: &str = "Original demo text written for 4Eve Library. Test-only permission for testing and demonstration; not a public license.";

/// Write the product demo collection (13 works, 16 editions) and its import manifest.
pub fn write_demo_library(dir: &Path) -> Result<()> {
    let mill_layer = gen_assets::scan_ocr_layer(&t::MILL_SCAN_LINES, t::MILL_OCR)?;
    let mill_confidence = mill_layer.mean_confidence_permille();
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("texts/lighthouse-en-1.txt", t::LIGHTHOUSE_EN.as_bytes().to_vec()),
        ("texts/lighthouse-en-2.txt", t::LIGHTHOUSE_EN_2.as_bytes().to_vec()),
        ("texts/lighthouse-ro.txt", t::LIGHTHOUSE_RO.as_bytes().to_vec()),
        ("texts/lighthouse-large-print.txt", t::LIGHTHOUSE_EN.as_bytes().to_vec()),
        ("texts/drumul-spre-targu-jiu.txt", t::TARGU_JIU_RO.as_bytes().to_vec()),
        ("texts/tesatoarea-din-siria.txt", t::TESATOAREA_RO.as_bytes().to_vec()),
        ("texts/alphabet-of-the-harbour.txt", t::ALPHABET.as_bytes().to_vec()),
        ("texts/archivists-garden.txt", t::ARCHIVIST.as_bytes().to_vec()),
        ("texts/letters-from-the-delta.txt", t::DELTA.as_bytes().to_vec()),
        ("texts/cantec-de-leagan.txt", t::CANTEC.as_bytes().to_vec()),
        ("texts/quiet-rooms.txt", t::QUIET_ROOMS.as_bytes().to_vec()),
        ("texts/quiet-rooms-reprint.txt", t::QUIET_ROOMS_REPRINT.as_bytes().to_vec()),
        ("texts/withdrawn-map.txt", t::WITHDRAWN_MAP.as_bytes().to_vec()),
        ("texts/mill-ocr.txt", t::MILL_OCR.as_bytes().to_vec()),
        ("texts/mill-transcription.txt", t::MILL_CORRECTED.as_bytes().to_vec()),
        ("scans/mill-1887-page-1.png", gen_assets::scan_png(&t::MILL_SCAN_LINES, 1887)),
        ("scans/mill-1887-page-1.ocr.json", four_eve_core::strict_json::to_document_bytes(&mill_layer)?),
        ("epub/a-grammar-of-small-things.epub", {
            let chapters: Vec<(String, Vec<String>)> =
                t::GRAMMAR.iter().map(|(h, ps)| ((*h).to_owned(), ps.iter().map(|p| (*p).to_owned()).collect())).collect();
            gen_assets::epub("A Grammar of Small Things", "Sorin Vlad (demo author)", "en", "urn:4eve:demo:grammar-of-small-things", &chapters)?
        }),
        (
            "pdf/notes-on-winter-bees.pdf",
            gen_assets::pdf("Notes on Winter Bees", &t::BEES.iter().map(|p| p.iter().map(|l| (*l).to_owned()).collect()).collect::<Vec<_>>()),
        ),
    ];
    for (path, bytes) in &files {
        write_new(&path.split('/').fold(dir.to_path_buf(), |acc, c| acc.join(c)), bytes)?;
    }
    let manifest = json!({
        "schema": "4eve.import/1",
        "source": {
            "name": "4Eve Library demo collection",
            "terms": "Original works written for the 4Eve Library project. Test-only permission for the purposes test and demo. Authors, publishers and identifiers are fictional and may coincide with real assignments by chance.",
            "provenance": "Generated by `4eve demo` from crates/cli/src/demo_texts.rs and crates/cli/src/gen.rs."
        },
        "works": [
            {"key": "lighthouse", "titles": [{"value": "The Lighthouse Keeper's Almanac", "lang": "en"}, {"value": "Almanahul paznicului de far", "lang": "ro", "kind": "translated"}], "contributors": [{"name": "Mara Ionescu (demo author)", "role": "author", "sort_name": "Ionescu, Mara"}], "subjects": [{"value": "Lighthouses", "lang": "en"}, {"value": "Diaries", "lang": "en"}], "original_language": "en", "summary": "A keeper's monthly notes on weather, ships and continuity."},
            {"key": "targu-jiu", "titles": [{"value": "Drumul spre Târgu Jiu", "lang": "ro"}, {"value": "The Road to Târgu Jiu", "lang": "en", "kind": "translated"}], "contributors": [{"name": "Andrei Popa (demo author)", "role": "author"}], "subjects": [{"value": "Târgu Jiu", "lang": "ro"}, {"value": "Călătorii", "lang": "ro"}], "original_language": "ro"},
            // The edition record spells the author with comma-below ș, the work record with the legacy
            // cedilla ş, as records from different cataloguers often do (the knowledge graph infers,
            // without asserting, that they name the same person).
            {"key": "tesatoarea", "titles": [{"value": "Ţesătoarea din Şiria", "lang": "ro"}], "contributors": [{"name": "Elena Mureşan (demo author)", "role": "author"}], "subjects": [{"value": "Țesături", "lang": "ro"}, {"value": "Meșteșuguri", "lang": "ro"}], "original_language": "ro"},
            {"key": "grammar", "titles": [{"value": "A Grammar of Small Things", "lang": "en"}], "contributors": [{"name": "Sorin Vlad (demo author)", "role": "author"}], "subjects": [{"value": "Language", "lang": "en"}, {"value": "Essays", "lang": "en"}], "original_language": "en"},
            {"key": "bees", "titles": [{"value": "Notes on Winter Bees", "lang": "en"}], "contributors": [{"name": "Dana Florea (demo author)", "role": "author"}], "subjects": [{"value": "Beekeeping", "lang": "en"}, {"value": "Climate records", "lang": "en"}], "original_language": "en"},
            {"key": "mill", "titles": [{"value": "Register of the Old Mill, 1887", "lang": "en"}], "contributors": [{"name": "I. Voicu", "role": "author"}], "subjects": [{"value": "Mills", "lang": "en"}, {"value": "Historical records", "lang": "en"}], "original_language": "en"},
            {"key": "alphabet", "titles": [{"value": "Αλφάβητο του λιμανιού / Alphabet of the Harbour", "lang": "el"}, {"value": "Alphabet of the Harbour", "lang": "en", "kind": "alternate"}], "contributors": [{"name": "Nikos Andreou (demo author)", "role": "author"}], "subjects": [{"value": "Bilingual books", "lang": "en"}, {"value": "Harbours", "lang": "en"}], "original_language": "el"},
            {"key": "atlas", "titles": [{"value": "Atlas of Unbuilt Bridges", "lang": "en"}], "contributors": [{"name": "Unknown compiler", "role": "compiler"}], "subjects": [{"value": "Bridges", "lang": "en"}, {"value": "Architecture", "lang": "en"}], "original_language": "en"},
            {"key": "archivist", "titles": [{"value": "The Archivist's Garden", "lang": "en"}], "contributors": [{"name": "Unknown", "role": "author"}], "subjects": [{"value": "Archives", "lang": "en"}], "original_language": "en"},
            {"key": "delta", "titles": [{"value": "Letters from the Delta", "lang": "en"}], "contributors": [{"name": "Teodora Matei (demo author)", "role": "author"}], "subjects": [{"value": "Danube Delta", "lang": "en"}, {"value": "Letters", "lang": "en"}], "original_language": "en"},
            {"key": "cantec", "titles": [{"value": t::CANTEC_TITLE, "lang": "ro"}], "contributors": [{"name": "Folclor (demo)", "role": "author"}], "subjects": [{"value": "Cântece de leagăn", "lang": "ro"}, {"value": "Poezie", "lang": "ro"}], "original_language": "ro"},
            {"key": "quiet-rooms", "titles": [{"value": "Field Guide to Quiet Rooms", "lang": "en"}], "contributors": [{"name": "Petra Albu (demo author)", "role": "author"}], "subjects": [{"value": "Interiors", "lang": "en"}, {"value": "Reading", "lang": "en"}], "original_language": "en"},
            {"key": "withdrawn-map", "titles": [{"value": "The Withdrawn Map", "lang": "en"}], "contributors": [{"name": "Demo cartographer", "role": "author"}], "subjects": [{"value": "Maps", "lang": "en"}], "original_language": "en"}
        ],
        "editions": [
            {"key": "lighthouse-en-1", "work": "lighthouse", "title": "The Lighthouse Keeper's Almanac", "language": "en", "edition_statement": "First edition", "publisher": "Harbour Light Press (fictional)", "place": "Constanța", "date": {"value": "2019", "precision": "year"}, "identifiers": [{"scheme": "isbn", "value": ISBN_LIGHTHOUSE}], "source_institution": "4Eve demo reading room", "files": [text_file("texts/lighthouse-en-1.txt", "Plain text")], "rights": rights(STATEMENT, full_grants())},
            {"key": "lighthouse-en-2", "work": "lighthouse", "title": "The Lighthouse Keeper's Almanac", "language": "en", "edition_statement": "Second, revised edition", "publisher": "Harbour Light Press (fictional)", "place": "Constanța", "date": {"value": "2021-04", "precision": "month"}, "relations": [{"kind": "revision_of", "edition": "lighthouse-en-1"}], "files": [text_file("texts/lighthouse-en-2.txt", "Plain text")], "rights": rights(STATEMENT, full_grants())},
            {"key": "lighthouse-ro", "work": "lighthouse", "title": "Almanahul paznicului de far", "language": "ro", "contributors": [{"name": "Mara Ionescu (demo author)", "role": "author"}, {"name": "Ioana Petrescu (demo translator)", "role": "translator"}], "edition_statement": "Traducere autorizată", "publisher": "Editura Far (fictional)", "place": "București", "date": {"value": "2022", "precision": "year"}, "relations": [{"kind": "translation_of", "edition": "lighthouse-en-1"}], "files": [text_file("texts/lighthouse-ro.txt", "Text simplu")], "rights": rights("Translation published with the author's and translator's test-only permission; not a public license.", full_grants())},
            {"key": "lighthouse-large-print", "work": "lighthouse", "title": "The Lighthouse Keeper's Almanac (large print, reading-room copy)", "language": "en", "edition_statement": "Large print reading-room copy", "publisher": "Harbour Light Press (fictional)", "date": {"value": "2020", "precision": "year"}, "relations": [{"kind": "reprint_of", "edition": "lighthouse-en-1"}], "files": [text_file("texts/lighthouse-large-print.txt", "Plain text (reading room)")], "rights": {"basis": "permission", "statement": "Reading-room copy: listed publicly, readable only on site by the institution's readers.", "attribution": "4Eve Library demo collection", "grants": [{"actions": ["hold", "preserve", "display_metadata", "index"], "audience": "public", "purposes": ["test", "demo"]}, {"actions": ["read", "download", "machine_process"], "audience": "institution:reading-room", "purposes": ["test", "demo"]}]}},
            {"key": "targu-jiu-ro", "work": "targu-jiu", "title": "Drumul spre Targu Jiu", "language": "ro", "publisher": "Editura Jiul (fictional)", "place": "Craiova", "date": {"value": "2018-06", "precision": "month"}, "files": [text_file("texts/drumul-spre-targu-jiu.txt", "Text simplu")], "rights": rights(STATEMENT, full_grants())},
            {"key": "tesatoarea-ro", "work": "tesatoarea", "title": "Ţesătoarea din Şiria", "language": "ro", "contributors": [{"name": "Elena Mureșan (demo author)", "role": "author"}], "publisher": "Editura Arad (fictional)", "date": {"value": "1998", "precision": "year", "approximate": true}, "files": [text_file("texts/tesatoarea-din-siria.txt", "Text simplu")], "rights": rights(STATEMENT, full_grants())},
            {"key": "grammar-en", "work": "grammar", "title": "A Grammar of Small Things", "language": "en", "publisher": "Quiet Type (fictional)", "date": {"value": "2024", "precision": "year"}, "accessibility": {"access_modes": ["textual"], "features": ["structuralNavigation", "tableOfContents", "readingOrder"], "hazards": ["none"], "summary": "EPUB 3 with headings, a navigation document, language tags and a logical reading order. Self-described; not independently certified."}, "files": [{"path": "epub/a-grammar-of-small-things.epub", "media_type": "application/epub+zip", "format_version": "EPUB 3.3", "role": "original", "label": "EPUB 3"}], "rights": rights(STATEMENT, full_grants())},
            {"key": "bees-en", "work": "bees", "title": "Notes on Winter Bees", "language": "en", "publisher": "Apiary Notes (fictional)", "date": {"value": "2023-12-01", "precision": "day"}, "accessibility": {"access_modes": ["textual", "visual"], "features": [], "hazards": ["none"], "summary": "PDF with real, selectable text. Not tagged: headings and reading order are not marked up, so screen-reader navigation is limited."}, "files": [{"path": "pdf/notes-on-winter-bees.pdf", "media_type": "application/pdf", "format_version": "PDF 1.4", "role": "original", "label": "PDF", "pages": 2, "text_access": "text"}], "rights": rights(STATEMENT, full_grants())},
            {"key": "mill-en", "work": "mill", "title": "Register of the Old Mill, 1887", "language": "en", "date": {"value": "1887-03-03", "precision": "day"}, "source_institution": "4Eve demo reading room", "description": "A single register page, scanned. The OCR text is uncertain; a manually corrected transcription is the primary text.", "accessibility": {"access_modes": ["visual", "textual"], "features": ["longDescription"], "hazards": ["none"], "summary": "The page is an image. A checked transcription is provided; the machine OCR contains errors."}, "files": [
                {"path": "scans/mill-1887-page-1.png", "key": "mill-scan", "media_type": "image/png", "role": "original", "label": "Page scan", "pages": 1, "text_access": "image-only"},
                {"path": "texts/mill-ocr.txt", "key": "mill-ocr", "media_type": "text/plain; charset=utf-8", "role": "ocr", "label": "Machine OCR (uncertain)", "derived_from": "mill-scan", "text_access": "ocr-uncertain", "transformation": {"tool": "simulated-ocr", "tool_version": "fixture-1", "configuration": "language=en; written for the fixture, no OCR engine was run"}, "quality": {"kind": "ocr-confidence", "score_permille": mill_confidence, "note": "Simulated confidence for a fixture"}},
                {"path": "scans/mill-1887-page-1.ocr.json", "key": "mill-ocr-layer", "media_type": four_eve_core::ocr::OCR_LAYER_MEDIA_TYPE, "role": "ocr-layer", "label": "OCR word positions and confidence (simulated)", "derived_from": "mill-scan", "transformation": {"tool": "simulated-ocr", "tool_version": "fixture-1", "configuration": "language=en; written for the fixture, no OCR engine was run; word boxes computed from the scan generator"}, "quality": {"kind": "ocr-confidence", "score_permille": mill_confidence, "note": "Simulated confidence for a fixture"}},
                {"path": "texts/mill-transcription.txt", "key": "mill-transcription", "media_type": "text/plain; charset=utf-8", "role": "transcription", "label": "Checked transcription", "derived_from": "mill-scan", "text_access": "text", "transformation": {"tool": "manual-transcription", "tool_version": "n/a", "reviewer": "demo reviewer"}, "quality": {"kind": "manual-review", "note": "Checked against the scan"}}
            ], "rights": rights(STATEMENT, scan_grants())},
            {"key": "alphabet-el", "work": "alphabet", "title": "Αλφάβητο του λιμανιού / Alphabet of the Harbour", "alternate_titles": [{"value": "Alphabet of the Harbour", "lang": "en", "kind": "alternate"}], "language": "el", "publisher": "Two Shores (fictional)", "date": {"value": "2020", "precision": "year"}, "files": [text_file("texts/alphabet-of-the-harbour.txt", "Plain text")], "rights": rights(STATEMENT, full_grants())},
            {"key": "atlas-en", "work": "atlas", "title": "Atlas of Unbuilt Bridges", "language": "en", "description": "Metadata-only listing: the holding institution has not granted reading or copying.", "date": {"value": "1931", "precision": "year", "approximate": true}, "rights": {"basis": "permission", "statement": "Catalogue record only. No reading, download or copying is permitted.", "grants": [{"actions": ["display_metadata", "index"], "audience": "public"}]}},
            {"key": "archivist-en", "work": "archivist", "title": "The Archivist's Garden", "language": "en", "date": {"value": null, "precision": "unknown"}, "files": [text_file("texts/archivists-garden.txt", "Plain text")], "rights": {"basis": "unknown", "statement": "Donor did not establish rights; held for review.", "grants": []}},
            {"key": "delta-en", "work": "delta", "title": "Letters from the Delta", "language": "en", "publisher": "Reed Post (fictional)", "date": {"value": "2025", "precision": "year"}, "files": [text_file("texts/letters-from-the-delta.txt", "Plain text")], "rights": {"basis": "permission", "statement": format!("Time-limited lending permission until {DELTA_UNTIL}. Not distributed in offline exports, and not machine-processed: reading permission is not machine-processing permission."), "attribution": "Teodora Matei (demo author)", "grants": [{"actions": ["hold", "preserve", "display_metadata", "index"], "audience": "public"}, {"actions": ["read", "download"], "audience": "public", "purposes": ["test", "demo"], "valid_until": DELTA_UNTIL}]}},
            {"key": "cantec-ro", "work": "cantec", "title": t::CANTEC_TITLE, "language": "ro", "date": {"value": null, "precision": "unknown"}, "files": [text_file("texts/cantec-de-leagan.txt", "Text simplu")], "rights": rights(STATEMENT, full_grants())},
            {"key": "quiet-rooms-1", "work": "quiet-rooms", "title": "Field Guide to Quiet Rooms", "language": "en", "publisher": "Lantern House (fictional)", "date": {"value": "2015", "precision": "year"}, "identifiers": [{"scheme": "isbn", "value": ISBN_QUIET}], "files": [text_file("texts/quiet-rooms.txt", "Plain text")], "rights": rights(STATEMENT, full_grants())},
            {"key": "quiet-rooms-2", "work": "quiet-rooms", "title": "Field Guide to Quiet Rooms", "language": "en", "edition_statement": "Reprint (claims the same ISBN as the 2015 edition)", "publisher": "North Shelf Books (fictional)", "date": {"value": null, "precision": "unknown"}, "identifiers": [{"scheme": "isbn", "value": ISBN_QUIET}], "relations": [{"kind": "reprint_of", "edition": "quiet-rooms-1"}], "files": [text_file("texts/quiet-rooms-reprint.txt", "Plain text")], "rights": rights(STATEMENT, full_grants())},
            {"key": "withdrawn-map-en", "work": "withdrawn-map", "title": "The Withdrawn Map", "language": "en", "date": {"value": "2024", "precision": "year"}, "files": [text_file("texts/withdrawn-map.txt", "Plain text")], "rights": rights(STATEMENT, full_grants())}
        ]
    });
    let bytes = four_eve_core::strict_json::to_document_bytes(&manifest)?;
    write_new(&dir.join("4eve-import.json"), &bytes)
}

/// The legacy prototype inventory, with its separately trusted digest returned.
pub fn write_legacy(dir: &Path) -> Result<Sha256Digest> {
    let sample = b"abc";
    write_new(&dir.join("sample.txt"), sample)?;
    let inventory = format!(
        "{{\"version\":1,\"items\":[{{\"file\":\"sample.txt\",\"title\":\"Sample\",\"author\":\"Example\",\"rights\":\"Review required\",\"bytes\":3,\"sha256\":\"{}\"}}]}}",
        Sha256Digest::of_bytes(sample)
    );
    write_new(&dir.join("inventory.json"), inventory.as_bytes())?;
    Ok(Sha256Digest::of_bytes(inventory.as_bytes()))
}

pub fn edition_key_error(key: &str) -> Error {
    Error::new(four_eve_core::Code::NotFound, format!("demo edition {key} not found"))
}
