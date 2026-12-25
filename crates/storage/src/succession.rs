//! Continuity of a collection's signing authority.
//!
//! * **Handoff** (planned): a custodian change that retires the outgoing curator and adds the
//!   incoming one through a transition release signed under both the current and the next rule
//!   (`proposals`), so it verifies with both the previous and the next trust reference.
//!   Afterwards the outgoing key is trusted only for releases created up to that transition.
//! * **Succession** (authority unavailable): a new collection with its own identifier and keys
//!   continues from the predecessor's last authenticated release. Its releases carry a
//!   `successor_of` link; readers decide explicitly whether to trust it. Every carried-over
//!   item returns to review, and the predecessor's withdrawals stay in force.

use crate::access::{Capability, authorize};
use crate::identity::{KIND_EXTERNAL, NewCollection, create_collection, load_collection, load_identity};
use crate::import::staged_file;
use crate::proposals::{CustodianChange, KIND_CUSTODIANS, KIND_RELEASE, ProposalView, mark_stale, open_custodians};
use crate::release::{ReleaseOutcome, ReleaseSummary, create_release, own_trust};
use crate::workspace::{Workspace, sql};
use four_eve_core::digest::{FileCheck, check_file};
use four_eve_core::error::{Code, Error, Finding, Result};
use four_eve_core::fsutil::{copy_verified, write_atomic};
use four_eve_core::ids::{derived_id, prefix, random_id};
use four_eve_core::model::{ReleaseRef, Review, SuccessorLink, TrustDoc};
use four_eve_core::strict_json;
use four_eve_core::verify::{Outcome, VerifyOptions, verify_bundle_detailed};
use four_eve_core::writer::SupportFile;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandoffSummary {
    pub collection: String,
    pub collection_id: String,
    pub from: String,
    pub to: String,
    /// The co-signed transition release.
    pub release: ReleaseSummary,
    /// The outgoing key stays trusted for releases created up to this instant.
    pub retired_key_valid_until: String,
    pub next_step: String,
}

/// A handoff completes at once when both keys are here and the threshold allows; otherwise a
/// proposal waits for the remaining custodians (or the incoming curator's detached signature).
#[derive(Debug, Clone)]
pub enum HandoffOutcome {
    Completed(Box<HandoffSummary>),
    Pending(Box<ProposalView>),
}

