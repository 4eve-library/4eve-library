//! Rights cases: correction requests, rights and privacy concerns, legal orders and expiry
//! renewals, each with a reasoned decision, at most one review (appeal) decided by a different
//! reviewer, partner notifications and acknowledgments, and erasure of private data after
//! closure.
//!
//! Case data is private workspace state. It never enters bundles, exports, audit events or
//! public API responses, with one exception: the public reason of each decision, which the
//! reporter can read with the tracking token from their report. Interim restrictions and
//! withdrawals apply at once to serving, search and exports; reinstatement is possible only
//! through a review decided by a second reviewer and is published by a new signed release.

use crate::access::{Capability, authorize};
use crate::identity::{CollectionRow, load_collection};
use crate::review::{ItemRow, correct_item, load_items, withdraw_item};
use crate::workspace::{Workspace, sql};
use four_eve_core::bundle::Catalog;
use four_eve_core::digest::{Sha256Digest, hash_file};
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::ids::{prefix, random_id, validate_slug};
use four_eve_core::model::{ReleaseDoc, WorkRecord, check_schema};
use four_eve_core::strict_json::{self, Limits};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const KINDS: &[&str] = &["correction", "rights", "privacy", "order", "expiry"];
pub const OUTCOMES: &[&str] = &["upheld", "partially-upheld", "rejected"];
pub const ACTIONS: &[&str] = &["none", "withdraw", "correct", "reinstate"];
pub const REPORT_SCHEMA: &str = "4eve.case-report/1";
const REDACTED: &str = "[redacted]";

pub struct OpenCase<'a> {
    pub collection: &'a str,
    pub target: &'a str,
    pub kind: &'a str,
    /// Private description of the concern.
    pub summary: &'a str,
    /// Private contact or reference of the reporter; erased by [`redact_case`].
    pub reporter: Option<&'a str>,
    /// Private evidence files, copied into `state/cases/<case>/` (never exported).
    pub evidence: &'a [PathBuf],
    /// Restrict the target at once (every action denied) while the case is open.
    pub interim: bool,
    /// The reporter's tracking token, when the case comes from a report file.
    pub token: Option<&'a str>,
}

pub struct Decide<'a> {
    pub outcome: &'a str,
    pub action: &'a str,
    /// Public reason: shown to the reporter. Must not contain personal data.
    pub reason: &'a str,
    /// Private note for the case file.
    pub note: Option<&'a str>,
    pub field: Option<&'a str>,
    pub value: Option<&'a str>,
    /// Public correction summary (action `correct`).
    pub summary: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseEntry {
    pub seq: u64,
    pub at: String,
    pub actor: String,
    pub kind: String,
    pub detail: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseView {
    pub case_id: String,
    pub collection: String,
    pub target: String,
    /// `edition`, `work` or `artifact`.
    pub target_kind: String,
    pub target_title: String,
    pub kind: String,
    /// `open`, `decided`, `appealed` or `closed`.
    pub state: String,
    pub summary: String,
    pub reporter: Option<String>,
    pub tracking: bool,
    pub opened_by: String,
    pub opened: String,
    pub updated: String,
    pub redacted: Option<String>,
    /// `disputed` while an interim restriction of this case is active.
    pub restriction: Option<String>,
    pub reviewed: bool,
    pub pending_acknowledgments: Vec<String>,
    pub entries: Vec<CaseEntry>,
}

/// What a reporter may see with their tracking token: no private data.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicCaseStatus {
    pub case_id: String,
    pub kind: String,
    pub state: String,
    pub opened: String,
    pub decisions: Vec<PublicDecision>,
    pub review_requested: bool,
    pub review_possible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicDecision {
    /// `decision` or `review`.
    pub stage: String,
    pub outcome: String,
    pub action: String,
    pub reason: String,
    pub decided: String,
}

/// Restrictions in force for a collection before they reach a signed release.
#[derive(Debug, Clone, Default)]
pub struct ActiveRestrictions {
    pub withdrawn: BTreeSet<String>,
    /// Target → case id.
    pub disputed: BTreeMap<String, String>,
}

/// A reader's report or review request (`4eve.case-report/1`), produced by the web reader.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CaseReport {
    pub schema: String,
    /// `report` (open a case) or `review` (request review of a decision).
    pub request: String,
    pub token: String,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub collection_id: Option<String>,
    #[serde(default)]
    pub edition_id: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub evidence: Option<String>,
    #[serde(default)]
    pub contact: Option<String>,
    #[serde(default)]
    pub case_id: Option<String>,
    #[serde(default)]
    pub grounds: Option<String>,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(Code::CaseReportInvalid, message)
}

fn bounded(label: &str, text: &str, max: usize) -> Result<String> {
    let t = text.trim();
    if t.is_empty() {
        return Err(Error::new(Code::Usage, format!("{label} must not be empty")));
    }
    if t.chars().count() > max {
        return Err(Error::new(Code::Usage, format!("{label} is longer than {max} characters")));
    }
    Ok(t.to_owned())
}

fn token_hash(token: &str) -> Result<String> {
    let ok = (26..=128).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !ok {
        return Err(invalid("the tracking token must be 26 to 128 letters, digits, '-' or '_'"));
    }
    Ok(Sha256Digest::of_bytes(token.as_bytes()).hex().to_owned())
}

/// Parse and check a report file. Unknown fields are ignored.
pub fn parse_report(bytes: &[u8]) -> Result<CaseReport> {
    let report: CaseReport = strict_json::parse_typed(bytes, &Limits::DOCUMENT).map_err(|e| invalid(format!("unreadable report: {}", e.message)))?;
    check_schema(&report.schema, REPORT_SCHEMA).map_err(|e| invalid(e.message))?;
    token_hash(&report.token)?;
    match report.request.as_str() {
        "report" => {
            if report.collection_id.is_none() || report.edition_id.is_none() || report.description.as_deref().is_none_or(|d| d.trim().is_empty()) {
                return Err(invalid("a report needs collection_id, edition_id and a description"));
            }
            if !report.kind.as_deref().is_some_and(|k| KINDS.contains(&k)) {
                return Err(invalid(format!("a report needs a kind: {}", KINDS.join(", "))));
            }
        }
        "review" => {
            if report.grounds.as_deref().is_none_or(|g| g.trim().is_empty()) {
                return Err(invalid("a review request needs grounds"));
            }
        }
        other => return Err(invalid(format!("unknown request {other:?}; expected report or review"))),
    }
    Ok(report)
}

