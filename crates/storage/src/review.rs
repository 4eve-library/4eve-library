//! Review decisions, custody vault, withdrawals and the legacy importer.

use crate::access::{Capability, authorize};
use crate::identity::load_collection;
use crate::import::staged_file;
use crate::workspace::{Workspace, sql};
use four_eve_core::digest::{FileCheck, Sha256Digest, check_file};
use four_eve_core::error::{Code, Error, Finding, Result};
use four_eve_core::fsutil::copy_verified;
use four_eve_core::ids::{derived_id, prefix, random_id};
use four_eve_core::model::{ArtifactRecord, Contributor, EditionRecord, PartialDate, Review, RightsRecord, Title, WorkRecord};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewItem {
    pub item_id: String,
    pub edition_id: String,
    pub state: String,
    pub title: String,
    pub language: String,
    pub files: Vec<ReviewFile>,
    pub rights_basis: String,
    pub rights_statement: String,
    pub rights_review: String,
    pub grants: Vec<four_eve_core::model::Grant>,
    pub imported_by: String,
    pub findings: Vec<Finding>,
    pub import_id: String,
    pub updated: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewFile {
    pub label: Option<String>,
    pub media_type: String,
    pub role: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone)]
pub struct ItemRow {
    pub item_id: String,
    pub collection: String,
    pub import_id: String,
    pub edition: EditionRecord,
    pub artifacts: Vec<ArtifactRecord>,
    pub rights: RightsRecord,
    pub state: String,
    pub imported_by: String,
    pub findings: Vec<Finding>,
    pub updated: String,
}

fn parse<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| Error::new(Code::Internal, format!("stored record is unreadable: {e}")))
}

const ITEM_COLUMNS: &str = "item_id, collection, import_id, edition, artifacts, rights, state, imported_by, findings, updated";

type RawItem = (String, String, String, String, String, String, String, String, String, String);

fn raw_item(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawItem> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?))
}

fn item_row(raw: RawItem) -> Result<ItemRow> {
    let (item_id, collection, import_id, edition, artifacts, rights, state, imported_by, findings, updated) = raw;
    Ok(ItemRow {
        item_id,
        collection,
        import_id,
        edition: parse(&edition)?,
        artifacts: parse(&artifacts)?,
        rights: parse(&rights)?,
        state,
        imported_by,
        findings: parse(&findings)?,
        updated,
    })
}

pub fn load_items(ws: &Workspace, collection: &str, states: &[&str]) -> Result<Vec<ItemRow>> {
    let mut out = Vec::new();
    each_item(ws, collection, states, |item| {
        out.push(item);
        Ok(())
    })?;
    Ok(out)
}

/// Each item of a collection in one of `states` (all when empty), by edition id, read one at a
/// time, so that a caller that keeps only part of each item never holds them all.
pub fn each_item(ws: &Workspace, collection: &str, states: &[&str], mut f: impl FnMut(ItemRow) -> Result<()>) -> Result<()> {
    let mut stmt = ws.db.prepare(&format!("SELECT {ITEM_COLUMNS} FROM items WHERE collection = ?1 ORDER BY edition_id")).map_err(sql)?;
    let rows = stmt.query_map(params![collection], raw_item).map_err(sql)?;
    for row in rows {
        let raw = row.map_err(sql)?;
        if !states.is_empty() && !states.contains(&raw.6.as_str()) {
            continue;
        }
        f(item_row(raw)?)?;
    }
    Ok(())
}

