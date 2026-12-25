//! Offline copies on removable media (UX-08, PR-02, PR-03). Every verified export is registered
//! as an offline copy of one release and is due for a full read within the collection policy's
//! offline window. A medium that cannot be reached is **unknown**, never lost: only a declared
//! determination with a reason makes it lost, and verifying it again (after it is found)
//! reverses that.

use crate::access::{Capability, authorize};
use crate::identity::load_collection;
use crate::workspace::{Workspace, sql};
use four_eve_core::clock::Timestamp;
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::ids::random_id;
use four_eve_core::restore::RestoreReport;
use four_eve_core::verify::{Outcome, VerifyOptions, verify_bundle};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const CURRENT: &str = "current";
pub const OVERDUE: &str = "overdue";
pub const UNKNOWN: &str = "unknown";
pub const DAMAGED: &str = "damaged";
pub const LOST: &str = "lost";
pub const UNREACHABLE: &str = "unreachable";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaView {
    pub media_id: String,
    pub collection: String,
    pub label: String,
    /// Where the medium was mounted when it was last written or verified (operators only).
    pub path: String,
    pub sequence: u64,
    pub release_sha256: String,
    pub objects: u64,
    pub bytes: u64,
    pub created: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_verified: Option<String>,
    /// `valid`, `incomplete`, `invalid` or `unreachable` at the last check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<String>,
    /// The next full read is due by this time (the policy's offline window after the last
    /// successful one).
    pub due: String,
    /// `current`, `overdue`, `unknown` (not reachable at the last check), `damaged` or `lost`.
    pub state: String,
    /// A newer release exists; this medium still preserves the release it holds.
    pub superseded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost_reason: Option<String>,
}

/// Aggregates for public status pages: counts and a date, never labels or paths.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MediaSummary {
    pub copies: u64,
    pub current: u64,
    pub overdue: u64,
    pub unknown: u64,
    pub damaged: u64,
    pub lost: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_due: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaCheck {
    pub media: MediaView,
    /// `valid`, `incomplete`, `invalid` or `unreachable`.
    pub outcome: String,
    pub objects_checked: u64,
    pub missing: u64,
    pub corrupt: u64,
    pub next_step: String,
}

type Row = (String, String, String, String, i64, String, i64, i64, String, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>);

const COLUMNS: &str =
    "media_id, collection, label, path, sequence, sha256, objects, bytes, created, last_checked, last_verified, last_outcome, lost, lost_reason";

fn view(ws: &Workspace, row: Row) -> Result<MediaView> {
    let (media_id, collection, label, path, sequence, release_sha256, objects, bytes, created, last_checked, last_verified, last_outcome, lost, lost_reason) =
        row;
    let col = load_collection(ws, &collection)?;
    let since = Timestamp::parse(last_verified.as_deref().unwrap_or(&created))?;
    let due = since.plus_days(i64::from(col.preservation.verify_offline_days));
    let now = ws.now()?;
    let state = if lost.is_some() {
        LOST
    } else if matches!(last_outcome.as_deref(), Some("invalid" | "incomplete")) {
        DAMAGED
    } else if last_outcome.as_deref() == Some(UNREACHABLE) {
        UNKNOWN
    } else if now.0 > due.0 {
        OVERDUE
    } else {
        CURRENT
    };
    let latest = crate::release::latest_release(ws, &col.slug)?.map_or(0, |r| r.sequence);
    Ok(MediaView {
        media_id,
        collection: col.slug,
        label,
        path,
        sequence: sequence as u64,
        release_sha256,
        objects: objects as u64,
        bytes: bytes as u64,
        created,
        last_checked,
        last_verified,
        last_outcome,
        due: due.format(),
        state: state.into(),
        superseded: (sequence as u64) < latest,
        lost,
        lost_reason,
    })
}

