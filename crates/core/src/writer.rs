//! Building and atomically committing signed releases into a bundle directory.

use crate::bundle::Catalog;
use crate::clock::Timestamp;
use crate::digest::{FileCheck, Sha256Digest, check_file};
use crate::error::{Code, Error, Result};
use crate::fsutil::{copy_verified, write_atomic, write_new};
use crate::model::{
    CollectionInfo, CollectionPointer, Completeness, Extensions, FileEntry, FormatDoc, ObjectSummary, Record, ReleaseDoc, ReleaseKind, ReleaseRef,
    SegmentEntry, SignatureDoc, SuccessorLink, WithdrawnEntry, record_value, schema,
};
use crate::strict_json;
use crate::trust::DelegationEvidence;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const SEGMENT_MAX_RECORDS: usize = 5000;

#[derive(Debug, Clone)]
pub struct SupportFile {
    pub path: String,
    pub role: String,
    pub bytes: Vec<u8>,
}

pub struct ReleaseInput {
    pub collection: CollectionInfo,
    pub sequence: u64,
    pub kind: ReleaseKind,
    pub audience: String,
    pub created: Timestamp,
    pub predecessor: Option<ReleaseRef>,
    pub records: Vec<Record>,
    pub files: Vec<SupportFile>,
    pub withdrawn: Vec<WithdrawnEntry>,
    pub successor_of: Option<SuccessorLink>,
    pub extensions: Extensions,
}

pub struct BuiltRelease {
    pub release: ReleaseDoc,
    pub manifest: Vec<u8>,
    pub digest: Sha256Digest,
    pub segments: Vec<(String, Vec<u8>)>,
    pub files: Vec<SupportFile>,
    pub catalog: Catalog,
    /// For a release signed by a delegate: the delegation and its custodian signatures,
    /// written into `releases/<n>/delegation/`.
    pub delegation: Option<DelegationEvidence>,
}

/// Segment kinds in the order a release lists them.
const KINDS: [&str; 5] = ["works", "editions", "artifacts", "rights", "extensions"];

fn value_id(v: &Value) -> &str {
    v.get("id").and_then(Value::as_str).unwrap_or("")
}

/// Segment bytes by bundle path, and the manifest's entry for each.
type Segments = (Vec<(String, Vec<u8>)>, Vec<SegmentEntry>);

/// The catalog's records as NDJSON segments of at most `SEGMENT_MAX_RECORDS` records: by type,
/// then by identifier, each serialized only when its segment is written.
fn segments_of(catalog: &Catalog, dir: &str) -> Result<Segments> {
    // Records of a type without a known schema keep their order of arrival among equal identifiers.
    let mut unknown: Vec<&Value> = catalog.unknown.iter().collect();
    unknown.sort_by(|a, b| value_id(a).cmp(value_id(b)));
    let values: [Box<dyn Iterator<Item = Result<Value>> + '_>; 5] = [
        Box::new(catalog.works.values().map(|r| record_value("work", r))),
        Box::new(catalog.editions.values().map(|r| record_value("edition", r))),
        Box::new(catalog.artifacts.values().map(|r| record_value("artifact", r))),
        Box::new(catalog.rights.values().map(|r| record_value("rights", r))),
        Box::new(unknown.into_iter().map(|v| Ok(v.clone()))),
    ];
    let (mut segments, mut entries) = (Vec::new(), Vec::new());
    for (kind, records) in KINDS.iter().zip(values) {
        let mut records = records.peekable();
        while records.peek().is_some() {
            let (mut bytes, mut count) = (Vec::new(), 0u64);
            for value in records.by_ref().take(SEGMENT_MAX_RECORDS) {
                bytes.extend(strict_json::to_canonical_line(&value?)?);
                bytes.push(b'\n');
                count += 1;
            }
            let sha = Sha256Digest::of_bytes(&bytes);
            let path = format!("{dir}/segments/{sha}.ndjson");
            entries.push(SegmentEntry {
                kind: (*kind).to_owned(),
                schema: schema::RECORDS.to_owned(),
                path: path.clone(),
                sha256: sha,
                bytes: bytes.len() as u64,
                records: count,
            });
            segments.push((path, bytes));
        }
    }
    Ok((segments, entries))
}