struct Target {
    kind: &'static str,
    title: String,
    editions: Vec<ItemRow>,
}

fn resolve_target(ws: &Workspace, col: &CollectionRow, target: &str) -> Result<Target> {
    let items = load_items(ws, &col.slug, &[])?;
    if let Some(i) = items.iter().position(|i| i.edition.id == target) {
        let mut items = items;
        let row = items.swap_remove(i);
        return Ok(Target { kind: "edition", title: row.edition.title.clone(), editions: vec![row] });
    }
    let of_work: Vec<ItemRow> = items.iter().filter(|i| i.edition.work_id == target).cloned().collect();
    if !of_work.is_empty() {
        let title: Option<String> = ws
            .db
            .query_row("SELECT record FROM works WHERE collection = ?1 AND work_id = ?2", params![col.slug, target], |r| r.get(0))
            .optional()
            .map_err(sql)?;
        let title = title.and_then(|t| serde_json::from_str::<WorkRecord>(&t).ok()).and_then(|w| w.titles.first().map(|t| t.value.clone())).unwrap_or_default();
        return Ok(Target { kind: "work", title, editions: of_work });
    }
    if let Some(row) = items.into_iter().find(|i| i.artifacts.iter().any(|a| a.id == target)) {
        let label = row.artifacts.iter().find(|a| a.id == target).and_then(|a| a.label.clone()).unwrap_or_default();
        return Ok(Target { kind: "artifact", title: format!("{label} — {}", row.edition.title), editions: vec![row] });
    }
    Err(Error::new(Code::NotFound, format!("{target} is not an edition, work or file of {}", col.slug)))
}

struct CaseRow {
    case_id: String,
    collection: String,
    target: String,
    kind: String,
    state: String,
    summary: String,
    reporter: Option<String>,
    token_sha256: Option<String>,
    opened_by: String,
    opened: String,
    updated: String,
    redacted: Option<String>,
}

const CASE_COLUMNS: &str = "case_id, collection, target, kind, state, summary, reporter, token_sha256, opened_by, opened, updated, redacted";

fn case_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CaseRow> {
    Ok(CaseRow {
        case_id: r.get(0)?,
        collection: r.get(1)?,
        target: r.get(2)?,
        kind: r.get(3)?,
        state: r.get(4)?,
        summary: r.get(5)?,
        reporter: r.get(6)?,
        token_sha256: r.get(7)?,
        opened_by: r.get(8)?,
        opened: r.get(9)?,
        updated: r.get(10)?,
        redacted: r.get(11)?,
    })
}

fn load_row(ws: &Workspace, case_id: &str) -> Result<CaseRow> {
    ws.db
        .query_row(&format!("SELECT {CASE_COLUMNS} FROM cases WHERE case_id = ?1"), params![case_id], case_row)
        .optional()
        .map_err(sql)?
        .ok_or_else(|| Error::new(Code::NotFound, format!("no case {case_id}")))
}

fn entries(ws: &Workspace, case_id: &str) -> Result<Vec<CaseEntry>> {
    let mut stmt = ws.db.prepare("SELECT seq, at, actor, kind, detail FROM case_entries WHERE case_id = ?1 ORDER BY seq").map_err(sql)?;
    let rows = stmt
        .query_map(params![case_id], |r| {
            Ok(CaseEntry {
                seq: r.get::<_, i64>(0)? as u64,
                at: r.get(1)?,
                actor: r.get(2)?,
                kind: r.get(3)?,
                detail: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
            })
        })
        .map_err(sql)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)
}

fn add_entry(ws: &Workspace, case_id: &str, actor: &str, kind: &str, detail: serde_json::Value, at: &str) -> Result<()> {
    let seq: i64 = ws.db.query_row("SELECT coalesce(max(seq), 0) + 1 FROM case_entries WHERE case_id = ?1", params![case_id], |r| r.get(0)).map_err(sql)?;
    ws.db
        .execute(
            "INSERT INTO case_entries(case_id, seq, at, actor, kind, detail) VALUES (?1,?2,?3,?4,?5,?6)",
            params![case_id, seq, at, actor, kind, detail.to_string()],
        )
        .map_err(sql)?;
    ws.db.execute("UPDATE cases SET updated = ?1 WHERE case_id = ?2", params![at, case_id]).map_err(sql)?;
    Ok(())
}

fn set_state(ws: &Workspace, case_id: &str, state: &str) -> Result<()> {
    ws.db.execute("UPDATE cases SET state = ?1 WHERE case_id = ?2", params![state, case_id]).map_err(sql)?;
    Ok(())
}

fn pending_acknowledgments(entries: &[CaseEntry]) -> Vec<String> {
    let mut pending: BTreeSet<String> = BTreeSet::new();
    for e in entries {
        let partner = e.detail["partner"].as_str().unwrap_or_default().to_owned();
        match e.kind.as_str() {
            "notification" => {
                pending.insert(partner);
            }
            "acknowledgment" => {
                pending.remove(&partner);
            }
            _ => {}
        }
    }
    pending.into_iter().collect()
}

fn decisions(entries: &[CaseEntry]) -> Vec<&CaseEntry> {
    entries.iter().filter(|e| e.kind == "decision").collect()
}

