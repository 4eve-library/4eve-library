//! Stewardship commands: custody status and scrubbing, repair, handoff and succession.

use crate::common::{Out, open_workspace, recovery_kit};
use crate::{CollectionCmd, CustodyCmd, RepairCmd};
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_core::fsutil::{FixedSpaceProbe, FsSpaceProbe, SpaceProbe};
use four_eve_core::model::TrustDoc;
use four_eve_storage::Workspace;
use four_eve_storage::custody::{RepairOptions, custody_status, plan_repair, run_repair, scrub};
use four_eve_storage::identity::NewCollection;
use four_eve_storage::succession::{HandoffOutcome, handoff, revoke, succeed};
use std::path::Path;

pub fn repair(root: Option<&Path>, cmd: &RepairCmd, out: &Out) -> Result<u8> {
    let (args, run) = match cmd {
        RepairCmd::Plan(a) => (a, false),
        RepairCmd::Run(a) => (a, true),
    };
    let mut ws = open_workspace(root)?;
    let probe: Box<dyn SpaceProbe> = match args.test_available_bytes {
        Some(n) => Box::new(FixedSpaceProbe(n)),
        None => Box::new(FsSpaceProbe),
    };
    let opts = RepairOptions { sources: &args.sources, space: probe.as_ref(), include_withdrawn: args.include_withdrawn };
    out.progress(&format!("Reading every copy of {} and its custody vault...", args.collection));
    let report = if run {
        let actor =
            args.actor.as_deref().ok_or_else(|| Error::new(Code::Usage, "repair run needs --as <identity> (a curator of the collection or an operator)"))?;
        run_repair(&mut ws, &args.collection, actor, &opts)?
    } else {
        plan_repair(&ws, &args.collection, &opts)?
    };
    out.emit(&report, || report.to_text());
    if report.outcome == "incomplete" {
        eprintln!("error {}: {} cop(ies) have no verified source available here", Code::CustodyUnrepairable, report.count("unrepairable"));
        return Ok(Code::CustodyUnrepairable.exit_code());
    }
    Ok(exit::OK)
}

pub fn custody(root: Option<&Path>, cmd: &CustodyCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        CustodyCmd::Status { max_age_days } => {
            let window = match max_age_days {
                Some(days) => *days,
                None => four_eve_storage::policy::verification_window(&ws)?,
            };
            let s = custody_status(&ws, window)?;
            out.emit(&s, || {
                format!(
                    "Custody vault: {} object(s), {} bytes.\nNever fully read: {}. Due (not read within {} days): {}. Damaged at last read: {}.\nOldest full read: {}. Newest: {}.\nQuarantined evidence files: {}. Last scrub: {}. Last repair: {}.",
                    s.objects,
                    s.bytes,
                    s.never_verified,
                    s.max_age_days,
                    s.due,
                    s.damaged,
                    s.oldest_verified.as_deref().unwrap_or("never"),
                    s.newest_verified.as_deref().unwrap_or("never"),
                    s.quarantined,
                    s.last_scrub.as_deref().unwrap_or("never"),
                    s.last_repair.as_deref().unwrap_or("never")
                )
            });
            Ok(exit::OK)
        }
        CustodyCmd::Media(cmd) => media(&mut ws, cmd, out),
        CustodyCmd::Scrub { max_age_days, max_objects, max_bytes, all } => {
            let window = match max_age_days {
                Some(days) => *days,
                None => four_eve_storage::policy::verification_window(&ws)?,
            };
            let r = scrub(&mut ws, window, *max_objects, *max_bytes, *all)?;
            out.emit(&r, || {
                let mut s = format!(
                    "Scrub: {} custody cop(ies) read ({} bytes), {} valid, {} problem(s). Due before: {}, after: {}.\n",
                    r.checked,
                    r.bytes_read,
                    r.valid,
                    r.problems.len(),
                    r.due_before,
                    r.due_after
                );
                for f in &r.problems {
                    s.push_str(&format!("  {} {}: {}\n", f.code, f.subject, f.message));
                }
                for c in &r.affected_collections {
                    s.push_str(&format!("Next: 4eve repair plan --collection {c}\n"));
                }
                s
            });
            Ok(if r.problems.is_empty() { exit::OK } else { exit::VERIFICATION_FAILED })
        }
    }
}