/// Hand a collection from `actor` to `to`: a custodian change that retires `actor` and adds
/// `to`, through a transition release signed under both the current and the next rule.
pub fn handoff(ws: &mut Workspace, collection: &str, actor: &str, to: &str, kit: &[SupportFile]) -> Result<HandoffOutcome> {
    let _lease = ws.lease("handoff")?;
    let col = load_collection(ws, collection)?;
    authorize(ws, actor, Capability::HandOff, Some(&col))?;
    let change = CustodianChange { add: vec![to.to_owned()], remove: vec![actor.to_owned()], threshold: None, label: "handoff".into() };
    let mut outcome = open_custodians(ws, &col, actor, change, kit)?;
    if outcome.release.is_none() && load_identity(ws, to)?.kind != KIND_EXTERNAL {
        // The incoming curator proves possession of the key by signing the transition.
        outcome = crate::proposals::sign(ws, &outcome.proposal.proposal_id, to, kit)?;
    }
    let Some(release) = outcome.release else { return Ok(HandoffOutcome::Pending(Box::new(outcome.proposal))) };
    Ok(HandoffOutcome::Completed(Box::new(HandoffSummary {
        collection: col.slug,
        collection_id: col.collection_id,
        from: actor.to_owned(),
        to: to.to_owned(),
        retired_key_valid_until: release.created.clone(),
        release,
        next_step: "Export the new trust reference (4eve trust export) and deliver it with its fingerprint through an independent channel. Releases after the transition verify only with the new reference.".into(),
    })))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RevocationSummary {
    pub collection: String,
    pub collection_id: String,
    pub revoked: String,
    pub key_id: String,
    pub revoked_at: String,
    pub reason_code: String,
    pub remaining_curators: Vec<String>,
    /// A fresh release signed by the revoking curator, so the active release never depends on
    /// the revoked key. `None` when the collection has nothing to release yet, or when the
    /// remaining custodians must still sign it (see `proposal`).
    pub release: Option<ReleaseSummary>,
    /// With a threshold above 1: the fresh release awaiting the remaining custodians.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<ProposalView>,
    /// Open proposals that can no longer be published as signed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposals_stale: Vec<String>,
    /// Active delegations that relied on the revoked key and no longer verify.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delegations_needing_renewal: Vec<String>,
    pub next_step: String,
}

/// Revoke a curator's key for a collection (lost or compromised). A *different* current curator
/// acts; at least one curator remains (otherwise continue with a successor collection). No
/// signature by the revoked key counts in trust references exported afterwards.
pub fn revoke(ws: &mut Workspace, collection: &str, name: &str, actor: &str, reason_code: &str, kit: &[SupportFile]) -> Result<RevocationSummary> {
    let _lease = ws.lease("revocation")?;
    let col = load_collection(ws, collection)?;
    authorize(ws, actor, Capability::RevokeKey, Some(&col))?;
    if actor == name {
        return Err(Error::new(Code::SeparationOfDutiesRequired, "a key is revoked by a different curator; to step down, hand the collection off"));
    }
    if reason_code.is_empty() || !reason_code.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') {
        return Err(Error::new(Code::Usage, "reason codes are UPPER_SNAKE_CASE, e.g. KEY_COMPROMISED; do not include personal data"));
    }
    if col.revoked.iter().any(|r| r.name == name) {
        return Err(Error::new(Code::InvalidState, format!("{name}'s key is already revoked for {}", col.slug)));
    }
    if !col.curators.iter().any(|c| c == name) && !col.retired.iter().any(|r| r.name == name) {
        return Err(Error::new(Code::NotFound, format!("{name} holds no key for {}", col.slug)));
    }
    let identity = crate::identity::load_identity(ws, name)?;
    let now = ws.now()?;
    let curators: Vec<String> = col.curators.iter().filter(|c| *c != name).cloned().collect();
    let mut revoked = col.revoked.clone();
    revoked.push(crate::identity::RevokedKey { name: name.to_owned(), at: now, reason_code: reason_code.to_owned() });
    ws.db
        .execute(
            "UPDATE collections SET curators = ?1, revoked = ?2 WHERE slug = ?3",
            params![serde_json::to_string(&curators).unwrap_or_default(), serde_json::to_string(&revoked).unwrap_or_default(), col.slug],
        )
        .map_err(sql)?;
    ws.event(
        "collection.key_revoked",
        actor,
        &col.collection_id,
        "ok",
        serde_json::json!({"revoked": name, "key_id": identity.key_id, "reason_code": reason_code, "at": now.format()}),
    )?;
    let proposals_stale = mark_stale(ws, &col.slug, &[KIND_RELEASE, KIND_CUSTODIANS], &format!("{name}'s key was revoked"))?;
    let reachable = curators.len() >= col.threshold as usize;
    let (release, proposal) = if !reachable {
        (None, None)
    } else {
        match create_release(ws, &col.slug, actor, kit) {
            Ok(ReleaseOutcome::Published(r)) => (Some(*r), None),
            Ok(ReleaseOutcome::Proposed(p)) => (None, Some(*p)),
            Err(e) if e.code == Code::NothingToRelease => (None, None),
            Err(e) => return Err(e),
        }
    };
    let trust = own_trust(ws, &col.slug, true)?;
    write_atomic(&ws.trust_path(&col.slug), &strict_json::to_document_bytes(&trust)?)?;
    let delegations_needing_renewal = crate::proposals::delegations_needing_renewal(ws, &col.slug)?;
    let next_step = if !reachable {
        format!(
            "Only {} curator(s) remain but releases need {} signatures, so this collection can no longer publish. Continue it with a successor collection (4eve collection succeed) and export the new trust reference so readers stop trusting the revoked key.",
            curators.len(),
            col.threshold
        )
    } else if let Some(p) = &proposal {
        format!(
            "The remaining custodians must sign the fresh release (proposal {}: {}). Then export the new trust reference (4eve trust export) and deliver it with its fingerprint through an independent channel.",
            p.proposal_id, p.still_needed
        )
    } else {
        "Export the new trust reference (4eve trust export) and deliver it with its fingerprint through an independent channel. Readers who keep an older reference still trust the revoked key.".into()
    };
    Ok(RevocationSummary {
        collection: col.slug,
        collection_id: col.collection_id,
        revoked: name.to_owned(),
        key_id: identity.key_id,
        revoked_at: now.format(),
        reason_code: reason_code.to_owned(),
        remaining_curators: curators,
        release,
        proposal,
        proposals_stale,
        delegations_needing_renewal,
        next_step,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuccessionSummary {
    pub collection: String,
    pub collection_id: String,
    pub successor_of: SuccessorLink,
    pub predecessor_outcome: Outcome,
    pub import_id: String,
    pub staged: usize,
    pub objects_carried: usize,
    /// Artifacts listed without bytes because no verified copy was present in the predecessor.
    pub not_carried: Vec<String>,
    pub skipped: Vec<String>,
    pub withdrawals_kept: usize,
}

/// Start a successor collection from a copy of the predecessor's last release, authenticated
/// with the predecessor's trust reference. The successor gets a new identifier and the keys of
/// its own curators; nothing is published until its reviewers approve each item again.
pub fn succeed(ws: &mut Workspace, from: &Path, trust: &TrustDoc, spec: &NewCollection<'_>, statement: &str, actor: &str) -> Result<SuccessionSummary> {
    let _lease = ws.lease("succession")?;
    authorize(ws, actor, Capability::StartSuccessor, None)?;
    if !spec.curators.iter().any(|c| c == actor) {
        return Err(Error::new(Code::RoleRequired, format!("{actor} must be a curator of the successor collection")));
    }
    if statement.trim().is_empty() {
        return Err(Error::new(Code::Usage, "a succession statement is required (who continues the collection and why)"));
    }
    let now = ws.now()?;
    let (report, verified) = verify_bundle_detailed(from, trust, &VerifyOptions { now: Some(now), skip_object_digests: false });
    let verified = match verified {
        Some(v) if report.outcome != Outcome::Invalid => v,
        _ => {
            let codes: Vec<&str> = report.findings.iter().filter(|f| f.severity == four_eve_core::Severity::Error).map(|f| f.code.as_str()).collect();
            return Err(Error::new(
                Code::SignatureThresholdNotMet,
                format!("the predecessor copy is not authenticated by the supplied trust reference ({})", codes.join(", ")),
            ));
        }
    };
    let catalog = &verified.catalog;
    let link = SuccessorLink {
        collection_id: verified.release.collection.id.clone(),
        release: ReleaseRef { sequence: verified.release.sequence, sha256: verified.digest.clone() },
        statement: statement.trim().to_owned(),
    };
    let row = create_collection(ws, spec)?;
    ws.db
        .execute("UPDATE collections SET successor_of = ?1 WHERE slug = ?2", params![serde_json::to_string(&link).unwrap_or_default(), row.slug])
        .map_err(sql)?;
    let import_id = random_id(prefix::IMPORT)?;
    for work in catalog.works.values() {
        ws.db
            .execute(
                "INSERT OR REPLACE INTO works(collection, work_id, record) VALUES (?1,?2,?3)",
                params![row.slug, work.id, serde_json::to_string(work).unwrap_or_default()],
            )
            .map_err(sql)?;
    }
    let origin = format!("{} release {} (sha256 {})", link.collection_id, link.release.sequence, link.release.sha256.hex());
    let (mut staged, mut objects_carried, mut not_carried, mut skipped) = (0, 0, Vec::new(), Vec::new());
    for edition in catalog.editions.values() {
        let Some(rights) = catalog.rights_for_edition(edition).first().map(|r| (*r).clone()) else {
            skipped.push(format!("{} — no rights record", edition.id));
            continue;
        };
        let mut rights = rights;
        rights.review = Review { status: "pending".into(), reviewer: None, decided: None, reason_code: Some("SUCCESSION_REVIEW".into()) };
        let mut edition = edition.clone();
        edition.extensions.remove("x-4eve-first-release");
        let mut artifacts = Vec::new();
        for artifact in catalog.artifacts_of(&edition.id) {
            let mut artifact = artifact.clone();
            let source = artifact.sha256.object_path().split('/').fold(from.to_path_buf(), |p, c| p.join(c));
            if artifact.included && check_file(&source, &artifact.sha256, artifact.bytes) == FileCheck::Valid {
                let staged_path = staged_file(ws, &import_id, artifact.sha256.hex());
                if !staged_path.exists() {
                    if let Some(parent) = staged_path.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
                    }
                    copy_verified(&source, &staged_path, &artifact.sha256, artifact.bytes)?;
                    objects_carried += 1;
                }
            } else {
                artifact.extensions.insert("x-4eve-custody".into(), serde_json::json!("not-held"));
                not_carried.push(catalog.describe_artifact(&artifact.id));
            }
            artifact.included = false;
            artifacts.push(artifact);
        }
        let findings = vec![Finding::info(
            Code::SuccessionReviewRequired,
            &edition.id,
            format!("carried over from {origin}; rights and description must be reviewed again before release"),
        )];
        let item_id = derived_id(prefix::ITEM, &[&row.collection_id, &edition.id]);
        ws.db
            .execute(
                "INSERT INTO items(item_id, collection, import_id, edition_id, state, edition, artifacts, rights, findings, imported_by, created, updated) VALUES (?1,?2,?3,?4,'staged',?5,?6,?7,?8,?9,?10,?10)",
                params![
                    item_id,
                    row.slug,
                    import_id,
                    edition.id,
                    serde_json::to_string(&edition).unwrap_or_default(),
                    serde_json::to_string(&artifacts).unwrap_or_default(),
                    serde_json::to_string(&rights).unwrap_or_default(),
                    serde_json::to_string(&findings).unwrap_or_default(),
                    actor,
                    now.format()
                ],
            )
            .map_err(sql)?;
        staged += 1;
    }
    for w in &verified.release.withdrawn {
        ws.db
            .execute(
                "INSERT OR IGNORE INTO tombstones(collection, target, since_sequence, reason_code, at) VALUES (?1,?2,1,?3,?4)",
                params![row.slug, w.target, w.reason_code, now.format()],
            )
            .map_err(sql)?;
    }
    ws.db
        .execute(
            "INSERT INTO imports(import_id, collection, source_name, source_terms, provenance, manifest_sha256, actor, created, summary) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                import_id,
                row.slug,
                format!("predecessor collection {}", verified.release.collection.title),
                "Succession: records and rights carried from the predecessor's signed release; every item requires review",
                origin,
                link.release.sha256.hex(),
                actor,
                now.format(),
                serde_json::json!({"staged": staged, "objects_carried": objects_carried}).to_string()
            ],
        )
        .map_err(sql)?;
    ws.event(
        "collection.succession",
        actor,
        &row.collection_id,
        "ok",
        serde_json::json!({"successor_of": link, "staged": staged, "objects_carried": objects_carried, "not_carried": not_carried.len(), "withdrawals_kept": verified.release.withdrawn.len()}),
    )?;
    Ok(SuccessionSummary {
        collection: row.slug,
        collection_id: row.collection_id,
        successor_of: link,
        predecessor_outcome: report.outcome,
        import_id,
        staged,
        objects_carried,
        not_carried,
        skipped,
        withdrawals_kept: verified.release.withdrawn.len(),
    })
}
