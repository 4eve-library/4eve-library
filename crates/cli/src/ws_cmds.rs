//! Workspace commands: init, identities, collections, import, review, release, trust, export.

use crate::common::{Out, clock_from_env, open_workspace, recovery_kit, root_or_cwd};
use crate::{CollectionCmd, ConvertArgs, IdentityCmd, ImportArgs, ReleaseCmd, ReviewCmd, TrustCmd};
use four_eve_core::digest::{Sha256Digest, hash_file};
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_storage::identity::{NewCollection, create_collection, create_identity, list_collections, list_identities};
use four_eve_storage::import::{ImportLimits, import_directory};
use four_eve_storage::release::{ReleaseOutcome, create_release, export_collection, export_trust};
use four_eve_storage::review::{Decision, decide, import_legacy, review_list};
use four_eve_storage::{Deployment, Workspace};
use std::path::Path;

pub fn init(root: Option<&Path>, demo: bool, out: &Out) -> Result<u8> {
    let root = root_or_cwd(root);
    let ws = Workspace::init(&root, if demo { Deployment::Demo } else { Deployment::Production }, clock_from_env()?)?;
    out.emit(&ws.config, || {
        format!(
            "Initialized {} workspace at {}\nNetworking: disabled (offline). Next: 4eve identity create <name> --role curator --root {}",
            if demo { "DEMO" } else { "a" },
            root.display(),
            root.display()
        )
    });
    Ok(exit::OK)
}

pub fn identity(root: Option<&Path>, cmd: &IdentityCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        IdentityCmd::Create { name, roles } => {
            let id = create_identity(&mut ws, name, roles)?;
            out.emit(&id, || {
                format!(
                    "Created identity {} ({}) with roles {}\nThe secret key is stored in keys/{}.json - keep it private.",
                    id.name,
                    id.key_id,
                    id.roles.join(", "),
                    id.name
                )
            });
        }
        IdentityCmd::List => {
            let list = list_identities(&ws)?;
            out.emit(&list, || list.iter().map(|i| format!("{:<20} {} [{}] {}", i.name, i.key_id, i.roles.join(","), i.kind)).collect::<Vec<_>>().join("\n"));
        }
        IdentityCmd::Import { name, public_key, from, roles } => {
            let key = match (public_key, from) {
                (Some(k), _) => k.clone(),
                (None, Some(path)) => {
                    let bytes = std::fs::read(path).map_err(|e| Error::io(path.display(), &e))?;
                    let file: four_eve_storage::identity::PublicIdentity =
                        four_eve_core::strict_json::parse_typed(&bytes, &four_eve_core::strict_json::Limits::DOCUMENT)?;
                    four_eve_core::model::check_schema(&file.schema, four_eve_storage::identity::PUBLIC_IDENTITY_SCHEMA)?;
                    file.public_key
                }
                (None, None) => return Err(Error::new(Code::Usage, "give --public-key or --from")),
            };
            let id = four_eve_storage::identity::import_identity(&mut ws, name, &key, roles)?;
            out.emit(&id, || {
                format!(
                    "Registered external identity {} ({}) with roles {}.\nIts secret key stays on the holder's device: it approves proposals with detached signatures (4eve sign, 4eve proposal attach).\nConfirm the key id with its holder through an independent channel.",
                    id.name,
                    id.key_id,
                    id.roles.join(", ")
                )
            });
        }
        IdentityCmd::Export { name, output } => {
            let public = four_eve_storage::identity::export_identity(&ws, name)?;
            four_eve_core::fsutil::write_new(output, &four_eve_core::strict_json::to_document_bytes(&public)?)?;
            out.emit(&public, || {
                format!("Wrote the public identity of {} ({}) to {}. It contains no secret key.", public.name, public.key_id, output.display())
            });
        }
        IdentityCmd::Capabilities => {
            let matrix = four_eve_storage::access::MATRIX;
            out.emit(&matrix, || {
                let mut s = String::from("Capability matrix (roles are held by identities; scope limits them to collections)\n");
                for r in matrix {
                    s.push_str(&format!("  {:<34} roles: {:<26} scope: {:?}\n      {}\n", r.command, r.roles.join(" | "), r.scope, r.notes));
                }
                s.push_str("Reading, searching, verifying, auditing, restoring, scrubbing and exporting trust references need no identity.\n");
                s.push_str("Roles without write capabilities: auditor (read-only by design); publisher (reserved for delegated routine publishing).");
                s
            });
        }
    }
    Ok(exit::OK)
}