fn rows(ws: &Workspace, filter: &str, value: Option<&str>) -> Result<Vec<Row>> {
    let sql_text = format!("SELECT {COLUMNS} FROM media {filter} ORDER BY collection, created");
    let mut stmt = ws.db.prepare(&sql_text).map_err(sql)?;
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
        ))
    };
    let out = match value {
        Some(v) => stmt.query_map(params![v], map).map_err(sql)?.collect::<rusqlite::Result<Vec<_>>>(),
        None => stmt.query_map([], map).map_err(sql)?.collect::<rusqlite::Result<Vec<_>>>(),
    };
    out.map_err(sql)
}

/// Offline copies, all or of one collection.
pub fn list(ws: &Workspace, collection: Option<&str>) -> Result<Vec<MediaView>> {
    let all = match collection {
        Some(c) => rows(ws, "WHERE collection = ?1", Some(&load_collection(ws, c)?.slug))?,
        None => rows(ws, "", None)?,
    };
    all.into_iter().map(|r| view(ws, r)).collect()
}

/// One medium by id, or by label when the label names exactly one medium.
pub fn find(ws: &Workspace, media: &str) -> Result<MediaView> {
    let mut found = rows(ws, "WHERE media_id = ?1 OR label = ?1", Some(media))?;
    match found.len() {
        0 => Err(Error::new(Code::NotFound, format!("no offline copy {media}; list them with `4eve custody media list`"))),
        1 => view(ws, found.remove(0)),
        _ => Err(Error::new(Code::Usage, format!("several offline copies are labeled {media}; use the media id"))),
    }
}

pub fn summary(ws: &Workspace) -> Result<MediaSummary> {
    let mut s = MediaSummary::default();
    for m in list(ws, None)? {
        s.copies += 1;
        match m.state.as_str() {
            CURRENT => s.current += 1,
            OVERDUE => s.overdue += 1,
            UNKNOWN => s.unknown += 1,
            DAMAGED => s.damaged += 1,
            _ => s.lost += 1,
        }
        if matches!(m.state.as_str(), CURRENT | OVERDUE) && s.next_due.as_ref().is_none_or(|d| m.due < *d) {
            s.next_due = Some(m.due.clone());
        }
    }
    Ok(s)
}

/// Register a verified export as an offline copy (called by `export_collection`).
pub(crate) fn register(ws: &mut Workspace, collection: &str, label: Option<&str>, path: &Path, report: &RestoreReport) -> Result<MediaView> {
    let col = load_collection(ws, collection)?;
    let release = report.release.as_ref().ok_or_else(|| Error::new(Code::Internal, "an export without a release cannot be registered"))?;
    let base = label
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| "offline-copy".into()));
    if base.chars().count() > 120 || base.chars().any(char::is_control) {
        return Err(Error::new(Code::Usage, "a media label is at most 120 characters of text"));
    }
    let taken = |l: &str| -> Result<bool> {
        Ok(ws.db.query_row("SELECT 1 FROM media WHERE collection = ?1 AND label = ?2", params![col.slug, l], |_| Ok(())).optional().map_err(sql)?.is_some())
    };
    let mut label = base.clone();
    let mut n = 2;
    while taken(&label)? {
        label = format!("{base}-{n}");
        n += 1;
    }
    let now = ws.now()?.format();
    let media_id = random_id("med")?;
    ws.db
        .execute(
            &format!("INSERT INTO media({COLUMNS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?9,?9,'valid',NULL,NULL)"),
            params![
                media_id,
                col.slug,
                label,
                path.display().to_string(),
                release.sequence as i64,
                release.sha256.hex(),
                report.objects_restored as i64,
                report.bytes_restored as i64,
                now
            ],
        )
        .map_err(sql)?;
    ws.event("media.registered", "-", &media_id, "ok", serde_json::json!({"collection": col.slug, "label": label, "sequence": release.sequence}))?;
    find(ws, &media_id)
}

