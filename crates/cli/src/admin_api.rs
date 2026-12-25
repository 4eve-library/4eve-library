//! The web curator workspace API (`/api/v1/admin`, enabled by `4eve serve --admin`) and the
//! `4eve admin` commands that issue its one-time codes.
//!
//! Isolation and authentication (SEC-03, docs/CURATOR.md):
//! * answered only by a node serving a workspace, only to loopback peers, and never through a
//!   proxy: requests carrying forwarding headers are refused;
//! * sign-in with a one-time code from `4eve admin code --as <identity>` (local access to the
//!   workspace, the boundary every CLI action already relies on); the session token lives in an
//!   HttpOnly, SameSite=Strict cookie limited to this path, and every write carries the
//!   session's anti-forgery token in `x-4eve-csrf`;
//! * critical actions (signing releases and proposals, withdrawals, case decisions) need a
//!   recent one-time code, sent in `x-4eve-confirm` or earlier through `POST /session/confirm`;
//! * authorization is the storage layer's capability matrix, exactly as for the CLI. Every write
//!   is recorded as an `admin.request` event with its session besides the action's own event.

use crate::AdminCmd;
use crate::common::{Out, open_workspace, recovery_kit};
use crate::server::{Shared, from_error, json_ok, problem, reload_collection};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxPath, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{any, get, post};
use four_eve_core::clock::Timestamp;
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_core::fsutil::FsSpaceProbe;
use four_eve_storage::Workspace;
use four_eve_storage::admin::{self, SessionView};
use four_eve_storage::release::ReleaseOutcome;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const COOKIE: &str = "4eve_admin";
const COOKIE_PATH: &str = "/api/v1/admin";
const CSRF_HEADER: &str = "x-4eve-csrf";
const CONFIRM_HEADER: &str = "x-4eve-confirm";
const MAX_FAILED_CODES_PER_MINUTE: usize = 10;
const FORWARDING_HEADERS: [&str; 4] = ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-real-ip"];

pub struct AdminState {
    root: PathBuf,
    confirm_window: i64,
    failures: Mutex<VecDeque<Instant>>,
}

impl AdminState {
    pub fn new(root: &Path, confirm_window: i64) -> AdminState {
        AdminState { root: root.to_path_buf(), confirm_window, failures: Mutex::new(VecDeque::new()) }
    }

    fn recent_failures(&self) -> std::sync::MutexGuard<'_, VecDeque<Instant>> {
        let mut failures = self.failures.lock().expect("lock");
        while failures.front().is_some_and(|t| t.elapsed() > Duration::from_secs(60)) {
            failures.pop_front();
        }
        failures
    }

    /// Wrong codes are counted; after too many within a minute every code is refused for a while.
    fn check_rate(&self) -> Result<()> {
        if self.recent_failures().len() >= MAX_FAILED_CODES_PER_MINUTE {
            return Err(Error::new(Code::AdminRateLimited, "too many wrong one-time codes; wait a minute before trying again"));
        }
        Ok(())
    }

    fn note(&self, result: &Result<SessionView>) {
        if result.as_ref().is_err_and(|e| e.code == Code::AdminCodeInvalid) {
            self.recent_failures().push_back(Instant::now());
        }
    }
}

fn admin_error(e: &Error) -> Response {
    let status = match e.code {
        Code::AdminSignInRequired | Code::AdminSessionExpired | Code::AdminCodeInvalid => StatusCode::UNAUTHORIZED,
        Code::AdminConfirmationRequired | Code::AdminRequestForgery | Code::AdminLoopbackOnly => StatusCode::FORBIDDEN,
        Code::AdminRateLimited => StatusCode::TOO_MANY_REQUESTS,
        Code::AdminDisabled => StatusCode::NOT_FOUND,
        _ => return from_error(e),
    };
    problem(status, e.code.as_str(), &e.message)
}

/// Whether a request may reach the curator workspace: made directly from this machine (a
/// loopback peer, including IPv4-mapped loopback on dual-stack listeners) and not relayed.
fn direct_from_this_machine(peer: Option<SocketAddr>, headers: &HeaderMap) -> bool {
    peer.is_some_and(|p| p.ip().to_canonical().is_loopback()) && !FORWARDING_HEADERS.iter().any(|h| headers.contains_key(*h))
}

/// Only this machine, never through a proxy, only when enabled.
async fn admin_guard(State(state): State<Shared>, req: Request, next: Next) -> Response {
    if state.admin.is_none() {
        return admin_error(&Error::new(Code::AdminDisabled, "the curator workspace is not enabled on this node; start it with `4eve serve --admin`"));
    }
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(peer)| *peer);
    if !direct_from_this_machine(peer, req.headers()) {
        return admin_error(&Error::new(
            Code::AdminLoopbackOnly,
            "the curator workspace answers only requests made on this machine, not through a network or proxy",
        ));
    }
    next.run(req).await
}

fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE)
        .map(|(_, value)| value.to_owned())
        .filter(|v| !v.is_empty())
}

/// Constant-time comparison for the anti-forgery token.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn cookie(token: &str, max_age: i64) -> HeaderValue {
    HeaderValue::from_str(&format!("{COOKIE}={token}; Path={COOKIE_PATH}; HttpOnly; SameSite=Strict; Max-Age={max_age}"))
        .unwrap_or(HeaderValue::from_static(""))
}

