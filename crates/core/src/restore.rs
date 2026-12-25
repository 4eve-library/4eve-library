//! Multi-source reconciliation and recovery into a fresh destination.
//!
//! Sources are read-only inputs. A release is selected only after it
//! authenticates against the separately supplied trust reference. Every
//! required item is taken from the first source holding a copy whose size and
//! SHA-256 match, written to a staging directory, re-read, and only then
//! published by an atomic rename. A complete restore with any gap fails and
//! publishes nothing; salvage is a separate, explicitly labeled operation.

use crate::bundle::{self, Catalog, read_limited};
use crate::clock::Timestamp;
use crate::digest::{FileCheck, Sha256Digest, check_file};
use crate::error::{Code, Error, Finding, Result, Severity};
use crate::fsutil::{SpaceProbe, copy_verified, is_occupied, required_with_headroom, write_atomic, write_new};
use crate::model::{CollectionPointer, Completeness, FormatDoc, ReleaseDoc, ReleaseRef, TrustAnchor, TrustDoc, permits_offline_distribution, schema};
use crate::strict_json::{self, Limits};
use crate::trust::{DelegationEvidence, SignatureStatus, authenticate_release};
use crate::verify::{ItemRef, Outcome, VerifyOptions, verify_bundle};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Copy, Default)]
pub struct FaultPlan {
    /// Simulate an interruption after this many items have been written in this run.
    pub fail_after_items: Option<usize>,
}

/// A callback run inside the staging directory before final verification.
pub type StageHook<'a> = &'a dyn Fn(&Path) -> Result<()>;

