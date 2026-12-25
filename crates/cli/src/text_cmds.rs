//! `4eve ocr correct|history|compare`: corrected transcriptions and their history, available in
//! every build. Recognition itself (`4eve ocr prepare`) needs the optional `intelligence`
//! feature.

use crate::common::{Out, open_workspace};
use crate::{OcrCmd, OcrPrepareArgs};
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_storage::transcribe::{self, ChangeSummary, MAX_TEXT_BYTES, NewText};
use std::path::Path;

pub fn ocr(root: Option<&Path>, cmd: &OcrCmd, out: &Out) -> Result<u8> {
    match cmd {
        OcrCmd::Prepare(args) => prepare(args, out),
        OcrCmd::Correct { edition, file, corrects, note, actor } => {
            let size = std::fs::metadata(file).map_err(|e| Error::io(file.display(), &e))?.len();
            if size > MAX_TEXT_BYTES as u64 {
                return Err(Error::new(Code::ImportLimitExceeded, format!("{} is larger than {MAX_TEXT_BYTES} bytes", file.display())));
            }
            let text = std::fs::read(file).map_err(|e| Error::io(file.display(), &e))?;
            let mut ws = open_workspace(root)?;
            let done = transcribe::correct_text(&mut ws, &NewText { edition, corrects: corrects.as_deref(), text: &text, note, actor })?;
            out.emit(&done, || {
                format!(
                    "Recorded {} ({}) for {}, derived from {}.\n{}\n{}",
                    done.artifact.label.as_deref().unwrap_or(&done.artifact.id),
                    done.artifact.id,
                    done.title,
                    done.corrects,
                    describe_changes(&done.changes),
                    done.next_step
                )
            });
            Ok(exit::OK)
        }
        OcrCmd::History { edition } => {
            let ws = open_workspace(root)?;
            let h = transcribe::text_history(&ws, edition)?;
            out.emit(&h, || {
                let mut s = format!("{} ({}), {}\n", h.title, h.edition_id, h.state);
                for v in &h.versions {
                    let a = &v.artifact;
                    let by = a.transformation.as_ref().map(|t| {
                        format!(
                            "; {} {}{}{}",
                            t.tool,
                            t.tool_version,
                            t.reviewer.as_ref().map(|r| format!(" by {r}")).unwrap_or_default(),
                            t.performed.map(|p| format!(" at {}", p.format())).unwrap_or_default()
                        )
                    });
                    s.push_str(&format!(
                        "{}{} [{}] {}{}{}{}{}\n",
                        "  ".repeat(v.depth),
                        a.label.as_deref().unwrap_or(&a.id),
                        a.role,
                        a.id,
                        by.unwrap_or_default(),
                        v.words.map(|w| format!("; {w} words")).unwrap_or_default(),
                        if h.primary.as_deref() == Some(a.id.as_str()) {
                            "; opened first"
                        } else if v.superseded {
                            "; replaced by a correction"
                        } else {
                            ""
                        },
                        v.changes_from_parent.as_ref().map(|c| format!("\n{}  {}", "  ".repeat(v.depth), describe_changes(c))).unwrap_or_default()
                    ));
                }
                for n in &h.notes {
                    s.push_str(&format!("Correction {}: {}\n", n.date.format(), n.summary));
                }
                s
            });
            Ok(exit::OK)
        }
        OcrCmd::Compare { edition, from, to } => {
            let ws = open_workspace(root)?;
            let c = transcribe::compare_texts(&ws, edition, from.as_deref(), to.as_deref())?;
            out.emit(&c, || {
                let name = |r: &transcribe::TextRef| format!("{} ({}, {})", r.label.as_deref().unwrap_or(&r.artifact_id), r.role, r.artifact_id);
                let mut s = format!("{}: {} compared with {}\n{}\n", c.title, name(&c.to), name(&c.from), describe_changes(&c.summary));
                for page in c.comparison.pages.iter().filter(|p| !p.changes.is_empty()) {
                    s.push_str(&format!("Page {}{}:\n", page.page, if page.whole_page { " (too large to compare word by word)" } else { "" }));
                    for change in &page.changes {
                        let side = |t: &str| if t.is_empty() { "(nothing)".to_owned() } else { format!("\"{}\"", t.replace('\n', " ")) };
                        s.push_str(&format!("  {} -> {}\n", side(&change.a), side(&change.b)));
                    }
                }
                s
            });
            Ok(exit::OK)
        }
    }
}

fn describe_changes(c: &ChangeSummary) -> String {
    if c.changes == 0 {
        return format!("No word changed ({} words).", c.words_after);
    }
    format!("{} change(s) on {} page(s); {} of {} words unchanged, {} words now.", c.changes, c.changed_pages, c.unchanged, c.words_before, c.words_after)
}

#[cfg(feature = "intelligence")]
fn prepare(args: &OcrPrepareArgs, out: &Out) -> Result<u8> {
    crate::ocr_cmds::prepare(args, out)
}

#[cfg(not(feature = "intelligence"))]
fn prepare(_: &OcrPrepareArgs, _: &Out) -> Result<u8> {
    Err(Error::new(
        Code::FeatureUnavailable,
        "recognition needs a 4eve built with the optional intelligence features (cargo feature `intelligence`); correcting, comparing and reading texts work without it",
    ))
}
