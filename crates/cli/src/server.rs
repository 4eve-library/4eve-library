//! The local node: a versioned HTTP API and the static web interface.
//!
//! Policy is enforced here for every response, including raw objects and byte
//! ranges. Search queries and reading activity are never logged.

use crate::ServeArgs;
use crate::bundle_cmds::{build_catalog, open_index};
use crate::common::{Out, Restrictions, Target, root_or_cwd};
use axum::Router;
use axum::body::Body;
use axum::extract::{Path as AxPath, Query, RawQuery, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use four_eve_catalog::cite::{CitationFormat, CitationInput, render};
use four_eve_catalog::search::{SearchRequest, SortOrder};
use four_eve_core::digest::{FileCheck, Sha256Digest, check_file};
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_core::model::{ArtifactRecord, EditionRecord, Record, ReleaseDoc, WorkRecord, action};
use four_eve_policy::{Context, Decision, Restriction, evaluate, evaluate_restricted, records_for_artifact, records_for_edition};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

pub struct Library {
    pub bundle: PathBuf,
    /// The authenticated release being served. Requests take a snapshot and release the lock at
    /// once, so a slow request (a question to the assistant, a large file) never holds up others;
    /// a newly published or followed release replaces it.
    pub target: Mutex<Arc<Target>>,
    /// What search may list, computed once per release (see [`Listing`]).
    pub listing: Mutex<Option<Listing>>,
}

impl Library {
    pub fn new(target: Target) -> Self {
        Self { bundle: target.bundle.clone(), target: Mutex::new(Arc::new(target)), listing: Mutex::new(None) }
    }

    /// The release served now.
    pub fn current(&self) -> Arc<Target> {
        self.target.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

/// Display decisions that cannot change while the node runs with its context, computed once per
/// release: an edition whose governing grants carry no dates is listed or not for as long as the
/// release is served. Dated grants and restrictions recorded since the release (withdrawals,
/// disputes) are evaluated again on every request. Evaluating every edition on each search cost
/// about 190 ms per request at 100,000 records.
pub struct Listing {
    release: String,
    hidden: BTreeSet<String>,
    dated: Vec<String>,
    editions_of_work: HashMap<String, Vec<String>>,
}

impl Listing {
    fn new(target: &Target, ctx: &Context) -> Self {
        let (mut hidden, mut dated, mut editions_of_work) = (BTreeSet::new(), Vec::new(), HashMap::<String, Vec<String>>::new());
        for e in target.catalog.editions.values() {
            editions_of_work.entry(e.work_id.clone()).or_default().push(e.id.clone());
            let records = records_for_edition(&target.catalog, e);
            if records.iter().any(|r| r.grants.iter().any(|g| g.valid_from.is_some() || g.valid_until.is_some())) {
                dated.push(e.id.clone());
            } else if !evaluate(action::DISPLAY_METADATA, &records, ctx, false).allowed {
                hidden.insert(e.id.clone());
            }
        }
        Self { release: target.digest.hex().to_owned(), hidden, dated, editions_of_work }
    }

    /// Editions search must not list now.
    fn excluded(&self, target: &Target, r: &Restrictions, ctx: &Context) -> BTreeSet<String> {
        let mut out = self.hidden.clone();
        for id in &self.dated {
            if let Some(e) = target.catalog.editions.get(id) {
                if !evaluate(action::DISPLAY_METADATA, &records_for_edition(&target.catalog, e), ctx, false).allowed {
                    out.insert(id.clone());
                }
            }
        }
        for id in r.withdrawn.iter().chain(r.disputed.keys()) {
            if target.catalog.editions.contains_key(id) {
                out.insert(id.clone());
            }
            out.extend(self.editions_of_work.get(id).into_iter().flatten().cloned());
        }
        out
    }
}

pub struct AppState {
    pub libraries: RwLock<BTreeMap<String, Arc<Library>>>,
    pub web: Option<PathBuf>,
    pub purpose: Option<String>,
    pub territory: Option<String>,
    pub allowed_hosts: Vec<String>,
    pub csp_cache: Mutex<HashMap<PathBuf, String>>,
    pub verified: Mutex<HashMap<(PathBuf, u64), Sha256Digest>>,
    /// Reachable beyond loopback (--allow-remote): operator-only metrics are withheld.
    pub remote: bool,
    /// How the node was started, to serve a collection's new release after a publication
    /// through the curator workspace.
    pub root: PathBuf,
    pub trust: Option<PathBuf>,
    pub only: Option<String>,
    /// The curator workspace (`--admin`), when enabled.
    pub admin: Option<crate::admin_api::AdminState>,
    /// The read-only bundle view for other nodes (`--share`).
    pub share: bool,
    /// Placement and sync aggregates for health, recomputed at most once a minute.
    pub aggregates: Mutex<Option<(std::time::Instant, Value)>>,
    /// One reload at a time: a publication through the curator workspace and the release watcher
    /// may both reload a collection, and two index builds for one bundle must not overlap.
    pub reloading: Mutex<()>,
    /// The research assistant is offered (`--assistant`).
    pub assistant: bool,
    /// Passage indexes by catalog, replaced when a catalog serves another release.
    #[cfg(feature = "intelligence")]
    pub passages: Mutex<HashMap<String, Arc<four_eve_intelligence::semantic::SemanticIndex>>>,
    /// The knowledge graph is offered (`--graph`).
    pub graph: bool,
    /// Graphs by catalog, rebuilt when the release, restrictions or review decisions change.
    #[cfg(feature = "intelligence")]
    pub graphs: Mutex<HashMap<String, crate::graph_api::Cached>>,
    /// One graph build at a time; requests arriving meanwhile use its result.
    #[cfg(feature = "intelligence")]
    pub graph_build: Mutex<()>,
}

pub type Shared = Arc<AppState>;

/// RFC 9457 problem details with a stable code and a correlation id.
pub fn problem(status: StatusCode, code: &str, detail: &str) -> Response {
    let id = four_eve_core::ids::random_id("req").unwrap_or_else(|_| "req_unavailable".into());
    let body = json!({"type": format!("urn:4eve:problem:{code}"), "title": status.canonical_reason().unwrap_or("Error"), "status": status.as_u16(), "code": code, "detail": detail, "correlation_id": id});
    (status, [(header::CONTENT_TYPE, "application/problem+json"), (header::CACHE_CONTROL, "no-store")], body.to_string()).into_response()
}

pub fn from_error(e: &Error) -> Response {
    let status = match e.code.exit_code() {
        exit::NOT_FOUND => StatusCode::NOT_FOUND,
        exit::DENIED => StatusCode::FORBIDDEN,
        exit::USAGE | exit::INVALID_INPUT => StatusCode::BAD_REQUEST,
        exit::CONFLICT => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    problem(status, e.code.as_str(), &e.message)
}

pub fn json_ok(value: Value, cache: &str) -> Response {
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, cache)], value.to_string()).into_response()
}

pub(crate) fn lib(state: &AppState, slug: &str) -> std::result::Result<Arc<Library>, Response> {
    state
        .libraries
        .read()
        .expect("lock")
        .get(slug)
        .cloned()
        .ok_or_else(|| problem(StatusCode::NOT_FOUND, "COLLECTION_NOT_FOUND", "no such catalog on this node"))
}

pub(crate) fn context(state: &AppState, target: &Target) -> Result<Context> {
    target.context("public", state.purpose.as_deref(), state.territory.as_deref())
}

/// Records are returned in their interchange form (with `type`), exactly as in NDJSON segments.
fn edition_record(e: &EditionRecord) -> Value {
    Record::Edition(e.clone()).to_value().unwrap_or(Value::Null)
}

fn work_record(w: &WorkRecord) -> Value {
    Record::Work(w.clone()).to_value().unwrap_or(Value::Null)
}

fn decision_json(d: &Decision) -> Value {
    json!({"allowed": d.allowed, "reason_code": d.reason_code, "explanation": d.explanation, "conditions": d.conditions, "attribution": d.attribution})
}

pub(crate) fn visible(target: &Target, r: &Restrictions, ctx: &Context, e: &EditionRecord) -> bool {
    r.of(&[&e.id, &e.work_id]).is_none() && evaluate(action::DISPLAY_METADATA, &records_for_edition(&target.catalog, e), ctx, false).allowed
}

pub(crate) fn artifact_decision(target: &Target, r: &Restrictions, ctx: &Context, a: &ArtifactRecord, act: &str) -> Decision {
    let work = target.catalog.editions.get(&a.edition_id).map(|e| e.work_id.as_str()).unwrap_or_default();
    let mut d = evaluate_restricted(act, &records_for_artifact(&target.catalog, a), ctx, r.of(&[&a.id, &a.edition_id, work]));
    if d.allowed && target.object_path(&a.sha256, a.included).is_none() {
        d.allowed = false;
        d.reason_code = "CONTENT_NOT_HELD".into();
        d.explanation = "The bytes are not held on this node (metadata-only listing).".into();
    }
    d
}

fn catalog_info(slug: &str, t: &Target) -> Value {
    json!({
        "slug": slug,
        "id": t.release.collection.id,
        "title": t.release.collection.title,
        "description": t.release.collection.description,
        "languages": t.release.collection.languages,
        "demo": t.release.collection.extensions.get("x-4eve-demo").and_then(Value::as_bool).unwrap_or(false),
        "release": {"sequence": t.release.sequence, "sha256": t.digest.hex(), "created": t.release.created.format()},
        "verification": {"outcome": t.report.outcome, "method": "manifest authenticated and objects checked by size at startup; SHA-256 checked before every read", "checked_at": t.report.verified_at.map(|x| x.format())},
    })
}

/// The collection policy published by the active release, read from its authenticated copy.
fn release_policy(t: &Target) -> Option<Value> {
    let entry = t.release.files.iter().find(|f| f.path == four_eve_storage::policy::PATH)?;
    let path = t.bundle.join(ReleaseDoc::file_copy_path(t.release.sequence, &entry.path));
    if four_eve_core::digest::check_file(&path, &entry.sha256, entry.bytes) != four_eve_core::digest::FileCheck::Valid {
        return None;
    }
    serde_json::from_slice(&std::fs::read(&path).ok()?).ok()
}

/// What a reader needs to judge a catalog: the trusted reference the node verifies it with,
/// how its release authenticated, its succession link and its published policy. Public data
/// only (keys and names are in the signed release and the reference anyway).
async fn catalog_trust(State(state): State<Shared>, AxPath(slug): AxPath<String>) -> Response {
    let l = match lib(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let t = l.current();
    let (s, name) = (state.clone(), slug.clone());
    let follow = tokio::task::spawn_blocking(move || follow_state(&s, &name)).await.ok().flatten();
    let anchor = t.trust.anchors.iter().find(|a| a.collection_id == t.release.collection.id).map(|a| {
        json!({
            "threshold": a.threshold,
            "pinned_release": a.pinned_release,
            "min_sequence": a.min_sequence,
            "keys": a.keys.iter().map(|k| json!({"name": k.name, "key_id": k.key_id, "roles": k.roles, "valid_from": k.valid_from.map(|x| x.format()),
                "valid_until": k.valid_until.map(|x| x.format()), "revoked_at": k.revoked_at.map(|x| x.format())})).collect::<Vec<_>>(),
        })
    });
    let authentication = t.report.authentication.as_ref().map(|a| {
        json!({"method": a.method, "valid_signers": a.valid_signers, "threshold": a.threshold,
            "delegate": a.delegation.as_ref().and_then(|d| d.delegate.clone()), "delegate_key_id": a.delegation.as_ref().and_then(|d| d.delegate_key_id.clone())})
    });
    let mut body = json!({
        "slug": slug,
        "collection_id": t.release.collection.id,
        "title": t.release.collection.title,
        "source": t.trust_source,
        "fingerprint": t.trust_fingerprint,
        "label": t.trust.label,
        "anchor": anchor,
        "authentication": authentication,
        "curators": t.release.collection.curators.iter().map(|c| json!({"name": c.name, "key_id": c.key_id})).collect::<Vec<_>>(),
        "succession": t.release.collection.succession,
        "successor_of": t.release.successor_of,
        "policy": release_policy(&t),
    });
    if let Some(follow) = follow {
        body["follow"] = follow;
    }
    json_ok(body, "no-store")
}

/// Whether a followed catalog can still take newer releases, for its readers: its state and the
/// releases involved, never its sources.
fn follow_state(state: &AppState, slug: &str) -> Option<Value> {
    if !four_eve_storage::Workspace::is_workspace(&state.root) {
        return None;
    }
    let ws = crate::common::open_workspace(Some(&state.root)).ok()?;
    let feed = four_eve_storage::feeds::list(&ws).ok()?.into_iter().find(|f| f.name == slug)?;
    Some(json!({"state": feed.state, "since": feed.state_since, "active": feed.active.map(|r| r.sequence), "newest": feed.newest.map(|r| r.sequence),
        "last_success": feed.last_success}))
}

async fn health(State(state): State<Shared>) -> Response {
    let (ready, custody, available, catalogs) = health_now(&state);
    let mut body = json!({"status": "ok", "ready": ready, "version": four_eve_core::generator(), "catalogs": catalogs, "network": "local only", "storage": {"available_bytes": available}});
    let s = state.clone();
    if let Ok(Some(aggregates)) = tokio::task::spawn_blocking(move || aggregates(&s)).await {
        body["placement"] = aggregates["placement"].clone();
        if !aggregates["sync"].is_null() {
            body["sync"] = aggregates["sync"].clone();
        }
    }
    if !custody.is_null() {
        body["custody"] = custody;
    }
    json_ok(body, "no-store")
}

fn health_now(state: &AppState) -> (bool, Value, Option<u64>, Vec<Value>) {
    let mut ready = true;
    let mut custody = Value::Null;
    let mut available = None;
    let libraries = state.libraries.read().expect("lock");
    let catalogs: Vec<Value> = libraries
        .iter()
        .map(|(slug, l)| {
            let t = l.current();
            ready &= t.report.outcome == four_eve_core::verify::Outcome::Valid;
            if let Some(ws) = custody.is_null().then(|| t.ws()).flatten() {
                // Aggregates only: no paths, identities or infrastructure details.
                if let Ok(s) = four_eve_storage::policy::verification_window(&ws).and_then(|days| four_eve_storage::custody::custody_status(&ws, days)) {
                    custody = json!({
                        "objects": s.objects, "bytes": s.bytes, "never_verified": s.never_verified, "due": s.due, "damaged": s.damaged,
                        "max_age_days": s.max_age_days, "oldest_verified": s.oldest_verified, "newest_verified": s.newest_verified,
                        "quarantined": s.quarantined, "last_scrub": s.last_scrub, "last_repair": s.last_repair,
                    });
                    if let Ok(media) = four_eve_storage::media::summary(&ws) {
                        custody["offline"] = serde_json::to_value(media).unwrap_or_default();
                    }
                }
            }
            if available.is_none() && !state.remote {
                available = four_eve_core::fsutil::SpaceProbe::available(&four_eve_core::fsutil::FsSpaceProbe, &l.bundle).ok();
            }
            json!({"slug": slug, "release": t.release.sequence, "outcome": t.report.outcome})
        })
        .collect();
    (ready, custody, available, catalogs)
}

/// Counts only: collections per placement status and followed collections per state, never peer
/// addresses, node ids or locations.
fn aggregates(state: &AppState) -> Option<Value> {
    if !four_eve_storage::Workspace::is_workspace(&state.root) {
        return None;
    }
    let mut cache = state.aggregates.lock().expect("lock");
    if let Some((at, value)) = cache.as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(60) {
            return Some(value.clone());
        }
    }
    let ws = crate::common::open_workspace(Some(&state.root)).ok()?;
    let placement = four_eve_storage::placement::summary(&ws).ok()?;
    let feeds = four_eve_storage::feeds::list(&ws).ok()?;
    let count = |s: &str| feeds.iter().filter(|f| f.state == s).count();
    let sync = (!feeds.is_empty()).then(|| {
        json!({"followed": feeds.len(), "following": count("following"), "frozen": count("frozen"), "needs_trust": count("needs_trust"),
            "max_lag": feeds.iter().map(|f| f.lag).max().unwrap_or(0), "oldest_success": feeds.iter().map(|f| f.last_success.clone()).min().flatten()})
    });
    let value = json!({"placement": placement, "sync": sync});
    *cache = Some((std::time::Instant::now(), value.clone()));
    Some(value)
}

/// Public status of a reader's case, found by the tracking token from their report. The token
/// travels in the body, never in a URL; the answer holds no private case data.
async fn case_status(State(state): State<Shared>, body: axum::body::Bytes) -> Response {
    #[derive(serde::Deserialize)]
    struct StatusRequest {
        token: String,
    }
    let Ok(request) = serde_json::from_slice::<StatusRequest>(&body) else {
        return problem(StatusCode::BAD_REQUEST, "CASE_REPORT_INVALID", "expected a JSON body with the report's tracking token");
    };
    for l in state.libraries.read().expect("lock").values() {
        let t = l.current();
        if let Some(ws) = t.ws() {
            return match four_eve_storage::cases::public_status(&ws, &request.token) {
                Ok(status) => json_ok(serde_json::to_value(&status).unwrap_or_default(), "no-store"),
                Err(e) => from_error(&e),
            };
        }
    }
    problem(StatusCode::NOT_FOUND, "NOT_FOUND", "this node keeps no case records")
}
/// Readiness probe: every served catalog authenticated at startup.
async fn ready(State(state): State<Shared>) -> Response {
    let not_ready: Vec<String> = state
        .libraries
        .read()
        .expect("lock")
        .iter()
        .filter(|(_, l)| l.current().report.outcome != four_eve_core::verify::Outcome::Valid)
        .map(|(slug, _)| slug.clone())
        .collect();
    if not_ready.is_empty() {
        json_ok(json!({"ready": true}), "no-store")
    } else {
        problem(StatusCode::SERVICE_UNAVAILABLE, "NOT_READY", &format!("catalogs not verified as valid: {}", not_ready.join(", ")))
    }
}

async fn catalogs(State(state): State<Shared>) -> Response {
    let list: Vec<Value> = state
        .libraries
        .read()
        .expect("lock")
        .iter()
        .map(|(slug, l)| {
            let mut info = catalog_info(slug, &l.current());
            info["assistant"] = json!(assistant_offered(&state));
            info["graph"] = json!(graph_offered(&state));
            info
        })
        .collect();
    json_ok(json!({"catalogs": list}), "no-cache")
}

fn assistant_offered(state: &AppState) -> bool {
    cfg!(feature = "intelligence") && state.assistant
}

fn graph_offered(state: &AppState) -> bool {
    cfg!(feature = "intelligence") && state.graph
}

/// The knowledge graph (optional): an overview of a catalog's public graph, or one node's
/// neighborhood. Built off the request threads; never logged.
async fn graph_route(State(state): State<Shared>, AxPath(slug): AxPath<String>, RawQuery(query): RawQuery) -> Response {
    let mut params = HashMap::new();
    for (key, value) in url::form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        if params.insert(key.into_owned(), value.into_owned()).is_some() {
            return problem(StatusCode::BAD_REQUEST, "USAGE", "each parameter may be given once");
        }
    }
    #[cfg(feature = "intelligence")]
    if state.graph {
        return tokio::task::spawn_blocking(move || crate::graph_api::respond(&state, &slug, &params))
            .await
            .unwrap_or_else(|_| problem(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", "the graph could not be built"));
    }
    let _ = (&state, &slug, &params);
    problem(StatusCode::NOT_IMPLEMENTED, "FEATURE_UNAVAILABLE", "This node does not offer the knowledge graph.")
}

/// The research assistant's question.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(not(feature = "intelligence"), allow(dead_code))]
struct AskRequest {
    question: String,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default)]
    k: Option<usize>,
    #[serde(default)]
    max_quotes: Option<usize>,
}