pub struct RestoreRequest<'a> {
    pub sources: Vec<PathBuf>,
    pub trust: &'a TrustDoc,
    pub output: PathBuf,
    pub collection: Option<String>,
    pub salvage: bool,
    pub resume: bool,
    pub space: &'a dyn SpaceProbe,
    pub fault: FaultPlan,
    pub now: Option<Timestamp>,
    pub generator: String,
    /// Runs inside the staging directory before final verification (for example to build an index).
    pub post_stage: Option<StageHook<'a>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceReport {
    pub label: String,
    pub path: String,
    pub format: String,
    pub releases: Vec<u64>,
    pub inventory: String,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attempt {
    pub source: String,
    pub result: FileCheck,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provenance {
    pub kind: String,
    pub path: String,
    pub sha256: Sha256Digest,
    pub bytes: u64,
    pub described_as: Vec<String>,
    pub source: Option<String>,
    pub attempts: Vec<Attempt>,
    pub verified_after_write: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreReport {
    pub schema: String,
    pub outcome: String,
    pub collection_id: Option<String>,
    pub collection_title: Option<String>,
    pub release: Option<ReleaseRef>,
    pub output: String,
    pub sources: Vec<SourceReport>,
    pub provenance: Vec<Provenance>,
    pub missing: Vec<ItemRef>,
    pub findings: Vec<Finding>,
    pub objects_restored: u64,
    pub bytes_restored: u64,
    pub final_verification: Option<Outcome>,
    pub started: Option<Timestamp>,
    pub elapsed_ms: u128,
    pub tool: String,
}

impl RestoreReport {
    fn new(req: &RestoreRequest<'_>) -> Self {
        Self {
            schema: schema::RESTORE_REPORT.to_owned(),
            outcome: "failed".to_owned(),
            collection_id: None,
            collection_title: None,
            release: None,
            output: req.output.display().to_string(),
            sources: Vec::new(),
            provenance: Vec::new(),
            missing: Vec::new(),
            findings: Vec::new(),
            objects_restored: 0,
            bytes_restored: 0,
            final_verification: None,
            started: req.now,
            elapsed_ms: 0,
            tool: req.generator.clone(),
        }
    }

    /// Plain-text summary for people.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "4Eve Library restore report");
        let _ = writeln!(out, "Outcome: {}", self.outcome.to_uppercase());
        if let Some(t) = &self.collection_title {
            let _ = writeln!(out, "Collection: {t} ({})", self.collection_id.as_deref().unwrap_or("?"));
        }
        if let Some(r) = &self.release {
            let _ = writeln!(out, "Release: {} sha256:{}", r.sequence, r.sha256);
        }
        let _ = writeln!(out, "Destination: {}", self.output);
        let _ = writeln!(out, "Objects restored: {} ({} bytes)", self.objects_restored, self.bytes_restored);
        let _ = writeln!(out, "\nSources:");
        for s in &self.sources {
            let _ = writeln!(out, "  [{}] {} — format {}, releases {:?}, inventory {}", s.label, s.path, s.format, s.releases, s.inventory);
        }
        let _ = writeln!(out, "\nPer-item provenance:");
        for p in &self.provenance {
            let tried: Vec<String> = p.attempts.iter().map(|a| format!("{}={:?}", a.source, a.result)).collect();
            let _ = writeln!(
                out,
                "  {} {} <- {} [{}]{}",
                p.kind,
                p.path,
                p.source.as_deref().unwrap_or("NO VALID COPY"),
                tried.join(", "),
                if p.verified_after_write { " verified-after-write" } else { "" }
            );
            if !p.described_as.is_empty() {
                let _ = writeln!(out, "      {}", p.described_as.join("; "));
            }
        }
        if !self.missing.is_empty() {
            let _ = writeln!(out, "\nGAPS (no valid copy in any source):");
            for m in &self.missing {
                let _ = writeln!(out, "  {} {} {}", m.kind, m.path, m.described_as.join("; "));
            }
        }
        let notable: Vec<&Finding> = self.findings.iter().filter(|f| f.severity != Severity::Info).collect();
        if !notable.is_empty() {
            let _ = writeln!(out, "\nFindings:");
            for f in notable {
                let _ = writeln!(out, "  {:?} {} {}: {}", f.severity, f.code, f.subject, f.message);
            }
        }
        out
    }
}

use std::fmt::Write as _;

struct Candidate {
    release: ReleaseDoc,
    manifest: Vec<u8>,
    sources: Vec<String>,
    authenticated: bool,
}

/// A manifest whose own signatures do not authenticate it (yet): it may still be vouched for
/// by the predecessor link of an authenticated release.
struct Unproven {
    label: String,
    seq: u64,
    digest: Sha256Digest,
    release: ReleaseDoc,
    manifest: Vec<u8>,
    errors: Vec<Finding>,
}

struct Needed {
    kind: &'static str,
    dest: String,
    alternates: Vec<String>,
    digest: Sha256Digest,
    bytes: u64,
    described: Vec<String>,
}

struct Plan {
    anchor: TrustAnchor,
    target: ReleaseRef,
    release: ReleaseDoc,
    in_memory: Vec<(String, Vec<u8>)>,
    copies: Vec<(Needed, Option<PathBuf>, Vec<Attempt>)>,
}

fn label_for(index: usize) -> String {
    let letters = ["A", "B", "C", "D", "E", "F", "G", "H"];
    letters.get(index).map_or_else(|| format!("S{}", index + 1), |l| (*l).to_owned())
}

pub fn staging_path(output: &Path) -> PathBuf {
    let name = output.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "restore".to_owned());
    output.with_file_name(format!(".{name}.4eve-restore-staging"))
}

/// Remove an interrupted restore's staging directory (explicit rollback).
pub fn discard_staging(output: &Path) -> Result<bool> {
    let staging = staging_path(output);
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(|e| Error::io(staging.display(), &e))?;
        return Ok(true);
    }
    Ok(false)
}

/// Restore a collection. On failure the report is returned alongside the error.
pub fn restore(req: &RestoreRequest<'_>) -> std::result::Result<RestoreReport, (Error, Box<RestoreReport>)> {
    let started = Instant::now();
    let mut report = RestoreReport::new(req);
    let result = run(req, &mut report);
    report.elapsed_ms = started.elapsed().as_millis();
    match result {
        Ok(()) => Ok(report),
        Err(e) => {
            report.findings.push(Finding::from_error(&e));
            Err((e, Box::new(report)))
        }
    }
}

