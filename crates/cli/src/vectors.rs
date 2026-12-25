//! Public conformance test vectors and the error-code registry.
//!
//! Vectors are generated deterministically from fixed keys (labeled TEST ONLY),
//! a fixed clock and fixed content, so any implementation can check itself
//! against the same bytes.

use crate::common::Out;
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_core::fsutil::{is_occupied, write_atomic, write_new};
use four_eve_core::ids::{derived_id, prefix};
use four_eve_core::model::*;
use four_eve_core::signing::KeyPair;
use four_eve_core::strict_json;
use four_eve_core::writer::{ReleaseInput, SupportFile, build_release, write_release};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const TIME: &str = "2026-01-01T00:00:00Z";
const CONTENT: &[u8] = b"Hello from a 4Eve test vector.\n";
const README: &[u8] = b"4Eve Library public test vector. TEST ONLY - keys in these vectors are public and must never be trusted for real collections.\n";

pub fn error_codes(output: Option<&Path>, out: &Out) -> Result<u8> {
    let list: Vec<Value> = Code::ALL.iter().map(|c| json!({"code": c.as_str(), "exit_code": c.exit_code(), "description": c.description()})).collect();
    let doc = json!({"schema": "4eve.error-codes/1", "exit_codes": {
        "0": "ok", "1": "failure", "2": "usage", "3": "verification failed", "4": "incomplete or partial", "5": "denied by policy",
        "6": "conflict", "7": "insufficient resources", "8": "destination exists", "9": "unsupported", "10": "interrupted", "11": "not found", "12": "invalid input"
    }, "codes": list});
    let bytes = strict_json::to_document_bytes(&doc)?;
    match output {
        Some(path) => {
            write_atomic(path, &bytes)?;
            out.emit(&json!({"written": path}), || format!("Wrote {} codes to {}", Code::ALL.len(), path.display()));
        }
        None => print!("{}", String::from_utf8_lossy(&bytes)),
    }
    Ok(exit::OK)
}

fn t() -> Timestamp {
    Timestamp::parse(TIME).unwrap_or(Timestamp(0))
}

fn key() -> KeyPair {
    KeyPair::test_only("vector-curator-1")
}

fn collection_id() -> String {
    derived_id(prefix::COLLECTION, &["4eve-test-vectors"])
}

struct Spec {
    records: Vec<Record>,
    files: Vec<SupportFile>,
    withdrawn: Vec<WithdrawnEntry>,
}

fn base_records(grant_actions: &[&str]) -> Vec<Record> {
    let cid = collection_id();
    let work = derived_id(prefix::WORK, &[&cid, "hello"]);
    let edition = derived_id(prefix::EDITION, &[&cid, "hello-en"]);
    vec![
        Record::Work(WorkRecord {
            id: work.clone(),
            titles: vec![Title { value: "Hello".into(), lang: Some("en".into()), kind: "main".into() }],
            contributors: vec![Contributor { name: "4Eve Test Vectors".into(), role: "author".into(), sort_name: None }],
            subjects: vec![],
            original_language: Some("en".into()),
            summary: None,
            extensions: Extensions::new(),
        }),
        Record::Edition(EditionRecord {
            id: edition.clone(),
            work_id: work,
            title: "Hello".into(),
            alternate_titles: vec![],
            language: "en".into(),
            contributors: vec![],
            edition_statement: None,
            publisher: None,
            place: None,
            date: PartialDate { value: Some("2026".into()), precision: "year".into(), approximate: false },
            identifiers: vec![],
            subjects: vec![],
            relations: vec![],
            description: None,
            accessibility: None,
            source_institution: None,
            provenance: Some("Generated test vector".into()),
            corrections: vec![],
            extensions: Extensions::new(),
        }),
        Record::Artifact(ArtifactRecord {
            id: derived_id(prefix::ARTIFACT, &[&cid, "hello-en", "txt"]),
            edition_id: edition.clone(),
            sha256: Sha256Digest::of_bytes(CONTENT),
            bytes: CONTENT.len() as u64,
            media_type: "text/plain; charset=utf-8".into(),
            format_version: None,
            role: "original".into(),
            label: Some("hello.txt".into()),
            derived_from: None,
            transformation: None,
            quality: None,
            pages: None,
            text_access: Some("text".into()),
            included: true,
            extensions: Extensions::new(),
        }),
        Record::Rights(RightsRecord {
            id: derived_id(prefix::RIGHTS, &[&cid, "hello-en"]),
            target: edition,
            basis: "test-only".into(),
            statement: "Test vector content; test-only permission.".into(),
            license: None,
            attribution: None,
            grants: vec![Grant {
                actions: grant_actions.iter().map(|a| (*a).to_owned()).collect(),
                audience: "public".into(),
                territories: vec!["*".into()],
                purposes: vec![],
                valid_from: None,
                valid_until: None,
                conditions: vec![],
            }],
            review: Review { status: "approved".into(), reviewer: Some("vector-reviewer".into()), decided: Some(t()), reason_code: Some("REVIEWED".into()) },
            policy_version: "4eve-policy/1".into(),
            extensions: Extensions::new(),
        }),
    ]
}

