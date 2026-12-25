//! Multi-party authority: proposals that k of n custodians sign, and delegated routine publishing.
//!
//! * A **proposal** holds the exact bytes to sign — a release manifest (optionally a transition
//!   that changes the custodians or the threshold) or a publishing delegation — and collects
//!   detached signatures from custodians: locally (`4eve proposal sign`) or on their own devices
//!   (`4eve proposal export`, `4eve sign`, `4eve proposal attach`). It takes effect only when its
//!   rule is met: `threshold` of the current custodians, `threshold'` of the incoming set for a
//!   transition, and every incoming custodian (proof that they hold their keys).
//! * A release proposal is rebuilt from the workspace before it is published and must match the
//!   signed bytes exactly. Otherwise it is stale and custodians propose again, so a signature is
//!   never attached to something its signer did not see.
//! * A **delegation** lets a publisher identity sign routine releases alone for a bounded period.
//!   It travels with every release the delegate signs and verifies only through the custodians'
//!   signatures (spec/v1/TRUST.md section 6.4). Revoking it lists the delegate key as revoked in
//!   the next trust reference.
//!
//! Several keys in one workspace exercise these mechanisms; they do not make the signers
//! institutionally independent. Independence comes from separate people, devices and
//! institutions holding the keys (docs/GOVERNANCE.md).

use crate::access::{Capability, authorize};
use crate::identity::{CollectionRow, Identity, KIND_EXTERNAL, RetiredCurator, identity_for_key, load_collection, load_identity, require_role, signing_key};
use crate::release::{PreparedRelease, ReleaseOutcome, ReleaseSummary, create_release, latest_release, own_trust, prepare_release, publish_release};
use crate::workspace::{Workspace, sql};
use four_eve_core::bundle::{Catalog, parse_release, validate_release};
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::{FileCheck, Sha256Digest, check_file};
use four_eve_core::error::{Code, Error, Result, Severity};
use four_eve_core::fsutil::{is_occupied, write_atomic, write_new};
use four_eve_core::ids::{prefix, random_id};
use four_eve_core::model::{
    DELEGATION_CONTEXT, DELEGATION_SCOPE_ROUTINE, DELEGATION_SIGNED_PATH, DelegateKey, DelegationDoc, Extensions, ReleaseDoc, SIGNATURE_CONTEXT, SignatureDoc,
    check_schema, schema,
};
use four_eve_core::signing::{KeyPair, parse_public_key, verify_with_context};
use four_eve_core::strict_json::{self, Limits};
use four_eve_core::trust::{DelegationEvidence, authenticate_release, check_delegation};
use four_eve_core::writer::SupportFile;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const KIND_RELEASE: &str = "release";
pub const KIND_CUSTODIANS: &str = "custodians";
pub const KIND_DELEGATION: &str = "delegation";
pub const PROPOSAL_SCHEMA: &str = "4eve.proposal/1";
/// Longest delegation period this tooling issues (a pilot policy; shorter periods are safer).
pub const MAX_DELEGATION_DAYS: i64 = 366;

/// A change of a collection's custodians (curator keys) and signing threshold, carried out by a
/// transition release that verifies with both the previous and the next trust reference.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CustodianChange {
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<u32>,
    /// `handoff` for a planned handoff, `custodians` otherwise; labels the audit event.
    pub label: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProposalDetail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<CustodianChange>,
    /// Delegation proposals: the publisher identity and the end of its period.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<String>,
    /// Release proposals: what will be published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<ReleaseSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discard_reason: Option<String>,
}

/// Who must sign. Evaluated against the collection as it is now, so a revoked or removed
/// custodian's signature stops counting at once.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Requirement {
    pub threshold: u32,
    pub custodians: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_threshold: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_custodians: Option<Vec<String>>,
    #[serde(default)]
    pub must_sign: Vec<String>,
}

impl Requirement {
    fn eligible(&self, name: &str) -> bool {
        self.custodians.iter().any(|c| c == name) || self.next_custodians.as_ref().is_some_and(|n| n.iter().any(|c| c == name))
    }