fn run(req: &RestoreRequest<'_>, report: &mut RestoreReport) -> Result<()> {
    if is_occupied(&req.output) {
        return Err(Error::new(Code::DestinationExists, format!("{} already exists; choose a fresh destination", req.output.display())));
    }
    let staging = staging_path(&req.output);
    if staging.exists() && !req.resume {
        return Err(Error::new(Code::RestoreStagingExists, format!("interrupted restore found at {}; rerun with --resume or discard it", staging.display())));
    }
    if req.sources.is_empty() {
        return Err(Error::new(Code::Usage, "at least one source is required"));
    }
    let plan = plan(req, report)?;
    report.collection_id = Some(plan.release.collection.id.clone());
    report.collection_title = Some(plan.release.collection.title.clone());
    report.release = Some(plan.target.clone());

    let mut gaps = Vec::new();
    for (needed, chosen, attempts) in &plan.copies {
        report.provenance.push(Provenance {
            kind: needed.kind.to_owned(),
            path: needed.dest.clone(),
            sha256: needed.digest.clone(),
            bytes: needed.bytes,
            described_as: needed.described.clone(),
            source: chosen.as_ref().and_then(|_| attempts.iter().find(|a| a.result == FileCheck::Valid).map(|a| a.source.clone())),
            attempts: attempts.clone(),
            verified_after_write: false,
        });
        if chosen.is_none() {
            gaps.push(ItemRef {
                kind: needed.kind.to_owned(),
                path: needed.dest.clone(),
                sha256: Some(needed.digest.clone()),
                bytes: Some(needed.bytes),
                described_as: needed.described.clone(),
                problem: Some(FileCheck::Missing),
            });
        }
    }
    report.missing = gaps.clone();
    if !gaps.is_empty() && !req.salvage {
        let names: Vec<String> = gaps.iter().map(|g| format!("{} ({})", g.path, g.described_as.join("; "))).collect();
        return Err(Error::new(Code::RestoreIncomplete, format!("no valid copy of {} item(s): {}. Nothing was published.", gaps.len(), names.join(", "))));
    }

    let journal_path = staging.join("local").join("restore-journal.ndjson");
    let mut done: BTreeSet<String> = BTreeSet::new();
    if staging.exists() {
        done = read_journal(&journal_path, &plan.target)?;
    } else {
        std::fs::create_dir_all(staging.join("local")).map_err(|e| Error::io(staging.display(), &e))?;
        let header = serde_json::json!({"schema": schema::RESTORE_JOURNAL, "release": plan.target, "output": req.output.display().to_string()});
        let mut line = strict_json::to_canonical_line(&header)?;
        line.push(b'\n');
        write_atomic(&journal_path, &line)?;
    }

    let pending: u64 = plan.copies.iter().filter(|(n, c, _)| c.is_some() && !done.contains(&n.dest)).map(|(n, _, _)| n.bytes).sum::<u64>()
        + plan.in_memory.iter().map(|(_, b)| b.len() as u64).sum::<u64>();
    let need = required_with_headroom(pending);
    let available = req.space.available(&staging).map_err(|e| Error::io(staging.display(), &e))?;
    if available < need {
        if done.is_empty() {
            let _ = std::fs::remove_dir_all(&staging);
        }
        return Err(Error::new(Code::InsufficientSpace, format!("need {need} bytes including headroom, {available} available")));
    }

    let mut journal = std::fs::OpenOptions::new().append(true).open(&journal_path).map_err(|e| Error::io(journal_path.display(), &e))?;
    let mut written = 0usize;
    for (rel, bytes) in &plan.in_memory {
        let dest = staging.join(rel);
        if done.contains(rel) && std::fs::read(&dest).is_ok_and(|b| &b == bytes) {
            continue;
        }
        let _ = std::fs::remove_file(&dest);
        write_new(&dest, bytes)?;
        append_journal(&mut journal, rel)?;
        written += 1;
        fault_check(req.fault, written)?;
    }
    for (index, (needed, chosen, _)) in plan.copies.iter().enumerate() {
        let Some(src) = chosen else { continue };
        let dest = staging.join(&needed.dest);
        let already = done.contains(&needed.dest) && check_file(&dest, &needed.digest, needed.bytes) == FileCheck::Valid;
        if !already {
            let _ = std::fs::remove_file(&dest);
            copy_verified(src, &dest, &needed.digest, needed.bytes)?;
            append_journal(&mut journal, &needed.dest)?;
            written += 1;
        }
        report.provenance[index].verified_after_write = true;
        if needed.kind == "object" {
            report.objects_restored += 1;
            report.bytes_restored += needed.bytes;
        }
        if !already {
            fault_check(req.fault, written)?;
        }
    }
    drop(journal);

    let completeness = if report.missing.is_empty() { Completeness::Complete } else { Completeness::Partial };
    write_generated(&staging, &plan, completeness, req, report)?;
    if let Some(hook) = req.post_stage {
        hook(&staging)?;
    }
    let trust = TrustDoc { anchors: vec![plan.anchor.clone()], ..req.trust.clone() };
    let check = verify_bundle(&staging, &trust, &VerifyOptions { now: req.now, skip_object_digests: false });
    report.final_verification = Some(check.outcome);
    let expected = if completeness == Completeness::Complete { Outcome::Valid } else { Outcome::Partial };
    if check.outcome != expected {
        report.findings.extend(check.findings.into_iter().filter(|f| f.severity == Severity::Error));
        return Err(Error::new(
            Code::Internal,
            format!("restored copy did not verify ({:?}); staging kept at {} for inspection", check.outcome, staging.display()),
        ));
    }
    report.outcome = if completeness == Completeness::Complete { "complete" } else { "partial" }.to_owned();
    let _ = std::fs::remove_file(&journal_path);
    let json = strict_json::to_document_bytes(&*report)?;
    write_atomic(&staging.join("local").join("restore-report.json"), &json)?;
    write_atomic(&staging.join("local").join("restore-report.txt"), report.to_text().as_bytes())?;
    crate::fsutil::rename_retrying(&staging, &req.output).map_err(|e| Error::io(req.output.display(), &e))?;
    Ok(())
}