#[cfg(feature = "intelligence")]
const MAX_QUESTION_CHARS: usize = 500;

/// Questions are never logged or recorded, and answers are not cached.
async fn ask(State(state): State<Shared>, AxPath(slug): AxPath<String>, body: axum::body::Bytes) -> Response {
    #[cfg(feature = "intelligence")]
    if state.assistant {
        return answer(&state, &slug, &body);
    }
    let _ = (&state, &slug, &body);
    problem(StatusCode::NOT_IMPLEMENTED, "FEATURE_UNAVAILABLE", "This node does not offer the research assistant.")
}

#[cfg(feature = "intelligence")]
fn answer(state: &AppState, slug: &str, body: &[u8]) -> Response {
    let invalid = |detail: &str| problem(StatusCode::BAD_REQUEST, "QUESTION_INVALID", detail);
    let request: AskRequest = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(e) => return invalid(&e.to_string()),
    };
    let question = request.question.trim();
    if question.is_empty() || question.chars().count() > MAX_QUESTION_CHARS {
        return invalid(&format!("ask a question of 1 to {MAX_QUESTION_CHARS} characters"));
    }
    let (k, max_quotes) = (request.k.unwrap_or(8), request.max_quotes.unwrap_or(3));
    if !(1..=20).contains(&k) || !(1..=5).contains(&max_quotes) || request.sources.len() > 20 {
        return invalid("k is 1 to 20, max_quotes 1 to 5, and at most 20 sources");
    }
    let l = match lib(state, slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let t = l.current();
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("FOUR_EVE_TEST_ASK_DELAY_MS").ok().and_then(|v| v.parse().ok()) {
        // Test hook (debug builds only): a slow question, which must hold up no other request.
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    let index = {
        let mut cache = state.passages.lock().expect("lock");
        match cache.get(slug).filter(|i| i.manifest.release_sha256 == t.digest.hex()) {
            Some(index) => index.clone(),
            None => match crate::intel_cmds::open_semantic(&t, "public") {
                Ok(index) => {
                    let index = Arc::new(index);
                    cache.insert(slug.to_owned(), index.clone());
                    index
                }
                Err(e) => return from_error(&e),
            },
        }
    };
    let scope = crate::AssistScope {
        collection: None,
        trust: None,
        audience: "public".to_owned(),
        purpose: state.purpose.clone(),
        territory: state.territory.clone(),
        k,
        max_quotes,
    };
    match crate::intel_cmds::answer_question(&t, &index, question, &request.sources, &scope) {
        Ok((answer, _)) => json_ok(serde_json::to_value(&answer).unwrap_or(Value::Null), "no-store"),
        Err(e) => from_error(&e),
    }
}

fn edition_summary(t: &Target, r: &Restrictions, ctx: &Context, e: &EditionRecord) -> Value {
    let arts: Vec<&ArtifactRecord> = t.catalog.artifacts_of(&e.id);
    let readable = arts.iter().any(|a| artifact_decision(t, r, ctx, a, action::READ).allowed);
    json!({"id": e.id, "work_id": e.work_id, "title": e.title, "language": e.language, "date": e.date, "edition_statement": e.edition_statement, "publisher": e.publisher,
        "contributors": e.contributors, "formats": arts.iter().map(|a| a.media_type.split(';').next().unwrap_or("").to_owned()).collect::<BTreeSet<_>>(), "readable": readable,
        "first_release": e.extensions.get("x-4eve-first-release")})
}

async fn catalog(State(state): State<Shared>, AxPath(slug): AxPath<String>) -> Response {
    let l = match lib(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let t = l.current();
    let ctx = match context(&state, &t) {
        Ok(c) => c,
        Err(e) => return from_error(&e),
    };
    let r = match t.restrictions() {
        Ok(r) => r,
        Err(e) => return from_error(&e),
    };
    let mut info = catalog_info(&slug, &t);
    info["assistant"] = json!(assistant_offered(&state));
    info["graph"] = json!(graph_offered(&state));
    let shown: Vec<&EditionRecord> = t.catalog.editions.values().filter(|e| visible(&t, &r, &ctx, e)).collect();
    let mut recent: Vec<Value> = shown.iter().map(|e| edition_summary(&t, &r, &ctx, e)).collect();
    recent.sort_by(|a, b| {
        b["first_release"].as_u64().unwrap_or(0).cmp(&a["first_release"].as_u64().unwrap_or(0)).then(a["title"].as_str().cmp(&b["title"].as_str()))
    });
    recent.truncate(6);
    let featured: Vec<Value> = t
        .release
        .collection
        .extensions
        .get("x-4eve-featured")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .filter_map(|id| t.catalog.editions.get(id))
                .filter(|e| visible(&t, &r, &ctx, e))
                .map(|e| edition_summary(&t, &r, &ctx, e))
                .collect()
        })
        .unwrap_or_default();
    info["counts"] = json!({"editions": shown.len(), "works": shown.iter().map(|e| &e.work_id).collect::<BTreeSet<_>>().len()});
    info["recent"] = json!(recent);
    info["featured"] = json!(featured);
    let shown_ids: BTreeSet<&str> = shown.iter().map(|e| e.id.as_str()).collect();
    let hidden: BTreeSet<String> = t.catalog.editions.keys().filter(|id| !shown_ids.contains(id.as_str())).cloned().collect();
    let bundle = l.bundle.clone();
    drop(t);
    if let Ok(index) = open_index(&bundle, "public") {
        if let Ok(r) = index.search(&SearchRequest { page_size: Some(1), exclude: hidden, ..Default::default() }) {
            info["facets"] = serde_json::to_value(&r.facets).unwrap_or_default();
        }
    }
    json_ok(info, "no-cache")
}

