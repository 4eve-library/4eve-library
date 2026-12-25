//! Transport-neutral feed synchronization (spec/v1/SYNC.md).
//!
//! A follower keeps a verified copy (a bundle directory) of one collection's feed. A run
//! authenticates the newest release its sources offer against the follower's own trusted
//! reference and applies that release's withdrawals to the local copy before anything new is
//! taken. It then fetches only the missing closure into a stage outside the bundle and
//! switches by renaming the release directory into place before moving the objects. An
//! interruption leaves the previous release in use, or the new one active but incomplete,
//! never an unauthenticated state. Conflicting authenticated releases freeze the feed with
//! evidence; nothing is chosen by vote.

use crate::bundle::{self, Catalog, RequiredObject, read_limited};
use crate::clock::Timestamp;
use crate::digest::{FileCheck, Sha256Digest, check_file};
use crate::error::{Code, Error, Finding, Result};
use crate::fsutil::{SpaceProbe, list_files, rename_retrying, required_with_headroom, write_atomic};
use crate::model::{Completeness, FormatDoc, ReleaseDoc, ReleaseRef, TrustDoc};
use crate::paths::RelPath;
use crate::strict_json::{self, Limits};
use crate::trust::{Authentication, DelegationEvidence, SignatureStatus, authenticate_release};
use crate::verify::{Outcome, VerifyOptions, verify_bundle_detailed};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

pub const SYNC_REPORT_SCHEMA: &str = "4eve.sync-report/1";
pub const FEED_HEAD_SCHEMA: &str = "4eve.feed-head/1";
const AUTH_FILE_LIMIT: u64 = 64 * 1024;
pub const MAX_PARALLELISM: usize = 16;

/// One release a source holds, as the source describes it. Nothing here is trusted: manifests
/// are authenticated and every file is checked against the digests they list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadRelease {
    pub sequence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<Sha256Digest>,
    /// Bundle-relative paths of the release's signatures and delegation files.
    #[serde(default)]
    pub authentication: Vec<String>,
}

/// What a source offers: `GET /bundle/v1/{collection}/head`, or the listing of a bundle on media.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Head {
    pub schema: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_release: Option<ReleaseRef>,
    pub releases: Vec<HeadRelease>,
}

/// A place that holds a copy of a feed. Implementations map "not there" to `SOURCE_WITHHELD`
/// and "cannot reach it" to `SOURCE_UNREACHABLE`; they never interpret the bytes.
pub trait Source: Sync {
    fn name(&self) -> String;
    fn head(&self) -> Result<Head>;
    /// Read a small file (format, manifest, signature, delegation) completely.
    fn read(&self, path: &str, limit: u64) -> Result<Vec<u8>>;
    /// Append `path`'s bytes to `dest` from `dest`'s current length (resuming an earlier
    /// attempt) up to `expected_len`. Returns the bytes transferred; the caller verifies.
    fn fetch(&self, path: &str, dest: &Path, expected_len: u64) -> Result<u64>;
}

/// A bundle on removable media or another local path (an export, another node's copy).
pub struct DirSource {
    pub root: PathBuf,
}

impl DirSource {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn resolve(&self, path: &str) -> Result<PathBuf> {
        Ok(RelPath::parse(path)?.under(&self.root))
    }
}

impl Source for DirSource {
    fn name(&self) -> String {
        self.root.display().to_string()
    }

    fn head(&self) -> Result<Head> {
        if !self.root.join("format.json").is_file() {
            return Err(Error::new(Code::SourceUnreachable, format!("no bundle at {} (is the medium mounted?)", self.root.display())));
        }
        let (sequences, _) = bundle::list_releases(&self.root);
        let releases = sequences
            .into_iter()
            .map(|sequence| HeadRelease {
                sequence,
                sha256: read_limited(&self.root.join(ReleaseDoc::manifest_path(sequence)), Limits::DOCUMENT.max_bytes as u64)
                    .ok()
                    .map(|b| Sha256Digest::of_bytes(&b)),
                authentication: authentication_paths(&self.root, sequence),
            })
            .collect();
        Ok(Head { schema: FEED_HEAD_SCHEMA.to_owned(), collection_id: None, title: None, active_release: None, releases })
    }

    fn read(&self, path: &str, limit: u64) -> Result<Vec<u8>> {
        let file = self.resolve(path)?;
        read_limited(&file, limit).map_err(|e| source_io(&self.name(), path, &e))
    }

    fn fetch(&self, path: &str, dest: &Path, expected_len: u64) -> Result<u64> {
        let file = self.resolve(path)?;
        copy_resuming(&file, dest, expected_len).map_err(|e| source_io(&self.name(), path, &e))
    }
}

fn source_io(source: &str, path: &str, e: &std::io::Error) -> Error {
    let code = if e.kind() == std::io::ErrorKind::NotFound { Code::SourceWithheld } else { Code::SourceUnreachable };
    Error::new(code, format!("{source}: {path}: {e}")).with_subject(path.to_owned())
}

/// Append the rest of `src` to `dest`, starting at `dest`'s current length, up to `len` bytes.
pub fn copy_resuming(src: &Path, dest: &Path, len: u64) -> std::io::Result<u64> {
    use std::io::{Read, Seek, SeekFrom};
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut out = OpenOptions::new().create(true).append(true).open(dest)?;
    let have = out.metadata()?.len();
    if have >= len {
        return Ok(0);
    }
    let mut input = File::open(src)?;
    input.seek(SeekFrom::Start(have))?;
    let copied = std::io::copy(&mut input.take(len - have), &mut out)?;
    out.sync_all()?;
    Ok(copied)
}

/// Bundle-relative paths of a release's authentication files (signatures and delegation).
pub fn authentication_paths(root: &Path, sequence: u64) -> Vec<String> {
    let mut out: Vec<String> = bundle::read_signatures(root, sequence).into_iter().map(|(p, _)| p).collect();
    if let Some(d) = bundle::read_delegation(root, sequence) {
        out.push(d.path);
        out.extend(d.signatures.into_iter().map(|(p, _)| p));
    }
    out
}

