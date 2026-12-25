//! 4Eve Library application updates (ADR-0013), kept separate from collection publication.
//!
//! * **Publisher** (`4eve dist`): a standard TUF 1.0 repository (consistent snapshots) with
//!   k-of-n Ed25519 root keys held offline and signed one holder at a time, plus targets,
//!   snapshot and timestamp keys for each publication. Targets carry 4Eve metadata in TUF
//!   `custom`: version, channel, platform, staged-rollout percentage and whether the publisher
//!   recommends the version. Promoting an older version is the trusted rollback procedure.
//! * **Client** (`4eve update`): metadata verified by `tough` from a separately obtained root,
//!   with TUF rollback protection (a datastore of the newest verified metadata) and freeze
//!   protection (expiry on the device clock); artifacts verified by length and hashes before
//!   they are written; a private, deterministic staged rollout; downgrades only when the signed
//!   metadata recommends them or the operator asks explicitly.
//!
//! The repository is a plain directory (`metadata/`, `targets/`): copying it to removable media
//! is the independent offline installation path. Clients also read it from an `https://`
//! address (plain `http://` only on this machine, or when the operator allows it); redirects
//! are refused and authenticity never depends on the transport. No custom cryptography:
//! signing, hashing and verification are `tough` and `aws-lc-rs`.
//!
//! Keys rotate through new root versions (`4eve dist rotate`): version N+1 is drafted in
//! `root-draft/`, signed by a threshold of both the current and the next root keys, and only
//! then placed in `metadata/`, so mirrors never serve an incomplete root. Writes are ordered so
//! an interrupted publication never damages what clients already use.

use four_eve_core::digest::{FileCheck, Sha256Digest, check_file};
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::fsutil::{copy_verified, is_occupied, write_atomic, write_new};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use tough::editor::RepositoryEditor;
use tough::editor::signed::{SignedRepository, SignedRole};
use tough::key_source::{KeySource, LocalKeySource};
use tough::schema::key::Key;
use tough::schema::{KeyHolder, RoleKeys, RoleType, Root, Signed, Target};
use tough::{
    ExpirationEnforcement, FilesystemTransport, IntoVec, Repository, RepositoryLoader, TargetName, Transport, TransportError, TransportErrorKind,
    TransportStream,
};

pub const PUBLIC_KEY_SCHEMA: &str = "4eve.update-key/1";
/// Key of the 4Eve metadata inside each TUF target's `custom` map.
pub const CUSTOM: &str = "x-4eve";
const SPEC_VERSION: &str = "1.0.0";
const ROLLOUT_CONTEXT: &[u8] = b"4eve/update-rollout/v1";

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| Error::new(Code::Internal, format!("async runtime: {e}")))
}

fn block_on<F: std::future::Future>(future: F) -> Result<F::Output> {
    Ok(runtime()?.block_on(future))
}

/// A `tough` failure as a stable 4Eve error, keeping its cause chain readable.
fn tough_error(e: tough::error::Error) -> Error {
    use tough::error::Error as T;
    let mut code = match &e {
        T::ExpiredMetadata { .. } => Code::UpdateExpired,
        T::OlderMetadata { .. } | T::OlderSnapshotInTimestamp { .. } | T::SnapshotRoleRollback { .. } => Code::UpdateRollback,
        T::VerifyMetadata { .. }
        | T::VerifyTrustedMetadata { .. }
        | T::VerifyRoleMetadata { .. }
        | T::HashMismatch { .. }
        | T::ParseMetadata { .. }
        | T::ParseTrustedMetadata { .. }
        | T::MaxSizeExceeded { .. }
        | T::VersionMismatch { .. }
        | T::MetaMissing { .. }
        | T::SnapshotRoleMissing { .. }
        | T::SnapshotTargetsMetaMissing { .. }
        | T::MissingSnapshotMeta { .. }
        | T::TimestampMetaLength { .. }
        | T::MaxUpdatesExceeded { .. }
        | T::SystemTimeSteppedBackward { .. } => Code::UpdateVerificationFailed,
        T::Transport { .. } => Code::UpdateUnavailable,
        T::SigningKeysNotFound { .. } | T::KeysNotFoundInRoot { .. } => Code::Usage,
        _ => Code::Internal,
    };
    let mut message = e.to_string();
    let mut source = std::error::Error::source(&e);
    while let Some(cause) = source {
        // Hash and length checks run while a file is read, so tough reports their failure as a
        // transport error caused by the mismatch: that is a verification failure.
        if code == Code::UpdateUnavailable && matches!(cause.downcast_ref::<T>(), Some(T::HashMismatch { .. } | T::MaxSizeExceeded { .. })) {
            code = Code::UpdateVerificationFailed;
        }
        // tough's messages often include their cause already.
        let text = cause.to_string();
        if !message.contains(&text) {
            message.push_str(": ");
            message.push_str(&text);
        }
        source = cause.source();
    }
    Error::new(code, message)
}

fn io(path: &Path, e: std::io::Error) -> Error {
    Error::io(path.display(), &e)
}

fn hex_of<T>(d: &tough::schema::decoded::Decoded<T>) -> String {
    hex::encode(d.as_ref())
}

fn check_label(what: &str, value: &str) -> Result<()> {
    let ok = !value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if ok { Ok(()) } else { Err(Error::new(Code::Usage, format!("{what} {value:?}: use lowercase letters, digits, '-' and '_'"))) }
}

fn parse_version(text: &str) -> Result<semver::Version> {
    semver::Version::parse(text).map_err(|e| Error::new(Code::Usage, format!("version {text:?} is not semantic versioning (MAJOR.MINOR.PATCH): {e}")))
}

/// Parse an RFC 3339 UTC time such as `2027-01-31T00:00:00Z`.
pub fn parse_time(text: &str) -> Result<jiff::Timestamp> {
    text.parse::<jiff::Timestamp>().map_err(|e| Error::new(Code::Usage, format!("{text:?} is not an RFC 3339 time: {e}")))
}

/// Now plus whole days, for default expiries (device clock; TUF expiry uses it too).
pub fn days_from_now(days: i64) -> Result<jiff::Timestamp> {
    let span = jiff::SignedDuration::from_hours(days * 24);
    jiff::Timestamp::now().checked_add(span).map_err(|e| Error::new(Code::Usage, format!("expiry out of range: {e}")))
}

/// The running platform in the form used by update channels, e.g. `windows-x86_64`.
pub fn current_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// The shareable part of an update key (`<name>.pub.json`): a TUF key and its key id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicKeyFile {
    pub schema: String,
    pub key_id: String,
    pub key: Key,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeygenSummary {
    pub secret_key: String,
    pub public_key: String,
    pub key_id: String,
}

fn public_path_for(secret: &Path) -> PathBuf {
    let name = secret.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "key".into());
    secret.with_file_name(format!("{name}.pub.json"))
}

/// Generate an Ed25519 update key: PKCS#8 DER secret (usable with standard TUF tooling) and a
/// public key file to share with whoever builds root metadata.
pub fn keygen(output: &Path) -> Result<KeygenSummary> {
    let public_path = public_path_for(output);
    if is_occupied(output) || is_occupied(&public_path) {
        return Err(Error::new(Code::DestinationExists, format!("{} or {} already exists", output.display(), public_path.display())));
    }
    let rng = aws_lc_rs::rand::SystemRandom::new();
    let pkcs8 = aws_lc_rs::signature::Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| Error::new(Code::Internal, "Ed25519 key generation failed"))?;
    let key = tough::sign::parse_keypair(pkcs8.as_ref()).map_err(tough_error)?;
    let tuf = tough::sign::Sign::tuf_key(&key);
    let key_id = hex_of(&tuf.key_id().map_err(|e| Error::new(Code::Internal, e.to_string()))?);
    write_new(output, pkcs8.as_ref())?;
    let public = PublicKeyFile {
        schema: PUBLIC_KEY_SCHEMA.into(),
        key_id: key_id.clone(),
        key: tuf,
        note: "Public update key. Share it with whoever builds root metadata; the secret .pk8 file never leaves its holder.".into(),
    };
    write_new(&public_path, &serde_json::to_vec_pretty(&public).map_err(|e| Error::new(Code::Internal, e.to_string()))?)?;
    Ok(KeygenSummary { secret_key: output.display().to_string(), public_key: public_path.display().to_string(), key_id })
}