fn fault_check(fault: FaultPlan, written: usize) -> Result<()> {
    match fault.fail_after_items {
        Some(limit) if written >= limit => Err(Error::new(Code::Interrupted, format!("simulated interruption after {written} item(s); resume with --resume"))),
        _ => Ok(()),
    }
}

fn append_journal(journal: &mut std::fs::File, rel: &str) -> Result<()> {
    let mut line = strict_json::to_canonical_line(&serde_json::json!({"done": rel}))?;
    line.push(b'\n');
    journal.write_all(&line).and_then(|_| journal.sync_data()).map_err(|e| Error::io("restore journal", &e))
}

fn read_journal(path: &Path, target: &ReleaseRef) -> Result<BTreeSet<String>> {
    let bytes = std::fs::read(path).map_err(|_| Error::new(Code::RestoreJournalMismatch, "staging exists without a readable journal; discard it"))?;
    let valid_len = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |p| p + 1);
    let lines = strict_json::parse_ndjson(&bytes[..valid_len], &Limits::RECORD)?;
    let header = lines.first().ok_or_else(|| Error::new(Code::RestoreJournalMismatch, "empty journal"))?;
    let release: ReleaseRef =
        serde_json::from_value(header["release"].clone()).map_err(|_| Error::new(Code::RestoreJournalMismatch, "journal header unreadable"))?;
    if &release != target {
        return Err(Error::new(
            Code::RestoreJournalMismatch,
            format!("staging belongs to release {} {}, not {} {}", release.sequence, release.sha256, target.sequence, target.sha256),
        ));
    }
    Ok(lines.iter().skip(1).filter_map(|l| l["done"].as_str().map(str::to_owned)).collect())
}

