//! Followed collections (M4 federation, spec/v1/SYNC.md). A feed keeps another collection's
//! releases as a verified mirror under `mirrors/<name>/`, authenticated only with a trusted
//! reference the operator supplied. A run records the newest release's withdrawals before
//! anything new is fetched (the node applies them at once), removes bytes they cover, fetches
//! the missing closure into `state/feeds/<id>/stage/` and switches. Conflicting authenticated
//! releases freeze that feed alone, with evidence, until a person resolves them.

use crate::access::{Capability, authorize};
use crate::workspace::{Workspace, sql};
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Code, Error, Finding, Result};
use four_eve_core::fsutil::{FsSpaceProbe, write_atomic, write_new};
use four_eve_core::ids::random_id;
use four_eve_core::model::{ReleaseRef, TrustDoc};
use four_eve_core::paths::{RelPath, sanitize_component};
use four_eve_core::sync::{self, ConflictEvidence, ConflictSummary, Head, Source, SyncOptions, SyncOutcome, SyncReport};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

pub const FOLLOWING: &str = "following";
pub const FROZEN: &str = "frozen";
pub const NEEDS_TRUST: &str = "needs_trust";
pub const PAUSED: &str = "paused";

/// Where a feed's releases can be found: an `https://` (or loopback `http://`) bundle view of
/// another node, or a bundle directory (removable media, another local copy).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeedSource {
    pub source: String,
    pub allow_http: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reachable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest_sequence: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_code: Option<String>,
}

/// Withdrawals of an authenticated release that is not active yet; in force at once.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pending {
    pub sequence: u64,
    pub sha256: Sha256Digest,
    pub withdrawn: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeedView {
    pub feed_id: String,
    /// The local name: `mirrors/<name>/` and the node's catalog slug.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `following`, `frozen` (conflicting releases), `needs_trust` (new keys) or `paused`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_reason: Option<String>,
    pub state_since: String,
    /// SHA-256 of the trusted reference in use.
    pub trust_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<ReleaseRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest: Option<ReleaseRef>,
    /// Releases between the newest authenticated one and the one in use.
    pub lag: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Pending>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<ConflictSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted: Option<ReleaseRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attempt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_success: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<String>,
    pub bytes_total: u64,
    /// Largest release closure this node agreed to hold for the feed (bytes), if limited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_bytes: Option<u64>,
    pub sources: Vec<FeedSource>,
    pub bundle: String,
    /// Folders of kept conflict evidence, newest last.
    pub evidence: Vec<String>,
    pub created: String,
    pub created_by: String,
}

pub struct NewFeed<'a> {
    pub name: Option<&'a str>,
    pub trust: &'a Path,
    pub collection: Option<&'a str>,
    pub sources: &'a [String],
    pub allow_http: bool,
    pub quota_bytes: Option<u64>,
    pub actor: &'a str,
}

pub struct SyncSettings<'a> {
    pub parallelism: usize,
    pub retries: u32,
    pub max_bytes: Option<u64>,
    pub cancel: Option<&'a AtomicBool>,
    /// Authenticate and report what a run would fetch and remove, changing nothing.
    pub dry_run: bool,
    /// Use only sources whose address starts with this prefix (one peer's bundle view).
    pub only_sources: Option<String>,
}

impl Default for SyncSettings<'_> {
    fn default() -> Self {
        Self { parallelism: 4, retries: 2, max_bytes: None, cancel: None, dry_run: false, only_sources: None }
    }
}

/// One feed's run: the engine's report, the feed's state afterwards and any evidence kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeedSync {
    pub name: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    pub report: SyncReport,
}

pub type SourceFactory<'f> = &'f dyn Fn(&FeedSource) -> Result<Box<dyn Source>>;

pub fn feed_dir(ws: &Workspace, feed_id: &str) -> PathBuf {
    ws.root.join("state").join("feeds").join(feed_id)
}

pub fn mirror_dir(ws: &Workspace, name: &str) -> PathBuf {
    ws.root.join("mirrors").join(name)
}

/// Accept `https://…`, `http://` on this machine (or with `allow_http`), or a directory path.
pub fn check_source(source: &str, allow_http: bool) -> Result<String> {
    let lower = source.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return Ok(source.trim_end_matches('/').to_owned());
    }
    if let Some(rest) = lower.strip_prefix("http://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
        let name = if host.starts_with('[') {
            host.split(']').next().map(|h| format!("{h}]")).unwrap_or_default()
        } else {
            host.split(':').next().unwrap_or("").to_owned()
        };
        if allow_http || matches!(name.as_str(), "127.0.0.1" | "localhost" | "[::1]") {
            return Ok(source.trim_end_matches('/').to_owned());
        }
        return Err(Error::new(
            Code::HttpNotAllowed,
            format!("{source}: plain HTTP is refused except on this machine; use HTTPS, or --allow-http on a network you trust"),
        ));
    }
    if lower.contains("://") {
        return Err(Error::new(Code::Usage, format!("{source}: sources are https:// addresses or directories")));
    }
    let path = std::path::absolute(source).map_err(|e| Error::io(source, &e))?;
    Ok(path.display().to_string())
}

