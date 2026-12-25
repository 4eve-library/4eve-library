//! Intentional local imports into a staging area outside public paths.
//!
//! Nothing imported is ever published automatically. Rights claims from a
//! manifest are recorded as proposals with review status `pending`.

use crate::identity::load_collection;
use crate::workspace::{Workspace, sql};
use four_eve_core::digest::{Sha256Digest, hash_file};
use four_eve_core::error::{Code, Error, Finding, Result, Severity};
use four_eve_core::fsutil::copy_verified;
use four_eve_core::ids::{derived_id, prefix, random_id};
use four_eve_core::model::{
    Accessibility, ArtifactRecord, Contributor, EditionRecord, Grant, Identifier, PartialDate, Quality, Relation, Review, RightsRecord, Subject, Title,
    Transformation, WorkRecord,
};
use four_eve_core::paths::{RelPath, find_collisions};
use four_eve_core::strict_json::{self, Limits};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const IMPORT_SCHEMA: &str = "4eve.import/1";
pub const MANIFEST_NAME: &str = "4eve-import.json";

#[derive(Debug, Clone, Copy)]
pub struct ImportLimits {
    pub max_file_bytes: u64,
    pub max_files: usize,
    pub max_total_bytes: u64,
    pub max_zip_entries: usize,
    pub max_zip_ratio: u64,
    pub max_zip_uncompressed: u64,
    pub max_image_pixels: u64,
    pub max_path_depth: usize,
}

