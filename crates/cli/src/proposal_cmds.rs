//! Multi-party approval commands: proposals, offline signing on custodians' own devices,
//! custodian changes and delegated routine publishing.

use crate::common::{Out, open_workspace, recovery_kit};
use crate::{CollectionCmd, ProposalCmd};
use four_eve_core::clock::Timestamp;
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_storage::Workspace;
use four_eve_storage::proposals::{self, CustodianChange, ProposalView, SignOutcome};
use four_eve_storage::release::ReleaseSummary;
use std::path::Path;

pub fn emit_release(out: &Out, summary: &ReleaseSummary) {
    out.emit(summary, || {
        format!(
            "Signed release {} of {} by {}\n  sha256: {}\n  editions listed: {} ({} metadata-only)\n  objects included: {} ({} bytes)\n  not listed publicly: {}\n  withdrawn entries: {}\n  bundle: {}",
            summary.sequence,
            summary.collection,
            summary.signer,
            summary.sha256,
            summary.editions,
            summary.metadata_only.len(),
            summary.objects_included,
            summary.bytes_included,
            summary.not_listed.len(),
            summary.withdrawn,
            summary.path
        )
    });
}

/// A human-readable account of a proposal: what it publishes, the rule, who signed, what is missing.
pub fn describe(p: &ProposalView, note: &str) -> String {
    let mut s = format!("Proposal {} ({}) for {}: {}\n", p.proposal_id, p.kind, p.collection, p.state);
    if p.kind == proposals::KIND_DELEGATION {
        s.push_str(&format!(
            "  delegation: {} may sign routine releases alone until {}\n",
            p.detail.delegate.as_deref().unwrap_or("?"),
            p.detail.valid_until.as_deref().unwrap_or("?")
        ));
    } else if let Some(r) = &p.detail.release {
        s.push_str(&format!(
            "  release {}: {} edition(s) ({} metadata-only), {} object(s), {} withdrawn entr{}\n",
            r.sequence,
            r.editions,
            r.metadata_only.len(),
            r.objects_included,
            r.withdrawn,
            if r.withdrawn == 1 { "y" } else { "ies" }
        ));
    }
    if let Some(c) = &p.detail.change {
        let mut parts = Vec::new();
        if !c.add.is_empty() {
            parts.push(format!("add {}", c.add.join(", ")));
        }
        if !c.remove.is_empty() {
            parts.push(format!("retire {}", c.remove.join(", ")));
        }
        if let Some(t) = c.threshold {
            parts.push(format!("threshold {t}"));
        }
        s.push_str(&format!("  custodian change: {}\n", parts.join("; ")));
    }
    s.push_str(&format!("  signs: {} (sha256 {})\n", p.signed_path, p.sha256));
    let r = &p.requirement;
    s.push_str(&format!("  rule: {} of {} current custodians ({})", r.threshold, r.custodians.len(), r.custodians.join(", ")));
    if let (Some(next), Some(k)) = (&r.next_custodians, r.next_threshold) {
        s.push_str(&format!(" and {k} of {} next ({})", next.len(), next.join(", ")));
    }
    if !r.must_sign.is_empty() {
        s.push_str(&format!("; must sign: {}", r.must_sign.join(", ")));
    }
    s.push('\n');
    for signer in &p.signers {
        s.push_str(&format!("  signed by {} ({}) at {}{}\n", signer.name, signer.key_id, signer.at, if signer.counts { "" } else { " - no longer counts" }));
    }
    match p.state.as_str() {
        "open" => s.push_str(&format!(
            "  still needed: {}\n  next: 4eve proposal sign {} --as <custodian>, or for a custodian's own device: 4eve proposal export {} --output <dir>\n",
            p.still_needed, p.proposal_id, p.proposal_id
        )),
        "stale" => s.push_str(&format!("  stale: {}\n", p.detail.stale_reason.as_deref().unwrap_or("the workspace changed"))),
        "discarded" => s.push_str(&format!("  discarded: {}\n", p.detail.discard_reason.as_deref().unwrap_or("-"))),
        _ => {}
    }
    s.push_str(note);
    s.trim_end().to_owned()
}

fn emit_outcome(out: &Out, outcome: &SignOutcome) {
    out.emit(outcome, || {
        let mut s = describe(&outcome.proposal, "");
        if let Some(r) = &outcome.release {
            s.push_str(&format!("\nPublished release {} of {} ({}), signed by {}.", r.sequence, r.collection, r.sha256, r.signer));
        }
        if let Some(d) = &outcome.delegation {
            s.push_str(&format!(
                "\nDelegation {} is active: {} may publish routine releases of {} until {} (after release {}).",
                d.delegation_id, d.delegate, d.collection, d.valid_until, d.after_sequence
            ));
        }
        s
    });
}

