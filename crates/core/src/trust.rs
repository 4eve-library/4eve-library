//! Trust references and release authentication.
//!
//! A trust reference is supplied separately from the bundle it verifies. Keys
//! that arrive inside a bundle are never trusted on their own: a delegate key
//! counts only through a delegation signed by the anchor's custodian keys.

use crate::clock::Timestamp;
use crate::digest::Sha256Digest;
use crate::error::{Code, Error, Finding, Result, Severity};
use crate::model::{
    DELEGATION_CONTEXT, DELEGATION_SCOPE_ROUTINE, DELEGATION_SIGNED_PATH, DelegationDoc, ReleaseDoc, SIGNATURE_CONTEXT, SignatureDoc, TrustAnchor, TrustDoc,
    TrustedKey, check_schema, schema,
};
use crate::signing::{key_id_for, parse_public_key, verify_with_context};
use crate::strict_json::{self, Limits};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

impl TrustDoc {
    /// Load `trust.json` from a file or from a directory that contains it.
    pub fn load(path: &Path) -> Result<TrustDoc> {
        let file = if path.is_dir() { path.join("trust.json") } else { path.to_path_buf() };
        let bytes = std::fs::read(&file).map_err(|e| Error::new(Code::TrustInvalid, format!("cannot read trust reference {}: {e}", file.display())))?;
        Self::from_bytes(&bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<TrustDoc> {
        let doc: TrustDoc = strict_json::parse_typed(bytes, &Limits::DOCUMENT)
            .map_err(|e| Error::new(if e.code == Code::SchemaInvalid { Code::TrustInvalid } else { e.code }, e.message))?;
        check_schema(&doc.schema, schema::TRUST)?;
        for anchor in &doc.anchors {
            anchor.validate()?;
        }
        Ok(doc)
    }

    pub fn anchor_for(&self, collection_id: &str) -> Option<&TrustAnchor> {
        self.anchors.iter().find(|a| a.collection_id == collection_id)
    }
}

impl TrustAnchor {
    pub fn validate(&self) -> Result<()> {
        if self.threshold == 0 {
            return Err(Error::new(Code::TrustInvalid, "threshold must be at least 1"));
        }
        if self.keys.is_empty() && self.pinned_release.is_none() {
            return Err(Error::new(Code::TrustInvalid, "an anchor needs keys or a pinned release"));
        }
        for key in &self.keys {
            let public = parse_public_key(&key.public_key)?;
            if key_id_for(&public) != key.key_id {
                return Err(Error::new(Code::TrustInvalid, format!("key_id {} does not match its public key", key.key_id)));
            }
        }
        Ok(())
    }

    /// The same anchor for authenticating releases *below* the active one. `min_sequence` is a
    /// rollback floor for the release a reader activates; earlier releases kept as history
    /// are evidence of succession and must still authenticate by signature, not by the floor.
    pub fn for_history(&self) -> TrustAnchor {
        TrustAnchor { min_sequence: None, ..self.clone() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureStatus {
    ValidTrusted,
    /// A valid signature by a delegate key, accepted through an authenticated delegation.
    ValidDelegate,
    UntrustedKey,
    /// A key listed in the anchor without the `release` role (for example a delegate key).
    NotCustodian,
    Invalid,
    DigestMismatch,
    Revoked,
    OutsideValidity,
    Malformed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignatureCheck {
    pub file: String,
    pub key_id: Option<String>,
    pub signer: Option<String>,
    pub status: SignatureStatus,
}

/// A delegation document with its custodian signatures, as carried next to a release
/// (`releases/<n>/delegation/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationEvidence {
    pub path: String,
    pub document: Vec<u8>,
    /// Custodian signature files: (path, bytes).
    pub signatures: Vec<(String, Vec<u8>)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelegationCheck {
    pub document: String,
    pub sha256: Sha256Digest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegate_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<Timestamp>,
    /// Distinct custodian keys whose signatures over the delegation count.
    pub custodian_signers: usize,
    pub threshold: u32,
    pub checks: Vec<SignatureCheck>,
    /// The delegation authenticated and its delegate validly signed the release.
    pub accepted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Authentication {
    pub authenticated: bool,
    /// `signatures`, `delegation`, `pinned_digest`, or a combination joined by `_and_`.
    pub method: Option<String>,
    /// Distinct custodian keys whose signatures over the manifest count.
    pub valid_signers: usize,
    pub threshold: u32,
    pub checks: Vec<SignatureCheck>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation: Option<DelegationCheck>,
    pub findings: Vec<Finding>,
}

/// The outcome of checking one delegation against an anchor (and, optionally, a release).
pub struct DelegationOutcome {
    /// Present only when the delegation authenticates and the release (if given) is in scope.
    pub doc: Option<DelegationDoc>,
    pub check: DelegationCheck,
    pub findings: Vec<Finding>,
}

#[derive(Default)]
struct Evaluation {
    checks: Vec<SignatureCheck>,
    findings: Vec<Finding>,
    /// Public keys of distinct custodians whose signatures count.
    signers: BTreeSet<String>,
    /// Every signed digest seen per public key (equivocation evidence).
    digests_by_key: BTreeMap<String, BTreeSet<String>>,
    /// Parsed signature documents with the index of their check.
    parsed: Vec<(usize, SignatureDoc)>,
    /// Checks of keys absent from the anchor or listed without the `release` role; the caller
    /// reports them (one may be a delegate whose delegation authenticates).
    untrusted: Vec<usize>,
}

/// Evaluate detached signatures over `bytes` in `context` against the anchor's keys. A key counts
/// when it holds the `release` role, verifies strictly, is not revoked and `at` lies within its
/// validity.
fn evaluate_signatures(
    anchor: &TrustAnchor,
    context: &str,
    signed_path: &str,
    bytes: &[u8],
    at: Timestamp,
    files: &[(String, Vec<u8>)],
    mismatch_is_error: bool,
) -> Evaluation {
    let digest = Sha256Digest::of_bytes(bytes);
    let keys: BTreeMap<&str, &TrustedKey> = anchor.keys.iter().map(|k| (k.public_key.as_str(), k)).collect();
    let mut e = Evaluation::default();
    for (file, raw) in files {
        let parsed: Result<SignatureDoc> =
            strict_json::parse_typed(raw, &Limits::DOCUMENT).and_then(|d: SignatureDoc| check_schema(&d.schema, schema::SIGNATURE).map(|_| d));
        let doc = match parsed {
            Ok(d) if d.algorithm == "ed25519" && d.context == context => d,
            Ok(_) => {
                e.findings.push(Finding::warning(Code::SignatureInvalid, file, "unsupported algorithm or context"));
                e.checks.push(SignatureCheck { file: file.clone(), key_id: None, signer: None, status: SignatureStatus::Malformed });
                continue;
            }
            Err(err) => {
                e.findings.push(Finding::warning(err.code, file, format!("unreadable signature file: {}", err.message)));
                e.checks.push(SignatureCheck { file: file.clone(), key_id: None, signer: None, status: SignatureStatus::Malformed });
                continue;
            }
        };
        let index = e.checks.len();
        let trusted = keys.get(doc.public_key.as_str()).copied();
        e.digests_by_key.entry(doc.public_key.clone()).or_default().insert(doc.signed_sha256.hex().to_owned());
        e.parsed.push((index, doc.clone()));
        let mut record = |status: SignatureStatus, finding: Option<(Code, Severity, String)>| {
            if let Some((code, severity, message)) = finding {
                e.findings.push(Finding { code, severity, subject: file.clone(), message });
            }
            e.checks.push(SignatureCheck { file: file.clone(), key_id: Some(doc.key_id.clone()), signer: trusted.and_then(|k| k.name.clone()), status });
        };
        if doc.signed_path != signed_path || doc.signed_sha256 != digest {
            let severity = if trusted.is_some() && mismatch_is_error { Severity::Error } else { Severity::Warning };
            record(
                SignatureStatus::DigestMismatch,
                Some((
                    Code::SignatureDigestMismatch,
                    severity,
                    format!("signature covers {} {}, not the document present", doc.signed_path, doc.signed_sha256),
                )),
            );
            continue;
        }
        let Some(key) = trusted else {
            record(SignatureStatus::UntrustedKey, None);
            e.untrusted.push(index);
            continue;
        };
        let Ok(public) = parse_public_key(&key.public_key) else {
            record(SignatureStatus::Malformed, Some((Code::TrustInvalid, Severity::Error, "trusted key is malformed".to_owned())));
            continue;
        };
        if verify_with_context(&public, &doc.signature, context, bytes).is_err() {
            record(SignatureStatus::Invalid, Some((Code::SignatureInvalid, Severity::Error, "signature does not verify".to_owned())));
            continue;
        }
        if !key.counts_toward_threshold() {
            record(SignatureStatus::NotCustodian, None);
            e.untrusted.push(index);
            continue;
        }
        if key.revoked_at.is_some() {
            record(SignatureStatus::Revoked, Some((Code::SignatureKeyRevoked, Severity::Warning, format!("key {} is revoked", key.key_id))));
            continue;
        }
        if key.valid_from.is_some_and(|f| at < f) || key.valid_until.is_some_and(|u| at > u) {
            record(
                SignatureStatus::OutsideValidity,
                Some((Code::SignatureKeyExpired, Severity::Warning, format!("signing time {} is outside the key validity", at.format()))),
            );
            continue;
        }
        e.signers.insert(key.public_key.clone());
        record(SignatureStatus::ValidTrusted, None);
    }
    e
}

/// Check a delegation document against a trust anchor: schema, collection, scope, delegate key
/// and at least `threshold` distinct custodian signatures valid at the delegation's creation
/// time. With a release, also check that the release lies within the delegation's validity
/// period and scope. A delegate key revoked in the anchor never counts.
pub fn check_delegation(anchor: &TrustAnchor, evidence: &DelegationEvidence, release: Option<&ReleaseDoc>) -> DelegationOutcome {
    let mut check = DelegationCheck {
        document: evidence.path.clone(),
        sha256: Sha256Digest::of_bytes(&evidence.document),
        delegate_key_id: None,
        delegate: None,
        valid_from: None,
        valid_until: None,
        custodian_signers: 0,
        threshold: anchor.threshold,
        checks: Vec::new(),
        accepted: false,
    };
    let mut findings = Vec::new();
    let subject = evidence.path.as_str();
    let parsed =
        strict_json::parse_typed::<DelegationDoc>(&evidence.document, &Limits::DOCUMENT).and_then(|d| check_schema(&d.schema, schema::DELEGATION).map(|_| d));
    let doc = match parsed {
        Ok(d) => d,
        Err(e) => {
            let code = if e.code == Code::SchemaUnsupportedVersion { e.code } else { Code::DelegationInvalid };
            findings.push(Finding::error(code, subject, format!("unreadable delegation: {}", e.message)));
            return DelegationOutcome { doc: None, check, findings };
        }
    };
    check.delegate_key_id = Some(doc.delegate.key_id.clone());
    check.delegate = doc.delegate.name.clone();
    check.valid_from = Some(doc.valid_from);
    check.valid_until = Some(doc.valid_until);
    if doc.collection_id != anchor.collection_id {
        findings.push(Finding::error(
            Code::DelegationInvalid,
            subject,
            format!("delegation is for collection {}, not {}", doc.collection_id, anchor.collection_id),
        ));
    }
    if doc.scope != DELEGATION_SCOPE_ROUTINE {
        findings.push(Finding::error(Code::DelegationInvalid, subject, format!("unknown delegation scope {:?}", doc.scope)));
    }
    if !parse_public_key(&doc.delegate.public_key).is_ok_and(|pk| key_id_for(&pk) == doc.delegate.key_id) {
        findings.push(Finding::error(Code::DelegationInvalid, subject, "the delegate key_id does not match its public key"));
    }
    if doc.valid_until < doc.valid_from || doc.audiences.is_empty() {
        findings.push(Finding::error(Code::DelegationInvalid, subject, "the delegation has an empty validity period or no audience"));
    }
    let mut eval = evaluate_signatures(anchor, DELEGATION_CONTEXT, DELEGATION_SIGNED_PATH, &evidence.document, doc.created, &evidence.signatures, false);
    for &index in &eval.untrusted {
        let check = &eval.checks[index];
        eval.findings.push(Finding::warning(
            Code::SignatureUntrustedKey,
            &check.file,
            format!("key {} is not a custodian key of the trust reference", check.key_id.as_deref().unwrap_or("?")),
        ));
    }
    findings.append(&mut eval.findings);
    check.custodian_signers = eval.signers.len();
    check.checks = eval.checks;
    if eval.signers.len() < anchor.threshold as usize {
        findings.push(Finding::error(
            Code::DelegationInvalid,
            subject,
            format!("{} of {} required custodian signatures over the delegation", eval.signers.len(), anchor.threshold),
        ));
    }
    if anchor.keys.iter().any(|k| k.public_key == doc.delegate.public_key && k.revoked_at.is_some()) {
        findings.push(Finding::error(Code::DelegationRevoked, subject, format!("delegate key {} is revoked in the trust reference", doc.delegate.key_id)));
    }
    if let Some(release) = release {
        if !doc.audiences.contains(&release.audience) {
            findings.push(Finding::error(
                Code::DelegationScopeExceeded,
                subject,
                format!("audience {:?} is outside the delegation ({:?})", release.audience, doc.audiences),
            ));
        }
        if release.sequence <= doc.after_sequence {
            findings.push(Finding::error(
                Code::DelegationScopeExceeded,
                subject,
                format!("release {} is not after release {}, where the delegation begins", release.sequence, doc.after_sequence),
            ));
        }
        if release.successor_of != doc.successor_of {
            findings.push(Finding::error(Code::DelegationScopeExceeded, subject, "the release's succession link differs from the delegation's"));
        }
        if release.created < doc.valid_from || release.created > doc.valid_until {
            findings.push(Finding::error(
                Code::DelegationExpired,
                subject,
                format!("release time {} is outside {}..{}", release.created.format(), doc.valid_from.format(), doc.valid_until.format()),
            ));
        }
    }
    let blocking = findings.iter().any(|f| f.severity == Severity::Error);
    DelegationOutcome { doc: (!blocking).then_some(doc), check, findings }
}

/// Authenticate one release manifest against a trust anchor: by `threshold` custodian
/// signatures, by a delegate's signature under an authenticated delegation, or by a digest
/// pinned in the trust reference.
pub fn authenticate_release(
    anchor: &TrustAnchor,
    manifest_path: &str,
    manifest: &[u8],
    release: &ReleaseDoc,
    signatures: &[(String, Vec<u8>)],
    delegations: &[DelegationEvidence],
) -> Authentication {
    let digest = Sha256Digest::of_bytes(manifest);
    let mut findings = Vec::new();
    let subject = manifest_path.to_owned();

    if release.collection.id != anchor.collection_id {
        findings.push(Finding::error(Code::TrustNoAnchor, &subject, "release belongs to a different collection than the trust anchor"));
    }
    if let Some(min) = anchor.min_sequence {
        if release.sequence < min {
            findings.push(Finding::error(Code::ReleaseRollback, &subject, format!("sequence {} is below the trusted minimum {min}", release.sequence)));
        }
    }
    let mut pin_ok = false;
    if let Some(pin) = &anchor.pinned_release {
        if pin.sequence == release.sequence {
            if pin.sha256 == digest {
                pin_ok = true;
            } else {
                findings.push(Finding::error(
                    Code::TrustPinnedDigestMismatch,
                    &subject,
                    format!("manifest digest {digest} differs from the trusted reference {}", pin.sha256),
                ));
            }
        }
    }

    let mut eval = evaluate_signatures(anchor, SIGNATURE_CONTEXT, manifest_path, manifest, release.created, signatures, true);
    findings.append(&mut eval.findings);
    let mut conflicted: BTreeSet<String> =
        anchor.keys.iter().filter(|k| eval.digests_by_key.get(&k.public_key).is_some_and(|d| d.len() > 1)).map(|k| k.public_key.clone()).collect();
    let sig_ok = eval.signers.len() >= anchor.threshold as usize;

    // A delegate's signature counts only through a delegation authenticated by the custodians.
    let mut delegation = None;
    let mut delegated = false;
    let mut rejected: Vec<Finding> = Vec::new();
    if !sig_ok {
        for evidence in delegations {
            let mut outcome = check_delegation(anchor, evidence, Some(release));
            if let Some(doc) = &outcome.doc {
                let signed = eval.parsed.iter().find(|(_, sig)| {
                    sig.public_key == doc.delegate.public_key
                        && sig.signed_path == manifest_path
                        && sig.signed_sha256 == digest
                        && parse_public_key(&sig.public_key).is_ok_and(|pk| verify_with_context(&pk, &sig.signature, SIGNATURE_CONTEXT, manifest).is_ok())
                });
                match signed {
                    Some((index, _)) => {
                        let index = *index;
                        eval.checks[index].status = SignatureStatus::ValidDelegate;
                        eval.checks[index].signer = doc.delegate.name.clone();
                        eval.untrusted.retain(|i| *i != index);
                        if eval.digests_by_key.get(&doc.delegate.public_key).is_some_and(|d| d.len() > 1) {
                            conflicted.insert(doc.delegate.public_key.clone());
                        }
                        outcome.check.accepted = true;
                    }
                    None => outcome.findings.push(Finding::error(
                        Code::DelegationInvalid,
                        &evidence.path,
                        "the delegate named by this delegation did not sign this release",
                    )),
                }
            }
            if outcome.check.accepted {
                findings.extend(outcome.findings);
                delegation = Some(outcome.check);
                delegated = true;
                break;
            }
            rejected.extend(outcome.findings);
            delegation = Some(outcome.check);
        }
        if !delegated {
            findings.extend(rejected);
        }
    }
    for &index in &eval.untrusted {
        let check = &eval.checks[index];
        findings.push(Finding::warning(
            Code::SignatureUntrustedKey,
            &check.file,
            format!("key {} is not a custodian key of the trust reference", check.key_id.as_deref().unwrap_or("?")),
        ));
    }
    for key in &conflicted {
        let id = anchor.keys.iter().find(|k| &k.public_key == key).map(|k| k.key_id.clone()).unwrap_or_else(|| "delegate".to_owned());
        let count = eval.digests_by_key.get(key).map_or(0, BTreeSet::len);
        findings.push(Finding::error(Code::SignatureConflict, &subject, format!("key {id} signed {count} different manifests for this release")));
    }

    if !sig_ok && !delegated && !pin_ok {
        let code = if signatures.is_empty() { Code::SignatureMissing } else { Code::SignatureThresholdNotMet };
        findings.push(Finding::error(code, &subject, format!("{} of {} required trusted signatures", eval.signers.len(), anchor.threshold)));
    }
    let blocking = findings.iter().any(|f| f.severity == Severity::Error);
    let parts: Vec<&str> =
        [(sig_ok, "signatures"), (delegated, "delegation"), (pin_ok, "pinned_digest")].iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect();
    Authentication {
        authenticated: !blocking && (sig_ok || delegated || pin_ok),
        method: (!parts.is_empty()).then(|| parts.join("_and_")),
        valid_signers: eval.signers.len(),
        threshold: anchor.threshold,
        checks: eval.checks,
        delegation,
        findings,
    }
}