impl Default for ImportLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 1024 * 1024 * 1024,
            max_files: 10_000,
            max_total_bytes: 20 * 1024 * 1024 * 1024,
            max_zip_entries: 5_000,
            max_zip_ratio: 100,
            max_zip_uncompressed: 2 * 1024 * 1024 * 1024,
            max_image_pixels: 100_000_000,
            max_path_depth: 16,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    source: SourceDecl,
    #[serde(default)]
    works: Vec<WorkDecl>,
    editions: Vec<EditionDecl>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceDecl {
    name: String,
    terms: String,
    #[serde(default)]
    provenance: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkDecl {
    key: String,
    titles: Vec<Title>,
    #[serde(default)]
    contributors: Vec<Contributor>,
    #[serde(default)]
    subjects: Vec<Subject>,
    #[serde(default)]
    original_language: Option<String>,
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RelationDecl {
    kind: String,
    edition: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileDecl {
    path: String,
    media_type: String,
    role: String,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    format_version: Option<String>,
    #[serde(default)]
    derived_from: Option<String>,
    #[serde(default)]
    transformation: Option<Transformation>,
    #[serde(default)]
    quality: Option<Quality>,
    #[serde(default)]
    pages: Option<u32>,
    #[serde(default)]
    text_access: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RightsDecl {
    basis: String,
    statement: String,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    attribution: Option<String>,
    #[serde(default)]
    grants: Vec<Grant>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EditionDecl {
    key: String,
    work: String,
    title: String,
    #[serde(default)]
    alternate_titles: Vec<Title>,
    language: String,
    #[serde(default)]
    contributors: Vec<Contributor>,
    #[serde(default)]
    edition_statement: Option<String>,
    #[serde(default)]
    publisher: Option<String>,
    #[serde(default)]
    place: Option<String>,
    #[serde(default = "PartialDate::unknown")]
    date: PartialDate,
    #[serde(default)]
    identifiers: Vec<Identifier>,
    #[serde(default)]
    subjects: Vec<Subject>,
    #[serde(default)]
    relations: Vec<RelationDecl>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    accessibility: Option<Accessibility>,
    #[serde(default)]
    source_institution: Option<String>,
    #[serde(default)]
    provenance: Option<String>,
    #[serde(default)]
    files: Vec<FileDecl>,
    rights: RightsDecl,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StagedSummary {
    pub item_id: String,
    pub edition_id: String,
    pub key: String,
    pub title: String,
    pub files: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RejectedSummary {
    pub key: String,
    pub title: String,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportSummary {
    pub import_id: String,
    pub collection: String,
    pub source: String,
    /// The provenance recorded for the staged editions (manifest statement and transfer).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provenance: Option<String>,
    pub staged: Vec<StagedSummary>,
    pub rejected: Vec<RejectedSummary>,
    pub notice: String,
}

/// Detect a media type from content signatures, never from the file name.
pub fn detect_media_type(path: &Path) -> Result<String> {
    let mut head = [0u8; 4096];
    let mut file = std::fs::File::open(path).map_err(|e| Error::io(path.display(), &e))?;
    let n = file.read(&mut head).map_err(|e| Error::io(path.display(), &e))?;
    let head = &head[..n];
    Ok(if head.starts_with(b"%PDF-") {
        "application/pdf".into()
    } else if head.starts_with(b"PK\x03\x04") {
        if head.len() > 58 && &head[30..38] == b"mimetype" && head[38..].starts_with(b"application/epub+zip") {
            "application/epub+zip".into()
        } else {
            "application/zip".into()
        }
    } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png".into()
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg".into()
    } else if !head.contains(&0) && (std::str::from_utf8(head).is_ok() || n == head.len() && valid_utf8_prefix(head)) {
        "text/plain".into()
    } else {
        "application/octet-stream".into()
    })
}

fn valid_utf8_prefix(bytes: &[u8]) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && bytes.len() - e.valid_up_to() < 4,
    }
}

fn base_type(media_type: &str) -> String {
    media_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// Structural safety checks. Integrity does not prove a file is safe; no antivirus scan is claimed.
pub fn check_content(path: &Path, media: &str, limits: &ImportLimits, subject: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let fail = |m: String| Finding::error(Code::ImportUnsafeContent, subject, m);
    match media {
        "text/plain" => match std::fs::read(path) {
            Ok(bytes) if std::str::from_utf8(&bytes).is_ok() => {}
            Ok(_) => out.push(Finding::error(Code::ImportInvalid, subject, "text is not valid UTF-8")),
            Err(e) => out.push(Finding::error(Code::IoError, subject, e.to_string())),
        },
        "application/pdf" => match std::fs::read(path) {
            Ok(bytes) => {
                let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
                for (needle, what) in [
                    (&b"/JavaScript"[..], "JavaScript"),
                    (b"/JS", "JavaScript"),
                    (b"/Launch", "launch actions"),
                    (b"/EmbeddedFile", "embedded files"),
                    (b"/RichMedia", "rich media"),
                    (b"/Encrypt", "encryption or DRM"),
                ] {
                    if has(needle) {
                        out.push(fail(format!("PDF contains {what}; active or protected content is not accepted")));
                    }
                }
                if !bytes.windows(5).rev().take(1024).any(|w| w == b"%%EOF") {
                    out.push(Finding::warning(Code::ImportInvalid, subject, "PDF has no end-of-file marker near the end"));
                }
            }
            Err(e) => out.push(Finding::error(Code::IoError, subject, e.to_string())),
        },
        "application/epub+zip" => out.extend(check_epub(path, limits, subject)),
        "image/png" => match std::fs::read(path) {
            Ok(bytes) if bytes.len() >= 24 => {
                let w = u64::from(u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]));
                let h = u64::from(u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]));
                if w == 0 || h == 0 || w * h > limits.max_image_pixels {
                    out.push(Finding::error(Code::ImportLimitExceeded, subject, format!("image dimensions {w}x{h} exceed the configured limit")));
                }
            }
            _ => out.push(Finding::error(Code::ImportInvalid, subject, "PNG header is truncated")),
        },
        "image/jpeg" => {}
        four_eve_core::ocr::OCR_LAYER_MEDIA_TYPE => match std::fs::read(path) {
            Ok(bytes) => {
                if let Err(e) = four_eve_core::ocr::parse_layer(&bytes) {
                    out.push(Finding::error(Code::ImportInvalid, subject, format!("OCR layer: {}", e.message)));
                }
            }
            Err(e) => out.push(Finding::error(Code::IoError, subject, e.to_string())),
        },
        other => out.push(Finding::error(
            Code::ImportFormatMismatch,
            subject,
            format!("unsupported content type {other}; supported: text, EPUB, PDF, PNG, JPEG, OCR layers ({})", four_eve_core::ocr::OCR_LAYER_MEDIA_TYPE),
        )),
    }
    out.push(Finding::info(Code::ImportInvalid, subject, "structural checks only; no antivirus scan was performed"));
    out
}

fn check_epub(path: &Path, limits: &ImportLimits, subject: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let fail = |code: Code, m: String| Finding::error(code, subject, m);
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => return vec![fail(Code::IoError, e.to_string())],
    };
    let mut archive = match zip::ZipArchive::new(file) {
        Ok(a) => a,
        Err(e) => return vec![fail(Code::ImportInvalid, format!("EPUB is not a readable ZIP container: {e}"))],
    };
    if archive.len() > limits.max_zip_entries {
        return vec![fail(Code::ImportLimitExceeded, format!("EPUB has {} entries; limit is {}", archive.len(), limits.max_zip_entries))];
    }
    let mut total = 0u64;
    let mut names = Vec::new();
    let (mut scripted, mut remote, mut container) = (false, false, false);
    for i in 0..archive.len() {
        let mut entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(e) => return vec![fail(Code::ImportInvalid, format!("unreadable entry {i}: {e}"))],
        };
        let name = match entry.name() {
            Ok(n) => n.into_owned(),
            Err(_) => return vec![fail(Code::ImportInvalid, format!("entry {i} has an undecodable name"))],
        };
        if entry.enclosed_name().is_none() || name.starts_with('/') || name.contains("..") || name.contains('\\') {
            return vec![fail(Code::PathTraversal, format!("EPUB entry {name:?} escapes the container"))];
        }
        if name.split('/').count() > limits.max_path_depth {
            return vec![fail(Code::ImportLimitExceeded, format!("EPUB entry {name:?} is nested too deeply"))];
        }
        if i == 0 && name != "mimetype" {
            out.push(Finding::warning(Code::ImportInvalid, subject, "the first EPUB entry should be the uncompressed mimetype file"));
        }
        let ratio = entry.size() / entry.compressed_size().max(1);
        total = total.saturating_add(entry.size());
        if ratio > limits.max_zip_ratio || total > limits.max_zip_uncompressed {
            return vec![fail(
                Code::ImportLimitExceeded,
                "EPUB expands beyond the configured size or compression-ratio limits (possible decompression bomb)".into(),
            )];
        }
        let lower = name.to_ascii_lowercase();
        if lower == "meta-inf/encryption.xml" || lower == "meta-inf/rights.xml" {
            return vec![fail(Code::ImportUnsafeContent, "EPUB is encrypted or carries DRM; it is not accepted".into())];
        }
        if lower == "meta-inf/container.xml" {
            container = true;
        }
        if lower.ends_with(".xhtml") || lower.ends_with(".html") || lower.ends_with(".htm") || lower.ends_with(".css") || lower.ends_with(".opf") {
            let mut text = String::new();
            if (&mut entry).take(32 * 1024 * 1024).read_to_string(&mut text).is_ok() {
                let t = text.to_ascii_lowercase();
                scripted |= t.contains("<script");
                remote |= t.contains("src=\"http") || t.contains("href=\"http") && t.contains("stylesheet") || t.contains("url(http");
            }
        }
        names.push(name);
    }
    if !container {
        out.push(fail(Code::ImportInvalid, "EPUB has no META-INF/container.xml".into()));
    }
    let rel: Vec<RelPath> = names.iter().filter_map(|n| RelPath::parse(n.trim_end_matches('/')).ok()).collect();
    if let Some((a, b)) = find_collisions(rel.iter()).into_iter().next() {
        out.push(fail(Code::PathCollision, format!("EPUB entries {a} and {b} collide on case-insensitive systems")));
    }
    if scripted {
        out.push(Finding::warning(Code::ImportUnsafeContent, subject, "EPUB contains scripts; readers disable all scripts"));
    }
    if remote {
        out.push(Finding::warning(Code::ImportUnsafeContent, subject, "EPUB references remote resources; readers never load them"));
    }
    out
}