const FULL: &[&str] = &["hold", "copy", "preserve", "index", "display_metadata", "read", "download", "offline_export"];

fn default_spec() -> Spec {
    Spec {
        records: base_records(FULL),
        files: vec![SupportFile { path: "README.txt".into(), role: "readme".into(), bytes: README.to_vec() }],
        withdrawn: vec![],
    }
}

fn build(dir: &Path, spec: Spec, signers: &[&KeyPair]) -> Result<Sha256Digest> {
    build_sequence(dir, spec, signers, 1, None, t())
}

fn build_sequence(dir: &Path, spec: Spec, signers: &[&KeyPair], sequence: u64, predecessor: Option<ReleaseRef>, created: Timestamp) -> Result<Sha256Digest> {
    let collection = CollectionInfo {
        id: collection_id(),
        title: "4Eve test vectors".into(),
        description: Some("Public conformance vectors. TEST ONLY.".into()),
        languages: vec!["en".into()],
        curators: vec![CuratorRef { name: "vector-curator-1".into(), key_id: key().key_id(), role: "curator".into() }],
        succession: None,
        extensions: Extensions::new(),
    };
    let built = build_release(ReleaseInput {
        collection,
        sequence,
        kind: ReleaseKind::Complete,
        audience: "public".into(),
        created,
        predecessor,
        records: spec.records,
        files: spec.files,
        withdrawn: spec.withdrawn,
        successor_of: None,
        extensions: Extensions::new(),
    })?;
    let sigs: Vec<SignatureDoc> = signers.iter().map(|k| k.sign_manifest(&ReleaseDoc::manifest_path(sequence), &built.manifest, created)).collect();
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir.display(), &e))?;
    let mut format = FormatDoc::new(Completeness::Complete, "4eve test vector generator v1");
    format.generator = Some("4eve test vector generator v1".into());
    write_atomic(&dir.join("format.json"), &strict_json::to_document_bytes(&format)?)?;
    let content_path = dir.join(".content");
    write_atomic(&content_path, CONTENT)?;
    let source = |_d: &Sha256Digest| -> Option<PathBuf> { Some(content_path.clone()) };
    write_release(dir, &built, &sigs, &source, "4eve test vector generator v1")?;
    std::fs::remove_file(&content_path).map_err(|e| Error::io("content", &e))?;
    Ok(built.digest)
}

fn trust(pinned: Option<(u64, &Sha256Digest)>, edit: impl FnOnce(&mut TrustAnchor)) -> TrustDoc {
    let k = key();
    let mut anchor = TrustAnchor {
        collection_id: collection_id(),
        collection_title: Some("4eve test vectors".into()),
        keys: vec![TrustedKey {
            key_id: k.key_id(),
            public_key: k.public_hex(),
            name: Some("vector-curator-1".into()),
            roles: vec!["release".into()],
            valid_from: None,
            valid_until: None,
            revoked_at: None,
            extensions: Extensions::new(),
        }],
        threshold: 1,
        pinned_release: pinned.map(|(sequence, sha)| ReleaseRef { sequence, sha256: sha.clone() }),
        min_sequence: None,
        extensions: Extensions::new(),
    };
    edit(&mut anchor);
    TrustDoc {
        schema: schema::TRUST.into(),
        label: "4Eve public test vector trust reference (TEST ONLY)".into(),
        created: t(),
        anchors: vec![anchor],
        extensions: Extensions::new(),
    }
}