#[derive(serde::Deserialize, Default)]
struct SearchQuery {
    q: Option<String>,
    lang: Option<String>,
    format: Option<String>,
    subject: Option<String>,
    year_from: Option<i32>,
    year_to: Option<i32>,
    readable: Option<bool>,
    sort: Option<String>,
    page_size: Option<usize>,
    cursor: Option<String>,
}

fn run_search(state: &AppState, slug: &str, req: &SearchRequest) -> Response {
    let l = match lib(state, slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    // The index reflects the release; hide what is restricted now (withdrawals and disputes
    // recorded since, or display permissions that ended) so search never leaks it.
    let mut req = req.clone();
    {
        let t = l.current();
        let ctx = match context(state, &t) {
            Ok(c) => c,
            Err(e) => return from_error(&e),
        };
        let r = match t.restrictions() {
            Ok(r) => r,
            Err(e) => return from_error(&e),
        };
        let mut listing = l.listing.lock().expect("lock");
        if listing.as_ref().is_none_or(|c| c.release != t.digest.hex()) {
            *listing = Some(Listing::new(&t, &ctx));
        }
        req.exclude = listing.as_ref().map(|c| c.excluded(&t, &r, &ctx)).unwrap_or_default();
    }
    match open_index(&l.bundle, "public").and_then(|i| i.search(&req)) {
        Ok(r) => {
            (StatusCode::OK, [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], serde_json::to_string(&r).unwrap_or_default())
                .into_response()
        }
        Err(e) => from_error(&e),
    }
}

async fn search_get(State(state): State<Shared>, AxPath(slug): AxPath<String>, Query(q): Query<SearchQuery>) -> Response {
    let split = |s: &Option<String>| s.as_deref().map(|v| v.split(',').filter(|x| !x.is_empty()).map(str::to_owned).collect()).unwrap_or_default();
    let sort = match q.sort.as_deref() {
        Some("title") => SortOrder::Title,
        Some("year_asc") => SortOrder::YearAsc,
        Some("year_desc") => SortOrder::YearDesc,
        _ => SortOrder::Relevance,
    };
    let req = SearchRequest {
        query: q.q.clone().unwrap_or_default(),
        languages: split(&q.lang),
        formats: split(&q.format),
        subjects: split(&q.subject),
        year_from: q.year_from,
        year_to: q.year_to,
        readable_only: q.readable.unwrap_or(false),
        sort,
        page_size: q.page_size,
        cursor: q.cursor.clone(),
        exclude: Default::default(),
    };
    run_search(&state, &slug, &req)
}

async fn search_post(State(state): State<Shared>, AxPath(slug): AxPath<String>, body: axum::body::Bytes) -> Response {
    match serde_json::from_slice::<SearchRequest>(&body) {
        Ok(req) => run_search(&state, &slug, &req),
        Err(e) => problem(StatusCode::BAD_REQUEST, "SEARCH_QUERY_INVALID", &e.to_string()),
    }
}

async fn edition(State(state): State<Shared>, AxPath((slug, id)): AxPath<(String, String)>) -> Response {
    let l = match lib(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let t = l.current();
    let ctx = match context(&state, &t) {
        Ok(c) => c,
        Err(e) => return from_error(&e),
    };
    let r = match t.restrictions() {
        Ok(r) => r,
        Err(e) => return from_error(&e),
    };
    let Some(e) = t.catalog.editions.get(&id).filter(|e| visible(&t, &r, &ctx, e)) else {
        // Withdrawn identifiers are public (signed releases list them), so saying so lets
        // readers' devices clear their saved copies; disputes are announced the same way.
        let work = t.catalog.editions.get(&id).map(|e| e.work_id.as_str()).unwrap_or_default();
        return match r.of(&[&id, work]) {
            Some(Restriction::Withdrawn) => problem(StatusCode::GONE, "WITHDRAWN", "This edition has been withdrawn by the library."),
            Some(Restriction::Disputed) => {
                problem(StatusCode::FORBIDDEN, "RIGHTS_DISPUTED", "This edition is unavailable while the library reviews a concern about it.")
            }
            None => problem(StatusCode::NOT_FOUND, "NOT_FOUND", "no such edition for this audience"),
        };
    };
    let mut artifacts = Vec::new();
    for a in t.catalog.artifacts_of(&e.id) {
        artifacts.push(json!({
            "id": a.id, "label": a.label, "media_type": a.media_type, "role": a.role, "bytes": a.bytes, "sha256": a.sha256, "pages": a.pages, "text_access": a.text_access,
            "format_version": a.format_version, "derived_from": a.derived_from, "quality": a.quality, "transformation": a.transformation, "included": a.included,
            "actions": {
                "read": decision_json(&artifact_decision(&t, &r, &ctx, a, action::READ)),
                "download": decision_json(&artifact_decision(&t, &r, &ctx, a, action::DOWNLOAD)),
                "save_offline": decision_json(&artifact_decision(&t, &r, &ctx, a, action::OFFLINE_EXPORT)),
            },
        }));
    }
    let others: Vec<Value> = t
        .catalog
        .editions
        .values()
        .filter(|o| o.work_id == e.work_id && o.id != e.id && visible(&t, &r, &ctx, o))
        .map(|o| edition_summary(&t, &r, &ctx, o))
        .collect();
    let relations: Vec<Value> = e
        .relations
        .iter()
        .filter_map(|rel| {
            t.catalog
                .editions
                .get(&rel.target)
                .filter(|o| visible(&t, &r, &ctx, o))
                .map(|o| json!({"kind": rel.kind, "target": rel.target, "title": o.title, "language": o.language}))
        })
        .collect();
    let rights: Vec<Value> = records_for_edition(&t.catalog, e)
        .iter()
        .map(|r| json!({"basis": r.basis, "statement": r.statement, "license": r.license, "attribution": r.attribution, "review": r.review.status, "decided": r.review.decided.map(|d| d.format())}))
        .collect();
    // Prefer original files over derivatives (OCR, transcriptions) when choosing the default file.
    let mut ordered: Vec<&Value> = artifacts.iter().collect();
    ordered.sort_by_key(|a| !a["derived_from"].is_null());
    let pick = |act: &str| {
        ordered.iter().find(|a| a["actions"][act]["allowed"] == true).map(|a| json!({"allowed": true, "artifact": a["id"]})).unwrap_or_else(|| {
            ordered
                .first()
                .map(|a| a["actions"][act].clone())
                .unwrap_or_else(|| json!({"allowed": false, "reason_code": "NO_FILES", "explanation": "This is a metadata-only listing; no file is held."}))
        })
    };
    let actions = json!({"read": pick("read"), "download": pick("download"), "save_offline": pick("save_offline"), "cite": {"allowed": true}});
    let body = json!({"collection": catalog_info(&slug, &t), "edition": edition_record(e), "work": t.catalog.works.get(&e.work_id).map(work_record), "artifacts": artifacts, "other_editions": others,
        "relations": relations, "rights": rights, "actions": actions, "context": {"purpose": ctx.purpose, "territory": ctx.territory, "clock": ctx.clock}});
    json_ok(body, "no-cache")
}

async fn work(State(state): State<Shared>, AxPath((slug, id)): AxPath<(String, String)>) -> Response {
    let l = match lib(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let t = l.current();
    let ctx = match context(&state, &t) {
        Ok(c) => c,
        Err(e) => return from_error(&e),
    };
    let r = match t.restrictions() {
        Ok(r) => r,
        Err(e) => return from_error(&e),
    };
    let editions: Vec<Value> =
        t.catalog.editions.values().filter(|e| e.work_id == id && visible(&t, &r, &ctx, e)).map(|e| edition_summary(&t, &r, &ctx, e)).collect();
    match t.catalog.works.get(&id) {
        Some(w) if !editions.is_empty() => json_ok(json!({"work": work_record(w), "editions": editions, "collection": catalog_info(&slug, &t)}), "no-cache"),
        _ => problem(StatusCode::NOT_FOUND, "NOT_FOUND", "no such work for this audience"),
    }
}

#[derive(serde::Deserialize)]
struct CiteQuery {
    format: Option<String>,
    locator: Option<String>,
}

async fn citation(State(state): State<Shared>, AxPath((slug, id)): AxPath<(String, String)>, Query(q): Query<CiteQuery>) -> Response {
    let l = match lib(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let t = l.current();
    let ctx = match context(&state, &t) {
        Ok(c) => c,
        Err(e) => return from_error(&e),
    };
    let r = match t.restrictions() {
        Ok(r) => r,
        Err(e) => return from_error(&e),
    };
    let Some(e) = t.catalog.editions.get(&id).filter(|e| visible(&t, &r, &ctx, e)) else {
        return problem(StatusCode::NOT_FOUND, "NOT_FOUND", "no such edition");
    };
    let Some(format) = CitationFormat::parse(q.format.as_deref().unwrap_or("text")) else {
        return problem(StatusCode::BAD_REQUEST, "USAGE", "format: text, bibtex, ris, csl-json");
    };
    let text = render(
        format,
        &CitationInput {
            edition: e,
            work: t.catalog.works.get(&e.work_id),
            release: &t.release,
            release_sha256: t.digest.hex(),
            locator: q.locator.as_deref(),
        },
    );
    (StatusCode::OK, [(header::CONTENT_TYPE, format.media_type()), (header::CACHE_CONTROL, "no-cache")], text).into_response()
}

#[derive(serde::Deserialize)]
struct ContentQuery {
    disposition: Option<String>,
    artifact: Option<String>,
}

pub fn parse_range(value: &str, len: u64) -> Option<(u64, u64)> {
    let spec = value.strip_prefix("bytes=")?;
    if spec.contains(',') || len == 0 {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let last = len - 1;
    let (start, end) = match (a.trim(), b.trim()) {
        ("", suffix) => {
            let n: u64 = suffix.parse().ok()?;
            if n == 0 {
                return None;
            }
            (len.saturating_sub(n), last)
        }
        (s, "") => (s.parse().ok()?, last),
        (s, e) => (s.parse().ok()?, e.parse::<u64>().ok()?.min(last)),
    };
    (start <= end).then_some((start, end))
}

fn safe_filename(label: Option<&str>, id: &str, media: &str) -> String {
    let ext = match media.split(';').next().unwrap_or("") {
        "application/pdf" => "pdf",
        "application/epub+zip" => "epub",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "text/plain" => "txt",
        _ => "bin",
    };
    let base = label.unwrap_or(id);
    let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
    let ascii: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let ascii = ascii.trim_matches('-');
    format!("{}.{ext}", if ascii.is_empty() { id } else { ascii })
}

fn serve_bytes(state: &AppState, path: &Path, a: &ArtifactRecord, headers: &HeaderMap, attachment: bool) -> Response {
    let etag = format!("\"{}\"", a.sha256);
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str()) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    let size = a.bytes;
    let key = (path.to_path_buf(), size);
    let known = state.verified.lock().expect("lock").get(&key) == Some(&a.sha256);
    if !known {
        match check_file(path, &a.sha256, size) {
            FileCheck::Valid => {
                state.verified.lock().expect("lock").insert(key, a.sha256.clone());
            }
            FileCheck::Missing => {
                return problem(StatusCode::SERVICE_UNAVAILABLE, "OBJECT_MISSING", "the bytes are missing on this node; an audit and repair is needed");
            }
            _ => return problem(StatusCode::SERVICE_UNAVAILABLE, "OBJECT_DIGEST_MISMATCH", "the bytes on this node failed fixity and will not be served"),
        }
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return problem(StatusCode::SERVICE_UNAVAILABLE, "IO_ERROR", "cannot open object");
    };
    let disposition = format!("{}; filename=\"{}\"", if attachment { "attachment" } else { "inline" }, safe_filename(a.label.as_deref(), &a.id, &a.media_type));
    let builder = Response::builder()
        .header(header::CONTENT_TYPE, a.media_type.clone())
        .header(header::ETAG, etag)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_DISPOSITION, disposition)
        .header(header::CACHE_CONTROL, "private, no-store")
        .header("x-4eve-sha256", a.sha256.hex());
    match headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        Some(r) => match parse_range(r, size) {
            Some((start, end)) => {
                let mut buf = vec![0u8; (end - start + 1) as usize];
                if file.seek(SeekFrom::Start(start)).and_then(|_| file.read_exact(&mut buf)).is_err() {
                    return problem(StatusCode::SERVICE_UNAVAILABLE, "IO_ERROR", "read failed");
                }
                builder
                    .status(StatusCode::PARTIAL_CONTENT)
                    .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"))
                    .body(Body::from(buf))
                    .unwrap_or_else(|_| problem(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", "response"))
            }
            None => (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{size}"))], "").into_response(),
        },
        None => {
            let mut buf = Vec::with_capacity(size as usize);
            if file.read_to_end(&mut buf).is_err() {
                return problem(StatusCode::SERVICE_UNAVAILABLE, "IO_ERROR", "read failed");
            }
            builder.status(StatusCode::OK).body(Body::from(buf)).unwrap_or_else(|_| problem(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", "response"))
        }
    }
}

fn authorize_artifact(state: &AppState, l: &Library, artifact_id: &str, act: &str) -> std::result::Result<(ArtifactRecord, PathBuf), Response> {
    let t = l.current();
    let ctx = context(state, &t).map_err(|e| from_error(&e))?;
    let r = t.restrictions().map_err(|e| from_error(&e))?;
    let Some(a) = t.catalog.artifacts.get(artifact_id) else {
        return Err(problem(StatusCode::NOT_FOUND, "NOT_FOUND", "no such artifact"));
    };
    if !t.catalog.editions.get(&a.edition_id).is_some_and(|e| visible(&t, &r, &ctx, e)) {
        return Err(problem(StatusCode::NOT_FOUND, "NOT_FOUND", "no such artifact"));
    }
    let d = artifact_decision(&t, &r, &ctx, a, act);
    if !d.allowed {
        return Err(problem(StatusCode::FORBIDDEN, &d.reason_code, &d.explanation));
    }
    let path = t.object_path(&a.sha256, a.included).ok_or_else(|| problem(StatusCode::FORBIDDEN, "CONTENT_NOT_HELD", "not held here"))?;
    Ok((a.clone(), path))
}

async fn content(State(state): State<Shared>, AxPath((slug, id)): AxPath<(String, String)>, Query(q): Query<ContentQuery>, headers: HeaderMap) -> Response {
    let l = match lib(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let attachment = q.disposition.as_deref() == Some("attachment");
    match authorize_artifact(&state, &l, &id, if attachment { action::DOWNLOAD } else { action::READ }) {
        Ok((a, path)) => serve_bytes(&state, &path, &a, &headers, attachment),
        Err(r) => r,
    }
}

/// Raw object access must name the artifact whose rights authorize it; identical bytes
/// listed under another edition never grant access.
async fn object(State(state): State<Shared>, AxPath((slug, hex)): AxPath<(String, String)>, Query(q): Query<ContentQuery>, headers: HeaderMap) -> Response {
    let l = match lib(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let Some(artifact) = q.artifact else {
        return problem(StatusCode::BAD_REQUEST, "USAGE", "raw object requests must name the authorizing artifact (?artifact=)");
    };
    match authorize_artifact(&state, &l, &artifact, action::DOWNLOAD) {
        Ok((a, path)) if a.sha256.hex() == hex => serve_bytes(&state, &path, &a, &headers, true),
        Ok(_) => problem(StatusCode::NOT_FOUND, "NOT_FOUND", "no such object for this artifact"),
        Err(r) => r,
    }
}

async fn opds(State(state): State<Shared>, AxPath(slug): AxPath<String>) -> Response {
    let l = match lib(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let t = l.current();
    let ctx = match context(&state, &t) {
        Ok(c) => c,
        Err(e) => return from_error(&e),
    };
    let r = match t.restrictions() {
        Ok(r) => r,
        Err(e) => return from_error(&e),
    };
    let mut publications = Vec::new();
    for e in t.catalog.editions.values().filter(|e| visible(&t, &r, &ctx, e)) {
        let links: Vec<Value> = t
            .catalog
            .artifacts
            .values()
            .filter(|a| a.edition_id == e.id && artifact_decision(&t, &r, &ctx, a, action::DOWNLOAD).allowed)
            .map(|a| json!({"rel": "http://opds-spec.org/acquisition/open-access", "href": format!("/api/v1/catalogs/{slug}/artifacts/{}/content?disposition=attachment", a.id), "type": a.media_type.split(';').next().unwrap_or("")}))
            .collect();
        let self_link = json!([{"rel": "self", "href": format!("/api/v1/catalogs/{slug}/editions/{}", e.id), "type": "application/json"}]);
        publications.push(json!({
            "metadata": {"@type": "http://schema.org/Book", "identifier": format!("4eve:{}/{}", t.release.collection.id, e.id), "title": e.title, "language": e.language,
                "author": e.contributors.iter().filter(|c| c.role == "author").map(|c| c.name.clone()).collect::<Vec<_>>(), "published": e.date.value, "publisher": e.publisher},
            "links": if links.is_empty() { self_link } else { json!(links) },
        }));
    }
    let feed = json!({"metadata": {"title": t.release.collection.title, "numberOfItems": publications.len()}, "links": [{"rel": "self", "href": format!("/api/v1/catalogs/{slug}/opds"), "type": "application/opds+json"}], "publications": publications});
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/opds+json"), (header::CACHE_CONTROL, "no-cache")], feed.to_string()).into_response()
}

async fn snapshot(State(state): State<Shared>, AxPath(slug): AxPath<String>) -> Response {
    let l = match lib(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let t = l.current();
    json_ok(
        json!({"collection_id": t.release.collection.id, "sequence": t.release.sequence, "sha256": t.digest.hex(), "created": t.release.created.format(), "predecessor": t.release.predecessor,
            "kind": t.release.kind, "withdrawn": t.release.withdrawn, "objects": t.release.objects, "verification": t.report.outcome}),
        "no-cache",
    )
}

async fn context_info(State(state): State<Shared>) -> Response {
    let first = state.libraries.read().expect("lock").values().next().cloned();
    match first.map(|l| context(&state, &l.current())) {
        Some(Ok(c)) => json_ok(
            json!({"audience": c.audience, "purpose": c.purpose, "territory": c.territory, "clock": c.clock, "policy_version": four_eve_policy::POLICY_VERSION}),
            "no-store",
        ),
        Some(Err(e)) => from_error(&e),
        None => problem(StatusCode::NOT_FOUND, "COLLECTION_NOT_FOUND", "no catalogs"),
    }
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "txt" => "text/plain; charset=utf-8",
        "map" => "application/json",
        _ => "application/octet-stream",
    }
}

fn base64_std(raw: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in raw.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(char::from(T[(n >> 18) as usize & 63]));
        out.push(char::from(T[(n >> 12) as usize & 63]));
        out.push(if chunk.len() > 1 { char::from(T[(n >> 6) as usize & 63]) } else { '=' });
        out.push(if chunk.len() > 2 { char::from(T[n as usize & 63]) } else { '=' });
    }
    out
}

/// CSP for an HTML page: inline scripts are allowed only by their SHA-256 hashes.
pub fn csp_for_html(html: &str) -> String {
    let mut hashes = BTreeSet::new();
    let mut rest = html;
    while let Some(start) = rest.find("<script") {
        let after = &rest[start..];
        let Some(tag_end) = after.find('>') else { break };
        let tag = &after[..tag_end];
        let body_start = tag_end + 1;
        let Some(close) = after[body_start..].find("</script>") else { break };
        let body = &after[body_start..body_start + close];
        if !tag.contains(" src=") && !body.is_empty() && !tag.contains("application/json") && !tag.contains("application/ld+json") {
            let digest = Sha256Digest::of_bytes(body.as_bytes());
            let raw: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&digest.hex()[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect();
            hashes.insert(format!("'sha256-{}'", base64_std(&raw)));
        }
        rest = &after[body_start + close + 9..];
    }
    format!(
        "default-src 'self'; script-src 'self' {}; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; worker-src 'self' blob:; frame-src 'self' blob:; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'; manifest-src 'self'",
        hashes.into_iter().collect::<Vec<_>>().join(" ")
    )
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn static_files(State(state): State<Shared>, req: Request) -> Response {
    let Some(web) = &state.web else {
        return (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "4Eve Library node. The web interface is not installed; the API is at /api/v1.",
        )
            .into_response();
    };
    if req.method() != Method::GET && req.method() != Method::HEAD {
        return problem(StatusCode::METHOD_NOT_ALLOWED, "USAGE", "read-only");
    }
    let decoded = percent_decode(req.uri().path());
    let rel = decoded.trim_start_matches('/');
    if rel.split('/').any(|c| c == ".." || c.contains('\\') || c.contains(':')) {
        return problem(StatusCode::BAD_REQUEST, "PATH_TRAVERSAL", "invalid path");
    }
    let mut candidates = Vec::new();
    if rel.is_empty() || rel.ends_with('/') {
        candidates.push(web.join(rel).join("index.html"));
    } else {
        candidates.push(web.join(rel));
        if Path::new(rel).extension().is_none() {
            candidates.push(web.join(format!("{rel}.html")));
            candidates.push(web.join(rel).join("index.html"));
        }
    }
    let (path, status) = match candidates.into_iter().find(|p| p.is_file()) {
        Some(p) => (p, StatusCode::OK),
        None => (web.join("404.html"), StatusCode::NOT_FOUND),
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return problem(StatusCode::NOT_FOUND, "NOT_FOUND", "not found");
    };
    let mime = mime_for(&path);
    let mut response = Response::builder().status(status).header(header::CONTENT_TYPE, mime);
    if mime.starts_with("text/javascript") {
        // Scripts may run as workers (service worker, pdf.js); workers take their CSP from this response.
        response = response.header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'self'; script-src 'self'; connect-src 'self'; img-src 'self' data: blob:; font-src 'self'; worker-src 'self' blob:; object-src 'none'; base-uri 'none'",
        );
    }
    if mime.starts_with("text/html") {
        let csp = {
            let mut cache = state.csp_cache.lock().expect("lock");
            cache.entry(path.clone()).or_insert_with(|| csp_for_html(&String::from_utf8_lossy(&bytes))).clone()
        };
        response = response.header(header::CONTENT_SECURITY_POLICY, csp).header(header::CACHE_CONTROL, "no-cache");
    } else if rel.starts_with("_next/static/") {
        response = response.header(header::CACHE_CONTROL, "public, max-age=31536000, immutable");
    } else {
        response = response.header(header::CACHE_CONTROL, "no-cache");
    }
    response.body(Body::from(bytes)).unwrap_or_else(|_| problem(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", "response"))
}

/// Host allow-list (DNS rebinding), same-origin writes (CSRF), security headers, private logging.
async fn guard(State(state): State<Shared>, req: Request, next: Next) -> Response {
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if !state.allowed_hosts.iter().any(|h| h == &host) {
        return problem(StatusCode::MISDIRECTED_REQUEST, "HOST_NOT_ALLOWED", "this node only answers to its configured host names");
    }
    if req.method() != Method::GET && req.method() != Method::HEAD {
        let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(str::to_ascii_lowercase);
        if origin.as_deref().is_some_and(|o| !same_site_origin(o, &state.allowed_hosts)) {
            return problem(StatusCode::FORBIDDEN, "ORIGIN_NOT_ALLOWED", "cross-origin writes are refused");
        }
    }
    let route = req.extensions().get::<axum::extract::MatchedPath>().map(|m| m.as_str().to_owned()).unwrap_or_else(|| "static".into());
    let method = req.method().clone();
    let mut response = next.run(req).await;
    tracing::info!(target: "4eve::http", %method, route = %route, status = response.status().as_u16());
    let h = response.headers_mut();
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert("cross-origin-opener-policy", HeaderValue::from_static("same-origin"));
    h.insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
    h.insert("permissions-policy", HeaderValue::from_static("camera=(), microphone=(), geolocation=()"));
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'; sandbox"));
    }
    response
}

/// A browser origin of this node: `http` or `https` (behind a TLS proxy) and one of the host
/// names the node answers to.
fn same_site_origin(origin: &str, allowed_hosts: &[String]) -> bool {
    let authority = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://"));
    authority.is_some_and(|a| allowed_hosts.iter().any(|h| h == a))
}

/// Validate `--host-name` values: a host name or address with an optional port, nothing else.
pub fn host_names(values: &[String]) -> Result<Vec<String>> {
    values
        .iter()
        .map(|v| {
            let v = v.trim().to_ascii_lowercase();
            let valid = !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
            if valid { Ok(v) } else { Err(Error::new(Code::Usage, format!("--host-name {v:?}: give a host name and optional port, without scheme or path"))) }
        })
        .collect()
}

pub fn router(state: Shared) -> Router {
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/ready", get(ready))
        .route("/api/v1/case-status", post(case_status))
        .route("/api/v1/context", get(context_info))
        .route("/api/v1/catalogs", get(catalogs))
        .route("/api/v1/catalogs/{c}", get(catalog))
        .route("/api/v1/catalogs/{c}/search", get(search_get).post(search_post))
        .route("/api/v1/catalogs/{c}/ask", post(ask))
        .route("/api/v1/catalogs/{c}/graph", get(graph_route))
        .route("/api/v1/catalogs/{c}/works/{id}", get(work))
        .route("/api/v1/catalogs/{c}/editions/{id}", get(edition))
        .route("/api/v1/catalogs/{c}/editions/{id}/citation", get(citation))
        .route("/api/v1/catalogs/{c}/artifacts/{id}/content", get(content))
        .route("/api/v1/catalogs/{c}/objects/sha256/{hex}", get(object))
        .route("/api/v1/catalogs/{c}/opds", get(opds))
        .route("/api/v1/catalogs/{c}/snapshot", get(snapshot))
        .route("/api/v1/catalogs/{c}/trust", get(catalog_trust))
        .route("/bundle/v1", get(crate::bundle_view::capabilities))
        .route("/bundle/v1/inventory", get(crate::bundle_view::inventory))
        .route("/bundle/v1/{c}/head", get(crate::bundle_view::head))
        .route("/bundle/v1/{c}/files/{*path}", get(crate::bundle_view::file))
        .nest("/api/v1/admin", crate::admin_api::router(state.clone()))
        .route("/api/{*rest}", get(|| async { problem(StatusCode::NOT_FOUND, "NOT_FOUND", "unknown API route") }))
        .fallback(static_files)
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

/// Serve a collection's newest release after a publication through the curator workspace,
/// rebuilding its search index (and adding a collection that had no release at startup).
pub fn reload_collection(state: &AppState, slug: &str) -> Result<u64> {
    let _one_at_a_time = state.reloading.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let target = Target::open(Some(&state.root), Some(slug), state.trust.as_deref(), false)?;
    if state.only.as_deref().is_some_and(|o| o != slug && o != target.release.collection.id) {
        return Ok(target.release.sequence);
    }
    if open_index(&target.bundle, "public").is_err() {
        build_catalog(&target, "public", state.purpose.as_deref(), None)?;
    }
    #[cfg(feature = "intelligence")]
    if state.assistant {
        crate::intel_cmds::ensure_passages(&target, state.purpose.as_deref())?;
    }
    let sequence = target.release.sequence;
    let mut libraries = state.libraries.write().expect("lock");
    match libraries.get(slug) {
        Some(existing) => *existing.target.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(target),
        None => {
            libraries.insert(slug.to_owned(), Arc::new(Library::new(target)));
        }
    }
    Ok(sequence)
}

/// Serve releases switched by another process (a follower run, a release made with the CLI)
/// and collections that got their first release, without a restart.
fn watch_releases(state: Shared) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));
        loop {
            tick.tick().await;
            let s = state.clone();
            let _ = tokio::task::spawn_blocking(move || refresh_changed(&s)).await;
        }
    });
}

fn refresh_changed(state: &AppState) {
    let mut changed: Vec<String> = {
        let libraries = state.libraries.read().expect("lock");
        libraries
            .iter()
            .filter_map(|(slug, l)| {
                let current = l.current().release.sequence;
                let pointer: Value = serde_json::from_slice(&std::fs::read(l.bundle.join("collection.json")).ok()?).ok()?;
                (pointer["active_release"]["sequence"].as_u64()? != current).then(|| slug.clone())
            })
            .collect()
    };
    if four_eve_storage::Workspace::is_workspace(&state.root) {
        if let Ok(ws) = crate::common::open_workspace(Some(&state.root)) {
            let known: BTreeSet<String> = state.libraries.read().expect("lock").keys().cloned().collect();
            let own = four_eve_storage::identity::list_collections(&ws)
                .unwrap_or_default()
                .into_iter()
                .filter(|c| ws.collection_dir(&c.slug).join("format.json").exists())
                .map(|c| c.slug);
            let mirrors = four_eve_storage::feeds::list(&ws)
                .unwrap_or_default()
                .into_iter()
                .filter(|f| four_eve_storage::feeds::mirror_dir(&ws, &f.name).join("format.json").exists())
                .map(|f| f.name);
            changed.extend(own.chain(mirrors).filter(|s| !known.contains(s)));
        }
    }
    for slug in changed {
        if let Err(e) = reload_collection(state, &slug) {
            tracing::warn!(target: "4eve::reload", collection = %slug, code = %e.code, "{}", e.message);
        }
    }
}

/// Sync followed collections on a schedule (`--follow-interval`), first at start-up.
fn follow_in_background(state: Shared, every: std::time::Duration) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(every);
        loop {
            tick.tick().await;
            let s = state.clone();
            let _ = tokio::task::spawn_blocking(move || match crate::sync_cmds::follow_once(&s.root) {
                Ok(changed) => {
                    for name in changed {
                        if let Err(e) = reload_collection(&s, &name) {
                            tracing::warn!(target: "4eve::follow", collection = %name, code = %e.code, "{}", e.message);
                        }
                    }
                }
                Err(e) => tracing::warn!(target: "4eve::follow", code = %e.code, "{}", e.message),
            })
            .await;
        }
    });
}

/// Open every collection that has a release, building missing or stale indexes.
pub fn load_libraries(root: &Path, only: Option<&str>, trust: Option<&Path>, purpose: Option<&str>) -> Result<BTreeMap<String, Library>> {
    let mut slugs: Vec<Option<String>> = Vec::new();
    if four_eve_storage::Workspace::is_workspace(root) {
        let ws = crate::common::open_workspace(Some(root))?;
        for c in four_eve_storage::identity::list_collections(&ws)? {
            if only.is_none_or(|o| o == c.slug || o == c.collection_id) && ws.collection_dir(&c.slug).join("format.json").exists() {
                slugs.push(Some(c.slug));
            }
        }
        for f in four_eve_storage::feeds::list(&ws)? {
            let selected = only.is_none_or(|o| o == f.name || f.collection_id.as_deref() == Some(o));
            if selected && four_eve_storage::feeds::mirror_dir(&ws, &f.name).join("format.json").exists() {
                slugs.push(Some(f.name));
            }
        }
    } else {
        slugs.push(None);
    }
    let mut out = BTreeMap::new();
    for slug in slugs {
        let target = Target::open(Some(root), slug.as_deref(), trust, false)?;
        let name = slug.unwrap_or_else(|| "library".to_owned());
        if open_index(&target.bundle, "public").is_err() {
            crate::common::print_error_line(&format!("Building the search index for {name}..."));
            build_catalog(&target, "public", purpose, None)?;
        }
        out.insert(name, Library::new(target));
    }
    if out.is_empty() {
        return Err(Error::new(Code::NothingToRelease, "nothing to serve: no collection has a release yet"));
    }
    Ok(out)
}

pub fn default_web_root() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("apps/web/out")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("web"));
            candidates.push(dir.join("..").join("..").join("apps").join("web").join("out"));
        }
    }
    candidates.into_iter().find(|p| p.join("index.html").is_file())
}

