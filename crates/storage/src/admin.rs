//! Curator workspace sessions for the node's loopback administration API (docs/CURATOR.md,
//! web curator workspace).
//!
//! * Signing in needs a one-time code that `4eve admin code --as <identity>` issues on the
//!   machine that holds the workspace: proof of local access, the same trust the CLI's `--as`
//!   relies on. Codes expire after [`CODE_TTL_MINUTES`] and work once.
//! * A session lasts at most [`SESSION_MAX_HOURS`] and ends after [`SESSION_IDLE_MINUTES`]
//!   without use. Its secret token travels only in an HttpOnly, SameSite=Strict cookie; every
//!   write also carries the session's anti-forgery token in a header.
//! * Critical actions (signing, withdrawals, case decisions) need a recent confirmation: a fresh
//!   one-time code within the node's confirmation window.
//!
//! Codes and session tokens are stored as SHA-256 digests only. Sign-ins, confirmations,
//! failures and sign-outs are audit events; no secret ever is.

use crate::identity::{CollectionRow, Identity, list_collections, load_collection, load_identity};
use crate::workspace::{Workspace, sql};
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::ids::{base32, prefix, random_bytes, random_id};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub const CODE_TTL_MINUTES: i64 = 10;
pub const SESSION_IDLE_MINUTES: i64 = 30;
pub const SESSION_MAX_HOURS: i64 = 8;
/// Default confirmation window for critical actions; `serve --admin-confirm-window` changes it.
pub const CONFIRMATION_SECONDS: i64 = 300;

fn digest(secret: &str) -> String {
    Sha256Digest::of_bytes(secret.as_bytes()).hex().to_owned()
}