pub fn collection(ws: &mut Workspace, cmd: &CollectionCmd, out: &Out) -> Result<u8> {
    match cmd {
        CollectionCmd::Handoff { collection, to, actor } => match handoff(ws, collection, actor, to, &recovery_kit())? {
            HandoffOutcome::Completed(summary) => out.emit(&summary, || {
                format!(
                    "Handed {} from {} to {}.\nTransition release {} ({}) is co-signed under both the current and the next rule.\n{}'s key stays trusted only for releases created up to {}.\n{}",
                    summary.collection,
                    summary.from,
                    summary.to,
                    summary.release.sequence,
                    summary.release.sha256,
                    summary.from,
                    summary.retired_key_valid_until,
                    summary.next_step
                )
            }),
            HandoffOutcome::Pending(proposal) => {
                let value = serde_json::json!({"status": "proposed", "proposal": proposal});
                out.emit(&value, || crate::proposal_cmds::describe(&proposal, "The handoff takes effect when the transition release is signed."));
            }
        },
        CollectionCmd::Succeed {
            slug,
            from,
            trust,
            title,
            description,
            languages,
            curators,
            reviewers,
            separation_of_duties,
            succession,
            threshold,
            statement,
            actor,
        } => {
            let trust = TrustDoc::load(trust)?;
            let langs = if languages.is_empty() { vec!["en".to_owned()] } else { languages.clone() };
            let spec = NewCollection {
                slug,
                title,
                description: description.as_deref(),
                languages: &langs,
                curators,
                reviewers,
                separation_of_duties: *separation_of_duties,
                succession: succession.as_deref(),
                threshold: *threshold,
            };
            out.progress(&format!("Verifying the predecessor copy at {} with the supplied trust reference...", from.display()));
            let summary = succeed(ws, from, &trust, &spec, statement, actor)?;
            out.emit(&summary, || {
                let mut s = format!(
                    "Started successor collection {} ({}).\nContinues {} from its release {} (sha256 {}).\nStaged for review: {} item(s); {} object(s) carried with verified bytes; {} withdrawal(s) kept.\n",
                    summary.collection,
                    summary.collection_id,
                    summary.successor_of.collection_id,
                    summary.successor_of.release.sequence,
                    summary.successor_of.release.sha256,
                    summary.staged,
                    summary.objects_carried,
                    summary.withdrawals_kept
                );
                for n in &summary.not_carried {
                    s.push_str(&format!("  listed without bytes: {n}\n"));
                }
                for n in &summary.skipped {
                    s.push_str(&format!("  not carried: {n}\n"));
                }
                s.push_str("Nothing is published until reviewers approve each item. The successor has its own identifier and keys;\nreaders of the predecessor must explicitly choose to trust its new trust reference.");
                s
            });
        }
        CollectionCmd::Revoke { collection, curator, reason_code, actor } => {
            let summary = revoke(ws, collection, curator, actor, reason_code, &recovery_kit())?;
            out.emit(&summary, || {
                let release = match (&summary.release, &summary.proposal) {
                    (Some(r), _) => format!("Release {} ({}) is signed by {}.", r.sequence, r.sha256, actor),
                    (None, Some(p)) => format!("Fresh release {} awaits custodian signatures (proposal {}).", p.sequence.unwrap_or(0), p.proposal_id),
                    (None, None) => "No release was created.".to_owned(),
                };
                let mut release = release;
                for stale in &summary.proposals_stale {
                    release.push_str(&format!("\nNo longer publishable as signed: proposal {stale}"));
                }
                for d in &summary.delegations_needing_renewal {
                    release.push_str(&format!("\nDelegation {d} relied on the revoked key; the custodians must issue a new one"));
                }
                format!(
                    "Revoked {}'s key {} for {} ({}).\nRemaining curators: {}.\n{release}\n{}",
                    summary.revoked,
                    summary.key_id,
                    summary.collection,
                    summary.reason_code,
                    summary.remaining_curators.join(", "),
                    summary.next_step
                )
            });
        }
        _ => return Err(Error::new(Code::Internal, "unexpected collection command")),
    }
    Ok(exit::OK)
}

fn describe_media(m: &four_eve_storage::media::MediaView) -> String {
    format!(
        "{} {:<24} {:<10} release {} of {}, {} objects, {} bytes; last verified {}; due {}{}{}\n    {}",
        m.media_id,
        m.label,
        m.state,
        m.sequence,
        m.collection,
        m.objects,
        m.bytes,
        m.last_verified.as_deref().unwrap_or("never"),
        m.due,
        if m.superseded { " (a newer release exists)" } else { "" },
        m.lost_reason.as_ref().map(|r| format!(" - lost: {r}")).unwrap_or_default(),
        m.path
    )
}

fn media(ws: &mut Workspace, cmd: &crate::MediaCmd, out: &Out) -> Result<u8> {
    use four_eve_storage::media;
    match cmd {
        crate::MediaCmd::List { collection } => {
            let list = media::list(ws, collection.as_deref())?;
            out.emit(&list, || {
                if list.is_empty() {
                    return "No offline copies are registered; `4eve export --collection <c> --output <folder>` writes and registers one.".into();
                }
                list.iter().map(describe_media).collect::<Vec<_>>().join("\n")
            });
            Ok(exit::OK)
        }
        crate::MediaCmd::Verify { media: m, path } => {
            let check = media::verify(ws, m, path.as_deref())?;
            out.emit(&check, || {
                format!(
                    "{}\n{}: {} objects read, {} missing, {} corrupt.\n{}",
                    describe_media(&check.media),
                    check.outcome,
                    check.objects_checked,
                    check.missing,
                    check.corrupt,
                    check.next_step
                )
            });
            Ok(match check.outcome.as_str() {
                "valid" => exit::OK,
                media::UNREACHABLE | "incomplete" => exit::INCOMPLETE,
                _ => exit::VERIFICATION_FAILED,
            })
        }
        crate::MediaCmd::Lost { media: m, reason_code, actor } => {
            let view = media::declare_lost(ws, m, actor, reason_code)?;
            out.emit(&view, || {
                format!("{}\nRecorded as lost. It no longer counts as a copy; verifying it again, if it is found, reverses this.", describe_media(&view))
            });
            Ok(exit::OK)
        }
    }
}