/// One item by item id or edition id (a single indexed lookup).
pub fn load_item(ws: &Workspace, item_or_edition: &str) -> Result<ItemRow> {
    let mut stmt = ws
        .db
        .prepare(&format!("SELECT {ITEM_COLUMNS} FROM items WHERE item_id = ?1 UNION ALL SELECT {ITEM_COLUMNS} FROM items WHERE edition_id = ?1 LIMIT 1"))
        .map_err(sql)?;
    let raw = stmt.query_row(params![item_or_edition], raw_item).optional().map_err(sql)?;
    item_row(raw.ok_or_else(|| Error::new(Code::NotFound, format!("no staged item {item_or_edition}")))?)
}
pub fn review_list(ws: &Workspace, collection: &str, states: &[&str]) -> Result<Vec<ReviewItem>> {
    let col = load_collection(ws, collection)?;
    Ok(load_items(ws, &col.slug, states)?
        .into_iter()
        .map(|i| ReviewItem {
            item_id: i.item_id,
            edition_id: i.edition.id.clone(),
            state: i.state,
            title: i.edition.title.clone(),
            language: i.edition.language.clone(),
            files: i
                .artifacts
                .iter()
                .map(|a| ReviewFile {
                    label: a.label.clone(),
                    media_type: a.media_type.clone(),
                    role: a.role.clone(),
                    bytes: a.bytes,
                    sha256: a.sha256.hex().to_owned(),
                })
                .collect(),
            rights_basis: i.rights.basis.clone(),
            rights_statement: i.rights.statement.clone(),
            rights_review: i.rights.review.status.clone(),
            grants: i.rights.grants.clone(),
            imported_by: i.imported_by,
            findings: i.findings,
            import_id: i.import_id,
            updated: i.updated,
        })
        .collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approve,
    Reject,
    Hold,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionRecord {
    pub decision_id: String,
    pub item_id: String,
    pub edition_id: String,
    pub decision: Decision,
    pub reviewer: String,
    pub reason: String,
    pub new_state: String,
    pub at: String,
}

/// Record a reviewer decision. Approval requires the rights-reviewer role, known rights,
/// and (when configured) a reviewer different from the importer. Approved bytes move
/// into custody (the vault) with verification; nothing is published until a release.
pub fn decide(ws: &mut Workspace, item: &str, decision: Decision, reviewer: &str, reason: &str) -> Result<DecisionRecord> {
    if reason.trim().is_empty() {
        return Err(Error::new(Code::Usage, "a decision needs a reason"));
    }
    let _lease = ws.lease("review")?;
    // One transaction per decision: the item, the decision record, custody and the audit event
    // change together.
    ws.atomically(|ws| record_decision(ws, item, decision, reviewer, reason))
}

fn record_decision(ws: &mut Workspace, item: &str, decision: Decision, reviewer: &str, reason: &str) -> Result<DecisionRecord> {
    let row = load_item(ws, item)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, reviewer, Capability::DecideReview, Some(&col))?;
    let allowed_from: &[&str] = match decision {
        Decision::Approve => &["staged", "held"],
        Decision::Reject => &["staged", "held"],
        Decision::Hold => &["staged", "approved"],
    };
    if !allowed_from.contains(&row.state.as_str()) {
        return Err(Error::new(Code::InvalidState, format!("cannot {decision:?} an item in state {}", row.state)));
    }
    if col.separation_of_duties && row.imported_by == reviewer && decision == Decision::Approve {
        return Err(Error::new(Code::SeparationOfDutiesRequired, "the person who imported an item cannot approve it in this collection"));
    }
    let now = ws.now()?;
    let mut rights = row.rights.clone();
    let new_state = match decision {
        Decision::Approve => {
            if rights.basis == "unknown" {
                return Err(Error::new(Code::RightsReviewRequired, "rights are unknown; establish them or hold the item"));
            }
            for artifact in &row.artifacts {
                ensure_in_vault(ws, &row.import_id, artifact)?;
            }
            rights.review = Review { status: "approved".into(), reviewer: Some(reviewer.into()), decided: Some(now), reason_code: Some("REVIEWED".into()) };
            "approved"
        }
        Decision::Reject => {
            rights.review = Review { status: "rejected".into(), reviewer: Some(reviewer.into()), decided: Some(now), reason_code: Some("REJECTED".into()) };
            "rejected"
        }
        Decision::Hold => {
            rights.review =
                Review { status: "pending".into(), reviewer: Some(reviewer.into()), decided: Some(now), reason_code: Some("HELD_FOR_RIGHTS_REVIEW".into()) };
            "held"
        }
    };
    let decision_id = random_id(prefix::DECISION)?;
    ws.db
        .execute(
            "UPDATE items SET state = ?1, rights = ?2, updated = ?3 WHERE item_id = ?4",
            params![new_state, serde_json::to_string(&rights).unwrap_or_default(), now.format(), row.item_id],
        )
        .map_err(sql)?;
    ws.db
        .execute(
            "INSERT INTO decisions(decision_id, item_id, decision, actor, reason, at) VALUES (?1,?2,?3,?4,?5,?6)",
            params![decision_id, row.item_id, format!("{decision:?}").to_lowercase(), reviewer, reason, now.format()],
        )
        .map_err(sql)?;
    ws.event("review.decision", reviewer, &row.edition.id, new_state, serde_json::json!({"decision": decision, "reason": reason, "decision_id": decision_id}))?;
    Ok(DecisionRecord {
        decision_id,
        item_id: row.item_id,
        edition_id: row.edition.id,
        decision,
        reviewer: reviewer.into(),
        reason: reason.into(),
        new_state: new_state.into(),
        at: now.format(),
    })
}

pub(crate) fn ensure_in_vault(ws: &mut Workspace, import_id: &str, artifact: &ArtifactRecord) -> Result<()> {
    if artifact.extensions.get("x-4eve-custody").and_then(serde_json::Value::as_str) == Some("not-held") {
        // Listed without bytes (for example carried over from a predecessor that did not publish them).
        return Ok(());
    }
    let dest = ws.vault_object(artifact.sha256.hex());
    match check_file(&dest, &artifact.sha256, artifact.bytes) {
        FileCheck::Valid => {}
        FileCheck::Missing => copy_verified(&staged_file(ws, import_id, artifact.sha256.hex()), &dest, &artifact.sha256, artifact.bytes)?,
        problem => {
            return Err(Error::new(Code::ObjectDigestMismatch, format!("vault copy is damaged ({problem:?}); repair it before approving"))
                .with_subject(artifact.sha256.hex().to_owned()));
        }
    }
    let now = ws.now()?.format();
    ws.db
        .execute("INSERT INTO vault(sha256, bytes, first_seen, last_verified, last_checked, last_result) VALUES (?1,?2,?3,?3,?3,'valid') ON CONFLICT(sha256) DO UPDATE SET last_verified = excluded.last_verified, last_checked = excluded.last_checked, last_result = 'valid'", params![artifact.sha256.hex(), artifact.bytes as i64, now])
        .map_err(sql)?;
    Ok(())
}

/// Withdraw a published or approved edition. Takes effect for serving immediately and in the next release.
pub fn withdraw(ws: &mut Workspace, edition: &str, reason_code: &str, actor: &str) -> Result<()> {
    let _lease = ws.lease("withdrawal")?;
    let row = load_item(ws, edition)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, actor, Capability::Withdraw, Some(&col))?;
    withdraw_item(ws, &row, reason_code, actor)
}