/// True for the only paths a source may name as authentication files of release `sequence`.
pub fn is_authentication_path(sequence: u64, path: &str) -> bool {
    let dir = ReleaseDoc::dir(sequence);
    let single = |prefix: &str| path.strip_prefix(prefix).is_some_and(|rest| !rest.is_empty() && !rest.contains('/') && rest.ends_with(".json"));
    RelPath::parse(path).is_ok()
        && (single(&format!("{dir}/signatures/")) || single(&format!("{dir}/delegation/signatures/")) || path == ReleaseDoc::delegation_path(sequence))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncOutcome {
    /// Nothing newer than the release in use; the copy is complete.
    UpToDate,
    /// A newer release was authenticated, fetched, verified and switched to.
    Updated,
    /// Missing files of the release in use were fetched again.
    Repaired,
    /// A newer release is known (its withdrawals are applied) but its closure is not complete yet.
    Incomplete,
    /// Conflicting authenticated releases: the feed is frozen and evidence kept.
    Frozen,
    /// Newer releases are signed by keys the trusted reference does not list.
    NeedsTrust,
    /// No source answered; the copies there are unknown, not lost.
    Unreachable,
    /// The operator paused this feed; nothing was contacted.
    Paused,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceStatus {
    pub source: String,
    pub reachable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest: Option<u64>,
    /// Supplied the release that is now in use (or the files fetched in this run).
    pub used: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<Code>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConflictVersion {
    pub sha256: Sha256Digest,
    /// Where this version was seen: source names, `local copy`, or the newer release vouching for it.
    pub seen_at: Vec<String>,
    /// Key ids whose valid signatures authenticate it.
    pub signers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConflictSummary {
    /// `RELEASE_CONFLICT`, or `SIGNATURE_CONFLICT` when one key signed both versions.
    pub code: Code,
    pub sequence: u64,
    pub versions: Vec<ConflictVersion>,
}

/// Bundle-relative paths with their exact bytes.
pub type FileSet = Vec<(String, Vec<u8>)>;

/// The summary plus the exact bytes of each version (manifest and authentication files).
pub struct ConflictEvidence {
    pub summary: ConflictSummary,
    pub files: Vec<(Sha256Digest, FileSet)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncReport {
    pub schema: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection_id: Option<String>,
    pub outcome: SyncOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<ReleaseRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<ReleaseRef>,
    /// The newest release that authenticated with the trusted reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest: Option<ReleaseRef>,
    pub sources: Vec<SourceStatus>,
    /// Withdrawals of the newest release, in force before anything new was taken.
    pub withdrawn: Vec<String>,
    /// Local files removed because the newest release no longer includes them.
    pub objects_removed: u64,
    pub objects_required: u64,
    pub objects_reused: u64,
    pub objects_fetched: u64,
    pub bytes_fetched: u64,
    /// Files no source supplied in this run (bundle-relative paths).
    pub unavailable: Vec<String>,
    /// Older releases added as authenticated history.
    pub history_added: Vec<u64>,
    /// Files of the newest release still to fetch, and their bytes (the transfer queue).
    #[serde(default)]
    pub pending_files: u64,
    #[serde(default)]
    pub pending_bytes: u64,
    /// Nothing was changed: the counts describe what a run would do.
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<ConflictSummary>,
    pub findings: Vec<Finding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<Timestamp>,
    pub duration_ms: u64,
}

impl SyncReport {
    pub fn new(now: Option<Timestamp>) -> Self {
        Self {
            schema: SYNC_REPORT_SCHEMA.to_owned(),
            collection_id: None,
            outcome: SyncOutcome::UpToDate,
            previous: None,
            active: None,
            newest: None,
            sources: Vec::new(),
            withdrawn: Vec::new(),
            objects_removed: 0,
            objects_required: 0,
            objects_reused: 0,
            objects_fetched: 0,
            bytes_fetched: 0,
            unavailable: Vec::new(),
            history_added: Vec::new(),
            pending_files: 0,
            pending_bytes: 0,
            dry_run: false,
            conflict: None,
            findings: Vec::new(),
            started: now,
            duration_ms: 0,
        }
    }

    /// The process exit code for this outcome.
    pub fn exit_code(&self) -> u8 {
        use crate::error::exit;
        match self.outcome {
            SyncOutcome::UpToDate | SyncOutcome::Updated | SyncOutcome::Repaired | SyncOutcome::Paused => exit::OK,
            SyncOutcome::Incomplete => exit::INCOMPLETE,
            SyncOutcome::Frozen => exit::CONFLICT,
            SyncOutcome::NeedsTrust => exit::VERIFICATION_FAILED,
            SyncOutcome::Unreachable => exit::INTERRUPTED,
        }
    }
}

pub struct SyncOptions<'a> {
    pub now: Option<Timestamp>,
    /// Concurrent transfers (1–16).
    pub parallelism: usize,
    /// Further attempts per file and source after a transient failure.
    pub retries: u32,
    /// Stop taking new files once this many bytes were transferred in this run.
    pub max_bytes: Option<u64>,
    pub space: &'a dyn SpaceProbe,
    pub cancel: Option<&'a AtomicBool>,
    /// The collection this feed follows; releases of any other collection are refused.
    pub collection_id: Option<&'a str>,
    /// A version a person accepted to resolve a conflict: other versions of that sequence, and
    /// releases that descend from them, are ignored; a local copy of another version is replaced.
    pub accepted: Option<&'a ReleaseRef>,
}

/// What a run will do once planned: the authenticated release and its closure.
pub struct Plan {
    pub release: ReleaseDoc,
    pub digest: Sha256Digest,
    /// `false` when completing the release already in use.
    pub switch: bool,
    /// Withdrawals of this release (identifiers of works, editions or files).
    pub withdrawn: Vec<String>,
    /// Local objects that only withdrawn items use; removed before anything is fetched.
    pub restricted: Vec<String>,
    /// The release's closure, when its segments could be read.
    pub required: Option<BTreeMap<Sha256Digest, RequiredObject>>,
    holders: Vec<usize>,
    heads: Vec<Option<Head>>,
    format: Option<Vec<u8>>,
    floor: u64,
}

struct Fetched {
    manifest: Vec<u8>,
    release: ReleaseDoc,
    digest: Sha256Digest,
    auth: Vec<(String, Vec<u8>)>,
}

struct Candidate {
    fetched: Fetched,
    auth: Authentication,
    holders: BTreeSet<usize>,
}

struct Local {
    active: ReleaseRef,
    release: ReleaseDoc,
    catalog: Catalog,
    outcome: Outcome,
}

fn fetch_release(source: &dyn Source, sequence: u64, head: &HeadRelease) -> Result<Fetched> {
    let path = ReleaseDoc::manifest_path(sequence);
    let manifest = source.read(&path, Limits::DOCUMENT.max_bytes as u64)?;
    let digest = Sha256Digest::of_bytes(&manifest);
    if head.sha256.as_ref().is_some_and(|claimed| claimed != &digest) {
        return Err(Error::new(Code::SourceInvalid, format!("release {sequence} differs from the digest the source lists")).with_subject(path));
    }
    let release = bundle::parse_release(&manifest).and_then(|d| bundle::validate_release(&d, sequence).map(|()| d))?;
    let mut auth = Vec::new();
    for p in &head.authentication {
        if !is_authentication_path(sequence, p) {
            return Err(Error::new(Code::SourceInvalid, format!("{p} is not an authentication file of release {sequence}")).with_subject(p.clone()));
        }
        auth.push((p.clone(), source.read(p, AUTH_FILE_LIMIT)?));
    }
    Ok(Fetched { manifest, release, digest, auth })
}

fn authenticate(anchor: &crate::model::TrustAnchor, f: &Fetched) -> Authentication {
    let seq = f.release.sequence;
    let delegation_path = ReleaseDoc::delegation_path(seq);
    let signatures: Vec<(String, Vec<u8>)> = f.auth.iter().filter(|(p, _)| p.starts_with(&format!("{}/signatures/", ReleaseDoc::dir(seq)))).cloned().collect();
    let delegations: Vec<DelegationEvidence> = f
        .auth
        .iter()
        .find(|(p, _)| *p == delegation_path)
        .map(|(p, d)| DelegationEvidence {
            path: p.clone(),
            document: d.clone(),
            signatures: f.auth.iter().filter(|(p, _)| p.starts_with(&format!("{}/delegation/signatures/", ReleaseDoc::dir(seq)))).cloned().collect(),
        })
        .into_iter()
        .collect();
    authenticate_release(anchor, &ReleaseDoc::manifest_path(seq), &f.manifest, &f.release, &signatures, &delegations)
}

fn signers(auth: &Authentication) -> Vec<String> {
    let mut out: Vec<String> = auth
        .checks
        .iter()
        .filter(|c| matches!(c.status, SignatureStatus::ValidTrusted | SignatureStatus::ValidDelegate))
        .filter_map(|c| c.key_id.clone())
        .collect();
    out.sort();
    out.dedup();
    out
}

fn local_files(root: &Path, sequence: u64) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    if let Ok(m) = read_limited(&root.join(ReleaseDoc::manifest_path(sequence)), Limits::DOCUMENT.max_bytes as u64) {
        out.push((ReleaseDoc::manifest_path(sequence), m));
    }
    out.extend(bundle::read_signatures(root, sequence));
    if let Some(d) = bundle::read_delegation(root, sequence) {
        out.push((d.path, d.document));
        out.extend(d.signatures);
    }
    out
}

fn inspect_local(bundle: &Path, trust: &TrustDoc, now: Option<Timestamp>, report: &mut SyncReport) -> Option<Local> {
    if !bundle.join("format.json").is_file() {
        return None;
    }
    let (r, verified) = verify_bundle_detailed(bundle, trust, &VerifyOptions { now, skip_object_digests: true });
    match verified {
        Some(v) => Some(Local {
            active: ReleaseRef { sequence: v.release.sequence, sha256: v.digest.clone() },
            release: v.release,
            catalog: v.catalog,
            outcome: r.outcome,
        }),
        None => {
            let first = r.findings.iter().find(|f| f.severity == crate::error::Severity::Error);
            report.findings.push(Finding::warning(
                first.map_or(Code::ReleaseMissing, |f| f.code),
                "local copy",
                format!(
                    "the local copy does not authenticate with this reference ({}); an authenticated release will replace it",
                    first.map(|f| f.message.as_str()).unwrap_or("no release")
                ),
            ));
            None
        }
    }
}

/// Local objects used only by items the release withdraws.
fn withdrawn_objects(local: &Local, withdrawn: &BTreeSet<String>) -> Vec<String> {
    let gone = |artifact_id: &str| {
        let Some(a) = local.catalog.artifacts.get(artifact_id) else { return true };
        let work = local.catalog.editions.get(&a.edition_id).map(|e| e.work_id.as_str());
        withdrawn.contains(&a.id) || withdrawn.contains(&a.edition_id) || work.is_some_and(|w| withdrawn.contains(w))
    };
    local
        .catalog
        .required_objects()
        .map(|req| req.into_iter().filter(|(_, o)| o.artifacts.iter().all(|a| gone(a))).map(|(d, _)| d.object_path()).collect())
        .unwrap_or_default()
}

/// Authenticate what the sources offer and decide what this run does. Nothing in `bundle` changes.
pub fn plan(
    bundle: &Path,
    stage: &Path,
    sources: &[&dyn Source],
    trust: &TrustDoc,
    opts: &SyncOptions,
) -> (SyncReport, Option<Plan>, Option<ConflictEvidence>) {
    let clock = std::time::Instant::now();
    let mut report = SyncReport::new(opts.now);
    let local = inspect_local(bundle, trust, opts.now, &mut report);
    report.previous = local.as_ref().map(|l| l.active.clone());
    report.active = report.previous.clone();
    report.collection_id = opts.collection_id.map(str::to_owned).or_else(|| local.as_ref().map(|l| l.release.collection.id.clone()));
    let collection_id = report.collection_id.clone();
    let rejected = |r: &ReleaseRef| opts.accepted.is_some_and(|a| a.sequence == r.sequence && a.sha256 != r.sha256);
    // A local copy of a version a person rejected is replaced by the accepted one.
    let local_rejected = local.as_ref().is_some_and(|l| rejected(&l.active));
    let floor = local.as_ref().map_or(0, |l| if local_rejected { l.active.sequence - 1 } else { l.active.sequence });

    let mut heads: Vec<Option<Head>> = Vec::new();
    for s in sources {
        match s.head() {
            Ok(h) => {
                report.sources.push(SourceStatus {
                    source: s.name(),
                    reachable: true,
                    newest: h.releases.iter().map(|r| r.sequence).max(),
                    used: false,
                    code: None,
                    detail: None,
                });
                heads.push(Some(h));
            }
            Err(e) => {
                report.sources.push(SourceStatus {
                    source: s.name(),
                    reachable: false,
                    newest: None,
                    used: false,
                    code: Some(e.code),
                    detail: Some(e.message),
                });
                heads.push(None);
            }
        }
    }
    if heads.iter().all(Option::is_none) {
        report.outcome = SyncOutcome::Unreachable;
        report.findings.push(Finding::warning(
            Code::SourceUnreachable,
            "sources",
            "no source answered; the copies there are unknown, not lost, and the release in use stays in use",
        ));
        report.duration_ms = clock.elapsed().as_millis() as u64;
        return (report, None, None);
    }

    // Which releases to authenticate: each source's newest; every version of a sequence that
    // sources describe differently; the sequence in use when a source describes it differently.
    let mut claims: BTreeMap<u64, BTreeMap<Option<Sha256Digest>, Vec<usize>>> = BTreeMap::new();
    for (i, h) in heads.iter().enumerate() {
        for r in h.iter().flat_map(|h| h.releases.iter()) {
            claims.entry(r.sequence).or_default().entry(r.sha256.clone()).or_default().push(i);
        }
    }
    let mut wanted: BTreeSet<(u64, usize)> = BTreeSet::new();
    for (i, h) in heads.iter().enumerate() {
        if let Some(max) = h.as_ref().and_then(|h| h.releases.iter().map(|r| r.sequence).max()) {
            wanted.insert((max, i));
        }
    }
    for (seq, versions) in &claims {
        let known: Vec<&Option<Sha256Digest>> = versions.keys().filter(|k| k.is_some()).collect();
        let differs_from_local = local.as_ref().is_some_and(|l| l.active.sequence == *seq && known.iter().any(|k| k.as_ref() != Some(&l.active.sha256)));
        if known.len() > 1 || differs_from_local {
            for (sha, holders) in versions {
                if sha.is_some() && local.as_ref().is_none_or(|l| l.active.sequence != *seq || sha.as_ref() != Some(&l.active.sha256)) {
                    wanted.insert((*seq, holders[0]));
                }
            }
        }
    }

    let mut candidates: BTreeMap<(u64, Sha256Digest), Candidate> = BTreeMap::new();
    let mut untrusted: Option<(u64, Vec<Finding>)> = None;
    let mut wanted: Vec<(u64, usize)> = wanted.into_iter().collect();
    wanted.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (seq, i) in wanted {
        let Some(head) = heads[i].as_ref().and_then(|h| h.releases.iter().find(|r| r.sequence == seq)) else { continue };
        if let Some(sha) = &head.sha256 {
            if let Some(c) = candidates.get_mut(&(seq, sha.clone())) {
                c.holders.insert(i);
                continue;
            }
        }
        let name = sources[i].name();
        let fetched = match fetch_release(sources[i], seq, head) {
            Ok(f) => f,
            Err(e) => {
                report.findings.push(Finding::warning(
                    if e.code == Code::SourceUnreachable { e.code } else { Code::SourceInvalid },
                    &name,
                    format!("release {seq}: {}", e.message),
                ));
                continue;
            }
        };
        if let Some(c) = candidates.get_mut(&(seq, fetched.digest.clone())) {
            c.holders.insert(i);
            continue;
        }
        if collection_id.as_deref().is_some_and(|c| c != fetched.release.collection.id) {
            report.findings.push(Finding::warning(
                Code::SourceInvalid,
                &name,
                format!("release {seq} belongs to collection {}, not this feed's", fetched.release.collection.id),
            ));
            continue;
        }
        let Some(anchor) = trust.anchor_for(&fetched.release.collection.id) else {
            report.findings.push(Finding::warning(
                Code::TrustNoAnchor,
                &name,
                format!("the trusted reference has no anchor for {}", fetched.release.collection.id),
            ));
            continue;
        };
        let anchor = if seq < floor { anchor.for_history() } else { anchor.clone() };
        let auth = authenticate(&anchor, &fetched);
        if auth.authenticated {
            candidates.insert((seq, fetched.digest.clone()), Candidate { fetched, auth, holders: BTreeSet::from([i]) });
        } else if seq > floor
            && !auth.checks.is_empty()
            && auth.checks.iter().all(|c| matches!(c.status, SignatureStatus::UntrustedKey | SignatureStatus::NotCustodian))
        {
            if untrusted.as_ref().is_none_or(|(s, _)| seq > *s) {
                untrusted = Some((seq, auth.findings.clone()));
            }
        } else {
            let why =
                auth.findings.iter().find(|f| f.severity == crate::error::Severity::Error).map(|f| format!("{}: {}", f.code, f.message)).unwrap_or_default();
            report.findings.push(Finding::warning(Code::SourceInvalid, &name, format!("release {seq} does not authenticate ({why}); it was not used")));
        }
    }
    candidates.retain(|(seq, sha), c| {
        !rejected(&ReleaseRef { sequence: *seq, sha256: sha.clone() }) && !c.fetched.release.predecessor.as_ref().is_some_and(rejected)
    });
    // Every source that lists an authenticated version by its digest also holds it.
    for ((seq, sha), c) in &mut candidates {
        if let Some(holders) = claims.get(seq).and_then(|v| v.get(&Some(sha.clone()))) {
            c.holders.extend(holders.iter().copied());
        }
    }

    if let Some(evidence) = find_conflict(bundle, local.as_ref().filter(|_| !local_rejected), &candidates, sources) {
        report.outcome = SyncOutcome::Frozen;
        report.findings.push(Finding::error(
            evidence.summary.code,
            ReleaseDoc::manifest_path(evidence.summary.sequence),
            format!(
                "{} authenticated versions of release {} exist; the feed is frozen and both are kept as evidence",
                evidence.summary.versions.len(),
                evidence.summary.sequence
            ),
        ));
        report.conflict = Some(evidence.summary.clone());
        report.duration_ms = clock.elapsed().as_millis() as u64;
        return (report, None, Some(evidence));
    }

    let newest = candidates.iter().filter(|((seq, _), _)| *seq >= floor).max_by_key(|((seq, _), _)| *seq).map(|(k, _)| k.clone());
    for (i, h) in heads.iter().enumerate() {
        if let Some(max) = h.as_ref().and_then(|h| h.releases.iter().map(|r| r.sequence).max()) {
            if max < floor {
                report.findings.push(Finding::info(Code::SourceStale, sources[i].name(), format!("offers release {max}; release {floor} is in use")));
            }
        }
    }
    let Some(key) = newest else {
        if let Some((seq, findings)) = untrusted {
            report.outcome = SyncOutcome::NeedsTrust;
            let keys: Vec<String> = findings.iter().map(|f| f.message.clone()).collect();
            report.findings.push(Finding::error(
                Code::FeedTrustRequired,
                ReleaseDoc::manifest_path(seq),
                format!(
                    "release {seq} is signed by keys the trusted reference does not list; obtain the collection's new reference independently ({})",
                    keys.join("; ")
                ),
            ));
        } else if local.is_none() {
            report.outcome = SyncOutcome::Incomplete;
            report.findings.push(Finding::error(Code::SourceInvalid, "sources", "no source offered a release that authenticates with the trusted reference"));
        }
        report.duration_ms = clock.elapsed().as_millis() as u64;
        return (report, None, None);
    };
    let candidate = candidates.remove(&key).expect("newest candidate");
    report.newest = Some(ReleaseRef { sequence: key.0, sha256: key.1.clone() });
    report.collection_id = Some(candidate.fetched.release.collection.id.clone());
    let same_as_local = !local_rejected && local.as_ref().is_some_and(|l| l.active.sequence == key.0);
    if same_as_local && local.as_ref().is_some_and(|l| l.outcome == Outcome::Valid) {
        report.duration_ms = clock.elapsed().as_millis() as u64;
        return (report, None, None);
    }

    let release = candidate.fetched.release.clone();
    let withdrawn: BTreeSet<String> = release.withdrawn.iter().map(|w| w.target.clone()).collect();
    let restricted = local.as_ref().map(|l| withdrawn_objects(l, &withdrawn)).unwrap_or_default();
    report.withdrawn = withdrawn.iter().cloned().collect();
    let holders: Vec<usize> = candidate.holders.iter().copied().collect();
    let switch = !same_as_local;
    let mut plan = Plan {
        release,
        digest: key.1.clone(),
        switch,
        withdrawn: withdrawn.into_iter().collect(),
        restricted,
        required: None,
        holders: holders.clone(),
        heads,
        format: None,
        floor,
    };
    if switch {
        let dir = stage.join("releases").join(key.0.to_string());
        let mut files = vec![(ReleaseDoc::manifest_path(key.0), candidate.fetched.manifest.clone())];
        files.extend(candidate.fetched.auth.iter().cloned());
        for (path, bytes) in &files {
            let local_path = RelPath::parse(path).map(|p| p.under(stage));
            if let Err(e) = local_path.and_then(|p| write_atomic(&p, bytes)) {
                report.findings.push(Finding::from_error(&e));
                report.outcome = SyncOutcome::Incomplete;
                return (report, None, None);
            }
        }
        let _ = dir;
        if local.is_none() {
            plan.format = holders.iter().find_map(|i| {
                let bytes = sources[*i].read("format.json", Limits::DOCUMENT.max_bytes as u64).ok()?;
                let doc: FormatDoc = strict_json::parse_typed(&bytes, &Limits::DOCUMENT).ok()?;
                bundle::check_format(&doc).ok().map(|()| bytes)
            });
        }
    }
    // The catalog: segments from the copy in use when they are already there, else from a holder.
    let mut catalog = Catalog::default();
    let mut complete = true;
    for segment in &plan.release.segments {
        let rel = match RelPath::parse(&segment.path) {
            Ok(p) => p,
            Err(e) => {
                report.findings.push(Finding::from_error(&e));
                complete = false;
                break;
            }
        };
        let in_bundle = rel.under(bundle);
        let staged = rel.under(stage);
        let path = if check_file(&in_bundle, &segment.sha256, segment.bytes) == FileCheck::Valid {
            Some(in_bundle)
        } else if check_file(&staged, &segment.sha256, segment.bytes) == FileCheck::Valid
            || fetch_verified(sources, &holders, &segment.path, &segment.sha256, segment.bytes, &staged, opts.retries, 0, &mut report.findings).is_ok()
        {
            Some(staged)
        } else {
            None
        };
        match path.and_then(|p| read_limited(&p, segment.bytes).ok()) {
            Some(bytes) => {
                if let Err(e) = catalog.add_segment(&bytes) {
                    report.findings.push(Finding::from_error(&e.with_subject(segment.path.clone())));
                    complete = false;
                }
            }
            None => {
                report.unavailable.push(segment.path.clone());
                complete = false;
            }
        }
    }
    if complete {
        match catalog.required_objects() {
            Ok(req) => {
                report.objects_required = req.len() as u64;
                plan.required = Some(req);
            }
            Err(e) => report.findings.push(Finding::from_error(&e)),
        }
    }
    report.duration_ms = clock.elapsed().as_millis() as u64;
    (report, Some(plan), None)
}

fn find_conflict(
    bundle: &Path,
    local: Option<&Local>,
    candidates: &BTreeMap<(u64, Sha256Digest), Candidate>,
    sources: &[&dyn Source],
) -> Option<ConflictEvidence> {
    // Versions per sequence: (digest -> (seen_at, signers, files)).
    type Versions = BTreeMap<Sha256Digest, (Vec<String>, Vec<String>, Vec<(String, Vec<u8>)>)>;
    let mut by_seq: BTreeMap<u64, Versions> = BTreeMap::new();
    for ((seq, sha), c) in candidates {
        let mut files = vec![(ReleaseDoc::manifest_path(*seq), c.fetched.manifest.clone())];
        files.extend(c.fetched.auth.iter().cloned());
        let seen = c.holders.iter().map(|i| sources[*i].name()).collect();
        by_seq.entry(*seq).or_default().insert(sha.clone(), (seen, signers(&c.auth), files));
    }
    if let Some(l) = local {
        let entry = by_seq.entry(l.active.sequence).or_default();
        entry.entry(l.active.sha256.clone()).or_insert_with(|| (vec!["local copy".to_owned()], Vec::new(), local_files(bundle, l.active.sequence)));
    }
    for ((seq, _), c) in candidates {
        if let Some(p) = &c.fetched.release.predecessor {
            let entry = by_seq.entry(p.sequence).or_default();
            if !entry.contains_key(&p.sha256) && !entry.is_empty() {
                let mut files = vec![(ReleaseDoc::manifest_path(*seq), c.fetched.manifest.clone())];
                files.extend(c.fetched.auth.iter().cloned());
                entry.insert(p.sha256.clone(), (vec![format!("predecessor named by release {seq}")], signers(&c.auth), files));
            }
        }
    }
    let (sequence, versions) = by_seq.into_iter().find(|(_, v)| v.len() > 1)?;
    let sets: Vec<BTreeSet<&String>> = versions.values().map(|(_, s, _)| s.iter().collect()).collect();
    let shared_key = sets.iter().enumerate().any(|(i, a)| sets.iter().skip(i + 1).any(|b| !a.is_disjoint(b)));
    let summary = ConflictSummary {
        code: if shared_key { Code::SignatureConflict } else { Code::ReleaseConflict },
        sequence,
        versions: versions
            .iter()
            .map(|(sha, (seen, signers, _))| ConflictVersion { sha256: sha.clone(), seen_at: seen.clone(), signers: signers.clone() })
            .collect(),
    };
    let files = versions.into_iter().map(|(sha, (_, _, files))| (sha, files)).collect();
    Some(ConflictEvidence { summary, files })
}

/// Fetch one file from the holders in turn into `dest`, verifying it before it gets its name.
#[allow(clippy::too_many_arguments)]
fn fetch_verified(
    sources: &[&dyn Source],
    holders: &[usize],
    path: &str,
    sha256: &Sha256Digest,
    bytes: u64,
    dest: &Path,
    retries: u32,
    rotate: usize,
    findings: &mut Vec<Finding>,
) -> std::result::Result<u64, ()> {
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let part = dest.with_file_name(format!("{name}.part"));
    let order: Vec<usize> = (0..holders.len()).map(|k| holders[(k + rotate) % holders.len()]).collect();
    for i in order {
        let source = sources[i];
        for attempt in 0..=retries {
            match source.fetch(path, &part, bytes) {
                Ok(n) => {
                    if check_file(&part, sha256, bytes) == FileCheck::Valid && rename_retrying(&part, dest).is_ok() {
                        return Ok(n);
                    }
                    let _ = fs::remove_file(&part);
                    findings.push(Finding::warning(Code::SourceInvalid, source.name(), format!("{path} did not match its checksum; it was discarded")));
                    break;
                }
                Err(e) if e.code == Code::SourceWithheld || e.code == Code::PathInvalid || e.code == Code::PathTraversal => {
                    findings.push(Finding::info(Code::SourceWithheld, source.name(), format!("{path}: {}", e.message)));
                    break;
                }
                Err(e) => {
                    if attempt == retries {
                        findings.push(Finding::warning(e.code, source.name(), format!("{path}: {}", e.message)));
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(100 << attempt.min(5)));
                    }
                }
            }
        }
    }
    Err(())
}

/// Files of the planned release that neither the bundle nor the stage holds yet: count and bytes.
pub fn pending(bundle: &Path, stage: &Path, plan: &Plan) -> Result<(u64, u64)> {
    let Some(required) = &plan.required else { return Ok((0, 0)) };
    let seq = plan.release.sequence;
    let files = plan.release.files.iter().map(|f| (ReleaseDoc::file_copy_path(seq, &f.path), f.sha256.clone(), f.bytes));
    let objects = required.iter().map(|(d, o)| (d.object_path(), d.clone(), o.bytes));
    let (mut count, mut bytes) = (0u64, 0u64);
    for (path, sha256, len) in files.chain(objects) {
        let rel = RelPath::parse(&path)?;
        let is_object = path.starts_with("objects/");
        let present =
            |p: &Path| if is_object { fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == len) } else { check_file(p, &sha256, len) == FileCheck::Valid };
        if !present(&rel.under(bundle)) && !present(&rel.under(stage)) {
            count += 1;
            bytes += len;
        }
    }
    Ok((count, bytes))
}

/// Remove local objects that only withdrawn items use. Run it as soon as the plan exists, so
/// restrictions are in force before anything new is fetched or served.
pub fn apply_restrictions(bundle: &Path, plan: &Plan, report: &mut SyncReport) -> Result<u64> {
    let mut removed = 0;
    for path in &plan.restricted {
        let file = RelPath::parse(path)?.under(bundle);
        match fs::remove_file(&file) {
            Ok(()) => removed += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::io(file.display(), &e)),
        }
    }
    report.objects_removed += removed;
    Ok(removed)
}