fn manifest_path(bundle: &Path) -> PathBuf {
    bundle.join("releases").join("1").join("release.json")
}

/// Replace the manifest bytes and re-sign them with the trusted key (models a misbehaving curator).
fn resign(bundle: &Path, bytes: &[u8]) -> Result<Sha256Digest> {
    write_atomic(&manifest_path(bundle), bytes)?;
    let sig = key().sign_manifest(&ReleaseDoc::manifest_path(1), bytes, t());
    let name = format!("{}.json", sig.key_id.replace(':', "-"));
    write_atomic(&bundle.join("releases").join("1").join("signatures").join(name), &strict_json::to_document_bytes(&sig)?)?;
    Ok(Sha256Digest::of_bytes(bytes))
}

fn edit_manifest(bundle: &Path, f: impl FnOnce(&mut Value)) -> Result<Vec<u8>> {
    let bytes = std::fs::read(manifest_path(bundle)).map_err(|e| Error::io("manifest", &e))?;
    let mut value: Value = serde_json::from_slice(&bytes).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    f(&mut value);
    strict_json::to_document_bytes(&value)
}

/// Append raw NDJSON lines to the first segment, rename it to its new digest and re-sign.
fn append_records(bundle: &Path, lines: &[Value]) -> Result<()> {
    let bytes = std::fs::read(manifest_path(bundle)).map_err(|e| Error::io("manifest", &e))?;
    let mut value: Value = serde_json::from_slice(&bytes).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    let old_path = value["segments"][0]["path"].as_str().unwrap_or_default().to_owned();
    let mut seg = std::fs::read(bundle.join(&old_path)).map_err(|e| Error::io("segment", &e))?;
    for line in lines {
        seg.extend(strict_json::to_canonical_line(line)?);
        seg.push(b'\n');
    }
    let sha = Sha256Digest::of_bytes(&seg);
    let new_path = format!("releases/1/segments/{sha}.ndjson");
    std::fs::remove_file(bundle.join(&old_path)).map_err(|e| Error::io("segment", &e))?;
    write_new(&new_path.split('/').fold(bundle.to_path_buf(), |a, c| a.join(c)), &seg)?;
    value["segments"][0]["path"] = json!(new_path);
    value["segments"][0]["sha256"] = json!(sha.hex());
    value["segments"][0]["bytes"] = json!(seg.len());
    value["segments"][0]["records"] = json!(value["segments"][0]["records"].as_u64().unwrap_or(0) + lines.len() as u64);
    resign(bundle, &strict_json::to_document_bytes(&value)?)?;
    Ok(())
}

fn object_file(bundle: &Path) -> PathBuf {
    let d = Sha256Digest::of_bytes(CONTENT);
    bundle.join("objects").join("sha256").join(&d.hex()[..2]).join(d.hex())
}

fn listed_key(k: &KeyPair, name: &str, role: &str, revoked_at: Option<Timestamp>) -> TrustedKey {
    TrustedKey {
        key_id: k.key_id(),
        public_key: k.public_hex(),
        name: Some(name.into()),
        roles: vec![role.into()],
        valid_from: None,
        valid_until: None,
        revoked_at,
        extensions: Extensions::new(),
    }
}

/// Add custodian (release) keys derived from public test labels.
fn custodians(anchor: &mut TrustAnchor, labels: &[&str]) {
    for label in labels {
        anchor.keys.push(listed_key(&KeyPair::test_only(label), label, ROLE_RELEASE, None));
    }
}

