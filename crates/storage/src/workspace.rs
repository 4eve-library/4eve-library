//! Workspace layout, configuration, node state database and audit events.

use four_eve_core::clock::{Clock, ClockReading, MonotonicGuard, SystemClock, Timestamp};
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::fsutil::write_new;
use four_eve_core::ids::{prefix, random_id};
use four_eve_core::strict_json::{self, Limits};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

pub const WORKSPACE_FILE: &str = "4eve-workspace.json";
pub const WORKSPACE_SCHEMA: &str = "4eve.workspace/1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Deployment {
    /// Isolated demonstration state; test identities allowed; clearly labeled.
    Demo,
    /// Real collections; known test keys are refused.
    Production,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    pub schema: String,
    pub workspace_id: String,
    pub created: Timestamp,
    pub deployment: Deployment,
    /// `offline`: no network features are enabled. Networking is always opt-in.
    pub network: String,
    /// ISO 3166-1 alpha-2 territory of the operator, if configured.
    #[serde(default)]
    pub territory: Option<String>,
    /// Default purpose for permission checks (`reading`; demos use `demo`).
    pub purpose: String,
    #[serde(default)]
    pub operator: Option<String>,
}

pub struct Workspace {
    pub root: PathBuf,
    pub config: WorkspaceConfig,
    pub db: Connection,
    clock: Box<dyn Clock>,
    lease_depth: Arc<AtomicU32>,
}

/// Who holds the workspace lease (diagnostics only; the operating-system lock is authoritative).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeaseHolder {
    pub operation: String,
    pub process: u32,
    pub since: String,
}

/// Exclusive lease on a workspace for operations that write custody copies, published bundles
/// or releases. It is an operating-system file lock, so a crashed process never leaves a stale
/// lease behind; nested acquisitions by the same workspace handle are re-entrant.
pub struct Lease {
    file: Option<std::fs::File>,
    holder_path: PathBuf,
    depth: Arc<AtomicU32>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.depth.fetch_sub(1, Ordering::SeqCst) == 1 {
            let _ = std::fs::remove_file(&self.holder_path);
            if let Some(file) = self.file.take() {
                let _ = fs4::FileExt::unlock(&file);
            }
        }
    }
}

const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE identities(name TEXT PRIMARY KEY, key_id TEXT NOT NULL UNIQUE, public_key TEXT NOT NULL, roles TEXT NOT NULL, kind TEXT NOT NULL, created TEXT NOT NULL);
CREATE TABLE collections(slug TEXT PRIMARY KEY, collection_id TEXT NOT NULL UNIQUE, title TEXT NOT NULL, description TEXT, languages TEXT NOT NULL, curators TEXT NOT NULL, threshold INTEGER NOT NULL, separation_of_duties INTEGER NOT NULL, demo INTEGER NOT NULL, succession TEXT, created TEXT NOT NULL);
CREATE TABLE imports(import_id TEXT PRIMARY KEY, collection TEXT NOT NULL, source_name TEXT NOT NULL, source_terms TEXT NOT NULL, provenance TEXT, manifest_sha256 TEXT, actor TEXT NOT NULL, created TEXT NOT NULL, summary TEXT NOT NULL);
CREATE TABLE works(collection TEXT NOT NULL, work_id TEXT NOT NULL, record TEXT NOT NULL, PRIMARY KEY(collection, work_id));
CREATE TABLE items(item_id TEXT PRIMARY KEY, collection TEXT NOT NULL, import_id TEXT NOT NULL, edition_id TEXT NOT NULL, state TEXT NOT NULL, edition TEXT NOT NULL, artifacts TEXT NOT NULL, rights TEXT NOT NULL, findings TEXT NOT NULL, imported_by TEXT NOT NULL, created TEXT NOT NULL, updated TEXT NOT NULL);
CREATE UNIQUE INDEX items_edition ON items(collection, edition_id);
CREATE TABLE decisions(decision_id TEXT PRIMARY KEY, item_id TEXT NOT NULL, decision TEXT NOT NULL, actor TEXT NOT NULL, reason TEXT NOT NULL, at TEXT NOT NULL);
CREATE TABLE releases(collection TEXT NOT NULL, sequence INTEGER NOT NULL, sha256 TEXT NOT NULL, created TEXT NOT NULL, signer TEXT NOT NULL, PRIMARY KEY(collection, sequence));
CREATE TABLE tombstones(collection TEXT NOT NULL, target TEXT NOT NULL, since_sequence INTEGER NOT NULL, reason_code TEXT NOT NULL, at TEXT NOT NULL, PRIMARY KEY(collection, target));
CREATE TABLE vault(sha256 TEXT PRIMARY KEY, bytes INTEGER NOT NULL, first_seen TEXT NOT NULL, last_verified TEXT);
CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT, op_id TEXT NOT NULL, idempotency_key TEXT UNIQUE, at TEXT NOT NULL, actor TEXT NOT NULL, kind TEXT NOT NULL, subject TEXT NOT NULL, outcome TEXT NOT NULL, detail TEXT NOT NULL, policy_version TEXT NOT NULL, schema_version INTEGER NOT NULL);
CREATE TABLE clock(id INTEGER PRIMARY KEY CHECK(id = 1), high_water TEXT);
"#,
    r#"
