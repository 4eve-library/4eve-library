//! Signed releases, trust references, exports and custody audits.

use crate::access::{Capability, authorize};
use crate::identity::{CollectionRow, load_collection, load_identity, signing_key};
use crate::review::each_item;
use crate::workspace::{Workspace, sql};
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::{FileCheck, Sha256Digest, check_file, hash_file};
use four_eve_core::error::{Code, Error, Finding, Result};
use four_eve_core::fsutil::{FsSpaceProbe, copy_verified, is_occupied, write_new};
use four_eve_core::model::{
    CollectionInfo, CuratorRef, Extensions, ROLE_DELEGATE, Record, ReleaseDoc, ReleaseKind, ReleaseRef, SignatureDoc, TrustAnchor, TrustDoc, TrustedKey,
    WithdrawnEntry, WorkRecord, action, permits_offline_distribution, schema,
};
use four_eve_core::restore::{FaultPlan, RestoreReport, RestoreRequest, restore};
use four_eve_core::strict_json;
use four_eve_core::verify::{VerificationReport, VerifyOptions, verify_bundle};
use four_eve_core::writer::{BuiltRelease, ReleaseInput, SupportFile, build_release, write_release};
use four_eve_policy::{evaluate, records_for_edition};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseSummary {
    pub collection: String,
    pub collection_id: String,
    pub sequence: u64,
    pub sha256: String,
    pub editions: usize,
    pub objects_included: u64,
    pub bytes_included: u64,
    pub metadata_only: Vec<String>,
    pub not_listed: Vec<Finding>,
    pub withdrawn: usize,
    pub signer: String,
    pub path: String,
    pub created: String,
}

fn last_release(ws: &Workspace, slug: &str) -> Result<Option<ReleaseRef>> {
    let mut stmt = ws.db.prepare("SELECT sequence, sha256 FROM releases WHERE collection = ?1 ORDER BY sequence DESC LIMIT 1").map_err(sql)?;
    let mut rows = stmt.query(params![slug]).map_err(sql)?;
    match rows.next().map_err(sql)? {
        Some(r) => {
            let seq: i64 = r.get(0).map_err(sql)?;
            let sha: String = r.get(1).map_err(sql)?;
            Ok(Some(ReleaseRef { sequence: seq as u64, sha256: Sha256Digest::parse(&sha)? }))
        }
        None => Ok(None),
    }
}

fn readme(col: &CollectionRow, sequence: u64) -> String {
    format!(
        "4Eve Library bundle\n===================\n\nCollection: {title}\nCollection ID: {id}\nRelease: {sequence}\n{demo}\nThis directory is a self-describing 4Eve Library bundle (format version 1).\nIt can be verified and read without the original organization, network access or database.\n\nFIRST STEPS\n1. Obtain the trusted reference (trust.json) through a channel independent of this\n   bundle, and compare its fingerprint with the published one. Never trust keys found\n   only inside this bundle.\n2. Verify:   python recovery/four_eve_recovery.py verify . --trust <path-to-trust.json>\n            (or) 4eve verify . --trust <path-to-trust.json>\n3. Read:     python recovery/four_eve_recovery.py list .\n            python recovery/four_eve_recovery.py read . <edition-id-or-title>\n4. Full recovery instructions: recovery/RECOVERY.txt\n\nLAYOUT\nformat.json                      format version and mandatory features\ncollection.json                  convenience pointer to the active release (not authoritative)\nreleases/<n>/release.json        signed manifest (authoritative)\nreleases/<n>/signatures/         detached Ed25519 signatures\nreleases/<n>/delegation/         delegation signed by custodians (releases signed by a delegate only)\nreleases/<n>/segments/*.ndjson   catalog records, named by SHA-256\nreleases/<n>/files/              authenticated copies of README, policies, licenses, recovery kit\nobjects/sha256/<xx>/<digest>     exact original bytes, named by SHA-256\nlocal/                           regenerable local state (indexes, reports); never authoritative\n",
        title = col.title,
        id = col.collection_id,
        demo = if col.demo { "\nDEMO COLLECTION: original sample works and TEST-ONLY permissions. Not a real library.\n" } else { "" },
    )
}