/// A key given on the command line: a secret PKCS#8 file (it can sign) or a `.pub.json` file.
fn read_key(path: &Path) -> Result<(Key, Option<PathBuf>)> {
    let bytes = std::fs::read(path).map_err(|e| io(path, e))?;
    if let Ok(public) = serde_json::from_slice::<PublicKeyFile>(&bytes) {
        if public.schema != PUBLIC_KEY_SCHEMA {
            return Err(Error::new(Code::SchemaInvalid, format!("{} is not a {PUBLIC_KEY_SCHEMA} file", path.display())));
        }
        return Ok((public.key, None));
    }
    let pair = tough::sign::parse_keypair(&bytes)
        .map_err(|_| Error::new(Code::Usage, format!("{} is neither an update key (PKCS#8) nor a .pub.json file", path.display())))?;
    Ok((tough::sign::Sign::tuf_key(&pair), Some(path.to_path_buf())))
}

fn key_sources(paths: &[PathBuf]) -> Vec<Box<dyn KeySource>> {
    paths.iter().map(|p| Box::new(LocalKeySource { path: p.clone() }) as Box<dyn KeySource>).collect()
}

// ---------------------------------------------------------------------------
// Publisher
// ---------------------------------------------------------------------------

pub struct InitOptions<'a> {
    pub repo: &'a Path,
    pub root_keys: &'a [PathBuf],
    pub root_threshold: u64,
    pub targets_keys: &'a [PathBuf],
    pub snapshot_keys: &'a [PathBuf],
    pub timestamp_keys: &'a [PathBuf],
    pub root_expires: jiff::Timestamp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleSummary {
    pub role: String,
    pub threshold: u64,
    pub key_ids: Vec<String>,
}

/// Signatures on a root version by the root keys of the version before it. TUF clients accept
/// root N+1 only when a threshold of both the old and the new root keys signed it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviousApproval {
    pub version: u64,
    pub signatures: u64,
    pub threshold: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RootStatus {
    pub path: String,
    pub version: u64,
    /// A rotation draft in `root-draft/`, not yet visible to clients.
    pub draft: bool,
    pub expires: String,
    /// Valid signatures by this version's own root keys.
    pub signatures: u64,
    pub threshold: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<PreviousApproval>,
    pub complete: bool,
    pub roles: Vec<RoleSummary>,
    pub next_step: String,
}

fn metadata_dir(repo: &Path) -> PathBuf {
    repo.join("metadata")
}

fn targets_dir(repo: &Path) -> PathBuf {
    repo.join("targets")
}

fn draft_dir(repo: &Path) -> PathBuf {
    repo.join("root-draft")
}

fn root_file(dir: &Path, version: u64) -> PathBuf {
    dir.join(format!("{version}.root.json"))
}

/// The newest `N.root.json` in a directory.
fn newest_root_in(dir: &Path) -> Option<(u64, PathBuf)> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".root.json").and_then(|v| v.parse::<u64>().ok()).map(|n| (n, entry.path()))
        })
        .max_by_key(|(n, _)| *n)
}

/// The newest root metadata clients can see (in `metadata/`).
fn latest_root(repo: &Path) -> Result<(u64, PathBuf)> {
    let dir = metadata_dir(repo);
    if !dir.is_dir() {
        return Err(Error::new(Code::UpdateUnavailable, format!("{} has no metadata/ directory; create a repository with `4eve dist init`", repo.display())));
    }
    newest_root_in(&dir).ok_or_else(|| Error::new(Code::UpdateUnavailable, format!("{} holds no N.root.json", dir.display())))
}

fn read_root(path: &Path) -> Result<Signed<Root>> {
    let bytes = std::fs::read(path).map_err(|e| io(path, e))?;
    serde_json::from_slice(&bytes).map_err(|e| Error::new(Code::UpdateVerificationFailed, format!("{} is not TUF root metadata: {e}", path.display())))
}

/// The root version before `version` in `metadata/`, if there is one.
fn previous_root(repo: &Path, version: u64) -> Result<Option<Signed<Root>>> {
    if version <= 1 {
        return Ok(None);
    }
    read_root(&root_file(&metadata_dir(repo), version - 1)).map(Some)
}

/// Valid signatures on `candidate` by the root keys that `verifier` lists, and its root threshold.
fn root_signatures(verifier: &Root, candidate: &Signed<Root>) -> (u64, u64) {
    let threshold = verifier.roles.get(&RoleType::Root).map_or(1, |r| r.threshold.get());
    // With the threshold raised to every listed key, tough reports the exact number of valid
    // signatures instead of stopping once the real threshold is met.
    let mut probe = verifier.clone();
    let Some(all) = probe.roles.get_mut(&RoleType::Root).and_then(|keys| {
        let all = NonZeroU64::new(keys.keyids.len() as u64)?;
        keys.threshold = all;
        Some(all)
    }) else {
        return (0, threshold);
    };
    let valid = match probe.verify_role(candidate) {
        Ok(()) => all.get(),
        Err(tough::schema::Error::SignatureThreshold { valid, .. }) => valid,
        Err(_) => 0,
    };
    (valid, threshold)
}

fn root_status(path: &Path, root: &Signed<Root>, previous: Option<&Signed<Root>>, draft: bool) -> RootStatus {
    let version = root.signed.version.get();
    let (signatures, threshold) = root_signatures(&root.signed, root);
    let previous = previous.map(|p| {
        let (signatures, threshold) = root_signatures(&p.signed, root);
        PreviousApproval { version: p.signed.version.get(), signatures, threshold }
    });
    let missing_own = threshold.saturating_sub(signatures);
    let missing_previous = previous.as_ref().map_or(0, |p| p.threshold.saturating_sub(p.signatures));
    let complete = missing_own == 0 && missing_previous == 0;
    let mut roles: Vec<RoleSummary> = root
        .signed
        .roles
        .iter()
        .map(|(role, keys)| RoleSummary { role: role.to_string(), threshold: keys.threshold.get(), key_ids: keys.keyids.iter().map(hex_of).collect() })
        .collect();
    roles.sort_by(|a, b| a.role.cmp(&b.role));
    let next_step = if !complete {
        let mut need = Vec::new();
        if missing_own > 0 {
            need.push(format!("{missing_own} more signature(s) by root keys of version {version}"));
        }
        if let Some(p) = previous.as_ref().filter(|_| missing_previous > 0) {
            need.push(format!("{missing_previous} more by root keys of version {}", p.version));
        }
        format!("{} needed: each holder runs `4eve dist sign-root <repo> --key <their .pk8>`.", need.join(" and "))
    } else if version == 1 {
        "Root metadata is complete. Distribute this root.json to clients out of band (installer, paper fingerprint), then publish with `4eve dist publish`."
            .into()
    } else {
        format!(
            "Root version {version} is in metadata/; clients move to it on their next check. If it changed the targets, snapshot or timestamp keys, re-sign now: `4eve dist refresh <repo>` with those new keys."
        )
    };
    RootStatus {
        path: path.display().to_string(),
        version,
        draft,
        expires: root.signed.expires.to_string(),
        signatures,
        threshold,
        previous,
        complete,
        roles,
        next_step,
    }
}

/// Create a repository with version-1 root metadata, signed by the root keys given as secrets
/// here; holders of the other root keys sign later with [`sign_root`].
pub fn init(opts: &InitOptions<'_>) -> Result<RootStatus> {
    if is_occupied(opts.repo) {
        return Err(Error::new(Code::DestinationExists, format!("{} is not empty; a repository starts in a new directory", opts.repo.display())));
    }
    let mut keys: HashMap<tough::schema::decoded::Decoded<tough::schema::decoded::Hex>, Key> = HashMap::new();
    let mut roles = HashMap::new();
    let mut signers = Vec::new();
    for (role, paths, threshold) in [
        (RoleType::Root, opts.root_keys, opts.root_threshold),
        (RoleType::Targets, opts.targets_keys, 1),
        (RoleType::Snapshot, opts.snapshot_keys, 1),
        (RoleType::Timestamp, opts.timestamp_keys, 1),
    ] {
        if paths.is_empty() {
            return Err(Error::new(Code::Usage, format!("give at least one {role} key")));
        }
        let mut ids = Vec::new();
        for path in paths {
            let (key, secret) = read_key(path)?;
            let id = key.key_id().map_err(|e| Error::new(Code::Internal, e.to_string()))?;
            if ids.contains(&id) {
                return Err(Error::new(Code::Usage, format!("{} is given twice for the {role} role", path.display())));
            }
            ids.push(id.clone());
            keys.insert(id, key);
            if role == RoleType::Root {
                if let Some(secret) = secret {
                    signers.push(secret);
                }
            }
        }
        if threshold == 0 || threshold as usize > ids.len() {
            return Err(Error::new(Code::Usage, format!("the {role} threshold must be between 1 and {}", ids.len())));
        }
        roles.insert(role, RoleKeys { keyids: ids, threshold: NonZeroU64::new(threshold).unwrap_or(NonZeroU64::MIN), _extra: HashMap::new() });
    }
    if signers.is_empty() {
        return Err(Error::new(Code::Usage, "give at least one root key as a secret .pk8 file to sign the first root metadata"));
    }
    let root = Root {
        spec_version: SPEC_VERSION.into(),
        consistent_snapshot: true,
        version: NonZeroU64::MIN,
        expires: opts.root_expires,
        keys,
        roles,
        _extra: HashMap::new(),
    };
    let rng = aws_lc_rs::rand::SystemRandom::new();
    let sources = key_sources(&signers);
    let signed = block_on(SignedRole::new(root.clone(), &KeyHolder::Root(root), &sources, &rng))?.map_err(tough_error)?;
    let path = root_file(&metadata_dir(opts.repo), 1);
    write_new(&path, signed.buffer())?;
    std::fs::create_dir_all(targets_dir(opts.repo)).map_err(|e| io(opts.repo, e))?;
    Ok(root_status(&path, signed.signed(), None, false))
}

