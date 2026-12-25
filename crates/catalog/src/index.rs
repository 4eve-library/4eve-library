//! Disposable, audience-specific search index built from an authenticated release.
//!
//! Only records whose metadata may be displayed to the audience are written,
//! and full text only where indexing is permitted, so restricted titles,
//! counts, suggestions and fragments cannot leak through search.

use crate::normalize::{NORMALIZER_VERSION, fold, identifier_key};
use four_eve_core::bundle::Catalog;
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::model::{ArtifactRecord, ReleaseDoc, action};
use four_eve_policy::{Context, evaluate, records_for_artifact, records_for_edition};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const INDEX_SCHEMA: &str = "4eve.search-index/2";
pub const MAX_FULLTEXT_BYTES: usize = 2 * 1024 * 1024;

pub struct IndexInput<'a> {
    pub release: &'a ReleaseDoc,
    pub release_digest: &'a Sha256Digest,
    pub catalog: &'a Catalog,
    pub context: &'a Context,
    /// Returns extracted text for an artifact when bytes are locally available.
    pub text_for: &'a dyn Fn(&ArtifactRecord) -> Option<String>,
    pub built_at: Option<Timestamp>,
    /// Simulate an interrupted commit after this many editions (tests only).
    pub fail_after: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexStats {
    pub path: String,
    pub editions_indexed: u64,
    pub editions_hidden: u64,
    pub fulltext_indexed: u64,
    pub collection_id: String,
    pub release_sequence: u64,
    pub release_sha256: String,
    pub audience: String,
}

fn format_label(media_type: &str, text_access: Option<&str>) -> &'static str {
    match (media_type, text_access) {
        ("application/epub+zip", _) => "epub",
        ("application/pdf", _) => "pdf",
        (m, _) if m.starts_with("image/") => "scan",
        (m, _) if m.starts_with("text/") => "text",
        _ => "other",
    }
}

const SCHEMA_SQL: &str = r#"
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE editions(
  rowid INTEGER PRIMARY KEY,
  edition_id TEXT NOT NULL UNIQUE,
  work_id TEXT NOT NULL,
  title TEXT NOT NULL,
  work_title TEXT NOT NULL,
  language TEXT NOT NULL,
  year INTEGER,
  date_display TEXT,
  contributors TEXT NOT NULL,
  formats TEXT NOT NULL,
  subjects TEXT NOT NULL,
  publisher TEXT,
  identifiers TEXT NOT NULL,
  readable INTEGER NOT NULL,
  has_fulltext INTEGER NOT NULL,
  f_title TEXT NOT NULL,
  f_alt TEXT NOT NULL,
  f_contrib TEXT NOT NULL,
  f_subjects TEXT NOT NULL,
  f_ids TEXT NOT NULL,
  f_publisher TEXT NOT NULL,
  display_alt TEXT NOT NULL,
  sort_title TEXT NOT NULL,
  source TEXT,
  license TEXT
);
CREATE TABLE identifiers(key TEXT NOT NULL, edition_id TEXT NOT NULL);
CREATE INDEX identifiers_key ON identifiers(key);
CREATE VIRTUAL TABLE fts USING fts5(title, alt, contributors, subjects, ids, publisher, place, fulltext,
  tokenize = 'unicode61 remove_diacritics 0', content = '');
CREATE VIRTUAL TABLE vocab USING fts5vocab('fts', 'row');
"#;

fn sql_err(e: rusqlite::Error) -> Error {
    Error::new(Code::IoError, format!("search index: {e}"))
}

/// Remove leftovers of interrupted builds next to `path`.
fn clean_stale(path: &Path) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else { return };
    let prefix = format!("{}.building-", name.to_string_lossy());
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

pub fn build_index(path: &Path, input: &IndexInput<'_>) -> Result<IndexStats> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
    }
    clean_stale(path);
    let suffix = four_eve_core::ids::random_id("b")?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temp: PathBuf = path.with_file_name(format!("{name}.building-{}", &suffix[2..14]));
    let stats = write_index(&temp, path, input)?;
    four_eve_core::fsutil::rename_retrying(&temp, path).map_err(|e| Error::io(path.display(), &e))?;
    Ok(stats)
}