/// The trust reference for a workspace's own collection, derived from its curators' keys.
pub fn own_trust(ws: &Workspace, slug: &str, pin_latest: bool) -> Result<TrustDoc> {
    let col = load_collection(ws, slug)?;
    let mut keys = Vec::new();
    for curator in &col.curators {
        let identity = load_identity(ws, curator)?;
        keys.push(TrustedKey {
            key_id: identity.key_id,
            public_key: identity.public_key,
            name: Some(identity.name),
            roles: vec!["release".into()],
            valid_from: None,
            valid_until: None,
            revoked_at: None,
            extensions: Extensions::new(),
        });
    }
    // Former curators remain trusted for the releases they signed, never for later ones.
    for retired in &col.retired {
        let identity = load_identity(ws, &retired.name)?;
        if keys.iter().any(|k| k.key_id == identity.key_id) {
            continue;
        }
        keys.push(TrustedKey {
            key_id: identity.key_id,
            public_key: identity.public_key,
            name: Some(identity.name),
            roles: vec!["release".into()],
            valid_from: None,
            valid_until: Some(retired.until),
            revoked_at: None,
            extensions: Extensions::new(),
        });
    }
    // Revoked keys stay listed so readers learn of the revocation; none of their signatures count.
    for revoked in &col.revoked {
        let identity = load_identity(ws, &revoked.name)?;
        match keys.iter_mut().find(|k| k.key_id == identity.key_id) {
            Some(key) => key.revoked_at = Some(revoked.at),
            None => keys.push(TrustedKey {
                key_id: identity.key_id,
                public_key: identity.public_key,
                name: Some(identity.name),
                roles: vec!["release".into()],
                valid_from: None,
                valid_until: None,
                revoked_at: Some(revoked.at),
                extensions: Extensions::new(),
            }),
        }
    }
    // Delegates whose authority was revoked stay listed, so no release they sign counts.
    for (name, at) in crate::proposals::revoked_delegates(ws, &col.slug)? {
        let identity = load_identity(ws, &name)?;
        if keys.iter().any(|k| k.key_id == identity.key_id) {
            continue;
        }
        keys.push(TrustedKey {
            key_id: identity.key_id,
            public_key: identity.public_key,
            name: Some(identity.name),
            roles: vec![ROLE_DELEGATE.into()],
            valid_from: None,
            valid_until: None,
            revoked_at: Some(at),
            extensions: Extensions::new(),
        });
    }
    let latest = last_release(ws, &col.slug)?;
    Ok(TrustDoc {
        schema: schema::TRUST.to_owned(),
        label: format!("Trusted reference for {}{}", col.title, if col.demo { " (DEMO, test identities only)" } else { "" }),
        created: ws.now()?,
        anchors: vec![TrustAnchor {
            collection_id: col.collection_id,
            collection_title: Some(col.title),
            keys,
            threshold: col.threshold,
            pinned_release: if pin_latest { latest.clone() } else { None },
            min_sequence: if pin_latest { latest.map(|l| l.sequence) } else { None },
            extensions: Extensions::new(),
        }],
        extensions: Extensions::new(),
    })
}

/// A release built from the workspace but not yet signed or recorded.
pub struct PreparedRelease {
    pub built: BuiltRelease,
    pub sequence: u64,
    pub created: Timestamp,
    pub summary: ReleaseSummary,
    listed_items: Vec<String>,
    /// Items whose edition receives `x-4eve-first-release` when this release is published.
    first_release: Vec<String>,
    /// The collection settings this release publishes, and whether they come from a draft
    /// (applied when the release is published).
    policy: crate::policy::Settings,
    policy_from_draft: bool,
}

/// What `release create` did: published at once, or opened a proposal that needs more
/// custodian signatures (or the detached signature of a custodian whose key is held elsewhere).
#[derive(Debug, Clone)]
pub enum ReleaseOutcome {
    Published(Box<ReleaseSummary>),
    Proposed(Box<crate::proposals::ProposalView>),
}

impl ReleaseOutcome {
    /// The published release; an error when custodians still have to sign.
    pub fn published(self) -> Result<ReleaseSummary> {
        match self {
            ReleaseOutcome::Published(r) => Ok(*r),
            ReleaseOutcome::Proposed(p) => Err(Error::new(
                Code::InvalidState,
                format!("release {} awaits custodian signatures (proposal {}): {}", p.sequence.unwrap_or(0), p.proposal_id, p.still_needed),
            )),
        }
    }
}

