//! The node's knowledge graph (`serve --graph`, optional intelligence; docs/INTELLIGENCE.md):
//! `GET /api/v1/catalogs/{catalog}/graph` gives an overview of a catalog's public graph, and with
//! `?node=` the neighborhood of one node: its edges and the nodes at their other ends.
//!
//! The graph is built for the public audience from what it may see (ADR-0018) and kept per
//! catalog until the release, the restrictions in force or the reviewers' decisions change.
//! Whatever a response contains is checked again against the policy in force at that moment, so
//! a withdrawal, an open case or an expired grant takes effect at once, before any rebuild.

use crate::common::{Restrictions, Target};
use crate::server::{AppState, artifact_decision, context, from_error, json_ok, lib, problem, visible};
use axum::http::StatusCode;
use axum::response::Response;
use four_eve_core::bundle::Catalog;
use four_eve_intelligence::graph::{self, Basis, Edge, Evidence, Graph, Node, NodeKind};
use four_eve_policy::Context;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Edges in one answer, at most.
pub const MAX_LIMIT: usize = 200;
const DEFAULT_LIMIT: usize = 100;
/// A graph is rebuilt at least this often, so grants that start later are included.
const REBUILD_AFTER: Duration = Duration::from_secs(600);

/// A built graph with its nodes and each node's edges found by identifier, and each work's
/// editions in the release it was built from.
pub struct View {
    graph: Graph,
    nodes: HashMap<String, usize>,
    adjacency: HashMap<String, Vec<usize>>,
    editions: HashMap<String, Vec<String>>,
}

impl View {
    fn new(graph: Graph, catalog: &Catalog) -> Self {
        let nodes = graph.nodes.iter().enumerate().map(|(i, n)| (n.id.clone(), i)).collect();
        let mut adjacency: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, e) in graph.edges.iter().enumerate() {
            adjacency.entry(e.source.clone()).or_default().push(i);
            if e.target != e.source {
                adjacency.entry(e.target.clone()).or_default().push(i);
            }
        }
        let mut editions: HashMap<String, Vec<String>> = HashMap::new();
        for (id, e) in &catalog.editions {
            editions.entry(e.work_id.clone()).or_default().push(id.clone());
        }
        Self { graph, nodes, adjacency, editions }
    }

    fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.get(id).map(|i| &self.graph.nodes[*i])
    }

    fn edges_of<'a>(&'a self, id: &str) -> impl Iterator<Item = &'a Edge> + 'a {
        self.adjacency.get(id).into_iter().flatten().map(|i| &self.graph.edges[*i])
    }
}

/// A catalog's graph and what it was built from.
pub struct Cached {
    key: String,
    built: Instant,
    view: Arc<View>,
}

/// What the public audience may see now, checked for every node and edge an answer contains.
struct Gate<'a> {
    t: &'a Target,
    r: &'a Restrictions,
    ctx: &'a Context,
    /// Each work's editions (from the view, built from this release).
    editions: &'a HashMap<String, Vec<String>>,
    /// Works found to have an edition that may be shown now.
    works: RefCell<HashMap<String, bool>>,
    /// Names, institutions and subjects found to rest on a record that may be shown now.
    anchored: RefCell<HashMap<String, bool>>,
}