pub fn run(root: Option<&Path>, args: &ServeArgs, out: &Out) -> Result<u8> {
    let addr: SocketAddr = args.listen.parse().map_err(|_| Error::new(Code::Usage, format!("--listen must be host:port, got {}", args.listen)))?;
    if !addr.ip().is_loopback() && !args.allow_remote {
        return Err(Error::new(
            Code::Usage,
            "refusing to listen on a non-loopback address without --allow-remote (remote access must be configured explicitly)",
        ));
    }
    let extra_hosts = host_names(&args.host_names)?;
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_env("FOUR_EVE_LOG").unwrap_or_else(|_| "warn".into()))
        .with_writer(std::io::stderr)
        .try_init();
    let root = root_or_cwd(root);
    if args.admin && !four_eve_storage::Workspace::is_workspace(&root) {
        return Err(Error::new(Code::Usage, "--admin needs a workspace (the curator workspace acts on it); a bare bundle is served read-only"));
    }
    let libraries = load_libraries(&root, args.collection.as_deref(), args.trust.as_deref(), args.purpose.as_deref())?;
    if args.assistant {
        #[cfg(not(feature = "intelligence"))]
        return Err(Error::new(Code::FeatureUnavailable, "--assistant needs a 4eve built with the optional intelligence features"));
        #[cfg(feature = "intelligence")]
        for (name, library) in &libraries {
            if crate::intel_cmds::ensure_passages(&library.current(), args.purpose.as_deref())? {
                crate::common::print_error_line(&format!("Built the passage index for {name}."));
            }
        }
    }
    #[cfg(not(feature = "intelligence"))]
    if args.graph {
        return Err(Error::new(Code::FeatureUnavailable, "--graph needs a 4eve built with the optional intelligence features"));
    }
    let web = args.web.clone().or_else(default_web_root);
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| Error::new(Code::IoError, format!("cannot listen on {addr}: {e}")))?;
        let local = listener.local_addr().map_err(|e| Error::new(Code::IoError, e.to_string()))?;
        let port = local.port();
        let mut allowed_hosts = vec![format!("127.0.0.1:{port}"), format!("localhost:{port}"), format!("[::1]:{port}")];
        if args.allow_remote {
            allowed_hosts.push(format!("{}:{port}", local.ip()));
        }
        allowed_hosts.extend(extra_hosts);
        let names: Vec<String> = libraries.keys().cloned().collect();
        let state = Arc::new(AppState {
            libraries: RwLock::new(libraries.into_iter().map(|(k, v)| (k, Arc::new(v))).collect()),
            web: web.clone(),
            purpose: args.purpose.clone(),
            territory: args.territory.clone(),
            allowed_hosts,
            csp_cache: Mutex::new(HashMap::new()),
            verified: Mutex::new(HashMap::new()),
            remote: args.allow_remote,
            root: root.clone(),
            trust: args.trust.clone(),
            only: args.collection.clone(),
            admin: args.admin.then(|| crate::admin_api::AdminState::new(&root, i64::from(args.admin_confirm_window))),
            share: args.share,
            aggregates: Mutex::new(None),
            reloading: Mutex::new(()),
            assistant: args.assistant,
            #[cfg(feature = "intelligence")]
            passages: Mutex::new(HashMap::new()),
            graph: args.graph,
            #[cfg(feature = "intelligence")]
            graphs: Mutex::new(HashMap::new()),
            #[cfg(feature = "intelligence")]
            graph_build: Mutex::new(()),
        });
        watch_releases(state.clone());
        if args.follow_interval > 0 && four_eve_storage::Workspace::is_workspace(&root) {
            follow_in_background(state.clone(), std::time::Duration::from_secs(args.follow_interval));
        }
        out.emit(&json!({"listening": format!("http://{local}"), "catalogs": names, "web": web, "admin": args.admin}), || {
            format!(
                "4Eve Library node listening on http://{local}/ (catalogs: {}){}{}\nPress Ctrl+C to stop.",
                names.join(", "),
                if web.is_none() { "\nWeb interface not found; serving the API only (build apps/web or pass --web)." } else { "" },
                if args.admin {
                    format!("\nCurator workspace: http://127.0.0.1:{port}/en/curate/ (this machine only; sign in with `4eve admin code --as <identity>`).")
                } else {
                    String::new()
                }
            )
        });
        let parent_gone = args.stop_with_stdin.then(stdin_closed);
        axum::serve(listener, router(state).into_make_service_with_connect_info::<SocketAddr>())
            .with_graceful_shutdown(async move {
                match parent_gone {
                    Some(closed) => tokio::select! {
                        _ = tokio::signal::ctrl_c() => {}
                        _ = closed => {}
                    },
                    None => {
                        let _ = tokio::signal::ctrl_c().await;
                    }
                }
            })
            .await
            .map_err(|e| Error::new(Code::IoError, e.to_string()))?;
        Ok(exit::OK)
    })
}

/// Resolves when standard input reaches its end: the program that started the node closed it or
/// ended. Connections still open get a few seconds to finish before the process exits anyway.
fn stdin_closed() -> tokio::sync::oneshot::Receiver<()> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 256];
        let mut stdin = std::io::stdin().lock();
        while matches!(std::io::Read::read(&mut stdin, &mut buf), Ok(n) if n > 0) {}
        let _ = tx.send(());
        std::thread::sleep(std::time::Duration::from_secs(5));
        std::process::exit(i32::from(exit::OK));
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_and_csp_hashes() {
        assert_eq!(parse_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(parse_range("bytes=90-", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=50-500", 100), Some((50, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("bytes=0-1,5-6", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
        let csp = csp_for_html("<html><script>alert(1)</script><script src=\"/a.js\"></script></html>");
        assert!(csp.contains("'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='"), "{csp}");
        assert_eq!(base64_std(b"Man"), "TWFu");
        assert_eq!(safe_filename(Some("Plain text"), "art_x", "text/plain; charset=utf-8"), "Plain-text.txt");
    }
}