/// Create the next release from approved and published items. A curator of a collection whose
/// threshold is 1 signs and publishes at once; with a higher threshold (or when the curator's
/// key is held outside this workspace) a proposal opens for the other custodians to sign. A
/// publisher with an active delegation signs and publishes routine releases alone.
pub fn create_release(ws: &mut Workspace, collection: &str, actor: &str, kit: &[SupportFile]) -> Result<ReleaseOutcome> {
    let _lease = ws.lease("release")?;
    let col = load_collection(ws, collection)?;
    let identity = authorize(ws, actor, Capability::CreateRelease, Some(&col))?;
    if !col.curators.iter().any(|c| c == actor) {
        return crate::proposals::publish_delegated(ws, &col, &identity, kit).map(|r| ReleaseOutcome::Published(Box::new(r)));
    }
    let key = match signing_key(ws, &identity) {
        Ok(key) => Some(key),
        Err(_) if identity.kind == crate::identity::KIND_EXTERNAL => None,
        Err(e) => return Err(e),
    };
    let created = ws.now()?;
    let prepared = prepare_release(ws, &col, created, &[], kit)?;
    if let Some(key) = key.as_ref().filter(|_| col.threshold <= 1) {
        let signature = key.sign_manifest(&ReleaseDoc::manifest_path(prepared.sequence), &prepared.built.manifest, created);
        return publish_release(ws, &col, prepared, &[signature], &identity.name, None).map(|r| ReleaseOutcome::Published(Box::new(r)));
    }
    let outcome = crate::proposals::open_release(ws, &col, &identity, key.as_ref(), prepared, None, kit)?;
    Ok(match outcome.release {
        Some(release) => ReleaseOutcome::Published(Box::new(release)),
        None => ReleaseOutcome::Proposed(Box::new(outcome.proposal)),
    })
}

/// One edition in a release preview.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditionLine {
    pub edition_id: String,
    pub title: String,
    pub language: String,
}

/// What `release create` would publish now, compared with the latest release, and who signs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleasePreview {
    pub summary: ReleaseSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_sequence: Option<u64>,
    /// Listed for the first time.
    pub added: Vec<EditionLine>,
    /// Listed before with different records (corrections, rights, files).
    pub changed: Vec<EditionLine>,
    /// Listed in the latest release and not in this one (withdrawn, restricted or no longer listable).
    pub removed: Vec<EditionLine>,
    /// Collection settings this release would change (a policy draft it publishes).
    #[serde(default)]
    pub policy_changes: Vec<crate::policy::Change>,
    /// `publish` (the actor signs and it is published at once), `proposal` (custodians sign
    /// first) or `delegated` (a publisher signs within its delegation).
    pub outcome: String,
    pub threshold: u32,
    pub custodians: Vec<String>,
}

fn edition_line(e: &four_eve_core::model::EditionRecord) -> EditionLine {
    EditionLine { edition_id: e.id.clone(), title: e.title.clone(), language: e.language.clone() }
}

/// Everything a catalog says about one edition, for comparing releases.
fn edition_fingerprint(catalog: &four_eve_core::bundle::Catalog, e: &four_eve_core::model::EditionRecord) -> String {
    let mut parts = vec![serde_json::to_string(&Record::Edition(e.clone()).to_value().unwrap_or_default()).unwrap_or_default()];
    parts.extend(catalog.rights_for_edition(e).iter().map(|r| serde_json::to_string(r).unwrap_or_default()));
    parts.extend(catalog.artifacts_of(&e.id).into_iter().map(|a| serde_json::to_string(a).unwrap_or_default()));
    parts.join("\n")
}

/// The catalog of the collection's latest release in this workspace, read from its own bundle
/// with every segment checked against the manifest's digests.
fn latest_catalog(ws: &Workspace, slug: &str) -> Result<Option<(u64, four_eve_core::bundle::Catalog)>> {
    let Some(latest) = last_release(ws, slug)? else { return Ok(None) };
    let dir = ws.collection_dir(slug);
    let manifest = std::fs::read(dir.join(ReleaseDoc::manifest_path(latest.sequence))).map_err(|e| Error::io(dir.display(), &e))?;
    if Sha256Digest::of_bytes(&manifest) != latest.sha256 {
        return Err(Error::new(
            Code::ReleaseMissing,
            format!("release {} of {slug} does not match its recorded digest; run `4eve repair plan`", latest.sequence),
        ));
    }
    let release = four_eve_core::bundle::parse_release(&manifest)?;
    let mut catalog = four_eve_core::bundle::Catalog::default();
    for segment in &release.segments {
        let path = dir.join(&segment.path);
        if check_file(&path, &segment.sha256, segment.bytes) != FileCheck::Valid {
            return Err(Error::new(Code::SegmentDigestMismatch, format!("{} is damaged; run `4eve repair plan`", segment.path)));
        }
        catalog.add_segment(&std::fs::read(&path).map_err(|e| Error::io(path.display(), &e))?)?;
    }
    Ok(Some((latest.sequence, catalog)))
}