type Row = (
    Option<i64>,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    String,
    Option<String>,
    String,
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    i64,
    String,
    String,
);

const COLUMNS: &str = "quota_bytes, feed_id, slug, collection_id, title, trust_sha256, state, state_reason, state_since, active_sequence, active_sha256, newest_sequence, newest_sha256, pending, conflict, accepted, last_attempt, last_success, last_outcome, bytes_total, created, created_by";

fn rows(ws: &Workspace, filter: &str, value: Option<&str>) -> Result<Vec<Row>> {
    let mut stmt = ws.db.prepare(&format!("SELECT {COLUMNS} FROM feeds {filter} ORDER BY slug")).map_err(sql)?;
    let map = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Row> {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
            r.get(9)?,
            r.get(10)?,
            r.get(11)?,
            r.get(12)?,
            r.get(13)?,
            r.get(14)?,
            r.get(15)?,
            r.get(16)?,
            r.get(17)?,
            r.get(18)?,
            r.get(19)?,
            r.get(20)?,
            r.get(21)?,
        ))
    };
    let out = match value {
        Some(v) => stmt.query_map(params![v], map).map_err(sql)?.collect::<rusqlite::Result<Vec<_>>>(),
        None => stmt.query_map([], map).map_err(sql)?.collect::<rusqlite::Result<Vec<_>>>(),
    };
    out.map_err(sql)
}

fn reference(sequence: Option<i64>, sha: Option<String>) -> Option<ReleaseRef> {
    Some(ReleaseRef { sequence: sequence? as u64, sha256: Sha256Digest::parse(&sha?).ok()? })
}

fn view(ws: &Workspace, row: Row) -> Result<FeedView> {
    let (
        quota_bytes,
        feed_id,
        slug,
        collection_id,
        title,
        trust_sha256,
        state,
        state_reason,
        state_since,
        active_seq,
        active_sha,
        newest_seq,
        newest_sha,
        pending,
        conflict,
        accepted,
        last_attempt,
        last_success,
        last_outcome,
        bytes_total,
        created,
        created_by,
    ) = row;
    let active = reference(active_seq, active_sha);
    let newest = reference(newest_seq, newest_sha);
    let lag = match (&active, &newest) {
        (Some(a), Some(n)) => n.sequence.saturating_sub(a.sequence),
        (None, Some(n)) => n.sequence,
        _ => 0,
    };
    let mut stmt = ws
        .db
        .prepare("SELECT source, allow_http, last_checked, reachable, newest_sequence, last_code FROM feed_sources WHERE feed_id = ?1 ORDER BY position")
        .map_err(sql)?;
    let sources = stmt
        .query_map(params![feed_id], |r| {
            Ok(FeedSource {
                source: r.get(0)?,
                allow_http: r.get::<_, i64>(1)? != 0,
                last_checked: r.get(2)?,
                reachable: r.get::<_, Option<i64>>(3)?.map(|v| v != 0),
                newest_sequence: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
                last_code: r.get(5)?,
            })
        })
        .map_err(sql)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql)?;
    let evidence_root = feed_dir(ws, &feed_id).join("evidence");
    let mut evidence: Vec<String> = std::fs::read_dir(&evidence_root)
        .map(|d| d.filter_map(std::result::Result::ok).filter(|e| e.path().is_dir()).map(|e| e.path().display().to_string()).collect())
        .unwrap_or_default();
    evidence.sort();
    Ok(FeedView {
        bundle: mirror_dir(ws, &slug).display().to_string(),
        feed_id,
        name: slug,
        collection_id,
        title,
        state,
        state_reason,
        state_since,
        trust_sha256,
        active,
        newest,
        lag,
        pending: pending.and_then(|p| serde_json::from_str(&p).ok()),
        conflict: conflict.and_then(|c| serde_json::from_str(&c).ok()),
        accepted: accepted.and_then(|a| serde_json::from_str(&a).ok()),
        last_attempt,
        last_success,
        last_outcome,
        bytes_total: bytes_total as u64,
        quota_bytes: quota_bytes.map(|q| q as u64),
        sources,
        evidence,
        created,
        created_by,
    })
}

pub fn list(ws: &Workspace) -> Result<Vec<FeedView>> {
    rows(ws, "", None)?.into_iter().map(|r| view(ws, r)).collect()
}

/// A feed by local name, feed id or collection id.
pub fn find(ws: &Workspace, name: &str) -> Result<FeedView> {
    let mut found = rows(ws, "WHERE slug = ?1 OR feed_id = ?1 OR collection_id = ?1", Some(name))?;
    match found.len() {
        0 => Err(Error::new(Code::FeedNotFound, format!("no followed collection {name}; list them with `4eve follow list`"))),
        _ => view(ws, found.remove(0)),
    }
}

/// The mirror behind a local name, for serving: its bundle and trusted reference.
pub fn mirror_for(ws: &Workspace, name: &str) -> Option<(PathBuf, PathBuf, String)> {
    let feed = find(ws, name).ok()?;
    let bundle = mirror_dir(ws, &feed.name);
    bundle.join("format.json").is_file().then(|| (bundle, feed_dir(ws, &feed.feed_id).join("trust.json"), feed.trust_sha256))
}