pub fn proposal(root: Option<&Path>, cmd: &ProposalCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        ProposalCmd::List { collection, states } => {
            let refs: Vec<&str> = states.iter().map(String::as_str).collect();
            let list = proposals::list(&ws, collection.as_deref(), &refs)?;
            out.emit(&list, || {
                if list.is_empty() {
                    return "No proposals match.".to_owned();
                }
                list.iter()
                    .map(|p| {
                        format!(
                            "{} {:<10} {:<9} {:<16} {}",
                            p.proposal_id,
                            p.kind,
                            p.state,
                            p.collection,
                            if p.state == "open" { format!("needs {}", p.still_needed) } else { p.updated.clone() }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        ProposalCmd::Show { id } => {
            let p = proposals::load(&ws, id)?;
            out.emit(&p, || describe(&p, ""));
        }
        ProposalCmd::Sign { id, actor } => emit_outcome(out, &proposals::sign(&mut ws, id, actor, &recovery_kit())?),
        ProposalCmd::Attach { id, signatures, from } => {
            let mut files = Vec::new();
            for path in signatures {
                files.push((path.display().to_string(), std::fs::read(path).map_err(|e| Error::io(path.display(), &e))?));
            }
            if let Some(dir) = from {
                let sigdir = dir.join("signatures");
                let mut names: Vec<_> = std::fs::read_dir(&sigdir)
                    .map_err(|e| Error::io(sigdir.display(), &e))?
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "json"))
                    .collect();
                names.sort();
                for path in names {
                    files.push((path.display().to_string(), std::fs::read(&path).map_err(|e| Error::io(path.display(), &e))?));
                }
            }
            emit_outcome(out, &proposals::attach(&mut ws, id, &files, &recovery_kit())?);
        }
        ProposalCmd::Export { id, output } => {
            let summary = proposals::export(&mut ws, id, output)?;
            out.emit(&summary, || {
                format!(
                    "Exported proposal {} ({} files, sha256 {}) to {}.\n{}",
                    summary.proposal_id, summary.files, summary.sha256, summary.output, summary.next_step
                )
            });
        }
        ProposalCmd::Discard { id, actor, reason } => {
            let p = proposals::discard(&mut ws, id, actor, reason)?;
            out.emit(&p, || describe(&p, ""));
        }
    }
    Ok(exit::OK)
}

/// `4eve sign`: review an exported proposal and sign it with a key held in this workspace.
pub fn sign(root: Option<&Path>, dir: &Path, actor: &str, output: Option<&Path>, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    let sig = proposals::sign_offline(&mut ws, dir, actor, output)?;
    out.emit(&sig, || {
        format!(
            "Reviewed proposal {} ({}):\n  {}\nSigned as {} ({}); the signature covers sha256 {} only.\nSignature: {}\nReturn it to the coordinator: 4eve proposal attach {} --from <this directory>",
            sig.proposal_id,
            sig.kind,
            sig.review.join("\n  "),
            sig.signer,
            sig.key_id,
            sig.sha256,
            sig.signature_file,
            sig.proposal_id
        )
    });
    Ok(exit::OK)
}

pub fn collection(ws: &mut Workspace, cmd: &CollectionCmd, out: &Out) -> Result<u8> {
    match cmd {
        CollectionCmd::Custodians { collection, add, remove, threshold, actor } => {
            let change = CustodianChange { add: add.clone(), remove: remove.clone(), threshold: *threshold, label: "custodians".into() };
            emit_outcome(out, &proposals::change_custodians(ws, collection, actor, change, &recovery_kit())?);
        }
        CollectionCmd::Delegate { collection, to, until, actor } => {
            let until = Timestamp::parse(until).map_err(|_| Error::new(Code::Usage, "--until takes an RFC 3339 UTC time such as 2027-01-31T23:59:59Z"))?;
            emit_outcome(out, &proposals::delegate(ws, collection, actor, to, until, &recovery_kit())?);
        }
        CollectionCmd::Undelegate { collection, publisher, reason_code, actor } => {
            let r = proposals::undelegate(ws, collection, actor, publisher, reason_code, &recovery_kit())?;
            out.emit(&r, || {
                let release = match (&r.release, &r.proposal) {
                    (Some(rel), _) => format!("\nFresh release {} ({}) signed by the custodians.", rel.sequence, rel.sha256),
                    (None, Some(p)) => format!("\nFresh release awaits custodian signatures (proposal {}).", p.proposal_id),
                    _ => String::new(),
                };
                format!(
                    "Revoked {} delegation(s) of {} ({}) for {} ({}).{release}\n{}",
                    r.delegations_revoked, r.delegate, r.key_id, r.collection, r.reason_code, r.next_step
                )
            });
        }
        CollectionCmd::Delegations { collection } => {
            let list = proposals::list_delegations(ws, collection)?;
            out.emit(&list, || {
                if list.is_empty() {
                    return "No delegations.".to_owned();
                }
                list.iter()
                    .map(|d| {
                        format!(
                            "{} {:<14} {:<13} {} .. {} after release {} ({} custodian signature(s))",
                            d.delegation_id, d.delegate, d.status, d.valid_from, d.valid_until, d.after_sequence, d.custodian_signatures
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        _ => return Err(Error::new(Code::Internal, "unexpected collection command")),
    }
    Ok(exit::OK)
}