/// The full case file (private; for curators and reviewers).
pub fn load_case(ws: &Workspace, case_id: &str) -> Result<CaseView> {
    let row = load_row(ws, case_id)?;
    let col = load_collection(ws, &row.collection)?;
    let target = resolve_target(ws, &col, &row.target).map(|t| (t.kind, t.title)).unwrap_or(("unknown", String::new()));
    let list = entries(ws, case_id)?;
    let restriction: Option<String> =
        ws.db.query_row("SELECT kind FROM restrictions WHERE case_id = ?1 LIMIT 1", params![case_id], |r| r.get(0)).optional().map_err(sql)?;
    Ok(CaseView {
        case_id: row.case_id,
        collection: row.collection,
        target: row.target,
        target_kind: target.0.into(),
        target_title: target.1,
        kind: row.kind,
        state: row.state,
        summary: row.summary,
        reporter: row.reporter,
        tracking: row.token_sha256.is_some(),
        opened_by: row.opened_by,
        opened: row.opened,
        updated: row.updated,
        redacted: row.redacted,
        restriction,
        reviewed: decisions(&list).iter().any(|d| d.detail["stage"] == "review"),
        pending_acknowledgments: pending_acknowledgments(&list),
        entries: list,
    })
}

pub fn list_cases(ws: &Workspace, collection: &str, states: &[String]) -> Result<Vec<CaseView>> {
    let col = load_collection(ws, collection)?;
    let mut stmt = ws.db.prepare("SELECT case_id, state FROM cases WHERE collection = ?1 ORDER BY opened, case_id").map_err(sql)?;
    let rows: Vec<(String, String)> =
        stmt.query_map(params![col.slug], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    rows.into_iter().filter(|(_, s)| states.is_empty() || states.contains(s)).map(|(id, _)| load_case(ws, &id)).collect()
}

/// Open a case on behalf of a reporter (a curator or an assigned reviewer of the collection).
pub fn open_case(ws: &mut Workspace, spec: &OpenCase<'_>, actor: &str) -> Result<CaseView> {
    let _lease = ws.lease("case")?;
    let col = load_collection(ws, spec.collection)?;
    authorize(ws, actor, Capability::OpenCase, Some(&col))?;
    if !KINDS.contains(&spec.kind) {
        return Err(Error::new(Code::Usage, format!("unknown case kind {:?}; use {}", spec.kind, KINDS.join(", "))));
    }
    let summary = bounded("the case summary", spec.summary, 8000)?;
    let reporter = spec.reporter.map(|r| bounded("the reporter reference", r, 500)).transpose()?;
    let target = resolve_target(ws, &col, spec.target)?;
    let token = match spec.token {
        Some(t) => {
            let hash = token_hash(t)?;
            let existing: Option<String> =
                ws.db.query_row("SELECT case_id FROM cases WHERE token_sha256 = ?1", params![hash], |r| r.get(0)).optional().map_err(sql)?;
            if let Some(existing) = existing {
                return Err(invalid(format!("this report is already registered as case {existing}")));
            }
            Some(hash)
        }
        None => None,
    };
    let case_id = random_id(prefix::CASE)?;
    let now = ws.now()?.format();
    ws.db
        .execute(
            &format!("INSERT INTO cases({CASE_COLUMNS}) VALUES (?1,?2,?3,?4,'open',?5,?6,?7,?8,?9,?9,NULL)"),
            params![case_id, col.slug, spec.target, spec.kind, summary, reporter, token, actor, now],
        )
        .map_err(sql)?;
    add_entry(
        ws,
        &case_id,
        actor,
        "opened",
        serde_json::json!({"kind": spec.kind, "target": spec.target, "target_kind": target.kind, "interim": spec.interim}),
        &now,
    )?;
    if !spec.evidence.is_empty() {
        let dir = case_dir(ws, &case_id);
        for path in spec.evidence {
            let (digest, bytes) = hash_file(path).map_err(|e| Error::io(path.display(), &e))?;
            let dest = dir.join(digest.hex());
            if !dest.exists() {
                crate::release::copy_any(path, &dest)?;
            }
            let label = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            add_entry(ws, &case_id, actor, "evidence", serde_json::json!({"sha256": digest, "bytes": bytes, "label": label}), &now)?;
        }
    }
    if spec.interim {
        restrict(ws, &col, &case_id, spec.target, &now)?;
        add_entry(ws, &case_id, actor, "restriction", serde_json::json!({"kind": "disputed", "target": spec.target}), &now)?;
    }
    ws.event(
        "case.opened",
        actor,
        &case_id,
        "ok",
        serde_json::json!({"collection": col.collection_id, "kind": spec.kind, "target": spec.target, "interim": spec.interim, "from_report": spec.token.is_some()}),
    )?;
    load_case(ws, &case_id)
}

fn case_dir(ws: &Workspace, case_id: &str) -> PathBuf {
    ws.root.join("state").join("cases").join(case_id)
}

fn restrict(ws: &Workspace, col: &CollectionRow, case_id: &str, target: &str, at: &str) -> Result<()> {
    ws.db
        .execute(
            "INSERT OR REPLACE INTO restrictions(collection, target, kind, case_id, since) VALUES (?1,?2,'disputed',?3,?4)",
            params![col.slug, target, case_id, at],
        )
        .map_err(sql)?;
    Ok(())
}

fn withdrawal_reason(kind: &str) -> &'static str {
    match kind {
        "rights" => "RIGHTS_COMPLAINT_UPHELD",
        "privacy" => "PRIVACY_COMPLAINT_UPHELD",
        "order" => "LEGAL_ORDER",
        "expiry" => "RIGHTS_EXPIRED",
        _ => "PUBLISHED_IN_ERROR",
    }
}