/// Preview the next release without changing anything: the same build `release create` would
/// sign, compared edition by edition with the latest release.
pub fn preview_release(ws: &Workspace, collection: &str, actor: &str, kit: &[SupportFile]) -> Result<ReleasePreview> {
    let col = load_collection(ws, collection)?;
    let identity = authorize(ws, actor, Capability::CreateRelease, Some(&col))?;
    let prepared = prepare_release(ws, &col, ws.now()?, &[], kit)?;
    let next = &prepared.built.catalog;
    let previous = latest_catalog(ws, &col.slug)?;
    let empty = four_eve_core::bundle::Catalog::default();
    let before = previous.as_ref().map_or(&empty, |(_, c)| c);
    let mut added = Vec::new();
    let mut changed = Vec::new();
    for e in next.editions.values() {
        match before.editions.get(&e.id) {
            None => added.push(edition_line(e)),
            Some(old) if edition_fingerprint(before, old) != edition_fingerprint(next, e) => changed.push(edition_line(e)),
            Some(_) => {}
        }
    }
    let removed = before.editions.values().filter(|e| !next.editions.contains_key(&e.id)).map(edition_line).collect();
    let policy_changes = if prepared.policy_from_draft { crate::policy::diff(&crate::policy::active(&col), &prepared.policy) } else { Vec::new() };
    let local_key = signing_key(ws, &identity).is_ok();
    let outcome = if !col.curators.iter().any(|c| c == actor) {
        "delegated"
    } else if col.threshold <= 1 && local_key {
        "publish"
    } else {
        "proposal"
    };
    Ok(ReleasePreview {
        summary: prepared.summary,
        previous_sequence: previous.map(|(s, _)| s),
        added,
        changed,
        removed,
        policy_changes,
        outcome: outcome.into(),
        threshold: col.threshold,
        custodians: col.curators.clone(),
    })
}

