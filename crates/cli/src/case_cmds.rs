//! Rights case and rights report commands.

use crate::common::{Out, open_workspace};
use crate::{CaseCmd, RightsCmd};
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_storage::cases::{
    CaseView, Decide, OpenCase, acknowledge, appeal_case, case_for_token, close_case, decide_case, expiring_rights, list_cases, load_case, notify_partner,
    open_case, read_report, redact_case,
};
use four_eve_storage::identity::load_collection;
use std::path::Path;

fn case_text(c: &CaseView) -> String {
    let mut s = format!(
        "Case {} [{}] {} — {} {} ({})\nTarget: {} {}\nOpened {} by {}{}{}\n",
        c.case_id,
        c.state.to_uppercase(),
        c.kind,
        c.collection,
        c.target_kind,
        c.target,
        c.target_kind,
        c.target_title,
        c.opened,
        c.opened_by,
        if c.tracking { "; the reporter can follow it with their tracking token" } else { "" },
        c.restriction.as_ref().map(|r| format!("\nInterim restriction in force: {r} (nothing is served or listed)")).unwrap_or_default(),
    );
    s.push_str(&format!("Summary (private): {}\n", c.summary));
    if let Some(r) = &c.reporter {
        s.push_str(&format!("Reporter (private): {r}\n"));
    }
    for e in &c.entries {
        let d = &e.detail;
        let line = match e.kind.as_str() {
            "decision" => format!(
                "{} {}: {}, action {} — {}",
                d["stage"].as_str().unwrap_or(""),
                e.kind,
                d["outcome"].as_str().unwrap_or(""),
                d["action"].as_str().unwrap_or(""),
                d["reason"].as_str().unwrap_or("")
            ),
            "appeal" => format!("review requested: {}", d["grounds"].as_str().unwrap_or("")),
            "notification" => format!("{} {}{}", e.kind, d["partner"].as_str().unwrap_or(""), if d["peer"] == true { " (pinned peer)" } else { "" }),
            "acknowledgment" if d["automatic"] == true => format!(
                "acknowledgment {} (automatic: its signed inventory of {} holds release {})",
                d["partner"].as_str().unwrap_or(""),
                d["inventory"].as_str().unwrap_or(""),
                d["release"]["sequence"]
            ),
            "acknowledgment" => format!("{} {}", e.kind, d["partner"].as_str().unwrap_or("")),
            "published" => format!("{} published in release {}", d["effect"].as_str().unwrap_or(""), d["release"]["sequence"]),
            "evidence" => format!("evidence {} ({} bytes) {}", d["sha256"].as_str().unwrap_or(""), d["bytes"], d["label"].as_str().unwrap_or("")),
            other => other.to_owned(),
        };
        s.push_str(&format!("  {:>2}. {} {} {line}\n", e.seq, e.at, e.actor));
    }
    if !c.pending_acknowledgments.is_empty() {
        s.push_str(&format!("Waiting for acknowledgment from: {}\n", c.pending_acknowledgments.join(", ")));
    }
    if c.redacted.is_some() {
        s.push_str("Private data erased.\n");
    }
    s
}

fn emit_case(out: &Out, c: &CaseView, headline: &str) {
    out.emit(c, || format!("{headline}\n{}", case_text(c)));
}