impl Gate<'_> {
    fn edition(&self, id: &str) -> bool {
        self.t.catalog.editions.get(id).is_some_and(|e| visible(self.t, self.r, self.ctx, e))
    }

    fn work(&self, id: &str) -> bool {
        if let Some(known) = self.works.borrow().get(id) {
            return *known;
        }
        let found = self.editions.get(id).is_some_and(|ids| ids.iter().any(|e| self.edition(e)));
        self.works.borrow_mut().insert(id.to_owned(), found);
        found
    }

    fn record(&self, id: &str) -> bool {
        if self.t.catalog.editions.contains_key(id) {
            self.edition(id)
        } else if self.t.catalog.works.contains_key(id) {
            self.work(id)
        } else {
            true
        }
    }

    /// A quotation stays only while its text may still be indexed, read and machine-processed.
    fn evidence(&self, ev: &Evidence) -> bool {
        self.edition(&ev.edition_id)
            && self
                .t
                .catalog
                .artifacts
                .get(&ev.artifact_id)
                .is_some_and(|a| graph::REQUIRED.iter().all(|act| artifact_decision(self.t, self.r, self.ctx, a, act).allowed))
    }

    fn node(&self, n: &Node) -> bool {
        match n.kind {
            NodeKind::Edition => self.edition(&n.id),
            NodeKind::Work => self.work(&n.id),
            NodeKind::Claim => n.evidence.as_ref().is_none_or(|e| self.evidence(e)),
            // Names, institutions and subjects are shown only through an edge that may be shown.
            NodeKind::Person | NodeKind::Institution | NodeKind::Concept => true,
        }
    }

    /// The edge's records, quotations and works or editions may be shown now.
    fn grounded(&self, view: &View, e: &Edge) -> bool {
        e.provenance.records.iter().all(|r| self.record(r))
            && e.evidence.iter().all(|ev| self.evidence(ev))
            && [&e.source, &e.target].iter().all(|id| view.node(id).is_some_and(|n| self.node(n)))
    }

    /// A name, institution or subject is shown only while a record that may be shown now names
    /// it: a link between two spellings rests on no record of its own.
    fn anchored(&self, view: &View, n: &Node) -> bool {
        if !matches!(n.kind, NodeKind::Person | NodeKind::Institution | NodeKind::Concept) {
            return true;
        }
        if let Some(known) = self.anchored.borrow().get(&n.id) {
            return *known;
        }
        let found = view.edges_of(&n.id).any(|e| !e.provenance.records.is_empty() && self.grounded(view, e));
        self.anchored.borrow_mut().insert(n.id.clone(), found);
        found
    }

    fn edge(&self, view: &View, e: &Edge) -> bool {
        self.grounded(view, e) && [&e.source, &e.target].iter().all(|id| view.node(id).is_some_and(|n| self.anchored(view, n)))
    }
}

fn restrictions_key(r: &Restrictions) -> String {
    let mut text: Vec<&str> = r.withdrawn.iter().map(String::as_str).collect();
    text.push("|");
    text.extend(r.disputed.keys().map(String::as_str));
    four_eve_core::digest::Sha256Digest::of_bytes(text.join("\n").as_bytes()).hex().to_owned()
}

fn view(state: &AppState, slug: &str, t: &Target, r: &Restrictions) -> four_eve_core::error::Result<Arc<View>> {
    let key = format!("{}|{}|{}", t.digest.hex(), restrictions_key(r), crate::graph_cmds::decisions_key(t)?);
    let current = || {
        let graphs = state.graphs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        graphs.get(slug).filter(|c| c.key == key && c.built.elapsed() < REBUILD_AFTER).map(|c| c.view.clone())
    };
    if let Some(view) = current() {
        return Ok(view);
    }
    // One build at a time: requests that waited here use the graph the build before them made.
    let _building = state.graph_build.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(view) = current() {
        return Ok(view);
    }
    let view = Arc::new(View::new(crate::graph_cmds::public_graph(t, state.purpose.as_deref(), state.territory.as_deref())?, &t.catalog));
    let cached = Cached { key, built: Instant::now(), view: view.clone() };
    state.graphs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(slug.to_owned(), cached);
    Ok(view)
}

/// A graph node identifier: a record identifier of a work or edition, or a derived one.
fn node_id(id: &str) -> bool {
    id.split_once('_').is_some_and(|(prefix, rest)| {
        matches!(prefix, "wrk" | "edn" | "per" | "ins" | "cpt" | "clm")
            && rest.len() == 26
            && rest.bytes().all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    })
}

fn header(g: &Graph) -> Value {
    json!({
        "collection_id": g.collection_id, "collection_title": g.collection_title, "release_sequence": g.release_sequence,
        "release_sha256": g.release_sha256, "audience": g.audience, "purpose": g.purpose, "methods": g.methods,
    })
}

/// Counts as built, and the most connected people, institutions and subjects to start from.
fn overview(view: &View, gate: &Gate<'_>, limit: usize) -> Value {
    let mut hubs: Vec<(&Node, usize)> = view
        .graph
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::Person | NodeKind::Institution | NodeKind::Concept))
        .map(|n| (n, view.adjacency.get(&n.id).map_or(0, Vec::len)))
        .collect();
    hubs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.label.cmp(&b.0.label)).then_with(|| a.0.id.cmp(&b.0.id)));
    let hubs: Vec<Value> = hubs
        .into_iter()
        .filter(|(n, _)| view.edges_of(&n.id).any(|e| gate.edge(view, e)))
        .take(limit)
        .map(|(n, edges)| json!({"node": n, "edges": edges}))
        .collect();
    let mut body = header(&view.graph);
    body["counts"] = json!(view.graph.counts);
    body["hubs"] = json!(hubs);
    body
}