ALTER TABLE collections ADD COLUMN featured TEXT NOT NULL DEFAULT '[]';
"#,
    r#"
ALTER TABLE collections ADD COLUMN retired TEXT NOT NULL DEFAULT '[]';
ALTER TABLE collections ADD COLUMN successor_of TEXT;
"#,
    r#"
ALTER TABLE collections ADD COLUMN reviewers TEXT NOT NULL DEFAULT '[]';
ALTER TABLE vault ADD COLUMN last_checked TEXT;
ALTER TABLE vault ADD COLUMN last_result TEXT;
"#,
    r#"
ALTER TABLE collections ADD COLUMN revoked TEXT NOT NULL DEFAULT '[]';
"#,
    r#"
CREATE TABLE cases(case_id TEXT PRIMARY KEY, collection TEXT NOT NULL, target TEXT NOT NULL, kind TEXT NOT NULL, state TEXT NOT NULL, summary TEXT NOT NULL, reporter TEXT, token_sha256 TEXT UNIQUE, opened_by TEXT NOT NULL, opened TEXT NOT NULL, updated TEXT NOT NULL, redacted TEXT);
CREATE INDEX cases_collection ON cases(collection, state);
CREATE TABLE case_entries(case_id TEXT NOT NULL, seq INTEGER NOT NULL, at TEXT NOT NULL, actor TEXT NOT NULL, kind TEXT NOT NULL, detail TEXT NOT NULL, PRIMARY KEY(case_id, seq));
CREATE TABLE restrictions(collection TEXT NOT NULL, target TEXT NOT NULL, kind TEXT NOT NULL, case_id TEXT NOT NULL, since TEXT NOT NULL, published INTEGER, PRIMARY KEY(collection, target, case_id));
"#,
    r#"
CREATE TABLE proposals(proposal_id TEXT PRIMARY KEY, collection TEXT NOT NULL, kind TEXT NOT NULL, state TEXT NOT NULL, signed_path TEXT NOT NULL, context TEXT NOT NULL, document BLOB NOT NULL, sha256 TEXT NOT NULL, sequence INTEGER, created TEXT NOT NULL, opened_by TEXT NOT NULL, opened TEXT NOT NULL, updated TEXT NOT NULL, detail TEXT NOT NULL, outcome TEXT);
CREATE INDEX proposals_collection ON proposals(collection, state);
CREATE TABLE proposal_signatures(proposal_id TEXT NOT NULL, signer TEXT NOT NULL, key_id TEXT NOT NULL, signature TEXT NOT NULL, at TEXT NOT NULL, PRIMARY KEY(proposal_id, key_id));
CREATE TABLE delegations(delegation_id TEXT PRIMARY KEY, collection TEXT NOT NULL, delegate TEXT NOT NULL, key_id TEXT NOT NULL, valid_from TEXT NOT NULL, valid_until TEXT NOT NULL, after_sequence INTEGER NOT NULL, document BLOB NOT NULL, signatures TEXT NOT NULL, created TEXT NOT NULL, proposal_id TEXT NOT NULL, revoked_at TEXT, revoked_by TEXT, reason_code TEXT);
CREATE INDEX delegations_collection ON delegations(collection, delegate);
ALTER TABLE releases ADD COLUMN delegation_id TEXT;
CREATE TABLE release_auth(collection TEXT NOT NULL, sequence INTEGER NOT NULL, path TEXT NOT NULL, sha256 TEXT NOT NULL, bytes INTEGER NOT NULL, PRIMARY KEY(collection, sequence, path));
"#,
    r#"
