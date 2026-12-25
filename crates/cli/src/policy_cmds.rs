//! `4eve collection policy`: show the collection's settings and preservation targets, or save
//! and discard drafts (published and enforced with the next release signed under the
//! collection's rule).

use crate::PolicyArgs;
use crate::common::Out;
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_storage::Workspace;
use four_eve_storage::policy::{self, PolicyView, Preservation, Proposed, Settings};

fn edits(args: &PolicyArgs) -> bool {
    args.description.is_some()
        || !args.languages.is_empty()
        || args.succession.is_some()
        || args.separation_of_duties.is_some()
        || args.class.is_some()
        || args.copies.is_some()
        || args.operators.is_some()
        || args.sites.is_some()
        || args.max_copies_per_operator.is_some()
        || args.offline_copies.is_some()
        || args.online_copies.is_some()
        || args.verify_online_days.is_some()
        || args.verify_offline_days.is_some()
}

/// The draft (or the published settings) with the command's flags applied.
fn proposed(base: &Settings, args: &PolicyArgs) -> Result<Proposed> {
    let mut p: Preservation = match &args.class {
        Some(class) => Preservation::for_class(class)?,
        None => base.preservation.clone(),
    };
    let optional = |v: u32| (v > 0).then_some(v);
    p.copies = args.copies.unwrap_or(p.copies);
    p.operators = args.operators.unwrap_or(p.operators);
    p.sites = args.sites.map_or(p.sites, optional);
    p.max_copies_per_operator = args.max_copies_per_operator.map_or(p.max_copies_per_operator, optional);
    p.offline_copies = args.offline_copies.unwrap_or(p.offline_copies);
    p.online_copies = args.online_copies.map_or(p.online_copies, optional);
    p.verify_online_days = args.verify_online_days.unwrap_or(p.verify_online_days);
    p.verify_offline_days = args.verify_offline_days.unwrap_or(p.verify_offline_days);
    Ok(Proposed {
        description: args.description.clone().or_else(|| base.description.clone()),
        languages: if args.languages.is_empty() { base.languages.clone() } else { args.languages.clone() },
        succession: args.succession.clone().or_else(|| base.succession.clone()),
        separation_of_duties: args.separation_of_duties.unwrap_or(base.separation_of_duties),
        preservation: p,
    })
}

fn describe(s: &Settings) -> String {
    let p = &s.preservation;
    let lines = [
        format!("  separation of duties: {}", if s.separation_of_duties { "required" } else { "not required" }),
        format!("  languages: {}", if s.languages.is_empty() { "-".to_owned() } else { s.languages.join(", ") }),
        format!("  description: {}", s.description.as_deref().unwrap_or("-")),
        format!("  succession: {}", s.succession.as_deref().unwrap_or("-")),
        format!(
            "  preservation ({}): {} copies with {} operators{}{}, {} offline{}; read online copies within {} days, offline within {}",
            p.class,
            p.copies,
            p.operators,
            p.sites.map(|v| format!(" at {v} sites")).unwrap_or_default(),
            p.max_copies_per_operator.map(|v| format!(" (at most {v} per operator)")).unwrap_or_default(),
            p.offline_copies,
            p.online_copies.map(|v| format!(", {v} online")).unwrap_or_default(),
            p.verify_online_days,
            p.verify_offline_days
        ),
    ];
    lines.join("\n")
}

fn render(v: &PolicyView) -> String {
    let mut out = format!(
        "Policy of {} (version {}{}), enforced now:\n{}",
        v.collection,
        v.active.version,
        v.published_in.map(|s| format!(", published in release {s}")).unwrap_or_default(),
        describe(&v.active)
    );
    if let Some(d) = &v.draft {
        out.push_str(&format!("\nDraft version {} by {} ({}), not yet in effect:\n", d.settings.version, d.updated_by, d.updated));
        for c in &v.changes {
            out.push_str(&format!("  {}: {} -> {}\n", c.field, c.before, c.after));
        }
    }
    let class = v.draft.as_ref().map_or(&v.active, |d| &d.settings).preservation.class.as_str();
    for note in &v.notes {
        out.push_str(&format!("\nNote: {} is {}; the {class} pilot policy is {}.", note.field, note.value, note.pilot));
    }
    out.push_str(&format!("\n{}", v.next_step));
    out
}

pub fn policy(ws: &mut Workspace, args: &PolicyArgs, out: &Out) -> Result<u8> {
    let view = if args.discard {
        if edits(args) {
            return Err(Error::new(Code::Usage, "--discard cannot be combined with changes"));
        }
        let actor = args.actor.as_deref().ok_or_else(|| Error::new(Code::Usage, "--discard needs --as <curator>"))?;
        policy::discard_draft(ws, &args.collection, actor)?
    } else if edits(args) {
        let actor = args.actor.as_deref().ok_or_else(|| Error::new(Code::Usage, "saving a draft needs --as <curator>"))?;
        let current = policy::view(ws, &args.collection)?;
        let base = current.draft.as_ref().map_or(&current.active, |d| &d.settings);
        policy::save_draft(ws, &args.collection, actor, proposed(base, args)?)?
    } else {
        policy::view(ws, &args.collection)?
    };
    out.emit(&view, || render(&view));
    Ok(exit::OK)
}