/// Record a reasoned decision. The first decision is made by an assigned reviewer (not the
/// opener, under separation of duties); a review is decided by a different reviewer than the
/// first decision. Any decision ends the case's interim restriction.
pub fn decide_case(ws: &mut Workspace, case_id: &str, d: &Decide<'_>, actor: &str) -> Result<CaseView> {
    let _lease = ws.lease("case")?;
    let row = load_row(ws, case_id)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, actor, Capability::DecideCase, Some(&col))?;
    let list = entries(ws, case_id)?;
    let stage = match row.state.as_str() {
        "open" => "decision",
        "appealed" => "review",
        other => return Err(Error::new(Code::InvalidState, format!("case {case_id} is {other}; only open or appealed cases can be decided"))),
    };
    if !OUTCOMES.contains(&d.outcome) {
        return Err(Error::new(Code::Usage, format!("unknown outcome {:?}; use {}", d.outcome, OUTCOMES.join(", "))));
    }
    if !ACTIONS.contains(&d.action) {
        return Err(Error::new(Code::Usage, format!("unknown action {:?}; use {}", d.action, ACTIONS.join(", "))));
    }
    if d.outcome == "rejected" && d.action != "none" && d.action != "reinstate" {
        return Err(Error::new(Code::Usage, "a rejected request takes no action"));
    }
    let reason = bounded("the public reason", d.reason, 4000)?;
    let note = d.note.map(|n| bounded("the private note", n, 8000)).transpose()?;
    let first = decisions(&list).into_iter().next().cloned();
    match stage {
        "decision" if col.separation_of_duties && row.opened_by == actor => {
            return Err(Error::new(Code::SeparationOfDutiesRequired, "the person who opened a case cannot decide it in this collection"));
        }
        "review" if first.as_ref().is_some_and(|f| f.actor == actor) => {
            return Err(Error::new(Code::SeparationOfDutiesRequired, "a review is decided by a different reviewer than the first decision"));
        }
        _ => {}
    }
    let target = resolve_target(ws, &col, &row.target)?;
    let now = ws.now()?.format();
    let edition = || -> Result<&ItemRow> {
        match (target.kind, target.editions.first()) {
            ("edition", Some(e)) => Ok(e),
            _ => Err(Error::new(Code::Usage, format!("action {} needs a case about one edition; this case is about a {}", d.action, target.kind))),
        }
    };
    let mut detail = serde_json::json!({"stage": stage, "outcome": d.outcome, "action": d.action, "reason": reason});
    if let Some(note) = &note {
        detail["note"] = serde_json::json!(note);
    }
    // Validate the action completely before changing anything.
    match d.action {
        "withdraw" => {
            let e = edition()?;
            if !["approved", "published", "held"].contains(&e.state.as_str()) {
                return Err(Error::new(Code::InvalidState, format!("cannot withdraw an item in state {}", e.state)));
            }
        }
        "correct" => {
            edition()?;
            if d.field.is_none() || d.value.is_none() || d.summary.is_none() {
                return Err(Error::new(Code::Usage, "action correct needs --field, --value and a public --summary"));
            }
        }
        "reinstate" => {
            let e = edition()?;
            let withdrew = first.as_ref().is_some_and(|f| f.detail["action"] == "withdraw");
            if stage != "review" || !withdrew || e.state != "withdrawn" {
                return Err(Error::new(
                    Code::InvalidState,
                    "reinstatement is possible only in a review of a decision that withdrew this edition, while it is still withdrawn",
                ));
            }
        }
        _ => {}
    }
    match d.action {
        "withdraw" => {
            withdraw_item(ws, edition()?, withdrawal_reason(&row.kind), actor)?;
            detail["reason_code"] = serde_json::json!(withdrawal_reason(&row.kind));
        }
        "correct" => {
            let (field, value, summary) = (d.field.unwrap_or_default(), d.value.unwrap_or_default(), d.summary.unwrap_or_default());
            let correction = correct_item(ws, edition()?, field, value, summary, actor)?;
            detail["field"] = serde_json::json!(field);
            detail["summary"] = serde_json::json!(summary);
            detail["correction_id"] = serde_json::json!(correction);
        }
        "reinstate" => {
            let e = edition()?;
            ws.db.execute("DELETE FROM tombstones WHERE collection = ?1 AND target = ?2", params![col.slug, e.edition.id]).map_err(sql)?;
            ws.db.execute("UPDATE items SET state = 'approved', updated = ?1 WHERE item_id = ?2", params![now, e.item_id]).map_err(sql)?;
            ws.event("item.reinstated", actor, &e.edition.id, "ok", serde_json::json!({"case": case_id}))?;
        }
        _ => {}
    }
    ws.db.execute("DELETE FROM restrictions WHERE case_id = ?1", params![case_id]).map_err(sql)?;
    add_entry(ws, case_id, actor, "decision", detail, &now)?;
    set_state(ws, case_id, "decided")?;
    ws.event("case.decided", actor, case_id, d.outcome, serde_json::json!({"stage": stage, "action": d.action}))?;
    load_case(ws, case_id)
}

/// Record a request for review of the first decision (once per case). `token`, when given,
/// must be the reporter's tracking token.
pub fn appeal_case(ws: &mut Workspace, case_id: &str, grounds: &str, interim: bool, token: Option<&str>, actor: &str) -> Result<CaseView> {
    let _lease = ws.lease("case")?;
    let row = load_row(ws, case_id)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, actor, Capability::ManageCase, Some(&col))?;
    let list = entries(ws, case_id)?;
    if row.state != "decided" || decisions(&list).iter().any(|d| d.detail["stage"] == "review") {
        return Err(Error::new(
            Code::InvalidState,
            format!("case {case_id} is {}; a review can be requested once, after the first decision and before closure", row.state),
        ));
    }
    if let Some(t) = token {
        if row.token_sha256.as_deref() != Some(token_hash(t)?.as_str()) {
            return Err(invalid("the review request does not belong to this case"));
        }
    }
    let grounds = bounded("the grounds", grounds, 8000)?;
    let now = ws.now()?.format();
    add_entry(ws, case_id, actor, "appeal", serde_json::json!({"grounds": grounds, "from_report": token.is_some(), "interim": interim}), &now)?;
    if interim {
        let withdrawn: bool = ws
            .db
            .query_row("SELECT 1 FROM tombstones WHERE collection = ?1 AND target = ?2", params![col.slug, row.target], |_| Ok(()))
            .optional()
            .map_err(sql)?
            .is_some();
        if !withdrawn {
            restrict(ws, &col, case_id, &row.target, &now)?;
            add_entry(ws, case_id, actor, "restriction", serde_json::json!({"kind": "disputed", "target": row.target}), &now)?;
        }
    }
    set_state(ws, case_id, "appealed")?;
    ws.event("case.appealed", actor, case_id, "ok", serde_json::json!({"interim": interim}))?;
    load_case(ws, case_id)
}