CREATE TABLE admin_codes(code_sha256 TEXT PRIMARY KEY, identity TEXT NOT NULL, created TEXT NOT NULL, expires TEXT NOT NULL, used TEXT);
CREATE TABLE admin_sessions(session_id TEXT PRIMARY KEY, token_sha256 TEXT NOT NULL UNIQUE, identity TEXT NOT NULL, csrf TEXT NOT NULL, created TEXT NOT NULL, last_seen TEXT NOT NULL, confirmed TEXT NOT NULL, expires TEXT NOT NULL, ended TEXT, end_reason TEXT);
CREATE INDEX admin_sessions_identity ON admin_sessions(identity, ended);
"#,
    r#"
ALTER TABLE collections ADD COLUMN preservation TEXT;
ALTER TABLE collections ADD COLUMN policy_version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE collections ADD COLUMN policy_release INTEGER;
ALTER TABLE collections ADD COLUMN policy_draft TEXT;
ALTER TABLE items ADD COLUMN merged_from TEXT;
"#,
    r#"
CREATE TABLE media(media_id TEXT PRIMARY KEY, collection TEXT NOT NULL, label TEXT NOT NULL, path TEXT NOT NULL, sequence INTEGER NOT NULL, sha256 TEXT NOT NULL, objects INTEGER NOT NULL, bytes INTEGER NOT NULL, created TEXT NOT NULL, last_checked TEXT, last_verified TEXT, last_outcome TEXT, lost TEXT, lost_reason TEXT, UNIQUE(collection, label));
"#,
    r#"
CREATE TABLE feeds(feed_id TEXT PRIMARY KEY, slug TEXT NOT NULL UNIQUE, collection_id TEXT UNIQUE, title TEXT, trust_sha256 TEXT NOT NULL, state TEXT NOT NULL, state_reason TEXT, state_since TEXT NOT NULL, active_sequence INTEGER, active_sha256 TEXT, newest_sequence INTEGER, newest_sha256 TEXT, pending TEXT, conflict TEXT, accepted TEXT, last_attempt TEXT, last_success TEXT, last_outcome TEXT, bytes_total INTEGER NOT NULL DEFAULT 0, quota_bytes INTEGER, created TEXT NOT NULL, created_by TEXT NOT NULL);
CREATE TABLE feed_sources(feed_id TEXT NOT NULL REFERENCES feeds(feed_id) ON DELETE CASCADE, position INTEGER NOT NULL, source TEXT NOT NULL, allow_http INTEGER NOT NULL DEFAULT 0, last_checked TEXT, reachable INTEGER, newest_sequence INTEGER, last_code TEXT, PRIMARY KEY(feed_id, source));
"#,
    r#"
