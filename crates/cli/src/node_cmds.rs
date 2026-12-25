//! `4eve node`, `4eve peer` and `4eve placement`: this node's declared identity, pinned peers,
//! and where verified copies of each collection are, measured against its copy targets.

use crate::common::{Out, open_workspace};
use crate::{NodeCmd, PeerCmd, PlacementCmd};
use four_eve_core::digest::{Sha256Digest, hash_reader};
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_core::strict_json::{self, Limits};
use four_eve_storage::placement::{self, CollectionPlacement, PeerTransport, PeerView, SignedInventory};
use serde_json::json;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

/// Peers over HTTPS: signed inventories and objects read in full and hashed, never stored.
pub struct HttpPeers {
    agent: ureq::Agent,
}

impl HttpPeers {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_recv_body(Some(Duration::from_secs(600)))
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent(format!("4eve/{} (placement check)", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self { agent }
    }

    fn base(peer: &PeerView) -> Result<String> {
        let url = peer.url.as_deref().ok_or_else(|| Error::new(Code::Usage, format!("{} has no bundle view address", peer.node_id)))?;
        four_eve_storage::feeds::check_source(url, peer.allow_http)
    }
}

impl PeerTransport for HttpPeers {
    fn inventory(&self, peer: &PeerView) -> Result<SignedInventory> {
        let url = format!("{}/inventory", Self::base(peer)?);
        let mut response = self.agent.get(&url).call().map_err(|e| Error::new(Code::SourceUnreachable, format!("{url}: {e}")))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(Error::new(Code::SourceUnreachable, format!("{url}: HTTP {status}")));
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(Limits::DOCUMENT.max_bytes as u64)
            .read_to_vec()
            .map_err(|e| Error::new(Code::SourceUnreachable, format!("{url}: {e}")))?;
        strict_json::parse_typed(&bytes, &Limits::DOCUMENT).map_err(|e| Error::new(Code::InventoryInvalid, format!("{url}: {}", e.message)))
    }