fn session_json(s: &SessionView, window: i64) -> Value {
    let confirmed_until = Timestamp::parse(&s.confirmed).map(|t| Timestamp(t.0 + window).format()).unwrap_or_default();
    json!({
        "session_id": s.session_id, "identity": s.identity, "roles": s.roles, "csrf": s.csrf, "created": s.created, "expires": s.expires,
        "idle_expires": s.idle_expires, "confirmed": s.confirmed, "confirmed_until": confirmed_until, "confirm_window_seconds": window,
    })
}

#[derive(Clone, Copy)]
enum Access {
    Read,
    Write(&'static str),
    Critical(&'static str),
}

fn blocking_failed() -> Response {
    problem(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", "the request could not be completed")
}

/// Authenticate the request, run `work` on the workspace off the async runtime and answer JSON.
async fn act<T, F>(state: Shared, headers: HeaderMap, access: Access, work: F) -> Response
where
    T: serde::Serialize + Send + 'static,
    F: FnOnce(&mut Workspace, &SessionView, &Shared) -> Result<T> + Send + 'static,
{
    let task = tokio::task::spawn_blocking(move || -> Result<Value> {
        let admin = state.admin.as_ref().ok_or_else(|| Error::new(Code::AdminDisabled, "the curator workspace is not enabled"))?;
        let mut ws = open_workspace(Some(&admin.root))?;
        let token = session_token(&headers).ok_or_else(|| Error::new(Code::AdminSignInRequired, "sign in with a one-time code first"))?;
        let mut session = admin::session(&mut ws, &token)?;
        let route = match access {
            Access::Read => None,
            Access::Write(route) | Access::Critical(route) => Some(route),
        };
        if let Some(route) = route {
            let sent = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
            if !same(sent, &session.csrf) {
                ws.event("admin.request", &session.identity, &session.session_id, Code::AdminRequestForgery.as_str(), json!({"route": route}))?;
                return Err(Error::new(Code::AdminRequestForgery, "the request lacks this session's anti-forgery token"));
            }
        }
        if let Access::Critical(_) = access {
            if let Some(code) = headers.get(CONFIRM_HEADER).and_then(|v| v.to_str().ok()) {
                admin.check_rate()?;
                let confirmed = admin::confirm(&mut ws, &session, code);
                admin.note(&confirmed);
                session = confirmed?;
            } else if !session.recently_confirmed(ws.now()?, admin.confirm_window) {
                return Err(Error::new(
                    Code::AdminConfirmationRequired,
                    format!("confirm this action with a new one-time code: `4eve admin code --as {}`", session.identity),
                ));
            }
        }
        let result = work(&mut ws, &session, &state);
        if let Some(route) = route {
            let outcome = match &result {
                Ok(_) => "ok",
                Err(e) => e.code.as_str(),
            };
            ws.event("admin.request", &session.identity, &session.session_id, outcome, json!({"route": route}))?;
        }
        serde_json::to_value(result?).map_err(|e| Error::new(Code::Internal, e.to_string()))
    });
    match task.await {
        Ok(Ok(value)) => json_ok(value, "no-store"),
        Ok(Err(e)) => admin_error(&e),
        Err(_) => blocking_failed(),
    }
}

fn body<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|e| Error::new(Code::Usage, format!("invalid request body: {e}")))
}

#[derive(Deserialize)]
struct CodeBody {
    code: String,
}

async fn session_start(State(state): State<Shared>, bytes: Bytes) -> Response {
    let task = tokio::task::spawn_blocking(move || -> Result<(String, Value)> {
        let admin = state.admin.as_ref().ok_or_else(|| Error::new(Code::AdminDisabled, "the curator workspace is not enabled"))?;
        admin.check_rate()?;
        let request: CodeBody = body(&bytes)?;
        let mut ws = open_workspace(Some(&admin.root))?;
        let started = admin::sign_in(&mut ws, &request.code);
        admin.note(&started);
        let session = started?;
        Ok((session.token.clone().unwrap_or_default(), session_json(&session, admin.confirm_window)))
    });
    match task.await {
        Ok(Ok((token, value))) => {
            let mut response = json_ok(value, "no-store");
            response.headers_mut().insert(header::SET_COOKIE, cookie(&token, admin::SESSION_MAX_HOURS * 3600));
            response
        }
        Ok(Err(e)) => admin_error(&e),
        Err(_) => blocking_failed(),
    }
}

async fn session_get(State(state): State<Shared>, headers: HeaderMap) -> Response {
    act(state, headers, Access::Read, |_, s, st| Ok(session_json(s, st.admin.as_ref().map_or(0, |a| a.confirm_window)))).await
}

async fn session_end(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let mut response = act(state, headers, Access::Write("session.end"), |ws, s, _| {
        admin::sign_out(ws, s)?;
        Ok(json!({"signed_out": true}))
    })
    .await;
    if response.status().is_success() {
        response.headers_mut().insert(header::SET_COOKIE, cookie("", 0));
    }
    response
}

async fn session_confirm(State(state): State<Shared>, headers: HeaderMap, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("session.confirm"), move |ws, s, st| {
        let request: CodeBody = body(&bytes)?;
        let admin = st.admin.as_ref().ok_or_else(|| Error::new(Code::AdminDisabled, "disabled"))?;
        admin.check_rate()?;
        let confirmed = admin::confirm(ws, s, &request.code);
        admin.note(&confirmed);
        Ok(session_json(&confirmed?, admin.confirm_window))
    })
    .await
}