/// Withdrawals in force for a followed collection before its next release is active.
pub fn pending_withdrawals(ws: &Workspace, collection_id: &str) -> Result<BTreeSet<String>> {
    let mut stmt = ws.db.prepare("SELECT pending FROM feeds WHERE collection_id = ?1 AND pending IS NOT NULL").map_err(sql)?;
    let mut out = BTreeSet::new();
    for p in stmt.query_map(params![collection_id], |r| r.get::<_, String>(0)).map_err(sql)? {
        if let Ok(pending) = serde_json::from_str::<Pending>(&p.map_err(sql)?) {
            out.extend(pending.withdrawn);
        }
    }
    Ok(out)
}

fn name_taken(ws: &Workspace, name: &str) -> Result<bool> {
    let own: bool = ws.db.query_row("SELECT 1 FROM collections WHERE slug = ?1", params![name], |_| Ok(())).optional().map_err(sql)?.is_some();
    let feed: bool = ws.db.query_row("SELECT 1 FROM feeds WHERE slug = ?1", params![name], |_| Ok(())).optional().map_err(sql)?.is_some();
    Ok(own || feed)
}

/// Follow a collection: keep the exact reference, record the sources, take nothing yet.
pub fn add(ws: &mut Workspace, new: NewFeed<'_>) -> Result<FeedView> {
    authorize(ws, new.actor, Capability::ManageFeeds, None)?;
    let reference = if new.trust.is_dir() { new.trust.join("trust.json") } else { new.trust.to_path_buf() };
    let bytes = std::fs::read(&reference).map_err(|e| Error::new(Code::TrustInvalid, format!("cannot read trust reference {}: {e}", reference.display())))?;
    let trust = TrustDoc::from_bytes(&bytes)?;
    let anchor = match new.collection {
        Some(c) => trust.anchor_for(c).ok_or_else(|| Error::new(Code::TrustNoAnchor, format!("the trusted reference has no anchor for {c}")))?,
        None => match trust.anchors.as_slice() {
            [one] => one,
            [] => return Err(Error::new(Code::TrustNoAnchor, "the trusted reference lists no collection")),
            _ => return Err(Error::new(Code::Usage, "the reference lists several collections; choose one with --collection <collection id>")),
        },
    };
    let collection_id = anchor.collection_id.clone();
    if !rows(ws, "WHERE collection_id = ?1", Some(&collection_id))?.is_empty() {
        return Err(Error::new(Code::FeedExists, format!("{collection_id} is already followed")));
    }
    let own: bool =
        ws.db.query_row("SELECT 1 FROM collections WHERE collection_id = ?1", params![collection_id], |_| Ok(())).optional().map_err(sql)?.is_some();
    if own {
        return Err(Error::new(Code::FeedExists, format!("{collection_id} is one of this workspace's own collections")));
    }
    let default_name = anchor
        .collection_title
        .as_deref()
        .map(|t| sanitize_component(&t.to_lowercase().replace(' ', "-"), "collection"))
        .unwrap_or_else(|| "collection".into());
    let name = new.name.map(str::to_owned).unwrap_or(default_name);
    if name.is_empty() || name.len() > 64 || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        return Err(Error::new(Code::Usage, format!("{name:?}: names are 1–64 lowercase letters, digits and hyphens (choose one with --name)")));
    }
    if name_taken(ws, &name)? {
        return Err(Error::new(Code::FeedExists, format!("the name {name} is taken; choose another with --name")));
    }
    if new.sources.is_empty() {
        return Err(Error::new(Code::Usage, "give at least one --source (an https:// bundle view or a directory)"));
    }
    let sources = new.sources.iter().map(|s| check_source(s, new.allow_http)).collect::<Result<Vec<_>>>()?;
    let feed_id = random_id("fed")?;
    let now = ws.now()?.format();
    let dir = feed_dir(ws, &feed_id);
    write_new(&dir.join("trust.json"), &bytes)?;
    let trust_sha256 = Sha256Digest::of_bytes(&bytes).hex().to_owned();
    let tx = ws.db.unchecked_transaction().map_err(sql)?;
    tx.execute(
        "INSERT INTO feeds(feed_id, slug, collection_id, title, trust_sha256, state, state_since, created, created_by, quota_bytes) VALUES (?1,?2,?3,?4,?5,?6,?7,?7,?8,?9)",
        params![feed_id, name, collection_id, anchor.collection_title, trust_sha256, FOLLOWING, now, new.actor, new.quota_bytes.map(|q| q as i64)],
    )
    .map_err(sql)?;
    for (i, s) in sources.iter().enumerate() {
        tx.execute(
            "INSERT INTO feed_sources(feed_id, position, source, allow_http) VALUES (?1,?2,?3,?4)",
            params![feed_id, i as i64, s, new.allow_http as i64],
        )
        .map_err(sql)?;
    }
    tx.commit().map_err(sql)?;
    ws.event(
        "feed.added",
        new.actor,
        &feed_id,
        "ok",
        serde_json::json!({"name": name, "collection_id": collection_id, "trust_sha256": trust_sha256, "sources": sources.len()}),
    )?;
    find(ws, &feed_id)
}