/// Build the next release of `col` as of `created` without changing anything. The result is
/// deterministic for a given workspace state, so a release proposal is rebuilt and compared byte
/// for byte before it is published. `extra_curators` are listed with the current curators
/// (incoming custodians of a transition release).
pub(crate) fn prepare_release(
    ws: &Workspace,
    col: &CollectionRow,
    created: Timestamp,
    extra_curators: &[String],
    kit: &[SupportFile],
) -> Result<PreparedRelease> {
    let previous = last_release(ws, &col.slug)?;
    let sequence = previous.as_ref().map_or(1, |p| p.sequence + 1);
    let (settings, policy_from_draft) = crate::policy::for_release(ws, col)?;
    let ctx = ws.policy_context("public", None)?;
    let mut records: Vec<Record> = Vec::new();
    let mut works_needed: BTreeMap<String, ()> = BTreeMap::new();
    let mut metadata_only = Vec::new();
    let mut not_listed = Vec::new();
    let mut listed_items = Vec::new();
    let mut first_release = Vec::new();
    let mut objects = 0u64;
    let mut bytes = 0u64;
    let mut stmt = ws.db.prepare("SELECT target, since_sequence, reason_code FROM tombstones WHERE collection = ?1 ORDER BY target").map_err(sql)?;
    let withdrawn: Vec<WithdrawnEntry> = stmt
        .query_map(params![col.slug], |r| Ok(WithdrawnEntry { target: r.get(0)?, since_sequence: r.get::<_, i64>(1)? as u64, reason_code: r.get(2)? }))
        .map_err(sql)?
        .collect::<rusqlite::Result<_>>()
        .map_err(sql)?;
    drop(stmt);
    let restricted = crate::cases::active_restrictions(ws, &col.slug)?.disputed;
    // Items are read one at a time and their records move into the release, so that the
    // release holds one copy of its catalog.
    each_item(ws, &col.slug, &["approved", "published"], |item| {
        if let Some(case) = std::iter::once(&item.edition.id)
            .chain(std::iter::once(&item.edition.work_id))
            .chain(item.artifacts.iter().map(|a| &a.id))
            .find_map(|id| restricted.get(id))
        {
            not_listed.push(Finding::info(
                Code::PolicyDenied,
                &item.edition.id,
                format!("{} is not listed while case {case} restricts it (RIGHTS_DISPUTED)", item.edition.title),
            ));
            return Ok(());
        }
        if ws.config.deployment == crate::workspace::Deployment::Production && item.rights.basis == "test-only" {
            not_listed.push(Finding::info(
                Code::PolicyDenied,
                &item.edition.id,
                format!("{} has test-only permission; production workspaces never publish test material", item.edition.title),
            ));
            return Ok(());
        }
        let mut catalog = four_eve_core::bundle::Catalog::default();
        catalog.add(Record::Rights(item.rights.clone()))?;
        catalog.add(Record::Edition(item.edition.clone()))?;
        let applicable = records_for_edition(&catalog, &item.edition);
        let display = evaluate(action::DISPLAY_METADATA, &applicable, &ctx, false);
        if !display.allowed {
            not_listed.push(Finding::info(
                Code::PolicyDenied,
                &item.edition.id,
                format!("{} is not listed publicly: {}", item.edition.title, display.reason_code),
            ));
            return Ok(());
        }
        let permanent = permits_offline_distribution(&[&item.rights], "public", created);
        for mut a in item.artifacts {
            a.included = permanent && check_file(&ws.vault_object(a.sha256.hex()), &a.sha256, a.bytes) == FileCheck::Valid;
            if a.included {
                objects += 1;
                bytes += a.bytes;
            }
            records.push(Record::Artifact(a));
        }
        if !permanent {
            metadata_only.push(item.edition.id.clone());
        }
        works_needed.insert(item.edition.work_id.clone(), ());
        let mut edition = item.edition;
        if !edition.extensions.contains_key("x-4eve-first-release") {
            edition.extensions.insert("x-4eve-first-release".into(), serde_json::json!(sequence));
            first_release.push(item.item_id.clone());
        }
        records.push(Record::Edition(edition));
        records.push(Record::Rights(item.rights));
        listed_items.push(item.item_id);
        Ok(())
    })?;
    let listed: std::collections::BTreeSet<String> =
        records.iter().filter_map(|r| if let Record::Edition(e) = r { Some(e.id.clone()) } else { None }).collect();
    // Relations point only at editions this release lists (one pass; a loop over listed
    // editions inside a loop over records took minutes at 100,000 records).
    for record in records.iter_mut() {
        if let Record::Edition(e) = record {
            e.relations.retain(|rel| listed.contains(&rel.target));
        }
    }
    for work_id in works_needed.keys() {
        let text: String =
            ws.db.query_row("SELECT record FROM works WHERE collection = ?1 AND work_id = ?2", params![col.slug, work_id], |r| r.get(0)).map_err(sql)?;
        let work: WorkRecord = serde_json::from_str(&text).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
        records.push(Record::Work(work));
    }
    if listed.is_empty() {
        return Err(Error::new(Code::NothingToRelease, "no approved items can be listed publicly; approve items first"));
    }
    let mut collection_extensions = Extensions::new();
    if col.demo {
        collection_extensions.insert("x-4eve-demo".to_owned(), serde_json::Value::Bool(true));
    }
    let featured: Vec<&String> = col.featured.iter().filter(|id| listed.contains(*id)).collect();
    if !featured.is_empty() {
        collection_extensions.insert("x-4eve-featured".to_owned(), serde_json::json!(featured));
    }
    let collection_info = CollectionInfo {
        id: col.collection_id.clone(),
        title: col.title.clone(),
        description: settings.description.clone(),
        languages: settings.languages.clone(),
        curators: col
            .curators
            .iter()
            .chain(extra_curators.iter())
            .filter_map(|c| load_identity(ws, c).ok())
            .map(|i| CuratorRef { name: i.name, key_id: i.key_id, role: "curator".into() })
            .collect(),
        succession: settings.succession.clone(),
        extensions: collection_extensions,
    };
    let policy = serde_json::json!({
        "schema": "4eve.publication-policy/1",
        "policy_version": four_eve_policy::POLICY_VERSION,
        "audience": "public",
        "rules": [
            "Only reviewed, approved records whose rights permit public metadata display are listed.",
            "Bytes are included only with an approved, permanent, worldwide offline_export grant for the public audience.",
            "Time-limited or restricted items are metadata-only in this bundle; their bytes stay in controlled custody.",
            "Withdrawn items are removed and listed by identifier and reason code only."
        ],
        "demo": col.demo,
    });
    let mut files: Vec<SupportFile> = vec![
        SupportFile { path: "README.txt".into(), role: "readme".into(), bytes: readme(col, sequence).into_bytes() },
        SupportFile { path: "policies/public/publication-policy.json".into(), role: "policy".into(), bytes: strict_json::to_document_bytes(&policy)? },
        SupportFile { path: crate::policy::PATH.into(), role: "policy".into(), bytes: crate::policy::document(col, &settings)? },
    ];
    files.extend(kit.iter().cloned());
    let built = build_release(ReleaseInput {
        collection: collection_info,
        sequence,
        kind: ReleaseKind::Complete,
        audience: "public".into(),
        created,
        predecessor: previous,
        records,
        files,
        withdrawn: withdrawn.clone(),
        successor_of: col.successor_of.clone(),
        extensions: Extensions::new(),
    })?;
    let summary = ReleaseSummary {
        collection: col.slug.clone(),
        collection_id: col.collection_id.clone(),
        sequence,
        sha256: built.digest.hex().to_owned(),
        editions: listed.len(),
        objects_included: objects,
        bytes_included: bytes,
        metadata_only,
        not_listed,
        withdrawn: withdrawn.len(),
        signer: String::new(),
        path: ws.collection_dir(&col.slug).display().to_string(),
        created: created.format(),
    };
    Ok(PreparedRelease { built, sequence, created, summary, listed_items, first_release, policy: settings, policy_from_draft })
}

