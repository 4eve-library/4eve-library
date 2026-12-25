//! Bundle layout, release parsing and catalog closure.

use crate::digest::Sha256Digest;
use crate::error::{Code, Error, Finding, Result};
use crate::model::{
    ArtifactRecord, BUNDLE_FORMAT, BUNDLE_VERSION, EditionRecord, FormatDoc, Record, ReleaseDoc, RightsRecord, SUPPORTED_FEATURES, WorkRecord, check_schema,
    schema,
};
use crate::paths::{RelPath, find_collisions};
use crate::strict_json::{self, Limits};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

/// Top-level names defined by the v1 layout.
pub const LAYOUT_TOP_LEVEL: &[&str] =
    &["README.txt", "format.json", "collection.json", "releases", "objects", "events", "policies", "licenses", "recovery", "local", "salvage"];
/// Logical support-file prefixes allowed in `release.files`.
pub const SUPPORT_PREFIXES: &[&str] = &["policies/", "licenses/", "recovery/"];
pub const MAX_SEGMENT_BYTES: u64 = 256 * 1024 * 1024;

/// Read a whole file with an upper bound (protects against resource exhaustion).
pub fn read_limited(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let mut out = Vec::new();
    file.take(limit + 1).read_to_end(&mut out)?;
    if out.len() as u64 > limit {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{} exceeds {limit} bytes", path.display())));
    }
    Ok(out)
}

pub fn read_format(root: &Path) -> Result<FormatDoc> {
    let path = root.join("format.json");
    let bytes = match read_limited(&path, Limits::DOCUMENT.max_bytes as u64) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Error::new(Code::FormatMissing, format!("{} has no format.json", root.display())));
        }
        Err(e) => return Err(Error::io(path.display(), &e)),
    };
    let doc: FormatDoc = strict_json::parse_typed(&bytes, &Limits::DOCUMENT).map_err(|e| e.with_subject("format.json"))?;
    check_format(&doc)?;
    Ok(doc)
}

/// Version and mandatory-feature negotiation.
pub fn check_format(doc: &FormatDoc) -> Result<()> {
    check_schema(&doc.schema, schema::FORMAT)?;
    if doc.format != BUNDLE_FORMAT {
        return Err(Error::new(Code::SchemaInvalid, format!("format {:?} is not {BUNDLE_FORMAT}", doc.format)));
    }
    if doc.version != BUNDLE_VERSION {
        return Err(Error::new(Code::FormatUnsupportedVersion, format!("bundle version {} is not supported (supported: {BUNDLE_VERSION})", doc.version)));
    }
    for feature in &doc.required_features {
        if !SUPPORTED_FEATURES.contains(&feature.as_str()) {
            return Err(Error::new(Code::FormatUnsupportedFeature, format!("mandatory feature {feature:?} is not supported")).with_subject("format.json"));
        }
    }
    Ok(())
}

/// List release sequence directories. Non-canonical names are reported, never guessed.
pub fn list_releases(root: &Path) -> (Vec<u64>, Vec<Finding>) {
    let mut sequences = Vec::new();
    let mut findings = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join("releases")) else {
        return (sequences, findings);
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let canonical = !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()) && !(name.len() > 1 && name.starts_with('0'));
        match name.parse::<u64>() {
            Ok(n) if canonical && n > 0 && entry.path().is_dir() => sequences.push(n),
            _ => findings.push(Finding::warning(Code::PathNoncanonical, format!("releases/{name}"), "not a canonical release directory; ignored")),
        }
    }
    sequences.sort_unstable();
    (sequences, findings)
}

/// Read every `*.json` signature file for a release, sorted by name.
pub fn read_signatures(root: &Path, sequence: u64) -> Vec<(String, Vec<u8>)> {
    let dir = root.join(ReleaseDoc::dir(sequence)).join("signatures");
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".json") && entry.path().is_file() {
                if let Ok(bytes) = read_limited(&entry.path(), 64 * 1024) {
                    out.push((format!("{}/signatures/{name}", ReleaseDoc::dir(sequence)), bytes));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Read the delegation carried by a release (`releases/<n>/delegation/`), if any.
pub fn read_delegation(root: &Path, sequence: u64) -> Option<crate::trust::DelegationEvidence> {
    let path = ReleaseDoc::delegation_path(sequence);
    let document = read_limited(&root.join(&path), Limits::DOCUMENT.max_bytes as u64).ok()?;
    let dir = root.join(ReleaseDoc::dir(sequence)).join("delegation").join("signatures");
    let mut signatures = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".json") && entry.path().is_file() {
                if let Ok(bytes) = read_limited(&entry.path(), 64 * 1024) {
                    signatures.push((format!("{}/delegation/signatures/{name}", ReleaseDoc::dir(sequence)), bytes));
                }
            }
        }
    }
    signatures.sort_by(|a, b| a.0.cmp(&b.0));
    Some(crate::trust::DelegationEvidence { path, document, signatures })
}