pub fn case(root: Option<&Path>, cmd: &CaseCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        CaseCmd::Open { collection, target, kind, summary, reporter, evidence, from_report, interim, actor } => {
            let view = match from_report {
                Some(path) => {
                    if target.is_some() || kind.is_some() || summary.is_some() || reporter.is_some() {
                        return Err(Error::new(Code::Usage, "with --from-report the target, kind, summary and contact come from the report file"));
                    }
                    let report = read_report(path)?;
                    if report.request != "report" {
                        return Err(Error::new(Code::CaseReportInvalid, "this file requests a review; use `4eve case appeal --from-report`"));
                    }
                    let col = load_collection(&ws, collection)?;
                    if report.collection_id.as_deref() != Some(col.collection_id.as_str()) {
                        return Err(Error::new(
                            Code::CaseReportInvalid,
                            format!("the report is about collection {:?}, not {}", report.collection_id, col.collection_id),
                        ));
                    }
                    let mut text = report.description.clone().unwrap_or_default();
                    if let Some(e) = report.evidence.as_deref().filter(|e| !e.trim().is_empty()) {
                        text.push_str(&format!("\n\nEvidence the reporter holds: {}", e.trim()));
                    }
                    let spec = OpenCase {
                        collection,
                        target: report.edition_id.as_deref().unwrap_or_default(),
                        kind: report.kind.as_deref().unwrap_or_default(),
                        summary: &text,
                        reporter: report.contact.as_deref().filter(|c| !c.trim().is_empty()),
                        evidence,
                        interim: *interim,
                        token: Some(&report.token),
                    };
                    open_case(&mut ws, &spec, actor)?
                }
                None => {
                    let need =
                        |v: &Option<String>, flag: &str| v.clone().ok_or_else(|| Error::new(Code::Usage, format!("{flag} is required without --from-report")));
                    let (target, kind, summary) = (need(target, "--target")?, need(kind, "--kind")?, need(summary, "--summary")?);
                    let spec = OpenCase {
                        collection,
                        target: &target,
                        kind: &kind,
                        summary: &summary,
                        reporter: reporter.as_deref(),
                        evidence,
                        interim: *interim,
                        token: None,
                    };
                    open_case(&mut ws, &spec, actor)?
                }
            };
            emit_case(out, &view, "Opened a case. Nothing changes for readers until a decision, unless an interim restriction was requested.");
        }
        CaseCmd::List { collection, states } => {
            let list = list_cases(&ws, collection, states)?;
            out.emit(&list, || {
                if list.is_empty() {
                    return "No cases.".into();
                }
                list.iter()
                    .map(|c| format!("{} {:<9} {:<10} {} {} {}", c.case_id, c.state, c.kind, c.opened, c.target, c.target_title))
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        CaseCmd::Show { case } => {
            let view = load_case(&ws, case)?;
            out.emit(&view, || case_text(&view));
        }
        CaseCmd::Decide { case, outcome, action, reason, note, field, value, summary, actor } => {
            let d = Decide { outcome, action, reason, note: note.as_deref(), field: field.as_deref(), value: value.as_deref(), summary: summary.as_deref() };
            let view = decide_case(&mut ws, case, &d, actor)?;
            let follow_up = match action.as_str() {
                "withdraw" => " Serving stopped now; create a release to publish the withdrawal.",
                "correct" | "reinstate" => " Create a release to publish the change.",
                _ => "",
            };
            emit_case(out, &view, &format!("Recorded the decision ({outcome}, action {action}).{follow_up}"));
        }
        CaseCmd::Appeal { case, grounds, from_report, interim, actor } => {
            let view = match from_report {
                Some(path) => {
                    if grounds.is_some() {
                        return Err(Error::new(Code::Usage, "with --from-report the grounds come from the review request file"));
                    }
                    let report = read_report(path)?;
                    if report.request != "review" {
                        return Err(Error::new(Code::CaseReportInvalid, "this file is a new report; use `4eve case open --from-report`"));
                    }
                    let found = case_for_token(&ws, &report.token)?;
                    if case.as_ref().is_some_and(|c| c != &found) || report.case_id.as_ref().is_some_and(|c| c != &found) {
                        return Err(Error::new(Code::CaseReportInvalid, format!("the review request belongs to case {found}")));
                    }
                    appeal_case(&mut ws, &found, report.grounds.as_deref().unwrap_or_default(), *interim, Some(&report.token), actor)?
                }
                None => {
                    let case = case.as_ref().ok_or_else(|| Error::new(Code::Usage, "name the case, or use --from-report"))?;
                    let grounds = grounds.as_ref().ok_or_else(|| Error::new(Code::Usage, "--grounds is required without --from-report"))?;
                    appeal_case(&mut ws, case, grounds, *interim, None, actor)?
                }
            };
            emit_case(out, &view, "Recorded the request for review. It must be decided by a different reviewer than the first decision.");
        }
        CaseCmd::Notify { case, partner, channel, actor } => {
            let view = notify_partner(&mut ws, case, partner, channel.as_deref(), actor)?;
            emit_case(out, &view, &format!("Recorded the notification of {partner}."));
        }
        CaseCmd::Ack { case, partner, actor } => {
            let view = acknowledge(&mut ws, case, partner, actor)?;
            emit_case(out, &view, &format!("Recorded {partner}'s acknowledgment."));
        }
        CaseCmd::Close { case, actor } => {
            let view = close_case(&mut ws, case, actor)?;
            let warning = if view.pending_acknowledgments.is_empty() { String::new() } else { " Some partners never acknowledged; this is recorded.".into() };
            emit_case(out, &view, &format!("Closed the case.{warning}"));
        }
        CaseCmd::Redact { case, actor } => {
            let view = redact_case(&mut ws, case, actor)?;
            emit_case(out, &view, "Erased the private data of the case. Outcomes and public reasons remain.");
        }
    }
    Ok(exit::OK)
}

pub fn rights(root: Option<&Path>, cmd: &RightsCmd, out: &Out) -> Result<u8> {
    let ws = open_workspace(root)?;
    match cmd {
        RightsCmd::Expiring { collection, within_days } => {
            let list = expiring_rights(&ws, collection.as_deref(), *within_days)?;
            out.emit(&list, || {
                if list.is_empty() {
                    return format!("No grant expires within {within_days} days.");
                }
                list.iter()
                    .map(|g| {
                        format!(
                            "{} {:<8} {} {} — {} [{}] for {}",
                            g.valid_until,
                            g.status,
                            g.collection,
                            g.edition_id,
                            g.title,
                            g.actions.join(","),
                            g.audience
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
    }
    Ok(exit::OK)
}
