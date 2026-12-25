//! Placement across nodes (M4; PR-01, PR-02, PR-05). This node's identity and declared failure
//! domains, peers pinned by key from cards exchanged out of band, signed inventories, the
//! verification state of every copy, copy targets per collection policy, and correlated-loss
//! measurement. Undeclared domains are unknown, and unknown independence never counts as proven.

use crate::access::{Capability, authorize};
use crate::feeds;
use crate::identity::list_collections;
use crate::policy::Preservation;
use crate::workspace::{Workspace, sql};
use four_eve_core::bundle::Catalog;
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::fsutil::write_new;
use four_eve_core::model::{ReleaseRef, TrustDoc};
use four_eve_core::signing::{KeyPair, key_id_for, parse_public_key, verify_with_context};
use four_eve_core::strict_json::{self, Limits};
use four_eve_core::verify::{Outcome, VerifyOptions, verify_bundle_detailed};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Failure domains an operator may declare (spec §10). Anything else is refused.
pub const DOMAINS: &[&str] = &["administration", "identity", "billing", "provider", "site", "power", "network", "update_channel", "subcontractor"];
const CARD_CONTEXT: &str = "4eve-node-card-v1";
const INVENTORY_CONTEXT: &str = "4eve-inventory-v1";
const MISSING_LIMIT: usize = 256;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeCard {
    pub schema: String,
    pub node_id: String,
    pub public_key: String,
    /// Who runs the node, as its operator states it.
    pub operator: String,
    /// Declared failure domains; a missing key means unknown.
    pub domains: BTreeMap<String, String>,
    /// The node's bundle view (`https://host/bundle/v1`), when it shares one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub created: String,
}