/// Add one holder's signature. With a rotation draft, the draft is signed (by a key of the
/// current or of the next root) and moves into `metadata/` once both thresholds are met;
/// otherwise the newest root in `metadata/` is signed (the initial ceremony).
pub fn sign_root(repo: &Path, key: &Path) -> Result<RootStatus> {
    let (newest, newest_path) = latest_root(repo)?;
    let draft = newest_root_in(&draft_dir(repo));
    let (path, current, previous) = match &draft {
        Some((version, path)) if *version == newest + 1 => (path.clone(), read_root(path)?, Some(read_root(&newest_path)?)),
        Some((_, path)) => {
            return Err(Error::new(
                Code::Usage,
                format!("{} is not version {}; delete {} and draft again with `4eve dist rotate`", path.display(), newest + 1, draft_dir(repo).display()),
            ));
        }
        None => (newest_path.clone(), read_root(&newest_path)?, previous_root(repo, newest)?),
    };
    let (public, secret) = read_key(key)?;
    let secret = secret.ok_or_else(|| Error::new(Code::Usage, "signing needs the secret .pk8 key, not the .pub.json file"))?;
    let id = public.key_id().map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    let lists = |r: &Root| r.roles.get(&RoleType::Root).is_some_and(|k| k.keyids.contains(&id));
    let holder = if lists(&current.signed) {
        current.signed.clone()
    } else if let Some(p) = previous.as_ref().filter(|p| lists(&p.signed)) {
        p.signed.clone()
    } else {
        return Err(Error::new(
            Code::Usage,
            format!(
                "key {} is not a root key of version {}{}",
                hex_of(&id),
                current.signed.version,
                previous.as_ref().map(|p| format!(" or {}", p.signed.version)).unwrap_or_default()
            ),
        ));
    };
    let rng = aws_lc_rs::rand::SystemRandom::new();
    let sources = key_sources(&[secret]);
    let fresh = block_on(SignedRole::new(current.signed.clone(), &KeyHolder::Root(holder), &sources, &rng))?.map_err(tough_error)?;
    let merged = fresh.add_old_signatures(current.signatures.clone()).map_err(tough_error)?;
    let status = root_status(&path, merged.signed(), previous.as_ref(), draft.is_some());
    if draft.is_some() && status.complete {
        let placed = root_file(&metadata_dir(repo), current.signed.version.get());
        write_new(&placed, merged.buffer())?;
        std::fs::remove_dir_all(draft_dir(repo)).map_err(|e| io(&draft_dir(repo), e))?;
        return Ok(root_status(&placed, merged.signed(), previous.as_ref(), false));
    }
    write_atomic(&path, merged.buffer())?;
    Ok(status)
}

pub struct RotateOptions<'a> {
    pub repo: &'a Path,
    /// Replacement key lists (secret .pk8 or .pub.json files); an empty list keeps the role's keys.
    pub root_keys: &'a [PathBuf],
    pub root_threshold: Option<u64>,
    pub targets_keys: &'a [PathBuf],
    pub snapshot_keys: &'a [PathBuf],
    pub timestamp_keys: &'a [PathBuf],
    pub root_expires: jiff::Timestamp,
}

/// Draft root version N+1 in `root-draft/`: new keys for any role (rotation, a lost or
/// compromised key), a new root threshold or a later expiry. A threshold of the current root
/// keys and of the next root keys sign it with [`sign_root`]; it reaches clients only then.
pub fn rotate(opts: &RotateOptions<'_>) -> Result<RootStatus> {
    let (version, path) = latest_root(opts.repo)?;
    let current = read_root(&path)?;
    if !root_status(&path, &current, previous_root(opts.repo, version)?.as_ref(), false).complete {
        return Err(Error::new(
            Code::UpdateRootIncomplete,
            format!("root version {version} lacks signatures; complete it with `4eve dist sign-root` before drafting the next version"),
        ));
    }
    if let Some((_, draft)) = newest_root_in(&draft_dir(opts.repo)) {
        return Err(Error::new(
            Code::DestinationExists,
            format!(
                "a rotation draft already exists ({}); finish it with `4eve dist sign-root`, or delete {} to abandon it",
                draft.display(),
                draft_dir(opts.repo).display()
            ),
        ));
    }
    let mut root = current.signed.clone();
    root.version = root.version.checked_add(1).ok_or_else(|| Error::new(Code::Internal, "root version overflow"))?;
    root.expires = opts.root_expires;
    for (role, paths) in [
        (RoleType::Root, opts.root_keys),
        (RoleType::Targets, opts.targets_keys),
        (RoleType::Snapshot, opts.snapshot_keys),
        (RoleType::Timestamp, opts.timestamp_keys),
    ] {
        if paths.is_empty() {
            continue;
        }
        let mut ids = Vec::new();
        for path in paths {
            let (key, _) = read_key(path)?;
            let id = key.key_id().map_err(|e| Error::new(Code::Internal, e.to_string()))?;
            if ids.contains(&id) {
                return Err(Error::new(Code::Usage, format!("{} is given twice for the {role} role", path.display())));
            }
            root.keys.insert(id.clone(), key);
            ids.push(id);
        }
        let entry = root.roles.get_mut(&role).ok_or_else(|| Error::new(Code::UpdateVerificationFailed, format!("root metadata has no {role} role")))?;
        entry.keyids = ids;
    }
    if let Some(t) = opts.root_threshold {
        let entry = root.roles.get_mut(&RoleType::Root).ok_or_else(|| Error::new(Code::UpdateVerificationFailed, "root metadata has no root role"))?;
        entry.threshold = NonZeroU64::new(t).ok_or_else(|| Error::new(Code::Usage, "the root threshold is at least 1"))?;
    }
    for (role, keys) in &root.roles {
        if keys.threshold.get() > keys.keyids.len() as u64 {
            return Err(Error::new(Code::Usage, format!("the {role} threshold {} exceeds its {} key(s)", keys.threshold, keys.keyids.len())));
        }
    }
    let referenced: HashSet<_> = root.roles.values().flat_map(|r| r.keyids.iter().cloned()).collect();
    root.keys.retain(|id, _| referenced.contains(id));
    let draft = Signed { signed: root, signatures: Vec::new() };
    let mut bytes = serde_json::to_vec_pretty(&draft).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    bytes.push(b'\n');
    let draft_path = root_file(&draft_dir(opts.repo), version + 1);
    write_new(&draft_path, &bytes)?;
    Ok(root_status(&draft_path, &draft, Some(&current), true))
}

/// 4Eve metadata of one update target (TUF `custom["x-4eve"]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UpdateInfo {
    pub version: String,
    pub channel: String,
    pub platform: String,
    /// Percentage of installations that receive the version while it is recommended.
    pub rollout_percent: u8,
    /// The version installations of this channel and platform should run.
    pub recommended: bool,
    pub file_name: String,
}

pub struct Expiries {
    pub targets: jiff::Timestamp,
    pub snapshot: jiff::Timestamp,
    pub timestamp: jiff::Timestamp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishSummary {
    pub repository: String,
    pub target: String,
    pub info: UpdateInfo,
    pub length: u64,
    pub sha256: String,
    #[serde(flatten)]
    pub signing: Signing,
}

/// Metadata versions written by one signing of the repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Signing {
    pub root_version: u64,
    /// The root version under which the previous metadata verified. Lower than `root_version`
    /// right after a rotation; this signing then moved every role to the keys of the new root.
    pub verified_under_root: u64,
    pub targets_version: u64,
    pub snapshot_version: u64,
    pub timestamp_version: u64,
    pub timestamp_expires: String,
    /// The earliest expiry among root, targets, snapshot and timestamp metadata: refresh before it.
    pub valid_until: String,
}

