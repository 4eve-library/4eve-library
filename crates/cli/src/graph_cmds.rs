//! `4eve graph export|pending|review` (feature `intelligence`): the knowledge graph of the active
//! release for an audience, and reviewers' decisions on its inferred edges (AI-03).

use crate::bundle_cmds::text_for;
use crate::common::{Out, Target, open_workspace};
use crate::{GraphCmd, GraphScope};
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_intelligence::graph::{self, Basis, Graph, Review};
use four_eve_storage::graph_reviews::{self, EdgeDecision, ReviewRequest};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

/// Build the graph of the target's active release for the scope's audience, with the reviewers'
/// decisions of this workspace applied (a bare bundle has none).
fn build(target: &Target, scope: &GraphScope, keep_rejected: bool) -> Result<Graph> {
    build_for(target, &scope.audience, scope.purpose.as_deref(), None, keep_rejected)
}

/// The graph a node serves (`serve --graph`): the public audience with the node's purpose and
/// territory, the reviewers' decisions applied and rejected edges left out.
pub fn public_graph(target: &Target, purpose: Option<&str>, territory: Option<&str>) -> Result<Graph> {
    build_for(target, "public", purpose, territory, false)
}

/// Identifies the reviewers' decisions on a collection's graph, so a node rebuilds its graph
/// when one changes.
pub fn decisions_key(target: &Target) -> Result<String> {
    let lines: Vec<String> = decisions(target)?.iter().map(|(edge, r)| format!("{edge}={}", r.decision)).collect();
    Ok(four_eve_core::digest::Sha256Digest::of_bytes(lines.join("\n").as_bytes()).hex().to_owned())
}

fn build_for(target: &Target, audience: &str, purpose: Option<&str>, territory: Option<&str>, keep_rejected: bool) -> Result<Graph> {
    let ctx = target.context(audience, purpose, territory)?;
    let restrictions = target.restrictions()?;
    let restricted = |ids: &[&str]| restrictions.of(ids).is_some();
    let extractor = text_for(target);
    let input = graph::BuildInput {
        release: &target.release,
        release_digest: &target.digest,
        catalog: &target.catalog,
        context: &ctx,
        text_for: &extractor,
        restricted: &restricted,
        built_at: ctx.clock.now,
    };
    let mut g = graph::build(&input);
    graph::apply_reviews(&mut g, &decisions(target)?, keep_rejected);
    Ok(g)
}

fn decisions(target: &Target) -> Result<BTreeMap<String, Review>> {
    let Some(ws) = target.ws() else { return Ok(BTreeMap::new()) };
    Ok(graph_reviews::reviews(&ws, &target.release.collection.id)?
        .into_iter()
        .map(|r| (r.edge_id, Review { decision: r.decision.as_str().to_owned(), reviewer: r.reviewer, at: r.at.format(), reason: r.reason }))
        .collect())
}

fn summary(g: &Graph) -> String {
    let c = &g.counts;
    format!(
        "{} nodes, {} edges ({} declared by signed records, {} quotations, {} inferred: {} confirmed, {} rejected, {} awaiting review){}{}",
        c.nodes,
        c.edges,
        c.declared,
        c.quoted,
        c.inferred,
        c.confirmed,
        c.rejected,
        c.unreviewed,
        if c.orphaned_reviews > 0 { format!("; {} decision(s) concern edges this release no longer yields", c.orphaned_reviews) } else { String::new() },
        if c.truncated { "; inference stopped at a limit (declared edges are complete)" } else { "" }
    )
}