/// Pause a feed: nothing is contacted or fetched until it is resumed. The copy keeps being
/// served. A frozen feed cannot be paused: its conflict waits for a person anyway.
pub fn pause(ws: &mut Workspace, name: &str, actor: &str) -> Result<FeedView> {
    authorize(ws, actor, Capability::ManageFeeds, None)?;
    let feed = find(ws, name)?;
    if feed.state != FOLLOWING && feed.state != NEEDS_TRUST {
        return Err(Error::new(Code::InvalidState, format!("{} is {}; only a following feed can be paused", feed.name, feed.state)));
    }
    let now = ws.now()?.format();
    ws.db
        .execute(
            "UPDATE feeds SET state = ?1, state_reason = ?2, state_since = ?3 WHERE feed_id = ?4",
            params![PAUSED, format!("paused by {actor}"), now, feed.feed_id],
        )
        .map_err(sql)?;
    ws.event("feed.paused", actor, &feed.feed_id, "ok", serde_json::json!({"name": feed.name}))?;
    find(ws, &feed.feed_id)
}

pub fn resume(ws: &mut Workspace, name: &str, actor: &str) -> Result<FeedView> {
    authorize(ws, actor, Capability::ManageFeeds, None)?;
    let feed = find(ws, name)?;
    if feed.state != PAUSED {
        return Err(Error::new(Code::InvalidState, format!("{} is {}, not paused", feed.name, feed.state)));
    }
    let now = ws.now()?.format();
    ws.db
        .execute("UPDATE feeds SET state = ?1, state_reason = NULL, state_since = ?2 WHERE feed_id = ?3", params![FOLLOWING, now, feed.feed_id])
        .map_err(sql)?;
    ws.event("feed.resumed", actor, &feed.feed_id, "ok", serde_json::json!({"name": feed.name}))?;
    find(ws, &feed.feed_id)
}

/// Stop following; the mirror is deleted unless `keep_copy` (it stays a plain bundle then).
pub fn remove(ws: &mut Workspace, name: &str, actor: &str, keep_copy: bool) -> Result<FeedView> {
    authorize(ws, actor, Capability::ManageFeeds, None)?;
    let feed = find(ws, name)?;
    let _lease = ws.lease("follow remove")?;
    ws.db.execute("DELETE FROM feeds WHERE feed_id = ?1", params![feed.feed_id]).map_err(sql)?;
    if !keep_copy {
        let bundle = mirror_dir(ws, &feed.name);
        if bundle.exists() {
            std::fs::remove_dir_all(&bundle).map_err(|e| Error::io(bundle.display(), &e))?;
        }
    }
    let dir = feed_dir(ws, &feed.feed_id);
    let stage = dir.join("stage");
    if stage.exists() {
        let _ = std::fs::remove_dir_all(&stage);
    }
    ws.event("feed.removed", actor, &feed.feed_id, "ok", serde_json::json!({"name": feed.name, "kept_copy": keep_copy}))?;
    Ok(feed)
}

fn replace_trust(ws: &mut Workspace, feed: &FeedView, trust: &Path) -> Result<(String, String)> {
    let reference = if trust.is_dir() { trust.join("trust.json") } else { trust.to_path_buf() };
    let bytes = std::fs::read(&reference).map_err(|e| Error::new(Code::TrustInvalid, format!("cannot read trust reference {}: {e}", reference.display())))?;
    let doc = TrustDoc::from_bytes(&bytes)?;
    if let Some(c) = &feed.collection_id {
        if doc.anchor_for(c).is_none() {
            return Err(Error::new(Code::TrustNoAnchor, format!("the new reference has no anchor for {c}")));
        }
    }
    write_atomic(&feed_dir(ws, &feed.feed_id).join("trust.json"), &bytes)?;
    let sha = Sha256Digest::of_bytes(&bytes).hex().to_owned();
    ws.db.execute("UPDATE feeds SET trust_sha256 = ?1 WHERE feed_id = ?2", params![sha, feed.feed_id]).map_err(sql)?;
    Ok((feed.trust_sha256.clone(), sha))
}

/// Replace the trusted reference, for example after a handoff or a revocation. The new
/// reference must have been obtained independently of the copies it will verify.
pub fn set_trust(ws: &mut Workspace, name: &str, trust: &Path, actor: &str) -> Result<FeedView> {
    authorize(ws, actor, Capability::ManageFeeds, None)?;
    let feed = find(ws, name)?;
    if feed.state == FROZEN {
        return Err(Error::new(Code::FeedFrozen, "this feed is frozen; resolve it with `4eve follow resolve` (it accepts --trust)"));
    }
    let (old, new) = replace_trust(ws, &feed, trust)?;
    let now = ws.now()?.format();
    ws.db
        .execute("UPDATE feeds SET state = ?1, state_reason = NULL, state_since = ?2 WHERE feed_id = ?3", params![FOLLOWING, now, feed.feed_id])
        .map_err(sql)?;
    ws.event("feed.trust.replaced", actor, &feed.feed_id, "ok", serde_json::json!({"name": feed.name, "previous_sha256": old, "trust_sha256": new}))?;
    find(ws, &feed.feed_id)
}