pub fn parse_release(bytes: &[u8]) -> Result<ReleaseDoc> {
    let doc: ReleaseDoc = strict_json::parse_typed(bytes, &Limits::DOCUMENT)?;
    check_schema(&doc.schema, schema::RELEASE)?;
    Ok(doc)
}

/// Structural validation of a release manifest, including every path it names.
pub fn validate_release(release: &ReleaseDoc, expected_sequence: u64) -> Result<()> {
    let subject = ReleaseDoc::manifest_path(expected_sequence);
    if release.sequence != expected_sequence {
        return Err(
            Error::new(Code::SchemaInvalid, format!("manifest says sequence {} but is stored as {expected_sequence}", release.sequence)).with_subject(subject)
        );
    }
    crate::ids::validate_id(&release.collection.id)?;
    if let Some(p) = &release.predecessor {
        if p.sequence >= release.sequence {
            return Err(Error::new(Code::SchemaInvalid, "predecessor must have a lower sequence").with_subject(subject));
        }
    }
    let mut seen = BTreeSet::new();
    for segment in &release.segments {
        check_schema(&segment.schema, schema::RECORDS).map_err(|e| e.with_subject(segment.path.clone()))?;
        let expected = format!("{}/segments/{}.ndjson", ReleaseDoc::dir(release.sequence), segment.sha256);
        let path = RelPath::parse(&segment.path)?;
        if path.as_str() != expected {
            return Err(Error::new(Code::PathInvalid, format!("segment path must be {expected}")).with_subject(segment.path.clone()));
        }
        if segment.bytes > MAX_SEGMENT_BYTES {
            return Err(Error::new(Code::JsonTooLarge, "segment exceeds size limit").with_subject(segment.path.clone()));
        }
        if !seen.insert(path.as_str().to_owned()) {
            return Err(Error::new(Code::PathCollision, "segment listed twice").with_subject(segment.path.clone()));
        }
    }
    let mut paths = Vec::new();
    for file in &release.files {
        let path = RelPath::parse(&file.path)?;
        let allowed = file.path == "README.txt" || SUPPORT_PREFIXES.iter().any(|p| file.path.starts_with(p));
        if !allowed {
            return Err(
                Error::new(Code::PathInvalid, "support files must be README.txt or under policies/, licenses/ or recovery/").with_subject(file.path.clone())
            );
        }
        RelPath::parse(&ReleaseDoc::file_copy_path(release.sequence, &file.path))?;
        paths.push(path);
    }
    if let Some((a, b)) = find_collisions(paths.iter()).into_iter().next() {
        return Err(Error::new(Code::PathCollision, format!("{a} collides with {b}")).with_subject(b.to_string()));
    }
    Ok(())
}

/// The authenticated catalog of a release: records parsed from all segments.
#[derive(Debug, Default, Clone)]
pub struct Catalog {
    pub works: BTreeMap<String, WorkRecord>,
    pub editions: BTreeMap<String, EditionRecord>,
    pub artifacts: BTreeMap<String, ArtifactRecord>,
    pub rights: BTreeMap<String, RightsRecord>,
    pub unknown: Vec<Value>,
    /// Ids of rights records by target and of artifacts by edition, kept current by [`Catalog::add`]
    /// so that per-edition lookups do not scan the whole catalog.
    rights_by_target: BTreeMap<String, BTreeSet<String>>,
    artifacts_by_edition: BTreeMap<String, BTreeSet<String>>,
}

impl Catalog {
    pub fn add_segment(&mut self, bytes: &[u8]) -> Result<()> {
        for value in strict_json::parse_ndjson(bytes, &Limits::RECORD)? {
            self.add(Record::from_value(value)?)?;
        }
        Ok(())
    }

    pub fn add(&mut self, record: Record) -> Result<()> {
        let dup = |id: &str| Error::new(Code::RecordDuplicateId, format!("duplicate record id {id}")).with_subject(id.to_owned());
        match record {
            Record::Work(r) => {
                if self.works.contains_key(&r.id) {
                    return Err(dup(&r.id));
                }
                self.works.insert(r.id.clone(), r);
            }
            Record::Edition(r) => {
                if self.editions.contains_key(&r.id) {
                    return Err(dup(&r.id));
                }
                self.editions.insert(r.id.clone(), r);
            }
            Record::Artifact(r) => {
                if self.artifacts.contains_key(&r.id) {
                    return Err(dup(&r.id));
                }
                self.artifacts_by_edition.entry(r.edition_id.clone()).or_default().insert(r.id.clone());
                self.artifacts.insert(r.id.clone(), r);
            }
            Record::Rights(r) => {
                if self.rights.contains_key(&r.id) {
                    return Err(dup(&r.id));
                }
                self.rights_by_target.entry(r.target.clone()).or_default().insert(r.id.clone());
                self.rights.insert(r.id.clone(), r);
            }
            Record::Unknown { value, .. } => self.unknown.push(value),
        }
        Ok(())
    }