pub fn graph(root: Option<&Path>, cmd: &GraphCmd, out: &Out) -> Result<u8> {
    match cmd {
        GraphCmd::Export { scope, format, output, with_rejected } => {
            let target = Target::open(root, scope.collection.as_deref(), scope.trust.as_deref(), false)?;
            out.progress(&format!(
                "Building the {} knowledge graph of release {} of {}...",
                scope.audience, target.release.sequence, target.release.collection.title
            ));
            let g = build(&target, scope, *with_rejected)?;
            let bytes = match format.as_str() {
                "json" => four_eve_core::strict_json::to_document_bytes(&g)?,
                "graphml" => graph::to_graphml(&g).into_bytes(),
                "dot" => graph::to_dot(&g).into_bytes(),
                other => return Err(Error::new(Code::Usage, format!("unknown format {other}; use json, graphml or dot"))),
            };
            match output {
                Some(path) => {
                    if path.exists() {
                        return Err(Error::new(Code::DestinationExists, format!("{} exists; choose a new file", path.display())));
                    }
                    four_eve_core::fsutil::write_atomic(path, &bytes)?;
                    let result = serde_json::json!({
                        "output": path.display().to_string(), "format": format, "bytes": bytes.len(), "audience": g.audience,
                        "release_sequence": g.release_sequence, "release_sha256": g.release_sha256, "counts": g.counts,
                    });
                    out.emit(&result, || {
                        format!("Wrote the {} knowledge graph of release {} to {} ({format}).\n{}", g.audience, g.release_sequence, path.display(), summary(&g))
                    });
                }
                None if format == "json" => out.emit(&g, || String::from_utf8_lossy(&bytes).into_owned()),
                None if out.json => return Err(Error::new(Code::Usage, "GraphML and DOT go to a file with --output when --json is set")),
                None => {
                    let mut stdout = std::io::stdout().lock();
                    stdout.write_all(&bytes).map_err(|e| Error::io("stdout", &e))?;
                }
            }
            Ok(exit::OK)
        }
        GraphCmd::Pending { scope, status } => {
            let target = Target::open(root, scope.collection.as_deref(), scope.trust.as_deref(), false)?;
            let g = build(&target, scope, true)?;
            let wanted = |e: &graph::Edge| match (status.as_str(), e.review.as_ref().map(|r| r.decision.as_str())) {
                ("all", _) => true,
                ("unreviewed", None) => true,
                (s, Some(d)) => s == d,
                _ => false,
            };
            let list: Vec<serde_json::Value> = g
                .edges
                .iter()
                .filter(|e| e.basis == Basis::Inferred && wanted(e))
                .map(|e| serde_json::json!({"edge": e, "summary": graph::describe(&g, e)}))
                .collect();
            out.emit(&list, || {
                let mut s = format!("{} inferred edge(s) ({status}) in the {} graph of release {}:\n", list.len(), g.audience, g.release_sequence);
                for e in g.edges.iter().filter(|e| e.basis == Basis::Inferred && wanted(e)) {
                    s.push_str(&format!(
                        "\n{}  {}\n  {} by {}, confidence {}\u{2030}",
                        e.id,
                        graph::describe(&g, e),
                        e.kind,
                        e.provenance.method,
                        e.confidence_permille
                    ));
                    if let Some(n) = &e.provenance.note {
                        s.push_str(&format!("\n  {n}"));
                    }
                    for q in &e.evidence {
                        s.push_str(&format!("\n  \u{201c}{}\u{201d} ({} {}..{})", q.quote, q.artifact_id, q.start, q.end));
                    }
                    if let Some(r) = &e.review {
                        s.push_str(&format!("\n  {} by {} at {}: {}", r.decision, r.reviewer, r.at, r.reason));
                    }
                    s.push('\n');
                }
                s
            });
            Ok(exit::OK)
        }
        GraphCmd::Review { edge, confirm, reject, clear: _, reason, actor, scope } => {
            let decision = if *confirm {
                Some(EdgeDecision::Confirmed)
            } else if *reject {
                Some(EdgeDecision::Rejected)
            } else {
                None
            };
            let target = Target::open(root, scope.collection.as_deref(), scope.trust.as_deref(), false)?;
            if target.workspace.is_none() {
                return Err(Error::new(
                    Code::Usage,
                    "graph decisions are recorded in a curator workspace; run this in the workspace that holds the collection",
                ));
            }
            let g = build(&target, scope, true)?;
            let collection = target.release.collection.id.clone();
            let found = g.edges.iter().find(|e| &e.id == edge);
            let summary = match found {
                Some(e) if e.basis != Basis::Inferred => {
                    return Err(Error::new(
                        Code::Usage,
                        format!(
                            "{edge} is {} ({}): {}; only inferred edges are reviewed here",
                            e.basis.as_str(),
                            graph::describe(&g, e),
                            if e.basis == Basis::Declared { "correct the signed record instead (`4eve review correct`)" } else { "it is a verbatim quotation" }
                        ),
                    ));
                }
                Some(e) => graph::describe(&g, e),
                // A decision on an edge this release no longer yields can still be reversed.
                None if decision.is_none() => String::new(),
                None => {
                    return Err(Error::new(
                        Code::NotFound,
                        format!("no inferred edge {edge} in the {} graph of release {}", scope.audience, g.release_sequence),
                    ));
                }
            };
            drop(target);
            let mut ws = open_workspace(root)?;
            let previous =
                graph_reviews::review_edge(&mut ws, &ReviewRequest { collection: &collection, edge_id: edge, decision, reason, summary: &summary, actor })?;
            let result = serde_json::json!({
                "edge": edge, "summary": summary, "decision": decision.map_or("cleared", EdgeDecision::as_str),
                "previous": previous.as_ref().map(|p| p.decision.as_str()), "reviewer": actor,
            });
            out.emit(&result, || match decision {
                Some(d) => format!("{edge} {}: {summary}\nExports leave out rejected edges; the decision can be reversed with --clear.", d.as_str()),
                None => format!(
                    "Decision on {edge} reversed{}; the edge is awaiting review again.",
                    previous.map(|p| format!(" (was {})", p.decision.as_str())).unwrap_or_default()
                ),
            });
            Ok(exit::OK)
        }
    }
}
