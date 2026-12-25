//! `4eve package`: archival adapters for verified bundles (BagIt, OCFL, PREMIS).

use crate::PackageCmd;
use crate::common::Out;
use four_eve_core::archival::{bagit, ocfl, premis};
use four_eve_core::clock::{Clock, SystemClock, Timestamp};
use four_eve_core::error::{Code, Error, Result, Severity, exit};
use four_eve_core::model::{ReleaseDoc, TrustDoc};
use four_eve_core::verify::{Outcome, VerifiedRelease, VerifyOptions, verify_bundle_detailed};
use std::path::Path;

/// Top-level bundle entries that are local to one node and never packaged.
const LOCAL_ONLY: &[&str] = &["local"];

fn now() -> Timestamp {
    SystemClock.now().unwrap_or_else(|| Timestamp::parse("1970-01-01T00:00:00Z").expect("epoch"))
}

/// Verify the bundle in full; only a valid bundle is packaged.
fn verified(bundle: &Path, trust: &Path) -> Result<(VerifiedRelease, Timestamp)> {
    let trust = TrustDoc::load(trust)?;
    let at = now();
    let (report, release) = verify_bundle_detailed(bundle, &trust, &VerifyOptions { now: Some(at), skip_object_digests: false });
    match (report.outcome, release) {
        (Outcome::Valid, Some(release)) => Ok((release, at)),
        (outcome, _) => {
            let code = report.findings.iter().find(|f| f.severity == Severity::Error).map_or(Code::RestoreIncomplete, |f| f.code);
            Err(Error::new(code, format!("{} is {outcome:?}, not valid; only a complete, authenticated bundle is packaged", bundle.display())))
        }
    }
}

fn premis_record(bundle: &Path, v: &VerifiedRelease, at: Timestamp, events: Vec<premis::Event>) -> Result<String> {
    let manifest = bundle.join(ReleaseDoc::manifest_path(v.release.sequence));
    let bytes = std::fs::metadata(&manifest).map_err(|e| Error::io(manifest.display(), &e))?.len();
    Ok(premis::document(&premis::PremisInput {
        release: &v.release,
        manifest_sha256: &v.digest,
        manifest_bytes: bytes,
        catalog: &v.catalog,
        verified_at: at,
        software: four_eve_core::generator(),
        events,
    }))
}

fn default_object_id(v: &VerifiedRelease) -> String {
    format!("urn:4eve:collection:{}", v.release.collection.id)
}

pub fn package(cmd: &PackageCmd, out: &Out) -> Result<u8> {
    match cmd {
        PackageCmd::Bagit { bundle, trust, output } => {
            let (v, at) = verified(bundle, trust)?;
            let r = &v.release;
            let release_id = format!("{}/releases/{}", r.collection.id, r.sequence);
            let packing = premis::Event {
                id: format!("{release_id}/bag/{}", at.format()),
                kind: "packing".into(),
                at,
                detail: "Verified bundle wrapped as a BagIt 1.0 bag with SHA-256 and SHA-512 manifests".into(),
                outcome: "success".into(),
                agents: vec![(format!("software:{}", four_eve_core::generator()), "executing program".into())],
                objects: vec![("4eve-release-manifest".into(), release_id)],
            };
            let record = premis_record(bundle, &v, at, vec![packing])?;
            let report = bagit::create(&bagit::BagRequest {
                payload: bundle,
                exclude: LOCAL_ONLY,
                output,
                info: vec![
                    ("External-Identifier".into(), r.collection.id.clone()),
                    (
                        "External-Description".into(),
                        format!(
                            "4Eve Library bundle of \"{}\", release {} (release.json sha256 {}). The payload is the bundle; check it with a trust reference obtained separately (4eve verify, or recovery/four_eve_recovery.py verify).",
                            r.collection.title,
                            r.sequence,
                            v.digest.hex()
                        ),
                    ),
                    ("4Eve-Collection".into(), r.collection.id.clone()),
                    ("4Eve-Release".into(), format!("{} sha256:{}", r.sequence, v.digest.hex())),
                ],
                tag_files: vec![("metadata/premis.xml".into(), record.into_bytes())],
                date: at,
                software: four_eve_core::generator(),
            })?;
            out.emit(&report, || {
                format!(
                    "Bag written to {}: {} payload files ({} bytes, Payload-Oxum {}), SHA-256 and SHA-512 manifests, PREMIS record in metadata/premis.xml.",
                    report.output, report.payload_files, report.payload_bytes, report.payload_oxum
                )
            });
            Ok(exit::OK)
        }
        PackageCmd::Ocfl { bundle, trust, storage_root, object_id } => {
            let (v, at) = verified(bundle, trust)?;
            let id = object_id.clone().unwrap_or_else(|| default_object_id(&v));
            let report = ocfl::deposit(&ocfl::DepositRequest {
                storage_root,
                source: bundle,
                exclude: LOCAL_ONLY,
                object_id: &id,
                message: format!("4Eve release {} of {} (release.json sha256 {})", v.release.sequence, v.release.collection.title, v.digest.hex()),
                user: four_eve_core::generator(),
                created: at,
            })?;
            out.emit(&report, || match report.outcome.as_str() {
                "unchanged" => format!("{} already holds this release as {}; nothing written.", report.object_id, report.head),
                _ => format!(
                    "{} {} as {} at {} ({} files, {} new content files, {} bytes).",
                    report.object_id, report.outcome, report.head, report.object_path, report.files, report.new_content_files, report.new_content_bytes
                ),
            });
            Ok(exit::OK)
        }
        PackageCmd::Premis { bundle, trust, output } => {
            if four_eve_core::fsutil::is_occupied(output) {
                return Err(Error::new(Code::DestinationExists, format!("{} already exists", output.display())));
            }
            let (v, at) = verified(bundle, trust)?;
            let record = premis_record(bundle, &v, at, Vec::new())?;
            four_eve_core::fsutil::write_new(output, record.as_bytes())?;
            out.emit(&serde_json::json!({"output": output.display().to_string(), "bytes": record.len()}), || {
                format!("PREMIS 3.0 record of release {} written to {}.", v.release.sequence, output.display())
            });
            Ok(exit::OK)
        }
        PackageCmd::Checkout { storage_root, object_id, object_version, output } => {
            let files = ocfl::checkout(storage_root, object_id, object_version.as_deref(), output)?;
            out.emit(&serde_json::json!({"output": output.display().to_string(), "files": files}), || {
                format!("{files} files of {object_id} written to {}; verify them with `4eve verify` and a trust reference.", output.display())
            });
            Ok(exit::OK)
        }
    }
}