    /// Check that every reference resolves.
    pub fn check_references(&self) -> Vec<Finding> {
        let mut out = Vec::new();
        let dangling = |from: &str, to: &str| Finding::error(Code::RecordDanglingReference, from, format!("refers to missing {to}"));
        for e in self.editions.values() {
            if !self.works.contains_key(&e.work_id) {
                out.push(dangling(&e.id, &e.work_id));
            }
            for rel in &e.relations {
                if !self.editions.contains_key(&rel.target) && !self.works.contains_key(&rel.target) {
                    out.push(dangling(&e.id, &rel.target));
                }
            }
        }
        for a in self.artifacts.values() {
            if !self.editions.contains_key(&a.edition_id) {
                out.push(dangling(&a.id, &a.edition_id));
            }
            if let Some(src) = &a.derived_from {
                if !self.artifacts.contains_key(src) {
                    out.push(dangling(&a.id, src));
                }
            }
        }
        for r in self.rights.values() {
            let known = self.artifacts.contains_key(&r.target) || self.editions.contains_key(&r.target) || self.works.contains_key(&r.target);
            if !known {
                out.push(dangling(&r.id, &r.target));
            }
        }
        out
    }

    /// Rights records whose target is exactly `target`, in id order.
    pub fn rights_targeting(&self, target: &str) -> Vec<&RightsRecord> {
        self.rights_by_target.get(target).map(|ids| ids.iter().filter_map(|id| self.rights.get(id)).collect()).unwrap_or_default()
    }

    /// The artifacts of an edition, in id order.
    pub fn artifacts_of(&self, edition_id: &str) -> Vec<&ArtifactRecord> {
        self.artifacts_by_edition.get(edition_id).map(|ids| ids.iter().filter_map(|id| self.artifacts.get(id)).collect()).unwrap_or_default()
    }

    /// Rights records targeting any of `targets`, once each, in id order.
    fn rights_for_targets(&self, targets: &[&str]) -> Vec<&RightsRecord> {
        let ids: BTreeSet<&String> = targets.iter().filter_map(|t| self.rights_by_target.get(*t)).flatten().collect();
        ids.into_iter().filter_map(|id| self.rights.get(id)).collect()
    }

    /// Rights records that apply to an artifact (its own, its edition's and its work's).
    pub fn rights_for_artifact(&self, artifact: &ArtifactRecord) -> Vec<&RightsRecord> {
        match self.editions.get(&artifact.edition_id) {
            Some(e) => self.rights_for_targets(&[&artifact.id, &artifact.edition_id, &e.work_id]),
            None => self.rights_for_targets(&[&artifact.id, &artifact.edition_id]),
        }
    }

    pub fn rights_for_edition(&self, edition: &EditionRecord) -> Vec<&RightsRecord> {
        self.rights_for_targets(&[&edition.id, &edition.work_id])
    }

    /// Objects whose bytes must be present: unique digests of included artifacts.
    pub fn required_objects(&self) -> Result<BTreeMap<Sha256Digest, RequiredObject>> {
        let mut out: BTreeMap<Sha256Digest, RequiredObject> = BTreeMap::new();
        for a in self.artifacts.values().filter(|a| a.included) {
            let entry = out.entry(a.sha256.clone()).or_insert_with(|| RequiredObject { bytes: a.bytes, artifacts: Vec::new() });
            if entry.bytes != a.bytes {
                return Err(Error::new(Code::SchemaInvalid, format!("artifacts disagree on the size of {}", a.sha256)).with_subject(a.id.clone()));
            }
            entry.artifacts.push(a.id.clone());
        }
        Ok(out)
    }

    /// Human description of an artifact for reports: "label — edition title".
    pub fn describe_artifact(&self, artifact_id: &str) -> String {
        let Some(a) = self.artifacts.get(artifact_id) else { return artifact_id.to_owned() };
        let title = self.editions.get(&a.edition_id).map(|e| e.title.as_str()).unwrap_or("?");
        match &a.label {
            Some(l) => format!("{l} — {title}"),
            None => format!("{} — {title}", a.id),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RequiredObject {
    pub bytes: u64,
    pub artifacts: Vec<String>,
}
