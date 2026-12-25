//! Custody: verification age, budgeted scrubbing and repair of the vault and the published
//! bundle.
//!
//! Repair replaces missing or damaged copies with copies whose SHA-256 matches a digest this
//! workspace already trusts: the digest it recorded when it signed its own release, or its vault
//! inventory. `plan` reads only. `run` reserves space for every planned write before writing
//! anything, writes each copy to a temporary file, quarantines damaged bytes as evidence (never
//! deletes them), renames into place and re-reads the result. Re-running is idempotent.

use crate::access::{Capability, authorize};
use crate::identity::{CollectionRow, load_collection};
use crate::workspace::{Workspace, sql};
use four_eve_core::bundle::{Catalog, parse_release};
use four_eve_core::digest::{FileCheck, Sha256Digest, check_file, hash_file};
use four_eve_core::error::{Code, Error, Finding, Result};
use four_eve_core::fsutil::{SpaceProbe, copy_verified, required_with_headroom};
use four_eve_core::ids::random_id;
use four_eve_core::model::{ArtifactRecord, EditionRecord, ReleaseDoc};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const REPAIR_REPORT_SCHEMA: &str = "4eve.repair-report/1";
pub const SCRUB_REPORT_SCHEMA: &str = "4eve.scrub-report/1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairAction {
    /// 1 is the most urgent.
    pub rank: u64,
    /// `unrepairable` (no verified copy was found), `last-verified-copy` or `redundant`.
    pub priority: String,
    /// `bundle` (the published bundle) or `vault` (custody copies).
    pub location: String,
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    /// `missing`, `size_mismatch`, `digest_mismatch` or `unreadable`.
    pub problem: String,
    pub described_as: Vec<String>,
    /// Verified copies found elsewhere: the other local location and the given sources.
    pub verified_copies: u64,
    pub source: Option<String>,
    pub last_verified: Option<String>,
    /// `planned`, `repaired`, `unrepairable` or `skipped-withdrawn`.
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quarantined: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairReport {
    pub schema: String,
    /// `plan` (nothing is written) or `run`.
    pub mode: String,
    pub collection: String,
    pub collection_id: String,
    pub release: u64,
    pub checked: u64,
    pub valid: u64,
    /// Ranked: unrepairable first, then last verified copies, structure before objects, oldest verification first.
    pub actions: Vec<RepairAction>,
    pub bytes_to_write: u64,
    /// Bytes that must be free before any write (planned writes plus headroom).
    pub space_required: u64,
    pub space_available: Option<u64>,
    pub bytes_written: u64,
    /// `valid` (nothing to do), `repairable` (plan), `repaired` (run) or `incomplete` (CUSTODY_UNREPAIRABLE).
    pub outcome: String,
    pub checked_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
}

impl RepairReport {
    pub fn count(&self, outcome: &str) -> usize {
        self.actions.iter().filter(|a| a.outcome == outcome).count()
    }

    pub fn to_text(&self) -> String {
        let mut s = format!(
            "Repair {} for {} (release {}): {} checked, {} valid, {} action(s). Outcome: {}.\n",
            self.mode,
            self.collection,
            self.release,
            self.checked,
            self.valid,
            self.actions.len(),
            self.outcome.to_uppercase()
        );
        for a in &self.actions {
            s.push_str(&format!(
                "  {:>3}. [{}] {} {} ({}, {} bytes) {} — {}\n",
                a.rank,
                a.priority,
                a.location,
                a.path,
                a.problem,
                a.bytes,
                match &a.source {
                    Some(src) => format!("from {src}"),
                    None => "no verified copy".to_owned(),
                },
                a.outcome
            ));
            for d in &a.described_as {
                s.push_str(&format!("       {d}\n"));
            }
        }
        if self.bytes_to_write > 0 {
            s.push_str(&format!(
                "Space: {} bytes to write; {} required with headroom; {} available.\n",
                self.bytes_to_write,
                self.space_required,
                self.space_available.map_or_else(|| "unknown".to_owned(), |b| b.to_string())
            ));
        }
        if self.count("unrepairable") > 0 {
            s.push_str("Some copies have no verified source here. Add another copy with --source <path>, or rebuild with `4eve restore`.\n");
        }
        s
    }
}