/// Resolve a frozen feed after reviewing its evidence: accept one of the conflicting versions
/// (after confirming it with the collection's curators), and/or replace the trusted reference
/// (for example one that revokes a compromised key). Never decided by the number of sources.
pub fn resolve(ws: &mut Workspace, name: &str, accept: Option<&str>, trust: Option<&Path>, reason_code: &str, actor: &str) -> Result<FeedView> {
    authorize(ws, actor, Capability::ManageFeeds, None)?;
    if reason_code.is_empty() || !reason_code.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') {
        return Err(Error::new(Code::Usage, "reason codes are UPPER_SNAKE_CASE, e.g. CONFIRMED_WITH_CURATORS; do not include personal data"));
    }
    let feed = find(ws, name)?;
    if feed.state != FROZEN {
        return Err(Error::new(Code::InvalidState, format!("{} is {}, not frozen; nothing to resolve", feed.name, feed.state)));
    }
    if accept.is_none() && trust.is_none() {
        return Err(Error::new(Code::Usage, "resolve with --accept <sha256> (one of the versions in the evidence), --trust <new reference>, or both"));
    }
    let mut accepted = None;
    if let Some(sha) = accept {
        let digest = Sha256Digest::parse(sha.trim_start_matches("sha256:"))?;
        let conflict = feed.conflict.as_ref().ok_or_else(|| Error::new(Code::InvalidState, "no conflict is recorded for this feed"))?;
        if !conflict.versions.iter().any(|v| v.sha256 == digest) {
            return Err(Error::new(Code::Usage, format!("{digest} is not one of the versions of release {} in the evidence", conflict.sequence)));
        }
        accepted = Some(ReleaseRef { sequence: conflict.sequence, sha256: digest });
    }
    let trust_change = match trust {
        Some(t) => Some(replace_trust(ws, &feed, t)?),
        None => None,
    };
    let now = ws.now()?.format();
    let accepted_json = accepted.as_ref().map(|a| serde_json::to_string(a).unwrap_or_default());
    ws.db
        .execute(
            "UPDATE feeds SET state = ?1, state_reason = NULL, state_since = ?2, conflict = NULL, accepted = COALESCE(?3, accepted) WHERE feed_id = ?4",
            params![FOLLOWING, now, accepted_json, feed.feed_id],
        )
        .map_err(sql)?;
    ws.event(
        "feed.resolved",
        actor,
        &feed.feed_id,
        "ok",
        serde_json::json!({"name": feed.name, "reason_code": reason_code, "accepted": accepted, "trust_sha256": trust_change.map(|(_, n)| n), "conflict": feed.conflict}),
    )?;
    find(ws, &feed.feed_id)
}

/// Read every object of a mirror against its digest and record the result (a full audit).
pub fn audit_mirror(ws: &mut Workspace, name: &str) -> Result<four_eve_core::verify::VerificationReport> {
    let feed = find(ws, name)?;
    let trust = TrustDoc::load(&feed_dir(ws, &feed.feed_id).join("trust.json"))?;
    let now = ws.now()?;
    let report = four_eve_core::verify::verify_bundle(
        &mirror_dir(ws, &feed.name),
        &trust,
        &four_eve_core::verify::VerifyOptions { now: Some(now), skip_object_digests: false },
    );
    let outcome = serde_json::to_value(report.outcome).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    crate::placement::record_audit(ws, &feed.name, &outcome, report.counts.objects_valid, report.counts.objects_expected)?;
    // Damaged files are moved aside as evidence, so the next sync fetches verified copies.
    let quarantine = feed_dir(ws, &feed.feed_id).join("quarantine").join(now.format().replace(['-', ':'], ""));
    let mut quarantined = 0u64;
    for item in &report.corrupt {
        let Ok(rel) = RelPath::parse(&item.path) else { continue };
        let from = rel.under(&mirror_dir(ws, &feed.name));
        let to = rel.under(&quarantine);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
        }
        if four_eve_core::fsutil::rename_retrying(&from, &to).is_ok() {
            quarantined += 1;
        }
    }
    ws.event(
        "feed.audited",
        "-",
        &feed.feed_id,
        &outcome,
        serde_json::json!({"name": feed.name, "objects_valid": report.counts.objects_valid, "objects_expected": report.counts.objects_expected, "quarantined": quarantined}),
    )?;
    Ok(report)
}

/// A source that could not be constructed (for example an unsupported address).
struct Broken {
    name: String,
    error: Error,
}

impl Source for Broken {
    fn name(&self) -> String {
        self.name.clone()
    }
    fn head(&self) -> Result<Head> {
        Err(self.error.clone())
    }
    fn read(&self, _: &str, _: u64) -> Result<Vec<u8>> {
        Err(self.error.clone())
    }
    fn fetch(&self, _: &str, _: &Path, _: u64) -> Result<u64> {
        Err(self.error.clone())
    }
}

fn evidence_dir_name(sequence: u64, now: &str) -> String {
    format!("release-{sequence}-{}", now.replace([':', '-'], ""))
}