fn plan(req: &RestoreRequest<'_>, report: &mut RestoreReport) -> Result<Plan> {
    let mut usable: Vec<(String, PathBuf)> = Vec::new();
    let mut signature_pool: BTreeMap<u64, Vec<(String, Vec<u8>, String)>> = BTreeMap::new();
    let mut delegation_pool: BTreeMap<u64, Vec<DelegationEvidence>> = BTreeMap::new();
    let mut manifests: Vec<(usize, u64, Vec<u8>)> = Vec::new();
    for (i, source) in req.sources.iter().enumerate() {
        let label = label_for(i);
        let mut sr = SourceReport {
            label: label.clone(),
            path: source.display().to_string(),
            format: "ok".into(),
            releases: Vec::new(),
            inventory: "not examined".into(),
            findings: Vec::new(),
        };
        match bundle::read_format(source) {
            Ok(_) => {}
            Err(e) if e.code == Code::FormatMissing => {
                sr.format = "missing (objects still usable)".into();
                sr.findings.push(Finding::warning(e.code, "format.json", e.message));
            }
            Err(e) => {
                sr.format = format!("refused: {}", e.code);
                sr.inventory = "refused: source format not supported".into();
                sr.findings.push(Finding::error(e.code, "format.json", e.message));
                report.sources.push(sr);
                continue;
            }
        }
        let (sequences, findings) = bundle::list_releases(source);
        sr.findings.extend(findings);
        sr.releases = sequences.clone();
        for seq in sequences {
            if let Ok(bytes) = read_limited(&source.join(ReleaseDoc::manifest_path(seq)), Limits::DOCUMENT.max_bytes as u64) {
                manifests.push((usable.len(), seq, bytes));
            }
            for (path, bytes) in bundle::read_signatures(source, seq) {
                signature_pool.entry(seq).or_default().push((path, bytes, label.clone()));
            }
            if let Some(evidence) = bundle::read_delegation(source, seq) {
                pool_delegation(delegation_pool.entry(seq).or_default(), evidence);
            }
        }
        usable.push((label, source.clone()));
        report.sources.push(sr);
    }

    // Authenticate every distinct manifest, pooling detached signatures from all sources.
    let mut candidates: BTreeMap<(u64, Sha256Digest), Candidate> = BTreeMap::new();
    let mut refused: BTreeMap<String, Vec<Finding>> = BTreeMap::new();
    let mut unproven: Vec<Unproven> = Vec::new();
    for (source_index, seq, bytes) in manifests {
        let label = usable[source_index].0.clone();
        let digest = Sha256Digest::of_bytes(&bytes);
        if let Some(c) = candidates.get_mut(&(seq, digest.clone())) {
            c.sources.push(label);
            continue;
        }
        let release = match bundle::parse_release(&bytes).and_then(|d| bundle::validate_release(&d, seq).map(|_| d)) {
            Ok(d) => d,
            Err(e) => {
                refused.entry(label).or_default().push(Finding::error(e.code, ReleaseDoc::manifest_path(seq), e.message));
                continue;
            }
        };
        if req.collection.as_ref().is_some_and(|c| c != &release.collection.id) {
            continue;
        }
        let Some(anchor) = req.trust.anchor_for(&release.collection.id) else {
            refused.entry(label).or_default().push(Finding::error(Code::TrustNoAnchor, ReleaseDoc::manifest_path(seq), "no trust anchor for this collection"));
            continue;
        };
        let pool: Vec<(String, Vec<u8>)> = dedup_signatures(signature_pool.get(&seq));
        let delegations = delegation_pool.get(&seq).map_or(&[][..], Vec::as_slice);
        // The rollback floor applies to the release that will be activated (checked below), not
        // to earlier releases carried as history.
        let auth = authenticate_release(&anchor.for_history(), &ReleaseDoc::manifest_path(seq), &bytes, &release, &pool, delegations);
        if !auth.authenticated {
            let errors: Vec<Finding> = auth.findings.into_iter().filter(|f| f.severity == Severity::Error).collect();
            unproven.push(Unproven { label, seq, digest, release, manifest: bytes, errors });
            continue;
        }
        candidates.insert((seq, digest), Candidate { release, manifest: bytes, sources: vec![label], authenticated: true });
    }
    // Earlier releases whose exact digest an authenticated release names as its predecessor are
    // authenticated through that chain, even when their own signers are retired or revoked.
    loop {
        let linked: BTreeSet<(u64, Sha256Digest)> =
            candidates.values().filter_map(|c| c.release.predecessor.as_ref().map(|p| (p.sequence, p.sha256.clone()))).collect();
        let Some(pos) = unproven.iter().position(|u| linked.contains(&(u.seq, u.digest.clone()))) else { break };
        let u = unproven.remove(pos);
        match candidates.get_mut(&(u.seq, u.digest.clone())) {
            Some(c) => c.sources.push(u.label),
            None => {
                candidates.insert((u.seq, u.digest), Candidate { release: u.release, manifest: u.manifest, sources: vec![u.label], authenticated: true });
            }
        }
    }
    for u in unproven {
        refused.entry(u.label).or_default().extend(u.errors);
    }
    for sr in &mut report.sources {
        if let Some(f) = refused.remove(&sr.label) {
            sr.inventory = format!("refused: {}", f.iter().map(|x| x.code.as_str()).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(", "));
            sr.findings.extend(f);
        } else if sr.inventory == "not examined" && !sr.releases.is_empty() {
            sr.inventory = "authenticated".into();
        } else if sr.releases.is_empty() && !sr.format.starts_with("refused") {
            sr.inventory = "absent (no release manifests)".into();
        }
    }

    let collections: BTreeSet<String> = candidates.values().map(|c| c.release.collection.id.clone()).collect();
    let collection_id = match collections.len() {
        0 => return Err(Error::new(Code::ReleaseMissing, "no source holds a release that authenticates against the trust reference")),
        1 => collections.into_iter().next().unwrap_or_default(),
        _ => return Err(Error::new(Code::Usage, format!("sources hold several collections {collections:?}; choose one with --collection"))),
    };
    let anchor = req.trust.anchor_for(&collection_id).cloned().ok_or_else(|| Error::new(Code::TrustNoAnchor, "no anchor"))?;

    let mut by_sequence: BTreeMap<u64, Vec<&Candidate>> = BTreeMap::new();
    for ((seq, _), c) in &candidates {
        if c.authenticated && c.release.collection.id == collection_id {
            by_sequence.entry(*seq).or_default().push(c);
        }
    }
    for (seq, list) in &by_sequence {
        if list.len() > 1 {
            let pinned = anchor.pinned_release.as_ref().filter(|p| p.sequence == *seq);
            let evidence: Vec<String> = list.iter().map(|c| format!("{} from {:?}", Sha256Digest::of_bytes(&c.manifest), c.sources)).collect();
            if pinned.is_none() {
                return Err(Error::new(
                    Code::ReleaseConflict,
                    format!(
                        "release {seq} has {} different validly signed manifests: {}. The feed is frozen; preserve the evidence and resolve it explicitly.",
                        list.len(),
                        evidence.join(" vs ")
                    ),
                ));
            }
            report.findings.push(Finding::warning(
                Code::ReleaseConflict,
                format!("releases/{seq}"),
                format!("conflicting manifests resolved by the pinned digest: {}", evidence.join(" vs ")),
            ));
        }
    }
    let (&target_seq, list) = by_sequence.iter().next_back().ok_or_else(|| Error::new(Code::ReleaseMissing, "no authenticated release"))?;
    if let Some(min) = anchor.min_sequence.filter(|m| target_seq < *m) {
        return Err(Error::new(
            Code::ReleaseRollback,
            format!(
                "the newest authenticated release in the sources is {target_seq}, older than the trusted minimum {min}; refusing to restore a rolled-back copy"
            ),
        ));
    }
    let chosen = match anchor.pinned_release.as_ref().filter(|p| p.sequence == target_seq) {
        Some(pin) => list.iter().find(|c| Sha256Digest::of_bytes(&c.manifest) == pin.sha256).copied(),
        None => list.first().copied(),
    }
    .ok_or_else(|| Error::new(Code::ReleaseMissing, "pinned release not found"))?;
    let release = chosen.release.clone();
    let digest = Sha256Digest::of_bytes(&chosen.manifest);
    let target = ReleaseRef { sequence: target_seq, sha256: digest.clone() };

    let mut in_memory = vec![(ReleaseDoc::manifest_path(target_seq), chosen.manifest.clone())];
    let delegations_for = |seq: u64| delegation_pool.get(&seq).map_or(&[][..], Vec::as_slice);
    in_memory.extend(valid_signatures(&anchor, target_seq, &chosen.manifest, &release, signature_pool.get(&target_seq), delegations_for(target_seq)));
    // Earlier authenticated releases preserve succession history (optional, never required).
    let history_anchor = anchor.for_history();
    for (seq, list) in by_sequence.iter().filter(|(s, _)| **s < target_seq) {
        if let Some(c) = list.first() {
            in_memory.push((ReleaseDoc::manifest_path(*seq), c.manifest.clone()));
            in_memory.extend(valid_signatures(&history_anchor, *seq, &c.manifest, &c.release, signature_pool.get(seq), delegations_for(*seq)));
        }
    }

    let locate = |needed: &Needed| -> (Option<PathBuf>, Vec<Attempt>) {
        let mut attempts = Vec::new();
        for (label, root) in &usable {
            for alt in &needed.alternates {
                let path = root.join(alt);
                let result = check_file(&path, &needed.digest, needed.bytes);
                if result == FileCheck::Missing && needed.alternates.len() > 1 {
                    continue;
                }
                attempts.push(Attempt { source: label.clone(), result });
                if result == FileCheck::Valid {
                    return (Some(path), attempts);
                }
            }
            if !attempts.iter().any(|a| &a.source == label) {
                attempts.push(Attempt { source: label.clone(), result: FileCheck::Missing });
            }
        }
        (None, attempts)
    };

    let mut copies = Vec::new();
    let mut catalog = Catalog::default();
    let mut catalog_complete = true;
    for segment in &release.segments {
        let needed = Needed {
            kind: "segment",
            dest: segment.path.clone(),
            alternates: vec![segment.path.clone()],
            digest: segment.sha256.clone(),
            bytes: segment.bytes,
            described: vec![segment.kind.clone()],
        };
        let (chosen, attempts) = locate(&needed);
        match &chosen {
            Some(path) => {
                let bytes = read_limited(path, segment.bytes).map_err(|e| Error::io(path.display(), &e))?;
                catalog.add_segment(&bytes)?;
            }
            None => catalog_complete = false,
        }
        copies.push((needed, chosen, attempts));
    }
    for file in &release.files {
        let copy = ReleaseDoc::file_copy_path(target_seq, &file.path);
        let needed = Needed {
            kind: "file",
            dest: copy.clone(),
            alternates: vec![copy, file.path.clone()],
            digest: file.sha256.clone(),
            bytes: file.bytes,
            described: vec![file.role.clone(), file.path.clone()],
        };
        let (chosen, attempts) = locate(&needed);
        copies.push((needed, chosen, attempts));
    }
    if !catalog_complete {
        report.findings.push(Finding::error(
            Code::SegmentMissing,
            "releases",
            "a catalog segment has no valid copy; the object list cannot be fully determined",
        ));
    }
    // An authenticated release that distributes what it may not is refused before anything is
    // written, so restricted bytes never reach the destination or its staging directory. (With a
    // catalog segment missing, rights cannot be judged here; the final verification decides.)
    for withdrawn in release.withdrawn.iter().filter(|_| catalog_complete) {
        if catalog.editions.contains_key(&withdrawn.target) || catalog.artifacts.contains_key(&withdrawn.target) {
            return Err(Error::new(Code::Withdrawn, format!("release {target_seq} still contains withdrawn {}; nothing was restored", withdrawn.target)));
        }
    }
    for artifact in catalog.artifacts.values().filter(|a| a.included && catalog_complete) {
        if !permits_offline_distribution(&catalog.rights_for_artifact(artifact), &release.audience, release.created) {
            return Err(Error::new(
                Code::ObjectNotAuthorized,
                format!(
                    "{} is included without a permanent offline_export grant for {}; nothing was restored",
                    catalog.describe_artifact(&artifact.id),
                    release.audience
                ),
            ));
        }
    }
    for (digest, object) in catalog.required_objects()? {
        let rel = digest.object_path();
        let described = object.artifacts.iter().map(|a| catalog.describe_artifact(a)).collect();
        let needed = Needed { kind: "object", dest: rel.clone(), alternates: vec![rel], digest, bytes: object.bytes, described };
        let (chosen, attempts) = locate(&needed);
        copies.push((needed, chosen, attempts));
    }
    for (label, root) in &usable {
        if let Ok((files, _)) = crate::fsutil::list_files(&root.join("objects")) {
            let expected: BTreeSet<String> = copies.iter().filter(|(n, _, _)| n.kind == "object").map(|(n, _, _)| n.dest.clone()).collect();
            let extra = files.iter().filter(|f| !expected.contains(&format!("objects/{f}"))).count();
            if extra > 0 {
                report.findings.push(Finding::warning(
                    Code::ObjectUnreferenced,
                    label.clone(),
                    format!("{extra} object(s) outside the authenticated closure were ignored and not restored"),
                ));
            }
        }
    }
    Ok(Plan { anchor, target, release, in_memory, copies })
}