pub struct RepairOptions<'a> {
    /// Other copies of the bundle (for example exported media).
    pub sources: &'a [PathBuf],
    pub space: &'a dyn SpaceProbe,
    /// Also repair custody copies held only for withdrawn or rejected items (an explicit retention decision).
    pub include_withdrawn: bool,
}

struct Target {
    location: &'static str,
    rel: String,
    path: PathBuf,
    sha: Sha256Digest,
    bytes: u64,
    described_as: Vec<String>,
    structural: bool,
    last_verified: Option<String>,
    withdrawn_only: bool,
}

struct Candidate {
    target: Target,
    problem: FileCheck,
    alternatives: Vec<(PathBuf, String)>,
}

struct Assessment {
    release: u64,
    checked: u64,
    valid: u64,
    candidates: Vec<Candidate>,
    vault_results: Vec<(String, FileCheck)>,
}

fn join_rel(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c))
}

/// Record the result of a full read of a custody copy. `last_verified` moves only on success,
/// so verification age and damage are reported separately.
pub fn record_check(ws: &Workspace, sha256: &str, check: FileCheck, at: &str) -> Result<()> {
    if check == FileCheck::Valid {
        ws.db.execute("UPDATE vault SET last_verified = ?1, last_checked = ?1, last_result = 'valid' WHERE sha256 = ?2", params![at, sha256]).map_err(sql)?;
    } else {
        ws.db.execute("UPDATE vault SET last_checked = ?1, last_result = ?2 WHERE sha256 = ?3", params![at, problem_name(check), sha256]).map_err(sql)?;
    }
    Ok(())
}

fn problem_name(check: FileCheck) -> &'static str {
    match check {
        FileCheck::Valid => "valid",
        FileCheck::Missing => "missing",
        FileCheck::SizeMismatch => "size_mismatch",
        FileCheck::DigestMismatch => "digest_mismatch",
        FileCheck::Unreadable => "unreadable",
    }
}

/// How a file without a recorded size compares with a digest.
fn check_by_digest(path: &Path, sha: &Sha256Digest) -> FileCheck {
    match hash_file(path) {
        Ok((digest, _)) if digest == *sha => FileCheck::Valid,
        Ok(_) => FileCheck::DigestMismatch,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => FileCheck::Missing,
        Err(_) => FileCheck::Unreadable,
    }
}

#[derive(Default)]
struct Holding {
    descriptions: Vec<String>,
    collections: std::collections::BTreeSet<String>,
    active: bool,
}

/// What each custody object holds, across all collections of the workspace.
fn vault_holdings(ws: &Workspace) -> Result<BTreeMap<String, Holding>> {
    let mut stmt = ws.db.prepare("SELECT collection, state, edition, artifacts FROM items ORDER BY collection, edition_id").map_err(sql)?;
    let rows: Vec<(String, String, String, String)> =
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    let mut map: BTreeMap<String, Holding> = BTreeMap::new();
    for (collection, state, edition, artifacts) in rows {
        let title = serde_json::from_str::<EditionRecord>(&edition).map(|e| e.title).unwrap_or_default();
        for a in serde_json::from_str::<Vec<ArtifactRecord>>(&artifacts).unwrap_or_default() {
            let entry = map.entry(a.sha256.hex().to_owned()).or_default();
            entry.descriptions.push(format!("{collection}: {} — {title} [{state}]", a.label.as_deref().unwrap_or(&a.id)));
            entry.collections.insert(collection.clone());
            if !matches!(state.as_str(), "withdrawn" | "rejected") {
                entry.active = true;
            }
        }
    }
    Ok(map)
}