pub fn collection(root: Option<&Path>, cmd: &CollectionCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        CollectionCmd::Create { slug, title, description, languages, curators, reviewers, separation_of_duties, succession, threshold } => {
            let langs = if languages.is_empty() { vec!["en".to_owned()] } else { languages.clone() };
            let row = create_collection(
                &mut ws,
                &NewCollection {
                    slug,
                    title,
                    description: description.as_deref(),
                    languages: &langs,
                    curators,
                    reviewers,
                    separation_of_duties: *separation_of_duties,
                    succession: succession.as_deref(),
                    threshold: *threshold,
                },
            )?;
            out.emit(&row, || {
                format!(
                    "Created collection {} ({}) curated by {}; releases need {} of {} curator signatures.",
                    row.slug,
                    row.collection_id,
                    row.curators.join(", "),
                    row.threshold,
                    row.curators.len()
                )
            });
        }
        CollectionCmd::List => {
            let list = list_collections(&ws)?;
            out.emit(&list, || {
                list.iter()
                    .map(|c| format!("{:<16} {} {}{}", c.slug, c.collection_id, c.title, if c.demo { " [DEMO]" } else { "" }))
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        CollectionCmd::Feature { collection, editions, actor } => {
            let row = four_eve_storage::identity::set_featured(&mut ws, collection, actor, editions)?;
            out.emit(&row, || {
                if row.featured.is_empty() {
                    format!("Cleared the editorial selections of {}. Publish a release to apply.", row.slug)
                } else {
                    format!("{} editorial selection(s) set for {}. Publish a release to apply.", row.featured.len(), row.slug)
                }
            });
        }
        CollectionCmd::Reviewers { collection, reviewers, actor } => {
            let row = four_eve_storage::identity::set_reviewers(&mut ws, collection, actor, reviewers)?;
            out.emit(&row, || {
                if row.reviewers.is_empty() {
                    format!("Any rights reviewer of this workspace may now decide for {}.", row.slug)
                } else {
                    format!("Assigned rights reviewers of {}: {}.", row.slug, row.reviewers.join(", "))
                }
            });
        }
        CollectionCmd::Handoff { .. } | CollectionCmd::Succeed { .. } | CollectionCmd::Revoke { .. } => {
            return crate::stewardship_cmds::collection(&mut ws, cmd, out);
        }
        CollectionCmd::Custodians { .. } | CollectionCmd::Delegate { .. } | CollectionCmd::Undelegate { .. } | CollectionCmd::Delegations { .. } => {
            return crate::proposal_cmds::collection(&mut ws, cmd, out);
        }
        CollectionCmd::Policy(args) => return crate::policy_cmds::policy(&mut ws, args, out),
    }
    Ok(exit::OK)
}

pub fn import(root: Option<&Path>, args: &ImportArgs, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    four_eve_storage::identity::load_identity(&ws, &args.actor)?;
    if let Some(digest) = &args.legacy_digest {
        let trusted = Sha256Digest::parse(digest)?;
        let summary = import_legacy(&mut ws, &args.path, &trusted, &args.collection, &args.actor)?;
        out.emit(&summary, || {
            format!("Staged legacy inventory items: {}\n{}", summary["staged"].as_array().map_or(0, Vec::len), summary["notice"].as_str().unwrap_or_default())
        });
        return Ok(exit::OK);
    }
    let summary = if args.path.join("bagit.txt").is_file() {
        // A BagIt bag: its payload is checked against the bag's manifests before anything is
        // staged, and each file must still match when it is copied.
        let bag = four_eve_core::archival::bagit::validate(&args.path)?;
        let keep = ["External-Identifier", "Source-Organization", "Bagging-Date"];
        let fields: Vec<String> = keep.iter().filter_map(|k| bag.field(k).map(|v| format!("{k}: {v}"))).collect();
        let received = four_eve_storage::import::Received {
            provenance: format!(
                "Received as a BagIt {} bag{}; payload verified against its {} manifests.",
                bag.version,
                if fields.is_empty() { String::new() } else { format!(" ({})", fields.join("; ")) },
                bag.algorithms.iter().map(|a| a.to_uppercase().replace("SHA", "SHA-")).collect::<Vec<_>>().join(" and ")
            ),
            expected: bag.payload.iter().map(|(k, (sha, _))| (k.clone(), sha.clone())).collect(),
        };
        four_eve_storage::import::import_received(&mut ws, &args.path.join("data"), &args.collection, &args.actor, &ImportLimits::default(), Some(&received))?
    } else {
        import_directory(&mut ws, &args.path, &args.collection, &args.actor, &ImportLimits::default())?
    };
    out.emit(&summary, || {
        let mut s = format!("Import {} from {}: {} staged, {} rejected.\n", summary.import_id, summary.source, summary.staged.len(), summary.rejected.len());
        for item in &summary.staged {
            s.push_str(&format!("  staged   {} {} ({} file(s))\n", item.edition_id, item.title, item.files));
        }
        for item in &summary.rejected {
            s.push_str(&format!("  REJECTED {} {}\n", item.key, item.title));
            for f in &item.findings {
                s.push_str(&format!("           {} {}: {}\n", f.code, f.subject, f.message));
            }
        }
        s.push_str(&summary.notice);
        s
    });
    Ok(if summary.rejected.is_empty() { exit::OK } else { exit::INVALID_INPUT })
}

/// Convert library metadata into an import folder; nothing is staged and no workspace is needed.
pub fn convert(args: &ConvertArgs, out: &Out) -> Result<u8> {
    let summary = four_eve_storage::adapters::convert(&four_eve_storage::adapters::ConvertOptions {
        format: &args.format,
        input: &args.input,
        files: args.files.as_deref(),
        rights: &args.rights,
        source_name: &args.source_name,
        source_terms: &args.source_terms,
        provenance: args.provenance.as_deref(),
        output: &args.output,
    })?;
    out.emit(&summary, || {
        let mut s = format!(
            "Converted {} record(s) from {} into {}: {} edition(s) in {} work(s), {} file(s) copied and verified.\n",
            summary.records, summary.format, summary.output, summary.editions, summary.works, summary.files
        );
        for skipped in &summary.skipped {
            s.push_str(&format!("  skipped  {}: {}\n", skipped.record, skipped.reason));
        }
        for f in &summary.findings {
            s.push_str(&format!("  note     {}: {}\n", f.subject, f.message));
        }
        if let Some(token) = &summary.resumption_token {
            s.push_str(&format!("The source has more records (resumption token {token}); harvest them and convert them as well.\n"));
        }
        s.push_str(&summary.next_step);
        s
    });
    Ok(exit::OK)
}

pub fn review(root: Option<&Path>, cmd: &ReviewCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    let (args, decision) = match cmd {
        ReviewCmd::List { collection, states } => {
            let refs: Vec<&str> = states.iter().map(String::as_str).collect();
            let items = review_list(&ws, collection, &refs)?;
            out.emit(&items, || {
                if items.is_empty() {
                    return "No items match.".to_owned();
                }
                items
                    .iter()
                    .map(|i| {
                        let files: Vec<String> =
                            i.files.iter().map(|f| format!("{} {} {}B", f.label.as_deref().unwrap_or("?"), f.media_type, f.bytes)).collect();
                        let notes: Vec<String> = i
                            .findings
                            .iter()
                            .filter(|f| f.severity != four_eve_core::Severity::Info || f.code == Code::ImportDuplicateBytes)
                            .map(|f| format!("{}: {}", f.code, f.message))
                            .collect();
                        format!(
                            "{} [{}] {} ({})\n    rights: {} / {} — {}\n    files: {}{}",
                            i.edition_id,
                            i.state,
                            i.title,
                            i.language,
                            i.rights_basis,
                            i.rights_review,
                            i.rights_statement,
                            files.join("; "),
                            if notes.is_empty() { String::new() } else { format!("\n    notes: {}", notes.join(" | ")) }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            return Ok(exit::OK);
        }
        ReviewCmd::Compare { item } => {
            let c = four_eve_storage::compare::compare(&ws, item)?;
            out.emit(&c, || {
                let mut s = String::new();
                for (n, side) in c.sides.iter().enumerate() {
                    s.push_str(&format!(
                        "[{n}] {} {} [{}] {}{}{}\n",
                        side.edition_id,
                        side.title,
                        side.state,
                        side.source,
                        if side.matches.is_empty() { String::new() } else { format!(" - matches: {}", side.matches.join(", ")) },
                        side.grouped_from.as_ref().map(|w| format!(" - grouped (originally {w})")).unwrap_or_default()
                    ));
                }
                if c.sides.len() == 1 {
                    s.push_str("No other edition of this collection shares bytes, an identifier, a title or a work with it.\n");
                }
                for f in &c.fields {
                    let values: Vec<String> = f.values.iter().enumerate().map(|(n, v)| format!("[{n}] {}", v.as_deref().unwrap_or("-"))).collect();
                    s.push_str(&format!("{}{}: {}\n", if f.same { "  " } else { "* " }, f.field, values.join(" | ")));
                }
                s.push_str("* marks fields that differ.");
                s
            });
            return Ok(exit::OK);
        }
        ReviewCmd::Group { item, with, actor } => {
            let g = four_eve_storage::compare::group(&mut ws, item, with, actor)?;
            out.emit(&g, || format!("{} is now listed under {}. {}", g.edition_id, g.work_id, g.next_step));
            return Ok(exit::OK);
        }
        ReviewCmd::Ungroup { item, actor } => {
            let g = four_eve_storage::compare::ungroup(&mut ws, item, actor)?;
            out.emit(&g, || format!("{} is listed under {} again. {}", g.edition_id, g.work_id, g.next_step));
            return Ok(exit::OK);
        }
        ReviewCmd::Approve(a) => (a, Decision::Approve),
        ReviewCmd::Reject(a) => (a, Decision::Reject),
        ReviewCmd::Hold(a) => (a, Decision::Hold),
    };
    let mut records = Vec::new();
    // One lease for the whole batch; each decision is still its own transaction.
    let lease = ws.lease("review")?;
    for item in &args.items {
        records.push(decide(&mut ws, item, decision, &args.actor, &args.reason)?);
    }
    drop(lease);
    out.emit(&records, || {
        records.iter().map(|r| format!("{} -> {} by {} ({})", r.edition_id, r.new_state, r.reviewer, r.reason)).collect::<Vec<_>>().join("\n")
    });
    Ok(exit::OK)
}

pub fn release(root: Option<&Path>, cmd: &ReleaseCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        ReleaseCmd::Create { collection, actor } => match create_release(&mut ws, collection, actor, &recovery_kit())? {
            ReleaseOutcome::Published(summary) => crate::proposal_cmds::emit_release(out, &summary),
            ReleaseOutcome::Proposed(proposal) => {
                let value = serde_json::json!({"status": "proposed", "proposal": proposal});
                out.emit(&value, || crate::proposal_cmds::describe(&proposal, "Nothing is published until the rule is met."));
            }
        },
        ReleaseCmd::Preview { collection, actor } => {
            let p = four_eve_storage::release::preview_release(&ws, collection, actor, &recovery_kit())?;
            out.emit(&p, || {
                let titles = |lines: &[four_eve_storage::release::EditionLine]| lines.iter().map(|e| e.title.as_str()).collect::<Vec<_>>().join(", ");
                let mut s = format!(
                    "Release {} of {} (latest: {}): {} edition(s), {} object(s) of {} bytes, {} metadata-only.\nAdded: {}\nChanged: {}\nRemoved: {}\n",
                    p.summary.sequence,
                    p.summary.collection,
                    p.previous_sequence.map_or("none".to_owned(), |s| s.to_string()),
                    p.summary.editions,
                    p.summary.objects_included,
                    p.summary.bytes_included,
                    p.summary.metadata_only.len(),
                    if p.added.is_empty() { "-".to_owned() } else { titles(&p.added) },
                    if p.changed.is_empty() { "-".to_owned() } else { titles(&p.changed) },
                    if p.removed.is_empty() { "-".to_owned() } else { titles(&p.removed) },
                );
                for c in &p.policy_changes {
                    s.push_str(&format!("Policy: {}: {} -> {}\n", c.field, c.before, c.after));
                }
                s.push_str(&match p.outcome.as_str() {
                    "publish" => format!("`release create --as {actor}` signs and publishes it at once."),
                    "delegated" => format!("`release create --as {actor}` signs it under the active delegation."),
                    _ => format!("`release create` opens a proposal; it is published once {} of {} custodians have signed.", p.threshold, p.custodians.len()),
                });
                s
            });
        }
        ReleaseCmd::List { collection } => {
            let col = four_eve_storage::identity::load_collection(&ws, collection)?;
            let mut stmt = ws
                .db
                .prepare("SELECT sequence, sha256, created, signer FROM releases WHERE collection = ?1 ORDER BY sequence")
                .map_err(four_eve_storage::workspace::sql)?;
            let rows: Vec<serde_json::Value> = stmt
                .query_map([&col.slug], |r| Ok(serde_json::json!({"sequence": r.get::<_, i64>(0)?, "sha256": r.get::<_, String>(1)?, "created": r.get::<_, String>(2)?, "signer": r.get::<_, String>(3)?})))
                .map_err(four_eve_storage::workspace::sql)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(four_eve_storage::workspace::sql)?;
            out.emit(&rows, || {
                rows.iter()
                    .map(|r| {
                        format!(
                            "{} {} {} {}",
                            r["sequence"],
                            r["sha256"].as_str().unwrap_or(""),
                            r["created"].as_str().unwrap_or(""),
                            r["signer"].as_str().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
    }
    Ok(exit::OK)
}

pub fn trust(root: Option<&Path>, cmd: &TrustCmd, out: &Out) -> Result<u8> {
    match cmd {
        TrustCmd::Export { collection, output } => {
            let mut ws = open_workspace(root)?;
            let fingerprint = export_trust(&mut ws, collection, output)?;
            out.emit(&serde_json::json!({"trust": output.join("trust.json"), "fingerprint": fingerprint}), || {
                format!(
                    "Wrote {} \nFingerprint (SHA-256): {fingerprint}\nDistribute it separately from archive media and publish the fingerprint independently.",
                    output.join("trust.json").display()
                )
            });
        }
        TrustCmd::Fingerprint { path } => {
            let file = if path.is_dir() { path.join("trust.json") } else { path.clone() };
            four_eve_core::model::TrustDoc::load(&file)?;
            let (digest, _) = hash_file(&file).map_err(|e| Error::io(file.display(), &e))?;
            out.emit(&serde_json::json!({"fingerprint": digest}), || digest.to_string());
        }
    }
    Ok(exit::OK)
}

pub fn withdraw(root: Option<&Path>, edition: &str, actor: &str, reason: &str, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    four_eve_storage::review::withdraw(&mut ws, edition, reason, actor)?;
    out.emit(&serde_json::json!({"withdrawn": edition, "reason_code": reason}), || {
        format!("Withdrew {edition} ({reason}). Serving stops now; the next release removes it. Copies exported earlier cannot be recalled.")
    });
    Ok(exit::OK)
}

pub fn correct(root: Option<&Path>, edition: &str, field: &str, value: &str, summary: &str, actor: &str, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    four_eve_storage::review::correct(&mut ws, edition, field, value, summary, actor)?;
    out.emit(&serde_json::json!({"corrected": edition, "field": field}), || {
        format!("Recorded a correction to {field} of {edition}. Create a release to publish it.")
    });
    Ok(exit::OK)
}

pub fn events(root: Option<&Path>, limit: usize, out: &Out) -> Result<u8> {
    let ws = open_workspace(root)?;
    let list = ws.events(limit)?;
    out.emit(&list, || {
        list.iter()
            .map(|e| {
                format!(
                    "{} {} {} {} {} {}",
                    e["seq"],
                    e["at"].as_str().unwrap_or(""),
                    e["actor"].as_str().unwrap_or(""),
                    e["kind"].as_str().unwrap_or(""),
                    e["subject"].as_str().unwrap_or(""),
                    e["outcome"].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    Ok(exit::OK)
}

pub fn export(root: Option<&Path>, collection: Option<&str>, output: &Path, label: Option<&str>, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    let slug = match collection {
        Some(c) => c.to_owned(),
        None => match list_collections(&ws)?.as_slice() {
            [one] => one.slug.clone(),
            _ => return Err(Error::new(Code::Usage, "choose a collection with --collection")),
        },
    };
    out.progress(&format!("Exporting {slug} to {} (verified copy)...", output.display()));
    match export_collection(&mut ws, &slug, output, label) {
        Ok(report) => {
            out.emit(&report, || format!("Exported release {} to {}: {} objects ({} bytes), verified after writing.\nDeliver the trusted reference separately: 4eve trust export --collection {slug} --output <dir>", report.release.as_ref().map_or(0, |r| r.sequence), output.display(), report.objects_restored, report.bytes_restored));
            Ok(exit::OK)
        }
        Err((e, report)) => {
            crate::bundle_cmds::report_failure(out, &e, &report);
            Ok(e.code.exit_code())
        }
    }
}