/// Write a prepared release with its signatures (and, for a delegate, the delegation inside
/// `built`), then record it: published items, restrictions now in a signed release, proposals it
/// supersedes and the collection's trust reference.
pub(crate) fn publish_release(
    ws: &mut Workspace,
    col: &CollectionRow,
    prepared: PreparedRelease,
    signatures: &[SignatureDoc],
    signer: &str,
    delegation_id: Option<&str>,
) -> Result<ReleaseSummary> {
    let PreparedRelease { built, sequence, created, mut summary, listed_items, first_release, policy, policy_from_draft } = prepared;
    let dir = ws.collection_dir(&col.slug);
    let vault_root = ws.root.clone();
    let source = move |d: &Sha256Digest| -> Option<std::path::PathBuf> {
        Some(vault_root.join("vault").join("objects").join("sha256").join(&d.hex()[..2]).join(d.hex()))
    };
    write_release(&dir, &built, signatures, &source, &four_eve_core::generator())?;
    let pruned = prune_bundle_objects(ws, &dir, &built.catalog)?;
    // The workspace records the release, and the state of every item it publishes, in one
    // transaction: complete or not at all, and one commit instead of two per item (separate
    // commits kept a 100,000-record release waiting on the disk for minutes).
    ws.atomically(|ws| {
        for (path, bytes) in four_eve_core::writer::authentication_files(&built, signatures)? {
            let record = path.split('/').fold(ws.authentication_record(&col.slug), |p, c| p.join(c));
            four_eve_core::fsutil::write_atomic(&record, &bytes)?;
            ws.db
                .execute(
                    "INSERT OR REPLACE INTO release_auth(collection, sequence, path, sha256, bytes) VALUES (?1,?2,?3,?4,?5)",
                    params![col.slug, sequence as i64, path, Sha256Digest::of_bytes(&bytes).hex(), bytes.len() as i64],
                )
                .map_err(sql)?;
        }
        ws.db
            .execute(
                "INSERT INTO releases(collection, sequence, sha256, created, signer, delegation_id) VALUES (?1,?2,?3,?4,?5,?6)",
                params![col.slug, sequence as i64, built.digest.hex(), created.format(), signer, delegation_id],
            )
            .map_err(sql)?;
        {
            // The stored edition gains only the release number, as the published record did.
            let mut first =
                ws.db.prepare_cached("UPDATE items SET edition = json_set(edition, '$.\"x-4eve-first-release\"', ?1) WHERE item_id = ?2").map_err(sql)?;
            for item in &first_release {
                first.execute(params![sequence as i64, item]).map_err(sql)?;
            }
            let mut published = ws.db.prepare_cached("UPDATE items SET state = 'published', updated = ?1 WHERE item_id = ?2").map_err(sql)?;
            let now = created.format();
            for item in &listed_items {
                published.execute(params![now, item]).map_err(sql)?;
            }
        }
        crate::cases::mark_restrictions_published(ws, &col.slug, sequence)?;
        crate::cases::record_publication(ws, &col.slug, &built.digest, &built.release, &built.catalog)?;
        crate::policy::activate(ws, col, policy_from_draft.then_some(&policy), sequence)?;
        // Every object was checked against its digest while the bundle was written.
        crate::placement::record_audit(ws, &col.slug, "valid", summary.objects_included, summary.objects_included)?;
        crate::proposals::supersede(ws, &col.slug, sequence, built.digest.hex())?;
        let trust = own_trust(ws, &col.slug, true)?;
        four_eve_core::fsutil::write_atomic(&ws.trust_path(&col.slug), &strict_json::to_document_bytes(&trust)?)?;
        let key_ids: Vec<&str> = signatures.iter().map(|s| s.key_id.as_str()).collect();
        ws.event(
            "release.created",
            signer,
            &col.collection_id,
            "ok",
            serde_json::json!({"sequence": sequence, "sha256": built.digest.hex(), "editions": summary.editions, "objects": summary.objects_included, "pruned_from_public_bundle": pruned, "signatures": key_ids, "delegation": delegation_id}),
        )
    })?;
    summary.signer = signer.to_owned();
    Ok(summary)
}

