//! Full bundle verification against a separately supplied trust reference.

use crate::bundle::{self, Catalog, LAYOUT_TOP_LEVEL, read_limited};
use crate::clock::Timestamp;
use crate::digest::{FileCheck, Sha256Digest, check_file};
use crate::error::{Code, Finding, Severity, exit};
use crate::fsutil::list_files;
use crate::model::{Completeness, ReleaseDoc, ReleaseRef, TrustDoc, permits_offline_distribution, schema};
use crate::strict_json::Limits;
use crate::trust::{Authentication, authenticate_release};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Authentic and complete.
    Valid,
    /// Authentic, but some required items are missing.
    Incomplete,
    /// A labeled partial salvage whose present items verify.
    Partial,
    /// Corrupt, unauthenticated, unsupported or conflicting.
    Invalid,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Counts {
    pub segments_expected: u64,
    pub segments_valid: u64,
    pub files_expected: u64,
    pub files_valid: u64,
    pub objects_expected: u64,
    pub objects_valid: u64,
    pub objects_missing: u64,
    pub objects_corrupt: u64,
    pub bytes_expected: u64,
    pub bytes_verified: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemRef {
    pub kind: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<Sha256Digest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub described_as: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<FileCheck>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationReport {
    pub schema: String,
    pub outcome: Outcome,
    pub bundle: String,
    pub collection_id: Option<String>,
    pub collection_title: Option<String>,
    pub active_release: Option<ReleaseRef>,
    pub releases_present: Vec<u64>,
    pub authentication: Option<Authentication>,
    pub counts: Counts,
    pub missing: Vec<ItemRef>,
    pub corrupt: Vec<ItemRef>,
    pub findings: Vec<Finding>,
    pub verifier: String,
    pub verified_at: Option<Timestamp>,
}

impl VerificationReport {
    pub fn exit_code(&self) -> u8 {
        match self.outcome {
            Outcome::Valid => exit::OK,
            Outcome::Incomplete | Outcome::Partial => exit::INCOMPLETE,
            Outcome::Invalid => {
                let errors: Vec<u8> = self.findings.iter().filter(|f| f.severity == Severity::Error).map(|f| f.code.exit_code()).collect();
                if errors.contains(&exit::UNSUPPORTED) {
                    exit::UNSUPPORTED
                } else if errors.contains(&exit::CONFLICT) {
                    exit::CONFLICT
                } else {
                    exit::VERIFICATION_FAILED
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct VerifyOptions {
    pub now: Option<Timestamp>,
    /// Check objects by presence and size only. Full SHA-256 checks are the default;
    /// callers that skip them must verify each object's digest before using it.
    pub skip_object_digests: bool,
}

/// An authenticated release together with its parsed catalog.
pub struct VerifiedRelease {
    pub release: ReleaseDoc,
    pub digest: Sha256Digest,
    pub catalog: Catalog,
}

const MISSING_CODES: &[Code] = &[Code::ObjectMissing, Code::SegmentMissing, Code::FileMissing];

pub fn verify_bundle(root: &Path, trust: &TrustDoc, options: &VerifyOptions) -> VerificationReport {
    verify_bundle_detailed(root, trust, options).0
}

/// Verify and, when the active release authenticates, also return its catalog.
pub fn verify_bundle_detailed(root: &Path, trust: &TrustDoc, options: &VerifyOptions) -> (VerificationReport, Option<VerifiedRelease>) {
    let mut r = VerificationReport {
        schema: schema::VERIFICATION_REPORT.to_owned(),
        outcome: Outcome::Invalid,
        bundle: root.display().to_string(),
        collection_id: None,
        collection_title: None,
        active_release: None,
        releases_present: Vec::new(),
        authentication: None,
        counts: Counts::default(),
        missing: Vec::new(),
        corrupt: Vec::new(),
        findings: Vec::new(),
        verifier: format!("4eve-core {}", env!("CARGO_PKG_VERSION")),
        verified_at: options.now,
    };
    let verified = run(root, trust, options, &mut r);
    r.outcome = decide(&r, verified.is_some());
    (r, verified)
}

fn decide(r: &VerificationReport, authenticated: bool) -> Outcome {
    let errors: Vec<&Finding> = r.findings.iter().filter(|f| f.severity == Severity::Error).collect();
    if !authenticated || errors.iter().any(|f| !MISSING_CODES.contains(&f.code)) {
        return Outcome::Invalid;
    }
    let labeled_partial = r.findings.iter().any(|f| f.code == Code::BundlePartial);
    if labeled_partial {
        Outcome::Partial
    } else if errors.is_empty() {
        Outcome::Valid
    } else {
        Outcome::Incomplete
    }
}

fn run(root: &Path, trust: &TrustDoc, options: &VerifyOptions, r: &mut VerificationReport) -> Option<VerifiedRelease> {
    let format = match bundle::read_format(root) {
        Ok(f) => f,
        Err(e) => {
            r.findings.push(Finding::from_error(&e.clone().with_subject("format.json")));
            return None;
        }
    };
    if format.completeness == Completeness::Partial {
        r.findings.push(Finding::info(Code::BundlePartial, "format.json", "bundle is labeled as a partial salvage; it is not a complete snapshot"));
    }
    check_layout(root, r);

    let (sequences, list_findings) = bundle::list_releases(root);
    r.findings.extend(list_findings);
    r.releases_present = sequences.clone();
    if sequences.is_empty() {
        r.findings.push(Finding::error(Code::ReleaseMissing, "releases", "no release directories found"));
        return None;
    }

    let mut authenticated: BTreeMap<u64, (ReleaseDoc, Sha256Digest)> = BTreeMap::new();
    let mut active_auth = None;
    let last = *sequences.last()?;
    // Digests vouched for by the predecessor links of releases already authenticated. History
    // is authenticated through this chain from the active release, so it stays verifiable after
    // its signing key is retired or revoked; anything outside the chain needs its own signatures.
    let mut vouched: BTreeMap<u64, Sha256Digest> = BTreeMap::new();
    for &seq in sequences.iter().rev() {
        let manifest_path = ReleaseDoc::manifest_path(seq);
        let bytes = match read_limited(&root.join(&manifest_path), Limits::DOCUMENT.max_bytes as u64) {
            Ok(b) => b,
            Err(e) => {
                r.findings.push(Finding::error(Code::ReleaseMissing, &manifest_path, format!("cannot read manifest: {e}")));
                continue;
            }
        };
        let release = match bundle::parse_release(&bytes).and_then(|d| bundle::validate_release(&d, seq).map(|_| d)) {
            Ok(d) => d,
            Err(e) => {
                r.findings.push(Finding::error(e.code, e.subject.clone().unwrap_or_else(|| manifest_path.clone()), e.message));
                continue;
            }
        };
        let Some(anchor) = trust.anchor_for(&release.collection.id) else {
            r.findings.push(Finding::error(Code::TrustNoAnchor, &manifest_path, format!("trust reference has no anchor for {}", release.collection.id)));
            continue;
        };
        let digest = Sha256Digest::of_bytes(&bytes);
        let chained = seq != last && vouched.get(&seq) == Some(&digest);
        let ok = if chained {
            true
        } else {
            let signatures = bundle::read_signatures(root, seq);
            let delegations: Vec<_> = bundle::read_delegation(root, seq).into_iter().collect();
            let history = anchor.for_history();
            let auth = authenticate_release(if seq == last { anchor } else { &history }, &manifest_path, &bytes, &release, &signatures, &delegations);
            r.findings.extend(auth.findings.iter().cloned());
            let ok = auth.authenticated;
            if seq == last {
                active_auth = Some(auth);
            }
            ok
        };
        if ok {
            if let Some(pred) = &release.predecessor {
                vouched.insert(pred.sequence, pred.sha256.clone());
            }
            authenticated.insert(seq, (release, digest));
        }
    }
    r.authentication = active_auth;

    for (seq, (release, _)) in &authenticated {
        if let Some(pred) = &release.predecessor {
            match authenticated.get(&pred.sequence) {
                Some((_, d)) if d == &pred.sha256 => {}
                Some(_) => r.findings.push(Finding::error(
                    Code::ReleasePredecessorMismatch,
                    ReleaseDoc::manifest_path(*seq),
                    "predecessor digest does not match the authenticated earlier release",
                )),
                None => r.findings.push(Finding::warning(
                    Code::ReleaseHistoryGap,
                    ReleaseDoc::manifest_path(*seq),
                    format!("predecessor release {} is not present", pred.sequence),
                )),
            }
        }
    }

    let (release, digest) = authenticated.remove(&last)?;
    r.collection_id = Some(release.collection.id.clone());
    r.collection_title = Some(release.collection.title.clone());
    r.active_release = Some(ReleaseRef { sequence: release.sequence, sha256: digest.clone() });

    let mut expected_paths: BTreeSet<String> = BTreeSet::new();
    let catalog = check_segments(root, &release, r, &mut expected_paths);
    check_files(root, &release, r, &mut expected_paths);
    let catalog = catalog.unwrap_or_default();
    r.findings.extend(catalog.check_references());

    for withdrawn in &release.withdrawn {
        if catalog.editions.contains_key(&withdrawn.target) || catalog.artifacts.contains_key(&withdrawn.target) {
            r.findings.push(Finding::error(Code::Withdrawn, &withdrawn.target, "a withdrawn item is still present in the release"));
        }
    }
    for artifact in catalog.artifacts.values().filter(|a| a.included) {
        if !permits_offline_distribution(&catalog.rights_for_artifact(artifact), &release.audience, release.created) {
            r.findings.push(Finding::error(
                Code::ObjectNotAuthorized,
                &artifact.id,
                format!("{} is included without a permanent offline_export grant for {}", catalog.describe_artifact(&artifact.id), release.audience),
            ));
        }
    }
    check_objects(root, &catalog, r, options.skip_object_digests);
    for seq in &r.releases_present {
        expected_paths.insert(ReleaseDoc::manifest_path(*seq));
    }
    check_release_dirs(root, &r.releases_present.clone(), &expected_paths, r);
    Some(VerifiedRelease { release, digest, catalog })
}

fn check_layout(root: &Path, r: &mut VerificationReport) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !LAYOUT_TOP_LEVEL.contains(&name.as_str()) {
            r.findings.push(Finding::warning(Code::BundleUnknownFile, name, "outside the v1 layout; ignored and not authenticated"));
        }
    }
    if let Ok((_, links)) = list_files(root) {
        for link in links {
            r.findings.push(Finding::error(Code::PathInvalid, link, "symbolic links are not allowed in bundles"));
        }
    }
}

fn check_segments(root: &Path, release: &ReleaseDoc, r: &mut VerificationReport, expected: &mut BTreeSet<String>) -> Option<Catalog> {
    let mut catalog = Catalog::default();
    let mut complete = true;
    for segment in &release.segments {
        r.counts.segments_expected += 1;
        expected.insert(segment.path.clone());
        let path = root.join(&segment.path);
        match check_file(&path, &segment.sha256, segment.bytes) {
            FileCheck::Valid => {}
            problem => {
                complete = false;
                let item = ItemRef {
                    kind: "segment".into(),
                    path: segment.path.clone(),
                    sha256: Some(segment.sha256.clone()),
                    bytes: Some(segment.bytes),
                    described_as: vec![segment.kind.clone()],
                    problem: Some(problem),
                };
                if problem == FileCheck::Missing {
                    r.findings.push(Finding::error(Code::SegmentMissing, &segment.path, "segment is missing"));
                    r.missing.push(item);
                } else {
                    r.findings.push(Finding::error(Code::SegmentDigestMismatch, &segment.path, format!("segment failed fixity: {problem:?}")));
                    r.corrupt.push(item);
                }
                continue;
            }
        }
        match read_limited(&path, segment.bytes)
            .map_err(|e| e.to_string())
            .and_then(|b| catalog.add_segment(&b).map_err(|e| format!("{}: {}", e.code, e.message)))
        {
            Ok(()) => r.counts.segments_valid += 1,
            Err(message) => {
                complete = false;
                let code = message.split(':').next().and_then(Code::parse).unwrap_or(Code::SchemaInvalid);
                r.findings.push(Finding::error(code, &segment.path, message));
            }
        }
    }
    if !complete {
        r.findings.push(Finding::warning(Code::SegmentMissing, "releases", "object closure is incomplete because a segment is unavailable"));
    }
    Some(catalog)
}

fn check_files(root: &Path, release: &ReleaseDoc, r: &mut VerificationReport, expected: &mut BTreeSet<String>) {
    for file in &release.files {
        r.counts.files_expected += 1;
        let copy = ReleaseDoc::file_copy_path(release.sequence, &file.path);
        expected.insert(copy.clone());
        match check_file(&root.join(&copy), &file.sha256, file.bytes) {
            FileCheck::Valid => r.counts.files_valid += 1,
            FileCheck::Missing => {
                r.findings.push(Finding::error(Code::FileMissing, &copy, "authenticated support file is missing"));
                r.missing.push(ItemRef {
                    kind: "file".into(),
                    path: copy.clone(),
                    sha256: Some(file.sha256.clone()),
                    bytes: Some(file.bytes),
                    described_as: vec![file.role.clone()],
                    problem: Some(FileCheck::Missing),
                });
            }
            problem => {
                r.findings.push(Finding::error(Code::FileDigestMismatch, &copy, format!("support file failed fixity: {problem:?}")));
                r.corrupt.push(ItemRef {
                    kind: "file".into(),
                    path: copy.clone(),
                    sha256: Some(file.sha256.clone()),
                    bytes: Some(file.bytes),
                    described_as: vec![file.role.clone()],
                    problem: Some(problem),
                });
            }
        }
        let top = root.join(&file.path);
        match check_file(&top, &file.sha256, file.bytes) {
            FileCheck::Valid => {}
            FileCheck::Missing => r.findings.push(Finding::warning(Code::SupportCopyMissing, &file.path, "top-level convenience copy is absent")),
            _ => r.findings.push(Finding::error(
                Code::SupportCopyMismatch,
                &file.path,
                "top-level copy differs from the authenticated copy; do not follow its instructions",
            )),
        }
    }
}

fn check_objects(root: &Path, catalog: &Catalog, r: &mut VerificationReport, size_only: bool) {
    let required = match catalog.required_objects() {
        Ok(req) => req,
        Err(e) => {
            r.findings.push(Finding::from_error(&e));
            return;
        }
    };
    if size_only {
        r.findings.push(Finding::info(
            Code::ObjectsNotHashed,
            "objects",
            "objects were checked by presence and size only; digests are verified when each object is read",
        ));
    }
    let mut expected_paths = BTreeSet::new();
    for (digest, object) in &required {
        let rel = digest.object_path();
        expected_paths.insert(rel.clone());
        r.counts.objects_expected += 1;
        r.counts.bytes_expected += object.bytes;
        let described: Vec<String> = object.artifacts.iter().map(|a| catalog.describe_artifact(a)).collect();
        let item = |problem| ItemRef {
            kind: "object".into(),
            path: rel.clone(),
            sha256: Some(digest.clone()),
            bytes: Some(object.bytes),
            described_as: described.clone(),
            problem: Some(problem),
        };
        let result = if size_only {
            match std::fs::symlink_metadata(root.join(&rel)) {
                Ok(m) if m.is_file() && m.len() == object.bytes => FileCheck::Valid,
                Ok(m) if m.is_file() => FileCheck::SizeMismatch,
                Ok(_) => FileCheck::Unreadable,
                Err(_) => FileCheck::Missing,
            }
        } else {
            check_file(&root.join(&rel), digest, object.bytes)
        };
        match result {
            FileCheck::Valid => {
                r.counts.objects_valid += 1;
                r.counts.bytes_verified += object.bytes;
            }
            FileCheck::Missing => {
                r.counts.objects_missing += 1;
                r.findings.push(Finding::error(Code::ObjectMissing, &rel, format!("missing: {}", described.join("; "))));
                r.missing.push(item(FileCheck::Missing));
            }
            problem => {
                r.counts.objects_corrupt += 1;
                let code = if problem == FileCheck::SizeMismatch { Code::ObjectSizeMismatch } else { Code::ObjectDigestMismatch };
                r.findings.push(Finding::error(code, &rel, format!("altered or unreadable: {}", described.join("; "))));
                r.corrupt.push(item(problem));
            }
        }
    }
    if let Ok((files, _)) = list_files(&root.join("objects")) {
        for file in files {
            let rel = format!("objects/{file}");
            if !expected_paths.contains(&rel) {
                r.findings.push(Finding::error(Code::ObjectUnreferenced, &rel, "object is not part of the authenticated release closure"));
            }
        }
    }
}

fn check_release_dirs(root: &Path, sequences: &[u64], expected: &BTreeSet<String>, r: &mut VerificationReport) {
    for seq in sequences {
        let dir = ReleaseDoc::dir(*seq);
        let Ok((files, _)) = list_files(&root.join(&dir)) else { continue };
        for file in files {
            let rel = format!("{dir}/{file}");
            let is_signature = file.starts_with("signatures/") && file.ends_with(".json") && !file[11..].contains('/');
            let is_delegation = file == "delegation/delegation.json"
                || (file.starts_with("delegation/signatures/") && file.ends_with(".json") && !file["delegation/signatures/".len()..].contains('/'));
            let is_history = !expected.contains(&rel) && (file.starts_with("segments/") || file.starts_with("files/")) && Some(seq) != sequences.last();
            if !expected.contains(&rel) && !is_signature && !is_delegation && !is_history {
                r.findings.push(Finding::warning(Code::BundleUnknownFile, rel, "not listed in the release; ignored"));
            }
        }
    }
}