/// Find the case a reporter's token belongs to.
pub fn case_for_token(ws: &Workspace, token: &str) -> Result<String> {
    let hash = token_hash(token)?;
    ws.db
        .query_row("SELECT case_id FROM cases WHERE token_sha256 = ?1", params![hash], |r| r.get(0))
        .optional()
        .map_err(sql)?
        .ok_or_else(|| Error::new(Code::NotFound, "no case is registered for this report yet"))
}

/// Record that a participating partner (another node or operator) was notified. A partner named
/// by a pinned peer's node id acknowledges on its own: `placement check` records the
/// acknowledgment once the peer's signed inventory shows a release that carries the outcome.
pub fn notify_partner(ws: &mut Workspace, case_id: &str, partner: &str, channel: Option<&str>, actor: &str) -> Result<CaseView> {
    partner_entry(ws, case_id, partner, channel, actor, "notification")
}

/// Record a partner's acknowledgment of an earlier notification.
pub fn acknowledge(ws: &mut Workspace, case_id: &str, partner: &str, actor: &str) -> Result<CaseView> {
    partner_entry(ws, case_id, partner, None, actor, "acknowledgment")
}

fn is_node_id(partner: &str) -> bool {
    partner.strip_prefix("ed25519:").is_some_and(|h| h.len() == 32 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

fn partner_entry(ws: &mut Workspace, case_id: &str, partner: &str, channel: Option<&str>, actor: &str, kind: &str) -> Result<CaseView> {
    let _lease = ws.lease("case")?;
    let row = load_row(ws, case_id)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, actor, Capability::ManageCase, Some(&col))?;
    let peer = is_node_id(partner);
    if !peer {
        validate_slug(partner)?;
    } else if kind == "notification" && !crate::placement::list_peers(ws)?.iter().any(|p| p.node_id == partner) {
        return Err(Error::new(Code::PeerNotFound, format!("{partner} is not a pinned peer; pin its card with `4eve peer add`, or name the partner")));
    }
    if row.state == "closed" {
        return Err(Error::new(Code::InvalidState, format!("case {case_id} is closed")));
    }
    if kind == "acknowledgment" && !pending_acknowledgments(&entries(ws, case_id)?).iter().any(|p| p == partner) {
        return Err(Error::new(Code::InvalidState, format!("{partner} has no unacknowledged notification for case {case_id}")));
    }
    let mut detail = serde_json::json!({"partner": partner});
    if peer {
        detail["peer"] = serde_json::json!(true);
    }
    if let Some(c) = channel {
        detail["channel"] = serde_json::json!(bounded("the channel", c, 200)?);
    }
    let now = ws.now()?.format();
    add_entry(ws, case_id, actor, kind, detail, &now)?;
    ws.event(&format!("case.{kind}"), actor, case_id, "ok", serde_json::json!({"partner": partner}))?;
    load_case(ws, case_id)
}

/// What a case changes in the releases of its collection.
#[derive(Debug, Clone, PartialEq)]
enum Effect {
    Withdrawal(String),
    Correction { target: String, id: Option<String>, field: String, summary: String },
    Reinstatement(String),
    Restriction(String),
}

impl Effect {
    fn name(&self) -> &'static str {
        match self {
            Effect::Withdrawal(_) => "withdrawal",
            Effect::Correction { .. } => "correction",
            Effect::Reinstatement(_) => "reinstatement",
            Effect::Restriction(_) => "restriction",
        }
    }

    /// Whether a release, by its content, carries this effect.
    fn carried_by(&self, release: &ReleaseDoc, catalog: &Catalog) -> bool {
        let withdrawn = |target: &str| release.withdrawn.iter().any(|w| w.target == target);
        match self {
            Effect::Withdrawal(t) => withdrawn(t),
            Effect::Reinstatement(t) => !withdrawn(t),
            Effect::Correction { target, id, field, summary } => catalog.editions.get(target).is_some_and(|e| {
                e.corrections.iter().any(|c| match id {
                    Some(id) => &c.id == id,
                    None => &c.field == field && &c.summary == summary,
                })
            }),
            Effect::Restriction(t) => {
                !catalog.editions.contains_key(t) && !catalog.artifacts.contains_key(t) && !catalog.editions.values().any(|e| &e.work_id == t)
            }
        }
    }
}

/// How an entry changes what releases publish: `None` when it changes nothing; `Some(None)` for a
/// decision without action, which ends an interim restriction and leaves nothing to publish.
fn effect_of(target: &str, e: &CaseEntry) -> Option<Option<Effect>> {
    let d = &e.detail;
    let text = |key: &str| d[key].as_str().unwrap_or_default().to_owned();
    match e.kind.as_str() {
        "restriction" => Some(Some(Effect::Restriction(d["target"].as_str().unwrap_or(target).to_owned()))),
        "decision" => Some(match d["action"].as_str() {
            Some("withdraw") => Some(Effect::Withdrawal(target.to_owned())),
            Some("reinstate") => Some(Effect::Reinstatement(target.to_owned())),
            Some("correct") => Some(Effect::Correction {
                target: target.to_owned(),
                id: d["correction_id"].as_str().map(str::to_owned),
                field: text("field"),
                summary: text("summary"),
            }),
            _ => None,
        }),
        _ => None,
    }
}