/// One node with the edges that may be shown now: declared first, then quotations, then
/// inferences (confirmed before unreviewed, the more confident first).
fn neighborhood(view: &View, gate: &Gate<'_>, id: &str, limit: usize) -> Option<Value> {
    let focus = view.node(id).filter(|n| gate.node(n))?;
    let mut edges: Vec<&Edge> = view.edges_of(id).filter(|e| gate.edge(view, e)).collect();
    if edges.is_empty() && matches!(focus.kind, NodeKind::Person | NodeKind::Institution | NodeKind::Concept) {
        return None;
    }
    let basis = |e: &Edge| match e.basis {
        Basis::Declared => 0,
        Basis::Quoted => 1,
        Basis::Inferred if e.review.is_some() => 2,
        Basis::Inferred => 3,
    };
    edges.sort_by(|a, b| basis(a).cmp(&basis(b)).then(b.confidence_permille.cmp(&a.confidence_permille)).then_with(|| a.id.cmp(&b.id)));
    let omitted = edges.len().saturating_sub(limit);
    edges.truncate(limit);
    let mut seen = BTreeSet::new();
    let nodes: Vec<&Node> = edges
        .iter()
        .map(|e| if e.source == id { e.target.as_str() } else { e.source.as_str() })
        .filter(|other| seen.insert(*other))
        .filter_map(|other| view.node(other))
        .collect();
    let mut body = header(&view.graph);
    body["focus"] = json!(focus);
    body["nodes"] = json!(nodes);
    body["edges"] = json!(edges);
    body["omitted"] = json!(omitted);
    Some(body)
}

/// `GET /api/v1/catalogs/{catalog}/graph[?node=<id>][&limit=<n>]`.
pub fn respond(state: &AppState, slug: &str, params: &HashMap<String, String>) -> Response {
    let usage = |detail: &str| problem(StatusCode::BAD_REQUEST, "USAGE", detail);
    if let Some(unknown) = params.keys().find(|k| !matches!(k.as_str(), "node" | "limit")) {
        return usage(&format!("unknown parameter {unknown:.40}; use node and limit"));
    }
    let limit = match params.get("limit").map(|l| l.parse::<usize>()) {
        None => DEFAULT_LIMIT,
        Some(Ok(n)) if (1..=MAX_LIMIT).contains(&n) => n,
        Some(_) => return usage(&format!("limit is 1 to {MAX_LIMIT}")),
    };
    let node = params.get("node").map(String::as_str);
    if node.is_some_and(|n| !node_id(n)) {
        return usage("node is a graph node identifier (wrk_, edn_, per_, ins_, cpt_ or clm_ and 26 letters and digits)");
    }
    let l = match lib(state, slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let t = l.current();
    let (ctx, r) = match (context(state, &t), t.restrictions()) {
        (Ok(c), Ok(r)) => (c, r),
        (Err(e), _) | (_, Err(e)) => return from_error(&e),
    };
    let view = match view(state, slug, &t, &r) {
        Ok(v) => v,
        Err(e) => return from_error(&e),
    };
    let gate = Gate { t: &t, r: &r, ctx: &ctx, editions: &view.editions, works: RefCell::new(HashMap::new()), anchored: RefCell::new(HashMap::new()) };
    let body = match node {
        None => overview(&view, &gate, limit),
        Some(id) => match neighborhood(&view, &gate, id, limit) {
            Some(body) => body,
            None => return problem(StatusCode::NOT_FOUND, "NOT_FOUND", "no such node in this catalog's graph"),
        },
    };
    json_ok(body, "no-cache")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_identifiers_are_checked_before_any_lookup() {
        assert!(node_id("per_abcdefghijklmnopqrstuvwxyz"));
        assert!(node_id("edn_234567abcdefghijklmnopqrst"));
        for bad in [
            "per_abc",
            "xyz_abcdefghijklmnopqrstuvwxyz",
            "per_ABCDEFGHIJKLMNOPQRSTUVWXYZ",
            "per_abcdefghijklmnopqrstuvwxy1",
            "per-abcdefghijklmnopqrstuvwxyz",
            "",
        ] {
            assert!(!node_id(bad), "{bad}");
        }
    }
}