fn info_of(target: &Target) -> Option<UpdateInfo> {
    target.custom.get(CUSTOM).and_then(|v| serde_json::from_value(v.clone()).ok())
}

fn sha256_of(target: &Target) -> String {
    hex_of(&target.hashes.sha256)
}

fn urls(repo: &Path) -> Result<(url::Url, url::Url)> {
    let absolute = std::path::absolute(repo).map_err(|e| io(repo, e))?;
    let base = |dir: PathBuf| {
        url::Url::from_directory_path(&dir).map_err(|_| Error::new(Code::Usage, format!("{} cannot be used as a repository path", dir.display())))
    };
    Ok((base(metadata_dir(&absolute))?, base(targets_dir(&absolute))?))
}

/// Local files with root versions above a ceiling hidden, so a publisher can verify existing
/// metadata under the root version that signed it (after a rotation, until every role is
/// re-signed with the new keys).
#[derive(Debug, Clone, Copy)]
struct RootCeiling(u64);

#[tough::async_trait]
impl Transport for RootCeiling {
    async fn fetch(&self, url: url::Url) -> std::result::Result<TransportStream, TransportError> {
        let above = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .and_then(|file| file.strip_suffix(".root.json"))
            .and_then(|v| v.parse::<u64>().ok())
            .is_some_and(|v| v > self.0);
        if above {
            return Err(TransportError::new(TransportErrorKind::FileNotFound, url));
        }
        FilesystemTransport.fetch(url).await
    }
}

/// Update repositories reached by address: `https://`, or plain `http://` where `location`
/// allows it. Redirects are refused; every file is still verified against the TUF metadata.
#[derive(Debug, Clone)]
struct HttpTransport {
    agent: ureq::Agent,
}

impl HttpTransport {
    fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(std::time::Duration::from_secs(15)))
            .timeout_recv_response(Some(std::time::Duration::from_secs(60)))
            .timeout_recv_body(Some(std::time::Duration::from_secs(600)))
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent(format!("4eve/{} (updates)", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self { agent }
    }
}

type Chunk = std::result::Result<bytes::Bytes, TransportError>;

/// A response body handed to `tough` chunk by chunk while a blocking thread reads it; `tough`
/// stops reading at its size limits, which ends the thread.
struct Chunks(tokio::sync::mpsc::Receiver<Chunk>);

impl futures_core::Stream for Chunks {
    type Item = Chunk;
    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Chunk>> {
        self.0.poll_recv(cx)
    }
}

#[tough::async_trait]
impl Transport for HttpTransport {
    async fn fetch(&self, url: url::Url) -> std::result::Result<TransportStream, TransportError> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(TransportError::new(TransportErrorKind::UnsupportedUrlScheme, url));
        }
        let agent = self.agent.clone();
        let target = url.clone();
        let (head_tx, head_rx) = tokio::sync::oneshot::channel();
        let (tx, rx) = tokio::sync::mpsc::channel::<Chunk>(4);
        tokio::task::spawn_blocking(move || {
            let response = match agent.get(target.as_str()).call() {
                Ok(r) => r,
                Err(e) => {
                    let _ = head_tx.send(Err(TransportError::new_with_cause(TransportErrorKind::Other, &target, e)));
                    return;
                }
            };
            let status = response.status().as_u16();
            if status != 200 {
                // The `Transport` contract, as in tough's own HTTP transport: 403, 404 and 410
                // mean the file does not exist (some hosts answer 403 for a missing file).
                let kind = if matches!(status, 403 | 404 | 410) { TransportErrorKind::FileNotFound } else { TransportErrorKind::Other };
                let _ = head_tx.send(Err(TransportError::new_with_cause(kind, &target, format!("HTTP {status}"))));
                return;
            }
            if head_tx.send(Ok(())).is_err() {
                return;
            }
            let mut body = response.into_body().into_reader();
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let chunk = match std::io::Read::read(&mut body, &mut buf) {
                    Ok(0) => return,
                    Ok(n) => Ok(bytes::Bytes::copy_from_slice(&buf[..n])),
                    Err(e) => Err(TransportError::new_with_cause(TransportErrorKind::Other, &target, e)),
                };
                let failed = chunk.is_err();
                if tx.blocking_send(chunk).is_err() || failed {
                    return;
                }
            }
        });
        match head_rx.await {
            Ok(Ok(())) => Ok(Box::pin(Chunks(rx))),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(TransportError::new(TransportErrorKind::Other, url)),
        }
    }
}

/// How a client reaches the repository it was given.
#[derive(Debug, Clone)]
enum ClientTransport {
    Files,
    Http(HttpTransport),
}

#[tough::async_trait]
impl Transport for ClientTransport {
    async fn fetch(&self, url: url::Url) -> std::result::Result<TransportStream, TransportError> {
        match self {
            ClientTransport::Files => FilesystemTransport.fetch(url).await,
            ClientTransport::Http(http) => http.fetch(url).await,
        }
    }
}

/// The repository as its publisher sees it: verified with expiry ignored (so expired metadata
/// can be refreshed) under the newest root version its metadata verifies with, which is the
/// newest root except right after a rotation. `None` before the first publication.
async fn load_as_publisher(repo: &Path, newest: u64) -> Result<Option<(Repository, u64)>> {
    if !metadata_dir(repo).join("timestamp.json").exists() {
        return Ok(None);
    }
    let (meta, targets) = urls(repo)?;
    let mut first_error = None;
    for version in (1..=newest).rev() {
        let Ok(root) = std::fs::read(root_file(&metadata_dir(repo), version)) else { continue };
        let loaded = RepositoryLoader::new(&root, meta.clone(), targets.clone())
            .transport(RootCeiling(version))
            .expiration_enforcement(ExpirationEnforcement::Unsafe)
            .load()
            .await;
        match loaded {
            Ok(repository) => return Ok(Some((repository, version))),
            Err(e) => {
                if first_error.is_none() {
                    first_error = Some(tough_error(e));
                }
            }
        }
    }
    Err(first_error.unwrap_or_else(|| Error::new(Code::UpdateUnavailable, format!("{} holds no readable root metadata", repo.display()))))
}

/// Place an artifact in `targets/` under its consistent-snapshot name, verified while copying.
/// A partial copy left by an interrupted publication is replaced.
fn install_target(artifact: &Path, repo: &Path, name: &TargetName, target: &Target) -> Result<()> {
    let digest = Sha256Digest::parse(&sha256_of(target))?;
    let dir = targets_dir(repo);
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    let dest = dir.join(format!("{}.{}", digest.hex(), name.resolved()));
    match check_file(&dest, &digest, target.length) {
        FileCheck::Valid => return Ok(()),
        FileCheck::Missing => {}
        _ => std::fs::remove_file(&dest).map_err(|e| io(&dest, e))?,
    }
    copy_verified(artifact, &dest, &digest, target.length)
}

/// Write signed metadata so that an interruption never damages what clients use: new versioned
/// files first, `timestamp.json` last and atomically (until it is replaced, clients keep the
/// previous publication). Root metadata never changes when publishing and is not rewritten.
async fn write_metadata(repo: &Path, signed: &SignedRepository) -> Result<()> {
    if let Ok(entries) = std::fs::read_dir(repo) {
        for stale in entries.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".staging-")) {
            let _ = std::fs::remove_dir_all(stale.path());
        }
    }
    let mut suffix = [0u8; 8];
    getrandom::fill(&mut suffix).map_err(|e| Error::new(Code::Internal, format!("secure random source failed: {e}")))?;
    let staging = repo.join(format!(".staging-{}", hex::encode(suffix)));
    let written = signed.write(&staging).await.map_err(tough_error);
    let result = written.and_then(|()| {
        let mut names: Vec<String> =
            std::fs::read_dir(&staging).map_err(|e| io(&staging, e))?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort_by_key(|n| n == "timestamp.json");
        for name in names.iter().filter(|n| !n.ends_with(".root.json")) {
            let from = staging.join(name);
            let bytes = std::fs::read(&from).map_err(|e| io(&from, e))?;
            write_atomic(&metadata_dir(repo).join(name), &bytes)?;
        }
        Ok(())
    });
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Targets to add (or replace) and to remove in one signing.
#[derive(Default)]
struct Changes {
    add: Vec<(TargetName, Target)>,
    remove: Vec<TargetName>,
}

fn earliest(times: &[jiff::Timestamp]) -> String {
    times.iter().min().map(ToString::to_string).unwrap_or_default()
}