/// Record in each case of a collection the first signed release that carries the case's current
/// effect, judged by the release's content (called by the release builder as it publishes).
pub(crate) fn record_publication(ws: &mut Workspace, slug: &str, digest: &Sha256Digest, release: &ReleaseDoc, catalog: &Catalog) -> Result<()> {
    let cases: Vec<(String, String)> = {
        let mut stmt = ws.db.prepare("SELECT case_id, target FROM cases WHERE collection = ?1 ORDER BY opened, case_id").map_err(sql)?;
        stmt.query_map(params![slug], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?
    };
    for (case_id, target) in cases {
        let list = entries(ws, &case_id)?;
        let Some((seq, Some(effect))) = list.iter().filter_map(|e| effect_of(&target, e).map(|effect| (e.seq, effect))).next_back() else { continue };
        if list.iter().any(|e| e.kind == "published" && e.detail["entry"].as_u64() == Some(seq)) || !effect.carried_by(release, catalog) {
            continue;
        }
        let now = ws.now()?.format();
        let detail = serde_json::json!({"entry": seq, "effect": effect.name(), "release": {"sequence": release.sequence, "sha256": digest.hex()}});
        add_entry(ws, &case_id, "-", "published", detail, &now)?;
        ws.event("case.published", "-", &case_id, "ok", serde_json::json!({"sequence": release.sequence, "effect": effect.name()}))?;
    }
    Ok(())
}

/// The release a partner must hold for its signed inventory to acknowledge its latest
/// notification: the first release that carries the effect the case had when the partner was
/// notified, or a later effect of the case. A notification made when the case had nothing to
/// publish waits for the release of the next effect. `None` until such a release exists.
fn required_release(entries: &[CaseEntry], target: &str, partner: &str) -> Option<u64> {
    let notified = entries.iter().rev().find(|e| e.kind == "notification" && e.detail["partner"] == partner)?.seq;
    let current = entries.iter().filter(|e| e.seq < notified).filter_map(|e| effect_of(target, e).map(|effect| (e.seq, effect))).next_back();
    let from = match current {
        Some((seq, Some(_))) => seq,
        _ => notified,
    };
    entries
        .iter()
        .filter(|e| e.kind == "published" && e.detail["entry"].as_u64().is_some_and(|s| s >= from))
        .filter_map(|e| e.detail["release"]["sequence"].as_u64())
        .min()
}

/// Enter the acknowledgments a peer's verified signed inventory proves: for each open or decided
/// case with an unacknowledged notification to the peer, the peer holds a release this workspace
/// published (same sequence and digest) at or after the one that carries the case's outcome.
/// Returns the cases acknowledged.
pub fn acknowledge_from_inventory(ws: &mut Workspace, node_id: &str, inventory: &crate::placement::Inventory) -> Result<Vec<String>> {
    let _lease = ws.lease("case")?;
    let mut acknowledged = Vec::new();
    for held in &inventory.collections {
        let slug: Option<String> =
            ws.db.query_row("SELECT slug FROM collections WHERE collection_id = ?1", params![held.collection_id], |r| r.get(0)).optional().map_err(sql)?;
        let Some(slug) = slug else { continue };
        let ours: Option<String> = ws
            .db
            .query_row("SELECT sha256 FROM releases WHERE collection = ?1 AND sequence = ?2", params![slug, held.active_release.sequence as i64], |r| r.get(0))
            .optional()
            .map_err(sql)?;
        if ours.as_deref() != Some(held.active_release.sha256.hex()) {
            continue;
        }
        let cases: Vec<(String, String)> = {
            let mut stmt =
                ws.db.prepare("SELECT case_id, target FROM cases WHERE collection = ?1 AND state != 'closed' ORDER BY opened, case_id").map_err(sql)?;
            stmt.query_map(params![slug], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?
        };
        for (case_id, target) in cases {
            let list = entries(ws, &case_id)?;
            if !pending_acknowledgments(&list).iter().any(|p| p == node_id) {
                continue;
            }
            if required_release(&list, &target, node_id).is_none_or(|required| held.active_release.sequence < required) {
                continue;
            }
            let now = ws.now()?.format();
            let detail =
                serde_json::json!({"partner": node_id, "peer": true, "automatic": true, "release": held.active_release, "inventory": inventory.generated});
            add_entry(ws, &case_id, "-", "acknowledgment", detail, &now)?;
            ws.event(
                "case.acknowledgment",
                "-",
                &case_id,
                "ok",
                serde_json::json!({"partner": node_id, "automatic": true, "sequence": held.active_release.sequence}),
            )?;
            acknowledged.push(case_id);
        }
    }
    Ok(acknowledged)
}

/// Close a decided case. Unacknowledged partner notifications are recorded, not hidden.
pub fn close_case(ws: &mut Workspace, case_id: &str, actor: &str) -> Result<CaseView> {
    let _lease = ws.lease("case")?;
    let row = load_row(ws, case_id)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, actor, Capability::ManageCase, Some(&col))?;
    if row.state != "decided" {
        return Err(Error::new(Code::InvalidState, format!("case {case_id} is {}; only decided cases can be closed", row.state)));
    }
    let pending = pending_acknowledgments(&entries(ws, case_id)?);
    let now = ws.now()?.format();
    add_entry(ws, case_id, actor, "closed", serde_json::json!({"unacknowledged": pending}), &now)?;
    set_state(ws, case_id, "closed")?;
    ws.event("case.closed", actor, case_id, if pending.is_empty() { "ok" } else { "unacknowledged" }, serde_json::json!({"unacknowledged": pending.len()}))?;
    load_case(ws, case_id)
}

/// Erase the private parts of a closed case: summary, reporter reference, evidence files,
/// evidence labels, appeal grounds and private notes. Public reasons and the outcome remain.
pub fn redact_case(ws: &mut Workspace, case_id: &str, actor: &str) -> Result<CaseView> {
    let _lease = ws.lease("case")?;
    let row = load_row(ws, case_id)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, actor, Capability::ManageCase, Some(&col))?;
    if row.state != "closed" {
        return Err(Error::new(Code::InvalidState, "close the case before erasing its private data"));
    }
    let now = ws.now()?.format();
    for mut e in entries(ws, case_id)? {
        let obj = e.detail.as_object_mut();
        let Some(obj) = obj else { continue };
        let mut changed = false;
        for key in ["label", "grounds", "note", "channel"] {
            if obj.contains_key(key) {
                obj.insert(key.into(), serde_json::json!(REDACTED));
                changed = true;
            }
        }
        if changed {
            ws.db
                .execute("UPDATE case_entries SET detail = ?1 WHERE case_id = ?2 AND seq = ?3", params![e.detail.to_string(), case_id, e.seq as i64])
                .map_err(sql)?;
        }
    }
    ws.db.execute("UPDATE cases SET summary = ?1, reporter = NULL, redacted = ?2 WHERE case_id = ?3", params![REDACTED, now, case_id]).map_err(sql)?;
    let dir = case_dir(ws, case_id);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| Error::io(dir.display(), &e))?;
    }
    add_entry(ws, case_id, actor, "redaction", serde_json::json!({}), &now)?;
    ws.event("case.redacted", actor, case_id, "ok", serde_json::json!({}))?;
    load_case(ws, case_id)
}