/// Read a medium in full against the collection's trust (at its recorded path, or at `path`
/// when it is mounted elsewhere now). Unreachable media are recorded as unknown, not lost.
pub fn verify(ws: &mut Workspace, media: &str, path: Option<&Path>) -> Result<MediaCheck> {
    let m = find(ws, media)?;
    let at = path.map(Path::to_path_buf).unwrap_or_else(|| std::path::PathBuf::from(&m.path));
    let now = ws.now()?;
    if !at.join("format.json").is_file() {
        ws.db
            .execute("UPDATE media SET last_checked = ?1, last_outcome = ?2 WHERE media_id = ?3", params![now.format(), UNREACHABLE, m.media_id])
            .map_err(sql)?;
        ws.event("media.checked", "-", &m.media_id, UNREACHABLE, serde_json::json!({"collection": m.collection}))?;
        return Ok(MediaCheck {
            media: find(ws, &m.media_id)?,
            outcome: UNREACHABLE.into(),
            objects_checked: 0,
            missing: 0,
            corrupt: 0,
            next_step: "The medium was not found at this path: its state is unknown, not lost. Mount it and verify again (--path if it is mounted elsewhere)."
                .into(),
        });
    }
    let trust = crate::release::own_trust(ws, &m.collection, false)?;
    let report = verify_bundle(&at, &trust, &VerifyOptions { now: Some(now), skip_object_digests: false });
    let outcome = match report.outcome {
        Outcome::Valid => "valid",
        Outcome::Incomplete | Outcome::Partial => "incomplete",
        Outcome::Invalid => "invalid",
    };
    let wrong_release = report.active_release.as_ref().is_some_and(|r| r.sequence != m.sequence && r.sequence < m.sequence);
    let valid = outcome == "valid" && !wrong_release;
    ws.db
        .execute(
            "UPDATE media SET last_checked = ?1, last_outcome = ?2, last_verified = CASE WHEN ?3 THEN ?1 ELSE last_verified END, path = CASE WHEN ?3 THEN ?4 ELSE path END, lost = CASE WHEN ?3 THEN NULL ELSE lost END, lost_reason = CASE WHEN ?3 THEN NULL ELSE lost_reason END WHERE media_id = ?5",
            params![now.format(), if wrong_release { "invalid" } else { outcome }, valid, at.display().to_string(), m.media_id],
        )
        .map_err(sql)?;
    if valid && m.lost.is_some() {
        ws.event("media.found", "-", &m.media_id, "ok", serde_json::json!({"collection": m.collection}))?;
    }
    ws.event(
        "media.checked",
        "-",
        &m.media_id,
        outcome,
        serde_json::json!({"collection": m.collection, "objects": report.counts.objects_valid, "missing": report.missing.len(), "corrupt": report.corrupt.len()}),
    )?;
    let next_step = if valid {
        "Every file matches its checksum. Keep the medium offline until its next due date.".to_owned()
    } else {
        format!("The copy is damaged or incomplete. Write a fresh copy (4eve export --collection {}) and keep this one as evidence.", m.collection)
    };
    Ok(MediaCheck {
        media: find(ws, &m.media_id)?,
        outcome: if wrong_release { "invalid".into() } else { outcome.into() },
        objects_checked: report.counts.objects_valid,
        missing: report.missing.len() as u64,
        corrupt: report.corrupt.len() as u64,
        next_step,
    })
}

/// Record a documented determination that a medium is lost (curators of its collection or
/// operators). It stops counting as a copy; finding and verifying it again reverses this.
pub fn declare_lost(ws: &mut Workspace, media: &str, actor: &str, reason_code: &str) -> Result<MediaView> {
    let m = find(ws, media)?;
    let col = load_collection(ws, &m.collection)?;
    authorize(ws, actor, Capability::RepairCustody, Some(&col))?;
    if reason_code.is_empty() || !reason_code.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') {
        return Err(Error::new(Code::Usage, "reason codes are UPPER_SNAKE_CASE, e.g. MEDIA_DESTROYED; do not include personal data"));
    }
    let now = ws.now()?.format();
    ws.db.execute("UPDATE media SET lost = ?1, lost_reason = ?2 WHERE media_id = ?3", params![now, reason_code, m.media_id]).map_err(sql)?;
    ws.event("media.lost", actor, &m.media_id, "ok", serde_json::json!({"collection": m.collection, "reason_code": reason_code}))?;
    find(ws, &m.media_id)
}