/// Withdrawal after the caller has authorized `actor` (directly or through a case decision).
pub(crate) fn withdraw_item(ws: &mut Workspace, row: &ItemRow, reason_code: &str, actor: &str) -> Result<()> {
    if !["approved", "published", "held"].contains(&row.state.as_str()) {
        return Err(Error::new(Code::InvalidState, format!("cannot withdraw an item in state {}", row.state)));
    }
    if reason_code.is_empty() || !reason_code.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') {
        return Err(Error::new(Code::Usage, "reason codes are UPPER_SNAKE_CASE, e.g. RIGHTS_WITHDRAWN; do not include personal data"));
    }
    let next: i64 =
        ws.db.query_row("SELECT coalesce(max(sequence), 0) + 1 FROM releases WHERE collection = ?1", params![row.collection], |r| r.get(0)).map_err(sql)?;
    let now = ws.now()?.format();
    ws.db.execute("UPDATE items SET state = 'withdrawn', updated = ?1 WHERE item_id = ?2", params![now, row.item_id]).map_err(sql)?;
    ws.db
        .execute(
            "INSERT OR REPLACE INTO tombstones(collection, target, since_sequence, reason_code, at) VALUES (?1,?2,?3,?4,?5)",
            params![row.collection, row.edition.id, next, reason_code, now],
        )
        .map_err(sql)?;
    ws.event("item.withdrawn", actor, &row.edition.id, "ok", serde_json::json!({"reason_code": reason_code, "effective_release": next}))?;
    Ok(())
}