fn save_evidence(ws: &Workspace, feed: &FeedView, evidence: &ConflictEvidence, now: &str) -> Result<PathBuf> {
    let dir = feed_dir(ws, &feed.feed_id).join("evidence").join(evidence_dir_name(evidence.summary.sequence, now));
    for (sha, files) in &evidence.files {
        for (path, bytes) in files {
            write_atomic(&RelPath::parse(path)?.under(&dir.join(sha.hex())), bytes)?;
        }
    }
    let summary = serde_json::json!({"schema": "4eve.feed-conflict/1", "feed": feed.name, "collection_id": feed.collection_id, "recorded": now, "conflict": evidence.summary,
        "note": "Each folder named by a SHA-256 holds one authenticated version exactly as received. Confirm the right one with the collection's curators through a channel you trust, then run `4eve follow resolve`."});
    write_atomic(&dir.join("conflict.json"), serde_json::to_string_pretty(&summary).unwrap_or_default().as_bytes())?;
    Ok(dir)
}

fn record_sources(ws: &Workspace, feed: &FeedView, report: &SyncReport, now: &str) -> Result<()> {
    for (s, status) in feed.sources.iter().zip(&report.sources) {
        ws.db
            .execute(
                "UPDATE feed_sources SET last_checked = ?1, reachable = ?2, newest_sequence = ?3, last_code = ?4 WHERE feed_id = ?5 AND source = ?6",
                params![now, status.reachable as i64, status.newest.map(|n| n as i64), status.code.map(|c| c.as_str()), feed.feed_id, s.source],
            )
            .map_err(sql)?;
    }
    Ok(())
}

fn lock(dir: &Path) -> Result<std::fs::File> {
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir.display(), &e))?;
    let path = dir.join("sync.lock");
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|e| Error::io(path.display(), &e))?;
    match fs4::FileExt::try_lock(&file) {
        Ok(()) => Ok(file),
        Err(fs4::TryLockError::WouldBlock) => Err(Error::new(Code::WorkspaceBusy, "another sync of this feed is running; it was not started again")),
        Err(fs4::TryLockError::Error(e)) => Err(Error::io(path.display(), &e)),
    }
}

/// Sync one feed or every feed. A frozen feed is skipped (its evidence waits for a person);
/// every other feed continues regardless of the others' outcomes.
pub fn sync(ws: &mut Workspace, name: Option<&str>, factory: SourceFactory<'_>, settings: &SyncSettings<'_>) -> Result<Vec<FeedSync>> {
    let mut feeds = match name {
        Some(n) => vec![find(ws, n)?],
        None => list(ws)?,
    };
    if let Some(base) = settings.only_sources.as_deref() {
        let from_base = |f: &FeedView| f.sources.iter().any(|s| source_under(&s.source, base));
        if let (Some(n), Some(feed)) = (name, feeds.first()) {
            if !from_base(feed) {
                return Err(Error::new(Code::Usage, format!("{n} is not followed from {base}; add that source with `4eve follow add` first")));
            }
        }
        feeds.retain(from_base);
    }
    let mut out = Vec::new();
    for feed in feeds {
        if feed.state == PAUSED {
            out.push(FeedSync { name: feed.name.clone(), state: feed.state.clone(), evidence: None, report: report_for(&feed, SyncOutcome::Paused) });
            continue;
        }
        if feed.state == FROZEN {
            let mut report = report_for(&feed, SyncOutcome::Frozen);
            report.conflict = feed.conflict.clone();
            report.findings.push(Finding::error(
                Code::FeedFrozen,
                &feed.name,
                "frozen after conflicting releases; review the evidence and run `4eve follow resolve`",
            ));
            out.push(FeedSync { name: feed.name.clone(), state: feed.state.clone(), evidence: feed.evidence.last().cloned(), report });
            continue;
        }
        let result = sync_one(ws, &feed, factory, settings);
        match result {
            Ok(r) => out.push(r),
            Err(e) => {
                let now = ws.now().map(Timestamp::format).unwrap_or_default();
                ws.db
                    .execute(
                        "UPDATE feeds SET last_attempt = ?1, last_outcome = ?2 WHERE feed_id = ?3",
                        params![now, format!("error:{}", e.code), feed.feed_id],
                    )
                    .map_err(sql)?;
                ws.event("feed.sync.failed", "-", &feed.feed_id, e.code.as_str(), serde_json::json!({"name": feed.name, "message": e.message}))?;
                let mut report = report_for(&feed, SyncOutcome::Incomplete);
                report.findings.push(Finding::from_error(&e));
                out.push(FeedSync {
                    name: feed.name.clone(),
                    state: find(ws, &feed.feed_id).map(|f| f.state).unwrap_or(feed.state.clone()),
                    evidence: None,
                    report,
                });
            }
        }
    }
    Ok(out)
}

/// Whether `source` is `base` itself or an address under it (`base/...`), such as one
/// collection in a peer's bundle view.
pub fn source_under(source: &str, base: &str) -> bool {
    let base = base.trim_end_matches('/');
    source == base || source.strip_prefix(base).is_some_and(|rest| rest.starts_with('/'))
}

/// A report for a feed that was not contacted in this run.
fn report_for(feed: &FeedView, outcome: SyncOutcome) -> SyncReport {
    let mut report = SyncReport::new(None);
    report.collection_id = feed.collection_id.clone();
    report.outcome = outcome;
    report.previous = feed.active.clone();
    report.active = feed.active.clone();
    report.newest = feed.newest.clone();
    report
}