/// A card signed by the node's own key: proof of possession, not of trustworthiness. Trust
/// comes from receiving the card through a channel the operator trusts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedCard {
    pub card: NodeCard,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContactList {
    pub schema: String,
    pub cards: Vec<SignedCard>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NodeKeyFile {
    schema: String,
    warning: String,
    name: String,
    key_id: String,
    public_key: String,
    secret_key: String,
    kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerView {
    pub node_id: String,
    pub operator: String,
    pub domains: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub allow_http: bool,
    pub card_created: String,
    pub added: String,
    pub added_by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InventoryEntry {
    pub collection_id: String,
    /// The holder's local name for the collection (its bundle view path).
    pub name: String,
    pub active_release: ReleaseRef,
    pub objects_expected: u64,
    pub objects_present: u64,
    pub bytes_present: u64,
    /// Digests of absent or wrongly sized objects (at most 256).
    pub missing: Vec<String>,
    pub missing_truncated: bool,
    /// The holder's last full read of every object of this copy, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inventory {
    pub schema: String,
    pub node_id: String,
    pub generated: String,
    pub collections: Vec<InventoryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedInventory {
    pub inventory: Inventory,
    pub signature: String,
}

fn node_key_path(ws: &Workspace) -> PathBuf {
    ws.keys_dir().join("node").join("node-key.json")
}

fn node_key(ws: &Workspace) -> Result<KeyPair> {
    let bytes = std::fs::read(node_key_path(ws)).map_err(|_| Error::new(Code::NodeNotInitialized, "this node has no key; run `4eve node init`"))?;
    let file: NodeKeyFile = strict_json::parse_typed(&bytes, &Limits::DOCUMENT)?;
    KeyPair::from_secret_hex(&file.secret_key)
}

fn check_text(label: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() || value.chars().count() > 120 || value.chars().any(char::is_control) {
        return Err(Error::new(Code::Usage, format!("{label} must be 1–120 characters of text")));
    }
    Ok(())
}

/// Parse `key=value` domain declarations; only the documented domain names are accepted.
pub fn parse_domains(pairs: &[String]) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for pair in pairs {
        let (k, v) =
            pair.split_once('=').ok_or_else(|| Error::new(Code::Usage, format!("{pair:?}: declare a domain as name=value, for example provider=cloudco")))?;
        let k = k.trim().to_ascii_lowercase().replace('-', "_");
        if !DOMAINS.contains(&k.as_str()) {
            return Err(Error::new(Code::Usage, format!("{k:?} is not a failure domain; use one of {}", DOMAINS.join(", "))));
        }
        check_text(&k, v)?;
        out.insert(k, v.trim().to_owned());
    }
    Ok(out)
}

/// Create this node's identity, or update its operator, domains and address (the key stays).
pub fn init_node(ws: &mut Workspace, operator: &str, domains: BTreeMap<String, String>, url: Option<&str>, actor: &str) -> Result<SignedCard> {
    authorize(ws, actor, Capability::ManageNodes, None)?;
    check_text("the operator", operator)?;
    if let Some(u) = url {
        feeds::check_source(u, true)?;
    }
    let key = match node_key(ws) {
        Ok(k) => k,
        Err(_) => {
            let key = KeyPair::generate()?;
            let file = NodeKeyFile {
                schema: "4eve.local-key/1".into(),
                warning: "SECRET NODE KEY. It signs this node's card and inventories. Keep private; never copy into exports.".into(),
                name: "node".into(),
                key_id: key.key_id(),
                public_key: key.public_hex(),
                secret_key: key.secret_hex(),
                kind: "node".into(),
            };
            write_new(&node_key_path(ws), &strict_json::to_document_bytes(&file)?)?;
            key
        }
    };
    let now = ws.now()?.format();
    ws.db
        .execute(
            "INSERT INTO node_self(id, node_id, public_key, operator, domains, url, created) VALUES (1,?1,?2,?3,?4,?5,?6)
             ON CONFLICT(id) DO UPDATE SET operator = excluded.operator, domains = excluded.domains, url = excluded.url",
            params![key.key_id(), key.public_hex(), operator, serde_json::to_string(&domains).unwrap_or_default(), url, now],
        )
        .map_err(sql)?;
    ws.event("node.declared", actor, &key.key_id(), "ok", serde_json::json!({"operator": operator, "domains": domains, "url": url}))?;
    card(ws)
}

/// This node's signed card, for other operators to pin.
pub fn card(ws: &Workspace) -> Result<SignedCard> {
    let row: Option<(String, String, String, String, Option<String>, String)> = ws
        .db
        .query_row("SELECT node_id, public_key, operator, domains, url, created FROM node_self WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })
        .optional()
        .map_err(sql)?;
    let (node_id, public_key, operator, domains, url, created) =
        row.ok_or_else(|| Error::new(Code::NodeNotInitialized, "this node has no identity yet; run `4eve node init`"))?;
    let card = NodeCard {
        schema: "4eve.node-card/1".into(),
        node_id,
        public_key,
        operator,
        domains: serde_json::from_str(&domains).unwrap_or_default(),
        url,
        created,
    };
    let key = node_key(ws)?;
    let signature = key.sign_with_context(CARD_CONTEXT, "node-card", &strict_json::to_document_bytes(&card)?, Timestamp::parse(&card.created)?).signature;
    Ok(SignedCard { card, signature })
}

pub fn verify_card(signed: &SignedCard) -> Result<()> {
    let public = parse_public_key(&signed.card.public_key).map_err(|e| Error::new(Code::CardInvalid, e.message))?;
    if key_id_for(&public) != signed.card.node_id || signed.card.schema != "4eve.node-card/1" {
        return Err(Error::new(Code::CardInvalid, "the node id does not match the card's key"));
    }
    for (k, v) in &signed.card.domains {
        if !DOMAINS.contains(&k.as_str()) {
            return Err(Error::new(Code::CardInvalid, format!("unknown failure domain {k:?}")));
        }
        check_text(k, v).map_err(|e| Error::new(Code::CardInvalid, e.message))?;
    }
    let bytes = strict_json::to_document_bytes(&signed.card)?;
    verify_with_context(&public, &signed.signature, CARD_CONTEXT, &bytes).map_err(|_| Error::new(Code::CardInvalid, "the card's signature does not verify"))
}

/// Read a card or a contact list (`4eve.contact-list/1`).
pub fn read_cards(bytes: &[u8]) -> Result<Vec<SignedCard>> {
    if let Ok(list) = strict_json::parse_typed::<ContactList>(bytes, &Limits::DOCUMENT) {
        if list.schema == "4eve.contact-list/1" {
            return Ok(list.cards);
        }
    }
    let card: SignedCard = strict_json::parse_typed(bytes, &Limits::DOCUMENT).map_err(|e| Error::new(Code::CardInvalid, e.message))?;
    Ok(vec![card])
}

/// Pin peers from cards received through a channel the operator trusts. Re-adding updates them.
pub fn add_peers(ws: &mut Workspace, cards: &[SignedCard], url: Option<&str>, allow_http: bool, actor: &str) -> Result<Vec<PeerView>> {
    authorize(ws, actor, Capability::ManageNodes, None)?;
    let own = card(ws).ok().map(|c| c.card.node_id);
    let now = ws.now()?.format();
    let mut added = Vec::new();
    for signed in cards {
        verify_card(signed)?;
        if own.as_deref() == Some(signed.card.node_id.as_str()) {
            return Err(Error::new(Code::Usage, "this is this node's own card"));
        }
        let address = match url.or(signed.card.url.as_deref()) {
            Some(u) => Some(feeds::check_source(u, allow_http)?),
            None => None,
        };
        ws.db
            .execute(
                "INSERT INTO peers(node_id, public_key, operator, domains, url, allow_http, card, card_created, added, added_by) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
                 ON CONFLICT(node_id) DO UPDATE SET operator = excluded.operator, domains = excluded.domains, url = excluded.url, allow_http = excluded.allow_http, card = excluded.card, card_created = excluded.card_created",
                params![
                    signed.card.node_id,
                    signed.card.public_key,
                    signed.card.operator,
                    serde_json::to_string(&signed.card.domains).unwrap_or_default(),
                    address,
                    allow_http as i64,
                    serde_json::to_string(signed).unwrap_or_default(),
                    signed.card.created,
                    now,
                    actor
                ],
            )
            .map_err(sql)?;
        ws.event(
            "peer.added",
            actor,
            &signed.card.node_id,
            "ok",
            serde_json::json!({"operator": signed.card.operator, "domains": signed.card.domains, "url": address}),
        )?;
        added.push(signed.card.node_id.clone());
    }
    Ok(list_peers(ws)?.into_iter().filter(|p| added.contains(&p.node_id)).collect())
}

/// A contact list with this node's card and every pinned peer's card, as received. Whoever
/// imports it trusts the person who handed it over, so exchange it as carefully as a card.
pub fn contact_list(ws: &Workspace) -> Result<ContactList> {
    let mut cards = vec![card(ws)?];
    let mut stmt = ws.db.prepare("SELECT card FROM peers ORDER BY operator, node_id").map_err(sql)?;
    for c in stmt.query_map([], |r| r.get::<_, String>(0)).map_err(sql)? {
        if let Ok(signed) = serde_json::from_str::<SignedCard>(&c.map_err(sql)?) {
            cards.push(signed);
        }
    }
    Ok(ContactList { schema: "4eve.contact-list/1".into(), cards })
}

pub fn list_peers(ws: &Workspace) -> Result<Vec<PeerView>> {
    let mut stmt = ws
        .db
        .prepare("SELECT node_id, operator, domains, url, allow_http, card_created, added, added_by FROM peers ORDER BY operator, node_id")
        .map_err(sql)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(PeerView {
                node_id: r.get(0)?,
                operator: r.get(1)?,
                domains: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                url: r.get(3)?,
                allow_http: r.get::<_, i64>(4)? != 0,
                card_created: r.get(5)?,
                added: r.get(6)?,
                added_by: r.get(7)?,
            })
        })
        .map_err(sql)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql)?;
    Ok(rows)
}

pub fn remove_peer(ws: &mut Workspace, node_id: &str, actor: &str) -> Result<()> {
    authorize(ws, actor, Capability::ManageNodes, None)?;
    let n = ws.db.execute("DELETE FROM peers WHERE node_id = ?1", params![node_id]).map_err(sql)?;
    if n == 0 {
        return Err(Error::new(Code::PeerNotFound, format!("no peer {node_id}")));
    }
    ws.db.execute("DELETE FROM placements WHERE node_id = ?1", params![node_id]).map_err(sql)?;
    ws.event("peer.removed", actor, node_id, "ok", serde_json::json!({}))?;
    Ok(())
}

fn peer_key(ws: &Workspace, node_id: &str) -> Result<String> {
    ws.db
        .query_row("SELECT public_key FROM peers WHERE node_id = ?1", params![node_id], |r| r.get(0))
        .optional()
        .map_err(sql)?
        .ok_or_else(|| Error::new(Code::PeerNotFound, format!("no peer {node_id}")))
}

/// Record a full read of every object of a local copy (publication, sync, audit).
pub fn record_audit(ws: &Workspace, name: &str, outcome: &str, valid: u64, expected: u64) -> Result<()> {
    let now = ws.now()?.format();
    ws.db
        .execute(
            "INSERT INTO bundle_audits(name, at, outcome, objects_valid, objects_expected) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(name) DO UPDATE SET at = excluded.at, outcome = excluded.outcome, objects_valid = excluded.objects_valid, objects_expected = excluded.objects_expected",
            params![name, now, outcome, valid as i64, expected as i64],
        )
        .map_err(sql)?;
    Ok(())
}

/// The last full read of a local copy that found every object valid.
pub fn last_valid_audit(ws: &Workspace, name: &str) -> Result<Option<String>> {
    ws.db.query_row("SELECT at FROM bundle_audits WHERE name = ?1 AND outcome = 'valid'", params![name], |r| r.get(0)).optional().map_err(sql)
}

/// One local copy this node holds: an own collection's published bundle or a mirror.
pub struct LocalCopy {
    pub name: String,
    pub collection_id: String,
    pub bundle: PathBuf,
    pub release: ReleaseRef,
    pub catalog: Catalog,
    pub outcome: Outcome,
    pub preservation: Preservation,
    pub own: bool,
}

fn mirror_policy(bundle: &Path) -> Preservation {
    std::fs::read(bundle.join("policies").join("public").join("collection-policy.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| serde_json::from_value(v["preservation"].clone()).ok())
        .unwrap_or_else(Preservation::standard)
}

/// Every copy this node holds, authenticated (objects checked by size).
pub fn local_copies(ws: &Workspace) -> Result<Vec<LocalCopy>> {
    let mut out = Vec::new();
    let now = ws.now().ok();
    let open = |name: &str, bundle: PathBuf, trust: &TrustDoc, own: bool, preservation: Preservation| -> Option<LocalCopy> {
        if !bundle.join("format.json").is_file() {
            return None;
        }
        let (report, verified) = verify_bundle_detailed(&bundle, trust, &VerifyOptions { now, skip_object_digests: true });
        let v = verified?;
        Some(LocalCopy {
            name: name.to_owned(),
            collection_id: v.release.collection.id.clone(),
            bundle,
            release: ReleaseRef { sequence: v.release.sequence, sha256: v.digest },
            catalog: v.catalog,
            outcome: report.outcome,
            preservation,
            own,
        })
    };
    for col in list_collections(ws)? {
        let Ok(trust) = crate::release::own_trust(ws, &col.slug, false) else { continue };
        out.extend(open(&col.slug, ws.collection_dir(&col.slug), &trust, true, col.preservation.clone()));
    }
    for feed in feeds::list(ws)? {
        let Ok(trust) = TrustDoc::load(&feeds::feed_dir(ws, &feed.feed_id).join("trust.json")) else { continue };
        let bundle = feeds::mirror_dir(ws, &feed.name);
        let policy = mirror_policy(&bundle);
        out.extend(open(&feed.name, bundle, &trust, false, policy));
    }
    Ok(out)
}

/// The inventory entry for a copy: presence by size, missing digests, last full read.
pub fn inventory_entry(ws: &Workspace, copy: &LocalCopy) -> Result<InventoryEntry> {
    let required = copy.catalog.required_objects()?;
    let mut present = 0;
    let mut bytes = 0;
    let mut missing = Vec::new();
    for (digest, object) in &required {
        let ok = std::fs::metadata(copy.bundle.join(digest.object_path())).is_ok_and(|m| m.is_file() && m.len() == object.bytes);
        if ok {
            present += 1;
            bytes += object.bytes;
        } else {
            missing.push(digest.hex().to_owned());
        }
    }
    let truncated = missing.len() > MISSING_LIMIT;
    missing.truncate(MISSING_LIMIT);
    Ok(InventoryEntry {
        collection_id: copy.collection_id.clone(),
        name: copy.name.clone(),
        active_release: copy.release.clone(),
        objects_expected: required.len() as u64,
        objects_present: present,
        bytes_present: bytes,
        missing,
        missing_truncated: truncated,
        verified_at: last_valid_audit(ws, &copy.name)?,
    })
}

/// This node's signed inventory of every copy it holds.
pub fn inventory(ws: &Workspace) -> Result<SignedInventory> {
    let me = card(ws)?;
    let entries = local_copies(ws)?.iter().map(|c| inventory_entry(ws, c)).collect::<Result<Vec<_>>>()?;
    let inventory = Inventory { schema: "4eve.inventory/1".into(), node_id: me.card.node_id, generated: ws.now()?.format(), collections: entries };
    let bytes = strict_json::to_document_bytes(&inventory)?;
    let signature = node_key(ws)?.sign_with_context(INVENTORY_CONTEXT, "inventory", &bytes, ws.now()?).signature;
    Ok(SignedInventory { inventory, signature })
}

pub fn verify_inventory(public_key: &str, signed: &SignedInventory) -> Result<()> {
    let public = parse_public_key(public_key)?;
    if key_id_for(&public) != signed.inventory.node_id || signed.inventory.schema != "4eve.inventory/1" {
        return Err(Error::new(Code::InventoryInvalid, "the inventory names another node"));
    }
    let bytes = strict_json::to_document_bytes(&signed.inventory)?;
    verify_with_context(&public, &signed.signature, INVENTORY_CONTEXT, &bytes)
        .map_err(|_| Error::new(Code::InventoryInvalid, "the inventory is not signed by the pinned key"))
}

/// What a placement check needs from the network (implemented by the CLI over HTTPS).
pub trait PeerTransport {
    fn inventory(&self, peer: &PeerView) -> Result<SignedInventory>;
    /// Read one object of `name` from the peer in full; `Ok(true)` when it matches its digest.
    fn object_matches(&self, peer: &PeerView, name: &str, digest: &Sha256Digest, bytes: u64) -> Result<bool>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerCheck {
    pub node_id: String,
    pub operator: String,
    pub reachable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<Code>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub collections: Vec<serde_json::Value>,
    /// Cases whose notification of this peer its signed inventory acknowledged in this check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acknowledged: Vec<String>,
}

fn sample_indices(len: usize, k: usize) -> Vec<usize> {
    if k >= len {
        return (0..len).collect();
    }
    let mut chosen = BTreeSet::new();
    while chosen.len() < k {
        let bytes = four_eve_core::ids::random_bytes(8).unwrap_or_else(|_| vec![chosen.len() as u8; 8]);
        let seed: [u8; 8] = bytes.try_into().unwrap_or([0; 8]);
        chosen.insert((u64::from_le_bytes(seed) % len as u64) as usize);
    }
    chosen.into_iter().collect()
}

/// Ask every peer for its signed inventory and read a sample (or all) of the objects it holds
/// of collections this node knows. Unreachable peers are recorded as inaccessible, not lost.
pub fn check(ws: &mut Workspace, transport: &dyn PeerTransport, sample: usize, full: bool, only: Option<&str>) -> Result<Vec<PeerCheck>> {
    let copies = local_copies(ws)?;
    let now = ws.now()?.format();
    let mut out = Vec::new();
    for peer in list_peers(ws)? {
        if peer.url.is_none() {
            continue;
        }
        let mut result = PeerCheck {
            node_id: peer.node_id.clone(),
            operator: peer.operator.clone(),
            reachable: false,
            code: None,
            detail: None,
            collections: Vec::new(),
            acknowledged: Vec::new(),
        };
        let signed = transport.inventory(&peer).and_then(|s| verify_inventory(&peer_key(ws, &peer.node_id)?, &s).map(|()| s));
        let signed = match signed {
            Ok(s) => s,
            Err(e) => {
                ws.db.execute("UPDATE placements SET reachable = 0, checked = ?1 WHERE node_id = ?2", params![now, peer.node_id]).map_err(sql)?;
                result.code = Some(e.code);
                result.detail = Some(e.message.clone());
                ws.event("placement.checked", "-", &peer.node_id, e.code.as_str(), serde_json::json!({"operator": peer.operator}))?;
                out.push(result);
                continue;
            }
        };
        result.reachable = true;
        for entry in &signed.inventory.collections {
            let Some(local) = copies.iter().find(|c| c.collection_id == entry.collection_id) else { continue };
            if only.is_some_and(|o| o != local.name && o != local.collection_id) {
                continue;
            }
            let complete = entry.objects_present == entry.objects_expected && entry.missing.is_empty();
            let current = entry.active_release == local.release;
            let (mut checked, mut ok) = (0u64, true);
            if current && complete && (sample > 0 || full) {
                let required: Vec<(Sha256Digest, u64)> = local.catalog.required_objects()?.into_iter().map(|(d, o)| (d, o.bytes)).collect();
                let picks = if full { (0..required.len()).collect() } else { sample_indices(required.len(), sample) };
                for i in picks {
                    let (digest, bytes) = &required[i];
                    checked += 1;
                    match transport.object_matches(&peer, &entry.name, digest, *bytes) {
                        Ok(true) => {}
                        Ok(false) => ok = false,
                        Err(e) if e.code == Code::SourceUnreachable => {
                            checked -= 1;
                        }
                        Err(_) => ok = false,
                    }
                }
            }
            let (sample_at, full_at) = match (checked > 0, full) {
                (true, true) => (None, Some(now.clone())),
                (true, false) => (Some(now.clone()), None),
                _ => (None, None),
            };
            ws.db
                .execute(
                    "INSERT INTO placements(node_id, collection_id, checked, reachable, sequence, sha256, objects_expected, objects_present, missing, missing_truncated, holder_verified, sample_checked, sample_ok, sample_at, full_ok, full_at)
                     VALUES (?1,?2,?3,1,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
                     ON CONFLICT(node_id, collection_id) DO UPDATE SET checked = excluded.checked, reachable = 1, sequence = excluded.sequence, sha256 = excluded.sha256,
                       objects_expected = excluded.objects_expected, objects_present = excluded.objects_present, missing = excluded.missing, missing_truncated = excluded.missing_truncated,
                       holder_verified = excluded.holder_verified,
                       sample_checked = CASE WHEN excluded.sample_at IS NOT NULL THEN excluded.sample_checked ELSE placements.sample_checked END,
                       sample_ok = CASE WHEN excluded.sample_at IS NOT NULL THEN excluded.sample_ok ELSE placements.sample_ok END,
                       sample_at = COALESCE(excluded.sample_at, placements.sample_at),
                       full_ok = CASE WHEN excluded.full_at IS NOT NULL THEN excluded.full_ok ELSE placements.full_ok END,
                       full_at = COALESCE(excluded.full_at, placements.full_at)",
                    params![
                        peer.node_id,
                        entry.collection_id,
                        now,
                        entry.active_release.sequence as i64,
                        entry.active_release.sha256.hex(),
                        entry.objects_expected as i64,
                        entry.objects_present as i64,
                        serde_json::to_string(&entry.missing).unwrap_or_default(),
                        entry.missing_truncated as i64,
                        entry.verified_at,
                        checked as i64,
                        ok as i64,
                        sample_at,
                        ok as i64,
                        full_at
                    ],
                )
                .map_err(sql)?;
            result
                .collections
                .push(serde_json::json!({"collection_id": entry.collection_id, "name": local.name, "release": entry.active_release, "current": current,
                "complete": complete, "objects_read": checked, "objects_ok": ok}));
        }
        let mut considered = signed.inventory.clone();
        considered
            .collections
            .retain(|e| only.is_none_or(|o| copies.iter().any(|c| c.collection_id == e.collection_id && (o == c.name || o == c.collection_id))));
        result.acknowledged = crate::cases::acknowledge_from_inventory(ws, &peer.node_id, &considered)?;
        ws.event("placement.checked", "-", &peer.node_id, "ok", serde_json::json!({"operator": peer.operator, "collections": result.collections.len()}))?;
        out.push(result);
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopyView {
    /// `this node`, a peer node id, or `medium:<label>`.
    pub holder: String,
    pub operator: String,
    pub domains: BTreeMap<String, String>,
    /// `online` or `offline`.
    pub kind: String,
    /// `witnessed`, `sampled`, `fully_verified`, `reported`, `expired`, `inaccessible`, `corrupt`, `stale` or `lost`.
    pub state: String,
    /// Counts toward the collection's copy targets.
    pub counts: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<ReleaseRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip)]
    missing: Option<BTreeSet<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionPlacement {
    pub collection_id: String,
    pub name: String,
    /// This workspace publishes the collection (otherwise it follows it).
    #[serde(default)]
    pub own: bool,
    pub release: ReleaseRef,
    pub policy: Preservation,
    pub copies: Vec<CopyView>,
    pub verified_copies: u32,
    pub independent_operators: u32,
    pub sites: u32,
    pub offline_copies: u32,
    /// `healthy`, `below_target`, `critical`, `last_verified_copy` or `unknown`.
    pub status: String,
    /// The reasons in English.
    pub reasons: Vec<String>,
    /// The same reasons as codes with the values they name.
    #[serde(default)]
    pub findings: Vec<Finding>,
}

/// Values a finding or a step names: holders, operators, domains and their values, counts.
pub type Values = BTreeMap<String, serde_json::Value>;

fn values<const N: usize>(pairs: [(&str, serde_json::Value); N]) -> Values {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn text_of(values: &Values, key: &str) -> String {
    values.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_owned()
}

fn number_of(values: &Values, key: &str) -> u64 {
    values.get(key).and_then(serde_json::Value::as_u64).unwrap_or_default()
}

fn plural(n: u64, one: &str, other: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { other })
}

/// Why a collection has its placement status, as a code and the values it names, so that an
/// interface can say it in its reader's language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// `none_verified`, `one_verified` (holder), `one_administration` (operator), `shared_domain`
    /// (domain, value), `undeclared_domain` (domain, count), `copies`, `operators`, `sites`,
    /// `offline_copies` (have, target) or `operator_limit` (operator, count, limit).
    pub code: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: Values,
}

impl Finding {
    fn new(code: &str, values: Values) -> Self {
        Self { code: code.to_owned(), values }
    }

    /// The finding as the CLI says it.
    pub fn english(&self) -> String {
        let (t, n) = (|k: &str| text_of(&self.values, k), |k: &str| number_of(&self.values, k));
        match self.code.as_str() {
            "none_verified" => "no copy was read in full or sampled within the verification window".to_owned(),
            "one_verified" => format!("only one verified copy ({})", t("holder")),
            "one_administration" => format!("every verified copy is under one administration ({})", t("operator")),
            "shared_domain" => format!("every verified copy depends on the same {} ({})", t("domain"), t("value")),
            "undeclared_domain" => {
                format!("{} undeclared for {}: independence not proven", t("domain"), plural(n("count"), "verified copy", "verified copies"))
            }
            "copies" => format!("{} of {} complete copies verified", n("have"), n("target")),
            "operators" => format!("{} of {} independent operators", n("have"), n("target")),
            "sites" => format!("{} of {} declared distinct sites", n("have"), n("target")),
            "offline_copies" => format!("{} of {} offline copies verified", n("have"), n("target")),
            "operator_limit" => format!("{} copies with {}, above the limit of {}", n("count"), t("operator"), n("limit")),
            other => other.to_owned(),
        }
    }
}

fn within(at: Option<&str>, now: &Timestamp, days: u32) -> bool {
    at.and_then(|a| Timestamp::parse(a).ok()).is_some_and(|t| now.plus_days(-i64::from(days)).0 <= t.0)
}

fn administration(c: &CopyView) -> String {
    c.domains.get("administration").cloned().unwrap_or_else(|| c.operator.clone())
}

type PlacementRow = (
    String,
    String,
    i64,
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<String>,
    i64,
    Option<String>,
    i64,
    i64,
    Option<String>,
    i64,
    Option<String>,
);

fn copies_for(ws: &Workspace, local: &LocalCopy, me: Option<&NodeCard>, peers: &[PeerView], now: &Timestamp) -> Result<Vec<CopyView>> {
    let window = local.preservation.verify_online_days;
    let mut out = Vec::new();
    let verified_at = last_valid_audit(ws, &local.name)?;
    let complete = local.outcome == Outcome::Valid;
    let state = if !complete {
        "corrupt"
    } else if within(verified_at.as_deref(), now, window) {
        "fully_verified"
    } else if verified_at.is_some() {
        "expired"
    } else {
        "reported"
    };
    out.push(CopyView {
        holder: "this node".into(),
        operator: me.map_or_else(|| "this node's operator (undeclared)".to_owned(), |c| c.operator.clone()),
        domains: me.map(|c| c.domains.clone()).unwrap_or_default(),
        kind: "online".into(),
        state: state.into(),
        counts: state == "fully_verified",
        release: Some(local.release.clone()),
        checked: None,
        verified_at,
        detail: (!complete).then(|| "objects are missing or damaged here; run `4eve repair` or `4eve follow sync`".to_owned()),
        missing: None,
    });
    if local.own {
        for m in crate::media::list(ws, Some(&local.name))? {
            let (state, counts) = match m.state.as_str() {
                "current" if !m.superseded => ("fully_verified", true),
                "current" => ("stale", false),
                "overdue" => ("expired", false),
                "unknown" => ("inaccessible", false),
                "damaged" => ("corrupt", false),
                _ => ("lost", false),
            };
            let mut domains = me.map(|c| c.domains.clone()).unwrap_or_default();
            domains.remove("site");
            domains.remove("power");
            domains.remove("network");
            out.push(CopyView {
                holder: format!("medium:{}", m.label),
                operator: me.map_or_else(|| "this node's operator (undeclared)".to_owned(), |c| c.operator.clone()),
                domains,
                kind: "offline".into(),
                state: state.into(),
                counts,
                release: Sha256Digest::parse(&m.release_sha256).ok().map(|sha256| ReleaseRef { sequence: m.sequence, sha256 }),
                checked: m.last_checked.clone(),
                verified_at: m.last_verified.clone(),
                detail: Some(format!("release {}", m.sequence)),
                missing: Some(BTreeSet::new()),
            });
        }
    }
    let mut stmt = ws
        .db
        .prepare(
            "SELECT node_id, checked, reachable, sequence, sha256, objects_expected, objects_present, missing, missing_truncated, holder_verified, sample_checked, sample_ok, sample_at, full_ok, full_at
             FROM placements WHERE collection_id = ?1",
        )
        .map_err(sql)?;
    let rows: Vec<PlacementRow> = stmt
        .query_map(params![local.collection_id], |r| {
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
            ))
        })
        .map_err(sql)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql)?;
    for (
        node_id,
        checked,
        reachable,
        sequence,
        sha,
        expected,
        present,
        missing,
        truncated,
        holder_verified,
        sample_checked,
        sample_ok,
        sample_at,
        full_ok,
        full_at,
    ) in rows
    {
        let Some(peer) = peers.iter().find(|p| p.node_id == node_id) else { continue };
        let release = sequence.zip(sha).and_then(|(s, h)| Sha256Digest::parse(&h).ok().map(|d| ReleaseRef { sequence: s as u64, sha256: d }));
        let current = release.as_ref() == Some(&local.release);
        let missing_set: BTreeSet<String> = missing.as_deref().and_then(|m| serde_json::from_str(m).ok()).unwrap_or_default();
        let complete = expected == present && missing_set.is_empty();
        let state = if reachable == 0 {
            "inaccessible"
        } else if (full_at.is_some() && full_ok == 0) || (sample_at.is_some() && sample_ok == 0 && sample_checked > 0) || !complete {
            "corrupt"
        } else if !current {
            "stale"
        } else if within(full_at.as_deref(), now, window) {
            "witnessed"
        } else if within(sample_at.as_deref(), now, window) {
            "sampled"
        } else if within(holder_verified.as_deref(), now, window) {
            "fully_verified"
        } else if full_at.is_some() || sample_at.is_some() || holder_verified.is_some() {
            "expired"
        } else {
            "reported"
        };
        out.push(CopyView {
            holder: node_id.clone(),
            operator: peer.operator.clone(),
            domains: peer.domains.clone(),
            kind: "online".into(),
            state: state.into(),
            counts: matches!(state, "witnessed" | "sampled" | "fully_verified"),
            release,
            checked: Some(checked),
            verified_at: full_at.or(sample_at).or(holder_verified),
            detail: match state {
                "inaccessible" => Some("not reachable at the last check: unknown, not lost".to_owned()),
                "corrupt" if !complete => Some(format!("{} of {} objects present", present.unwrap_or(0), expected.unwrap_or(0))),
                "corrupt" => Some("an object read from this copy did not match its digest".to_owned()),
                _ => None,
            },
            missing: (truncated == 0).then_some(missing_set),
        });
    }
    Ok(out)
}

fn evaluate(local: &LocalCopy, copies: Vec<CopyView>) -> CollectionPlacement {
    let p = &local.preservation;
    let verified: Vec<&CopyView> = copies.iter().filter(|c| c.counts).collect();
    let operators: BTreeSet<String> = verified.iter().map(|c| administration(c)).collect();
    let sites: BTreeSet<&String> = verified.iter().filter_map(|c| c.domains.get("site")).collect();
    let offline = verified.iter().filter(|c| c.kind == "offline").count() as u32;
    let mut findings = Vec::new();
    let status = if verified.is_empty() {
        findings.push(Finding::new("none_verified", Values::new()));
        "unknown"
    } else if verified.len() == 1 {
        findings.push(Finding::new("one_verified", values([("holder", verified[0].holder.clone().into())])));
        "last_verified_copy"
    } else {
        let mut critical = false;
        if operators.len() < 2 {
            critical = true;
            findings.push(Finding::new("one_administration", values([("operator", operators.iter().next().cloned().unwrap_or_default().into())])));
        }
        for domain in ["provider", "site", "power", "network", "identity", "billing", "update_channel", "subcontractor"] {
            let values_seen: BTreeSet<Option<&String>> = verified.iter().map(|c| c.domains.get(domain)).collect();
            if values_seen.len() == 1 {
                if let Some(Some(v)) = values_seen.iter().next() {
                    critical = true;
                    findings.push(Finding::new("shared_domain", values([("domain", domain.into()), ("value", v.as_str().into())])));
                }
            }
            let unknown = verified.iter().filter(|c| !c.domains.contains_key(domain)).count();
            if unknown > 0 && matches!(domain, "provider" | "site") {
                findings.push(Finding::new("undeclared_domain", values([("domain", domain.into()), ("count", unknown.into())])));
            }
        }
        if critical {
            "critical"
        } else {
            let mut below = false;
            let mut short = |code: &str, have: u32, target: u32| {
                if have < target {
                    below = true;
                    findings.push(Finding::new(code, values([("have", have.into()), ("target", target.into())])));
                }
            };
            short("copies", verified.len() as u32, p.copies);
            short("operators", operators.len() as u32, p.operators);
            if let Some(s) = p.sites {
                short("sites", sites.len() as u32, s);
            }
            short("offline_copies", offline, p.offline_copies);
            if let Some(max) = p.max_copies_per_operator {
                for op in &operators {
                    let n = verified.iter().filter(|c| &administration(c) == op).count() as u32;
                    if n > max {
                        below = true;
                        findings.push(Finding::new("operator_limit", values([("operator", op.as_str().into()), ("count", n.into()), ("limit", max.into())])));
                    }
                }
            }
            if below { "below_target" } else { "healthy" }
        }
    };
    CollectionPlacement {
        collection_id: local.collection_id.clone(),
        name: local.name.clone(),
        own: local.own,
        release: local.release.clone(),
        policy: p.clone(),
        verified_copies: verified.len() as u32,
        independent_operators: operators.len() as u32,
        sites: sites.len() as u32,
        offline_copies: offline,
        status: status.into(),
        reasons: findings.iter().map(Finding::english).collect(),
        findings,
        copies,
    }
}

/// Every copy of every collection this node holds, with its state and the collection's status
/// against its published copy targets. Nothing is contacted: run `check` first.
pub fn status(ws: &Workspace) -> Result<Vec<CollectionPlacement>> {
    Ok(placements_of(ws)?.1)
}

/// The copies this node holds, each with its placement across nodes.
fn placements_of(ws: &Workspace) -> Result<(Vec<LocalCopy>, Vec<CollectionPlacement>)> {
    let me = card(ws).ok().map(|c| c.card);
    let peers = list_peers(ws)?;
    let now = ws.now()?;
    let locals = local_copies(ws)?;
    let placements = locals.iter().map(|l| Ok(evaluate(l, copies_for(ws, l, me.as_ref(), &peers, &now)?))).collect::<Result<Vec<_>>>()?;
    Ok((locals, placements))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Counted {
    pub recoverable: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LossOutcome {
    pub collection_id: String,
    pub name: String,
    pub verified_before: u32,
    pub verified_after: u32,
    pub objects: Counted,
    pub bytes: Counted,
    pub works: Counted,
    pub status_after: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LossScenario {
    /// `administration`, `provider`, `site`, …
    pub domain: String,
    /// The declared value, or `unknown` for copies that do not declare this domain.
    pub value: String,
    /// Verified copies this scenario removes.
    pub copies_removed: Vec<String>,
    pub collections: Vec<LossOutcome>,
}

/// Remove, in turn, every verified copy sharing one declared failure-domain value (one
/// operator, provider, site, …) and measure what stays recoverable from the others.
pub fn correlated_loss(ws: &Workspace) -> Result<Vec<LossScenario>> {
    let (locals, placements) = placements_of(ws)?;
    loss_scenarios(&locals, &placements)
}

fn loss_scenarios(locals: &[LocalCopy], placements: &[CollectionPlacement]) -> Result<Vec<LossScenario>> {
    let mut scenarios: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for placement in placements {
        for c in placement.copies.iter().filter(|c| c.counts) {
            scenarios.entry(("administration".into(), administration(c))).or_default().insert(c.holder.clone());
            for domain in DOMAINS.iter().filter(|d| **d != "administration") {
                let value = c.domains.get(*domain).cloned().unwrap_or_else(|| "unknown".into());
                scenarios.entry(((*domain).into(), value)).or_default().insert(c.holder.clone());
            }
        }
    }
    let mut out = Vec::new();
    for ((domain, value), holders) in scenarios {
        let mut collections = Vec::new();
        for (local, placement) in locals.iter().zip(placements) {
            let remaining: Vec<&CopyView> = placement.copies.iter().filter(|c| c.counts && !holders.contains(&c.holder)).collect();
            let required = local.catalog.required_objects()?;
            let held = |digest: &Sha256Digest| {
                remaining.iter().any(|c| match &c.missing {
                    Some(missing) => !missing.contains(digest.hex()),
                    None if c.holder == "this node" => local.bundle.join(digest.object_path()).is_file(),
                    None => false,
                })
            };
            let mut objects = Counted { total: required.len() as u64, ..Counted::default() };
            let mut bytes = Counted::default();
            let mut recoverable_artifacts = BTreeSet::new();
            for (digest, object) in &required {
                bytes.total += object.bytes;
                if held(digest) {
                    objects.recoverable += 1;
                    bytes.recoverable += object.bytes;
                    recoverable_artifacts.extend(object.artifacts.iter().cloned());
                }
            }
            let mut works: BTreeMap<&str, bool> = BTreeMap::new();
            for edition in local.catalog.editions.values() {
                let included: Vec<&String> = local.catalog.artifacts_of(&edition.id).into_iter().filter(|a| a.included).map(|a| &a.id).collect();
                if included.is_empty() {
                    continue;
                }
                let whole = included.iter().all(|a| recoverable_artifacts.contains(*a));
                let entry = works.entry(edition.work_id.as_str()).or_insert(false);
                *entry |= whole;
            }
            let after = evaluate(local, placement.copies.iter().filter(|c| !holders.contains(&c.holder)).cloned().collect());
            collections.push(LossOutcome {
                collection_id: local.collection_id.clone(),
                name: local.name.clone(),
                verified_before: placement.verified_copies,
                verified_after: remaining.len() as u32,
                objects,
                bytes,
                works: Counted { recoverable: works.values().filter(|w| **w).count() as u64, total: works.len() as u64 },
                status_after: if remaining.is_empty() { "unrecoverable here".into() } else { after.status },
            });
        }
        out.push(LossScenario { domain, value, copies_removed: holders.into_iter().collect(), collections });
    }
    Ok(out)
}

/// The failure-domain value whose loss would leave the least of a collection here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorstLoss {
    pub domain: String,
    pub value: String,
    /// Verified copies left after that loss.
    pub verified_after: u32,
    pub objects: Counted,
    pub works: Counted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairAction {
    /// `verify`, `repair`, `reach`, `update`, `add_copy`, `add_independent_copy` or `add_offline_copy`.
    pub action: String,
    /// The step in English, with the commands that take it.
    pub detail: String,
    /// The step as a code, for interfaces that word it themselves: `repair_here`,
    /// `resync_here`, `replace_medium`, `peer_damaged`, `unreachable`, `older_release` or
    /// `not_verified` (holder, operator); `single_loss` (domain, value); `more_copies`,
    /// `more_operators`, `more_sites` or `more_offline` (count).
    #[serde(default)]
    pub step: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: Values,
    /// The command that takes the step on this node, when one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

/// One collection in the order of repairs across nodes, with what decided its place.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairPriority {
    pub rank: u32,
    pub collection_id: String,
    pub name: String,
    /// The collection's placement status (`placement status`).
    pub status: String,
    pub verified_copies: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worst_single_loss: Option<WorstLoss>,
    /// Copies, independent operators, declared sites and offline copies still missing against
    /// the published targets.
    pub missing_placements: u32,
    /// Days since the least recently verified counting copy was read; absent when none counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_verification_days: Option<i64>,
    /// Works and bytes no other collection on this node holds (uniqueness as far as this node knows).
    pub unique_works: u64,
    pub unique_bytes: u64,
    /// Verified copies a repair can be taken from: online ones need no person.
    pub sources_online: u32,
    pub sources: u32,
    pub reasons: Vec<String>,
    pub actions: Vec<RepairAction>,
}

fn permille(c: &Counted) -> u64 {
    (c.recoverable * 1000).checked_div(c.total).unwrap_or(1000)
}

/// Which of two collections to repair first (spec §10): the one with fewer verified copies (none,
/// then one), then the one a single failure-domain loss hurts most, then the one missing more
/// independent placements, verified longest ago, holding more unique works and bytes, and with
/// fewer sources to repair from. Access counts and popularity are never inputs.
pub fn priority_order(a: &RepairPriority, b: &RepairPriority) -> std::cmp::Ordering {
    let loss =
        |p: &RepairPriority| p.worst_single_loss.as_ref().map_or((1000, 1000, u32::MAX), |l| (permille(&l.works), permille(&l.objects), l.verified_after));
    let age = |p: &RepairPriority| p.oldest_verification_days.unwrap_or(i64::MAX);
    a.verified_copies
        .min(2)
        .cmp(&b.verified_copies.min(2))
        .then_with(|| loss(a).cmp(&loss(b)))
        .then_with(|| b.missing_placements.cmp(&a.missing_placements))
        .then_with(|| age(b).cmp(&age(a)))
        .then_with(|| b.unique_works.cmp(&a.unique_works))
        .then_with(|| b.unique_bytes.cmp(&a.unique_bytes))
        .then_with(|| a.sources_online.cmp(&b.sources_online))
        .then_with(|| a.sources.cmp(&b.sources))
        .then_with(|| a.name.cmp(&b.name))
}

/// Every collection this node holds, in the order to repair or add copies across nodes, each
/// with the next steps. Nothing is contacted: run `check` first.
pub fn repair_priorities(ws: &Workspace) -> Result<Vec<RepairPriority>> {
    let (locals, placements) = placements_of(ws)?;
    priorities(ws, &locals, &placements)
}

/// The copies of every collection with its status, and the order of repairs, from one look at
/// the copies this node holds.
pub fn status_and_plan(ws: &Workspace) -> Result<(Vec<CollectionPlacement>, Vec<RepairPriority>)> {
    let (locals, placements) = placements_of(ws)?;
    let plan = priorities(ws, &locals, &placements)?;
    Ok((placements, plan))
}

fn priorities(ws: &Workspace, locals: &[LocalCopy], placements: &[CollectionPlacement]) -> Result<Vec<RepairPriority>> {
    let scenarios = loss_scenarios(locals, placements)?;
    let now = ws.now()?;
    let required: Vec<BTreeMap<Sha256Digest, four_eve_core::bundle::RequiredObject>> =
        locals.iter().map(|l| l.catalog.required_objects()).collect::<Result<_>>()?;
    let mut holders: BTreeMap<&Sha256Digest, usize> = BTreeMap::new();
    for digest in required.iter().flat_map(|r| r.keys()) {
        *holders.entry(digest).or_default() += 1;
    }
    let mut out = Vec::new();
    for ((local, placement), required) in locals.iter().zip(placements).zip(&required) {
        let unique: Vec<&four_eve_core::bundle::RequiredObject> = required.iter().filter(|(d, _)| holders.get(d) == Some(&1)).map(|(_, o)| o).collect();
        let unique_artifacts: BTreeSet<&String> = unique.iter().flat_map(|o| o.artifacts.iter()).collect();
        let unique_works: BTreeSet<&str> = local
            .catalog
            .editions
            .values()
            .filter(|e| local.catalog.artifacts_of(&e.id).iter().any(|a| a.included && unique_artifacts.contains(&a.id)))
            .map(|e| e.work_id.as_str())
            .collect();
        let counting: Vec<&CopyView> = placement.copies.iter().filter(|c| c.counts).collect();
        // Only declared values are failure domains here: copies that leave a domain undeclared
        // are not known to share it (their unproven independence is in the reasons, and
        // `placement loss` still groups them).
        let worst_single_loss = scenarios
            .iter()
            .filter(|s| s.value != "unknown")
            .filter_map(|s| s.collections.iter().find(|c| c.name == local.name).map(|c| (s, c)))
            .filter(|(_, c)| c.verified_after < c.verified_before)
            .min_by_key(|(s, c)| (permille(&c.works), permille(&c.objects), c.verified_after, s.domain.clone(), s.value.clone()))
            .map(|(s, c)| WorstLoss {
                domain: s.domain.clone(),
                value: s.value.clone(),
                verified_after: c.verified_after,
                objects: c.objects.clone(),
                works: c.works.clone(),
            });
        let p = &placement.policy;
        let missing_copies = p.copies.saturating_sub(placement.verified_copies);
        let missing_operators = p.operators.saturating_sub(placement.independent_operators);
        let missing_sites = p.sites.map_or(0, |s| s.saturating_sub(placement.sites));
        let missing_offline = p.offline_copies.saturating_sub(placement.offline_copies);
        let oldest_verification_days =
            counting.iter().filter_map(|c| c.verified_at.as_deref().and_then(|v| Timestamp::parse(v).ok())).map(|t| (now.0 - t.0).max(0) / 86_400).max();
        let actions = next_steps(local, placement, worst_single_loss.as_ref(), [missing_copies, missing_operators, missing_sites, missing_offline]);
        out.push(RepairPriority {
            rank: 0,
            collection_id: local.collection_id.clone(),
            name: local.name.clone(),
            status: placement.status.clone(),
            verified_copies: placement.verified_copies,
            worst_single_loss,
            missing_placements: missing_copies + missing_operators + missing_sites + missing_offline,
            oldest_verification_days,
            unique_works: unique_works.len() as u64,
            unique_bytes: unique.iter().map(|o| o.bytes).sum(),
            sources_online: counting.iter().filter(|c| c.kind == "online").count() as u32,
            sources: counting.len() as u32,
            reasons: placement.reasons.clone(),
            actions,
        });
    }
    out.sort_by(priority_order);
    for (i, p) in out.iter_mut().enumerate() {
        p.rank = i as u32 + 1;
    }
    Ok(out)
}

/// What to do about each copy that does not count, then about the targets not met.
fn next_steps(
    local: &LocalCopy,
    placement: &CollectionPlacement,
    worst: Option<&WorstLoss>,
    [copies, operators, sites, offline]: [u32; 4],
) -> Vec<RepairAction> {
    let n = &local.name;
    let mut out = Vec::new();
    let mut step = |action: &str, code: &str, values: Values, command: Option<String>, detail: String| {
        out.push(RepairAction { action: action.into(), detail, step: code.into(), values, command });
    };
    for c in &placement.copies {
        let who = if c.holder == "this node" { "this node".to_owned() } else { format!("{} ({})", c.holder, c.operator) };
        let copy = values([("holder", c.holder.as_str().into()), ("operator", c.operator.as_str().into())]);
        let verify = if c.holder == "this node" {
            format!("4eve audit --collection {n}")
        } else if let Some(label) = c.holder.strip_prefix("medium:") {
            format!("4eve custody media verify \"{label}\"")
        } else {
            format!("4eve placement check --full --collection {n}")
        };
        match c.state.as_str() {
            "corrupt" if c.holder == "this node" && local.own => {
                let command = format!("4eve repair plan --collection {n}");
                let detail = format!("this node's copy is damaged or incomplete: `{command}`, then `4eve repair run`");
                step("repair", "repair_here", copy, Some(command), detail);
            }
            "corrupt" if c.holder == "this node" => {
                let command = format!("4eve audit --collection {n}");
                let detail = format!(
                    "this node's copy is damaged or incomplete: `{command}` quarantines damaged files and `4eve follow sync {n}` fetches verified ones"
                );
                step("repair", "resync_here", copy, Some(command), detail);
            }
            "corrupt" if c.kind == "offline" => {
                let command = format!("4eve export --collection {n} --output <folder>");
                let detail = format!("{who} is damaged: export a new copy (`{command}`) and record the old medium as lost if it cannot be read");
                step("repair", "replace_medium", copy, Some(command), detail);
            }
            "corrupt" => step(
                "repair",
                "peer_damaged",
                copy,
                None,
                format!("{who} holds a damaged or incomplete copy: its next `4eve follow sync` fetches verified files"),
            ),
            "inaccessible" => {
                step("reach", "unreachable", copy, None, format!("{who} could not be reached or read at the last check: unknown, not lost; ask its operator"))
            }
            "stale" => step("update", "older_release", copy, None, format!("{who} holds an older release; it updates with its next sync")),
            "expired" | "reported" => {
                let detail = format!("{who} has not been read in full or sampled within the policy's window: `{verify}`");
                step("verify", "not_verified", copy, Some(verify), detail);
            }
            _ => {}
        }
    }
    let share_command = local.own.then(|| format!("4eve trust export --collection {n}"));
    let share = match &share_command {
        Some(command) => format!("send `{command}` through a channel you trust to an operator who then runs `4eve follow add`"),
        None => "ask the collection's curators or another operator to keep a copy".to_owned(),
    };
    if let Some(l) = worst.filter(|l| l.verified_after == 0) {
        let loss = values([("domain", l.domain.as_str().into()), ("value", l.value.as_str().into())]);
        let detail = format!("losing {}={} would leave no verified copy known here: add a copy outside it ({share})", l.domain, l.value);
        step("add_independent_copy", "single_loss", loss, share_command.clone(), detail);
    }
    let count = |k: u32| values([("count", k.into())]);
    if copies > 0 {
        let detail = format!("{copies} more verified complete cop{} needed: {share}", if copies == 1 { "y" } else { "ies" });
        step("add_copy", "more_copies", count(copies), share_command.clone(), detail);
    }
    if operators > 0 {
        let detail = format!("{operators} more independent operator{} needed: {share}", if operators == 1 { "" } else { "s" });
        step("add_independent_copy", "more_operators", count(operators), share_command.clone(), detail);
    }
    if sites > 0 {
        let detail = format!("{sites} more declared site{} needed: {share}", if sites == 1 { "" } else { "s" });
        step("add_independent_copy", "more_sites", count(sites), share_command.clone(), detail);
    }
    if offline > 0 {
        let command = local.own.then(|| format!("4eve export --collection {n} --output <removable medium> --label <label>"));
        let how = match &command {
            Some(command) => format!("`{command}`, then keep the medium offline"),
            None => "offline copies of a followed collection are kept by its publisher and are not visible here".to_owned(),
        };
        let detail = format!("{offline} more verified offline cop{} needed: {how}", if offline == 1 { "y" } else { "ies" });
        step("add_offline_copy", "more_offline", count(offline), command, detail);
    }
    out
}

/// Aggregates for public status pages: how many collections are in each state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlacementSummary {
    pub collections: u64,
    pub healthy: u64,
    pub below_target: u64,
    pub critical: u64,
    pub last_verified_copy: u64,
    pub unknown: u64,
    /// Peer nodes this node checks.
    pub peers: u64,
}

pub fn summary(ws: &Workspace) -> Result<PlacementSummary> {
    let mut s = PlacementSummary { peers: list_peers(ws)?.len() as u64, ..PlacementSummary::default() };
    for p in status(ws)? {
        s.collections += 1;
        match p.status.as_str() {
            "healthy" => s.healthy += 1,
            "below_target" => s.below_target += 1,
            "critical" => s.critical += 1,
            "last_verified_copy" => s.last_verified_copy += 1,
            _ => s.unknown += 1,
        }
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_documented_domains_are_accepted() {
        let d = parse_domains(&["provider=cloudco".into(), "update-channel=stable mirror".into()]).expect("domains");
        assert_eq!(d.get("provider").map(String::as_str), Some("cloudco"));
        assert_eq!(d.get("update_channel").map(String::as_str), Some("stable mirror"));
        assert_eq!(parse_domains(&["colour=blue".into()]).expect_err("unknown").code, Code::Usage);
        assert_eq!(parse_domains(&["provider".into()]).expect_err("no value").code, Code::Usage);
        assert_eq!(parse_domains(&["site=".into()]).expect_err("empty").code, Code::Usage);
    }

    #[test]
    fn a_card_signature_covers_every_field() {
        let key = KeyPair::test_only("card");
        let card = NodeCard {
            schema: "4eve.node-card/1".into(),
            node_id: key.key_id(),
            public_key: key.public_hex(),
            operator: "Archive B".into(),
            domains: BTreeMap::from([("provider".to_owned(), "cloudco".to_owned())]),
            url: None,
            created: "2027-03-01T10:00:00Z".into(),
        };
        let bytes = strict_json::to_document_bytes(&card).expect("bytes");
        let signature = key.sign_with_context(CARD_CONTEXT, "node-card", &bytes, Timestamp::parse(&card.created).expect("time")).signature;
        let mut signed = SignedCard { card, signature };
        verify_card(&signed).expect("valid");
        signed.card.domains.insert("provider".into(), "selfhosted".into());
        assert_eq!(verify_card(&signed).expect_err("altered").code, Code::CardInvalid);
    }

    /// The calmest collection: nothing about it calls for a repair before any other.
    fn calm(name: &str) -> RepairPriority {
        RepairPriority {
            rank: 0,
            collection_id: format!("col_{name}"),
            name: name.into(),
            status: "healthy".into(),
            verified_copies: 2,
            worst_single_loss: None,
            missing_placements: 0,
            oldest_verification_days: Some(0),
            unique_works: 0,
            unique_bytes: 0,
            sources_online: 9,
            sources: 9,
            reasons: Vec::new(),
            actions: Vec::new(),
        }
    }

    fn lost(works: u64, verified_after: u32) -> Option<WorstLoss> {
        Some(WorstLoss {
            domain: "provider".into(),
            value: "cloudco".into(),
            verified_after,
            objects: Counted { recoverable: works, total: 3 },
            works: Counted { recoverable: works, total: 3 },
        })
    }

    /// Make `p` as urgent as possible on every criterion after the `criterion`-th.
    fn urgent_after(mut p: RepairPriority, criterion: usize) -> RepairPriority {
        if criterion < 1 {
            p.worst_single_loss = lost(0, 0);
        }
        if criterion < 2 {
            p.missing_placements = 9;
        }
        if criterion < 3 {
            p.oldest_verification_days = Some(999);
        }
        if criterion < 4 {
            p.unique_works = 9;
        }
        if criterion < 5 {
            p.unique_bytes = 9_000;
        }
        if criterion < 6 {
            p.sources_online = 0;
        }
        if criterion < 7 {
            p.sources = 0;
        }
        p
    }

    #[test]
    fn repairs_are_ranked_by_each_documented_criterion_before_the_next() {
        // Each case: the first collection is more urgent by one criterion and must come first
        // even though the second is more urgent by every later criterion.
        let cases = [
            (
                "no verified copy before the last one",
                RepairPriority { verified_copies: 0, ..calm("x") },
                urgent_after(RepairPriority { verified_copies: 1, ..calm("y") }, 0),
            ),
            ("the last verified copy before two", RepairPriority { verified_copies: 1, ..calm("x") }, urgent_after(calm("y"), 0)),
            (
                "a loss leaving fewer works",
                RepairPriority { worst_single_loss: lost(1, 1), ..calm("x") },
                urgent_after(RepairPriority { worst_single_loss: lost(2, 0), ..calm("y") }, 1),
            ),
            (
                "the same loss leaving fewer copies",
                RepairPriority { worst_single_loss: lost(1, 0), ..calm("x") },
                urgent_after(RepairPriority { worst_single_loss: lost(1, 1), ..calm("y") }, 1),
            ),
            (
                "more missing placements",
                RepairPriority { missing_placements: 2, ..calm("x") },
                urgent_after(RepairPriority { missing_placements: 1, ..calm("y") }, 2),
            ),
            (
                "an older verification",
                RepairPriority { oldest_verification_days: Some(90), ..calm("x") },
                urgent_after(RepairPriority { oldest_verification_days: Some(10), ..calm("y") }, 3),
            ),
            ("more unique works", RepairPriority { unique_works: 3, ..calm("x") }, urgent_after(RepairPriority { unique_works: 2, ..calm("y") }, 4)),
            ("more unique bytes", RepairPriority { unique_bytes: 500, ..calm("x") }, urgent_after(RepairPriority { unique_bytes: 100, ..calm("y") }, 5)),
            ("fewer online sources", RepairPriority { sources_online: 1, ..calm("x") }, urgent_after(RepairPriority { sources_online: 2, ..calm("y") }, 6)),
            ("fewer sources", RepairPriority { sources: 1, ..calm("x") }, RepairPriority { sources: 2, ..calm("y") }),
        ];
        for (why, first, second) in cases {
            assert_eq!(priority_order(&first, &second), std::cmp::Ordering::Less, "{why}");
            assert_eq!(priority_order(&second, &first), std::cmp::Ordering::Greater, "{why}");
        }
    }
}