async fn overview(State(state): State<Shared>, headers: HeaderMap) -> Response {
    act(state, headers, Access::Read, |ws, s, _| admin::overview(ws, &s.identity)).await
}

/// The collection's policy with its assigned reviewers and the identities that could be assigned.
fn policy_json(ws: &Workspace, slug: &str) -> Result<Value> {
    let view = four_eve_storage::policy::view(ws, slug)?;
    let col = four_eve_storage::identity::load_collection(ws, slug)?;
    let candidates: Vec<String> =
        four_eve_storage::identity::list_identities(ws)?.into_iter().filter(|i| i.roles.iter().any(|r| r == "rights-reviewer")).map(|i| i.name).collect();
    let mut out = serde_json::to_value(&view).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    if let Some(o) = out.as_object_mut() {
        o.insert("reviewers".into(), json!(col.reviewers));
        o.insert("reviewer_candidates".into(), json!(candidates));
        o.insert(
            "pilots".into(),
            json!({"standard": four_eve_storage::policy::Preservation::standard(), "priority": four_eve_storage::policy::Preservation::priority()}),
        );
    }
    Ok(out)
}

async fn policy_get(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| {
        admin::require_staff(ws, &s.identity, &c)?;
        policy_json(ws, &c)
    })
    .await
}

async fn policy_put(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("policy.draft"), move |ws, s, _| {
        let proposed: four_eve_storage::policy::Proposed = body(&bytes)?;
        four_eve_storage::policy::save_draft(ws, &c, &s.identity, proposed)?;
        policy_json(ws, &c)
    })
    .await
}