/// Change the targets (adding one and/or editing 4Eve metadata), then sign targets, snapshot and
/// timestamp metadata with the given keys and write them; an artifact is placed first.
async fn edit_and_sign(
    repo: &Path,
    keys: &[PathBuf],
    expiries: &Expiries,
    edit: impl FnOnce(&HashMap<TargetName, Target>) -> Result<Changes>,
    artifact: Option<(&Path, &TargetName, &Target)>,
) -> Result<Signing> {
    let (newest, root_path) = latest_root(repo)?;
    let root = read_root(&root_path)?;
    let status = root_status(&root_path, &root, previous_root(repo, newest)?.as_ref(), false);
    if !status.complete {
        return Err(Error::new(Code::UpdateRootIncomplete, format!("root metadata version {newest} is not fully signed; {}", status.next_step)));
    }
    let (current, versions, verified_under_root, mut editor) = match load_as_publisher(repo, newest).await? {
        Some((repository, under)) => {
            let current: HashMap<TargetName, Target> = repository.targets().signed.targets_map().into_iter().map(|(n, t)| (n, t.clone())).collect();
            let versions = (repository.targets().signed.version.get(), repository.snapshot().signed.version.get(), repository.timestamp().signed.version.get());
            (current, versions, under, RepositoryEditor::from_repo(&root_path, repository).await.map_err(tough_error)?)
        }
        None => (HashMap::new(), (0, 0, 0), newest, RepositoryEditor::new(&root_path).await.map_err(tough_error)?),
    };
    let changes = edit(&current)?;
    for name in &changes.remove {
        editor.remove_target(name).map_err(tough_error)?;
    }
    for (name, target) in changes.add {
        editor.add_target(name, target).map_err(tough_error)?;
    }
    let next = |v: u64| NonZeroU64::new(v + 1).unwrap_or(NonZeroU64::MIN);
    editor.targets_version(next(versions.0)).map_err(tough_error)?.targets_expires(expiries.targets).map_err(tough_error)?;
    editor.snapshot_version(next(versions.1)).snapshot_expires(expiries.snapshot);
    editor.timestamp_version(next(versions.2)).timestamp_expires(expiries.timestamp);
    let signed = editor.sign(&key_sources(keys)).await.map_err(tough_error)?;
    if let Some((path, name, target)) = artifact {
        install_target(path, repo, name, target)?;
    }
    write_metadata(repo, &signed).await?;
    Ok(Signing {
        root_version: newest,
        verified_under_root,
        targets_version: versions.0 + 1,
        snapshot_version: versions.1 + 1,
        timestamp_version: versions.2 + 1,
        timestamp_expires: expiries.timestamp.to_string(),
        valid_until: earliest(&[root.signed.expires, expiries.targets, expiries.snapshot, expiries.timestamp]),
    })
}

pub struct PublishOptions<'a> {
    pub repo: &'a Path,
    pub artifact: &'a Path,
    pub version: &'a str,
    pub channel: &'a str,
    pub platform: &'a str,
    pub rollout_percent: u8,
    pub recommend: bool,
    pub keys: &'a [PathBuf],
    pub expiries: Expiries,
}

/// Publish a new application artifact. Versions are immutable per channel and platform.
pub fn publish(opts: &PublishOptions<'_>) -> Result<PublishSummary> {
    parse_version(opts.version)?;
    check_label("channel", opts.channel)?;
    check_label("platform", opts.platform)?;
    if opts.rollout_percent > 100 {
        return Err(Error::new(Code::Usage, "the rollout percentage is between 0 and 100"));
    }
    let file_name = opts
        .artifact
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty() && !n.contains(['/', '\\']))
        .ok_or_else(|| Error::new(Code::Usage, "the artifact must be a file"))?;
    let name = TargetName::new(format!("{}-{}-{}-{}", opts.channel, opts.platform, opts.version, file_name)).map_err(tough_error)?;
    let rt = runtime()?;
    let mut target = rt.block_on(Target::from_path(opts.artifact)).map_err(|e| Error::new(Code::IoError, format!("{}: {e}", opts.artifact.display())))?;
    let info = UpdateInfo {
        version: opts.version.into(),
        channel: opts.channel.into(),
        platform: opts.platform.into(),
        rollout_percent: opts.rollout_percent,
        recommended: opts.recommend,
        file_name,
    };
    target.custom.insert(CUSTOM.into(), serde_json::to_value(&info).map_err(|e| Error::new(Code::Internal, e.to_string()))?);
    let placed = target.clone();
    let signing = rt.block_on(edit_and_sign(
        opts.repo,
        opts.keys,
        &opts.expiries,
        |current| {
            if current.values().filter_map(info_of).any(|i| i.version == info.version && i.channel == info.channel && i.platform == info.platform) {
                return Err(Error::new(
                    Code::DestinationExists,
                    format!(
                        "version {} for {}/{} is already published; versions are immutable (publish a new version, or promote one)",
                        info.version, info.channel, info.platform
                    ),
                ));
            }
            let mut add = vec![(name.clone(), target)];
            if info.recommended {
                add.extend(unrecommend_others(current, &info.channel, &info.platform, &name));
            }
            Ok(Changes { add, remove: Vec::new() })
        },
        Some((opts.artifact, &name, &placed)),
    ))?;
    Ok(PublishSummary {
        repository: opts.repo.display().to_string(),
        target: name.raw().to_owned(),
        length: placed.length,
        sha256: sha256_of(&placed),
        info: info_of(&placed).unwrap_or_else(|| info.clone()),
        signing,
    })
}

fn unrecommend_others(current: &HashMap<TargetName, Target>, channel: &str, platform: &str, keep: &TargetName) -> Vec<(TargetName, Target)> {
    current
        .iter()
        .filter(|(n, _)| *n != keep)
        .filter_map(|(n, t)| {
            let mut info = info_of(t)?;
            if info.channel != channel || info.platform != platform || !info.recommended {
                return None;
            }
            info.recommended = false;
            let mut t = t.clone();
            t.custom.insert(CUSTOM.into(), serde_json::to_value(&info).ok()?);
            Some((n.clone(), t))
        })
        .collect()
}

/// Recommend a published version for its channel and platform (with a rollout percentage).
/// Promoting an older version is the trusted rollback procedure: clients accept it because the
/// signed metadata says so.
pub fn promote(
    repo: &Path,
    version: &str,
    channel: &str,
    platform: &str,
    rollout_percent: u8,
    keys: &[PathBuf],
    expiries: &Expiries,
) -> Result<PublishSummary> {
    parse_version(version)?;
    if rollout_percent > 100 {
        return Err(Error::new(Code::Usage, "the rollout percentage is between 0 and 100"));
    }
    let chosen = std::cell::RefCell::new(None);
    let signing = block_on(edit_and_sign(
        repo,
        keys,
        expiries,
        |current| {
            let (name, target) = current
                .iter()
                .find(|(_, t)| info_of(t).is_some_and(|i| i.version == version && i.channel == channel && i.platform == platform))
                .ok_or_else(|| Error::new(Code::UpdateNotFound, format!("version {version} is not published for {channel}/{platform}")))?;
            let mut info = info_of(target).unwrap_or_else(|| unreachable_info(version, channel, platform));
            info.recommended = true;
            info.rollout_percent = rollout_percent;
            let mut target = target.clone();
            target.custom.insert(CUSTOM.into(), serde_json::to_value(&info).map_err(|e| Error::new(Code::Internal, e.to_string()))?);
            *chosen.borrow_mut() = Some((name.clone(), target.clone()));
            let mut add = vec![(name.clone(), target)];
            add.extend(unrecommend_others(current, channel, platform, name));
            Ok(Changes { add, remove: Vec::new() })
        },
        None,
    ))??;
    let (name, target) = chosen.into_inner().ok_or_else(|| Error::new(Code::Internal, "no target was promoted"))?;
    Ok(PublishSummary {
        repository: repo.display().to_string(),
        target: name.raw().to_owned(),
        length: target.length,
        sha256: sha256_of(&target),
        info: info_of(&target).unwrap_or_else(|| unreachable_info(version, channel, platform)),
        signing,
    })
}