/// The latest recorded release of a collection, if any.
pub fn latest_release(ws: &Workspace, slug: &str) -> Result<Option<ReleaseRef>> {
    last_release(ws, slug)
}
/// Write a trust reference for out-of-band distribution. Returns its SHA-256 fingerprint.
pub fn export_trust(ws: &mut Workspace, collection: &str, output: &Path) -> Result<String> {
    let col = load_collection(ws, collection)?;
    let trust = own_trust(ws, &col.slug, true)?;
    if trust.anchors.first().and_then(|a| a.pinned_release.as_ref()).is_none() {
        return Err(Error::new(Code::NothingToRelease, "create a release before exporting a trusted reference"));
    }
    if is_occupied(output) {
        return Err(Error::new(Code::DestinationExists, format!("{} already exists", output.display())));
    }
    let bytes = strict_json::to_document_bytes(&trust)?;
    let fingerprint = Sha256Digest::of_bytes(&bytes).hex().to_owned();
    write_new(&output.join("trust.json"), &bytes)?;
    let note = format!(
        "4Eve Library trusted reference\n\nCollection: {}\nFingerprint (SHA-256 of trust.json): {}\n\nDeliver this file through a channel that is independent of the archive media,\nand publish the fingerprint separately (for example on paper). Before verifying,\ncompare the fingerprint of the copy you received:\n  4eve trust fingerprint trust.json\n  python four_eve_recovery.py fingerprint trust.json\n{}",
        col.title,
        fingerprint,
        if col.demo { "\nDEMO: this reference names local TEST identities and must never be used for real collections.\n" } else { "" }
    );
    write_new(&output.join("README.txt"), note.as_bytes())?;
    ws.event("trust.exported", "-", &col.collection_id, "ok", serde_json::json!({"fingerprint": fingerprint}))?;
    Ok(fingerprint)
}