/// Record a public correction note on an edition (the item returns to review).
pub fn correct(ws: &mut Workspace, edition: &str, field: &str, value: &str, summary: &str, actor: &str) -> Result<()> {
    let _lease = ws.lease("correction")?;
    let row = load_item(ws, edition)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, actor, Capability::Correct, Some(&col))?;
    correct_item(ws, &row, field, value, summary, actor).map(|_| ())
}

/// Correction after the caller has authorized `actor` (directly or through a case decision).
/// Returns the id of the public correction note.
pub(crate) fn correct_item(ws: &mut Workspace, row: &ItemRow, field: &str, value: &str, summary: &str, actor: &str) -> Result<String> {
    let mut row = row.clone();
    let now = ws.now()?;
    match field {
        "title" => row.edition.title = value.to_owned(),
        "description" => row.edition.description = Some(value.to_owned()),
        "publisher" => row.edition.publisher = Some(value.to_owned()),
        "edition_statement" => row.edition.edition_statement = Some(value.to_owned()),
        _ => return Err(Error::new(Code::Usage, "correctable fields: title, description, publisher, edition_statement")),
    }
    let id = derived_id("cor", &[&row.edition.id, &now.format(), field]);
    row.edition.corrections.push(four_eve_core::model::CorrectionNote { id: id.clone(), date: now, field: field.into(), summary: summary.into() });
    let new_state = if row.state == "published" { "approved" } else { row.state.as_str() };
    ws.db
        .execute(
            "UPDATE items SET edition = ?1, state = ?2, updated = ?3 WHERE item_id = ?4",
            params![serde_json::to_string(&row.edition).unwrap_or_default(), new_state, now.format(), row.item_id],
        )
        .map_err(sql)?;
    ws.event("item.corrected", actor, &row.edition.id, "ok", serde_json::json!({"field": field, "summary": summary}))?;
    Ok(id)
}
/// Stage a legacy prototype inventory read-only. Rights become `unknown` and require review.
pub fn import_legacy(ws: &mut Workspace, inventory: &std::path::Path, trusted: &Sha256Digest, collection: &str, actor: &str) -> Result<serde_json::Value> {
    let _lease = ws.lease("import")?;
    let col = load_collection(ws, collection)?;
    authorize(ws, actor, Capability::StageImport, Some(&col))?;
    let legacy = four_eve_core::legacy::read_legacy(inventory, trusted)?;
    let import_id = random_id(prefix::IMPORT)?;
    let now = ws.now()?;
    let cid = col.collection_id.clone();
    let mut staged = Vec::new();
    for item in &legacy.items {
        if item.check != FileCheck::Valid {
            continue;
        }
        let key = format!("legacy:{}:{}", legacy.inventory_sha256, item.file);
        let work_id = derived_id(prefix::WORK, &[&cid, &key]);
        let edition_id = derived_id(prefix::EDITION, &[&cid, &key]);
        let work = WorkRecord {
            id: work_id.clone(),
            titles: vec![Title { value: item.title.clone(), lang: None, kind: "main".into() }],
            contributors: vec![Contributor { name: item.author.clone(), role: "author".into(), sort_name: None }],
            subjects: vec![],
            original_language: None,
            summary: None,
            extensions: Default::default(),
        };
        ws.db
            .execute(
                "INSERT OR IGNORE INTO works(collection, work_id, record) VALUES (?1,?2,?3)",
                params![col.slug, work_id, serde_json::to_string(&work).unwrap_or_default()],
            )
            .map_err(sql)?;
        let media = crate::import::detect_media_type(&item.path)?;
        copy_verified(&item.path, &staged_file(ws, &import_id, item.sha256.hex()), &item.sha256, item.bytes)
            .or_else(|e| if e.code == Code::DestinationExists { Ok(()) } else { Err(e) })?;
        let edition = EditionRecord {
            id: edition_id.clone(),
            work_id,
            title: item.title.clone(),
            alternate_titles: vec![],
            language: "und".into(),
            contributors: vec![],
            edition_statement: None,
            publisher: None,
            place: None,
            date: PartialDate::unknown(),
            identifiers: vec![],
            subjects: vec![],
            relations: vec![],
            description: None,
            accessibility: None,
            source_institution: None,
            provenance: Some(format!("Legacy prototype inventory sha256:{}", legacy.inventory_sha256)),
            corrections: vec![],
            extensions: Default::default(),
        };
        let artifact = ArtifactRecord {
            id: derived_id(prefix::ARTIFACT, &[&cid, &key, "file"]),
            edition_id: edition_id.clone(),
            sha256: item.sha256.clone(),
            bytes: item.bytes,
            media_type: media,
            format_version: None,
            role: "original".into(),
            label: Some(item.file.to_string()),
            derived_from: None,
            transformation: None,
            quality: None,
            pages: None,
            text_access: None,
            included: false,
            extensions: Default::default(),
        };
        let rights = RightsRecord {
            id: derived_id(prefix::RIGHTS, &[&cid, &key]),
            target: edition_id.clone(),
            basis: "unknown".into(),
            statement: format!("Legacy free-text rights: {}", item.rights_text),
            license: None,
            attribution: None,
            grants: vec![],
            review: Review { status: "pending".into(), reviewer: None, decided: None, reason_code: Some("LEGACY_FREE_TEXT".into()) },
            policy_version: four_eve_policy::POLICY_VERSION.into(),
            extensions: Default::default(),
        };
        let findings = vec![Finding::warning(Code::RightsReviewRequired, item.file.as_str(), "legacy free-text rights require review")];
        let item_id = derived_id(prefix::ITEM, &[&cid, &key]);
        ws.db
            .execute(
                "INSERT OR IGNORE INTO items(item_id, collection, import_id, edition_id, state, edition, artifacts, rights, findings, imported_by, created, updated) VALUES (?1,?2,?3,?4,'staged',?5,?6,?7,?8,?9,?10,?10)",
                params![item_id, col.slug, import_id, edition_id, serde_json::to_string(&edition).unwrap_or_default(), serde_json::to_string(&vec![artifact]).unwrap_or_default(), serde_json::to_string(&rights).unwrap_or_default(), serde_json::to_string(&findings).unwrap_or_default(), actor, now.format()],
            )
            .map_err(sql)?;
        staged.push(serde_json::json!({"item_id": item_id, "title": item.title, "file": item.file.as_str()}));
    }
    ws.db
        .execute(
            "INSERT INTO imports(import_id, collection, source_name, source_terms, provenance, manifest_sha256, actor, created, summary) VALUES (?1,?2,'legacy inventory','unknown; review required',NULL,?3,?4,?5,?6)",
            params![import_id, col.slug, legacy.inventory_sha256.hex(), actor, now.format(), serde_json::json!({"staged": staged.len()}).to_string()],
        )
        .map_err(sql)?;
    ws.event("import.legacy", actor, &import_id, "ok", serde_json::json!({"inventory_sha256": legacy.inventory_sha256.hex(), "staged": staged.len()}))?;
    Ok(
        serde_json::json!({"import_id": import_id, "staged": staged, "findings": legacy.findings, "notice": "Legacy items are staged with unknown rights and cannot be published until reviewed."}),
    )
}