fn sync_one(ws: &mut Workspace, feed: &FeedView, factory: SourceFactory<'_>, settings: &SyncSettings<'_>) -> Result<FeedSync> {
    let dir = feed_dir(ws, &feed.feed_id);
    let _lock = lock(&dir)?;
    let trust = TrustDoc::load(&dir.join("trust.json"))?;
    let chosen: Vec<&FeedSource> = feed.sources.iter().filter(|s| settings.only_sources.as_deref().is_none_or(|base| source_under(&s.source, base))).collect();
    let boxes: Vec<Box<dyn Source>> =
        chosen.iter().map(|s| factory(s).unwrap_or_else(|e| Box::new(Broken { name: s.source.clone(), error: e }) as Box<dyn Source>)).collect();
    let sources: Vec<&dyn Source> = boxes.iter().map(AsRef::as_ref).collect();
    let bundle = mirror_dir(ws, &feed.name);
    let stage = dir.join("stage");
    let now_ts = ws.now()?;
    let now = now_ts.format();
    let opts = SyncOptions {
        now: Some(now_ts),
        parallelism: settings.parallelism,
        retries: settings.retries,
        max_bytes: settings.max_bytes,
        space: &FsSpaceProbe,
        cancel: settings.cancel,
        collection_id: feed.collection_id.as_deref(),
        accepted: feed.accepted.as_ref(),
    };
    let (mut report, plan, conflict) = sync::plan(&bundle, &stage, &sources, &trust, &opts);
    if settings.dry_run {
        // Nothing is recorded or changed: no state, events, restrictions, transfers or switch.
        report.dry_run = true;
        if let Some(plan) = &plan {
            report.objects_removed = plan.restricted.len() as u64;
            let (files, bytes) = sync::pending(&bundle, &stage, plan)?;
            report.pending_files = files;
            report.pending_bytes = bytes;
        }
        if conflict.is_some() {
            report.outcome = SyncOutcome::Frozen;
        }
        return Ok(FeedSync { name: feed.name.clone(), state: feed.state.clone(), evidence: None, report });
    }
    if chosen.len() == feed.sources.len() {
        record_sources(ws, feed, &report, &now)?;
    }
    let mut evidence = None;
    let mut state = feed.state.clone();
    if let Some(c) = conflict {
        let path = save_evidence(ws, feed, &c, &now)?;
        state = FROZEN.to_owned();
        let reason = format!("{} at release {}", c.summary.code, c.summary.sequence);
        ws.db
            .execute(
                "UPDATE feeds SET state = ?1, state_reason = ?2, state_since = ?3, conflict = ?4 WHERE feed_id = ?5",
                params![state, reason, now, serde_json::to_string(&c.summary).unwrap_or_default(), feed.feed_id],
            )
            .map_err(sql)?;
        ws.event(
            "feed.frozen",
            "-",
            &feed.feed_id,
            c.summary.code.as_str(),
            serde_json::json!({"name": feed.name, "sequence": c.summary.sequence, "versions": c.summary.versions, "evidence": path.display().to_string()}),
        )?;
        evidence = Some(path.display().to_string());
    } else if report.outcome == SyncOutcome::NeedsTrust && state != NEEDS_TRUST {
        state = NEEDS_TRUST.to_owned();
        let reason = report.findings.iter().find(|f| f.code == Code::FeedTrustRequired).map(|f| f.message.clone());
        ws.db
            .execute("UPDATE feeds SET state = ?1, state_reason = ?2, state_since = ?3 WHERE feed_id = ?4", params![state, reason, now, feed.feed_id])
            .map_err(sql)?;
        ws.event("feed.needs_trust", "-", &feed.feed_id, "FEED_TRUST_REQUIRED", serde_json::json!({"name": feed.name}))?;
    }
    if let Some(plan) = plan {
        // Restrictions first: recorded (the node applies them at once), then applied to the copy.
        let pending = Pending { sequence: plan.release.sequence, sha256: plan.digest.clone(), withdrawn: plan.withdrawn.clone() };
        ws.db
            .execute("UPDATE feeds SET pending = ?1 WHERE feed_id = ?2", params![serde_json::to_string(&pending).unwrap_or_default(), feed.feed_id])
            .map_err(sql)?;
        {
            let _lease = ws.lease("follow sync (restrictions)")?;
            sync::apply_restrictions(&bundle, &plan, &mut report)?;
        }
        if report.objects_removed > 0 || !plan.withdrawn.is_empty() {
            ws.event(
                "feed.restrictions.applied",
                "-",
                &feed.feed_id,
                "ok",
                serde_json::json!({"name": feed.name, "sequence": plan.release.sequence, "withdrawn": plan.withdrawn, "objects_removed": report.objects_removed}),
            )?;
        }
        let needed: u64 = plan.required.as_ref().map_or(0, |r| r.values().map(|o| o.bytes).sum());
        if let Some(quota) = feed.quota_bytes.filter(|q| needed > *q) {
            report.outcome = SyncOutcome::Incomplete;
            report.findings.push(Finding::error(
                Code::QuotaExceeded,
                &feed.name,
                format!("release {} needs {needed} bytes; this node agreed to hold at most {quota} for this feed. Its withdrawals are in force; raise the quota or stop following.", plan.release.sequence),
            ));
        } else if sync::fetch(&bundle, &stage, &sources, &plan, &opts, &mut report)? {
            let _lease = ws.lease("follow sync (switch)")?;
            sync::commit(&bundle, &stage, &trust, &plan, &opts, &mut report)?;
            ws.db.execute("UPDATE feeds SET pending = NULL WHERE feed_id = ?1", params![feed.feed_id]).map_err(sql)?;
            if report.outcome == SyncOutcome::Updated && report.objects_reused == 0 {
                // Every object of the release was fetched and checked against its digest in this run.
                crate::placement::record_audit(ws, &feed.name, "valid", report.objects_required, report.objects_required)?;
            }
        }
    }
    if matches!(report.outcome, SyncOutcome::Updated | SyncOutcome::Repaired | SyncOutcome::UpToDate) && state == NEEDS_TRUST {
        state = FOLLOWING.to_owned();
        ws.db
            .execute("UPDATE feeds SET state = ?1, state_reason = NULL, state_since = ?2 WHERE feed_id = ?3", params![state, now, feed.feed_id])
            .map_err(sql)?;
    }
    let success = matches!(report.outcome, SyncOutcome::Updated | SyncOutcome::Repaired | SyncOutcome::UpToDate);
    let outcome = serde_json::to_value(report.outcome).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let collection = report.collection_id.clone();
    ws.db
        .execute(
            "UPDATE feeds SET collection_id = COALESCE(collection_id, ?1), active_sequence = ?2, active_sha256 = ?3, newest_sequence = COALESCE(?4, newest_sequence), newest_sha256 = COALESCE(?5, newest_sha256),
             last_attempt = ?6, last_success = CASE WHEN ?7 THEN ?6 ELSE last_success END, last_outcome = ?8, bytes_total = bytes_total + ?9 WHERE feed_id = ?10",
            params![
                collection,
                report.active.as_ref().map(|a| a.sequence as i64),
                report.active.as_ref().map(|a| a.sha256.hex().to_owned()),
                report.newest.as_ref().map(|n| n.sequence as i64),
                report.newest.as_ref().map(|n| n.sha256.hex().to_owned()),
                now,
                success,
                outcome,
                report.bytes_fetched as i64,
                feed.feed_id
            ],
        )
        .map_err(sql)?;
    let used: Vec<&str> = report.sources.iter().filter(|s| s.used).map(|s| s.source.as_str()).collect();
    ws.event(
        if matches!(report.outcome, SyncOutcome::Updated | SyncOutcome::Repaired) { "feed.synced" } else { "feed.checked" },
        "-",
        &feed.feed_id,
        &outcome,
        serde_json::json!({
            "name": feed.name, "sources_used": used, "sequence": report.active.as_ref().map(|a| a.sequence), "sha256": report.active.as_ref().map(|a| a.sha256.hex().to_owned()),
            "newest": report.newest.as_ref().map(|n| n.sequence), "bytes": report.bytes_fetched, "objects_fetched": report.objects_fetched,
            "objects_removed": report.objects_removed, "duration_ms": report.duration_ms,
        }),
    )?;
    Ok(FeedSync { name: feed.name.clone(), state, evidence, report })
}