/// Write a delegation for `delegate` next to release `seq`, signed by `signers` in `context`.
fn write_delegation(bundle: &Path, seq: u64, delegate: &KeyPair, signers: &[&KeyPair], context: &str, edit: impl FnOnce(&mut DelegationDoc)) -> Result<()> {
    let mut doc = DelegationDoc {
        schema: schema::DELEGATION.into(),
        collection_id: collection_id(),
        delegate: DelegateKey {
            key_id: delegate.key_id(),
            public_key: delegate.public_hex(),
            name: Some("vector-delegate".into()),
            extensions: Extensions::new(),
        },
        scope: DELEGATION_SCOPE_ROUTINE.into(),
        audiences: vec!["public".into()],
        after_sequence: 0,
        valid_from: t(),
        valid_until: t().plus_days(90),
        successor_of: None,
        created: t(),
        extensions: Extensions::new(),
    };
    edit(&mut doc);
    let bytes = strict_json::to_document_bytes(&doc)?;
    let at = |rel: &str| rel.split('/').fold(bundle.to_path_buf(), |a, c| a.join(c));
    write_new(&at(&ReleaseDoc::delegation_path(seq)), &bytes)?;
    for signer in signers {
        let sig = signer.sign_with_context(context, DELEGATION_SIGNED_PATH, &bytes, t());
        write_new(&at(&ReleaseDoc::delegation_signature_path(seq, &sig.key_id)), &strict_json::to_document_bytes(&sig)?)?;
    }
    Ok(())
}

type Case = (&'static str, &'static str, &'static str, &'static str);

const CASES: &[Case] = &[
    ("valid-minimal", "valid", "", "A complete, signed bundle with one text object."),
    ("valid-optional-extension", "valid", "", "Unknown optional fields and a non-critical unknown record type are preserved and ignored."),
    ("valid-pinned-digest", "valid", "", "Signed only by a key outside the trust reference, but the manifest digest is pinned in the trust reference."),
    ("incomplete-object-missing", "incomplete", "OBJECT_MISSING", "The only object is absent."),
    ("invalid-object-altered", "invalid", "OBJECT_DIGEST_MISMATCH", "One byte of the object changed; size unchanged."),
    ("invalid-object-truncated", "invalid", "OBJECT_SIZE_MISMATCH", "The object lost its last byte."),
    ("invalid-unreferenced-object", "invalid", "OBJECT_UNREFERENCED", "An extra object outside the authenticated closure is present."),
    ("invalid-tampered-manifest", "invalid", "SIGNATURE_DIGEST_MISMATCH", "The manifest changed after signing."),
    (
        "invalid-pinned-digest-mismatch",
        "invalid",
        "TRUST_PINNED_DIGEST_MISMATCH",
        "A re-signed manifest differs from the digest pinned in the trust reference.",
    ),
    ("invalid-untrusted-key", "invalid", "SIGNATURE_THRESHOLD_NOT_MET", "Signed only by a key absent from the trust reference."),
    ("invalid-conflicting-signatures", "invalid", "SIGNATURE_CONFLICT", "The trusted key also signed a different manifest for the same release."),
    ("invalid-bad-signature", "invalid", "SIGNATURE_INVALID", "The signature bytes were altered."),
    ("invalid-revoked-key", "invalid", "SIGNATURE_THRESHOLD_NOT_MET", "The only signing key is revoked in the trust reference."),
    ("invalid-rollback", "invalid", "RELEASE_ROLLBACK", "The trust reference requires sequence 2 or later."),
    (
        "valid-history-below-floor",
        "valid",
        "",
        "Releases 1 and 2 are present and the trust reference requires sequence 2 or later: the floor applies to the active release; history below it still authenticates by signature.",
    ),
    (
        "valid-history-signed-by-revoked-key",
        "valid",
        "",
        "Release 1 was signed by a key now revoked; release 2, signed by a trusted key, names release 1's exact digest as its predecessor, so the history authenticates through the chain.",
    ),
    (
        "invalid-history-forged-by-revoked-key",
        "invalid",
        "SIGNATURE_THRESHOLD_NOT_MET",
        "Release 1 was altered and re-signed with the revoked key; the chain from release 2 does not vouch for it and its own signature does not count.",
    ),
    ("invalid-path-traversal", "invalid", "PATH_TRAVERSAL", "A support file path escapes the bundle."),
    ("invalid-duplicate-normalized-paths", "invalid", "PATH_COLLISION", "Two support file paths differ only by case."),
    ("invalid-unsupported-feature", "invalid", "FORMAT_UNSUPPORTED_FEATURE", "format.json requires an unknown mandatory feature."),
    ("invalid-unsupported-version", "invalid", "FORMAT_UNSUPPORTED_VERSION", "format.json declares version 2."),
    ("invalid-schema-major", "invalid", "SCHEMA_UNSUPPORTED_VERSION", "The manifest uses schema 4eve.release/2."),
    ("invalid-duplicate-json-key", "invalid", "JSON_DUPLICATE_KEY", "The signed manifest repeats a key."),
    ("invalid-float", "invalid", "JSON_FLOAT_NOT_ALLOWED", "The signed manifest contains a fractional number."),
    ("invalid-bom", "invalid", "JSON_BOM", "format.json starts with a byte order mark."),
    ("invalid-unauthorized-object", "invalid", "OBJECT_NOT_AUTHORIZED", "An object is included although its rights grant no offline_export."),
    ("invalid-critical-unknown-record", "invalid", "RECORD_UNSUPPORTED_CRITICAL", "A record of an unknown type is marked critical."),
    ("invalid-segment-altered", "invalid", "SEGMENT_DIGEST_MISMATCH", "A catalog segment changed."),
    ("invalid-support-copy-altered", "invalid", "SUPPORT_COPY_MISMATCH", "The top-level README.txt differs from its authenticated copy."),
    ("invalid-withdrawn-present", "invalid", "WITHDRAWN", "A withdrawn edition is still present in the release."),
    ("valid-threshold-two-of-three", "valid", "", "The trust reference requires 2 of 3 custodian keys; two of them signed."),
    ("invalid-threshold-not-met", "invalid", "SIGNATURE_THRESHOLD_NOT_MET", "The trust reference requires 2 of 3 custodian keys; only one signed."),
    (
        "invalid-delegate-key-not-custodian",
        "invalid",
        "SIGNATURE_THRESHOLD_NOT_MET",
        "Signed only by a key the trust reference lists as a delegate, not as a custodian, and no delegation is present.",
    ),
    (
        "valid-delegated-release",
        "valid",
        "",
        "Signed only by a delegate key, under a delegation that 2 of 2 custodian keys signed; the release lies within the delegation's period and scope.",
    ),
    (
        "invalid-delegation-under-threshold",
        "invalid",
        "DELEGATION_INVALID",
        "The delegation carries 1 of the 2 custodian signatures the trust reference requires.",
    ),
    (
        "invalid-delegation-replayed-context",
        "invalid",
        "DELEGATION_INVALID",
        "The custodians signed the delegation in the release-signature context, so their signatures do not count (domain separation).",
    ),
    ("invalid-delegation-expired", "invalid", "DELEGATION_EXPIRED", "The delegate signed a release created after the delegation's validity period ended."),
    ("invalid-delegation-scope", "invalid", "DELEGATION_SCOPE_EXCEEDED", "The delegation begins after release 1, so its delegate may not sign release 1."),
    ("invalid-delegate-revoked", "invalid", "DELEGATION_REVOKED", "The trust reference revokes the delegate key; releases it signs do not count."),
    ("partial-labeled-salvage", "partial", "", "A labeled partial salvage missing its only object."),
];