struct Job {
    path: String,
    sha256: Sha256Digest,
    bytes: u64,
}

/// Fetch the release's missing files and recent history into `stage`. Returns whether the
/// closure is now complete (in the bundle or the stage).
pub fn fetch(bundle: &Path, stage: &Path, sources: &[&dyn Source], plan: &Plan, opts: &SyncOptions, report: &mut SyncReport) -> Result<bool> {
    let clock = std::time::Instant::now();
    let Some(required) = &plan.required else {
        report.outcome = SyncOutcome::Incomplete;
        return Ok(false);
    };
    let seq = plan.release.sequence;
    let mut jobs = Vec::new();
    let mut reused = 0u64;
    let files = plan.release.files.iter().map(|f| (ReleaseDoc::file_copy_path(seq, &f.path), f.sha256.clone(), f.bytes));
    let objects = required.iter().map(|(d, o)| (d.object_path(), d.clone(), o.bytes));
    for (path, sha256, bytes) in files.chain(objects) {
        let rel = RelPath::parse(&path)?;
        let is_object = path.starts_with("objects/");
        let present = |p: &Path| {
            if is_object { fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == bytes) } else { check_file(p, &sha256, bytes) == FileCheck::Valid }
        };
        if present(&rel.under(bundle)) || present(&rel.under(stage)) {
            if is_object {
                reused += 1;
            }
            continue;
        }
        jobs.push(Job { path, sha256, bytes });
    }
    report.objects_reused = reused;
    report.pending_files = jobs.len() as u64;
    report.pending_bytes = jobs.iter().map(|j| j.bytes).sum();
    let partial: u64 =
        jobs.iter().map(|j| fs::metadata(part_of(&RelPath::parse(&j.path).map(|p| p.under(stage)).unwrap_or_default())).map_or(0, |m| m.len())).sum();
    let needed: u64 = jobs.iter().map(|j| j.bytes).sum::<u64>().saturating_sub(partial);
    let available = opts.space.available(stage).map_err(|e| Error::io(stage.display(), &e))?;
    if needed > 0 && available < required_with_headroom(needed) {
        return Err(Error::new(
            Code::InsufficientSpace,
            format!("{needed} bytes to fetch need {} free with headroom; {available} available", required_with_headroom(needed)),
        ));
    }

    let next = AtomicUsize::new(0);
    let transferred = AtomicU64::new(0);
    let fetched = AtomicU64::new(0);
    let quota = AtomicBool::new(false);
    let cancelled = AtomicBool::new(false);
    let unavailable = Mutex::new(Vec::new());
    let findings = Mutex::new(Vec::new());
    let used = Mutex::new(BTreeSet::new());
    let workers = opts.parallelism.clamp(1, MAX_PARALLELISM).min(jobs.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if opts.cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                        cancelled.store(true, Ordering::SeqCst);
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(job) = jobs.get(i) else { break };
                    if opts.max_bytes.is_some_and(|max| transferred.load(Ordering::SeqCst) >= max) {
                        quota.store(true, Ordering::SeqCst);
                        unavailable.lock().expect("lock").push(job.path.clone());
                        continue;
                    }
                    let dest = match RelPath::parse(&job.path) {
                        Ok(p) => p.under(stage),
                        Err(_) => continue,
                    };
                    let mut local_findings = Vec::new();
                    match fetch_verified(sources, &plan.holders, &job.path, &job.sha256, job.bytes, &dest, opts.retries, i, &mut local_findings) {
                        Ok(n) => {
                            transferred.fetch_add(n, Ordering::SeqCst);
                            if job.path.starts_with("objects/") {
                                fetched.fetch_add(1, Ordering::SeqCst);
                            }
                            used.lock().expect("lock").extend(plan.holders.iter().copied());
                        }
                        Err(()) => unavailable.lock().expect("lock").push(job.path.clone()),
                    }
                    findings.lock().expect("lock").extend(local_findings);
                }
            });
        }
    });
    report.objects_fetched = fetched.load(Ordering::SeqCst);
    report.bytes_fetched += transferred.load(Ordering::SeqCst);
    report.findings.extend(findings.into_inner().expect("lock"));
    let mut missing = unavailable.into_inner().expect("lock");
    missing.sort();
    if quota.load(Ordering::SeqCst) {
        report.findings.push(Finding::warning(
            Code::QuotaExceeded,
            "transfer",
            format!("stopped at the limit of {} bytes for this run; run again to continue", opts.max_bytes.unwrap_or(0)),
        ));
    }
    if cancelled.load(Ordering::SeqCst) {
        report.findings.push(Finding::warning(Code::Interrupted, "transfer", "cancelled; the files fetched so far are kept for the next run"));
    }
    for i in used.into_inner().expect("lock") {
        if let Some(s) = report.sources.get_mut(i) {
            s.used = true;
        }
    }
    if plan.switch {
        fetch_history(bundle, stage, sources, plan, report);
    }
    report.pending_files = missing.len() as u64;
    report.pending_bytes = jobs.iter().filter(|j| missing.contains(&j.path)).map(|j| j.bytes).sum();
    report.unavailable.extend(missing);
    report.duration_ms += clock.elapsed().as_millis() as u64;
    let complete = report.unavailable.is_empty() && !cancelled.load(Ordering::SeqCst);
    if !complete {
        report.outcome = SyncOutcome::Incomplete;
        if !report.unavailable.is_empty() {
            report.findings.push(Finding::warning(
                Code::SourceWithheld,
                "closure",
                format!("{} file(s) of release {seq} were not available from any source; the release in use stays in use", report.unavailable.len()),
            ));
        }
    }
    Ok(complete)
}