fn dedup_signatures(pool: Option<&Vec<(String, Vec<u8>, String)>>) -> Vec<(String, Vec<u8>)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for (path, bytes, _) in pool.into_iter().flatten() {
        if seen.insert(Sha256Digest::of_bytes(bytes)) {
            out.push((path.clone(), bytes.clone()));
        }
    }
    out
}

fn valid_signatures(
    anchor: &TrustAnchor,
    seq: u64,
    manifest: &[u8],
    release: &ReleaseDoc,
    pool: Option<&Vec<(String, Vec<u8>, String)>>,
    delegations: &[DelegationEvidence],
) -> Vec<(String, Vec<u8>)> {
    let signatures = dedup_signatures(pool);
    let auth = authenticate_release(anchor, &ReleaseDoc::manifest_path(seq), manifest, release, &signatures, delegations);
    let mut names = BTreeSet::new();
    let mut out = Vec::new();
    for (check, (_, bytes)) in auth.checks.iter().zip(signatures.iter()) {
        if matches!(check.status, SignatureStatus::ValidTrusted | SignatureStatus::ValidDelegate) {
            let id = check.key_id.clone().unwrap_or_default().replace(':', "-");
            if names.insert(id.clone()) {
                out.push((format!("{}/signatures/{id}.json", ReleaseDoc::dir(seq)), bytes.clone()));
            }
        }
    }
    // Carry the delegation that authorized the delegate, with its counting custodian signatures.
    if let Some(check) = auth.delegation.as_ref().filter(|d| d.accepted) {
        if let Some(evidence) = delegations.iter().find(|e| Sha256Digest::of_bytes(&e.document) == check.sha256) {
            out.push((ReleaseDoc::delegation_path(seq), evidence.document.clone()));
            let mut custodians = BTreeSet::new();
            for (c, (_, bytes)) in check.checks.iter().zip(evidence.signatures.iter()) {
                if c.status == SignatureStatus::ValidTrusted {
                    let id = c.key_id.clone().unwrap_or_default();
                    if custodians.insert(id.clone()) {
                        out.push((ReleaseDoc::delegation_signature_path(seq, &id), bytes.clone()));
                    }
                }
            }
        }
    }
    out
}