/// Build a deterministic release: records sorted by type and identifier, chunked into segments.
/// The records move into the catalog, which keeps each type in identifier order, and are
/// serialized from it one at a time: the release holds one copy of its records besides the
/// segment bytes.
pub fn build_release(input: ReleaseInput) -> Result<BuiltRelease> {
    let mut catalog = Catalog::default();
    for record in input.records {
        record.validate()?;
        catalog.add(record)?;
    }
    if let Some(finding) = catalog.check_references().into_iter().next() {
        return Err(Error::new(finding.code, finding.message).with_subject(finding.subject));
    }
    let required = catalog.required_objects()?;
    let (segments, entries) = segments_of(&catalog, &ReleaseDoc::dir(input.sequence))?;
    let mut files = input.files;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let file_entries = files
        .iter()
        .map(|f| FileEntry { path: f.path.clone(), role: f.role.clone(), sha256: Sha256Digest::of_bytes(&f.bytes), bytes: f.bytes.len() as u64 })
        .collect();
    let release = ReleaseDoc {
        schema: schema::RELEASE.to_owned(),
        collection: input.collection,
        sequence: input.sequence,
        kind: input.kind,
        audience: input.audience,
        created: input.created,
        predecessor: input.predecessor,
        segments: entries,
        files: file_entries,
        objects: ObjectSummary { count: required.len() as u64, bytes: required.values().map(|o| o.bytes).sum() },
        withdrawn: input.withdrawn,
        successor_of: input.successor_of,
        extensions: input.extensions,
    };
    crate::bundle::validate_release(&release, release.sequence)?;
    let manifest = strict_json::to_document_bytes(&release)?;
    let digest = Sha256Digest::of_bytes(&manifest);
    Ok(BuiltRelease { release, manifest, digest, segments, files, catalog, delegation: None })
}

/// Commit a built release. Objects are written first (idempotent, never overwritten);
/// the release directory appears atomically by rename; convenience copies follow.
pub fn write_release(
    root: &Path,
    built: &BuiltRelease,
    signatures: &[SignatureDoc],
    object_source: &dyn Fn(&Sha256Digest) -> Option<PathBuf>,
    generator: &str,
) -> Result<()> {
    std::fs::create_dir_all(root).map_err(|e| Error::io(root.display(), &e))?;
    if !root.join("format.json").exists() {
        write_atomic(&root.join("format.json"), &strict_json::to_document_bytes(&FormatDoc::new(Completeness::Complete, generator))?)?;
    }
    for (digest, object) in built.catalog.required_objects()? {
        let dest = root.join(digest.object_path());
        match check_file(&dest, &digest, object.bytes) {
            FileCheck::Valid => continue,
            FileCheck::Missing => {}
            problem => {
                return Err(Error::new(
                    Code::ObjectDigestMismatch,
                    format!("existing object is damaged ({problem:?}); run an audit and repair before releasing"),
                )
                .with_subject(digest.object_path()));
            }
        }
        let src = object_source(&digest).ok_or_else(|| Error::new(Code::ObjectMissing, format!("no source for object {digest}")))?;
        copy_verified(&src, &dest, &digest, object.bytes)?;
    }
    let final_dir = root.join(ReleaseDoc::dir(built.release.sequence));
    if final_dir.exists() {
        return Err(Error::new(Code::DestinationExists, format!("release {} already exists", built.release.sequence)));
    }
    let staging = root.join("releases").join(format!(".staging-{}", built.release.sequence));
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(|e| Error::io(staging.display(), &e))?;
    }
    let prefix = format!("{}/", ReleaseDoc::dir(built.release.sequence));
    let local = |rel: &str| staging.join(rel.strip_prefix(&prefix).unwrap_or(rel));
    write_new(&local(&ReleaseDoc::manifest_path(built.release.sequence)), &built.manifest)?;
    for (path, bytes) in authentication_files(built, signatures)? {
        write_new(&local(&path), &bytes)?;
    }
    for (path, bytes) in &built.segments {
        write_new(&local(path), bytes)?;
    }
    for file in &built.files {
        write_new(&local(&ReleaseDoc::file_copy_path(built.release.sequence, &file.path)), &file.bytes)?;
    }
    crate::fsutil::rename_retrying(&staging, &final_dir).map_err(|e| Error::io(final_dir.display(), &e))?;
    refresh_convenience_copies(root, built)
}