fn valid_alternatives(target: &Target, candidates: Vec<(PathBuf, String)>) -> Vec<(PathBuf, String)> {
    candidates.into_iter().filter(|(p, _)| p != &target.path && check_file(p, &target.sha, target.bytes) == FileCheck::Valid).collect()
}

fn assess(ws: &Workspace, col: &CollectionRow, opts: &RepairOptions<'_>) -> Result<Assessment> {
    let (sequence, release_sha): (i64, String) = ws
        .db
        .query_row("SELECT sequence, sha256 FROM releases WHERE collection = ?1 ORDER BY sequence DESC LIMIT 1", params![col.slug], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|_| Error::new(Code::NothingToRelease, format!("{} has no release to repair", col.slug)))?;
    let sequence = sequence as u64;
    let bundle = ws.collection_dir(&col.slug);
    let from_sources = |rel: &str| -> Vec<(PathBuf, String)> { opts.sources.iter().map(|s| (join_rel(s, rel), format!("source {}", s.display()))).collect() };
    let mut out = Assessment { release: sequence, checked: 0, valid: 0, candidates: vec![], vault_results: vec![] };

    // 1. The signed manifest, identified by the digest recorded when this workspace signed it.
    let manifest_rel = ReleaseDoc::manifest_path(sequence);
    let manifest_sha = Sha256Digest::parse(&release_sha)?;
    let manifest_path = join_rel(&bundle, &manifest_rel);
    out.checked += 1;
    let manifest_bytes = match check_by_digest(&manifest_path, &manifest_sha) {
        FileCheck::Valid => {
            out.valid += 1;
            Some(std::fs::read(&manifest_path).map_err(|e| Error::io(manifest_path.display(), &e))?)
        }
        problem => {
            let found: Vec<(PathBuf, String, Vec<u8>)> = from_sources(&manifest_rel)
                .into_iter()
                .filter_map(|(p, label)| std::fs::read(&p).ok().filter(|b| Sha256Digest::of_bytes(b) == manifest_sha).map(|b| (p, label, b)))
                .collect();
            let bytes = found.first().map(|(_, _, b)| b.clone());
            out.candidates.push(Candidate {
                target: Target {
                    location: "bundle",
                    rel: manifest_rel.clone(),
                    path: manifest_path.clone(),
                    sha: manifest_sha.clone(),
                    bytes: bytes.as_ref().map_or(0, |b| b.len() as u64),
                    described_as: vec!["signed release manifest".into()],
                    structural: true,
                    last_verified: None,
                    withdrawn_only: false,
                },
                problem,
                alternatives: found.into_iter().map(|(p, l, _)| (p, l)).collect(),
            });
            bytes
        }
    };

    // 1b. Authentication files (signatures, delegation): no manifest digest covers them, so their
    //     digests and an exact copy were recorded when this workspace published the release.
    let record = ws.authentication_record(&col.slug);
    let mut stmt = ws.db.prepare("SELECT path, sha256, bytes FROM release_auth WHERE collection = ?1 AND sequence = ?2 ORDER BY path").map_err(sql)?;
    let auth: Vec<(String, String, i64)> = stmt
        .query_map(params![col.slug, sequence as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(sql)?
        .collect::<rusqlite::Result<_>>()
        .map_err(sql)?;
    drop(stmt);
    for (rel, sha, len) in auth {
        let path = join_rel(&bundle, &rel);
        let described = if rel.contains("/delegation/") { "publishing delegation (authentication)" } else { "release signature (authentication)" };
        let target = Target {
            location: "bundle",
            path,
            sha: Sha256Digest::parse(&sha)?,
            bytes: len as u64,
            described_as: vec![described.to_owned()],
            structural: true,
            last_verified: None,
            withdrawn_only: false,
            rel,
        };
        out.checked += 1;
        match check_file(&target.path, &target.sha, target.bytes) {
            FileCheck::Valid => out.valid += 1,
            problem => {
                let mut options = from_sources(&target.rel);
                options.push((join_rel(&record, &target.rel), "workspace authentication record".to_owned()));
                let alternatives = valid_alternatives(&target, options);
                out.candidates.push(Candidate { target, problem, alternatives });
            }
        }
    }

    // 2. Segments and authenticated support files, by the digests in the manifest.
    let mut catalog = Catalog::default();
    if let Some(manifest_bytes) = &manifest_bytes {
        let release = parse_release(manifest_bytes)?;
        let mut structural = Vec::new();
        for s in &release.segments {
            structural.push(Target {
                location: "bundle",
                rel: s.path.clone(),
                path: join_rel(&bundle, &s.path),
                sha: s.sha256.clone(),
                bytes: s.bytes,
                described_as: vec![format!("{} catalog segment", s.kind)],
                structural: true,
                last_verified: None,
                withdrawn_only: false,
            });
        }
        for f in &release.files {
            let rel = format!("releases/{sequence}/files/{}", f.path);
            structural.push(Target {
                location: "bundle",
                path: join_rel(&bundle, &rel),
                rel,
                sha: f.sha256.clone(),
                bytes: f.bytes,
                described_as: vec![format!("authenticated file {}", f.path)],
                structural: true,
                last_verified: None,
                withdrawn_only: false,
            });
        }
        let segment_count = release.segments.len();
        for (i, target) in structural.into_iter().enumerate() {
            out.checked += 1;
            let problem = check_file(&target.path, &target.sha, target.bytes);
            let readable_from = if problem == FileCheck::Valid {
                out.valid += 1;
                Some(target.path.clone())
            } else {
                let alternatives = valid_alternatives(&target, from_sources(&target.rel));
                let first = alternatives.first().map(|(p, _)| p.clone());
                out.candidates.push(Candidate { target, problem, alternatives });
                first
            };
            if i < segment_count {
                if let Some(bytes) = readable_from.and_then(|p| std::fs::read(p).ok()) {
                    catalog.add_segment(&bytes)?;
                }
            }
        }
    }

    // 3. Objects: those the release includes, and the custody copies this collection's items
    //    use (plus copies no item references, which no other collection would repair).
    let holdings = vault_holdings(ws)?;
    let mut objects = Vec::new();
    for (sha, required) in catalog.required_objects()? {
        let rel = sha.object_path();
        let described_as = required.artifacts.iter().map(|a| catalog.describe_artifact(a)).collect();
        objects.push(Target {
            location: "bundle",
            path: join_rel(&bundle, &rel),
            rel,
            sha,
            bytes: required.bytes,
            described_as,
            structural: false,
            last_verified: None,
            withdrawn_only: false,
        });
    }
    let mut stmt = ws.db.prepare("SELECT sha256, bytes, last_verified FROM vault ORDER BY sha256").map_err(sql)?;
    let rows: Vec<(String, i64, Option<String>)> =
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    drop(stmt);
    for (hex, len, last_verified) in rows {
        let holding = holdings.get(&hex);
        if holding.is_some_and(|h| !h.collections.contains(&col.slug)) {
            continue;
        }
        let sha = Sha256Digest::parse(&hex)?;
        objects.push(Target {
            location: "vault",
            rel: format!("vault/{}", sha.object_path()),
            path: ws.vault_object(&hex),
            sha,
            bytes: len as u64,
            described_as: holding.map_or_else(|| vec!["custody copy not referenced by any item".to_owned()], |h| h.descriptions.clone()),
            structural: false,
            last_verified,
            withdrawn_only: holding.is_some_and(|h| !h.active),
        });
    }
    // Every published bundle in this workspace is a candidate source: objects are content
    // addressed and accepted only when their digest matches.
    let mut local_bundles = vec![(bundle.clone(), "published bundle".to_owned())];
    for other in crate::identity::list_collections(ws)? {
        if other.slug != col.slug {
            local_bundles.push((ws.collection_dir(&other.slug), format!("published bundle of {}", other.slug)));
        }
    }
    for target in objects {
        out.checked += 1;
        let check = check_file(&target.path, &target.sha, target.bytes);
        if target.location == "vault" {
            out.vault_results.push((target.sha.hex().to_owned(), check));
        }
        match check {
            FileCheck::Valid => out.valid += 1,
            problem => {
                let rel = target.sha.object_path();
                let mut options = Vec::new();
                if target.location == "bundle" {
                    options.push((join_rel(&ws.root.join("vault"), &rel), "vault".to_owned()));
                }
                options.extend(local_bundles.iter().map(|(root, label)| (join_rel(root, &rel), label.clone())));
                options.extend(from_sources(&rel));
                let alternatives = valid_alternatives(&target, options);
                out.candidates.push(Candidate { target, problem, alternatives });
            }
        }
    }
    Ok(out)
}

fn rank(candidates: Vec<Candidate>, include_withdrawn: bool) -> Vec<(RepairAction, Option<Candidate>)> {
    let mut list: Vec<Candidate> = candidates;
    list.sort_by(|a, b| {
        let key = |c: &Candidate| {
            (c.alternatives.len().min(2), !c.target.structural, c.target.last_verified.clone().unwrap_or_default(), c.target.bytes, c.target.rel.clone())
        };
        key(a).cmp(&key(b))
    });
    list.into_iter()
        .enumerate()
        .map(|(i, c)| {
            let copies = c.alternatives.len() as u64;
            let skipped = c.target.withdrawn_only && !include_withdrawn;
            let outcome = if skipped {
                "skipped-withdrawn"
            } else if copies == 0 {
                "unrepairable"
            } else {
                "planned"
            };
            let mut described_as = c.target.described_as.clone();
            if skipped {
                described_as
                    .push("held only for withdrawn or rejected items; repair it only after an explicit retention decision (--include-withdrawn)".into());
            }
            let action = RepairAction {
                rank: i as u64 + 1,
                priority: match copies {
                    0 => "unrepairable",
                    1 => "last-verified-copy",
                    _ => "redundant",
                }
                .into(),
                location: c.target.location.into(),
                path: c.target.rel.clone(),
                sha256: c.target.sha.hex().to_owned(),
                bytes: c.target.bytes,
                problem: problem_name(c.problem).into(),
                described_as,
                verified_copies: copies,
                source: c.alternatives.first().map(|(_, label)| label.clone()),
                last_verified: c.target.last_verified.clone(),
                outcome: outcome.into(),
                quarantined: None,
            };
            let executable = (outcome == "planned").then_some(c);
            (action, executable)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn report_for(
    col: &CollectionRow,
    mode: &str,
    release: u64,
    checked: u64,
    valid: u64,
    actions: Vec<RepairAction>,
    checked_at: String,
    actor: Option<&str>,
) -> RepairReport {
    let bytes_to_write: u64 = actions.iter().filter(|x| x.outcome == "planned").map(|x| x.bytes).sum();
    RepairReport {
        schema: REPAIR_REPORT_SCHEMA.into(),
        mode: mode.into(),
        collection: col.slug.clone(),
        collection_id: col.collection_id.clone(),
        release,
        checked,
        valid,
        actions,
        bytes_to_write,
        space_required: if bytes_to_write > 0 { required_with_headroom(bytes_to_write) } else { 0 },
        space_available: None,
        bytes_written: 0,
        outcome: String::new(),
        checked_at,
        actor: actor.map(str::to_owned),
    }
}

fn final_outcome(report: &RepairReport, done: &str) -> String {
    if report.count("unrepairable") > 0 {
        "incomplete"
    } else if report.actions.iter().all(|a| a.outcome == "skipped-withdrawn") {
        "valid"
    } else {
        done
    }
    .into()
}

/// Replace `target` atomically with a verified copy of `src`, quarantining any damaged original.
fn replace_verified(ws: &Workspace, src: &Path, target: &Target) -> Result<Option<String>> {
    let dst = &target.path;
    let parent = dst.parent().ok_or_else(|| Error::new(Code::Internal, "repair target has no parent directory"))?;
    std::fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
    let name = dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let token = random_id("tmp")?;
    let token = &token[4..16];
    let temp = parent.join(format!(".{name}.repair-{token}"));
    copy_verified(src, &temp, &target.sha, target.bytes)?;
    let mut quarantined = None;
    if dst.exists() {
        let dir = ws.root.join("state").join("quarantine");
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(dir.display(), &e))?;
        let evidence = dir.join(format!("{}-{}-{token}", target.location, target.sha.hex()));
        four_eve_core::fsutil::rename_retrying(dst, &evidence).map_err(|e| Error::io(dst.display(), &e))?;
        quarantined = Some(format!("state/quarantine/{}", evidence.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    }
    four_eve_core::fsutil::rename_retrying(&temp, dst).map_err(|e| Error::io(dst.display(), &e))?;
    match check_file(dst, &target.sha, target.bytes) {
        FileCheck::Valid => Ok(quarantined),
        other => Err(Error::new(Code::ObjectDigestMismatch, format!("re-read after repair failed: {}", problem_name(other))).with_subject(target.rel.clone())),
    }
}

/// Show what is missing or damaged, the verified source for each repair, the ranking and the
/// space needed. Reads every byte; writes nothing.
pub fn plan_repair(ws: &Workspace, collection: &str, opts: &RepairOptions<'_>) -> Result<RepairReport> {
    let col = load_collection(ws, collection)?;
    let Assessment { release, checked, valid, candidates, .. } = assess(ws, &col, opts)?;
    let actions = rank(candidates, opts.include_withdrawn).into_iter().map(|(a, _)| a).collect();
    let mut report = report_for(&col, "plan", release, checked, valid, actions, ws.now()?.format(), None);
    if report.bytes_to_write > 0 {
        report.space_available = opts.space.available(&ws.root).ok();
    }
    report.outcome = final_outcome(&report, "repairable");
    Ok(report)
}

/// Carry out the repair plan. Refuses with `INSUFFICIENT_SPACE`, writing nothing, unless every
/// planned write fits with headroom. Records the outcome as an audit event.
pub fn run_repair(ws: &mut Workspace, collection: &str, actor: &str, opts: &RepairOptions<'_>) -> Result<RepairReport> {
    let _lease = ws.lease("repair")?;
    let col = load_collection(ws, collection)?;
    authorize(ws, actor, Capability::RepairCustody, Some(&col))?;
    let Assessment { release, checked, valid, candidates, vault_results } = assess(ws, &col, opts)?;
    let now = ws.now()?.format();
    let (actions, work): (Vec<RepairAction>, Vec<Option<Candidate>>) = rank(candidates, opts.include_withdrawn).into_iter().unzip();
    let mut report = report_for(&col, "run", release, checked, valid, actions, now.clone(), Some(actor));
    for (hex, check) in &vault_results {
        record_check(ws, hex, *check, &now)?;
    }
    if report.bytes_to_write > 0 {
        let available = opts.space.available(&ws.root).map_err(|e| Error::io(ws.root.display(), &e))?;
        report.space_available = Some(available);
        if available < report.space_required {
            ws.event(
                "repair.refused",
                actor,
                &col.collection_id,
                "insufficient_space",
                serde_json::json!({"required": report.space_required, "available": available, "planned": report.count("planned")}),
            )?;
            return Err(Error::new(
                Code::InsufficientSpace,
                format!("repair needs {} bytes free (including headroom) but {available} are available; nothing was written", report.space_required),
            ));
        }
    }
    for (i, candidate) in work.into_iter().enumerate() {
        let Some(c) = candidate else { continue };
        let Some((src, _)) = c.alternatives.first() else { continue };
        match replace_verified(ws, src, &c.target) {
            Ok(quarantined) => {
                if c.target.location == "vault" {
                    record_check(ws, c.target.sha.hex(), FileCheck::Valid, &now)?;
                }
                report.bytes_written += c.target.bytes;
                report.actions[i].outcome = "repaired".into();
                report.actions[i].quarantined = quarantined;
            }
            Err(e) => {
                ws.event(
                    "repair.completed",
                    actor,
                    &col.collection_id,
                    "failed",
                    serde_json::json!({"error": e.code, "at": report.actions[i].path, "repaired": report.count("repaired")}),
                )?;
                return Err(e);
            }
        }
    }
    report.outcome = final_outcome(&report, "repaired");
    ws.event(
        "repair.completed",
        actor,
        &col.collection_id,
        &report.outcome,
        serde_json::json!({
            "release": report.release,
            "checked": report.checked,
            "repaired": report.actions.iter().filter(|a| a.outcome == "repaired").map(|a| serde_json::json!({"location": a.location, "sha256": a.sha256, "source": a.source, "quarantined": a.quarantined})).collect::<Vec<_>>(),
            "unrepairable": report.actions.iter().filter(|a| a.outcome == "unrepairable").map(|a| serde_json::json!({"location": a.location, "sha256": a.sha256})).collect::<Vec<_>>(),
            "skipped_withdrawn": report.count("skipped-withdrawn"),
            "bytes_written": report.bytes_written,
        }),
    )?;
    Ok(report)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScrubReport {
    pub schema: String,
    pub checked: u64,
    pub valid: u64,
    pub bytes_read: u64,
    pub problems: Vec<Finding>,
    /// Collections whose items reference a damaged or missing custody copy.
    pub affected_collections: Vec<String>,
    pub max_age_days: u32,
    pub max_objects: Option<u64>,
    pub max_bytes: Option<u64>,
    /// Objects due for a full read (never read, or older than `max_age_days`) before and after.
    pub due_before: u64,
    pub due_after: u64,
    pub checked_at: String,
}

fn count_due(ws: &Workspace, cutoff: &str) -> Result<u64> {
    let n: i64 = ws.db.query_row("SELECT COUNT(*) FROM vault WHERE last_verified IS NULL OR last_verified < ?1", params![cutoff], |r| r.get(0)).map_err(sql)?;
    Ok(n as u64)
}

/// Re-read custody copies, least recently verified first, within an I/O budget. Without
/// `all`, only copies that are due (never read, or older than `max_age_days`) are read. At
/// least one copy is read per pass, so large objects are never starved by a small budget.
pub fn scrub(ws: &mut Workspace, max_age_days: u32, max_objects: Option<u64>, max_bytes: Option<u64>, all: bool) -> Result<ScrubReport> {
    let _lease = ws.lease("scrub")?;
    let now = ws.now()?;
    let cutoff = now.plus_days(-i64::from(max_age_days)).format();
    let due_before = count_due(ws, &cutoff)?;
    let mut stmt = ws
        .db
        .prepare(
            "SELECT sha256, bytes FROM vault WHERE ?1 OR last_verified IS NULL OR last_verified < ?2 ORDER BY last_verified IS NOT NULL, last_verified, sha256",
        )
        .map_err(sql)?;
    let rows: Vec<(String, i64)> =
        stmt.query_map(params![all, cutoff], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    drop(stmt);
    let (mut checked, mut valid, mut bytes_read) = (0u64, 0u64, 0u64);
    let mut problems = Vec::new();
    let mut damaged = Vec::new();
    for (hex, len) in rows {
        let len = len as u64;
        if max_objects.is_some_and(|m| checked >= m) || (checked > 0 && max_bytes.is_some_and(|m| bytes_read + len > m)) {
            break;
        }
        checked += 1;
        bytes_read += len;
        let digest = Sha256Digest::parse(&hex)?;
        let check = check_file(&ws.vault_object(&hex), &digest, len);
        record_check(ws, &hex, check, &now.format())?;
        match check {
            FileCheck::Valid => valid += 1,
            FileCheck::Missing => {
                problems.push(Finding::error(Code::ObjectMissing, format!("vault/{hex}"), "custody copy is missing"));
                damaged.push(hex);
            }
            problem => {
                problems.push(Finding::error(
                    Code::ObjectDigestMismatch,
                    format!("vault/{hex}"),
                    format!("custody copy is damaged: {}", problem_name(problem)),
                ));
                damaged.push(hex);
            }
        }
    }
    let holdings = vault_holdings(ws)?;
    let mut affected: Vec<String> = damaged.iter().filter_map(|h| holdings.get(h)).flat_map(|h| h.collections.iter().cloned()).collect();
    affected.sort();
    affected.dedup();
    let report = ScrubReport {
        schema: SCRUB_REPORT_SCHEMA.into(),
        checked,
        valid,
        bytes_read,
        problems,
        affected_collections: affected,
        max_age_days,
        max_objects,
        max_bytes,
        due_before,
        due_after: count_due(ws, &cutoff)?,
        checked_at: now.format(),
    };
    ws.event(
        "custody.scrub",
        "-",
        "vault",
        if report.problems.is_empty() { "ok" } else { "problems" },
        serde_json::json!({"checked": report.checked, "valid": report.valid, "bytes_read": report.bytes_read, "problems": report.problems.len(), "due_after": report.due_after}),
    )?;
    Ok(report)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustodyStatus {
    pub scope: String,
    pub objects: u64,
    pub bytes: u64,
    pub never_verified: u64,
    pub oldest_verified: Option<String>,
    pub newest_verified: Option<String>,
    pub max_age_days: u32,
    /// Objects whose last full read is older than `max_age_days` (or that were never read).
    pub due: u64,
    /// Objects whose most recent full read found them missing or damaged (repair them).
    pub damaged: u64,
    /// Damaged copies kept as evidence after repairs.
    pub quarantined: u64,
    pub last_scrub: Option<String>,
    pub last_repair: Option<String>,
}

/// Verification age of the workspace vault, from recorded full reads (no bytes are read).
pub fn custody_status(ws: &Workspace, max_age_days: u32) -> Result<CustodyStatus> {
    let now = ws.now()?;
    let cutoff = now.plus_days(-i64::from(max_age_days)).format();
    let (objects, bytes, never, oldest, newest): (i64, i64, i64, Option<String>, Option<String>) = ws
        .db
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(bytes), 0), COALESCE(SUM(last_verified IS NULL), 0), MIN(last_verified), MAX(last_verified) FROM vault",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .map_err(sql)?;
    let last = |kind: &str| -> Result<Option<String>> {
        ws.db.query_row("SELECT MAX(at) FROM events WHERE kind = ?1 AND at <> 'unknown'", params![kind], |r| r.get(0)).map_err(sql)
    };
    let quarantine = ws.root.join("state").join("quarantine");
    let quarantined = std::fs::read_dir(&quarantine).map(|d| d.filter_map(std::result::Result::ok).count() as u64).unwrap_or(0);
    let damaged: i64 = ws.db.query_row("SELECT COUNT(*) FROM vault WHERE last_result IS NOT NULL AND last_result <> 'valid'", [], |r| r.get(0)).map_err(sql)?;
    Ok(CustodyStatus {
        scope: "workspace vault (custody copies of all collections)".into(),
        objects: objects as u64,
        bytes: bytes as u64,
        never_verified: never as u64,
        oldest_verified: oldest,
        newest_verified: newest,
        max_age_days,
        due: count_due(ws, &cutoff)?,
        damaged: damaged as u64,
        quarantined,
        last_scrub: last("custody.scrub")?,
        last_repair: last("repair.completed")?,
    })
}