/// Pool a delegation found in one source: the same document from several sources contributes
/// the union of its signatures.
fn pool_delegation(pool: &mut Vec<DelegationEvidence>, evidence: DelegationEvidence) {
    match pool.iter_mut().find(|e| e.document == evidence.document) {
        Some(existing) => {
            for (path, bytes) in evidence.signatures {
                if !existing.signatures.iter().any(|(_, b)| *b == bytes) {
                    existing.signatures.push((path, bytes));
                }
            }
        }
        None => pool.push(evidence),
    }
}

fn write_generated(staging: &Path, plan: &Plan, completeness: Completeness, req: &RestoreRequest<'_>, report: &RestoreReport) -> Result<()> {
    let format = FormatDoc::new(completeness, &req.generator);
    write_atomic(&staging.join("format.json"), &strict_json::to_document_bytes(&format)?)?;
    let pointer = CollectionPointer {
        schema: schema::COLLECTION.to_owned(),
        collection_id: plan.release.collection.id.clone(),
        title: plan.release.collection.title.clone(),
        active_release: plan.target.clone(),
        note: "Convenience pointer only. Authenticity comes from signed release manifests and a separately supplied trust reference.".to_owned(),
        extensions: Default::default(),
    };
    write_atomic(&staging.join("collection.json"), &strict_json::to_document_bytes(&pointer)?)?;
    for file in &plan.release.files {
        let src = staging.join(ReleaseDoc::file_copy_path(plan.target.sequence, &file.path));
        if src.exists() {
            let bytes = std::fs::read(&src).map_err(|e| Error::io(src.display(), &e))?;
            write_atomic(&staging.join(&file.path), &bytes)?;
        }
    }
    if completeness == Completeness::Partial {
        let missing = serde_json::json!({
            "schema": schema::MISSING_LIST,
            "collection_id": plan.release.collection.id,
            "release": plan.target,
            "missing": report.missing,
        });
        write_atomic(&staging.join("salvage").join("missing.json"), &strict_json::to_document_bytes(&missing)?)?;
        let text = format!(
            "PARTIAL SALVAGE - NOT A COMPLETE SNAPSHOT\n\nThis directory holds only the items of release {} of {} that verified.\n{} required item(s) had no valid copy in any source and are listed in salvage/missing.json.\nDo not present this copy as complete.\n",
            plan.target.sequence,
            plan.release.collection.title,
            report.missing.len()
        );
        write_atomic(&staging.join("salvage").join("README.txt"), text.as_bytes())?;
    }
    Ok(())
}