/// Codes are typed by people: case, spaces and dashes do not matter.
fn normalize_code(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

fn minutes(n: i64) -> i64 {
    n * 60
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssuedCode {
    /// Shown once; only its digest is stored.
    pub code: String,
    pub identity: String,
    pub roles: Vec<String>,
    pub expires: String,
    pub next_step: String,
}

/// Issue a one-time code for `identity` (sign-in or confirmation of a critical action).
pub fn issue_code(ws: &mut Workspace, identity: &str) -> Result<IssuedCode> {
    let who = load_identity(ws, identity)?;
    if who.roles.is_empty() {
        return Err(Error::new(Code::RoleRequired, format!("{identity} holds no role in this workspace")));
    }
    let now = ws.now()?;
    let raw = base32(&random_bytes(10)?);
    let expires = Timestamp(now.0 + minutes(CODE_TTL_MINUTES));
    ws.db
        .execute(
            "INSERT INTO admin_codes(code_sha256, identity, created, expires, used) VALUES (?1, ?2, ?3, ?4, NULL)",
            params![digest(&raw), who.name, now.format(), expires.format()],
        )
        .map_err(sql)?;
    ws.event("admin.code.issued", &who.name, &who.name, "ok", serde_json::json!({"expires": expires.format()}))?;
    let shown = raw.to_ascii_uppercase();
    let code = format!("{}-{}-{}-{}", &shown[0..4], &shown[4..8], &shown[8..12], &shown[12..16]);
    Ok(IssuedCode {
        code,
        identity: who.name,
        roles: who.roles,
        expires: expires.format(),
        next_step: format!(
            "Enter the code in the curator workspace of a node started with `4eve serve --admin` on this workspace (it works once, until {}).",
            expires.format()
        ),
    })
}

/// Consume a code issued for `expected` (any identity when `None`); returns the identity.
fn consume_code(ws: &mut Workspace, code: &str, expected: Option<&str>) -> Result<Identity> {
    let now = ws.now()?;
    let normalized = normalize_code(code);
    let row: Option<(String, String, Option<String>)> = ws
        .db
        .query_row("SELECT identity, expires, used FROM admin_codes WHERE code_sha256 = ?1", params![digest(&normalized)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(sql)?;
    let invalid = |ws: &mut Workspace, why: &str| -> Result<Identity> {
        ws.event("admin.code.refused", "-", "-", "denied", serde_json::json!({"reason": why}))?;
        Err(Error::new(
            Code::AdminCodeInvalid,
            "the one-time code is unknown, already used, expired or issued for another identity; issue a new one with `4eve admin code --as <identity>`",
        ))
    };
    let Some((identity, expires, used)) = row else { return invalid(ws, "unknown") };
    if used.is_some() {
        return invalid(ws, "used");
    }
    if Timestamp::parse(&expires)?.0 <= now.0 {
        return invalid(ws, "expired");
    }
    // Any presentation spends a live code: one typed into another identity's session has been
    // disclosed there and must not remain usable for signing in.
    ws.db.execute("UPDATE admin_codes SET used = ?1 WHERE code_sha256 = ?2", params![now.format(), digest(&normalized)]).map_err(sql)?;
    if expected.is_some_and(|e| e != identity) {
        return invalid(ws, "other-identity");
    }
    load_identity(ws, &identity)
}

/// A signed-in session as the node sees it. `token` is set only when the session starts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionView {
    pub session_id: String,
    pub identity: String,
    pub roles: Vec<String>,
    /// Anti-forgery token: sent back by the curator interface in a header on every write.
    pub csrf: String,
    pub created: String,
    pub expires: String,
    pub idle_expires: String,
    pub confirmed: String,
    #[serde(skip)]
    pub token: Option<String>,
}

impl SessionView {
    /// Whether a critical action is allowed without a new code at `now`.
    pub fn recently_confirmed(&self, now: Timestamp, window_seconds: i64) -> bool {
        Timestamp::parse(&self.confirmed).is_ok_and(|c| window_seconds > 0 && now.0 - c.0 <= window_seconds)
    }
}

type SessionRow = (String, String, String, String, String, String, String);

fn view(ws: &Workspace, row: SessionRow, token: Option<String>) -> Result<SessionView> {
    let (session_id, identity, csrf, created, last_seen, confirmed, expires) = row;
    let roles = load_identity(ws, &identity).map(|i| i.roles).unwrap_or_default();
    let idle = Timestamp(Timestamp::parse(&last_seen)?.0 + minutes(SESSION_IDLE_MINUTES));
    let hard = Timestamp::parse(&expires)?;
    Ok(SessionView { session_id, identity, roles, csrf, created, expires, idle_expires: Timestamp(idle.0.min(hard.0)).format(), confirmed, token })
}

/// Start a session with a one-time code.
pub fn sign_in(ws: &mut Workspace, code: &str) -> Result<SessionView> {
    let identity = consume_code(ws, code, None)?;
    let now = ws.now()?;
    let token = base32(&random_bytes(32)?);
    let csrf = base32(&random_bytes(32)?);
    let session_id = random_id(prefix::SESSION)?;
    let expires = Timestamp(now.0 + SESSION_MAX_HOURS * 3600);
    ws.db
        .execute(
            "INSERT INTO admin_sessions(session_id, token_sha256, identity, csrf, created, last_seen, confirmed, expires, ended, end_reason) VALUES (?1,?2,?3,?4,?5,?5,?5,?6,NULL,NULL)",
            params![session_id, digest(&token), identity.name, csrf, now.format(), expires.format()],
        )
        .map_err(sql)?;
    ws.event("admin.sign-in", &identity.name, &session_id, "ok", serde_json::json!({"expires": expires.format()}))?;
    let row = (session_id, identity.name, csrf, now.format(), now.format(), now.format(), expires.format());
    view(ws, row, Some(token))
}

fn end(ws: &mut Workspace, session_id: &str, reason: &str) -> Result<()> {
    let now = ws.now()?;
    ws.db
        .execute("UPDATE admin_sessions SET ended = ?1, end_reason = ?2 WHERE session_id = ?3 AND ended IS NULL", params![now.format(), reason, session_id])
        .map_err(sql)?;
    Ok(())
}

/// The live session for a cookie token, refreshing its idle timer. Expired sessions end here.
pub fn session(ws: &mut Workspace, token: &str) -> Result<SessionView> {
    let now = ws.now()?;
    let row: Option<SessionRow> = ws
        .db
        .query_row(
            "SELECT session_id, identity, csrf, created, last_seen, confirmed, expires FROM admin_sessions WHERE token_sha256 = ?1 AND ended IS NULL",
            params![digest(token)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )
        .optional()
        .map_err(sql)?;
    let Some(row) = row else {
        return Err(Error::new(Code::AdminSessionExpired, "no active session; sign in again"));
    };
    let current = view(ws, row.clone(), None)?;
    let reason = if Timestamp::parse(&current.expires)?.0 <= now.0 {
        Some("expired")
    } else if Timestamp::parse(&current.idle_expires)?.0 <= now.0 {
        Some("idle")
    } else if load_identity(ws, &current.identity).map_or(true, |i| i.roles.is_empty()) {
        Some("identity-removed")
    } else {
        None
    };
    if let Some(reason) = reason {
        end(ws, &current.session_id, reason)?;
        ws.event("admin.session.ended", &current.identity, &current.session_id, reason, serde_json::json!({}))?;
        return Err(Error::new(Code::AdminSessionExpired, format!("the session ended ({reason}); sign in again")));
    }
    ws.db.execute("UPDATE admin_sessions SET last_seen = ?1 WHERE session_id = ?2", params![now.format(), current.session_id]).map_err(sql)?;
    let (session_id, identity, csrf, created, _, confirmed, expires) = row;
    view(ws, (session_id, identity, csrf, created, now.format(), confirmed, expires), None)
}

/// Confirm a critical action with a fresh code issued for the session's own identity.
pub fn confirm(ws: &mut Workspace, session: &SessionView, code: &str) -> Result<SessionView> {
    consume_code(ws, code, Some(&session.identity))?;
    let now = ws.now()?;
    ws.db.execute("UPDATE admin_sessions SET confirmed = ?1 WHERE session_id = ?2", params![now.format(), session.session_id]).map_err(sql)?;
    ws.event("admin.confirmed", &session.identity, &session.session_id, "ok", serde_json::json!({}))?;
    Ok(SessionView { confirmed: now.format(), ..session.clone() })
}

pub fn sign_out(ws: &mut Workspace, session: &SessionView) -> Result<()> {
    end(ws, &session.session_id, "signed-out")?;
    ws.event("admin.sign-out", &session.identity, &session.session_id, "ok", serde_json::json!({}))?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSummary {
    pub session_id: String,
    pub identity: String,
    pub created: String,
    pub last_seen: String,
    pub expires: String,
}

/// Sessions that have not ended (some may have expired without being used since).
pub fn list_sessions(ws: &Workspace) -> Result<Vec<SessionSummary>> {
    let mut stmt =
        ws.db.prepare("SELECT session_id, identity, created, last_seen, expires FROM admin_sessions WHERE ended IS NULL ORDER BY created").map_err(sql)?;
    let rows = stmt
        .query_map([], |r| Ok(SessionSummary { session_id: r.get(0)?, identity: r.get(1)?, created: r.get(2)?, last_seen: r.get(3)?, expires: r.get(4)? }))
        .map_err(sql)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)
}

/// What `end_sessions` stopped.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ended {
    pub ended: usize,
    /// Unused one-time codes withdrawn as well (when ending by identity or all sessions), so a
    /// disclosed code cannot start a new session.
    pub codes_withdrawn: usize,
}

/// End sessions on this machine's authority (a lost device, a departing curator, a disclosed
/// code): one session, every session and unused code of an identity, or all of them.
pub fn end_sessions(ws: &mut Workspace, session_id: Option<&str>, identity: Option<&str>) -> Result<Ended> {
    let targets: Vec<SessionSummary> =
        list_sessions(ws)?.into_iter().filter(|s| session_id.is_none_or(|id| s.session_id == id) && identity.is_none_or(|i| s.identity == i)).collect();
    for s in &targets {
        end(ws, &s.session_id, "ended-by-operator")?;
    }
    let now = ws.now()?.format();
    let codes_withdrawn = match (session_id, identity) {
        (Some(_), _) => 0,
        (None, Some(i)) => ws.db.execute("UPDATE admin_codes SET used = ?1 WHERE used IS NULL AND identity = ?2", params![now, i]).map_err(sql)?,
        (None, None) => ws.db.execute("UPDATE admin_codes SET used = ?1 WHERE used IS NULL", params![now]).map_err(sql)?,
    };
    ws.event(
        "admin.sessions.ended",
        "-",
        session_id.or(identity).unwrap_or("all"),
        "ok",
        serde_json::json!({"count": targets.len(), "codes_withdrawn": codes_withdrawn}),
    )?;
    Ok(Ended { ended: targets.len(), codes_withdrawn })
}

/// Curators and assigned rights reviewers of a collection see its review queue and cases.
pub fn require_staff(ws: &Workspace, identity: &str, collection: &str) -> Result<CollectionRow> {
    let col = load_collection(ws, collection)?;
    let who = load_identity(ws, identity)?;
    if relation(&col, &who).is_empty() {
        return Err(Error::new(Code::RoleRequired, format!("{identity} is not a curator or an assigned rights reviewer of {}", col.slug)));
    }
    Ok(col)
}

/// How an identity relates to a collection: `curator` and/or `reviewer`.
fn relation(col: &CollectionRow, who: &Identity) -> Vec<&'static str> {
    let holds = |role: &str| who.roles.iter().any(|r| r == role);
    let mut out = Vec::new();
    if col.curators.iter().any(|c| c == &who.name) {
        out.push("curator");
    }
    if holds("rights-reviewer") && (col.reviewers.is_empty() || col.reviewers.iter().any(|r| r == &who.name)) {
        out.push("reviewer");
    }
    out
}

/// The audit log is for workspace staff: curators, rights reviewers, operators and auditors.
pub fn require_audit_reader(ws: &Workspace, identity: &str) -> Result<()> {
    let who = load_identity(ws, identity)?;
    if who.roles.iter().any(|r| ["curator", "rights-reviewer", "operator", "auditor"].contains(&r.as_str())) {
        Ok(())
    } else {
        Err(Error::new(Code::RoleRequired, format!("{identity} needs the curator, rights-reviewer, operator or auditor role to read the audit log")))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatestRelease {
    pub sequence: u64,
    pub created: String,
    pub signer: String,
}

/// One collection on the curator workspace's front page: exact counts, no charts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionOverview {
    pub slug: String,
    pub collection_id: String,
    pub title: String,
    pub demo: bool,
    pub threshold: u32,
    pub curators: Vec<String>,
    pub reviewers: Vec<String>,
    /// The signed-in identity's relation: `curator`, `reviewer`; empty when it has none.
    pub relation: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_release: Option<LatestRelease>,
    /// Items by review state (staged, held, approved, rejected, published, withdrawn).
    pub items: std::collections::BTreeMap<String, u64>,
    pub open_cases: u64,
    pub open_proposals: u64,
    /// Withdrawals and case restrictions already in force but not yet in a signed release.
    pub unpublished_restrictions: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Overview {
    pub identity: String,
    pub roles: Vec<String>,
    pub collections: Vec<CollectionOverview>,
}

fn count(ws: &Workspace, sql_text: &str, slug: &str) -> Result<u64> {
    ws.db.query_row(sql_text, params![slug], |r| r.get::<_, i64>(0)).map(|n| n as u64).map_err(sql)
}

/// Every collection of the workspace with the counts a curator acts on. Queues and cases are
/// only readable by the collection's staff; these aggregates are visible to any signed-in role.
pub fn overview(ws: &Workspace, identity: &str) -> Result<Overview> {
    let who = load_identity(ws, identity)?;
    let mut collections = Vec::new();
    for col in list_collections(ws)? {
        let mut items = std::collections::BTreeMap::new();
        let mut stmt = ws.db.prepare("SELECT state, count(*) FROM items WHERE collection = ?1 GROUP BY state").map_err(sql)?;
        for row in stmt.query_map(params![col.slug], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(sql)? {
            let (state, n) = row.map_err(sql)?;
            items.insert(state, n as u64);
        }
        drop(stmt);
        let latest_release = ws
            .db
            .query_row("SELECT sequence, created, signer FROM releases WHERE collection = ?1 ORDER BY sequence DESC LIMIT 1", params![col.slug], |r| {
                Ok(LatestRelease { sequence: r.get::<_, i64>(0)? as u64, created: r.get(1)?, signer: r.get(2)? })
            })
            .optional()
            .map_err(sql)?;
        collections.push(CollectionOverview {
            relation: relation(&col, &who).into_iter().map(str::to_owned).collect(),
            open_cases: count(ws, "SELECT count(*) FROM cases WHERE collection = ?1 AND state IN ('open', 'appealed')", &col.slug)?,
            open_proposals: count(ws, "SELECT count(*) FROM proposals WHERE collection = ?1 AND state = 'open'", &col.slug)?,
            unpublished_restrictions: crate::cases::unpublished_restrictions(ws, &col.slug)?.len() as u64,
            slug: col.slug,
            collection_id: col.collection_id,
            title: col.title,
            demo: col.demo,
            threshold: col.threshold,
            curators: col.curators,
            reviewers: col.reviewers,
            latest_release,
            items,
        });
    }
    Ok(Overview { identity: who.name, roles: who.roles, collections })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::create_identity;
    use crate::workspace::Deployment;
    use four_eve_core::clock::FixedClock;

    const T0: i64 = 1_790_000_000;

    fn at(root: &std::path::Path, t: i64) -> Workspace {
        Workspace::open_with_clock(root, Box::new(FixedClock(Some(Timestamp(t))))).expect("open")
    }

    #[test]
    fn codes_work_once_and_sessions_expire_when_idle_or_old() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("ws");
        let mut ws = Workspace::init(&root, Deployment::Demo, Box::new(FixedClock(Some(Timestamp(T0))))).expect("init");
        create_identity(&mut ws, "ana", &["curator".into()]).expect("identity");
        create_identity(&mut ws, "bob", &["rights-reviewer".into()]).expect("identity");
        assert_eq!(issue_code(&mut ws, "nobody").map_err(|e| e.code).err(), Some(Code::IdentityNotFound));

        let code = issue_code(&mut ws, "ana").expect("code");
        assert_eq!(code.code.len(), 19, "XXXX-XXXX-XXXX-XXXX: {}", code.code);
        let stored: String = ws.db.query_row("SELECT code_sha256 FROM admin_codes", [], |r| r.get(0)).expect("row");
        assert!(!stored.contains(&normalize_code(&code.code)), "only the digest is stored");
        let typed = code.code.to_ascii_lowercase().replace('-', " ");
        let first = sign_in(&mut ws, &typed).expect("sign in with a code typed in lower case with spaces");
        assert_eq!((first.identity.as_str(), first.token.is_some()), ("ana", true));
        assert_eq!(sign_in(&mut ws, &code.code).map_err(|e| e.code).err(), Some(Code::AdminCodeInvalid), "a code works once");
        let token = first.token.clone().expect("token");

        // Idle timeout: 29 minutes keeps the session alive and refreshes it; 31 more end it.
        let mut later = at(&root, T0 + 29 * 60);
        let alive = session(&mut later, &token).expect("alive");
        assert!(alive.recently_confirmed(Timestamp(T0 + 4 * 60), CONFIRMATION_SECONDS));
        assert!(!alive.recently_confirmed(Timestamp(T0 + 29 * 60), CONFIRMATION_SECONDS), "critical actions need a new code");
        assert!(!alive.recently_confirmed(Timestamp(T0), 0), "a window of 0 confirms every critical action");
        let mut idle = at(&root, T0 + 29 * 60 + 31 * 60);
        assert_eq!(session(&mut idle, &token).map_err(|e| e.code).err(), Some(Code::AdminSessionExpired));
        assert_eq!(session(&mut idle, &token).map_err(|e| e.code).err(), Some(Code::AdminSessionExpired), "an ended session stays ended");

        // Confirmation: only a fresh code of the same identity; expired codes are refused.
        let mut ws = at(&root, T0 + 3600);
        let code2 = issue_code(&mut ws, "ana").expect("code").code;
        let s2 = sign_in(&mut ws, &code2).expect("sign in");
        let bob_code = issue_code(&mut ws, "bob").expect("code");
        assert_eq!(confirm(&mut ws, &s2, &bob_code.code).map_err(|e| e.code).err(), Some(Code::AdminCodeInvalid));
        assert_eq!(sign_in(&mut ws, &bob_code.code).map_err(|e| e.code).err(), Some(Code::AdminCodeInvalid), "a code shown to another session is spent");
        let stale = issue_code(&mut ws, "ana").expect("code");
        let mut late = at(&root, T0 + 3600 + 11 * 60);
        assert_eq!(confirm(&mut late, &s2, &stale.code).map_err(|e| e.code).err(), Some(Code::AdminCodeInvalid), "codes expire after 10 minutes");
        let fresh = issue_code(&mut late, "ana").expect("code");
        let confirmed = confirm(&mut late, &s2, &fresh.code).expect("confirm");
        assert!(confirmed.recently_confirmed(Timestamp(T0 + 3600 + 12 * 60), CONFIRMATION_SECONDS));

        // Absolute limit: a session used every few minutes still ends after 8 hours.
        let token2 = s2.token.clone().expect("token");
        for step in 1..=16 {
            let mut ws = at(&root, T0 + 3600 + step * 25 * 60);
            assert!(session(&mut ws, &token2).is_ok(), "step {step}");
        }
        let mut old = at(&root, T0 + 3600 + 8 * 3600 + 60);
        assert_eq!(session(&mut old, &token2).map_err(|e| e.code).err(), Some(Code::AdminSessionExpired));

        // Sign-out and operator-ended sessions.
        let mut ws = at(&root, T0 + 20 * 3600);
        let code3 = issue_code(&mut ws, "bob").expect("code").code;
        let s3 = sign_in(&mut ws, &code3).expect("sign in");
        let code4 = issue_code(&mut ws, "ana").expect("code").code;
        let s4 = sign_in(&mut ws, &code4).expect("sign in");
        sign_out(&mut ws, &s3).expect("sign out");
        assert!(session(&mut ws, s3.token.as_deref().expect("token")).is_err());
        assert_eq!(end_sessions(&mut ws, None, Some("ana")).expect("end").ended, 1);
        assert!(session(&mut ws, s4.token.as_deref().expect("token")).is_err());
        let events = ws.events(200).expect("events");
        let text = serde_json::to_string(&events).expect("json");
        assert!(text.contains("admin.sign-in") && text.contains("admin.code.refused") && text.contains("admin.sign-out"));
        assert!(!text.contains(&normalize_code(&fresh.code)) && !text.contains(&token2), "no secret reaches the audit log");
    }
}