async fn policy_discard(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>) -> Response {
    act(state, headers, Access::Write("policy.discard"), move |ws, s, _| {
        four_eve_storage::policy::discard_draft(ws, &c, &s.identity)?;
        policy_json(ws, &c)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewersBody {
    reviewers: Vec<String>,
}

async fn reviewers_put(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("collection.reviewers"), move |ws, s, _| {
        let request: ReviewersBody = body(&bytes)?;
        four_eve_storage::identity::set_reviewers(ws, &c, &s.identity, &request.reviewers)?;
        policy_json(ws, &c)
    })
    .await
}

/// The item's collection, after checking that the person is its staff.
fn staff_item(ws: &Workspace, identity: &str, item: &str) -> Result<String> {
    let row = four_eve_storage::review::load_item(ws, item)?;
    admin::require_staff(ws, identity, &row.collection)?;
    Ok(row.collection)
}

async fn comparison(State(state): State<Shared>, headers: HeaderMap, AxPath(id): AxPath<String>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| {
        staff_item(ws, &s.identity, &id)?;
        four_eve_storage::compare::compare(ws, &id)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupBody {
    with: String,
}

async fn group(State(state): State<Shared>, headers: HeaderMap, AxPath(id): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("item.group"), move |ws, s, _| {
        let request: GroupBody = body(&bytes)?;
        four_eve_storage::compare::group(ws, &id, &request.with, &s.identity)
    })
    .await
}

async fn ungroup(State(state): State<Shared>, headers: HeaderMap, AxPath(id): AxPath<String>) -> Response {
    act(state, headers, Access::Write("item.ungroup"), move |ws, s, _| four_eve_storage::compare::ungroup(ws, &id, &s.identity)).await
}

/// Custodians and their keys, retired and revoked keys, delegations, and the identities that
/// could join, for the keys section.
fn custodians_json(ws: &Workspace, slug: &str) -> Result<Value> {
    use four_eve_storage::identity::{list_identities, load_collection, load_identity};
    let col = load_collection(ws, slug)?;
    let key = |name: &str| load_identity(ws, name).map(|i| i.key_id).unwrap_or_default();
    let custodians: Vec<Value> =
        col.curators.iter().filter_map(|n| load_identity(ws, n).ok()).map(|i| json!({"name": i.name, "key_id": i.key_id, "kind": i.kind})).collect();
    let retired: Vec<Value> = col.retired.iter().map(|r| json!({"name": r.name, "key_id": key(&r.name), "until": r.until.format()})).collect();
    let revoked: Vec<Value> =
        col.revoked.iter().map(|r| json!({"name": r.name, "key_id": key(&r.name), "at": r.at.format(), "reason_code": r.reason_code})).collect();
    let former: Vec<&str> = col.retired.iter().map(|r| r.name.as_str()).chain(col.revoked.iter().map(|r| r.name.as_str())).collect();
    let identities = list_identities(ws)?;
    let holds = |i: &four_eve_storage::identity::Identity, role: &str| i.roles.iter().any(|r| r == role);
    let curator_candidates: Vec<&str> = identities
        .iter()
        .filter(|i| holds(i, "curator") && !col.curators.contains(&i.name) && !former.contains(&i.name.as_str()))
        .map(|i| i.name.as_str())
        .collect();
    let publisher_candidates: Vec<&str> = identities.iter().filter(|i| holds(i, "publisher")).map(|i| i.name.as_str()).collect();
    Ok(json!({
        "collection": col.slug,
        "collection_id": col.collection_id,
        "threshold": col.threshold,
        "latest_release": four_eve_storage::release::latest_release(ws, &col.slug)?.map(|r| r.sequence),
        "custodians": custodians,
        "retired": retired,
        "revoked": revoked,
        "delegations": four_eve_storage::proposals::list_delegations(ws, &col.slug)?,
        "curator_candidates": curator_candidates,
        "publisher_candidates": publisher_candidates,
    }))
}

async fn custodians(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| {
        admin::require_staff(ws, &s.identity, &c)?;
        custodians_json(ws, &c)
    })
    .await
}

/// A custodian change, handoff or revocation answered like a proposal signature, with the
/// release served at once when one was published.
fn sign_outcome_json(outcome: &four_eve_storage::proposals::SignOutcome, state: &Shared) -> Result<Value> {
    let out = serde_json::to_value(outcome).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    Ok(match &outcome.release {
        Some(release) => with_served_release(out, state, &release.collection),
        None => out,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HandoffBody {
    to: String,
}

async fn handoff(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Critical("collection.handoff"), move |ws, s, st| {
        let request: HandoffBody = body(&bytes)?;
        Ok(match four_eve_storage::succession::handoff(ws, &c, &s.identity, &request.to, &recovery_kit())? {
            four_eve_storage::succession::HandoffOutcome::Completed(summary) => {
                let slug = summary.collection.clone();
                let out = serde_json::to_value(&summary).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
                with_served_release(json!({"outcome": "completed", "handoff": out}), st, &slug)
            }
            four_eve_storage::succession::HandoffOutcome::Pending(proposal) => json!({"outcome": "proposed", "proposal": proposal}),
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RevokeBody {
    curator: String,
    reason_code: String,
}

async fn revoke(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Critical("collection.revoke"), move |ws, s, st| {
        let request: RevokeBody = body(&bytes)?;
        let summary = four_eve_storage::succession::revoke(ws, &c, &request.curator, &s.identity, &request.reason_code, &recovery_kit())?;
        let out = serde_json::to_value(&summary).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
        Ok(match &summary.release {
            Some(release) => with_served_release(out, st, &release.collection),
            None => out,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CustodiansBody {
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    remove: Vec<String>,
    threshold: Option<u32>,
}

async fn custodians_change(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Critical("collection.custodians"), move |ws, s, st| {
        let request: CustodiansBody = body(&bytes)?;
        let change =
            four_eve_storage::proposals::CustodianChange { add: request.add, remove: request.remove, threshold: request.threshold, label: "custodians".into() };
        let outcome = four_eve_storage::proposals::change_custodians(ws, &c, &s.identity, change, &recovery_kit())?;
        sign_outcome_json(&outcome, st)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DelegateBody {
    to: String,
    until: String,
}

async fn delegate(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Critical("collection.delegate"), move |ws, s, st| {
        let request: DelegateBody = body(&bytes)?;
        let until = Timestamp::parse(&request.until).map_err(|_| Error::new(Code::Usage, "until is an RFC 3339 UTC time such as 2027-01-31T23:59:59Z"))?;
        let outcome = four_eve_storage::proposals::delegate(ws, &c, &s.identity, &request.to, until, &recovery_kit())?;
        sign_outcome_json(&outcome, st)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UndelegateBody {
    reason_code: String,
}

async fn undelegate(State(state): State<Shared>, headers: HeaderMap, AxPath((c, publisher)): AxPath<(String, String)>, bytes: Bytes) -> Response {
    act(state, headers, Access::Critical("collection.undelegate"), move |ws, s, st| {
        let request: UndelegateBody = body(&bytes)?;
        let r = four_eve_storage::proposals::undelegate(ws, &c, &s.identity, &publisher, &request.reason_code, &recovery_kit())?;
        let out = serde_json::to_value(&r).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
        Ok(match &r.release {
            Some(release) => with_served_release(out, st, &release.collection),
            None => out,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PathBody {
    path: String,
}

/// An absolute folder on this machine, given by the curator for an export.
fn output_folder(raw: &str) -> Result<PathBuf> {
    let dir = PathBuf::from(raw.trim());
    if !dir.is_absolute() {
        return Err(Error::new(Code::Usage, "give the absolute path of a new or empty folder on this machine, for example on removable media"));
    }
    Ok(dir)
}

async fn trust_export(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("trust.export"), move |ws, s, _| {
        let request: PathBody = body(&bytes)?;
        admin::require_audit_reader(ws, &s.identity)?;
        let dir = output_folder(&request.path)?;
        let fingerprint = four_eve_storage::release::export_trust(ws, &c, &dir)?;
        Ok(json!({"collection": c, "trust": dir.join("trust.json").display().to_string(), "fingerprint": fingerprint,
            "next_step": "Deliver trust.json through a channel independent of the archive media and publish the fingerprint separately."}))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportBody {
    path: String,
    label: Option<String>,
}

async fn media_list(State(state): State<Shared>, headers: HeaderMap) -> Response {
    act(state, headers, Access::Read, |ws, s, _| {
        admin::require_audit_reader(ws, &s.identity)?;
        Ok(json!({"media": four_eve_storage::media::list(ws, None)?, "summary": four_eve_storage::media::summary(ws)?}))
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct MediaVerifyBody {
    path: Option<String>,
}

async fn media_verify(State(state): State<Shared>, headers: HeaderMap, AxPath(id): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("media.verify"), move |ws, s, _| {
        admin::require_audit_reader(ws, &s.identity)?;
        let request: MediaVerifyBody = if bytes.is_empty() { MediaVerifyBody::default() } else { body(&bytes)? };
        let at = request.path.as_deref().map(output_folder).transpose()?;
        four_eve_storage::media::verify(ws, &id, at.as_deref())
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReasonCodeBody {
    reason_code: String,
}

async fn media_lost(State(state): State<Shared>, headers: HeaderMap, AxPath(id): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Critical("media.lost"), move |ws, s, _| {
        let request: ReasonCodeBody = body(&bytes)?;
        four_eve_storage::media::declare_lost(ws, &id, &s.identity, &request.reason_code)
    })
    .await
}

/// A trusted reference as the restore wizard shows it, with the fingerprint of its exact bytes.
fn trust_summary(path: &Path) -> Result<Value> {
    let file = if path.is_dir() { path.join("trust.json") } else { path.to_path_buf() };
    let bytes = std::fs::read(&file).map_err(|e| Error::new(Code::TrustInvalid, format!("cannot read trust reference {}: {e}", file.display())))?;
    let doc = four_eve_core::model::TrustDoc::from_bytes(&bytes)?;
    let anchors: Vec<Value> = doc
        .anchors
        .iter()
        .map(|a| {
            json!({"collection_id": a.collection_id, "collection_title": a.collection_title, "threshold": a.threshold, "pinned_release": a.pinned_release, "min_sequence": a.min_sequence,
                "keys": a.keys.iter().map(|k| json!({"name": k.name, "key_id": k.key_id, "roles": k.roles, "valid_until": k.valid_until.map(|x| x.format()), "revoked_at": k.revoked_at.map(|x| x.format())})).collect::<Vec<_>>()})
        })
        .collect();
    Ok(
        json!({"path": file.display().to_string(), "fingerprint": four_eve_core::digest::Sha256Digest::of_bytes(&bytes).hex(), "label": doc.label, "created": doc.created.format(), "anchors": anchors}),
    )
}

async fn restore_trust(State(state): State<Shared>, headers: HeaderMap, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("restore.trust"), move |ws, s, _| {
        admin::require_audit_reader(ws, &s.identity)?;
        let request: PathBody = body(&bytes)?;
        trust_summary(&output_folder(&request.path)?)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AuditBody {
    trust: String,
    source: String,
}

async fn restore_audit(State(state): State<Shared>, headers: HeaderMap, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("restore.audit"), move |ws, s, _| {
        admin::require_audit_reader(ws, &s.identity)?;
        let request: AuditBody = body(&bytes)?;
        let trust = four_eve_core::model::TrustDoc::load(&output_folder(&request.trust)?)?;
        let source = output_folder(&request.source)?;
        if !source.exists() {
            return Err(Error::new(Code::NotFound, format!("{} cannot be reached: mount the medium and try again", source.display())));
        }
        let report =
            four_eve_core::verify::verify_bundle(&source, &trust, &four_eve_core::verify::VerifyOptions { now: Some(ws.now()?), skip_object_digests: false });
        Ok(json!({
            "source": source.display().to_string(),
            "outcome": report.outcome,
            "collection_id": report.collection_id,
            "collection_title": report.collection_title,
            "active_release": report.active_release,
            "releases_present": report.releases_present,
            "objects_expected": report.counts.objects_expected,
            "objects_valid": report.counts.objects_valid,
            "missing": report.missing.len(),
            "corrupt": report.corrupt.len(),
            "findings": report.findings.into_iter().take(20).collect::<Vec<_>>(),
        }))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreBody {
    trust: String,
    sources: Vec<String>,
    output: String,
    #[serde(default)]
    salvage: bool,
}

async fn restore_run(State(state): State<Shared>, headers: HeaderMap, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("restore.run"), move |ws, s, _| {
        admin::require_audit_reader(ws, &s.identity)?;
        let request: RestoreBody = body(&bytes)?;
        let trust_path = output_folder(&request.trust)?;
        let trust = four_eve_core::model::TrustDoc::load(&trust_path)?;
        let sources = request.sources.iter().map(|p| output_folder(p)).collect::<Result<Vec<_>>>()?;
        if sources.is_empty() {
            return Err(Error::new(Code::Usage, "add at least one copy to restore from"));
        }
        let output = output_folder(&request.output)?;
        let probe = FsSpaceProbe;
        let restore = four_eve_core::restore::restore(&four_eve_core::restore::RestoreRequest {
            sources,
            trust: &trust,
            output: output.clone(),
            collection: None,
            salvage: request.salvage,
            resume: false,
            space: &probe,
            fault: four_eve_core::restore::FaultPlan::default(),
            now: Some(ws.now()?),
            generator: four_eve_core::generator(),
            post_stage: None,
        });
        let mut report = restore.map_err(|(e, _)| e)?;
        crate::bundle_cmds::finish_restore(&output, &trust_path, &mut report)?;
        ws.event(
            "restore.completed",
            &s.identity,
            report.collection_id.as_deref().unwrap_or("-"),
            &report.outcome,
            json!({"objects": report.objects_restored}),
        )?;
        Ok(report)
    })
    .await
}

async fn export(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("collection.export"), move |ws, s, _| {
        let request: ExportBody = body(&bytes)?;
        admin::require_audit_reader(ws, &s.identity)?;
        let dir = output_folder(&request.path)?;
        four_eve_storage::release::export_collection(ws, &c, &dir, request.label.as_deref()).map_err(|(e, _)| e)
    })
    .await
}

#[derive(Deserialize)]
struct ItemsQuery {
    state: Option<String>,
    limit: Option<usize>,
}

async fn items(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, Query(q): Query<ItemsQuery>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| {
        let col = admin::require_staff(ws, &s.identity, &c)?;
        let wanted: Vec<String> = q.state.as_deref().unwrap_or("staged,held").split(',').filter(|x| !x.is_empty()).map(str::to_owned).collect();
        let states: Vec<&str> = wanted.iter().map(String::as_str).collect();
        let all = four_eve_storage::review::review_list(ws, &col.slug, &states)?;
        let limit = q.limit.unwrap_or(200).min(1000);
        Ok(json!({"collection": col.slug, "states": wanted, "total": all.len(), "items": all.into_iter().take(limit).collect::<Vec<_>>()}))
    })
    .await
}

#[derive(Deserialize)]
struct DecisionBody {
    decision: four_eve_storage::review::Decision,
    reason: String,
}

async fn item_decision(State(state): State<Shared>, headers: HeaderMap, AxPath(item): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("review.decision"), move |ws, s, _| {
        let request: DecisionBody = body(&bytes)?;
        four_eve_storage::review::decide(ws, &item, request.decision, &s.identity, &request.reason)
    })
    .await
}

#[derive(Deserialize)]
struct ImportBody {
    path: String,
}

async fn import(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("import.stage"), move |ws, s, _| {
        let request: ImportBody = body(&bytes)?;
        let dir = PathBuf::from(request.path.trim());
        if !dir.is_absolute() {
            return Err(Error::new(Code::Usage, "give the absolute path of a folder on this machine that holds 4eve-import.json and its files"));
        }
        four_eve_storage::import::import_directory(ws, &dir, &c, &s.identity, &four_eve_storage::import::ImportLimits::default())
    })
    .await
}

async fn release_preview(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| four_eve_storage::release::preview_release(ws, &c, &s.identity, &recovery_kit())).await
}

/// After a publication, serve the new release at once (a failure is reported, not fatal).
fn with_served_release(mut out: Value, state: &Shared, slug: &str) -> Value {
    if let Some(o) = out.as_object_mut() {
        match reload_collection(state, slug) {
            Ok(sequence) => o.insert("served_release".into(), json!(sequence)),
            Err(e) => o.insert("reload_error".into(), json!(e.message)),
        };
    }
    out
}

async fn release_create(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>) -> Response {
    act(state, headers, Access::Critical("release.create"), move |ws, s, st| {
        Ok(match four_eve_storage::release::create_release(ws, &c, &s.identity, &recovery_kit())? {
            ReleaseOutcome::Published(summary) => {
                let slug = summary.collection.clone();
                with_served_release(json!({"outcome": "published", "release": summary}), st, &slug)
            }
            ReleaseOutcome::Proposed(proposal) => json!({"outcome": "proposed", "proposal": proposal}),
        })
    })
    .await
}

/// Proposals a person may act on: of collections they curate, or that name them as an
/// incoming custodian.
fn may_see_proposal(ws: &Workspace, identity: &str, p: &four_eve_storage::proposals::ProposalView) -> bool {
    let named = p.requirement.custodians.iter().chain(p.requirement.next_custodians.iter().flatten()).any(|c| c == identity);
    named || four_eve_storage::identity::load_collection(ws, &p.collection).is_ok_and(|c| c.curators.iter().any(|n| n == identity))
}

#[derive(Deserialize)]
struct ProposalsQuery {
    state: Option<String>,
}

async fn proposals(State(state): State<Shared>, headers: HeaderMap, Query(q): Query<ProposalsQuery>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| {
        let wanted: Vec<String> = q.state.as_deref().unwrap_or("open").split(',').filter(|x| !x.is_empty()).map(str::to_owned).collect();
        let states: Vec<&str> = wanted.iter().map(String::as_str).collect();
        let list = four_eve_storage::proposals::list(ws, None, &states)?;
        Ok(json!({"proposals": list.into_iter().filter(|p| may_see_proposal(ws, &s.identity, p)).collect::<Vec<_>>()}))
    })
    .await
}

fn visible_proposal(ws: &Workspace, identity: &str, id: &str) -> Result<four_eve_storage::proposals::ProposalView> {
    let p = four_eve_storage::proposals::load(ws, id)?;
    if !may_see_proposal(ws, identity, &p) {
        return Err(Error::new(Code::ProposalNotFound, format!("no proposal {id} for {identity}")));
    }
    Ok(p)
}

async fn proposal(State(state): State<Shared>, headers: HeaderMap, AxPath(id): AxPath<String>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| visible_proposal(ws, &s.identity, &id)).await
}

async fn proposal_sign(State(state): State<Shared>, headers: HeaderMap, AxPath(id): AxPath<String>) -> Response {
    act(state, headers, Access::Critical("proposal.sign"), move |ws, s, st| {
        visible_proposal(ws, &s.identity, &id)?;
        let outcome = four_eve_storage::proposals::sign(ws, &id, &s.identity, &recovery_kit())?;
        let out = serde_json::to_value(&outcome).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
        Ok(match &outcome.release {
            Some(release) => with_served_release(out, st, &release.collection),
            None => out,
        })
    })
    .await
}

#[derive(Deserialize)]
struct ReasonBody {
    reason: String,
}

async fn proposal_discard(State(state): State<Shared>, headers: HeaderMap, AxPath(id): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Critical("proposal.discard"), move |ws, s, _| {
        let request: ReasonBody = body(&bytes)?;
        visible_proposal(ws, &s.identity, &id)?;
        four_eve_storage::proposals::discard(ws, &id, &s.identity, &request.reason)
    })
    .await
}

#[derive(Deserialize)]
struct CasesQuery {
    state: Option<String>,
}

async fn cases(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>, Query(q): Query<CasesQuery>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| {
        let col = admin::require_staff(ws, &s.identity, &c)?;
        let states: Vec<String> = q.state.as_deref().unwrap_or("open,appealed").split(',').filter(|x| !x.is_empty()).map(str::to_owned).collect();
        Ok(json!({"collection": col.slug, "cases": four_eve_storage::cases::list_cases(ws, &col.slug, &states)?}))
    })
    .await
}

fn staff_case(ws: &Workspace, identity: &str, id: &str) -> Result<four_eve_storage::cases::CaseView> {
    let case = four_eve_storage::cases::load_case(ws, id)?;
    admin::require_staff(ws, identity, &case.collection)?;
    Ok(case)
}

async fn case(State(state): State<Shared>, headers: HeaderMap, AxPath(id): AxPath<String>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| staff_case(ws, &s.identity, &id)).await
}

#[derive(Deserialize)]
struct CaseDecisionBody {
    outcome: String,
    #[serde(default = "no_action")]
    action: String,
    reason: String,
    note: Option<String>,
    field: Option<String>,
    value: Option<String>,
    summary: Option<String>,
}

fn no_action() -> String {
    "none".into()
}

async fn case_decision(State(state): State<Shared>, headers: HeaderMap, AxPath(id): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Critical("case.decide"), move |ws, s, _| {
        let r: CaseDecisionBody = body(&bytes)?;
        staff_case(ws, &s.identity, &id)?;
        let d = four_eve_storage::cases::Decide {
            outcome: &r.outcome,
            action: &r.action,
            reason: &r.reason,
            note: r.note.as_deref(),
            field: r.field.as_deref(),
            value: r.value.as_deref(),
            summary: r.summary.as_deref(),
        };
        four_eve_storage::cases::decide_case(ws, &id, &d, &s.identity)
    })
    .await
}

#[derive(Deserialize)]
struct WithdrawBody {
    reason_code: String,
}

async fn withdraw(State(state): State<Shared>, headers: HeaderMap, AxPath(edition): AxPath<String>, bytes: Bytes) -> Response {
    act(state, headers, Access::Critical("edition.withdraw"), move |ws, s, _| {
        let r: WithdrawBody = body(&bytes)?;
        four_eve_storage::review::withdraw(ws, &edition, &r.reason_code, &s.identity)?;
        Ok(json!({"edition_id": edition, "state": "withdrawn", "reason_code": r.reason_code, "note": "Serving stopped now; the next release publishes the withdrawal."}))
    })
    .await
}

async fn custody(State(state): State<Shared>, headers: HeaderMap) -> Response {
    act(state, headers, Access::Read, |ws, s, _| {
        admin::require_audit_reader(ws, &s.identity)?;
        four_eve_storage::custody::custody_status(ws, four_eve_storage::policy::verification_window(ws)?)
    })
    .await
}

fn repair_options() -> four_eve_storage::custody::RepairOptions<'static> {
    four_eve_storage::custody::RepairOptions { sources: &[], space: &FsSpaceProbe, include_withdrawn: false }
}

async fn repair_plan(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| {
        admin::require_audit_reader(ws, &s.identity)?;
        four_eve_storage::custody::plan_repair(ws, &c, &repair_options())
    })
    .await
}

async fn repair_run(State(state): State<Shared>, headers: HeaderMap, AxPath(c): AxPath<String>) -> Response {
    act(state, headers, Access::Write("repair.run"), move |ws, s, _| four_eve_storage::custody::run_repair(ws, &c, &s.identity, &repair_options())).await
}

/// Where the copies of every collection this node holds are, their status against the copy
/// targets and the order of repairs, with this node's card and its pinned peers.
fn placement_json(ws: &Workspace) -> Result<Value> {
    let (collections, plan) = four_eve_storage::placement::status_and_plan(ws)?;
    let mut out = json!({"peers": four_eve_storage::placement::list_peers(ws)?, "collections": collections, "plan": plan});
    if let Ok(signed) = four_eve_storage::placement::card(ws) {
        out["node"] = json!(signed.card);
    }
    Ok(out)
}

async fn placement(State(state): State<Shared>, headers: HeaderMap) -> Response {
    act(state, headers, Access::Read, |ws, s, _| {
        admin::require_audit_reader(ws, &s.identity)?;
        placement_json(ws)
    })
    .await
}

/// Objects read in full from each peer per collection, as `placement check` does by default.
const PLACEMENT_SAMPLE: usize = 4;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct PlacementCheckBody {
    #[serde(default)]
    full: bool,
    collection: Option<String>,
}

async fn placement_check(State(state): State<Shared>, headers: HeaderMap, bytes: Bytes) -> Response {
    act(state, headers, Access::Write("placement.check"), move |ws, s, _| {
        admin::require_audit_reader(ws, &s.identity)?;
        let request: PlacementCheckBody = if bytes.is_empty() { PlacementCheckBody::default() } else { body(&bytes)? };
        let peers = crate::node_cmds::HttpPeers::new();
        let checks = four_eve_storage::placement::check(ws, &peers, PLACEMENT_SAMPLE, request.full, request.collection.as_deref())?;
        let mut out = placement_json(ws)?;
        out["checks"] = json!(checks);
        Ok(out)
    })
    .await
}

#[derive(Deserialize)]
struct EventsQuery {
    limit: Option<usize>,
}

async fn events(State(state): State<Shared>, headers: HeaderMap, Query(q): Query<EventsQuery>) -> Response {
    act(state, headers, Access::Read, move |ws, s, _| {
        admin::require_audit_reader(ws, &s.identity)?;
        Ok(json!({"events": ws.events(q.limit.unwrap_or(100).min(1000))?}))
    })
    .await
}

pub fn router(state: Shared) -> Router<Shared> {
    Router::new()
        .route("/session", get(session_get).post(session_start).delete(session_end))
        .route("/session/confirm", post(session_confirm))
        .route("/overview", get(overview))
        .route("/collections/{c}/items", get(items))
        .route("/collections/{c}/imports", post(import))
        .route("/collections/{c}/release-preview", get(release_preview))
        .route("/collections/{c}/releases", post(release_create))
        .route("/collections/{c}/cases", get(cases))
        .route("/collections/{c}/repair-plan", get(repair_plan))
        .route("/collections/{c}/repairs", post(repair_run))
        .route("/collections/{c}/policy", get(policy_get).put(policy_put))
        .route("/collections/{c}/policy/draft", axum::routing::delete(policy_discard))
        .route("/collections/{c}/reviewers", axum::routing::put(reviewers_put))
        .route("/collections/{c}/custodians", get(custodians).post(custodians_change))
        .route("/collections/{c}/handoff", post(handoff))
        .route("/collections/{c}/revocations", post(revoke))
        .route("/collections/{c}/delegations", post(delegate))
        .route("/collections/{c}/delegations/{publisher}/revoke", post(undelegate))
        .route("/collections/{c}/trust-exports", post(trust_export))
        .route("/collections/{c}/exports", post(export))
        .route("/media", get(media_list))
        .route("/media/{id}/verify", post(media_verify))
        .route("/media/{id}/lost", post(media_lost))
        .route("/restore/trust", post(restore_trust))
        .route("/restore/audit", post(restore_audit))
        .route("/restore", post(restore_run))
        .route("/items/{id}/comparison", get(comparison))
        .route("/items/{id}/group", post(group))
        .route("/items/{id}/ungroup", post(ungroup))
        .route("/items/{id}/decision", post(item_decision))
        .route("/proposals", get(proposals))
        .route("/proposals/{id}", get(proposal))
        .route("/proposals/{id}/sign", post(proposal_sign))
        .route("/proposals/{id}/discard", post(proposal_discard))
        .route("/cases/{id}", get(case))
        .route("/cases/{id}/decision", post(case_decision))
        .route("/editions/{id}/withdraw", post(withdraw))
        .route("/custody", get(custody))
        .route("/placement", get(placement))
        .route("/placement/check", post(placement_check))
        .route("/events", get(events))
        .route("/{*rest}", any(|| async { problem(StatusCode::NOT_FOUND, "NOT_FOUND", "unknown curator workspace route") }))
        .layer(middleware::from_fn_with_state(state, admin_guard))
}

/// `4eve admin code|sessions|end`.
pub fn command(root: Option<&Path>, cmd: &AdminCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        AdminCmd::Code { actor } => {
            let code = admin::issue_code(&mut ws, actor)?;
            out.emit(&code, || {
                format!(
                    "One-time code for {} ({}):\n\n    {}\n\nValid until {}, once.\n{}",
                    code.identity,
                    code.roles.join(", "),
                    code.code,
                    code.expires,
                    code.next_step
                )
            });
        }
        AdminCmd::Sessions => {
            let sessions = admin::list_sessions(&ws)?;
            out.emit(&sessions, || {
                if sessions.is_empty() {
                    return "No curator workspace sessions are open.".into();
                }
                sessions
                    .iter()
                    .map(|s| format!("{}  {}  since {}, last used {}, ends by {}", s.session_id, s.identity, s.created, s.last_seen, s.expires))
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        AdminCmd::End { session, identity, all } => {
            if session.is_none() && identity.is_none() && !all {
                return Err(Error::new(Code::Usage, "choose --session <id>, --identity <name> or --all"));
            }
            let ended = admin::end_sessions(&mut ws, session.as_deref(), identity.as_deref())?;
            out.emit(&ended, || format!("Ended {} session(s); withdrew {} unused code(s).", ended.ended, ended.codes_withdrawn));
        }
    }
    Ok(exit::OK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_direct_requests_from_this_machine_reach_the_workspace() {
        let none = HeaderMap::new();
        let at = |s: &str| Some(s.parse::<SocketAddr>().expect("address"));
        assert!(direct_from_this_machine(at("127.0.0.1:50000"), &none));
        assert!(direct_from_this_machine(at("[::1]:50000"), &none));
        assert!(direct_from_this_machine(at("[::ffff:127.0.0.1]:50000"), &none), "IPv4 loopback on a dual-stack listener");
        assert!(!direct_from_this_machine(at("192.168.1.20:50000"), &none), "another computer on the network");
        assert!(!direct_from_this_machine(at("[::ffff:192.168.1.20]:50000"), &none));
        assert!(!direct_from_this_machine(at("[fe80::1]:50000"), &none));
        assert!(!direct_from_this_machine(None, &none), "an unknown peer is not trusted");
        for name in FORWARDING_HEADERS {
            let mut relayed = HeaderMap::new();
            relayed.insert(name, HeaderValue::from_static("203.0.113.9"));
            assert!(!direct_from_this_machine(at("127.0.0.1:50000"), &relayed), "a local proxy relaying someone else ({name})");
        }
    }
}