fn unreachable_info(version: &str, channel: &str, platform: &str) -> UpdateInfo {
    UpdateInfo {
        version: version.into(),
        channel: channel.into(),
        platform: platform.into(),
        rollout_percent: 100,
        recommended: false,
        file_name: String::new(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetractSummary {
    pub repository: String,
    pub target: String,
    pub version: String,
    pub channel: String,
    pub platform: String,
    /// Whether the artifact's file was deleted from `targets/`.
    pub file_removed: bool,
    #[serde(flatten)]
    pub signing: Signing,
}

/// Withdraw a published version from the signed targets (a defective or compromised build) so
/// that no installation can fetch it any more, then delete its file. The recommended version
/// cannot be retracted: promote another one first (the trusted rollback procedure).
pub fn retract(repo: &Path, version: &str, channel: &str, platform: &str, keys: &[PathBuf], expiries: &Expiries) -> Result<RetractSummary> {
    parse_version(version)?;
    check_label("channel", channel)?;
    check_label("platform", platform)?;
    let chosen = std::cell::RefCell::new(None);
    let signing = block_on(edit_and_sign(
        repo,
        keys,
        expiries,
        |current| {
            let (name, target) = current
                .iter()
                .find(|(_, t)| info_of(t).is_some_and(|i| i.version == version && i.channel == channel && i.platform == platform))
                .ok_or_else(|| Error::new(Code::UpdateNotFound, format!("version {version} is not published for {channel}/{platform}")))?;
            if info_of(target).is_some_and(|i| i.recommended) {
                return Err(Error::new(
                    Code::InvalidState,
                    format!(
                        "{version} is the recommended version for {channel}/{platform}; promote another version first (`4eve dist promote`), then retract it"
                    ),
                ));
            }
            *chosen.borrow_mut() = Some((name.clone(), target.clone()));
            Ok(Changes { add: Vec::new(), remove: vec![name.clone()] })
        },
        None,
    ))??;
    let (name, target) = chosen.into_inner().ok_or_else(|| Error::new(Code::Internal, "no target was retracted"))?;
    let file = targets_dir(repo).join(format!("{}.{}", sha256_of(&target), name.resolved()));
    let file_removed = match std::fs::remove_file(&file) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(io(&file, e)),
    };
    Ok(RetractSummary {
        repository: repo.display().to_string(),
        target: name.raw().to_owned(),
        version: version.into(),
        channel: channel.into(),
        platform: platform.into(),
        file_removed,
        signing,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefreshSummary {
    pub repository: String,
    /// `timestamp` (routine renewal) or `all` (targets, snapshot and timestamp re-signed).
    pub scope: String,
    #[serde(flatten)]
    pub signing: Signing,
}

/// The roles of `root` that the given secret keys can sign.
fn signable_roles(root: &Root, keys: &[PathBuf]) -> Result<Vec<RoleType>> {
    let mut ids = Vec::new();
    for path in keys {
        let (key, secret) = read_key(path)?;
        if secret.is_none() {
            return Err(Error::new(Code::Usage, format!("{} is a public key file; signing needs the secret .pk8 file", path.display())));
        }
        ids.push(key.key_id().map_err(|e| Error::new(Code::Internal, e.to_string()))?);
    }
    Ok([RoleType::Root, RoleType::Targets, RoleType::Snapshot, RoleType::Timestamp]
        .into_iter()
        .filter(|role| root.roles.get(role).is_some_and(|k| k.keyids.iter().any(|id| ids.contains(id))))
        .collect())
}

/// Re-sign without changing targets. With only the timestamp key this renews the timestamp (the
/// routine task that keeps clients from treating the repository as frozen); with the targets,
/// snapshot and timestamp keys every role is re-signed, which is required after a rotation that
/// changed those keys and before targets or snapshot metadata expire.
pub fn refresh(repo: &Path, keys: &[PathBuf], expiries: &Expiries) -> Result<RefreshSummary> {
    let (newest, root_path) = latest_root(repo)?;
    let root = read_root(&root_path)?;
    let roles = signable_roles(&root.signed, keys)?;
    let summary = |scope: &str, signing: Signing| RefreshSummary { repository: repo.display().to_string(), scope: scope.into(), signing };
    if [RoleType::Targets, RoleType::Snapshot, RoleType::Timestamp].iter().all(|r| roles.contains(r)) {
        let signing = block_on(edit_and_sign(repo, keys, expiries, |_| Ok(Changes::default()), None))??;
        return Ok(summary("all", signing));
    }
    if !roles.contains(&RoleType::Timestamp) {
        return Err(Error::new(
            Code::Usage,
            format!(
                "none of the given keys is a timestamp key of root version {newest}; give the timestamp key (routine renewal) or the targets, snapshot and timestamp keys"
            ),
        ));
    }
    let status = root_status(&root_path, &root, previous_root(repo, newest)?.as_ref(), false);
    if !status.complete {
        return Err(Error::new(Code::UpdateRootIncomplete, format!("root metadata version {newest} is not fully signed; {}", status.next_step)));
    }
    let rt = runtime()?;
    let (repository, under) = rt
        .block_on(load_as_publisher(repo, newest))?
        .ok_or_else(|| Error::new(Code::UpdateNotFound, "nothing is published yet; publish first with `4eve dist publish`"))?;
    if root.signed.verify_role(repository.snapshot()).is_err() || root.signed.verify_role(repository.targets()).is_err() {
        return Err(Error::new(
            Code::Usage,
            format!(
                "the snapshot or targets metadata are not signed with the keys of root version {newest} (they verify under version {under}); after a rotation re-sign every role: give the targets, snapshot and timestamp keys"
            ),
        ));
    }
    let now = jiff::Timestamp::now();
    for (role, expires) in [("snapshot", repository.snapshot().signed.expires), ("targets", repository.targets().signed.expires)] {
        if expires <= now {
            return Err(Error::new(
                Code::UpdateExpired,
                format!(
                    "the {role} metadata expired at {expires}; a new timestamp cannot revive it. Re-sign every role: give the targets, snapshot and timestamp keys"
                ),
            ));
        }
    }
    let mut timestamp = repository.timestamp().signed.clone();
    timestamp.version = timestamp.version.checked_add(1).ok_or_else(|| Error::new(Code::Internal, "timestamp version overflow"))?;
    timestamp.expires = expiries.timestamp;
    let rng = aws_lc_rs::rand::SystemRandom::new();
    let signed = rt.block_on(SignedRole::new(timestamp, &KeyHolder::Root(root.signed.clone()), &key_sources(keys), &rng)).map_err(tough_error)?;
    write_atomic(&metadata_dir(repo).join("timestamp.json"), signed.buffer())?;
    Ok(summary(
        "timestamp",
        Signing {
            root_version: newest,
            verified_under_root: under,
            targets_version: repository.targets().signed.version.get(),
            snapshot_version: repository.snapshot().signed.version.get(),
            timestamp_version: signed.signed().signed.version.get(),
            timestamp_expires: expiries.timestamp.to_string(),
            valid_until: earliest(&[root.signed.expires, repository.targets().signed.expires, repository.snapshot().signed.expires, expiries.timestamp]),
        },
    ))
}

/// The current publication: versions and expiries of each role.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Published {
    pub verified_under_root: u64,
    pub targets_version: u64,
    pub targets_expires: String,
    pub snapshot_version: u64,
    pub snapshot_expires: String,
    pub timestamp_version: u64,
    pub timestamp_expires: String,
    pub valid_until: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepositoryStatus {
    pub root: RootStatus,
    /// A root rotation awaiting signatures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<RootStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<Published>,
    pub targets: Vec<Offer>,
}

/// What a publisher's repository holds (expiry is reported, not enforced).
pub fn status(repo: &Path) -> Result<RepositoryStatus> {
    let (newest, root_path) = latest_root(repo)?;
    let root = read_root(&root_path)?;
    let root_status = root_status(&root_path, &root, previous_root(repo, newest)?.as_ref(), false);
    let draft = match newest_root_in(&draft_dir(repo)) {
        Some((_, path)) => Some(root_status_of_draft(&path, &root)?),
        None => None,
    };
    let loaded = block_on(load_as_publisher(repo, newest))??;
    Ok(match loaded {
        None => RepositoryStatus { root: root_status, draft, published: None, targets: vec![] },
        Some((r, under)) => RepositoryStatus {
            published: Some(Published {
                verified_under_root: under,
                targets_version: r.targets().signed.version.get(),
                targets_expires: r.targets().signed.expires.to_string(),
                snapshot_version: r.snapshot().signed.version.get(),
                snapshot_expires: r.snapshot().signed.expires.to_string(),
                timestamp_version: r.timestamp().signed.version.get(),
                timestamp_expires: r.timestamp().signed.expires.to_string(),
                valid_until: earliest(&[root.signed.expires, r.targets().signed.expires, r.snapshot().signed.expires, r.timestamp().signed.expires]),
            }),
            root: root_status,
            draft,
            targets: offers(&r, None, None, None),
        },
    })
}

fn root_status_of_draft(path: &Path, current: &Signed<Root>) -> Result<RootStatus> {
    Ok(root_status(path, &read_root(path)?, Some(current), true))
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// One signed version available to a client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Offer {
    pub target: String,
    pub version: String,
    pub channel: String,
    pub platform: String,
    pub length: u64,
    pub sha256: String,
    pub rollout_percent: u8,
    pub recommended: bool,
    /// Whether this installation falls within the rollout percentage (client side only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_rollout: Option<bool>,
}

fn offers(repo: &Repository, channel: Option<&str>, platform: Option<&str>, installation: Option<&str>) -> Vec<Offer> {
    let mut list: Vec<Offer> = repo
        .all_targets()
        .filter_map(|(name, target)| {
            let info = info_of(target)?;
            if channel.is_some_and(|c| c != info.channel) || platform.is_some_and(|p| p != info.platform) {
                return None;
            }
            Some(Offer {
                target: name.raw().to_owned(),
                in_rollout: installation.map(|id| in_rollout(id, &info.version, info.rollout_percent)),
                version: info.version,
                channel: info.channel,
                platform: info.platform,
                length: target.length,
                sha256: sha256_of(target),
                rollout_percent: info.rollout_percent,
                recommended: info.recommended,
            })
        })
        .collect();
    list.sort_by(|a, b| {
        let key = |o: &Offer| (o.channel.clone(), o.platform.clone(), semver::Version::parse(&o.version).ok());
        key(a).cmp(&key(b))
    });
    list
}

/// Deterministic and private: the installation's random identifier never leaves it.
pub fn in_rollout(installation: &str, version: &str, percent: u8) -> bool {
    let mut hasher = Sha256::new();
    hasher.update(ROLLOUT_CONTEXT);
    hasher.update([0]);
    hasher.update(installation.as_bytes());
    hasher.update([0]);
    hasher.update(version.as_bytes());
    let digest = hasher.finalize();
    let bucket = u16::from_be_bytes([digest[0], digest[1]]) % 100;
    u32::from(bucket) < u32::from(percent)
}

pub struct ClientOptions<'a> {
    /// An `https://` address, a repository directory or a `file://` URL (for example on
    /// removable media).
    pub repo: &'a str,
    /// Accept a plain `http://` address beyond this machine (only on a network you trust).
    pub allow_http: bool,
    /// Root metadata obtained separately from the repository (installer, paper fingerprint).
    pub trusted_root: &'a Path,
    /// Update state: TUF datastore (rollback protection) and the installation identifier.
    pub state: &'a Path,
    pub channel: &'a str,
    pub platform: &'a str,
    pub installed: &'a str,
    /// Disable expiry checks (freeze protection) for long-offline sites; reported in the output.
    pub allow_expired: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub repository: String,
    pub root_version: u64,
    pub targets_version: u64,
    pub snapshot_version: u64,
    pub timestamp_version: u64,
    pub timestamp_expires: String,
    pub expiry_enforced: bool,
    pub channel: String,
    pub platform: String,
    pub installed: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended: Option<Offer>,
    pub available: Vec<Offer>,
    /// `up-to-date`, `update`, `sanctioned-rollback`, `not-in-rollout` or `none-for-platform`.
    pub action: String,
    pub explanation: String,
}

/// Where a client reads the repository: a local directory, or an address ending in `/`.
#[derive(Debug, PartialEq)]
enum Location {
    Local(PathBuf),
    Remote(url::Url),
}

fn location(repo: &str, allow_http: bool) -> Result<Location> {
    let lower = repo.to_ascii_lowercase();
    if lower.starts_with("file://") {
        let url = url::Url::parse(repo).map_err(|e| Error::new(Code::Usage, format!("{repo}: {e}")))?;
        return url.to_file_path().map(Location::Local).map_err(|_| Error::new(Code::Usage, format!("{repo} is not a local file URL")));
    }
    if lower.starts_with("https://") || lower.starts_with("http://") {
        let mut url = url::Url::parse(repo).map_err(|e| Error::new(Code::Usage, format!("{repo}: {e}")))?;
        if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
            return Err(Error::new(Code::Usage, format!("{repo}: give the repository address without credentials, query or fragment")));
        }
        let loopback = match url.host() {
            Some(url::Host::Ipv4(a)) => a.is_loopback(),
            Some(url::Host::Ipv6(a)) => a.is_loopback(),
            Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
            None => false,
        };
        if url.scheme() == "http" && !loopback && !allow_http {
            return Err(Error::new(
                Code::HttpNotAllowed,
                format!("{repo}: plain HTTP is refused except on this machine; use HTTPS, or --allow-http on a network you trust"),
            ));
        }
        if !url.path().ends_with('/') {
            let path = format!("{}/", url.path());
            url.set_path(&path);
        }
        return Ok(Location::Remote(url));
    }
    if repo.contains("://") {
        return Err(Error::new(Code::Usage, format!("{repo}: update repositories are https:// addresses, directories or file:// URLs")));
    }
    Ok(Location::Local(PathBuf::from(repo)))
}

fn installation_id(state: &Path) -> Result<String> {
    let path = state.join("installation-id");
    if let Ok(text) = std::fs::read_to_string(&path) {
        let id = text.trim().to_owned();
        if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(id);
        }
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error::new(Code::Internal, format!("secure random source failed: {e}")))?;
    let id = hex::encode(bytes);
    write_atomic(&path, id.as_bytes())?;
    Ok(id)
}

/// The root that verification starts from (TUF 5.2): the newest root this installation verified
/// before, kept in its update state, unless the supplied one is newer. Starting again from an
/// older root would let a mirror that hides newer root versions hold the client on retired keys.
fn starting_root(trusted_root: &Path, datastore: &Path) -> Result<(Vec<u8>, Option<u64>)> {
    let given = std::fs::read(trusted_root).map_err(|e| io(trusted_root, e))?;
    let version = |bytes: &[u8]| serde_json::from_slice::<Signed<Root>>(bytes).ok().map(|r| r.signed.version.get());
    let given_version =
        version(&given).ok_or_else(|| Error::new(Code::UpdateVerificationFailed, format!("{} is not TUF root metadata", trusted_root.display())))?;
    if let Ok(kept) = std::fs::read(datastore.join("root.json")) {
        if let Some(v) = version(&kept).filter(|v| *v > given_version) {
            return Ok((kept, Some(v)));
        }
    }
    Ok((given, None))
}

async fn load_as_client(opts: &ClientOptions<'_>) -> std::result::Result<Repository, Error> {
    let (meta, targets, transport) = match location(opts.repo, opts.allow_http)? {
        Location::Local(dir) => {
            let (meta, targets) = urls(&dir)?;
            (meta, targets, ClientTransport::Files)
        }
        Location::Remote(base) => {
            let join = |p: &str| base.join(p).map_err(|e| Error::new(Code::Usage, format!("{}: {e}", opts.repo)));
            (join("metadata/")?, join("targets/")?, ClientTransport::Http(HttpTransport::new()))
        }
    };
    let datastore = opts.state.join("tuf");
    std::fs::create_dir_all(&datastore).map_err(|e| io(&datastore, e))?;
    let (root, kept_version) = starting_root(opts.trusted_root, &datastore)?;
    RepositoryLoader::new(&root, meta, targets)
        .transport(transport)
        .datastore(datastore.clone())
        .expiration_enforcement(if opts.allow_expired { ExpirationEnforcement::Unsafe } else { ExpirationEnforcement::Safe })
        .load()
        .await
        .map_err(|e| {
            let mut err = tough_error(e);
            if let Some(version) = kept_version {
                err.message.push_str(&format!(
                    " (verification started from root version {version}, verified earlier and kept in {}; if the project adopted a new root lineage, use a new --state directory)",
                    datastore.join("root.json").display()
                ));
            }
            err
        })
}

fn evaluate(opts: &ClientOptions<'_>, repo: &Repository) -> Result<UpdateStatus> {
    let installed = parse_version(opts.installed)?;
    let id = installation_id(opts.state)?;
    let available = offers(repo, Some(opts.channel), Some(opts.platform), Some(&id));
    let recommended = available.iter().find(|o| o.recommended).cloned();
    let (action, explanation) = match &recommended {
        None if available.is_empty() => ("none-for-platform", format!("no signed version exists for {}/{}", opts.channel, opts.platform)),
        None => ("up-to-date", "the publisher recommends no version for this channel and platform".to_owned()),
        Some(r) => {
            let version = parse_version(&r.version)?;
            if version == installed {
                ("up-to-date", format!("{} is the recommended version", r.version))
            } else if r.in_rollout == Some(false) {
                ("not-in-rollout", format!("{} is rolled out to {}% of installations, not yet to this one", r.version, r.rollout_percent))
            } else if version > installed {
                ("update", format!("update from {} to {}", opts.installed, r.version))
            } else {
                ("sanctioned-rollback", format!("the signed metadata recommends returning from {} to {}", opts.installed, r.version))
            }
        }
    };
    Ok(UpdateStatus {
        repository: opts.repo.to_owned(),
        root_version: repo.root().signed.version.get(),
        targets_version: repo.targets().signed.version.get(),
        snapshot_version: repo.snapshot().signed.version.get(),
        timestamp_version: repo.timestamp().signed.version.get(),
        timestamp_expires: repo.timestamp().signed.expires.to_string(),
        expiry_enforced: !opts.allow_expired,
        channel: opts.channel.to_owned(),
        platform: opts.platform.to_owned(),
        installed: opts.installed.to_owned(),
        recommended,
        available,
        action: action.into(),
        explanation,
    })
}

/// Verify the repository and report what this installation should do.
pub fn check(opts: &ClientOptions<'_>) -> Result<UpdateStatus> {
    check_label("channel", opts.channel)?;
    check_label("platform", opts.platform)?;
    let repo = block_on(load_as_client(opts))??;
    evaluate(opts, &repo)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FetchSummary {
    pub status: UpdateStatus,
    pub version: String,
    pub target: String,
    pub length: u64,
    pub sha256: String,
    pub output: String,
    pub sanctioned_rollback: bool,
    pub next_step: String,
}

/// Verify and write one signed artifact: the recommended version (subject to the staged
/// rollout) or an explicit `version`. A version older than the installed one is written only
/// when the signed metadata recommends it, or with `allow_downgrade`.
pub fn fetch(opts: &ClientOptions<'_>, version: Option<&str>, output: &Path, allow_downgrade: bool) -> Result<FetchSummary> {
    check_label("channel", opts.channel)?;
    check_label("platform", opts.platform)?;
    if is_occupied(output) {
        return Err(Error::new(Code::DestinationExists, format!("{} already exists", output.display())));
    }
    let rt = runtime()?;
    let repo = rt.block_on(load_as_client(opts))?;
    let status = evaluate(opts, &repo)?;
    let chosen = match version {
        Some(v) => status
            .available
            .iter()
            .find(|o| o.version == v)
            .cloned()
            .ok_or_else(|| Error::new(Code::UpdateNotFound, format!("version {v} is not published for {}/{}", opts.channel, opts.platform)))?,
        None => {
            let r = status.recommended.clone().ok_or_else(|| Error::new(Code::UpdateNotFound, status.explanation.clone()))?;
            if r.in_rollout == Some(false) {
                return Err(Error::new(
                    Code::UpdateNotInRollout,
                    format!("{}; choose it explicitly with --version {} to override", status.explanation, r.version),
                ));
            }
            r
        }
    };
    let older = parse_version(&chosen.version)? < parse_version(opts.installed)?;
    let sanctioned = older && chosen.recommended;
    if older && !sanctioned && !allow_downgrade {
        return Err(Error::new(
            Code::UpdateDowngradeRefused,
            format!(
                "{} is older than the installed {} and the signed metadata does not recommend it; use --allow-downgrade only for a deliberate rollback",
                chosen.version, opts.installed
            ),
        ));
    }
    let name = TargetName::new(chosen.target.clone()).map_err(tough_error)?;
    let bytes = rt.block_on(async {
        let stream = repo.read_target(&name).await.map_err(tough_error)?;
        let stream = stream.ok_or_else(|| Error::new(Code::UpdateNotFound, format!("{} is not listed in the signed targets", chosen.target)))?;
        stream.into_vec().await.map_err(tough_error)
    })?;
    write_new(output, &bytes)?;
    Ok(FetchSummary {
        version: chosen.version.clone(),
        target: chosen.target.clone(),
        length: chosen.length,
        sha256: chosen.sha256.clone(),
        output: output.display().to_string(),
        sanctioned_rollback: sanctioned,
        next_step: "The file's length and hashes match the signed metadata. Stop the node, keep the current program as the rollback copy, install this one, run `4eve doctor` and `4eve audit --collection <c>`, then restart (docs/OPERATOR.md, application updates).".into(),
        status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollout_is_deterministic_and_bounded() {
        assert!(!in_rollout("abc", "1.0.0", 0), "0% includes nobody");
        assert!(in_rollout("abc", "1.0.0", 100), "100% includes everybody");
        assert_eq!(in_rollout("abc", "1.0.0", 37), in_rollout("abc", "1.0.0", 37));
        let included = (0..1000).filter(|i| in_rollout(&format!("installation-{i}"), "1.2.0", 25)).count();
        assert!((150..350).contains(&included), "about a quarter of installations: {included}");
    }

    #[test]
    fn labels_and_versions_are_validated() {
        assert!(check_label("channel", "stable").is_ok());
        assert!(check_label("channel", "Stable").is_err());
        assert!(check_label("platform", "../x").is_err());
        assert!(parse_version("1.2.3").is_ok());
        assert!(parse_version("1.2").is_err());
    }

    #[test]
    fn repositories_are_read_from_https_and_plain_http_only_on_this_machine() {
        let remote = |s: &str| url::Url::parse(s).map(Location::Remote).expect("url");
        assert_eq!(location("https://updates.example.org/repo", false).expect("https"), remote("https://updates.example.org/repo/"));
        for local in ["http://127.0.0.1:8080/repo/", "http://localhost/repo/", "http://[::1]/repo/"] {
            assert_eq!(location(local, false).expect("loopback"), remote(local));
        }
        assert_eq!(location("http://updates.example.org/repo", false).map_err(|e| e.code), Err(Code::HttpNotAllowed));
        assert_eq!(location("http://updates.example.org/repo", true).expect("allowed"), remote("http://updates.example.org/repo/"));
        for refused in ["ftp://updates.example.org/repo", "https://user:secret@updates.example.org/repo", "https://updates.example.org/repo?channel=x"] {
            assert_eq!(location(refused, false).map_err(|e| e.code), Err(Code::Usage), "{refused}");
        }
        assert_eq!(location("E:\\media\\repo", false).expect("dir"), Location::Local(PathBuf::from("E:\\media\\repo")));
    }

    #[test]
    fn http_answers_for_missing_files_are_reported_as_missing() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr");
        let answers = ["404 Not Found", "410 Gone", "403 Forbidden", "500 Internal Server Error"];
        std::thread::spawn(move || {
            for (mut stream, status) in listener.incoming().flatten().zip(answers) {
                let _ = stream.read(&mut [0u8; 2048]);
                let _ = stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
            }
        });
        let transport = HttpTransport::new();
        let url = url::Url::parse(&format!("http://{address}/metadata/2.root.json")).expect("url");
        let kinds: Vec<TransportErrorKind> = runtime().expect("runtime").block_on(async {
            let mut kinds = Vec::new();
            for _ in answers {
                kinds.push(transport.fetch(url.clone()).await.err().expect("an error").kind());
            }
            kinds
        });
        use TransportErrorKind::{FileNotFound, Other};
        assert_eq!(kinds, [FileNotFound, FileNotFound, FileNotFound, Other]);
    }

    #[test]
    fn an_interrupted_artifact_copy_is_replaced_and_a_changed_file_never_placed() {
        let dir = tempfile::tempdir().expect("tmp");
        let artifact = dir.path().join("build.bin");
        std::fs::write(&artifact, b"complete artifact bytes").expect("write");
        let target = runtime().expect("runtime").block_on(Target::from_path(&artifact)).expect("target");
        let name = TargetName::new("stable-test-os-1.0.0-build.bin").expect("name");
        let repo = dir.path().join("repo");
        let placed = targets_dir(&repo).join(format!("{}.{}", sha256_of(&target), name.resolved()));
        std::fs::create_dir_all(targets_dir(&repo)).expect("mkdir");
        std::fs::write(&placed, b"complete art").expect("partial");
        install_target(&artifact, &repo, &name, &target).expect("replace the partial copy");
        assert_eq!(std::fs::read(&placed).expect("placed"), b"complete artifact bytes");
        install_target(&artifact, &repo, &name, &target).expect("a complete copy is kept");
        std::fs::remove_file(&placed).expect("remove");
        std::fs::write(&artifact, b"changed after hashing!!").expect("change");
        assert!(install_target(&artifact, &repo, &name, &target).is_err());
        assert!(!placed.exists(), "a file that changed after it was hashed never reaches the repository");
    }
}