/// The authentication files of a release, as (bundle-relative path, exact bytes): detached
/// signatures and, for a delegate's release, the delegation with its custodian signatures.
/// No manifest digest covers them, so writers record them to repair them later.
pub fn authentication_files(built: &BuiltRelease, signatures: &[SignatureDoc]) -> Result<Vec<(String, Vec<u8>)>> {
    let seq = built.release.sequence;
    let mut out = Vec::new();
    for sig in signatures {
        out.push((format!("{}/signatures/{}.json", ReleaseDoc::dir(seq), sig.key_id.replace(':', "-")), strict_json::to_document_bytes(sig)?));
    }
    if let Some(delegation) = &built.delegation {
        let area = format!("{}/delegation/", ReleaseDoc::dir(seq));
        for (path, bytes) in std::iter::once((&delegation.path, &delegation.document)).chain(delegation.signatures.iter().map(|(p, b)| (p, b))) {
            if !path.starts_with(&area) || path.contains("..") {
                return Err(Error::new(Code::PathInvalid, format!("delegation file {path} is outside {area}")));
            }
            out.push((path.clone(), bytes.clone()));
        }
    }
    Ok(out)
}

/// Rewrite top-level copies and the collection pointer from a release already on disk, for
/// copies kept current by sync rather than written by this workspace. A copy is written only
/// when the authenticated file in the release directory matches its listed digest.
pub fn refresh_convenience_from_disk(root: &Path, release: &ReleaseDoc, digest: &Sha256Digest) -> Result<()> {
    for file in &release.files {
        let source = crate::paths::RelPath::parse(&ReleaseDoc::file_copy_path(release.sequence, &file.path))?.under(root);
        if check_file(&source, &file.sha256, file.bytes) != FileCheck::Valid {
            continue;
        }
        let bytes = std::fs::read(&source).map_err(|e| Error::io(source.display(), &e))?;
        write_atomic(&crate::paths::RelPath::parse(&file.path)?.under(root), &bytes)?;
    }
    let pointer = CollectionPointer {
        schema: schema::COLLECTION.to_owned(),
        collection_id: release.collection.id.clone(),
        title: release.collection.title.clone(),
        active_release: ReleaseRef { sequence: release.sequence, sha256: digest.clone() },
        note: "Convenience pointer only. Authenticity comes from signed release manifests and a separately supplied trust reference.".to_owned(),
        extensions: Extensions::new(),
    };
    write_atomic(&root.join("collection.json"), &strict_json::to_document_bytes(&pointer)?)
}

/// Rewrite top-level copies and the collection pointer from the committed release.
pub fn refresh_convenience_copies(root: &Path, built: &BuiltRelease) -> Result<()> {
    for file in &built.files {
        write_atomic(&root.join(&file.path), &file.bytes)?;
    }
    let pointer = CollectionPointer {
        schema: schema::COLLECTION.to_owned(),
        collection_id: built.release.collection.id.clone(),
        title: built.release.collection.title.clone(),
        active_release: ReleaseRef { sequence: built.release.sequence, sha256: built.digest.clone() },
        note: "Convenience pointer only. Authenticity comes from signed release manifests and a separately supplied trust reference.".to_owned(),
        extensions: Extensions::new(),
    };
    write_atomic(&root.join("collection.json"), &strict_json::to_document_bytes(&pointer)?)
}