#[cfg(test)]
mod tests {
    use super::{check_source, source_under};
    use four_eve_core::error::Code;

    #[test]
    fn a_peer_selects_only_addresses_under_its_bundle_view() {
        assert!(source_under("http://127.0.0.1:1234/bundle/v1/demo", "http://127.0.0.1:1234/bundle/v1"));
        assert!(source_under("http://127.0.0.1:1234/bundle/v1/demo", "http://127.0.0.1:1234/bundle/v1/"));
        assert!(source_under("http://127.0.0.1:1234/bundle/v1", "http://127.0.0.1:1234/bundle/v1"));
        assert!(!source_under("http://127.0.0.1:12345/bundle/v1/demo", "http://127.0.0.1:1234"), "another port is another node");
        assert!(!source_under("https://library.example.evil/bundle/v1/demo", "https://library.example"));
    }

    #[test]
    fn plain_http_is_refused_beyond_this_machine_unless_allowed() {
        assert!(check_source("https://library.example/bundle/v1/demo", false).is_ok());
        assert!(check_source("http://127.0.0.1:8080/bundle/v1/demo", false).is_ok());
        assert!(check_source("http://localhost:8080/bundle/v1/demo", false).is_ok());
        assert!(check_source("http://[::1]:8080/bundle/v1/demo", false).is_ok());
        assert_eq!(check_source("http://192.168.1.20:8080/bundle/v1/demo", false).expect_err("lan").code, Code::HttpNotAllowed);
        assert_eq!(check_source("http://127.0.0.1.evil.example/bundle/v1/demo", false).expect_err("lookalike").code, Code::HttpNotAllowed);
        assert!(check_source("http://192.168.1.20:8080/bundle/v1/demo", true).is_ok());
        assert_eq!(check_source("ftp://example/x", false).expect_err("scheme").code, Code::Usage);
    }
}