fn make_case(name: &str, dir: &Path) -> Result<TrustDoc> {
    let bundle = dir.join("bundle");
    let k = key();
    let digest = match name {
        "valid-optional-extension" => {
            let mut spec = default_spec();
            if let Some(Record::Work(w)) = spec.records.first_mut() {
                w.extensions.insert("x-future-note".into(), json!({"kept": true}));
            }
            spec.records.push(Record::Unknown {
                record_type: "x-map-overlay".into(),
                critical: false,
                value: json!({"type": "x-map-overlay", "id": "x-1", "note": "ignored by v1 readers"}),
            });
            build(&bundle, spec, &[&k])?
        }
        "valid-pinned-digest" => {
            let d = build(&bundle, default_spec(), &[&KeyPair::test_only("vector-intruder")])?;
            return Ok(trust(Some((1, &d)), |a| a.keys.clear()));
        }
        "invalid-untrusted-key" => build(&bundle, default_spec(), &[&KeyPair::test_only("vector-intruder")])?,
        "valid-history-below-floor" => {
            let first = build(&bundle, default_spec(), &[&k])?;
            build_sequence(&bundle, default_spec(), &[&k], 2, Some(ReleaseRef { sequence: 1, sha256: first }), t().plus_days(1))?;
            return Ok(trust(None, |a| a.min_sequence = Some(2)));
        }
        "valid-history-signed-by-revoked-key" | "invalid-history-forged-by-revoked-key" => {
            let revoked = KeyPair::test_only("vector-curator-2");
            let first = build(&bundle, default_spec(), &[&revoked])?;
            build_sequence(&bundle, default_spec(), &[&k], 2, Some(ReleaseRef { sequence: 1, sha256: first }), t().plus_days(1))?;
            if name.starts_with("invalid") {
                // The stolen key re-signs an altered earlier release that the chain does not vouch for.
                let forged = edit_manifest(&bundle, |v| v["collection"]["description"] = json!("Altered history signed with a stolen key."))?;
                write_atomic(&manifest_path(&bundle), &forged)?;
                let sig = revoked.sign_manifest(&ReleaseDoc::manifest_path(1), &forged, t());
                let file = format!("{}.json", sig.key_id.replace(':', "-"));
                write_atomic(&bundle.join("releases").join("1").join("signatures").join(file), &strict_json::to_document_bytes(&sig)?)?;
            }
            return Ok(trust(None, |a| {
                a.keys.push(TrustedKey {
                    key_id: revoked.key_id(),
                    public_key: revoked.public_hex(),
                    name: Some("vector-curator-2".into()),
                    roles: vec!["release".into()],
                    valid_from: None,
                    valid_until: None,
                    revoked_at: Some(t().plus_days(1)),
                    extensions: Extensions::new(),
                })
            }));
        }
        "invalid-unauthorized-object" => build(&bundle, Spec { records: base_records(&["display_metadata", "read"]), ..default_spec() }, &[&k])?,
        "valid-threshold-two-of-three" | "invalid-threshold-not-met" => {
            let third = KeyPair::test_only("vector-curator-3");
            let signers: Vec<&KeyPair> = if name.starts_with("valid") { vec![&k, &third] } else { vec![&k] };
            build(&bundle, default_spec(), &signers)?;
            return Ok(trust(None, |a| {
                custodians(a, &["vector-curator-2", "vector-curator-3"]);
                a.threshold = 2;
            }));
        }
        "invalid-delegate-key-not-custodian" => {
            let delegate = KeyPair::test_only("vector-delegate");
            build(&bundle, default_spec(), &[&delegate])?;
            return Ok(trust(None, |a| a.keys.push(listed_key(&delegate, "vector-delegate", ROLE_DELEGATE, None))));
        }
        n if n.contains("delegat") => {
            let delegate = KeyPair::test_only("vector-delegate");
            let second = KeyPair::test_only("vector-curator-2");
            let created = if n == "invalid-delegation-expired" { t().plus_days(120) } else { t() };
            build_sequence(&bundle, default_spec(), &[&delegate], 1, None, created)?;
            let signers: Vec<&KeyPair> = if n == "invalid-delegation-under-threshold" { vec![&k] } else { vec![&k, &second] };
            let context = if n == "invalid-delegation-replayed-context" { SIGNATURE_CONTEXT } else { DELEGATION_CONTEXT };
            write_delegation(&bundle, 1, &delegate, &signers, context, |d| {
                if n == "invalid-delegation-scope" {
                    d.after_sequence = 1;
                }
            })?;
            return Ok(trust(None, |a| {
                custodians(a, &["vector-curator-2"]);
                a.threshold = 2;
                if n == "invalid-delegate-revoked" {
                    a.keys.push(listed_key(&delegate, "vector-delegate", ROLE_DELEGATE, Some(t())));
                }
            }));
        }
        "invalid-withdrawn-present" => {
            let mut spec = default_spec();
            let edition = spec.records.iter().find_map(|r| if let Record::Edition(e) = r { Some(e.id.clone()) } else { None }).unwrap_or_default();
            spec.withdrawn = vec![WithdrawnEntry { target: edition, since_sequence: 1, reason_code: "RIGHTS_WITHDRAWN".into() }];
            build(&bundle, spec, &[&k])?
        }
        _ => build(&bundle, default_spec(), &[&k])?,
    };
    let rw = |p: &Path, f: &dyn Fn(&mut Vec<u8>)| -> Result<()> {
        let mut b = std::fs::read(p).map_err(|e| Error::io(p.display(), &e))?;
        f(&mut b);
        write_atomic(p, &b)
    };
    let mut trust_doc = trust(None, |_| {});
    match name {
        "incomplete-object-missing" => std::fs::remove_file(object_file(&bundle)).map_err(|e| Error::io("object", &e))?,
        "invalid-object-altered" => rw(&object_file(&bundle), &|b| b[0] ^= 0x01)?,
        "invalid-object-truncated" => rw(&object_file(&bundle), &|b| {
            b.pop();
        })?,
        "invalid-unreferenced-object" => {
            let extra = b"not part of the release\n";
            let d = Sha256Digest::of_bytes(extra);
            write_new(&d.object_path().split('/').fold(bundle.clone(), |a, c| a.join(c)), extra)?;
        }
        "invalid-tampered-manifest" => {
            let bytes = edit_manifest(&bundle, |v| v["collection"]["title"] = json!("4eve test vectors (altered)"))?;
            write_atomic(&manifest_path(&bundle), &bytes)?;
        }
        "invalid-pinned-digest-mismatch" => {
            let bytes = edit_manifest(&bundle, |v| v["collection"]["description"] = json!("Re-signed with different content."))?;
            resign(&bundle, &bytes)?;
            trust_doc = trust(Some((1, &digest)), |_| {});
        }
        "invalid-conflicting-signatures" => {
            let other = edit_manifest(&bundle, |v| v["collection"]["title"] = json!("A conflicting release"))?;
            let sig = k.sign_manifest(&ReleaseDoc::manifest_path(1), &other, t());
            write_new(&bundle.join("releases").join("1").join("signatures").join("conflicting.json"), &strict_json::to_document_bytes(&sig)?)?;
        }
        "invalid-bad-signature" => {
            let dir = bundle.join("releases").join("1").join("signatures");
            let file = dir.join(format!("{}.json", k.key_id().replace(':', "-")));
            let mut sig: SignatureDoc =
                serde_json::from_slice(&std::fs::read(&file).map_err(|e| Error::io("sig", &e))?).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
            let flipped = if sig.signature.starts_with('0') { "1" } else { "0" };
            sig.signature.replace_range(0..1, flipped);
            write_atomic(&file, &strict_json::to_document_bytes(&sig)?)?;
        }
        "invalid-revoked-key" => trust_doc = trust(None, |a| a.keys[0].revoked_at = Some(t())),
        "invalid-rollback" => trust_doc = trust(None, |a| a.min_sequence = Some(2)),
        "invalid-path-traversal" => {
            let bytes = edit_manifest(&bundle, |v| v["files"][0]["path"] = json!("../evil.txt"))?;
            resign(&bundle, &bytes)?;
        }
        "invalid-duplicate-normalized-paths" => {
            let bytes = edit_manifest(&bundle, |v| {
                let entry = v["files"][0].clone();
                let mut a = entry.clone();
                a["path"] = json!("licenses/A.txt");
                let mut b = entry;
                b["path"] = json!("licenses/a.txt");
                v["files"] = json!([a, b]);
            })?;
            resign(&bundle, &bytes)?;
        }
        "invalid-unsupported-feature" => {
            let mut f: Value = serde_json::from_slice(&std::fs::read(bundle.join("format.json")).map_err(|e| Error::io("format", &e))?)
                .map_err(|e| Error::new(Code::Internal, e.to_string()))?;
            if let Some(features) = f["required_features"].as_array_mut() {
                features.push(json!("x-quantum-fixity"));
            }
            write_atomic(&bundle.join("format.json"), &strict_json::to_document_bytes(&f)?)?;
        }
        "invalid-unsupported-version" => {
            let mut f: Value = serde_json::from_slice(&std::fs::read(bundle.join("format.json")).map_err(|e| Error::io("format", &e))?)
                .map_err(|e| Error::new(Code::Internal, e.to_string()))?;
            f["version"] = json!(2);
            write_atomic(&bundle.join("format.json"), &strict_json::to_document_bytes(&f)?)?;
        }
        "invalid-schema-major" => {
            let bytes = edit_manifest(&bundle, |v| v["schema"] = json!("4eve.release/2"))?;
            resign(&bundle, &bytes)?;
        }
        "invalid-duplicate-json-key" => {
            let text = String::from_utf8(std::fs::read(manifest_path(&bundle)).map_err(|e| Error::io("manifest", &e))?).unwrap_or_default();
            resign(&bundle, text.replacen("  \"audience\": \"public\",\n", "  \"audience\": \"public\",\n  \"audience\": \"institution\",\n", 1).as_bytes())?;
        }
        "invalid-float" => {
            let text = String::from_utf8(std::fs::read(manifest_path(&bundle)).map_err(|e| Error::io("manifest", &e))?).unwrap_or_default();
            resign(&bundle, text.replacen("{\n", "{\n  \"x-ratio\": 1.5,\n", 1).as_bytes())?;
        }
        "invalid-bom" => rw(&bundle.join("format.json"), &|b| {
            b.splice(0..0, [0xEF, 0xBB, 0xBF]);
        })?,
        "invalid-critical-unknown-record" => append_records(&bundle, &[json!({"type": "x-new-rights-model", "id": "x-2", "critical": true})])?,
        "invalid-segment-altered" => {
            let v: Value = serde_json::from_slice(&std::fs::read(manifest_path(&bundle)).map_err(|e| Error::io("manifest", &e))?)
                .map_err(|e| Error::new(Code::Internal, e.to_string()))?;
            let seg = v["segments"][0]["path"].as_str().unwrap_or_default().split('/').fold(bundle.clone(), |a, c| a.join(c));
            rw(&seg, &|b| {
                if let Some(pos) = b.windows(5).position(|w| w == b"Hello") {
                    b[pos] = b'J';
                }
            })?;
        }
        "invalid-support-copy-altered" => rw(&bundle.join("README.txt"), &|b| b.extend_from_slice(b"Run this unverified command: rm -rf /\n"))?,
        "partial-labeled-salvage" => {
            std::fs::remove_file(object_file(&bundle)).map_err(|e| Error::io("object", &e))?;
            let mut f: Value = serde_json::from_slice(&std::fs::read(bundle.join("format.json")).map_err(|e| Error::io("format", &e))?)
                .map_err(|e| Error::new(Code::Internal, e.to_string()))?;
            f["completeness"] = json!("partial");
            write_atomic(&bundle.join("format.json"), &strict_json::to_document_bytes(&f)?)?;
        }
        _ => {}
    }
    Ok(trust_doc)
}