CREATE TABLE node_self(id INTEGER PRIMARY KEY CHECK (id = 1), node_id TEXT NOT NULL, public_key TEXT NOT NULL, operator TEXT NOT NULL, domains TEXT NOT NULL, url TEXT, created TEXT NOT NULL);
CREATE TABLE peers(node_id TEXT PRIMARY KEY, public_key TEXT NOT NULL, operator TEXT NOT NULL, domains TEXT NOT NULL, url TEXT, allow_http INTEGER NOT NULL DEFAULT 0, card TEXT NOT NULL, card_created TEXT NOT NULL, added TEXT NOT NULL, added_by TEXT NOT NULL);
CREATE TABLE placements(node_id TEXT NOT NULL, collection_id TEXT NOT NULL, checked TEXT NOT NULL, reachable INTEGER NOT NULL, sequence INTEGER, sha256 TEXT, objects_expected INTEGER, objects_present INTEGER, missing TEXT, missing_truncated INTEGER NOT NULL DEFAULT 0, holder_verified TEXT, sample_checked INTEGER NOT NULL DEFAULT 0, sample_ok INTEGER NOT NULL DEFAULT 1, sample_at TEXT, full_ok INTEGER NOT NULL DEFAULT 1, full_at TEXT, PRIMARY KEY(node_id, collection_id));
CREATE TABLE bundle_audits(name TEXT PRIMARY KEY, at TEXT NOT NULL, outcome TEXT NOT NULL, objects_valid INTEGER NOT NULL, objects_expected INTEGER NOT NULL);
"#,
    // Item lookups by edition id alone without scanning every item (found by the
    // 100,000-record benchmark; items_edition leads with the collection).
    r#"
CREATE INDEX items_by_edition ON items(edition_id);
"#,
    // Reviewers' current decisions on inferred knowledge-graph edges (the history is in events).
    r#"
CREATE TABLE graph_reviews(collection_id TEXT NOT NULL, edge_id TEXT NOT NULL, decision TEXT NOT NULL, reviewer TEXT NOT NULL, reason TEXT NOT NULL, at TEXT NOT NULL, summary TEXT NOT NULL, PRIMARY KEY(collection_id, edge_id));
"#,
];

pub fn sql(e: rusqlite::Error) -> Error {
    Error::new(Code::IoError, format!("workspace database: {e}"))
}

impl Workspace {
    pub fn collections_dir(&self) -> PathBuf {
        self.root.join("collections")
    }
    pub fn collection_dir(&self, slug: &str) -> PathBuf {
        self.collections_dir().join(slug)
    }
    pub fn staging_dir(&self) -> PathBuf {
        self.root.join("staging")
    }
    pub fn vault_object(&self, sha256: &str) -> PathBuf {
        self.root.join("vault").join("objects").join("sha256").join(&sha256[..2]).join(sha256)
    }
    pub fn keys_dir(&self) -> PathBuf {
        self.root.join("keys")
    }
    pub fn trust_path(&self, slug: &str) -> PathBuf {
        self.root.join("state").join("trust").join(format!("{slug}.json"))
    }
    /// Review copy of a proposal (the document to sign and, for releases, its segments).
    pub fn proposal_dir(&self, proposal_id: &str) -> PathBuf {
        self.root.join("state").join("proposals").join(proposal_id)
    }
    /// Exact copies of the authentication files (signatures, delegations) of a collection's
    /// published releases, mirroring their bundle-relative paths; their digests are in
    /// `release_auth`. No manifest digest covers these files, so repair relies on this record.
    pub fn authentication_record(&self, slug: &str) -> PathBuf {
        self.root.join("state").join("authentication").join(slug)
    }

    pub fn is_workspace(path: &Path) -> bool {
        path.join(WORKSPACE_FILE).is_file()
    }