fn part_of(dest: &Path) -> PathBuf {
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    dest.with_file_name(format!("{name}.part"))
}

/// Older releases between the one in use and the new one, as authenticated history: each must
/// have exactly the digest its successor names. Best effort: a gap is reported, not fatal.
fn fetch_history(bundle: &Path, stage: &Path, sources: &[&dyn Source], plan: &Plan, report: &mut SyncReport) {
    let mut expected = plan.release.predecessor.clone();
    while let Some(p) = expected.take() {
        if p.sequence <= plan.floor || bundle.join(ReleaseDoc::dir(p.sequence)).exists() {
            break;
        }
        let holder = plan.heads.iter().enumerate().find_map(|(i, h)| {
            let r = h.as_ref()?.releases.iter().find(|r| r.sequence == p.sequence && r.sha256.as_ref().is_none_or(|s| s == &p.sha256))?;
            Some((i, r.clone()))
        });
        let Some((i, head)) = holder else {
            report.findings.push(Finding::info(
                Code::ReleaseHistoryGap,
                ReleaseDoc::manifest_path(p.sequence),
                "no source holds this earlier release; history keeps a gap",
            ));
            break;
        };
        match fetch_release(sources[i], p.sequence, &head) {
            Ok(f) if f.digest == p.sha256 => {
                let mut files = vec![(ReleaseDoc::manifest_path(p.sequence), f.manifest.clone())];
                files.extend(f.auth.iter().cloned());
                if files.iter().all(|(path, bytes)| RelPath::parse(path).and_then(|r| write_atomic(&r.under(stage), bytes)).is_ok()) {
                    report.history_added.push(p.sequence);
                    expected = f.release.predecessor.clone();
                }
            }
            _ => {
                report.findings.push(Finding::info(
                    Code::ReleaseHistoryGap,
                    ReleaseDoc::manifest_path(p.sequence),
                    "the earlier release offered does not match the digest its successor names",
                ));
                break;
            }
        }
    }
    report.history_added.sort_unstable();
}