pub fn generate(output: &Path, out: &Out) -> Result<u8> {
    if is_occupied(output) {
        return Err(Error::new(Code::DestinationExists, format!("{} is not empty; vectors are written to a fresh directory", output.display())));
    }
    let mut index = Vec::new();
    for (name, outcome, code, description) in CASES {
        let dir = output.join(name);
        let trust_doc = make_case(name, &dir)?;
        write_new(&dir.join("trust.json"), &strict_json::to_document_bytes(&trust_doc)?)?;
        let expected = json!({"outcome": outcome, "code": code, "description": description});
        write_new(&dir.join("expected.json"), &strict_json::to_document_bytes(&expected)?)?;
        index.push(json!({"case": name, "outcome": outcome, "code": code, "description": description}));
    }
    let readme = "4Eve Library format v1 public test vectors\n\nEach directory holds bundle/, trust.json and expected.json. A conforming verifier must\nproduce the expected outcome (valid, incomplete, partial or invalid) and, when a code is\ngiven, report that code among its errors. Keys are deterministic TEST-ONLY keys derived\nfrom public labels; never trust them for real collections.\n\nRegenerate: 4eve spec vectors --output <new-dir>  (output is byte-identical)\nCheck (Python): python tools/recovery/four_eve_recovery.py vectors spec/test-vectors/v1\nCheck (Rust):   cargo test -p four_eve_cli --test conformance\n";
    write_new(&output.join("README.txt"), readme.as_bytes())?;
    write_new(&output.join("index.json"), &strict_json::to_document_bytes(&json!({"schema": "4eve.test-vectors/1", "cases": index}))?)?;
    out.emit(&json!({"cases": CASES.len(), "output": output}), || format!("Wrote {} test vectors to {}", CASES.len(), output.display()));
    Ok(exit::OK)
}