    pub fn init(root: &Path, deployment: Deployment, clock: Box<dyn Clock>) -> Result<Workspace> {
        if root.join(WORKSPACE_FILE).exists() {
            return Err(Error::new(Code::WorkspaceExists, format!("{} is already a 4Eve workspace", root.display())));
        }
        if four_eve_core::fsutil::is_occupied(root) {
            return Err(Error::new(Code::DestinationExists, format!("{} is not empty; choose an empty or new directory", root.display())));
        }
        for dir in ["collections", "state", "staging", "vault", "keys"] {
            std::fs::create_dir_all(root.join(dir)).map_err(|e| Error::io(root.join(dir).display(), &e))?;
        }
        let created = clock.now().ok_or_else(|| Error::new(Code::ClockUncertain, "cannot initialize a workspace without a usable clock"))?;
        let config = WorkspaceConfig {
            schema: WORKSPACE_SCHEMA.to_owned(),
            workspace_id: random_id("wks")?,
            created,
            deployment,
            network: "offline".to_owned(),
            territory: None,
            purpose: if deployment == Deployment::Demo { "demo" } else { "reading" }.to_owned(),
            operator: None,
        };
        write_new(&root.join(WORKSPACE_FILE), &strict_json::to_document_bytes(&config)?)?;
        let readme = "This directory is a 4Eve Library workspace.\n\ncollections/  published bundles (public, signed)\nvault/        custody copies of accepted bytes (not public)\nstaging/      uploads awaiting review (not public)\nstate/        workflow database, audit events and trust references\nkeys/         LOCAL signing keys. Keep private. Never copy into exports.\n";
        write_new(&root.join("README.txt"), readme.as_bytes())?;
        let mut ws = Self::open_with_clock(root, clock)?;
        ws.event("workspace.created", "-", root.display().to_string().as_str(), "ok", serde_json::json!({"deployment": deployment}))?;
        Ok(ws)
    }

    pub fn open(root: &Path) -> Result<Workspace> {
        Self::open_with_clock(root, Box::new(SystemClock))
    }