fn move_into(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
    }
    if to.exists() {
        fs::remove_file(to).map_err(|e| Error::io(to.display(), &e))?;
    }
    if rename_retrying(from, to).is_ok() {
        return Ok(());
    }
    // Another volume: copy, then remove the staged file.
    fs::copy(from, to).map_err(|e| Error::io(to.display(), &e))?;
    fs::remove_file(from).map_err(|e| Error::io(from.display(), &e))
}

/// Switch to the planned release: earlier history first, then the release directory (the
/// switch), then its objects; remove what it no longer includes; refresh convenience copies;
/// verify. The stage must hold the complete closure.
pub fn commit(bundle: &Path, stage: &Path, trust: &TrustDoc, plan: &Plan, opts: &SyncOptions, report: &mut SyncReport) -> Result<()> {
    let clock = std::time::Instant::now();
    let required = plan.required.as_ref().ok_or_else(|| Error::new(Code::Internal, "commit needs the release closure"))?;
    let seq = plan.release.sequence;
    fs::create_dir_all(bundle.join("releases")).map_err(|e| Error::io(bundle.display(), &e))?;
    if !bundle.join("format.json").is_file() {
        let bytes = match &plan.format {
            Some(b) => b.clone(),
            None => strict_json::to_document_bytes(&FormatDoc::new(Completeness::Complete, "4eve-sync"))?,
        };
        write_atomic(&bundle.join("format.json"), &bytes)?;
    }
    for history in &report.history_added {
        let from = stage.join("releases").join(history.to_string());
        let to = bundle.join("releases").join(history.to_string());
        if from.is_dir() && !to.exists() {
            rename_retrying(&from, &to).map_err(|e| Error::io(to.display(), &e))?;
        }
    }
    let staged_release = stage.join("releases").join(seq.to_string());
    let target = bundle.join("releases").join(seq.to_string());
    if plan.switch {
        if target.exists() {
            let aside = stage.join(format!("replaced-{seq}"));
            let _ = fs::remove_dir_all(&aside);
            rename_retrying(&target, &aside).map_err(|e| Error::io(target.display(), &e))?;
        }
        rename_retrying(&staged_release, &target).map_err(|e| Error::io(target.display(), &e))?;
    } else if staged_release.is_dir() {
        let (files, _) = list_files(&staged_release).map_err(|e| Error::io(staged_release.display(), &e))?;
        for f in files.iter().filter(|f| !f.ends_with(".part")) {
            let rel = RelPath::parse(f)?;
            move_into(&rel.under(&staged_release), &rel.under(&target))?;
        }
    }
    let staged_objects = stage.join("objects");
    if staged_objects.is_dir() {
        let (files, _) = list_files(&staged_objects).map_err(|e| Error::io(staged_objects.display(), &e))?;
        for f in files.iter().filter(|f| !f.ends_with(".part")) {
            let rel = RelPath::parse(f)?;
            move_into(&rel.under(&staged_objects), &rel.under(&bundle.join("objects")))?;
        }
    }
    let keep: BTreeSet<String> = required.keys().map(Sha256Digest::object_path).collect();
    if bundle.join("objects").is_dir() {
        let (files, _) = list_files(&bundle.join("objects")).map_err(|e| Error::io(bundle.display(), &e))?;
        for f in files {
            let rel = format!("objects/{f}");
            if !keep.contains(&rel) {
                let path = RelPath::parse(&rel)?.under(bundle);
                fs::remove_file(&path).map_err(|e| Error::io(path.display(), &e))?;
                report.objects_removed += 1;
            }
        }
    }
    crate::writer::refresh_convenience_from_disk(bundle, &plan.release, &plan.digest)?;
    let (r, verified) = verify_bundle_detailed(bundle, trust, &VerifyOptions { now: opts.now, skip_object_digests: true });
    let Some(v) = verified else {
        let first = r.findings.iter().find(|f| f.severity == crate::error::Severity::Error);
        return Err(Error::new(
            first.map_or(Code::Internal, |f| f.code),
            format!("the switched copy does not authenticate: {}", first.map(|f| f.message.as_str()).unwrap_or("")),
        ));
    };
    report.active = Some(ReleaseRef { sequence: v.release.sequence, sha256: v.digest });
    report.outcome = match (r.outcome, plan.switch) {
        (Outcome::Valid, true) => SyncOutcome::Updated,
        (Outcome::Valid, false) => SyncOutcome::Repaired,
        _ => SyncOutcome::Incomplete,
    };
    if r.outcome != Outcome::Valid {
        report.findings.extend(r.findings.into_iter().filter(|f| f.severity == crate::error::Severity::Error));
    }
    for i in &plan.holders {
        if let Some(s) = report.sources.get_mut(*i) {
            s.used = true;
        }
    }
    let _ = fs::remove_dir_all(stage);
    report.duration_ms += clock.elapsed().as_millis() as u64;
    Ok(())
}