pub(crate) fn simple_key(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// How the files arrived when a transfer package carried them (a BagIt bag): its provenance
/// statement and the SHA-256 of each payload file as validated, keyed by path relative to the
/// import directory. Each file must still have that digest when it is staged.
pub struct Received {
    pub provenance: String,
    pub expected: std::collections::BTreeMap<String, String>,
}

/// Stage an import from a directory containing `4eve-import.json`.
pub fn import_directory(ws: &mut Workspace, dir: &Path, collection: &str, actor: &str, limits: &ImportLimits) -> Result<ImportSummary> {
    import_received(ws, dir, collection, actor, limits, None)
}

/// Read a manifest the way staging does, without staging anything.
pub(crate) fn check_manifest(bytes: &[u8]) -> Result<()> {
    let manifest: Manifest = strict_json::parse_typed(bytes, &Limits::DOCUMENT)?;
    four_eve_core::model::check_schema(&manifest.schema, IMPORT_SCHEMA)
}

/// [`import_directory`] for files that arrived in a validated transfer package.
pub fn import_received(
    ws: &mut Workspace,
    dir: &Path,
    collection: &str,
    actor: &str,
    limits: &ImportLimits,
    received: Option<&Received>,
) -> Result<ImportSummary> {
    let _lease = ws.lease("import")?;
    // One transaction: an import is staged completely or not at all, with one durable commit.
    ws.atomically(|ws| stage_import(ws, dir, collection, actor, limits, received))
}

fn stage_import(ws: &mut Workspace, dir: &Path, collection: &str, actor: &str, limits: &ImportLimits, received: Option<&Received>) -> Result<ImportSummary> {
    let col = load_collection(ws, collection)?;
    crate::access::authorize(ws, actor, crate::access::Capability::StageImport, Some(&col))?;
    let manifest_path = dir.join(MANIFEST_NAME);
    let bytes = std::fs::read(&manifest_path).map_err(|_| Error::new(Code::ImportInvalid, format!("{} has no {MANIFEST_NAME}", dir.display())))?;
    let manifest: Manifest = strict_json::parse_typed(&bytes, &Limits::DOCUMENT)?;
    four_eve_core::model::check_schema(&manifest.schema, IMPORT_SCHEMA)?;
    if manifest.source.name.trim().is_empty() || manifest.source.terms.trim().is_empty() {
        return Err(Error::new(Code::ImportProvenanceRequired, "the manifest must declare source.name and source.terms"));
    }
    let source_provenance = match (manifest.source.provenance.clone(), received) {
        (Some(declared), Some(r)) => Some(format!("{declared} {}", r.provenance)),
        (None, Some(r)) => Some(r.provenance.clone()),
        (declared, None) => declared,
    };
    let file_count: usize = manifest.editions.iter().map(|e| e.files.len()).sum();
    if file_count > limits.max_files {
        return Err(Error::new(Code::ImportLimitExceeded, format!("{file_count} files exceed the limit of {}", limits.max_files)));
    }
    let import_id = random_id(prefix::IMPORT)?;
    let now = ws.now()?;
    let staging = ws.staging_dir().join(&import_id).join("files");
    let cid = col.collection_id.clone();
    let mut summary = ImportSummary {
        import_id: import_id.clone(),
        collection: col.slug.clone(),
        source: manifest.source.name.clone(),
        provenance: source_provenance.clone(),
        staged: Vec::new(),
        rejected: Vec::new(),
        notice: "Staged items are not published. Review and approve them explicitly, then create a release.".into(),
    };
    let work_ids: std::collections::BTreeMap<String, String> =
        manifest.works.iter().map(|w| (w.key.clone(), derived_id(prefix::WORK, &[&cid, &w.key]))).collect();
    for work in &manifest.works {
        let record = WorkRecord {
            id: work_ids[&work.key].clone(),
            titles: work.titles.clone(),
            contributors: work.contributors.clone(),
            subjects: work.subjects.clone(),
            original_language: work.original_language.clone(),
            summary: work.summary.clone(),
            extensions: Default::default(),
        };
        four_eve_core::model::Record::Work(record.clone()).validate()?;
        let existing: Option<String> = ws
            .db
            .query_row("SELECT record FROM works WHERE collection = ?1 AND work_id = ?2", params![col.slug, record.id], |r| r.get(0))
            .optional()
            .map_err(sql)?;
        if existing.is_none() {
            ws.db
                .execute(
                    "INSERT INTO works(collection, work_id, record) VALUES (?1,?2,?3)",
                    params![col.slug, record.id, serde_json::to_string(&record).unwrap_or_default()],
                )
                .map_err(sql)?;
        }
    }
    let edition_ids: std::collections::BTreeMap<String, String> =
        manifest.editions.iter().map(|e| (e.key.clone(), derived_id(prefix::EDITION, &[&cid, &e.key]))).collect();
    let mut total_bytes = 0u64;
    // Loaded once per import: comparing each new edition with every stored one made large
    // imports quadratic (found by the 100,000-record benchmark).
    let mut matches = MatchIndex::load(ws, &col.slug)?;
    for decl in &manifest.editions {
        let mut findings = Vec::new();
        let edition_id = edition_ids[&decl.key].clone();
        let Some(work_id) = work_ids.get(&decl.work).cloned().or_else(|| {
            let id = derived_id(prefix::WORK, &[&cid, &decl.work]);
            ws.db
                .query_row("SELECT 1 FROM works WHERE collection = ?1 AND work_id = ?2", params![col.slug, id], |_| Ok(()))
                .optional()
                .ok()
                .flatten()
                .map(|_| id)
        }) else {
            summary.rejected.push(RejectedSummary {
                key: decl.key.clone(),
                title: decl.title.clone(),
                findings: vec![Finding::error(Code::RecordDanglingReference, &decl.key, format!("unknown work key {}", decl.work))],
            });
            continue;
        };
        let existing_state: Option<String> = ws
            .db
            .query_row("SELECT state FROM items WHERE collection = ?1 AND edition_id = ?2", params![col.slug, edition_id], |r| r.get(0))
            .optional()
            .map_err(sql)?;
        if let Some(state) = &existing_state {
            if state != "staged" && state != "rejected" {
                summary.rejected.push(RejectedSummary {
                    key: decl.key.clone(),
                    title: decl.title.clone(),
                    findings: vec![Finding::error(
                        Code::InvalidState,
                        &decl.key,
                        format!("edition already exists in state {state}; submit a correction instead"),
                    )],
                });
                continue;
            }
        }
        let mut relations = Vec::new();
        for rel in &decl.relations {
            match edition_ids.get(&rel.edition) {
                Some(target) => relations.push(Relation { kind: rel.kind.clone(), target: target.clone() }),
                None => findings.push(Finding::error(Code::RecordDanglingReference, &decl.key, format!("relation to unknown edition key {}", rel.edition))),
            }
        }
        let edition = EditionRecord {
            id: edition_id.clone(),
            work_id: work_id.clone(),
            title: decl.title.clone(),
            alternate_titles: decl.alternate_titles.clone(),
            language: decl.language.clone(),
            contributors: decl.contributors.clone(),
            edition_statement: decl.edition_statement.clone(),
            publisher: decl.publisher.clone(),
            place: decl.place.clone(),
            date: decl.date.clone(),
            identifiers: decl.identifiers.clone(),
            subjects: decl.subjects.clone(),
            relations,
            description: decl.description.clone(),
            accessibility: decl.accessibility.clone(),
            source_institution: decl.source_institution.clone(),
            provenance: decl.provenance.clone().or_else(|| source_provenance.clone()),
            corrections: Vec::new(),
            extensions: Default::default(),
        };
        if let Err(e) = four_eve_core::model::Record::Edition(edition.clone()).validate() {
            findings.push(Finding::error(e.code, &decl.key, e.message));
        }
        let mut artifacts = Vec::new();
        let mut rel_paths = Vec::new();
        for file in &decl.files {
            let subject = format!("{}/{}", decl.key, file.path);
            let rel = match RelPath::parse(&file.path) {
                Ok(r) => r,
                Err(e) => {
                    findings.push(Finding::error(e.code, &subject, e.message));
                    continue;
                }
            };
            if rel.as_str().split('/').count() > limits.max_path_depth {
                findings.push(Finding::error(Code::ImportLimitExceeded, &subject, "path is nested too deeply"));
                continue;
            }
            rel_paths.push(rel.clone());
            let path = rel.under(dir);
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(m) if m.is_file() => m,
                Ok(_) => {
                    findings.push(Finding::error(Code::PathInvalid, &subject, "not a regular file (links are refused)"));
                    continue;
                }
                Err(e) => {
                    findings.push(Finding::error(Code::IoError, &subject, format!("cannot read: {e}")));
                    continue;
                }
            };
            if meta.len() > limits.max_file_bytes {
                findings.push(Finding::error(Code::ImportLimitExceeded, &subject, format!("{} bytes exceed the file limit", meta.len())));
                continue;
            }
            total_bytes += meta.len();
            if total_bytes > limits.max_total_bytes {
                return Err(Error::new(Code::ImportLimitExceeded, "the import exceeds the total size limit"));
            }
            let mut detected = detect_media_type(&path)?;
            // An OCR layer is UTF-8 JSON; its declared type selects the structural check.
            if detected == "text/plain" && base_type(&file.media_type) == four_eve_core::ocr::OCR_LAYER_MEDIA_TYPE {
                detected = four_eve_core::ocr::OCR_LAYER_MEDIA_TYPE.to_owned();
            }
            if detected != base_type(&file.media_type) {
                findings.push(Finding::error(Code::ImportFormatMismatch, &subject, format!("declared {} but content is {detected}", file.media_type)));
                continue;
            }
            let checks = check_content(&path, &detected, limits, &subject);
            let blocked = checks.iter().any(|f| f.severity == Severity::Error);
            findings.extend(checks);
            if blocked {
                continue;
            }
            let (sha, len) = hash_file(&path).map_err(|e| Error::io(path.display(), &e))?;
            if let Some(r) = received {
                match r.expected.get(rel.as_str()) {
                    Some(expected) if expected == sha.hex() => {}
                    Some(_) => {
                        findings.push(Finding::error(
                            Code::ObjectDigestMismatch,
                            &subject,
                            "the file no longer matches the bag's manifest (changed after validation)",
                        ));
                        continue;
                    }
                    None => {
                        findings.push(Finding::error(Code::BagInvalid, &subject, "the file is not in the bag's payload"));
                        continue;
                    }
                }
            }
            let dest = staging.join(sha.hex());
            if !dest.exists() {
                copy_verified(&path, &dest, &sha, len)?;
            }
            let held: Option<String> =
                ws.db.query_row("SELECT sha256 FROM vault WHERE sha256 = ?1", params![sha.hex()], |r| r.get(0)).optional().map_err(sql)?;
            if held.is_some() {
                findings.push(Finding::info(
                    Code::ImportDuplicateBytes,
                    &subject,
                    "identical bytes are already held; provenance and rights stay separate for this edition",
                ));
            }
            let key = file.key.clone().unwrap_or_else(|| format!("{}:{}", decl.key, file.path));
            artifacts.push((
                key,
                ArtifactRecord {
                    id: String::new(),
                    edition_id: edition_id.clone(),
                    sha256: sha,
                    bytes: len,
                    media_type: file.media_type.clone(),
                    format_version: file.format_version.clone(),
                    role: file.role.clone(),
                    label: file.label.clone().or_else(|| Some(file.path.clone())),
                    derived_from: file.derived_from.clone(),
                    transformation: file.transformation.clone(),
                    quality: file.quality.clone(),
                    pages: file.pages,
                    text_access: file.text_access.clone(),
                    included: false,
                    extensions: Default::default(),
                },
            ));
        }
        if let Some((a, b)) = find_collisions(rel_paths.iter()).into_iter().next() {
            findings.push(Finding::error(Code::PathCollision, &decl.key, format!("{a} and {b} collide after normalization")));
        }
        let keys: std::collections::BTreeMap<String, String> = artifacts.iter().map(|(k, _)| (k.clone(), derived_id(prefix::ARTIFACT, &[&cid, k]))).collect();
        let mut records = Vec::new();
        for (key, mut artifact) in artifacts {
            artifact.id = keys[&key].clone();
            if let Some(src) = artifact.derived_from.take() {
                match keys.get(&src) {
                    Some(id) => artifact.derived_from = Some(id.clone()),
                    None => findings.push(Finding::error(Code::RecordDanglingReference, &key, format!("derived_from {src} is not a file of this edition"))),
                }
            }
            records.push(artifact);
        }
        let rights = RightsRecord {
            id: derived_id(prefix::RIGHTS, &[&cid, &decl.key, "rights"]),
            target: edition_id.clone(),
            basis: decl.rights.basis.clone(),
            statement: decl.rights.statement.clone(),
            license: decl.rights.license.clone(),
            attribution: decl.rights.attribution.clone(),
            grants: decl.rights.grants.clone(),
            review: Review { status: "pending".into(), reviewer: None, decided: None, reason_code: Some("SUBMITTED_CLAIM".into()) },
            policy_version: four_eve_policy::POLICY_VERSION.into(),
            extensions: Default::default(),
        };
        for (other_id, same_id) in matches.find(&edition) {
            findings.push(Finding::info(
                Code::ImportDuplicateBytes,
                &decl.key,
                format!(
                    "possible bibliographic match with {other_id} ({}); descriptions are kept separate until a reviewer merges them",
                    if same_id { "shared identifier" } else { "same title" }
                ),
            ));
        }
        if findings.iter().any(|f| f.severity == Severity::Error) {
            summary.rejected.push(RejectedSummary { key: decl.key.clone(), title: decl.title.clone(), findings });
            continue;
        }
        let item_id = derived_id(prefix::ITEM, &[&cid, &decl.key]);
        let file_count = records.len();
        ws.db
            .execute(
                "INSERT INTO items(item_id, collection, import_id, edition_id, state, edition, artifacts, rights, findings, imported_by, created, updated) VALUES (?1,?2,?3,?4,'staged',?5,?6,?7,?8,?9,?10,?10)
                 ON CONFLICT(item_id) DO UPDATE SET import_id = excluded.import_id, state = 'staged', edition = excluded.edition, artifacts = excluded.artifacts, rights = excluded.rights, findings = excluded.findings, imported_by = excluded.imported_by, updated = excluded.updated",
                params![item_id, col.slug, import_id, edition_id, serde_json::to_string(&edition).unwrap_or_default(), serde_json::to_string(&records).unwrap_or_default(), serde_json::to_string(&rights).unwrap_or_default(), serde_json::to_string(&findings).unwrap_or_default(), actor, now.format()],
            )
            .map_err(sql)?;
        matches.insert(&edition);

        summary.staged.push(StagedSummary { item_id, edition_id, key: decl.key.clone(), title: decl.title.clone(), files: file_count, findings });
    }
    let manifest_sha = Sha256Digest::of_bytes(&bytes);
    ws.db
        .execute(
            "INSERT INTO imports(import_id, collection, source_name, source_terms, provenance, manifest_sha256, actor, created, summary) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![import_id, col.slug, manifest.source.name, manifest.source.terms, source_provenance, manifest_sha.hex(), actor, now.format(), serde_json::json!({"staged": summary.staged.len(), "rejected": summary.rejected.len()}).to_string()],
        )
        .map_err(sql)?;
    ws.event(
        "import.staged",
        actor,
        &import_id,
        "ok",
        serde_json::json!({"collection": col.slug, "staged": summary.staged.len(), "rejected": summary.rejected.len(), "manifest_sha256": manifest_sha.hex()}),
    )?;
    Ok(summary)
}

