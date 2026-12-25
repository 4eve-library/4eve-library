//! Local identities, roles and collections.
//!
//! Local identities keep their secret key in `keys/<name>.json` with an explicit
//! warning. Production deployments should provision keys from a platform keystore
//! or an institutional store (see docs/OPERATOR.md); known public test-vector
//! keys are always refused outside demo workspaces.

use crate::workspace::{Deployment, Workspace, sql};
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::fsutil::write_new;
use four_eve_core::ids::{prefix, random_id, validate_slug};
use four_eve_core::signing::KeyPair;
use four_eve_core::strict_json::{self, Limits};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub const ROLES: &[&str] = &["curator", "rights-reviewer", "publisher", "auditor", "operator"];
pub const TEST_VECTOR_LABELS: &[&str] = &["vector-curator-1", "vector-curator-2", "vector-curator-3", "vector-intruder", "vector-delegate", "unit"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Identity {
    pub name: String,
    pub key_id: String,
    pub public_key: String,
    pub roles: Vec<String>,
    /// `local-file` or `test` (demo workspaces only).
    pub kind: String,
    pub created: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct KeyFile {
    schema: String,
    warning: String,
    name: String,
    key_id: String,
    public_key: String,
    secret_key: String,
    kind: String,
}

fn is_known_test_key(public_hex: &str) -> bool {
    TEST_VECTOR_LABELS.iter().any(|l| KeyPair::test_only(l).public_hex() == public_hex)
}

pub fn create_identity(ws: &mut Workspace, name: &str, roles: &[String]) -> Result<Identity> {
    validate_slug(name)?;
    for role in roles {
        if !ROLES.contains(&role.as_str()) {
            return Err(Error::new(Code::Usage, format!("unknown role {role:?}; roles are {}", ROLES.join(", "))));
        }
    }
    if load_identity(ws, name).is_ok() {
        return Err(Error::new(Code::IdentityExists, format!("identity {name} already exists")));
    }
    let key = KeyPair::generate()?;
    let kind = if ws.config.deployment == Deployment::Demo { "test" } else { "local-file" };
    let file = KeyFile {
        schema: "4eve.local-key/1".into(),
        warning: "SECRET SIGNING KEY. Keep private. Never copy into exports or share. Local file storage is suitable for tests and small deployments only; see docs/OPERATOR.md for keystore guidance.".into(),
        name: name.to_owned(),
        key_id: key.key_id(),
        public_key: key.public_hex(),
        secret_key: key.secret_hex(),
        kind: kind.into(),
    };
    write_new(&ws.keys_dir().join(format!("{name}.json")), &strict_json::to_document_bytes(&file)?)?;
    let created = ws.now()?.format();
    let mut sorted = roles.to_vec();
    sorted.sort();
    sorted.dedup();
    ws.db
        .execute(
            "INSERT INTO identities(name, key_id, public_key, roles, kind, created) VALUES (?1,?2,?3,?4,?5,?6)",
            params![name, file.key_id, file.public_key, serde_json::to_string(&sorted).unwrap_or_default(), kind, created],
        )
        .map_err(sql)?;
    ws.event("identity.created", name, &file.key_id, "ok", serde_json::json!({"roles": sorted, "kind": kind}))?;
    Ok(Identity { name: name.to_owned(), key_id: file.key_id, public_key: file.public_key, roles: sorted, kind: kind.into(), created })
}

pub fn load_identity(ws: &Workspace, name: &str) -> Result<Identity> {
    ws.db
        .query_row("SELECT name, key_id, public_key, roles, kind, created FROM identities WHERE name = ?1", params![name], |r| {
            Ok(Identity {
                name: r.get(0)?,
                key_id: r.get(1)?,
                public_key: r.get(2)?,
                roles: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
                kind: r.get(4)?,
                created: r.get(5)?,
            })
        })
        .optional()
        .map_err(sql)?
        .ok_or_else(|| Error::new(Code::IdentityNotFound, format!("identity {name} does not exist")))
}

pub fn list_identities(ws: &Workspace) -> Result<Vec<Identity>> {
    let mut stmt = ws.db.prepare("SELECT name FROM identities ORDER BY name").map_err(sql)?;
    let names: Vec<String> = stmt.query_map([], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    names.iter().map(|n| load_identity(ws, n)).collect()
}

/// `kind` of an identity whose secret key is held elsewhere (another custodian's device or
/// institution). It can approve proposals only with detached signatures made there.
pub const KIND_EXTERNAL: &str = "external";
pub const PUBLIC_IDENTITY_SCHEMA: &str = "4eve.public-identity/1";

/// The shareable, public part of an identity. Never contains a secret key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicIdentity {
    pub schema: String,
    pub name: String,
    pub key_id: String,
    pub public_key: String,
    #[serde(default)]
    pub roles: Vec<String>,
    pub note: String,
}

pub fn export_identity(ws: &Workspace, name: &str) -> Result<PublicIdentity> {
    let identity = load_identity(ws, name)?;
    Ok(PublicIdentity {
        schema: PUBLIC_IDENTITY_SCHEMA.into(),
        name: identity.name,
        key_id: identity.key_id,
        public_key: identity.public_key,
        roles: identity.roles,
        note: "Public key only. Compare the key_id with its holder through an independent channel before importing it.".into(),
    })
}

/// Register a custodian whose secret key never enters this workspace. Roles are granted by
/// this workspace, never taken from the shared file.
pub fn import_identity(ws: &mut Workspace, name: &str, public_key: &str, roles: &[String]) -> Result<Identity> {
    validate_slug(name)?;
    if roles.is_empty() {
        return Err(Error::new(Code::Usage, "grant at least one role with --role"));
    }
    for role in roles {
        if !ROLES.contains(&role.as_str()) {
            return Err(Error::new(Code::Usage, format!("unknown role {role:?}; roles are {}", ROLES.join(", "))));
        }
    }
    if load_identity(ws, name).is_ok() {
        return Err(Error::new(Code::IdentityExists, format!("identity {name} already exists")));
    }
    let public = four_eve_core::signing::parse_public_key(public_key.trim())?;
    let public_hex = public_key.trim().to_ascii_lowercase();
    let key_id = four_eve_core::signing::key_id_for(&public);
    if ws.config.deployment == Deployment::Production && is_known_test_key(&public_hex) {
        return Err(Error::new(Code::PolicyDenied, "public test-vector keys cannot be registered in a production workspace"));
    }
    let existing: Option<String> = ws.db.query_row("SELECT name FROM identities WHERE key_id = ?1", params![key_id], |r| r.get(0)).optional().map_err(sql)?;
    if let Some(other) = existing {
        return Err(Error::new(Code::IdentityExists, format!("this key is already registered as {other}")));
    }
    let created = ws.now()?.format();
    let mut sorted = roles.to_vec();
    sorted.sort();
    sorted.dedup();
    ws.db
        .execute(
            "INSERT INTO identities(name, key_id, public_key, roles, kind, created) VALUES (?1,?2,?3,?4,?5,?6)",
            params![name, key_id, public_hex, serde_json::to_string(&sorted).unwrap_or_default(), KIND_EXTERNAL, created],
        )
        .map_err(sql)?;
    ws.event("identity.imported", name, &key_id, "ok", serde_json::json!({"roles": sorted, "kind": KIND_EXTERNAL}))?;
    Ok(Identity { name: name.to_owned(), key_id, public_key: public_hex, roles: sorted, kind: KIND_EXTERNAL.into(), created })
}

/// The identity registered for a public key, if any.
pub fn identity_for_key(ws: &Workspace, public_key: &str) -> Result<Option<Identity>> {
    let name: Option<String> =
        ws.db.query_row("SELECT name FROM identities WHERE public_key = ?1", params![public_key], |r| r.get(0)).optional().map_err(sql)?;
    name.map(|n| load_identity(ws, &n)).transpose()
}

pub fn require_role(identity: &Identity, role: &str) -> Result<()> {
    if identity.roles.iter().any(|r| r == role) {
        Ok(())
    } else {
        Err(Error::new(Code::RoleRequired, format!("{} does not hold the {role} role", identity.name)))
    }
}

/// Load the secret key for signing, refusing known test keys in production.
pub fn signing_key(ws: &Workspace, identity: &Identity) -> Result<KeyPair> {
    if identity.kind == KIND_EXTERNAL {
        return Err(Error::new(
            Code::IdentityNotFound,
            format!(
                "{}'s key is held outside this workspace; export the proposal (4eve proposal export) and attach their detached signature (4eve proposal attach)",
                identity.name
            ),
        ));
    }
    let path = ws.keys_dir().join(format!("{}.json", identity.name));
    let bytes = std::fs::read(&path)
        .map_err(|_| Error::new(Code::IdentityNotFound, format!("no local key file for {}; the key may be held in another keystore", identity.name)))?;
    let file: KeyFile = strict_json::parse_typed(&bytes, &Limits::DOCUMENT)?;
    let key = KeyPair::from_secret_hex(&file.secret_key)?;
    if key.public_hex() != identity.public_key {
        return Err(Error::new(Code::IdentityNotFound, "key file does not match the registered identity"));
    }
    if ws.config.deployment == Deployment::Production && (identity.kind == "test" || is_known_test_key(&identity.public_key)) {
        return Err(Error::new(Code::PolicyDenied, "test identities and public test-vector keys cannot sign in a production workspace"));
    }
    Ok(key)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionRow {
    pub slug: String,
    pub collection_id: String,
    pub title: String,
    pub description: Option<String>,
    pub languages: Vec<String>,
    pub curators: Vec<String>,
    pub threshold: u32,
    pub separation_of_duties: bool,
    pub demo: bool,
    pub succession: Option<String>,
    pub created: String,
    /// Editorial selections (edition ids, in display order) published with the next release.
    #[serde(default)]
    pub featured: Vec<String>,
    /// Former curators whose keys stay trusted only for releases created up to `until`.
    #[serde(default)]
    pub retired: Vec<RetiredCurator>,
    /// Set when this collection continues another one whose signing authority is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successor_of: Option<four_eve_core::model::SuccessorLink>,
    /// Rights reviewers assigned to this collection. Empty: any identity holding the
    /// rights-reviewer role in this workspace may decide.
    #[serde(default)]
    pub reviewers: Vec<String>,
    /// Keys revoked for this collection: no signature by them counts after revocation.
    #[serde(default)]
    pub revoked: Vec<RevokedKey>,
    /// Published preservation targets (the standard pilot policy until a release publishes others).
    #[serde(default = "crate::policy::Preservation::standard")]
    pub preservation: crate::policy::Preservation,
    /// Version of the published collection policy (`crate::policy`).
    #[serde(default = "first_policy_version")]
    pub policy_version: u32,
}

fn first_policy_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RevokedKey {
    pub name: String,
    pub at: four_eve_core::clock::Timestamp,
    pub reason_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RetiredCurator {
    pub name: String,
    pub until: four_eve_core::clock::Timestamp,
}

pub struct NewCollection<'a> {
    pub slug: &'a str,
    pub title: &'a str,
    pub description: Option<&'a str>,
    pub languages: &'a [String],
    pub curators: &'a [String],
    pub reviewers: &'a [String],
    pub separation_of_duties: bool,
    pub succession: Option<&'a str>,
    /// Distinct curator signatures required for releases and other high-impact changes.
    pub threshold: u32,
}

pub fn create_collection(ws: &mut Workspace, spec: &NewCollection<'_>) -> Result<CollectionRow> {
    validate_slug(spec.slug)?;
    if load_collection(ws, spec.slug).is_ok() {
        return Err(Error::new(Code::CollectionExists, format!("collection {} already exists", spec.slug)));
    }
    if spec.curators.is_empty() {
        return Err(Error::new(Code::Usage, "a collection needs at least one curator identity"));
    }
    let mut distinct = std::collections::BTreeSet::new();
    for curator in spec.curators {
        if !distinct.insert(curator.as_str()) {
            return Err(Error::new(Code::Usage, format!("{curator} is listed twice")));
        }
        let identity = load_identity(ws, curator)?;
        require_role(&identity, "curator")?;
    }
    if spec.threshold == 0 || spec.threshold as usize > spec.curators.len() {
        return Err(Error::new(
            Code::Usage,
            format!("the signing threshold must be between 1 and the number of curators ({}), not {}", spec.curators.len(), spec.threshold),
        ));
    }
    for reviewer in spec.reviewers {
        let identity = load_identity(ws, reviewer)?;
        require_role(&identity, "rights-reviewer")?;
    }
    for lang in spec.languages {
        four_eve_core::ids::validate_language_tag(lang)?;
    }
    let row = CollectionRow {
        slug: spec.slug.to_owned(),
        collection_id: random_id(prefix::COLLECTION)?,
        title: spec.title.to_owned(),
        description: spec.description.map(str::to_owned),
        languages: spec.languages.to_vec(),
        curators: spec.curators.to_vec(),
        threshold: spec.threshold,
        separation_of_duties: spec.separation_of_duties,
        demo: ws.config.deployment == Deployment::Demo,
        succession: spec.succession.map(str::to_owned),
        created: ws.now()?.format(),
        featured: Vec::new(),
        retired: Vec::new(),
        successor_of: None,
        reviewers: spec.reviewers.to_vec(),
        revoked: Vec::new(),
        preservation: crate::policy::Preservation::standard(),
        policy_version: 1,
    };
    ws.db
        .execute(
            "INSERT INTO collections(slug, collection_id, title, description, languages, curators, threshold, separation_of_duties, demo, succession, created, reviewers) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![row.slug, row.collection_id, row.title, row.description, serde_json::to_string(&row.languages).unwrap_or_default(), serde_json::to_string(&row.curators).unwrap_or_default(), row.threshold, row.separation_of_duties, row.demo, row.succession, row.created, serde_json::to_string(&row.reviewers).unwrap_or_default()],
        )
        .map_err(sql)?;
    std::fs::create_dir_all(ws.collection_dir(spec.slug)).map_err(|e| Error::io(spec.slug, &e))?;
    ws.event("collection.created", &spec.curators.join(","), &row.collection_id, "ok", serde_json::json!({"slug": row.slug, "title": row.title}))?;
    Ok(row)
}

pub fn load_collection(ws: &Workspace, slug_or_id: &str) -> Result<CollectionRow> {
    ws.db
        .query_row(
            "SELECT slug, collection_id, title, description, languages, curators, threshold, separation_of_duties, demo, succession, created, featured, retired, successor_of, reviewers, revoked, preservation, policy_version FROM collections WHERE slug = ?1 OR collection_id = ?1",
            params![slug_or_id],
            |r| {
                Ok(CollectionRow {
                    slug: r.get(0)?,
                    collection_id: r.get(1)?,
                    title: r.get(2)?,
                    description: r.get(3)?,
                    languages: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                    curators: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
                    threshold: r.get(6)?,
                    separation_of_duties: r.get(7)?,
                    demo: r.get(8)?,
                    succession: r.get(9)?,
                    created: r.get(10)?,
                    featured: serde_json::from_str(&r.get::<_, String>(11)?).unwrap_or_default(),
                    retired: serde_json::from_str(&r.get::<_, String>(12)?).unwrap_or_default(),
                    successor_of: r.get::<_, Option<String>>(13)?.and_then(|s| serde_json::from_str(&s).ok()),
                    reviewers: serde_json::from_str(&r.get::<_, String>(14)?).unwrap_or_default(),
                    revoked: serde_json::from_str(&r.get::<_, String>(15)?).unwrap_or_default(),
                    preservation: r
                        .get::<_, Option<String>>(16)?
                        .and_then(|s| serde_json::from_str(&s).ok())
                        .unwrap_or_else(crate::policy::Preservation::standard),
                    policy_version: r.get(17)?,
                })
            },
        )
        .optional()
        .map_err(sql)?
        .ok_or_else(|| Error::new(Code::CollectionNotFound, format!("collection {slug_or_id} does not exist")))
}

pub fn list_collections(ws: &Workspace) -> Result<Vec<CollectionRow>> {
    let mut stmt = ws.db.prepare("SELECT slug FROM collections ORDER BY slug").map_err(sql)?;
    let slugs: Vec<String> = stmt.query_map([], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
    slugs.iter().map(|s| load_collection(ws, s)).collect()
}

/// Replace the editorial selections of a collection (curators only). Selections are
/// published with the next release; editions that are not listed publicly are skipped then.
pub fn set_featured(ws: &mut Workspace, slug: &str, actor: &str, editions: &[String]) -> Result<CollectionRow> {
    let mut col = load_collection(ws, slug)?;
    crate::access::authorize(ws, actor, crate::access::Capability::SetFeatured, Some(&col))?;
    let mut seen = std::collections::BTreeSet::new();
    for id in editions {
        if !seen.insert(id.as_str()) {
            return Err(Error::new(Code::Usage, format!("{id} is selected twice")));
        }
        let known: Option<String> = ws
            .db
            .query_row("SELECT state FROM items WHERE collection = ?1 AND edition_id = ?2", params![col.slug, id], |r| r.get(0))
            .optional()
            .map_err(sql)?;
        match known.as_deref() {
            None => return Err(Error::new(Code::NotFound, format!("{id} is not an edition of {}", col.slug))),
            Some("approved" | "published") => {}
            Some(state) => return Err(Error::new(Code::PolicyDenied, format!("{id} is {state}; only approved or published editions can be featured"))),
        }
    }
    ws.db
        .execute("UPDATE collections SET featured = ?1 WHERE slug = ?2", params![serde_json::to_string(editions).unwrap_or_default(), col.slug])
        .map_err(sql)?;
    ws.event("collection.featured", actor, &col.collection_id, "ok", serde_json::json!({"editions": editions}))?;
    col.featured = editions.to_vec();
    Ok(col)
}

/// Operation identifiers for idempotent requests from interfaces.
pub fn new_operation_id() -> Result<String> {
    random_id(prefix::OPERATION)
}

/// Replace the rights reviewers assigned to a collection (curators of the collection only).
/// An empty list lets any rights reviewer of the workspace decide.
pub fn set_reviewers(ws: &mut Workspace, slug: &str, actor: &str, reviewers: &[String]) -> Result<CollectionRow> {
    let _lease = ws.lease("reviewers")?;
    let mut col = load_collection(ws, slug)?;
    crate::access::authorize(ws, actor, crate::access::Capability::AssignReviewers, Some(&col))?;
    let mut seen = std::collections::BTreeSet::new();
    for name in reviewers {
        if !seen.insert(name.as_str()) {
            return Err(Error::new(Code::Usage, format!("{name} is listed twice")));
        }
        require_role(&load_identity(ws, name)?, "rights-reviewer")?;
    }
    ws.db
        .execute("UPDATE collections SET reviewers = ?1 WHERE slug = ?2", params![serde_json::to_string(reviewers).unwrap_or_default(), col.slug])
        .map_err(sql)?;
    ws.event("collection.reviewers", actor, &col.collection_id, "ok", serde_json::json!({"reviewers": reviewers}))?;
    col.reviewers = reviewers.to_vec();
    Ok(col)
}