/// Plan, apply restrictions, fetch and commit in one call (for callers without feed state).
pub fn run(bundle: &Path, stage: &Path, sources: &[&dyn Source], trust: &TrustDoc, opts: &SyncOptions) -> (SyncReport, Option<ConflictEvidence>) {
    let (mut report, plan, conflict) = plan(bundle, stage, sources, trust, opts);
    let Some(plan) = plan else { return (report, conflict) };
    let result = apply_restrictions(bundle, &plan, &mut report)
        .and_then(|_| fetch(bundle, stage, sources, &plan, opts, &mut report))
        .and_then(|complete| if complete { commit(bundle, stage, trust, &plan, opts, &mut report) } else { Ok(()) });
    if let Err(e) = result {
        report.outcome = SyncOutcome::Incomplete;
        report.findings.push(Finding::from_error(&e));
    }
    (report, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_signature_and_delegation_files_are_authentication_paths() {
        assert!(is_authentication_path(3, "releases/3/signatures/ed25519-ab.json"));
        assert!(is_authentication_path(3, "releases/3/delegation/delegation.json"));
        assert!(is_authentication_path(3, "releases/3/delegation/signatures/ed25519-cd.json"));
        for bad in [
            "releases/4/signatures/ed25519-ab.json",
            "releases/3/signatures/../release.json",
            "releases/3/signatures/x/y.json",
            "releases/3/segments/a.ndjson",
            "objects/sha256/aa/aa",
            "../releases/3/signatures/a.json",
            "releases/3/signatures/a.txt",
        ] {
            assert!(!is_authentication_path(3, bad), "{bad}");
        }
    }

    #[test]
    fn resumed_copies_append_only_the_missing_tail() {
        let dir = tempfile::tempdir().expect("tmp");
        let src = dir.path().join("src");
        fs::write(&src, b"0123456789").expect("write");
        let dest = dir.path().join("out").join("dest.part");
        fs::create_dir_all(dest.parent().expect("parent")).expect("mkdir");
        fs::write(&dest, b"0123").expect("partial");
        assert_eq!(copy_resuming(&src, &dest, 10).expect("copy"), 6);
        assert_eq!(fs::read(&dest).expect("read"), b"0123456789");
        assert_eq!(copy_resuming(&src, &dest, 10).expect("again"), 0);
    }
}