/// The public view of a case for its reporter, found by the tracking token.
pub fn public_status(ws: &Workspace, token: &str) -> Result<PublicCaseStatus> {
    let case_id = case_for_token(ws, token)?;
    let row = load_row(ws, &case_id)?;
    let list = entries(ws, &case_id)?;
    let decided: Vec<PublicDecision> = decisions(&list)
        .into_iter()
        .map(|e| PublicDecision {
            stage: e.detail["stage"].as_str().unwrap_or_default().into(),
            outcome: e.detail["outcome"].as_str().unwrap_or_default().into(),
            action: e.detail["action"].as_str().unwrap_or_default().into(),
            reason: e.detail["reason"].as_str().unwrap_or_default().into(),
            decided: e.at.clone(),
        })
        .collect();
    let review_requested = list.iter().any(|e| e.kind == "appeal");
    Ok(PublicCaseStatus {
        review_possible: row.state == "decided" && !review_requested,
        case_id,
        kind: row.kind,
        state: row.state,
        opened: row.opened,
        decisions: decided,
        review_requested,
    })
}

/// Withdrawals and interim restrictions in force for a collection (bulk, for serving).
pub fn active_restrictions(ws: &Workspace, collection: &str) -> Result<ActiveRestrictions> {
    let col = load_collection(ws, collection)?;
    let mut out = ActiveRestrictions::default();
    let mut stmt = ws.db.prepare("SELECT target FROM tombstones WHERE collection = ?1").map_err(sql)?;
    out.withdrawn = stmt.query_map(params![col.slug], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    let mut stmt = ws.db.prepare("SELECT target, case_id FROM restrictions WHERE collection = ?1").map_err(sql)?;
    out.disputed = stmt.query_map(params![col.slug], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    Ok(out)
}

/// Withdrawals and restrictions recorded after the latest release, which its bytes still
/// contain. Exports must wait until a new release publishes them.
pub fn unpublished_restrictions(ws: &Workspace, collection: &str) -> Result<Vec<String>> {
    let col = load_collection(ws, collection)?;
    let latest: Option<i64> =
        ws.db.query_row("SELECT max(sequence) FROM releases WHERE collection = ?1", params![col.slug], |r| r.get(0)).optional().map_err(sql)?.flatten();
    let Some(sequence) = latest else { return Ok(vec![]) };
    let mut out = Vec::new();
    let mut stmt = ws.db.prepare("SELECT target FROM tombstones WHERE collection = ?1 AND since_sequence > ?2 ORDER BY target").map_err(sql)?;
    let rows: Vec<String> = stmt.query_map(params![col.slug, sequence], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    out.extend(rows.into_iter().map(|t| format!("withdrawal of {t}")));
    let mut stmt = ws.db.prepare("SELECT target, case_id FROM restrictions WHERE collection = ?1 AND published IS NULL ORDER BY target").map_err(sql)?;
    let rows: Vec<(String, String)> =
        stmt.query_map(params![col.slug], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    out.extend(rows.into_iter().map(|(t, c)| format!("interim restriction of {t} (case {c})")));
    Ok(out)
}

/// Mark the restrictions in force as applied by release `sequence` (called by the release builder).
pub(crate) fn mark_restrictions_published(ws: &Workspace, slug: &str, sequence: u64) -> Result<()> {
    ws.db.execute("UPDATE restrictions SET published = ?1 WHERE collection = ?2 AND published IS NULL", params![sequence as i64, slug]).map_err(sql)?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpiringGrant {
    pub collection: String,
    pub edition_id: String,
    pub title: String,
    pub state: String,
    pub actions: Vec<String>,
    pub audience: String,
    pub valid_until: String,
    /// `expired` or `expiring`.
    pub status: String,
}

/// Grants that expired or expire within `within_days`, soonest first, so curators can renew
/// permissions or plan their removal. Expired grants already deny their actions.
pub fn expiring_rights(ws: &Workspace, collection: Option<&str>, within_days: u32) -> Result<Vec<ExpiringGrant>> {
    let now = ws.now()?;
    let horizon = now.plus_days(i64::from(within_days));
    let slugs: Vec<String> = match collection {
        Some(c) => vec![load_collection(ws, c)?.slug],
        None => crate::identity::list_collections(ws)?.into_iter().map(|c| c.slug).collect(),
    };
    let mut out = Vec::new();
    for slug in slugs {
        for item in load_items(ws, &slug, &["approved", "published", "held"])? {
            for grant in &item.rights.grants {
                let Some(until) = grant.valid_until else { continue };
                if until > horizon {
                    continue;
                }
                out.push(ExpiringGrant {
                    collection: slug.clone(),
                    edition_id: item.edition.id.clone(),
                    title: item.edition.title.clone(),
                    state: item.state.clone(),
                    actions: grant.actions.clone(),
                    audience: grant.audience.clone(),
                    valid_until: until.format(),
                    status: if until < now { "expired" } else { "expiring" }.into(),
                });
            }
        }
    }
    out.sort_by(|a, b| a.valid_until.cmp(&b.valid_until).then(a.edition_id.cmp(&b.edition_id)));
    Ok(out)
}

/// Read a report file from disk.
pub fn read_report(path: &Path) -> Result<CaseReport> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path.display(), &e))?;
    parse_report(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::{Inventory, InventoryEntry};
    use crate::workspace::Deployment;
    use four_eve_core::clock::{FixedClock, Timestamp};
    use four_eve_core::model::ReleaseRef;
    use serde_json::json;

    const PEER: &str = "ed25519:0123456789abcdef0123456789abcdef";
    const T0: i64 = 1_790_000_000;

    fn entry(seq: u64, kind: &str, detail: serde_json::Value) -> CaseEntry {
        CaseEntry { seq, at: "2026-09-21T10:00:00Z".into(), actor: "-".into(), kind: kind.into(), detail }
    }
    fn decision(seq: u64, action: &str) -> CaseEntry {
        entry(seq, "decision", json!({"stage": "decision", "outcome": "upheld", "action": action, "reason": "r"}))
    }
    fn notification(seq: u64) -> CaseEntry {
        entry(seq, "notification", json!({"partner": PEER, "peer": true}))
    }
    fn published(seq: u64, of: u64, release: u64) -> CaseEntry {
        entry(seq, "published", json!({"entry": of, "effect": "withdrawal", "release": {"sequence": release, "sha256": "00"}}))
    }

    #[test]
    fn a_notification_waits_for_the_release_that_carries_what_it_announced() {
        let mut list = vec![entry(1, "opened", json!({})), decision(2, "withdraw"), notification(3)];
        assert_eq!(required_release(&list, "edn_x", PEER), None, "no release carries the withdrawal yet");
        list.push(published(4, 2, 2));
        assert_eq!(required_release(&list, "edn_x", PEER), Some(2));
        assert_eq!(required_release(&list, "edn_x", "ed25519:ffffffffffffffffffffffffffffffff"), None, "another partner was not notified");

        // A release that carried an earlier outcome of the case does not acknowledge a later one.
        let list = vec![
            entry(1, "restriction", json!({"kind": "disputed", "target": "edn_x"})),
            published(2, 1, 2),
            decision(3, "withdraw"),
            notification(4),
            published(5, 3, 3),
        ];
        assert_eq!(required_release(&list, "edn_x", PEER), Some(3));

        // Notified while the case had nothing to publish: the release of its next outcome.
        let list = vec![entry(1, "opened", json!({})), notification(2), decision(3, "none"), entry(4, "appeal", json!({})), decision(5, "withdraw")];
        assert_eq!(required_release(&list, "edn_x", PEER), None);
        let mut list = list;
        list.push(published(6, 5, 4));
        assert_eq!(required_release(&list, "edn_x", PEER), Some(4));
    }

    #[test]
    fn only_a_release_this_workspace_published_acknowledges_a_notification() {
        let dir = tempfile::tempdir().expect("tmp");
        let mut ws = Workspace::init(&dir.path().join("ws"), Deployment::Demo, Box::new(FixedClock(Some(Timestamp(T0))))).expect("init");
        let ours = Sha256Digest::of_bytes(b"release 2 as published here");
        ws.db
            .execute_batch(&format!(
                "INSERT INTO collections(slug, collection_id, title, languages, curators, threshold, separation_of_duties, demo, created)
                   VALUES ('demo', 'col_x', 'Demo', '[\"en\"]', '[]', 1, 0, 1, '2026-09-21T10:00:00Z');
                 INSERT INTO releases(collection, sequence, sha256, created, signer) VALUES ('demo', 2, '{}', '2026-09-21T10:00:00Z', 'curator');
                 INSERT INTO cases(case_id, collection, target, kind, state, summary, opened_by, opened, updated)
                   VALUES ('cas_x', 'demo', 'edn_x', 'rights', 'decided', 's', 'curator', '2026-09-21T10:00:00Z', '2026-09-21T10:00:00Z');",
                ours.hex()
            ))
            .expect("rows");
        for e in [decision(1, "withdraw"), notification(2), published(3, 1, 2)] {
            add_entry(&ws, "cas_x", &e.actor, &e.kind, e.detail, &e.at).expect("entry");
        }
        let holding = |sequence: u64, sha256: Sha256Digest| Inventory {
            schema: "4eve.inventory/1".into(),
            node_id: PEER.into(),
            generated: "2026-09-22T10:00:00Z".into(),
            collections: vec![InventoryEntry {
                collection_id: "col_x".into(),
                name: "demo".into(),
                active_release: ReleaseRef { sequence, sha256 },
                objects_expected: 1,
                objects_present: 1,
                bytes_present: 1,
                missing: vec![],
                missing_truncated: false,
                verified_at: None,
            }],
        };
        let forked = acknowledge_from_inventory(&mut ws, PEER, &holding(2, Sha256Digest::of_bytes(b"another release 2"))).expect("check");
        assert!(forked.is_empty(), "a release 2 this workspace never published proves nothing");
        let older = acknowledge_from_inventory(&mut ws, PEER, &holding(1, Sha256Digest::of_bytes(b"release 1"))).expect("check");
        assert!(older.is_empty(), "release 1 predates the withdrawal");
        assert_eq!(acknowledge_from_inventory(&mut ws, "ed25519:ffffffffffffffffffffffffffffffff", &holding(2, ours.clone())).expect("check").len(), 0);
        assert_eq!(acknowledge_from_inventory(&mut ws, PEER, &holding(2, ours.clone())).expect("check"), vec!["cas_x".to_owned()]);
        let case = load_case(&ws, "cas_x").expect("case");
        assert!(case.pending_acknowledgments.is_empty());
        let ack = case.entries.last().expect("entry");
        assert_eq!((ack.kind.as_str(), &ack.detail["automatic"], &ack.detail["release"]["sequence"]), ("acknowledgment", &json!(true), &json!(2)));
        assert!(acknowledge_from_inventory(&mut ws, PEER, &holding(2, ours)).expect("check").is_empty(), "acknowledged once");
    }
}