    /// Whether `signers` meet the rule, and what is still missing.
    fn check(&self, signers: &BTreeSet<String>) -> (bool, String) {
        let mut missing = Vec::new();
        let absent: Vec<&str> = self.must_sign.iter().filter(|m| !signers.contains(*m)).map(String::as_str).collect();
        if !absent.is_empty() {
            missing.push(format!("{} (each incoming custodian signs, proving they hold their key)", absent.join(", ")));
        }
        // Count required incoming signers once: they are already listed above.
        let counted = |set: &[String]| set.iter().filter(|c| signers.contains(*c) || absent.contains(&c.as_str())).count();
        let others = |set: &[String]| set.iter().filter(|c| !signers.contains(*c) && !absent.contains(&c.as_str())).cloned().collect::<Vec<_>>().join(", ");
        let have = counted(&self.custodians);
        if have < self.threshold as usize {
            missing.push(format!("{} more of the current custodians ({})", self.threshold as usize - have, others(&self.custodians)));
        }
        if let (Some(next), Some(k)) = (&self.next_custodians, self.next_threshold) {
            let have = counted(next);
            if have < k as usize {
                missing.push(format!("{} more of the incoming custodian set ({})", k as usize - have, others(next)));
            }
        }
        if missing.is_empty() { (true, "nothing; the rule is met".into()) } else { (false, missing.join("; ")) }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignerView {
    pub name: String,
    pub key_id: String,
    pub at: String,
    /// Counts under the rule as it stands now (false once the key is revoked or removed).
    pub counts: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposalView {
    pub proposal_id: String,
    pub collection: String,
    pub collection_id: String,
    pub kind: String,
    /// `open`, `published`, `stale` or `discarded`.
    pub state: String,
    pub signed_path: String,
    pub context: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u64>,
    pub created: String,
    pub opened_by: String,
    pub opened: String,
    pub updated: String,
    pub requirement: Requirement,
    pub signers: Vec<SignerView>,
    pub satisfied: bool,
    pub still_needed: String,
    pub detail: ProposalDetail,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<serde_json::Value>,
}

/// The result of opening, signing or attaching to a proposal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignOutcome {
    pub proposal: ProposalView,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<ReleaseSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation: Option<DelegationView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelegationView {
    pub delegation_id: String,
    pub collection: String,
    pub delegate: String,
    pub key_id: String,
    pub valid_from: String,
    pub valid_until: String,
    pub after_sequence: u64,
    pub custodian_signatures: usize,
    pub created: String,
    /// `active`, `expired`, `revoked` or `not-yet-valid` at the time of the query.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
}

struct Row {
    proposal_id: String,
    collection: String,
    kind: String,
    state: String,
    signed_path: String,
    context: String,
    document: Vec<u8>,
    sha256: String,
    sequence: Option<i64>,
    created: String,
    opened_by: String,
    opened: String,
    updated: String,
    detail: ProposalDetail,
    outcome: Option<String>,
}

fn load_row(ws: &Workspace, id: &str) -> Result<Row> {
    ws.db
        .query_row(
            "SELECT proposal_id, collection, kind, state, signed_path, context, document, sha256, sequence, created, opened_by, opened, updated, detail, outcome FROM proposals WHERE proposal_id = ?1",
            params![id],
            |r| {
                Ok(Row {
                    proposal_id: r.get(0)?,
                    collection: r.get(1)?,
                    kind: r.get(2)?,
                    state: r.get(3)?,
                    signed_path: r.get(4)?,
                    context: r.get(5)?,
                    document: r.get(6)?,
                    sha256: r.get(7)?,
                    sequence: r.get(8)?,
                    created: r.get(9)?,
                    opened_by: r.get(10)?,
                    opened: r.get(11)?,
                    updated: r.get(12)?,
                    detail: serde_json::from_str(&r.get::<_, String>(13)?).unwrap_or_default(),
                    outcome: r.get(14)?,
                })
            },
        )
        .optional()
        .map_err(sql)?
        .ok_or_else(|| Error::new(Code::ProposalNotFound, format!("proposal {id} does not exist in this workspace")))
}

/// (signer, key_id, signature document JSON, at) in signing order.
fn signature_rows(ws: &Workspace, id: &str) -> Result<Vec<(String, String, String, String)>> {
    let mut stmt = ws.db.prepare("SELECT signer, key_id, signature, at FROM proposal_signatures WHERE proposal_id = ?1 ORDER BY rowid").map_err(sql)?;
    let rows = stmt.query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(sql)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)
}

fn requirement(col: &CollectionRow, change: Option<&CustodianChange>) -> Requirement {
    let threshold = col.threshold.max(1);
    match change {
        Some(c) => {
            let next: Vec<String> = col.curators.iter().filter(|n| !c.remove.contains(n)).cloned().chain(c.add.iter().cloned()).collect();
            Requirement {
                threshold,
                custodians: col.curators.clone(),
                next_threshold: Some(c.threshold.unwrap_or(threshold)),
                next_custodians: Some(next),
                must_sign: c.add.clone(),
            }
        }
        None => Requirement { threshold, custodians: col.curators.clone(), next_threshold: None, next_custodians: None, must_sign: Vec::new() },
    }
}

fn view_of(ws: &Workspace, row: Row) -> Result<ProposalView> {
    let col = load_collection(ws, &row.collection)?;
    let req = requirement(&col, row.detail.change.as_ref());
    let signers: Vec<SignerView> = signature_rows(ws, &row.proposal_id)?
        .into_iter()
        .map(|(name, key_id, _, at)| {
            let current_key = load_identity(ws, &name).is_ok_and(|i| i.key_id == key_id);
            SignerView { counts: current_key && req.eligible(&name), name, key_id, at }
        })
        .collect();
    let counting: BTreeSet<String> = signers.iter().filter(|s| s.counts).map(|s| s.name.clone()).collect();
    let (satisfied, still_needed) = req.check(&counting);
    Ok(ProposalView {
        proposal_id: row.proposal_id,
        collection: col.slug,
        collection_id: col.collection_id,
        kind: row.kind,
        state: row.state,
        signed_path: row.signed_path,
        context: row.context,
        sha256: row.sha256,
        sequence: row.sequence.map(|s| s as u64),
        created: row.created,
        opened_by: row.opened_by,
        opened: row.opened,
        updated: row.updated,
        requirement: req,
        signers,
        satisfied,
        still_needed,
        detail: row.detail,
        outcome: row.outcome.and_then(|o| serde_json::from_str(&o).ok()),
    })
}

pub fn load(ws: &Workspace, id: &str) -> Result<ProposalView> {
    view_of(ws, load_row(ws, id)?)
}

/// Proposals of one collection (or all), optionally filtered by state, oldest first.
pub fn list(ws: &Workspace, collection: Option<&str>, states: &[&str]) -> Result<Vec<ProposalView>> {
    let slug = collection.map(|c| load_collection(ws, c).map(|col| col.slug)).transpose()?;
    let mut stmt = ws.db.prepare("SELECT proposal_id, collection, state FROM proposals ORDER BY opened, proposal_id").map_err(sql)?;
    let rows: Vec<(String, String, String)> =
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    drop(stmt);
    rows.into_iter()
        .filter(|(_, c, s)| slug.as_ref().is_none_or(|w| w == c) && (states.is_empty() || states.contains(&s.as_str())))
        .map(|(id, _, _)| load(ws, &id))
        .collect()
}

fn open_release_kind(ws: &Workspace, slug: &str) -> Result<Option<(String, Option<i64>)>> {
    ws.db
        .query_row(
            "SELECT proposal_id, sequence FROM proposals WHERE collection = ?1 AND state = 'open' AND kind IN ('release','custodians') ORDER BY opened LIMIT 1",
            params![slug],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(sql)
}

fn set_state(ws: &mut Workspace, id: &str, state: &str, detail: Option<&ProposalDetail>, outcome: Option<serde_json::Value>) -> Result<()> {
    let now = ws.now()?.format();
    ws.db.execute("UPDATE proposals SET state = ?1, updated = ?2 WHERE proposal_id = ?3", params![state, now, id]).map_err(sql)?;
    if let Some(detail) = detail {
        ws.db
            .execute("UPDATE proposals SET detail = ?1 WHERE proposal_id = ?2", params![serde_json::to_string(detail).unwrap_or_default(), id])
            .map_err(sql)?;
    }
    if let Some(outcome) = outcome {
        ws.db.execute("UPDATE proposals SET outcome = ?1 WHERE proposal_id = ?2", params![outcome.to_string(), id]).map_err(sql)?;
    }
    if state != "open" {
        let dir = ws.proposal_dir(id);
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| Error::io(dir.display(), &e))?;
        }
    }
    Ok(())
}

fn mark_one_stale(ws: &mut Workspace, id: &str, reason: &str) -> Result<()> {
    let row = load_row(ws, id)?;
    if row.state != "open" {
        return Ok(());
    }
    let mut detail = row.detail;
    detail.stale_reason = Some(reason.to_owned());
    set_state(ws, id, "stale", Some(&detail), None)?;
    ws.event("proposal.stale", "-", id, "stale", serde_json::json!({"collection": row.collection, "kind": row.kind, "reason": reason}))?;
    Ok(())
}

/// Mark the open proposals of the given kinds stale (for example after a key revocation).
pub(crate) fn mark_stale(ws: &mut Workspace, slug: &str, kinds: &[&str], reason: &str) -> Result<Vec<String>> {
    let mut stmt = ws.db.prepare("SELECT proposal_id, kind FROM proposals WHERE collection = ?1 AND state = 'open'").map_err(sql)?;
    let rows: Vec<(String, String)> =
        stmt.query_map(params![slug], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    drop(stmt);
    let mut marked = Vec::new();
    for (id, kind) in rows.into_iter().filter(|(_, k)| kinds.contains(&k.as_str())) {
        mark_one_stale(ws, &id, reason)?;
        marked.push(format!("{id} ({kind})"));
    }
    Ok(marked)
}

/// A release was published: open release proposals for that sequence (or earlier) with other
/// bytes can never be published any more.
pub(crate) fn supersede(ws: &mut Workspace, slug: &str, sequence: u64, digest: &str) -> Result<()> {
    let mut stmt = ws
        .db
        .prepare("SELECT proposal_id FROM proposals WHERE collection = ?1 AND state = 'open' AND kind IN ('release','custodians') AND sequence <= ?2 AND sha256 != ?3")
        .map_err(sql)?;
    let ids: Vec<String> = stmt.query_map(params![slug, sequence as i64, digest], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    drop(stmt);
    for id in ids {
        mark_one_stale(ws, &id, &format!("release {sequence} was published before this proposal was complete"))?;
    }
    Ok(())
}

fn record_signature(ws: &mut Workspace, row: &Row, signer: &Identity, doc: &SignatureDoc) -> Result<()> {
    let already: bool = ws
        .db
        .query_row("SELECT 1 FROM proposal_signatures WHERE proposal_id = ?1 AND key_id = ?2", params![row.proposal_id, doc.key_id], |_| Ok(true))
        .optional()
        .map_err(sql)?
        .unwrap_or(false);
    if already {
        return Err(Error::new(Code::InvalidState, format!("{} has already signed proposal {}", signer.name, row.proposal_id)));
    }
    let now = ws.now()?.format();
    ws.db
        .execute(
            "INSERT INTO proposal_signatures(proposal_id, signer, key_id, signature, at) VALUES (?1,?2,?3,?4,?5)",
            params![row.proposal_id, signer.name, doc.key_id, serde_json::to_string(doc).unwrap_or_default(), now],
        )
        .map_err(sql)?;
    ws.db.execute("UPDATE proposals SET updated = ?1 WHERE proposal_id = ?2", params![now, row.proposal_id]).map_err(sql)?;
    ws.event(
        "proposal.signed",
        &signer.name,
        &row.proposal_id,
        "ok",
        serde_json::json!({"collection": row.collection, "kind": row.kind, "key_id": doc.key_id}),
    )?;
    Ok(())
}

/// What a new proposal asks custodians to sign.
struct NewProposal<'a> {
    kind: &'a str,
    opener: &'a str,
    signed_path: &'a str,
    context: &'a str,
    document: &'a [u8],
    sequence: Option<u64>,
    created: Timestamp,
    detail: &'a ProposalDetail,
}

fn insert_proposal(ws: &mut Workspace, col: &CollectionRow, p: &NewProposal<'_>) -> Result<String> {
    let id = random_id(prefix::PROPOSAL)?;
    let now = ws.now()?.format();
    ws.db
        .execute(
            "INSERT INTO proposals(proposal_id, collection, kind, state, signed_path, context, document, sha256, sequence, created, opened_by, opened, updated, detail) VALUES (?1,?2,?3,'open',?4,?5,?6,?7,?8,?9,?10,?11,?11,?12)",
            params![
                id,
                col.slug,
                p.kind,
                p.signed_path,
                p.context,
                p.document,
                Sha256Digest::of_bytes(p.document).hex(),
                p.sequence.map(|s| s as i64),
                p.created.format(),
                p.opener,
                now,
                serde_json::to_string(p.detail).unwrap_or_default()
            ],
        )
        .map_err(sql)?;
    ws.event("proposal.opened", p.opener, &id, "ok", serde_json::json!({"collection": col.slug, "kind": p.kind, "sequence": p.sequence}))?;
    Ok(id)
}

/// Open a release proposal (optionally a custodian transition) for `prepared`; the opener signs
/// at once when their key is held here. Publishes immediately if that already meets the rule.
pub(crate) fn open_release(
    ws: &mut Workspace,
    col: &CollectionRow,
    opener: &Identity,
    key: Option<&KeyPair>,
    prepared: PreparedRelease,
    change: Option<CustodianChange>,
    kit: &[SupportFile],
) -> Result<SignOutcome> {
    if let Some((other, seq)) = open_release_kind(ws, &col.slug)? {
        return Err(Error::new(
            Code::InvalidState,
            format!(
                "proposal {other} for release {} of {} is open; sign it (4eve proposal sign) or discard it (4eve proposal discard) first",
                seq.unwrap_or(0),
                col.slug
            ),
        ));
    }
    let kind = if change.is_some() { KIND_CUSTODIANS } else { KIND_RELEASE };
    let signed_path = ReleaseDoc::manifest_path(prepared.sequence);
    let detail = ProposalDetail { change, release: Some(prepared.summary.clone()), ..ProposalDetail::default() };
    let id = insert_proposal(
        ws,
        col,
        &NewProposal {
            kind,
            opener: &opener.name,
            signed_path: &signed_path,
            context: SIGNATURE_CONTEXT,
            document: &prepared.built.manifest,
            sequence: Some(prepared.sequence),
            created: prepared.created,
            detail: &detail,
        },
    )?;
    // Review copy: what custodians see before signing (and what `proposal export` hands out).
    let dir = ws.proposal_dir(&id);
    write_new(&dir.join("release.json"), &prepared.built.manifest)?;
    let prefix = format!("{}/", ReleaseDoc::dir(prepared.sequence));
    for (path, bytes) in &prepared.built.segments {
        write_new(&rel_join(&dir, path.strip_prefix(&prefix).unwrap_or(path)), bytes)?;
    }
    for file in &prepared.built.files {
        write_new(&rel_join(&dir.join("files"), &file.path), &file.bytes)?;
    }
    if let Some(key) = key {
        let row = load_row(ws, &id)?;
        let doc = key.sign_with_context(SIGNATURE_CONTEXT, &signed_path, &row.document, ws.now()?);
        record_signature(ws, &row, opener, &doc)?;
    }
    try_finalize(ws, &id, kit)
}

fn rel_join(base: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(base.to_path_buf(), |p, c| p.join(c))
}

/// Sign a proposal with a key held in this workspace. Publishes when the rule is met.
pub fn sign(ws: &mut Workspace, id: &str, signer: &str, kit: &[SupportFile]) -> Result<SignOutcome> {
    let _lease = ws.lease("proposal")?;
    let row = load_row(ws, id)?;
    require_open(&row)?;
    let col = load_collection(ws, &row.collection)?;
    let identity = authorize(ws, signer, Capability::SignProposal, None)?;
    let req = requirement(&col, row.detail.change.as_ref());
    if !req.eligible(signer) {
        return Err(Error::new(
            Code::RoleRequired,
            format!("{signer} is not a current or incoming custodian of {}; their signature would not count", col.slug),
        ));
    }
    let key = signing_key(ws, &identity)?;
    let doc = key.sign_with_context(&row.context, &row.signed_path, &row.document, ws.now()?);
    record_signature(ws, &row, &identity, &doc)?;
    try_finalize(ws, id, kit)
}

/// Attach detached signatures made on custodians' own devices (`4eve sign`). Each must cover
/// exactly this proposal's bytes, in its context, by the registered key of an eligible
/// custodian. Publishes when the rule is met.
pub fn attach(ws: &mut Workspace, id: &str, files: &[(String, Vec<u8>)], kit: &[SupportFile]) -> Result<SignOutcome> {
    let _lease = ws.lease("proposal")?;
    let row = load_row(ws, id)?;
    require_open(&row)?;
    if files.is_empty() {
        return Err(Error::new(Code::Usage, "no signature files were given"));
    }
    let col = load_collection(ws, &row.collection)?;
    let req = requirement(&col, row.detail.change.as_ref());
    for (name, bytes) in files {
        let doc: SignatureDoc = strict_json::parse_typed(bytes, &Limits::DOCUMENT).map_err(|e| e.with_subject(name.clone()))?;
        check_schema(&doc.schema, schema::SIGNATURE)?;
        if doc.algorithm != "ed25519" || doc.context != row.context {
            return Err(Error::new(Code::SignatureInvalid, format!("{name} is not an ed25519 signature in context {}", row.context)));
        }
        if doc.signed_path != row.signed_path || doc.signed_sha256.hex() != row.sha256 {
            return Err(Error::new(
                Code::SignatureDigestMismatch,
                format!(
                    "{name} covers {} {}, not this proposal ({} {}); the custodian must sign the exported proposal",
                    doc.signed_path, doc.signed_sha256, row.signed_path, row.sha256
                ),
            ));
        }
        let identity = identity_for_key(ws, &doc.public_key)?.ok_or_else(|| {
            Error::new(
                Code::SignatureUntrustedKey,
                format!("{name}: key {} is not registered here; import the custodian's public key with `4eve identity import`", doc.key_id),
            )
        })?;
        require_role(&identity, "curator")?;
        if !req.eligible(&identity.name) {
            return Err(Error::new(Code::RoleRequired, format!("{} is not a current or incoming custodian of {}", identity.name, col.slug)));
        }
        verify_with_context(&parse_public_key(&doc.public_key)?, &doc.signature, &row.context, &row.document).map_err(|e| e.with_subject(name.clone()))?;
        let already: bool = ws
            .db
            .query_row("SELECT 1 FROM proposal_signatures WHERE proposal_id = ?1 AND key_id = ?2", params![id, doc.key_id], |_| Ok(true))
            .optional()
            .map_err(sql)?
            .unwrap_or(false);
        if !already {
            record_signature(ws, &row, &identity, &doc)?;
        }
    }
    try_finalize(ws, id, kit)
}

fn require_open(row: &Row) -> Result<()> {
    if row.state == "open" {
        return Ok(());
    }
    let why = row.detail.stale_reason.as_deref().or(row.detail.discard_reason.as_deref()).map(|r| format!(": {r}")).unwrap_or_default();
    Err(Error::new(Code::InvalidState, format!("proposal {} is {}{why}", row.proposal_id, row.state)))
}

/// Publish the proposal if its rule is met.
fn try_finalize(ws: &mut Workspace, id: &str, kit: &[SupportFile]) -> Result<SignOutcome> {
    let view = load(ws, id)?;
    if view.state != "open" || !view.satisfied {
        return Ok(SignOutcome { proposal: view, release: None, delegation: None });
    }
    let row = load_row(ws, id)?;
    let col = load_collection(ws, &row.collection)?;
    let counting: BTreeSet<&str> = view.signers.iter().filter(|s| s.counts).map(|s| s.key_id.as_str()).collect();
    let signatures: Vec<SignatureDoc> = signature_rows(ws, id)?
        .into_iter()
        .filter(|(_, key_id, _, _)| counting.contains(key_id.as_str()))
        .filter_map(|(_, _, json, _)| serde_json::from_str(&json).ok())
        .collect();
    if row.kind == KIND_DELEGATION {
        let delegation = activate_delegation(ws, &col, &row, &signatures)?;
        set_state(ws, id, "published", None, Some(serde_json::json!({"delegation_id": delegation.delegation_id})))?;
        return Ok(SignOutcome { proposal: load(ws, id)?, release: None, delegation: Some(delegation) });
    }
    let created = Timestamp::parse(&row.created)?;
    let incoming: Vec<String> = row.detail.change.as_ref().map(|c| c.add.clone()).unwrap_or_default();
    let rebuilt = prepare_release(ws, &col, created, &incoming, kit);
    let stale = match &rebuilt {
        Ok(p) if p.built.digest.hex() == row.sha256 && Some(p.sequence as i64) == row.sequence => None,
        Ok(p) => Some(format!("the workspace changed after the proposal was opened (release {} would now have digest {})", p.sequence, p.built.digest)),
        Err(e) => Some(format!("the release can no longer be built ({}: {})", e.code, e.message)),
    };
    if let Some(reason) = stale {
        mark_one_stale(ws, id, &reason)?;
        return Err(Error::new(
            Code::ProposalStale,
            format!("proposal {id}: {reason}. Discard it and propose again so custodians sign what will be published."),
        ));
    }
    let prepared = rebuilt?;
    let label = view.signers.iter().filter(|s| s.counts).map(|s| s.name.as_str()).collect::<Vec<_>>().join("+");
    let summary = publish_release(ws, &col, prepared, &signatures, &label, None)?;
    if let Some(change) = &row.detail.change {
        apply_change(ws, &col, change, &summary, &row.opened_by)?;
    }
    set_state(ws, id, "published", None, Some(serde_json::json!({"sequence": summary.sequence, "sha256": summary.sha256})))?;
    Ok(SignOutcome { proposal: load(ws, id)?, release: Some(summary), delegation: None })
}

/// Discard an open or stale proposal (the opener or any current custodian).
pub fn discard(ws: &mut Workspace, id: &str, actor: &str, reason: &str) -> Result<ProposalView> {
    let _lease = ws.lease("proposal")?;
    let row = load_row(ws, id)?;
    if row.state != "open" && row.state != "stale" {
        return Err(Error::new(Code::InvalidState, format!("proposal {id} is {}; only open or stale proposals are discarded", row.state)));
    }
    if reason.trim().is_empty() {
        return Err(Error::new(Code::Usage, "give a reason for discarding the proposal"));
    }
    let col = load_collection(ws, &row.collection)?;
    if actor != row.opened_by {
        authorize(ws, actor, Capability::DiscardProposal, Some(&col))?;
    }
    let mut detail = row.detail;
    detail.discard_reason = Some(reason.trim().to_owned());
    set_state(ws, id, "discarded", Some(&detail), None)?;
    ws.event("proposal.discarded", actor, id, "discarded", serde_json::json!({"collection": col.slug, "kind": row.kind}))?;
    load(ws, id)
}

// ---------------------------------------------------------------------------
// Custodian changes
// ---------------------------------------------------------------------------

/// Propose a change of custodians and/or threshold (`4eve collection custodians`).
pub fn change_custodians(ws: &mut Workspace, collection: &str, actor: &str, change: CustodianChange, kit: &[SupportFile]) -> Result<SignOutcome> {
    let _lease = ws.lease("custodians")?;
    let col = load_collection(ws, collection)?;
    authorize(ws, actor, Capability::ChangeCustodians, Some(&col))?;
    open_custodians(ws, &col, actor, change, kit)
}

/// Validate a custodian change and open its transition-release proposal (authorization is the
/// caller's: `collection custodians` or `collection handoff`).
pub(crate) fn open_custodians(ws: &mut Workspace, col: &CollectionRow, actor: &str, change: CustodianChange, kit: &[SupportFile]) -> Result<SignOutcome> {
    let mut seen = BTreeSet::new();
    for name in change.add.iter().chain(change.remove.iter()) {
        if !seen.insert(name.as_str()) {
            return Err(Error::new(Code::Usage, format!("{name} is named twice in the change")));
        }
    }
    for name in &change.add {
        if col.curators.iter().any(|c| c == name) {
            return Err(Error::new(Code::Usage, format!("{name} is already a curator of {}", col.slug)));
        }
        if col.retired.iter().any(|r| &r.name == name) {
            return Err(Error::new(Code::Usage, format!("{name} is a retired curator of {}; returning authority needs a new identity", col.slug)));
        }
        if col.revoked.iter().any(|r| &r.name == name) {
            return Err(Error::new(Code::Usage, format!("{name}'s key is revoked for {}; use a new identity", col.slug)));
        }
        authorize(ws, name, Capability::AcceptHandoff, None)?;
    }
    for name in &change.remove {
        if !col.curators.iter().any(|c| c == name) {
            return Err(Error::new(Code::Usage, format!("{name} is not a curator of {}", col.slug)));
        }
    }
    let next = requirement(col, Some(&change)).next_custodians.unwrap_or_default();
    let next_threshold = change.threshold.unwrap_or(col.threshold);
    if next.is_empty() {
        return Err(Error::new(Code::Usage, "at least one curator must remain; to end a collection's authority, continue it with a successor"));
    }
    if next_threshold == 0 || next_threshold as usize > next.len() {
        return Err(Error::new(
            Code::Usage,
            format!("the threshold after the change must be between 1 and {} (the number of custodians), not {next_threshold}", next.len()),
        ));
    }
    if change.add.is_empty() && change.remove.is_empty() && next_threshold == col.threshold {
        return Err(Error::new(Code::Usage, "nothing would change; add or remove custodians, or set a different threshold"));
    }
    let identity = load_identity(ws, actor)?;
    let key = match signing_key(ws, &identity) {
        Ok(k) => Some(k),
        Err(_) if identity.kind == KIND_EXTERNAL => None,
        Err(e) => return Err(e),
    };
    let created = ws.now()?;
    let prepared = prepare_release(ws, col, created, &change.add, kit)?;
    open_release(ws, col, &identity, key.as_ref(), prepared, Some(change), kit)
}

fn apply_change(ws: &mut Workspace, col: &CollectionRow, change: &CustodianChange, release: &ReleaseSummary, actor: &str) -> Result<()> {
    let until = Timestamp::parse(&release.created)?;
    let curators: Vec<String> = col.curators.iter().filter(|c| !change.remove.contains(c)).cloned().chain(change.add.iter().cloned()).collect();
    let mut retired = col.retired.clone();
    retired.extend(change.remove.iter().map(|name| RetiredCurator { name: name.clone(), until }));
    let threshold = change.threshold.unwrap_or(col.threshold);
    ws.db
        .execute(
            "UPDATE collections SET curators = ?1, retired = ?2, threshold = ?3 WHERE slug = ?4",
            params![serde_json::to_string(&curators).unwrap_or_default(), serde_json::to_string(&retired).unwrap_or_default(), threshold, col.slug],
        )
        .map_err(sql)?;
    let trust = own_trust(ws, &col.slug, true)?;
    write_atomic(&ws.trust_path(&col.slug), &strict_json::to_document_bytes(&trust)?)?;
    let detail = serde_json::json!({
        "transition_release": release.sequence, "added": change.add, "removed": change.remove, "threshold": threshold,
        "from": change.remove.first(), "to": change.add.first(), "retired_key_valid_until": release.created,
    });
    let kind = if change.label == "handoff" { "collection.handoff" } else { "collection.custodians_changed" };
    ws.event(kind, actor, &col.collection_id, "ok", detail)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Delegated routine publishing
// ---------------------------------------------------------------------------

/// Propose a delegation: `delegate` (a publisher identity) may sign routine releases of the
/// collection alone until `until`. It takes effect when the collection's threshold of curators
/// have signed it.
pub fn delegate(ws: &mut Workspace, collection: &str, actor: &str, delegate: &str, until: Timestamp, kit: &[SupportFile]) -> Result<SignOutcome> {
    let _lease = ws.lease("delegation")?;
    let col = load_collection(ws, collection)?;
    let identity = authorize(ws, actor, Capability::Delegate, Some(&col))?;
    let publisher = load_identity(ws, delegate)?;
    require_role(&publisher, "publisher")?;
    if col.curators.iter().any(|c| c == delegate) || col.retired.iter().any(|r| r.name == delegate) {
        return Err(Error::new(
            Code::Usage,
            format!("{delegate} holds custodian authority for {}; a delegate must be a separate publisher identity", col.slug),
        ));
    }
    if revoked_delegates(ws, &col.slug)?.iter().any(|(n, _)| n == delegate) {
        return Err(Error::new(Code::Usage, format!("{delegate}'s delegation for {} was revoked; delegate to a new identity", col.slug)));
    }
    let now = ws.now()?;
    if until <= now {
        return Err(Error::new(Code::Usage, format!("the delegation must end after now ({})", now.format())));
    }
    if until > now.plus_days(MAX_DELEGATION_DAYS) {
        return Err(Error::new(Code::Usage, format!("delegations last at most {MAX_DELEGATION_DAYS} days; renew them instead of issuing longer ones")));
    }
    let after_sequence = latest_release(ws, &col.slug)?.map_or(0, |r| r.sequence);
    let doc = DelegationDoc {
        schema: schema::DELEGATION.into(),
        collection_id: col.collection_id.clone(),
        delegate: DelegateKey {
            key_id: publisher.key_id.clone(),
            public_key: publisher.public_key.clone(),
            name: Some(publisher.name.clone()),
            extensions: Extensions::new(),
        },
        scope: DELEGATION_SCOPE_ROUTINE.into(),
        audiences: vec!["public".into()],
        after_sequence,
        valid_from: now,
        valid_until: until,
        successor_of: col.successor_of.clone(),
        created: now,
        extensions: Extensions::new(),
    };
    let bytes = strict_json::to_document_bytes(&doc)?;
    let detail = ProposalDetail { delegate: Some(delegate.to_owned()), valid_until: Some(until.format()), ..ProposalDetail::default() };
    let id = insert_proposal(
        ws,
        &col,
        &NewProposal {
            kind: KIND_DELEGATION,
            opener: actor,
            signed_path: DELEGATION_SIGNED_PATH,
            context: DELEGATION_CONTEXT,
            document: &bytes,
            sequence: None,
            created: now,
            detail: &detail,
        },
    )?;
    write_new(&ws.proposal_dir(&id).join("delegation.json"), &bytes)?;
    match signing_key(ws, &identity) {
        Ok(key) => {
            let row = load_row(ws, &id)?;
            let sig = key.sign_with_context(DELEGATION_CONTEXT, DELEGATION_SIGNED_PATH, &bytes, now);
            record_signature(ws, &row, &identity, &sig)?;
        }
        Err(_) if identity.kind == KIND_EXTERNAL => {}
        Err(e) => return Err(e),
    }
    try_finalize(ws, &id, kit)
}

fn evidence_signatures(signatures: &[SignatureDoc], path_of: impl Fn(&SignatureDoc) -> String) -> Result<Vec<(String, Vec<u8>)>> {
    signatures.iter().map(|s| Ok((path_of(s), strict_json::to_document_bytes(s)?))).collect()
}

fn activate_delegation(ws: &mut Workspace, col: &CollectionRow, row: &Row, signatures: &[SignatureDoc]) -> Result<DelegationView> {
    let doc: DelegationDoc = strict_json::parse_typed(&row.document, &Limits::DOCUMENT)?;
    let delegate = row.detail.delegate.clone().unwrap_or_else(|| doc.delegate.name.clone().unwrap_or_default());
    if revoked_delegates(ws, &col.slug)?.iter().any(|(n, _)| *n == delegate) {
        return Err(Error::new(Code::DelegationRevoked, format!("{delegate}'s delegation for {} was revoked while this proposal was open", col.slug)));
    }
    let anchor = own_trust(ws, &col.slug, false)?.anchors.remove(0);
    let evidence = DelegationEvidence {
        path: DELEGATION_SIGNED_PATH.into(),
        document: row.document.clone(),
        signatures: evidence_signatures(signatures, |s| format!("signatures/{}.json", s.key_id.replace(':', "-")))?,
    };
    let outcome = check_delegation(&anchor, &evidence, None);
    if outcome.doc.is_none() {
        let reasons: Vec<String> = outcome.findings.iter().filter(|f| f.severity == Severity::Error).map(|f| format!("{}: {}", f.code, f.message)).collect();
        return Err(Error::new(
            Code::DelegationInvalid,
            format!("the delegation would not verify under {}'s trust reference ({})", col.slug, reasons.join("; ")),
        ));
    }
    let delegation_id = random_id(prefix::DELEGATION)?;
    ws.db
        .execute(
            "INSERT INTO delegations(delegation_id, collection, delegate, key_id, valid_from, valid_until, after_sequence, document, signatures, created, proposal_id) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                delegation_id,
                col.slug,
                delegate,
                doc.delegate.key_id,
                doc.valid_from.format(),
                doc.valid_until.format(),
                doc.after_sequence as i64,
                row.document,
                serde_json::to_string(signatures).unwrap_or_default(),
                doc.created.format(),
                row.proposal_id
            ],
        )
        .map_err(sql)?;
    ws.event(
        "collection.delegation_granted",
        &row.opened_by,
        &col.collection_id,
        "ok",
        serde_json::json!({"delegation_id": delegation_id, "delegate": delegate, "key_id": doc.delegate.key_id, "valid_until": doc.valid_until.format(), "custodian_signatures": signatures.len()}),
    )?;
    delegation(ws, &delegation_id)
}

struct DelegationRow {
    delegation_id: String,
    collection: String,
    delegate: String,
    key_id: String,
    valid_from: String,
    valid_until: String,
    after_sequence: i64,
    document: Vec<u8>,
    signatures: String,
    created: String,
    revoked_at: Option<String>,
    reason_code: Option<String>,
}

const DELEGATION_COLUMNS: &str =
    "delegation_id, collection, delegate, key_id, valid_from, valid_until, after_sequence, document, signatures, created, revoked_at, reason_code";

fn delegation_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DelegationRow> {
    Ok(DelegationRow {
        delegation_id: r.get(0)?,
        collection: r.get(1)?,
        delegate: r.get(2)?,
        key_id: r.get(3)?,
        valid_from: r.get(4)?,
        valid_until: r.get(5)?,
        after_sequence: r.get(6)?,
        document: r.get(7)?,
        signatures: r.get(8)?,
        created: r.get(9)?,
        revoked_at: r.get(10)?,
        reason_code: r.get(11)?,
    })
}

fn delegation_view(row: DelegationRow, now: Option<Timestamp>) -> DelegationView {
    let now = now.map(Timestamp::format).unwrap_or_default();
    let status = if row.revoked_at.is_some() {
        "revoked"
    } else if now < row.valid_from {
        "not-yet-valid"
    } else if now > row.valid_until {
        "expired"
    } else {
        "active"
    };
    DelegationView {
        custodian_signatures: serde_json::from_str::<Vec<serde_json::Value>>(&row.signatures).map_or(0, |v| v.len()),
        delegation_id: row.delegation_id,
        collection: row.collection,
        delegate: row.delegate,
        key_id: row.key_id,
        valid_from: row.valid_from,
        valid_until: row.valid_until,
        after_sequence: row.after_sequence as u64,
        created: row.created,
        status: status.into(),
        revoked_at: row.revoked_at,
        reason_code: row.reason_code,
    }
}

fn delegation(ws: &Workspace, id: &str) -> Result<DelegationView> {
    let row = ws
        .db
        .query_row(&format!("SELECT {DELEGATION_COLUMNS} FROM delegations WHERE delegation_id = ?1"), params![id], delegation_row)
        .optional()
        .map_err(sql)?
        .ok_or_else(|| Error::new(Code::NotFound, format!("delegation {id} does not exist")))?;
    Ok(delegation_view(row, ws.now().ok()))
}

/// Delegations granted for a collection, newest first, with their status now.
pub fn list_delegations(ws: &Workspace, collection: &str) -> Result<Vec<DelegationView>> {
    let col = load_collection(ws, collection)?;
    let now = ws.now().ok();
    let mut stmt =
        ws.db.prepare(&format!("SELECT {DELEGATION_COLUMNS} FROM delegations WHERE collection = ?1 ORDER BY created DESC, delegation_id")).map_err(sql)?;
    let rows = stmt.query_map(params![col.slug], delegation_row).map_err(sql)?.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)?;
    Ok(rows.into_iter().map(|r| delegation_view(r, now)).collect())
}

/// Delegates whose authority was revoked for a collection, with the earliest revocation time.
pub fn revoked_delegates(ws: &Workspace, slug: &str) -> Result<Vec<(String, Timestamp)>> {
    let mut stmt = ws
        .db
        .prepare("SELECT delegate, MIN(revoked_at) FROM delegations WHERE collection = ?1 AND revoked_at IS NOT NULL GROUP BY delegate ORDER BY delegate")
        .map_err(sql)?;
    let rows: Vec<(String, String)> =
        stmt.query_map(params![slug], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    rows.into_iter().map(|(n, at)| Ok((n, Timestamp::parse(&at)?))).collect()
}

fn active_delegation(ws: &Workspace, slug: &str, delegate: &str) -> Result<Option<DelegationRow>> {
    let now = ws.now()?.format();
    ws.db
        .query_row(
            &format!(
                "SELECT {DELEGATION_COLUMNS} FROM delegations WHERE collection = ?1 AND delegate = ?2 AND revoked_at IS NULL AND valid_from <= ?3 AND valid_until >= ?3 ORDER BY valid_until DESC, created DESC LIMIT 1"
            ),
            params![slug, delegate, now],
            delegation_row,
        )
        .optional()
        .map_err(sql)
}

/// Whether `delegate` may publish routine releases of the collection now.
pub fn has_active_delegation(ws: &Workspace, slug: &str, delegate: &str) -> Result<bool> {
    Ok(active_delegation(ws, slug, delegate)?.is_some())
}

/// Sign and publish a routine release as an active delegate. The release carries the
/// delegation; it is checked against the collection's trust reference before it is written.
pub(crate) fn publish_delegated(ws: &mut Workspace, col: &CollectionRow, identity: &Identity, kit: &[SupportFile]) -> Result<ReleaseSummary> {
    let row = active_delegation(ws, &col.slug, &identity.name)?
        .ok_or_else(|| Error::new(Code::RoleRequired, format!("{} holds no active delegation for {}", identity.name, col.slug)))?;
    if crate::policy::has_draft(ws, &col.slug)? {
        return Err(Error::new(
            Code::DelegationScopeExceeded,
            format!("{} has a pending policy change; only a release its custodians sign publishes it, never a delegate", col.slug),
        ));
    }
    let key = signing_key(ws, identity)?;
    let created = ws.now()?;
    let mut prepared = prepare_release(ws, col, created, &[], kit)?;
    if prepared.sequence <= row.after_sequence as u64 {
        return Err(Error::new(Code::DelegationScopeExceeded, format!("the delegation covers releases after {}", row.after_sequence)));
    }
    let seq = prepared.sequence;
    let manifest_path = ReleaseDoc::manifest_path(seq);
    let signature = key.sign_manifest(&manifest_path, &prepared.built.manifest, created);
    let custodian_sigs: Vec<SignatureDoc> = serde_json::from_str(&row.signatures).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    let evidence = DelegationEvidence {
        path: ReleaseDoc::delegation_path(seq),
        document: row.document.clone(),
        signatures: evidence_signatures(&custodian_sigs, |s| ReleaseDoc::delegation_signature_path(seq, &s.key_id))?,
    };
    let anchor = own_trust(ws, &col.slug, false)?.anchors.remove(0);
    let own_signature =
        vec![(format!("{}/signatures/{}.json", ReleaseDoc::dir(seq), signature.key_id.replace(':', "-")), strict_json::to_document_bytes(&signature)?)];
    let auth =
        authenticate_release(&anchor, &manifest_path, &prepared.built.manifest, &prepared.built.release, &own_signature, std::slice::from_ref(&evidence));
    if !auth.authenticated {
        let reasons: Vec<String> = auth.findings.iter().filter(|f| f.severity == Severity::Error).map(|f| format!("{}: {}", f.code, f.message)).collect();
        return Err(Error::new(
            Code::DelegationInvalid,
            format!("a release signed under this delegation would not verify ({}); ask the custodians for a new delegation", reasons.join("; ")),
        ));
    }
    prepared.built.delegation = Some(evidence);
    publish_release(ws, col, prepared, &[signature], &format!("{} (delegated)", identity.name), Some(&row.delegation_id))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelegationRevocation {
    pub collection: String,
    pub delegate: String,
    pub key_id: String,
    pub revoked_at: String,
    pub reason_code: String,
    pub delegations_revoked: usize,
    /// A fresh custodian release when the active release was signed by the revoked delegate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<ReleaseSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<ProposalView>,
    pub next_step: String,
}

/// Revoke a delegate's authority at once (any one curator may reduce authority). The next trust
/// reference lists the delegate key as revoked, so nothing it signs counts any more; when the
/// active release is the delegate's, the custodians publish a fresh one.
pub fn undelegate(ws: &mut Workspace, collection: &str, actor: &str, delegate: &str, reason_code: &str, kit: &[SupportFile]) -> Result<DelegationRevocation> {
    let _lease = ws.lease("delegation")?;
    let col = load_collection(ws, collection)?;
    authorize(ws, actor, Capability::RevokeDelegation, Some(&col))?;
    if reason_code.is_empty() || !reason_code.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') {
        return Err(Error::new(Code::Usage, "reason codes are UPPER_SNAKE_CASE, e.g. KEY_COMPROMISED; do not include personal data"));
    }
    let identity = load_identity(ws, delegate)?;
    let now = ws.now()?;
    let revoked = ws
        .db
        .execute(
            "UPDATE delegations SET revoked_at = ?1, revoked_by = ?2, reason_code = ?3 WHERE collection = ?4 AND delegate = ?5 AND revoked_at IS NULL",
            params![now.format(), actor, reason_code, col.slug, delegate],
        )
        .map_err(sql)?;
    if revoked == 0 {
        let any: bool = ws
            .db
            .query_row("SELECT 1 FROM delegations WHERE collection = ?1 AND delegate = ?2 LIMIT 1", params![col.slug, delegate], |_| Ok(true))
            .optional()
            .map_err(sql)?
            .unwrap_or(false);
        return Err(if any {
            Error::new(Code::InvalidState, format!("{delegate}'s delegations for {} are already revoked", col.slug))
        } else {
            Error::new(Code::NotFound, format!("{delegate} holds no delegation for {}", col.slug))
        });
    }
    let mut stmt = ws.db.prepare("SELECT proposal_id, detail FROM proposals WHERE collection = ?1 AND state = 'open' AND kind = 'delegation'").map_err(sql)?;
    let pending: Vec<(String, String)> =
        stmt.query_map(params![col.slug], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    drop(stmt);
    for (id, detail) in pending {
        if serde_json::from_str::<ProposalDetail>(&detail).ok().and_then(|d| d.delegate).as_deref() == Some(delegate) {
            mark_one_stale(ws, &id, &format!("{delegate}'s delegation was revoked"))?;
        }
    }
    ws.event(
        "collection.delegation_revoked",
        actor,
        &col.collection_id,
        "ok",
        serde_json::json!({"delegate": delegate, "key_id": identity.key_id, "reason_code": reason_code, "at": now.format(), "delegations": revoked}),
    )?;
    let latest_delegation: Option<String> = ws
        .db
        .query_row("SELECT delegation_id FROM releases WHERE collection = ?1 ORDER BY sequence DESC LIMIT 1", params![col.slug], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional()
        .map_err(sql)?
        .flatten();
    let latest_by_delegate = match latest_delegation {
        Some(id) => ws
            .db
            .query_row("SELECT delegate FROM delegations WHERE delegation_id = ?1", params![id], |r| r.get::<_, String>(0))
            .optional()
            .map_err(sql)?
            .is_some_and(|d| d == delegate),
        None => false,
    };
    let (release, proposal) = if latest_by_delegate {
        match create_release(ws, &col.slug, actor, kit) {
            Ok(ReleaseOutcome::Published(r)) => (Some(*r), None),
            Ok(ReleaseOutcome::Proposed(p)) => (None, Some(*p)),
            Err(e) if e.code == Code::NothingToRelease => (None, None),
            Err(e) => return Err(e),
        }
    } else {
        (None, None)
    };
    let trust = own_trust(ws, &col.slug, true)?;
    write_atomic(&ws.trust_path(&col.slug), &strict_json::to_document_bytes(&trust)?)?;
    let next_step = match (&release, &proposal) {
        (_, Some(p)) => format!(
            "The active release was signed by {delegate}. Custodians must sign the fresh release (proposal {}), then export the new trust reference (4eve trust export) and deliver it with its fingerprint.",
            p.proposal_id
        ),
        _ => "Export the new trust reference (4eve trust export) and deliver it with its fingerprint through an independent channel. Readers who keep an older reference still accept the delegate's releases until its delegation expires.".into(),
    };
    Ok(DelegationRevocation {
        collection: col.slug,
        delegate: delegate.to_owned(),
        key_id: identity.key_id,
        revoked_at: now.format(),
        reason_code: reason_code.to_owned(),
        delegations_revoked: revoked,
        release,
        proposal,
        next_step,
    })
}

/// Active delegations whose custodian signatures no longer meet the collection's trust
/// reference (for example after a key revocation or a higher threshold): their delegates can no
/// longer publish until the custodians issue a new delegation.
pub fn delegations_needing_renewal(ws: &Workspace, slug: &str) -> Result<Vec<String>> {
    let anchor = own_trust(ws, slug, false)?.anchors.remove(0);
    let now = ws.now()?.format();
    let mut stmt = ws
        .db
        .prepare(&format!("SELECT {DELEGATION_COLUMNS} FROM delegations WHERE collection = ?1 AND revoked_at IS NULL AND valid_until >= ?2"))
        .map_err(sql)?;
    let rows = stmt.query_map(params![slug, now], delegation_row).map_err(sql)?.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)?;
    let mut out = Vec::new();
    for row in rows {
        let sigs: Vec<SignatureDoc> = serde_json::from_str(&row.signatures).unwrap_or_default();
        let evidence = DelegationEvidence {
            path: DELEGATION_SIGNED_PATH.into(),
            document: row.document.clone(),
            signatures: evidence_signatures(&sigs, |s| format!("signatures/{}.json", s.key_id.replace(':', "-")))?,
        };
        if check_delegation(&anchor, &evidence, None).doc.is_none() {
            out.push(format!("{} ({})", row.delegation_id, row.delegate));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Offline signing by custodians on their own devices
// ---------------------------------------------------------------------------

/// `proposal.json` of an exported proposal: what to sign and why.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposalFile {
    pub schema: String,
    pub proposal_id: String,
    pub collection_id: String,
    pub collection_title: String,
    pub kind: String,
    /// The file in this directory holding the exact bytes to sign.
    pub document: String,
    pub signed_path: String,
    pub context: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u64>,
    pub created: String,
    pub requirement: Requirement,
    pub detail: ProposalDetail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportSummary {
    pub proposal_id: String,
    pub output: String,
    pub sha256: String,
    pub files: usize,
    pub next_step: String,
}

/// Write an open proposal for review and signing on a custodian's own device.
pub fn export(ws: &mut Workspace, id: &str, output: &Path) -> Result<ExportSummary> {
    let row = load_row(ws, id)?;
    require_open(&row)?;
    if is_occupied(output) {
        return Err(Error::new(Code::DestinationExists, format!("{} already exists", output.display())));
    }
    let view = load(ws, id)?;
    let col = load_collection(ws, &row.collection)?;
    let document = if row.kind == KIND_DELEGATION { "delegation.json" } else { "release.json" };
    let file = ProposalFile {
        schema: PROPOSAL_SCHEMA.into(),
        proposal_id: row.proposal_id.clone(),
        collection_id: col.collection_id.clone(),
        collection_title: col.title.clone(),
        kind: row.kind.clone(),
        document: document.into(),
        signed_path: row.signed_path.clone(),
        context: row.context.clone(),
        sha256: row.sha256.clone(),
        sequence: view.sequence,
        created: row.created.clone(),
        requirement: view.requirement.clone(),
        detail: row.detail.clone(),
    };
    write_new(&output.join("proposal.json"), &strict_json::to_document_bytes(&file)?)?;
    write_new(&output.join(document), &row.document)?;
    let mut files = 2;
    let review = ws.proposal_dir(id);
    for sub in ["segments", "files"] {
        if let Ok((list, _)) = four_eve_core::fsutil::list_files(&review.join(sub)) {
            for rel in list {
                let bytes = std::fs::read(rel_join(&review.join(sub), &rel)).map_err(|e| Error::io(&rel, &e))?;
                write_new(&rel_join(&output.join(sub), &rel), &bytes)?;
                files += 1;
            }
        }
    }
    std::fs::create_dir_all(output.join("signatures")).map_err(|e| Error::io(output.display(), &e))?;
    let what = match row.kind.as_str() {
        KIND_DELEGATION => format!(
            "a delegation: {} may sign routine releases alone until {}",
            row.detail.delegate.as_deref().unwrap_or("?"),
            row.detail.valid_until.as_deref().unwrap_or("?")
        ),
        KIND_CUSTODIANS => format!("release {} with a change of custodians ({})", view.sequence.unwrap_or(0), describe_change(row.detail.change.as_ref())),
        _ => format!("release {}", view.sequence.unwrap_or(0)),
    };
    let readme = format!(
        "4Eve Library signing proposal {id}\n\nCollection: {} ({})\nProposal:   {what}\nDocument:   {document} (SHA-256 {})\nRule:       {}\n\nReview before signing: {document}{}.\nOn your own device, with your own workspace and key:\n  4eve sign <this directory> --as <your identity> --root <your workspace>\nThe detached signature is written to signatures/. Return the directory (or that file) to\nthe coordinator, who attaches it with:\n  4eve proposal attach {id} --from <this directory>\nNever sign a proposal you have not reviewed. A signature covers exactly these bytes.\n",
        col.title,
        col.collection_id,
        row.sha256,
        view.still_needed,
        if row.kind == KIND_DELEGATION { "" } else { " and the catalog records in segments/" },
    );
    write_new(&output.join("README.txt"), readme.as_bytes())?;
    ws.event("proposal.exported", "-", id, "ok", serde_json::json!({"collection": col.slug, "files": files + 1}))?;
    Ok(ExportSummary {
        proposal_id: id.to_owned(),
        output: output.display().to_string(),
        sha256: row.sha256,
        files: files + 1,
        next_step: format!(
            "Give the directory to the custodian; they run `4eve sign <dir> --as <identity>` on their own device, then you run `4eve proposal attach {id} --from <dir>`."
        ),
    })
}

fn describe_change(change: Option<&CustodianChange>) -> String {
    let Some(c) = change else { return "none".into() };
    let mut parts = Vec::new();
    if !c.add.is_empty() {
        parts.push(format!("add {}", c.add.join(", ")));
    }
    if !c.remove.is_empty() {
        parts.push(format!("retire {}", c.remove.join(", ")));
    }
    if let Some(t) = c.threshold {
        parts.push(format!("threshold {t}"));
    }
    parts.join("; ")
}

/// What a custodian reviewed and signed on their own device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineSignature {
    pub proposal_id: String,
    pub collection_id: String,
    pub collection_title: String,
    pub kind: String,
    pub sha256: String,
    pub signer: String,
    pub key_id: String,
    pub signature_file: String,
    /// Human-readable review of what the signature approves.
    pub review: Vec<String>,
}

/// Review an exported proposal and sign it with a key held in *this* workspace (the custodian's
/// own device). The coordinator's workspace is never needed. Refuses when the document does not
/// match `proposal.json` or the review copy is incomplete.
pub fn sign_offline(ws: &mut Workspace, dir: &Path, signer: &str, output: Option<&Path>) -> Result<OfflineSignature> {
    let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| Error::io(dir.join(name).display(), &e));
    let file: ProposalFile = strict_json::parse_typed(&read("proposal.json")?, &Limits::DOCUMENT)?;
    check_schema(&file.schema, PROPOSAL_SCHEMA)?;
    if !["release.json", "delegation.json"].contains(&file.document.as_str()) {
        return Err(Error::new(Code::SchemaInvalid, "proposal.json names an unexpected document"));
    }
    let document = read(&file.document)?;
    if Sha256Digest::of_bytes(&document).hex() != file.sha256 {
        return Err(Error::new(Code::SignatureDigestMismatch, format!("{} does not match the digest in proposal.json; do not sign it", file.document)));
    }
    let mut review = vec![format!("Collection: {} ({})", file.collection_title, file.collection_id)];
    match file.kind.as_str() {
        KIND_DELEGATION => {
            if file.context != DELEGATION_CONTEXT || file.signed_path != DELEGATION_SIGNED_PATH {
                return Err(Error::new(Code::SchemaInvalid, "a delegation is signed in the delegation context only"));
            }
            let doc: DelegationDoc = strict_json::parse_typed(&document, &Limits::DOCUMENT)?;
            check_schema(&doc.schema, schema::DELEGATION)?;
            if doc.collection_id != file.collection_id {
                return Err(Error::new(Code::DelegationInvalid, "the delegation names another collection"));
            }
            review.push(format!(
                "Delegation: {} ({}) may sign routine {} releases after release {} alone, from {} until {}",
                doc.delegate.name.as_deref().unwrap_or("unnamed"),
                doc.delegate.key_id,
                doc.audiences.join("/"),
                doc.after_sequence,
                doc.valid_from.format(),
                doc.valid_until.format()
            ));
        }
        KIND_RELEASE | KIND_CUSTODIANS => {
            let seq = file.sequence.ok_or_else(|| Error::new(Code::SchemaInvalid, "a release proposal names its sequence"))?;
            if file.context != SIGNATURE_CONTEXT || file.signed_path != ReleaseDoc::manifest_path(seq) {
                return Err(Error::new(Code::SchemaInvalid, "a release is signed in the release context at its manifest path"));
            }
            let release = parse_release(&document)?;
            validate_release(&release, seq)?;
            if release.collection.id != file.collection_id {
                return Err(Error::new(Code::SchemaInvalid, "the release names another collection"));
            }
            let mut catalog = Catalog::default();
            let prefix = format!("{}/", ReleaseDoc::dir(seq));
            for segment in &release.segments {
                let path = rel_join(dir, segment.path.strip_prefix(&prefix).unwrap_or(&segment.path));
                if check_file(&path, &segment.sha256, segment.bytes) != FileCheck::Valid {
                    return Err(Error::new(Code::SegmentMissing, format!("the review copy lacks a valid {}; it cannot be reviewed", segment.path)));
                }
                let bytes = std::fs::read(&path).map_err(|e| Error::io(path.display(), &e))?;
                catalog.add_segment(&bytes)?;
            }
            review.push(format!(
                "Release {seq} created {} after {}",
                release.created.format(),
                release.predecessor.as_ref().map_or_else(|| "no earlier release".to_owned(), |p| format!("release {} ({})", p.sequence, p.sha256))
            ));
            if file.kind == KIND_CUSTODIANS {
                review.push(format!("Custodian change: {}", describe_change(file.detail.change.as_ref())));
            }
            let mut editions: Vec<_> = catalog.editions.values().collect();
            editions.sort_by(|a, b| a.title.cmp(&b.title));
            review.push(format!("{} edition(s), {} object(s) ({} bytes):", editions.len(), release.objects.count, release.objects.bytes));
            review.extend(editions.iter().map(|e| format!("  {} [{}] {}", e.title, e.language, e.id)));
            review.extend(release.withdrawn.iter().map(|w| format!("  withdrawn: {} ({})", w.target, w.reason_code)));
        }
        other => return Err(Error::new(Code::SchemaInvalid, format!("unknown proposal kind {other:?}"))),
    }
    let identity = load_identity(ws, signer)?;
    require_role(&identity, "curator")?;
    let key = signing_key(ws, &identity)?;
    let sig = key.sign_with_context(&file.context, &file.signed_path, &document, ws.now()?);
    let target = output.map(Path::to_path_buf).unwrap_or_else(|| dir.join("signatures").join(format!("{}.json", sig.key_id.replace(':', "-"))));
    write_new(&target, &strict_json::to_document_bytes(&sig)?)?;
    ws.event(
        "proposal.signed_offline",
        signer,
        &file.proposal_id,
        "ok",
        serde_json::json!({"collection_id": file.collection_id, "kind": file.kind, "sha256": file.sha256}),
    )?;
    Ok(OfflineSignature {
        proposal_id: file.proposal_id,
        collection_id: file.collection_id,
        collection_title: file.collection_title,
        kind: file.kind,
        sha256: file.sha256,
        signer: identity.name,
        key_id: sig.key_id,
        signature_file: target.display().to_string(),
        review,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_transition_needs_both_rules_and_every_incoming_custodian() {
        let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let req = Requirement {
            threshold: 2,
            custodians: names(&["a", "b", "c"]),
            next_threshold: Some(2),
            next_custodians: Some(names(&["b", "c", "d"])),
            must_sign: names(&["d"]),
        };
        assert!(!req.check(&set(&["a", "b"])).0, "the incoming custodian must sign");
        assert!(!req.check(&set(&["a", "d"])).0, "only one current custodian");
        assert!(req.check(&set(&["a", "b", "d"])).0);
        assert!(req.check(&set(&["b", "c", "d"])).0);
        assert_eq!(
            req.check(&set(&["a"])).1,
            "d (each incoming custodian signs, proving they hold their key); 1 more of the current custodians (b, c); 1 more of the incoming custodian set (b, c)"
        );
        assert!(req.eligible("a") && req.eligible("d") && !req.eligible("e"));
        let plain = Requirement { threshold: 1, custodians: names(&["a"]), next_threshold: None, next_custodians: None, must_sign: Vec::new() };
        assert_eq!(plain.check(&set(&["a"])), (true, "nothing; the rule is met".to_owned()));
        assert!(!plain.check(&set(&["z"])).0, "signers outside the rule never count");
    }
}