    fn object_matches(&self, peer: &PeerView, name: &str, digest: &Sha256Digest, bytes: u64) -> Result<bool> {
        let url = format!("{}/{name}/files/{}", Self::base(peer)?, digest.object_path());
        let mut response = self.agent.get(&url).call().map_err(|e| Error::new(Code::SourceUnreachable, format!("{url}: {e}")))?;
        match response.status().as_u16() {
            200 => {}
            404 | 403 | 410 => return Ok(false),
            503 => {
                // The holder refusing bytes that fail its own fixity check reports a damaged copy.
                let body = response.body_mut().with_config().limit(64 * 1024).read_to_string().unwrap_or_default();
                if body.contains("OBJECT_DIGEST_MISMATCH") || body.contains("OBJECT_MISSING") {
                    return Ok(false);
                }
                return Err(Error::new(Code::SourceUnreachable, format!("{url}: HTTP 503")));
            }
            s => return Err(Error::new(Code::SourceUnreachable, format!("{url}: HTTP {s}"))),
        }
        let reader = response.into_body().into_reader().take(bytes + 1);
        let (got, len) = hash_reader(reader).map_err(|e| Error::new(Code::SourceUnreachable, format!("{url}: {e}")))?;
        Ok(len == bytes && &got == digest)
    }
}

fn describe(p: &CollectionPlacement) -> String {
    let mut lines = vec![format!(
        "{} (release {}): {} — {} verified cop{}, {} independent operator{}, {} offline",
        p.name,
        p.release.sequence,
        p.status.replace('_', " "),
        p.verified_copies,
        if p.verified_copies == 1 { "y" } else { "ies" },
        p.independent_operators,
        if p.independent_operators == 1 { "" } else { "s" },
        p.offline_copies
    )];
    for c in &p.copies {
        lines.push(format!(
            "  {:<24} {:<28} {:<15} {}{}",
            c.holder,
            c.operator,
            c.state,
            c.kind,
            c.detail.as_deref().map(|d| format!(" ({d})")).unwrap_or_default()
        ));
    }
    for r in &p.reasons {
        lines.push(format!("  - {r}"));
    }
    lines.join("\n")
}

/// `4eve probe`: GET the node's health or readiness route and report the answer.
pub fn probe(url: &str, ready: bool, out: &Out) -> Result<u8> {
    let target = format!("{}/api/v1/{}", url.trim_end_matches('/'), if ready { "ready" } else { "health" });
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent(format!("4eve/{} (probe)", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent();
    let mut response = agent.get(&target).call().map_err(|e| Error::new(Code::SourceUnreachable, format!("{target}: {e}")))?;
    let status = response.status().as_u16();
    let body = response.body_mut().with_config().limit(1 << 20).read_to_vec().unwrap_or_default();
    let answer: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    out.emit(&json!({"url": target, "http_status": status, "answer": answer}), || {
        let state = answer.get("status").and_then(serde_json::Value::as_str).unwrap_or("no status");
        format!("{target}: HTTP {status}, {state}")
    });
    Ok(if status == 200 { exit::OK } else { exit::FAILURE })
}

pub fn node(root: Option<&Path>, cmd: &NodeCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        NodeCmd::Init { operator, domains, url, actor } => {
            let card = placement::init_node(&mut ws, operator, placement::parse_domains(domains)?, url.as_deref(), actor)?;
            out.emit(&card, || {
                let undeclared: Vec<&str> = placement::DOMAINS.iter().copied().filter(|d| !card.card.domains.contains_key(*d)).collect();
                format!(
                    "This node is {} ({}).\nDeclared: {}\nUnknown (never counted as independent): {}\nGive other operators its card through a channel they trust: `4eve node card --output node-card.json`.",
                    card.card.node_id,
                    card.card.operator,
                    if card.card.domains.is_empty() { "none".to_owned() } else { card.card.domains.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ") },
                    undeclared.join(", ")
                )
            });
            Ok(exit::OK)
        }
        NodeCmd::Show => {
            let card = placement::card(&ws)?;
            out.emit(&card, || serde_json::to_string_pretty(&card.card).unwrap_or_default());
            Ok(exit::OK)
        }
        NodeCmd::Inventory => {
            let inventory = placement::inventory(&ws)?;
            out.emit(&inventory, || {
                inventory
                    .inventory
                    .collections
                    .iter()
                    .map(|c| {
                        format!(
                            "{} (release {}): {} of {} objects present{}",
                            c.name,
                            c.active_release.sequence,
                            c.objects_present,
                            c.objects_expected,
                            c.verified_at.as_deref().map(|v| format!("; last full read {v}")).unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            Ok(exit::OK)
        }
        NodeCmd::Card { output, contacts } => {
            let value = if *contacts { serde_json::to_value(placement::contact_list(&ws)?) } else { serde_json::to_value(placement::card(&ws)?) }
                .map_err(|e| Error::new(Code::Internal, e.to_string()))?;
            match output {
                Some(path) => {
                    four_eve_core::fsutil::write_new(path, serde_json::to_string_pretty(&value).unwrap_or_default().as_bytes())?;
                    out.emit(&json!({"written": path}), || format!("Wrote {}. Hand it over through a channel the other operators trust.", path.display()));
                }
                None => out.emit(&value, || serde_json::to_string_pretty(&value).unwrap_or_default()),
            }
            Ok(exit::OK)
        }
    }
}

pub fn peer(root: Option<&Path>, cmd: &PeerCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        PeerCmd::Add { file, url, allow_http, actor } => {
            let bytes = std::fs::read(file).map_err(|e| Error::io(file.display(), &e))?;
            let cards = placement::read_cards(&bytes)?;
            let added = placement::add_peers(&mut ws, &cards, url.as_deref(), *allow_http, actor)?;
            out.emit(&json!({"peers": added}), || {
                added
                    .iter()
                    .map(|p| format!("Pinned {} ({}){}", p.node_id, p.operator, p.url.as_deref().map(|u| format!(" at {u}")).unwrap_or_default()))
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            Ok(exit::OK)
        }
        PeerCmd::List => {
            let peers = placement::list_peers(&ws)?;
            out.emit(&json!({"peers": peers}), || {
                if peers.is_empty() {
                    return "No peers. Pin one with `4eve peer add <card.json> --as <operator>`.".to_owned();
                }
                peers
                    .iter()
                    .map(|p| {
                        format!(
                            "{}  {}  {}  {}",
                            p.node_id,
                            p.operator,
                            p.domains.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", "),
                            p.url.as_deref().unwrap_or("-")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            Ok(exit::OK)
        }
        PeerCmd::Remove { node_id, actor } => {
            placement::remove_peer(&mut ws, node_id, actor)?;
            out.emit(&json!({"removed": node_id}), || format!("No longer checking {node_id}."));
            Ok(exit::OK)
        }
    }
}

pub fn placement(root: Option<&Path>, cmd: &PlacementCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        PlacementCmd::Check { sample, full, collection } => {
            let checks = placement::check(&mut ws, &HttpPeers::new(), *sample, *full, collection.as_deref())?;
            let status = placement::status(&ws)?;
            out.emit(&json!({"peers": checks, "collections": status}), || {
                let peers = checks
                    .iter()
                    .map(|c| {
                        if c.reachable {
                            let acknowledged = if c.acknowledged.is_empty() {
                                String::new()
                            } else {
                                format!("; acknowledged case(s) {} through its signed inventory", c.acknowledged.join(", "))
                            };
                            format!("{} ({}): {} collection(s) checked{acknowledged}", c.node_id, c.operator, c.collections.len())
                        } else {
                            format!("{} ({}): not reachable — unknown, not lost ({})", c.node_id, c.operator, c.detail.as_deref().unwrap_or(""))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("{peers}\n\n{}", status.iter().map(describe).collect::<Vec<_>>().join("\n\n"))
            });
            Ok(exit::OK)
        }
        PlacementCmd::Status { collection } => {
            let status: Vec<CollectionPlacement> =
                placement::status(&ws)?.into_iter().filter(|p| collection.as_deref().is_none_or(|c| c == p.name || c == p.collection_id)).collect();
            out.emit(&json!({"collections": status}), || status.iter().map(describe).collect::<Vec<_>>().join("\n\n"));
            Ok(exit::OK)
        }
        PlacementCmd::Loss { domain, value } => {
            let scenarios: Vec<_> = placement::correlated_loss(&ws)?
                .into_iter()
                .filter(|s| domain.as_deref().is_none_or(|d| d == s.domain) && value.as_deref().is_none_or(|v| v == s.value))
                .collect();
            out.emit(&json!({"scenarios": scenarios}), || {
                scenarios
                    .iter()
                    .map(|s| {
                        let lines: Vec<String> = s
                            .collections
                            .iter()
                            .map(|c| {
                                format!(
                                    "  {}: {} → {} verified copies; objects {}/{}, bytes {}/{}, works {}/{} recoverable; {}",
                                    c.name,
                                    c.verified_before,
                                    c.verified_after,
                                    c.objects.recoverable,
                                    c.objects.total,
                                    c.bytes.recoverable,
                                    c.bytes.total,
                                    c.works.recoverable,
                                    c.works.total,
                                    c.status_after.replace('_', " ")
                                )
                            })
                            .collect();
                        format!(
                            "Losing {}={} ({} cop{}):\n{}",
                            s.domain,
                            s.value,
                            s.copies_removed.len(),
                            if s.copies_removed.len() == 1 { "y" } else { "ies" },
                            lines.join("\n")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n")
            });
            Ok(exit::OK)
        }
        PlacementCmd::Plan { collection } => {
            let plan: Vec<_> =
                placement::repair_priorities(&ws)?.into_iter().filter(|p| collection.as_deref().is_none_or(|c| c == p.name || c == p.collection_id)).collect();
            out.emit(&json!({"collections": plan}), || {
                plan.iter()
                    .map(|p| {
                        let loss = p.worst_single_loss.as_ref().map_or_else(
                            || "no single loss known here removes a verified copy".to_owned(),
                            |l| {
                                format!(
                                    "losing {}={} leaves {} verified cop{} and {}/{} works",
                                    l.domain,
                                    l.value,
                                    l.verified_after,
                                    if l.verified_after == 1 { "y" } else { "ies" },
                                    l.works.recoverable,
                                    l.works.total
                                )
                            },
                        );
                        let age = p.oldest_verification_days.map_or_else(|| "none verified".to_owned(), |d| format!("oldest verification {d} days ago"));
                        let mut text = format!(
                            "{}. {} ({}): {} verified; {loss}; {} placements missing; {age}; {} unique works ({} bytes); {} sources ({} online)",
                            p.rank,
                            p.name,
                            p.status.replace('_', " "),
                            p.verified_copies,
                            p.missing_placements,
                            p.unique_works,
                            p.unique_bytes,
                            p.sources,
                            p.sources_online
                        );
                        for a in &p.actions {
                            text.push_str(&format!("\n   - {}: {}", a.action.replace('_', " "), a.detail));
                        }
                        text
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n")
            });
            Ok(exit::OK)
        }
    }
}