fn to_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "[]".to_owned())
}

fn write_index(temp: &Path, final_path: &Path, input: &IndexInput<'_>) -> Result<IndexStats> {
    let mut conn = Connection::open(temp).map_err(sql_err)?;
    conn.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;").map_err(sql_err)?;
    conn.execute_batch(SCHEMA_SQL).map_err(sql_err)?;
    let tx = conn.transaction().map_err(sql_err)?;
    let catalog = input.catalog;
    let withdrawn: BTreeSet<&str> = input.release.withdrawn.iter().map(|w| w.target.as_str()).collect();
    let mut stats = IndexStats {
        path: final_path.display().to_string(),
        editions_indexed: 0,
        editions_hidden: 0,
        fulltext_indexed: 0,
        collection_id: input.release.collection.id.clone(),
        release_sequence: input.release.sequence,
        release_sha256: input.release_digest.hex().to_owned(),
        audience: input.context.audience.clone(),
    };
    {
        let mut insert_edition = tx.prepare(
            "INSERT INTO editions(rowid, edition_id, work_id, title, work_title, language, year, date_display, contributors, formats, subjects, publisher, identifiers, readable, has_fulltext, f_title, f_alt, f_contrib, f_subjects, f_ids, f_publisher, display_alt, sort_title, source, license) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25)",
        ).map_err(sql_err)?;
        let mut insert_fts = tx
            .prepare("INSERT INTO fts(rowid, title, alt, contributors, subjects, ids, publisher, place, fulltext) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)")
            .map_err(sql_err)?;
        let mut insert_id = tx.prepare("INSERT INTO identifiers(key, edition_id) VALUES (?1, ?2)").map_err(sql_err)?;
        let mut rowid: i64 = 0;
        for edition in catalog.editions.values() {
            let gone = withdrawn.contains(edition.id.as_str()) || withdrawn.contains(edition.work_id.as_str());
            let records = records_for_edition(catalog, edition);
            if gone || !evaluate(action::DISPLAY_METADATA, &records, input.context, false).allowed {
                stats.editions_hidden += 1;
                continue;
            }
            if let Some(limit) = input.fail_after {
                if stats.editions_indexed as usize >= limit {
                    return Err(Error::new(Code::Interrupted, "simulated interruption while building the index; the previous index is unchanged"));
                }
            }
            rowid += 1;
            let work = catalog.works.get(&edition.work_id);
            let work_title = work.and_then(|w| w.titles.first()).map_or_else(|| edition.title.clone(), |t| t.value.clone());
            let mut contributors: Vec<String> = edition.contributors.iter().map(|c| format!("{} ({})", c.name, c.role)).collect();
            if contributors.is_empty() {
                if let Some(w) = work {
                    contributors = w.contributors.iter().map(|c| format!("{} ({})", c.name, c.role)).collect();
                }
            }
            let mut alt: Vec<String> = edition.alternate_titles.iter().map(|t| t.value.clone()).collect();
            if let Some(w) = work {
                alt.extend(w.titles.iter().map(|t| t.value.clone()).filter(|t| t != &edition.title));
            }
            let mut subjects: Vec<String> = edition.subjects.iter().map(|s| s.value.clone()).collect();
            if let Some(w) = work {
                subjects.extend(w.subjects.iter().map(|s| s.value.clone()));
            }
            subjects.sort();
            subjects.dedup();
            let artifacts: Vec<&ArtifactRecord> = catalog.artifacts_of(&edition.id).into_iter().filter(|a| !withdrawn.contains(a.id.as_str())).collect();
            // An OCR word layer accompanies a scan; it is not a reading format of its own.
            let mut formats: Vec<&str> = artifacts
                .iter()
                .filter(|a| a.media_type != four_eve_core::ocr::OCR_LAYER_MEDIA_TYPE)
                .map(|a| format_label(&a.media_type, a.text_access.as_deref()))
                .collect();
            formats.sort_unstable();
            formats.dedup();
            let readable = artifacts.iter().any(|a| evaluate(action::READ, &records_for_artifact(catalog, a), input.context, false).allowed);
            let mut fulltext = String::new();
            // Texts a later correction replaced stay readable but are not searched.
            let superseded = four_eve_core::model::superseded_texts(artifacts.iter().copied());
            for artifact in &artifacts {
                if fulltext.len() >= MAX_FULLTEXT_BYTES {
                    break;
                }
                if superseded.contains(&artifact.id) {
                    continue;
                }
                if !evaluate(action::INDEX, &records_for_artifact(catalog, artifact), input.context, false).allowed {
                    continue;
                }
                if let Some(text) = (input.text_for)(artifact) {
                    let room = MAX_FULLTEXT_BYTES.saturating_sub(fulltext.len());
                    let mut cut = text.len().min(room);
                    while !text.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    fulltext.push_str(&fold(&text[..cut]));
                    fulltext.push(' ');
                }
            }
            let has_fulltext = !fulltext.trim().is_empty();
            if has_fulltext {
                stats.fulltext_indexed += 1;
            }
            let id_text: Vec<String> = edition.identifiers.iter().map(|i| format!("{} {}", i.scheme, i.value)).collect();
            let f_title = fold(&edition.title);
            let f_alt = fold(&alt.join(" | "));
            let f_contrib = fold(&contributors.join(" | "));
            let f_subjects = fold(&subjects.join(" | "));
            let f_ids = fold(&id_text.join(" | "));
            let f_publisher = fold(edition.publisher.as_deref().unwrap_or(""));
            // Display label only: the licence of the governing rights record, else its basis.
            let license = records.iter().find_map(|r| r.license.clone()).or_else(|| records.first().map(|r| r.basis.clone()));
            insert_edition
                .execute(params![
                    rowid,
                    edition.id,
                    edition.work_id,
                    edition.title,
                    work_title,
                    edition.language,
                    edition.date.year(),
                    edition.date.value,
                    to_json(&contributors),
                    to_json(&formats),
                    to_json(&subjects),
                    edition.publisher,
                    to_json(&edition.identifiers.iter().map(|i| format!("{}:{}", i.scheme, i.value)).collect::<Vec<_>>()),
                    readable,
                    has_fulltext,
                    f_title,
                    f_alt,
                    f_contrib,
                    f_subjects,
                    f_ids,
                    f_publisher,
                    alt.join(" | "),
                    f_title,
                    edition.source_institution,
                    license,
                ])
                .map_err(sql_err)?;
            insert_fts
                .execute(params![rowid, f_title, f_alt, f_contrib, f_subjects, f_ids, f_publisher, fold(edition.place.as_deref().unwrap_or("")), fulltext])
                .map_err(sql_err)?;
            for identifier in &edition.identifiers {
                insert_id.execute(params![identifier_key(&identifier.scheme, &identifier.value), edition.id]).map_err(sql_err)?;
            }
            stats.editions_indexed += 1;
        }
        let mut meta = tx.prepare("INSERT INTO meta(key, value) VALUES (?1, ?2)").map_err(sql_err)?;
        for (k, v) in [
            ("index_schema", INDEX_SCHEMA.to_owned()),
            ("normalizer", NORMALIZER_VERSION.to_owned()),
            ("collection_id", stats.collection_id.clone()),
            ("collection_title", input.release.collection.title.clone()),
            ("release_sequence", stats.release_sequence.to_string()),
            ("release_sha256", stats.release_sha256.clone()),
            ("release_created", input.release.created.format()),
            ("audience", stats.audience.clone()),
            ("built_at", input.built_at.map(Timestamp::format).unwrap_or_default()),
        ] {
            meta.execute(params![k, v]).map_err(sql_err)?;
        }
    }
    tx.commit().map_err(sql_err)?;
    conn.execute_batch("INSERT INTO fts(fts) VALUES('optimize');").map_err(sql_err)?;
    drop(conn);
    Ok(stats)
}