/// Export the published bundle to fresh media through the verified restore path, and register
/// the copy as an offline copy of its release (`crate::media`), labeled `label` or after the
/// output folder.
pub fn export_collection(
    ws: &mut Workspace,
    collection: &str,
    output: &Path,
    label: Option<&str>,
) -> std::result::Result<RestoreReport, (Error, Box<RestoreReport>)> {
    let prepared = (|| -> Result<(std::path::PathBuf, TrustDoc, Option<Timestamp>, crate::workspace::Lease, String)> {
        let lease = ws.lease("export")?;
        let col = load_collection(ws, collection)?;
        if label.is_some_and(|l| l.chars().count() > 120 || l.chars().any(char::is_control)) {
            return Err(Error::new(Code::Usage, "a media label is at most 120 characters of text"));
        }
        let pending = crate::cases::unpublished_restrictions(ws, &col.slug)?;
        if !pending.is_empty() {
            return Err(Error::new(
                Code::RestrictionsUnpublished,
                format!(
                    "the latest release of {} still contains material restricted since it was signed ({}); run `4eve release create --collection {}` first",
                    col.slug,
                    pending.join("; "),
                    col.slug
                ),
            ));
        }
        Ok((ws.collection_dir(&col.slug), own_trust(ws, &col.slug, false)?, ws.now().ok(), lease, col.slug))
    })();
    let (source, trust, now, _lease, slug) = match prepared {
        Ok(p) => p,
        Err(e) => {
            let report = RestoreReport {
                schema: schema::RESTORE_REPORT.into(),
                outcome: "failed".into(),
                collection_id: None,
                collection_title: None,
                release: None,
                output: output.display().to_string(),
                sources: vec![],
                provenance: vec![],
                missing: vec![],
                findings: vec![Finding::from_error(&e)],
                objects_restored: 0,
                bytes_restored: 0,
                final_verification: None,
                started: None,
                elapsed_ms: 0,
                tool: four_eve_core::generator(),
            };
            return Err((e, Box::new(report)));
        }
    };
    let probe = FsSpaceProbe;
    let result = restore(&RestoreRequest {
        sources: vec![source],
        trust: &trust,
        output: output.to_path_buf(),
        collection: None,
        salvage: false,
        resume: false,
        space: &probe,
        fault: FaultPlan::default(),
        now,
        generator: four_eve_core::generator(),
        post_stage: None,
    });
    let mut result = result;
    if let Ok(report) = &mut result {
        let _ = ws.event(
            "export.created",
            "-",
            report.collection_id.as_deref().unwrap_or("-"),
            "ok",
            serde_json::json!({"objects": report.objects_restored, "bytes": report.bytes_restored}),
        );
        if report.outcome == "complete" {
            if let Err(e) = crate::media::register(ws, &slug, label, output, report) {
                report.findings.push(Finding::warning(
                    e.code,
                    "media",
                    format!("the copy is complete but was not registered as an offline copy: {}", e.message),
                ));
            }
        }
    }
    result
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustodyAudit {
    pub bundle: VerificationReport,
    pub vault_checked: u64,
    pub vault_valid: u64,
    pub vault_problems: Vec<Finding>,
}

/// Full audit of a workspace collection: the published bundle and every vault copy.
pub fn audit_collection(ws: &mut Workspace, collection: &str) -> Result<CustodyAudit> {
    let col = load_collection(ws, collection)?;
    let trust = own_trust(ws, &col.slug, false)?;
    let now = ws.now()?;
    let bundle = verify_bundle(&ws.collection_dir(&col.slug), &trust, &VerifyOptions { now: Some(now), skip_object_digests: false });
    let mut stmt = ws.db.prepare("SELECT sha256, bytes FROM vault ORDER BY sha256").map_err(sql)?;
    let rows: Vec<(String, i64)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    drop(stmt);
    let outcome = serde_json::to_value(bundle.outcome).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    crate::placement::record_audit(ws, &col.slug, &outcome, bundle.counts.objects_valid, bundle.counts.objects_expected)?;
    let mut audit = CustodyAudit { bundle, vault_checked: 0, vault_valid: 0, vault_problems: vec![] };
    for (sha, len) in rows {
        audit.vault_checked += 1;
        let digest = Sha256Digest::parse(&sha)?;
        let check = check_file(&ws.vault_object(&sha), &digest, len as u64);
        crate::custody::record_check(ws, &sha, check, &now.format())?;
        match check {
            FileCheck::Valid => audit.vault_valid += 1,
            FileCheck::Missing => audit.vault_problems.push(Finding::error(Code::ObjectMissing, format!("vault/{sha}"), "custody copy is missing")),
            problem => {
                audit.vault_problems.push(Finding::error(Code::ObjectDigestMismatch, format!("vault/{sha}"), format!("custody copy is damaged: {problem:?}")))
            }
        }
    }
    ws.event(
        "audit.completed",
        "-",
        &col.collection_id,
        &format!("{:?}", audit.bundle.outcome).to_lowercase(),
        serde_json::json!({"vault_checked": audit.vault_checked, "vault_valid": audit.vault_valid, "bundle_objects_valid": audit.bundle.counts.objects_valid}),
    )?;
    Ok(audit)
}

/// Remove public-bundle objects that the new active release no longer includes (for example
/// withdrawn items). An object is removed only when a verified custody copy exists in the
/// vault, so pruning can never lose the last copy. Pruning is housekeeping after the release is
/// written: a bundle without objects (every edition metadata-only) or a file that cannot be
/// removed now never fails the release; a left-over object is pruned by a later release.
fn prune_bundle_objects(ws: &Workspace, bundle: &Path, catalog: &four_eve_core::bundle::Catalog) -> Result<u64> {
    let objects = bundle.join("objects");
    if !objects.is_dir() {
        return Ok(0);
    }
    let keep: std::collections::BTreeSet<String> = catalog.required_objects()?.keys().map(|d| d.object_path()).collect();
    let (files, _) = four_eve_core::fsutil::list_files(&objects).map_err(|e| Error::io("objects", &e))?;
    let mut pruned = 0;
    for file in files {
        let rel = format!("objects/{file}");
        if keep.contains(&rel) {
            continue;
        }
        let Some(hex) = file.rsplit('/').next().filter(|h| Sha256Digest::parse(h).is_ok()) else { continue };
        let digest = Sha256Digest::parse(hex)?;
        let path = rel.split('/').fold(bundle.to_path_buf(), |a, c| a.join(c));
        let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if check_file(&ws.vault_object(hex), &digest, len) == FileCheck::Valid && std::fs::remove_file(&path).is_ok() {
            pruned += 1;
        }
    }
    Ok(pruned)
}

/// Copy a file whose bytes are not known in advance, verifying the copy.
pub fn copy_any(src: &Path, dst: &Path) -> Result<()> {
    let (sha, len) = hash_file(src).map_err(|e| Error::io(src.display(), &e))?;
    copy_verified(src, dst, &sha, len)
}