/// Possible bibliographic matches (same simplified title or a shared identifier value) among
/// the collection's items, kept current while an import adds or replaces editions.
struct MatchIndex {
    by_title: std::collections::HashMap<String, std::collections::BTreeSet<String>>,
    by_identifier: std::collections::HashMap<String, std::collections::BTreeSet<String>>,
    keys_of: std::collections::HashMap<String, (String, Vec<String>)>,
}

impl MatchIndex {
    fn load(ws: &Workspace, slug: &str) -> Result<Self> {
        let mut index = Self { by_title: Default::default(), by_identifier: Default::default(), keys_of: Default::default() };
        let mut stmt = ws.db.prepare("SELECT edition FROM items WHERE collection = ?1").map_err(sql)?;
        let rows = stmt.query_map(params![slug], |r| r.get::<_, String>(0)).map_err(sql)?;
        for row in rows {
            if let Ok(edition) = serde_json::from_str::<EditionRecord>(&row.map_err(sql)?) {
                index.insert(&edition);
            }
        }
        Ok(index)
    }

    fn insert(&mut self, edition: &EditionRecord) {
        if let Some((title, ids)) = self.keys_of.remove(&edition.id) {
            if let Some(set) = self.by_title.get_mut(&title) {
                set.remove(&edition.id);
            }
            for id in ids {
                if let Some(set) = self.by_identifier.get_mut(&id) {
                    set.remove(&edition.id);
                }
            }
        }
        let title = simple_key(&edition.title);
        let ids: Vec<String> = edition.identifiers.iter().map(|i| simple_key(&i.value)).collect();
        self.by_title.entry(title.clone()).or_default().insert(edition.id.clone());
        for id in &ids {
            self.by_identifier.entry(id.clone()).or_default().insert(edition.id.clone());
        }
        self.keys_of.insert(edition.id.clone(), (title, ids));
    }

    /// Other editions matching `edition`, with whether they share an identifier.
    fn find(&self, edition: &EditionRecord) -> std::collections::BTreeMap<String, bool> {
        let mut out = std::collections::BTreeMap::new();
        if let Some(set) = self.by_title.get(&simple_key(&edition.title)) {
            for id in set.iter().filter(|id| **id != edition.id) {
                out.insert(id.clone(), false);
            }
        }
        for value in &edition.identifiers {
            if let Some(set) = self.by_identifier.get(&simple_key(&value.value)) {
                for id in set.iter().filter(|id| **id != edition.id) {
                    out.insert(id.clone(), true);
                }
            }
        }
        out
    }
}

/// Path of a staged file by digest.
pub fn staged_file(ws: &Workspace, import_id: &str, sha256: &str) -> PathBuf {
    ws.staging_dir().join(import_id).join("files").join(sha256)
}