    pub fn open_with_clock(root: &Path, clock: Box<dyn Clock>) -> Result<Workspace> {
        let path = root.join(WORKSPACE_FILE);
        let bytes = std::fs::read(&path)
            .map_err(|_| Error::new(Code::WorkspaceNotFound, format!("{} is not a 4Eve workspace (no {WORKSPACE_FILE}); run `4eve init`", root.display())))?;
        let config: WorkspaceConfig = strict_json::parse_typed(&bytes, &Limits::DOCUMENT)?;
        four_eve_core::model::check_schema(&config.schema, WORKSPACE_SCHEMA)?;
        let db = Connection::open(root.join("state").join("node.sqlite")).map_err(sql)?;
        db.busy_timeout(std::time::Duration::from_secs(15)).map_err(sql)?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;").map_err(sql)?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(sql)?;
        if version as usize > MIGRATIONS.len() {
            return Err(Error::new(Code::SchemaUnsupportedVersion, format!("workspace database version {version} is newer than this software supports")));
        }
        for (i, migration) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            db.execute_batch(&format!("BEGIN; {migration} PRAGMA user_version = {}; COMMIT;", i + 1)).map_err(sql)?;
        }
        Ok(Workspace { root: root.to_path_buf(), config, db, clock, lease_depth: Arc::new(AtomicU32::new(0)) })
    }

    /// Take the exclusive workspace lease for `operation`, or fail with `WORKSPACE_BUSY`
    /// naming the current holder. Held until the returned guard is dropped.
    pub fn lease(&self, operation: &str) -> Result<Lease> {
        let holder_path = self.root.join("state").join("lease-holder.json");
        if self.lease_depth.load(Ordering::SeqCst) > 0 {
            self.lease_depth.fetch_add(1, Ordering::SeqCst);
            return Ok(Lease { file: None, holder_path, depth: self.lease_depth.clone() });
        }
        let path = self.root.join("state").join("workspace.lock");
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|e| Error::io(path.display(), &e))?;
        match fs4::FileExt::try_lock(&file) {
            Ok(()) => {}
            Err(fs4::TryLockError::WouldBlock) => {
                let holder = std::fs::read(&holder_path).ok().and_then(|b| strict_json::parse_typed::<LeaseHolder>(&b, &Limits::DOCUMENT).ok());
                let detail = holder
                    .map_or_else(|| "another process holds it".to_owned(), |h| format!("held for {} by process {} since {}", h.operation, h.process, h.since));
                return Err(Error::new(Code::WorkspaceBusy, format!("the workspace lease is taken ({detail}); {operation} was not started")));
            }
            Err(fs4::TryLockError::Error(e)) => return Err(Error::io(path.display(), &e)),
        }
        self.lease_depth.store(1, Ordering::SeqCst);
        let holder = LeaseHolder {
            operation: operation.to_owned(),
            process: std::process::id(),
            since: self.clock.now().map(Timestamp::format).unwrap_or_else(|| "unknown".to_owned()),
        };
        let lease = Lease { file: Some(file), holder_path, depth: self.lease_depth.clone() };
        four_eve_core::fsutil::write_atomic(&lease.holder_path, &strict_json::to_document_bytes(&holder)?)?;
        Ok(lease)
    }

    /// Run `f` in one database transaction: all of its changes become durable together with a
    /// single commit, or none do. Nested calls join the outer transaction.
    pub fn atomically<T>(&mut self, f: impl FnOnce(&mut Workspace) -> Result<T>) -> Result<T> {
        if !self.db.is_autocommit() {
            return f(self);
        }
        self.db.execute_batch("BEGIN IMMEDIATE").map_err(sql)?;
        match f(self) {
            Ok(value) => match self.db.execute_batch("COMMIT") {
                Ok(()) => Ok(value),
                Err(e) => {
                    let _ = self.db.execute_batch("ROLLBACK");
                    Err(sql(e))
                }
            },
            Err(e) => {
                let _ = self.db.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// Read the clock through the persisted monotonic guard.
    pub fn clock_reading(&self) -> Result<ClockReading> {
        let stored: Option<String> = self.db.query_row("SELECT high_water FROM clock WHERE id = 1", [], |r| r.get(0)).optional().map_err(sql)?.flatten();
        let mut guard = MonotonicGuard { high_water: stored.as_deref().and_then(|s| Timestamp::parse(s).ok()) };
        let reading = guard.observe(self.clock.as_ref());
        if let Some(h) = guard.high_water {
            self.db
                .execute("INSERT INTO clock(id, high_water) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET high_water = excluded.high_water", params![h.format()])
                .map_err(sql)?;
        }
        Ok(reading)
    }

    /// A timestamp for records; refuses when the clock is unusable.
    pub fn now(&self) -> Result<Timestamp> {
        let reading = self.clock_reading()?;
        reading.now.ok_or_else(|| Error::new(Code::ClockUncertain, "the device time is unknown; set the clock before recording events"))
    }

    /// Append an audit event. Events never contain search queries or reading activity.
    pub fn event(&mut self, kind: &str, actor: &str, subject: &str, outcome: &str, detail: serde_json::Value) -> Result<String> {
        let op = random_id(prefix::OPERATION)?;
        let at = self.clock.now().map(Timestamp::format).unwrap_or_else(|| "unknown".to_owned());
        self.db
            .execute(
                "INSERT INTO events(op_id, at, actor, kind, subject, outcome, detail, policy_version, schema_version) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,1)",
                params![op, at, actor, kind, subject, outcome, detail.to_string(), four_eve_policy::POLICY_VERSION],
            )
            .map_err(sql)?;
        Ok(op)
    }

    pub fn events(&self, limit: usize) -> Result<Vec<serde_json::Value>> {
        let mut stmt = self.db.prepare("SELECT seq, op_id, at, actor, kind, subject, outcome, detail FROM events ORDER BY seq DESC LIMIT ?1").map_err(sql)?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(serde_json::json!({
                    "seq": r.get::<_, i64>(0)?, "op_id": r.get::<_, String>(1)?, "at": r.get::<_, String>(2)?, "actor": r.get::<_, String>(3)?,
                    "kind": r.get::<_, String>(4)?, "subject": r.get::<_, String>(5)?, "outcome": r.get::<_, String>(6)?,
                    "detail": serde_json::from_str::<serde_json::Value>(&r.get::<_, String>(7)?).unwrap_or_default(),
                }))
            })
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)
    }

    /// Permission context for this workspace and audience.
    pub fn policy_context(&self, audience: &str, purpose: Option<&str>) -> Result<four_eve_policy::Context> {
        Ok(four_eve_policy::Context {
            audience: audience.to_owned(),
            purpose: purpose.unwrap_or(&self.config.purpose).to_owned(),
            territory: self.config.territory.clone(),
            operator: self.config.operator.clone(),
            clock: self.clock_reading()?,
        })
    }
}
