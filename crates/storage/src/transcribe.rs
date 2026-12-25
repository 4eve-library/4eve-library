//! Corrected transcriptions (AI-01, ING-12). A person corrects the text read from a scan; the
//! correction is a new file derived from the text it corrects and attributed to that person, so
//! the scan, the machine OCR and every earlier correction stay exactly as they were (correction
//! history). The edition returns to review before the next release publishes the correction.

use crate::access::{Capability, authorize};
use crate::identity::load_collection;
use crate::import::staged_file;
use crate::review::{ItemRow, ensure_in_vault, load_item};
use crate::workspace::{Workspace, sql};
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::ids::{derived_id, prefix};
use four_eve_core::model::{ArtifactRecord, CorrectionNote, Quality, RightsRecord, Transformation, reading_order, superseded_texts};
use four_eve_core::ocr::{OCR_LAYER_MEDIA_TYPE, parse_layer};
use four_eve_core::textdiff::{Comparison, compare};
use rusqlite::params;
use serde::{Deserialize, Serialize};

/// Largest corrected text accepted, in bytes.
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
/// Recorded as the transformation tool of a correction made by a person.
pub const CORRECTION_TOOL: &str = "manual-correction";
const MAX_NOTE_CHARS: usize = 2000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeSummary {
    pub words_before: usize,
    pub words_after: usize,
    /// Words that are the same, in the same order, in both texts.
    pub unchanged: usize,
    /// Separate changed passages (a replaced, inserted or deleted run of words counts once).
    pub changes: usize,
    pub changed_pages: usize,
}

impl ChangeSummary {
    fn of(c: &Comparison) -> Self {
        Self {
            words_before: c.words_a,
            words_after: c.words_b,
            unchanged: c.unchanged,
            changes: c.pages.iter().map(|p| p.changes.len()).sum(),
            changed_pages: c.changed_pages,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextCorrection {
    pub item_id: String,
    pub edition_id: String,
    pub title: String,
    /// The new file.
    pub artifact: ArtifactRecord,
    /// The file it corrects.
    pub corrects: String,
    /// The item's state afterwards: a published edition returns to approved.
    pub state: String,
    pub changes: ChangeSummary,
    pub next_step: String,
}

/// A correction to record.
pub struct NewText<'a> {
    /// Edition or item.
    pub edition: &'a str,
    /// The file corrected (artifact id); by default the text opened first, else the scan.
    pub corrects: Option<&'a str>,
    pub text: &'a [u8],
    /// Public summary of what was corrected, shown with the edition. No personal data.
    pub note: &'a str,
    pub actor: &'a str,
}

fn base_type(media_type: &str) -> String {
    media_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// The verified bytes of one of an item's files: from custody or, before approval, staging.
pub fn item_file_bytes(ws: &Workspace, row: &ItemRow, artifact: &ArtifactRecord) -> Result<Vec<u8>> {
    for path in [ws.vault_object(artifact.sha256.hex()), staged_file(ws, &row.import_id, artifact.sha256.hex())] {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        if bytes.len() as u64 == artifact.bytes && Sha256Digest::of_bytes(&bytes) == artifact.sha256 {
            return Ok(bytes);
        }
    }
    Err(Error::new(Code::ObjectMissing, format!("no verified copy of {} is held here; run `4eve custody status` and repair it", artifact.sha256))
        .with_subject(artifact.id.clone()))
}

/// The text of a file when it has one: plain text, or the text an OCR layer records.
pub fn item_file_text(ws: &Workspace, row: &ItemRow, artifact: &ArtifactRecord) -> Result<Option<String>> {
    match base_type(&artifact.media_type).as_str() {
        "text/plain" | "text/markdown" => {
            let bytes = item_file_bytes(ws, row, artifact)?;
            String::from_utf8(bytes).map(Some).map_err(|_| Error::new(Code::ImportInvalid, format!("{} is not UTF-8 text", artifact.id)))
        }
        t if t == OCR_LAYER_MEDIA_TYPE => Ok(Some(parse_layer(&item_file_bytes(ws, row, artifact)?)?.text())),
        _ => Ok(None),
    }
}

/// Whether the declared rights permit recognizing or correcting the text (`ocr` or `transform`,
/// valid at `now`, for any audience). Reading permission never implies it.
fn permits_text_work(rights: &RightsRecord, now: Timestamp) -> bool {
    rights.grants.iter().any(|g| {
        g.actions.iter().any(|a| a == "ocr" || a == "transform")
            && g.valid_from.is_none_or(|from| from <= now)
            && g.valid_until.is_none_or(|until| now <= until)
    })
}

fn check_text(text: &[u8]) -> Result<&str> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(Error::new(Code::ImportLimitExceeded, format!("a corrected text is at most {MAX_TEXT_BYTES} bytes")));
    }
    let s = std::str::from_utf8(text).map_err(|_| Error::new(Code::ImportInvalid, "the corrected text is not UTF-8"))?;
    if s.trim().is_empty() {
        return Err(Error::new(Code::ImportInvalid, "the corrected text is empty"));
    }
    if s.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\u{c}')) {
        return Err(Error::new(Code::ImportInvalid, "the corrected text contains control characters other than line, tab and page breaks"));
    }
    Ok(s)
}

/// The file a correction applies to when none is named: the text opened first (the newest
/// correction, else a transcription, else machine OCR), or the scan when there is no text.
fn default_target(row: &ItemRow) -> Result<&ArtifactRecord> {
    let ordered = reading_order(row.artifacts.iter());
    if let Some(text) = ordered.iter().find(|a| base_type(&a.media_type).starts_with("text/")) {
        return Ok(text);
    }
    let scans: Vec<&&ArtifactRecord> = ordered.iter().filter(|a| a.role == "original" && base_type(&a.media_type).starts_with("image/")).collect();
    match scans.as_slice() {
        [one] => Ok(one),
        _ => Err(Error::new(
            Code::Usage,
            format!(
                "choose the file to correct with --corrects; files of {}: {}",
                row.edition.title,
                row.artifacts.iter().map(|a| format!("{} ({}, {})", a.id, a.role, a.label.as_deref().unwrap_or("-"))).collect::<Vec<_>>().join("; ")
            ),
        )),
    }
}

/// Record a corrected transcription.
pub fn correct_text(ws: &mut Workspace, new: &NewText<'_>) -> Result<TextCorrection> {
    let _lease = ws.lease("correction")?;
    ws.atomically(|ws| record_correction(ws, new))
}

fn record_correction(ws: &mut Workspace, new: &NewText<'_>) -> Result<TextCorrection> {
    let row = load_item(ws, new.edition)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, new.actor, Capability::CorrectText, Some(&col))?;
    if !["staged", "held", "approved", "published"].contains(&row.state.as_str()) {
        return Err(Error::new(Code::InvalidState, format!("cannot correct the text of an item in state {}", row.state)));
    }
    let note = new.note.trim();
    if note.is_empty() || note.chars().count() > MAX_NOTE_CHARS || note.chars().any(char::is_control) {
        return Err(Error::new(Code::Usage, format!("give a public note of 1 to {MAX_NOTE_CHARS} characters on one line saying what was corrected")));
    }
    let now = ws.now()?;
    if !permits_text_work(&row.rights, now) {
        return Err(Error::new(
            Code::PolicyDenied,
            format!(
                "the rights of {} do not permit recognizing or correcting its text (an ocr or transform grant is needed; reading permission is not enough)",
                row.edition.title
            ),
        ));
    }
    let text = check_text(new.text)?;
    let corrected = match new.corrects {
        Some(id) => {
            row.artifacts.iter().find(|a| a.id == id).ok_or_else(|| Error::new(Code::NotFound, format!("{id} is not a file of {}", row.edition.title)))?
        }
        None => default_target(&row)?,
    };
    let sha256 = Sha256Digest::of_bytes(new.text);
    if let Some(same) = row.artifacts.iter().find(|a| a.sha256 == sha256) {
        return Err(Error::new(
            Code::Usage,
            format!("the corrected text is identical to {} ({}); nothing to record", same.id, same.label.as_deref().unwrap_or("-")),
        ));
    }
    let before = item_file_text(ws, &row, corrected)?.unwrap_or_default();
    let changes = ChangeSummary::of(&compare(&before, text));
    let previous = row.artifacts.iter().filter(|a| a.transformation.as_ref().is_some_and(|t| t.tool == CORRECTION_TOOL)).count();
    let artifact = ArtifactRecord {
        id: derived_id(prefix::ARTIFACT, &[&row.edition.id, "correction", sha256.hex()]),
        edition_id: row.edition.id.clone(),
        sha256: sha256.clone(),
        bytes: new.text.len() as u64,
        media_type: "text/plain; charset=utf-8".into(),
        format_version: None,
        role: "transcription".into(),
        label: Some(format!("Corrected transcription {}", previous + 1)),
        derived_from: Some(corrected.id.clone()),
        transformation: Some(Transformation {
            tool: CORRECTION_TOOL.into(),
            tool_version: "1".into(),
            configuration: Some(format!(
                "corrected by hand from {} ({}) against the scan",
                corrected.label.as_deref().unwrap_or(&corrected.id),
                corrected.role
            )),
            performed: Some(now),
            reviewer: Some(new.actor.to_owned()),
        }),
        quality: Some(Quality { kind: "manual-review".into(), score_permille: None, note: Some(note.to_owned()) }),
        pages: corrected.pages,
        text_access: Some("text".into()),
        included: false,
        extensions: Default::default(),
    };
    let staged = staged_file(ws, &row.import_id, sha256.hex());
    four_eve_core::fsutil::write_atomic(&staged, new.text)?;
    let approved = matches!(row.state.as_str(), "approved" | "published");
    if approved {
        // Already past approval: the bytes go into custody now, as approval would have done.
        ensure_in_vault(ws, &row.import_id, &artifact)?;
    }
    let mut edition = row.edition.clone();
    edition.corrections.push(CorrectionNote {
        id: derived_id("cor", &[&edition.id, &now.format(), "text", sha256.hex()]),
        date: now,
        field: "text".into(),
        summary: note.to_owned(),
    });
    let mut artifacts = row.artifacts.clone();
    artifacts.push(artifact.clone());
    let state = if row.state == "published" { "approved" } else { row.state.as_str() };
    ws.db
        .execute(
            "UPDATE items SET edition = ?1, artifacts = ?2, state = ?3, updated = ?4 WHERE item_id = ?5",
            params![
                serde_json::to_string(&edition).unwrap_or_default(),
                serde_json::to_string(&artifacts).unwrap_or_default(),
                state,
                now.format(),
                row.item_id
            ],
        )
        .map_err(sql)?;
    ws.event(
        "item.text_corrected",
        new.actor,
        &row.edition.id,
        "ok",
        serde_json::json!({"artifact": artifact.id, "corrects": corrected.id, "sha256": sha256.hex(), "bytes": artifact.bytes, "changes": changes}),
    )?;
    let next_step = if approved {
        "The edition is back in the approved state; the next release (`4eve release create`) publishes the correction. Earlier texts stay as correction history.".to_owned()
    } else {
        "The item still waits for its rights review; once approved, the next release publishes the correction with the earlier texts.".to_owned()
    };
    Ok(TextCorrection {
        item_id: row.item_id.clone(),
        edition_id: row.edition.id.clone(),
        title: row.edition.title.clone(),
        artifact,
        corrects: corrected.id.clone(),
        state: state.to_owned(),
        changes,
        next_step,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextVersion {
    pub artifact: ArtifactRecord,
    /// A later correction replaces it (kept as history; not searched or cited).
    pub superseded: bool,
    /// Steps from the original: 0 for a scan or other original, 1 for text read from it, ...
    pub depth: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<usize>,
    /// Changes from the file it derives from, when both have text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes_from_parent: Option<ChangeSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextHistory {
    pub item_id: String,
    pub edition_id: String,
    pub title: String,
    pub state: String,
    /// The text a reader opens first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<String>,
    pub versions: Vec<TextVersion>,
    /// Public notes of text corrections, oldest first.
    pub notes: Vec<CorrectionNote>,
}

fn depth_of(artifacts: &[ArtifactRecord], artifact: &ArtifactRecord) -> usize {
    let mut depth = 0;
    let mut current = artifact;
    while let Some(parent) = current.derived_from.as_ref().and_then(|p| artifacts.iter().find(|a| &a.id == p)) {
        depth += 1;
        current = parent;
        if depth > artifacts.len() {
            break;
        }
    }
    depth
}

/// Files in derivation order: each file directly after its parent; siblings by date, then
/// machine reading before word layers before transcriptions, then id.
fn derivation_order(mut versions: Vec<TextVersion>) -> Vec<TextVersion> {
    let rank = |role: &str| match role {
        "original" => 0,
        "ocr" => 1,
        "ocr-layer" => 2,
        "transcription" => 3,
        _ => 4,
    };
    versions.sort_by(|x, y| {
        let key = |v: &TextVersion| (v.artifact.transformation.as_ref().and_then(|t| t.performed), rank(&v.artifact.role), v.artifact.id.clone());
        key(x).cmp(&key(y))
    });
    let index: std::collections::BTreeMap<&str, usize> = versions.iter().enumerate().map(|(i, v)| (v.artifact.id.as_str(), i)).collect();
    let parent = |v: &TextVersion| v.artifact.derived_from.as_deref().and_then(|p| index.get(p).copied()).filter(|p| versions[*p].artifact.id != v.artifact.id);
    let mut order = Vec::with_capacity(versions.len());
    let mut seen = vec![false; versions.len()];
    let mut stack: Vec<usize> = (0..versions.len()).filter(|i| parent(&versions[*i]).is_none()).rev().collect();
    // Files caught in a derivation cycle have no root; they follow the rest in sorted order.
    stack.splice(0..0, (0..versions.len()).rev());
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        order.push(i);
        stack.extend((0..versions.len()).filter(|c| !seen[*c] && parent(&versions[*c]) == Some(i)).rev());
    }
    let mut slots: Vec<Option<TextVersion>> = versions.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

/// Every file of an edition in derivation order, with the changes each text makes to its parent.
pub fn text_history(ws: &Workspace, edition: &str) -> Result<TextHistory> {
    let row = load_item(ws, edition)?;
    let superseded = superseded_texts(row.artifacts.iter());
    let primary = reading_order(row.artifacts.iter()).into_iter().find(|a| base_type(&a.media_type).starts_with("text/")).map(|a| a.id.clone());
    let mut versions = Vec::new();
    for a in &row.artifacts {
        let text = item_file_text(ws, &row, a)?;
        let parent_text = match a.derived_from.as_ref().and_then(|p| row.artifacts.iter().find(|x| &x.id == p)) {
            Some(parent) if text.is_some() => item_file_text(ws, &row, parent)?,
            _ => None,
        };
        versions.push(TextVersion {
            superseded: superseded.contains(&a.id),
            depth: depth_of(&row.artifacts, a),
            words: text.as_ref().map(|t| t.split_whitespace().count()),
            changes_from_parent: match (&parent_text, &text) {
                (Some(before), Some(after)) => Some(ChangeSummary::of(&compare(before, after))),
                _ => None,
            },
            artifact: a.clone(),
        });
    }
    let versions = derivation_order(versions);
    Ok(TextHistory {
        item_id: row.item_id.clone(),
        edition_id: row.edition.id.clone(),
        title: row.edition.title.clone(),
        state: row.state.clone(),
        primary,
        versions,
        notes: row.edition.corrections.iter().filter(|c| c.field == "text").cloned().collect(),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextRef {
    pub artifact_id: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextComparison {
    pub edition_id: String,
    pub title: String,
    pub from: TextRef,
    pub to: TextRef,
    pub summary: ChangeSummary,
    pub comparison: Comparison,
}

/// Compare two texts of an edition page by page and word by word. By default `to` is the text
/// opened first and `from` the text it derives from (or, for a text read from a scan, the
/// machine OCR of that scan).
pub fn compare_texts(ws: &Workspace, edition: &str, from: Option<&str>, to: Option<&str>) -> Result<TextComparison> {
    let row = load_item(ws, edition)?;
    let find =
        |id: &str| row.artifacts.iter().find(|a| a.id == id).ok_or_else(|| Error::new(Code::NotFound, format!("{id} is not a file of {}", row.edition.title)));
    let to = match to {
        Some(id) => find(id)?,
        None => reading_order(row.artifacts.iter())
            .into_iter()
            .find(|a| base_type(&a.media_type).starts_with("text/"))
            .ok_or_else(|| Error::new(Code::ContentUnavailable, format!("{} has no text to compare", row.edition.title)))?,
    };
    let from = match from {
        Some(id) => find(id)?,
        None => {
            let parent = to.derived_from.as_ref().and_then(|p| row.artifacts.iter().find(|a| &a.id == p));
            match parent {
                Some(p) if p.role != "original" => p,
                _ => row
                    .artifacts
                    .iter()
                    .find(|a| a.role == "ocr" && a.id != to.id && a.derived_from == to.derived_from)
                    .or(parent)
                    .ok_or_else(|| Error::new(Code::Usage, "name the text to compare with --from"))?,
            }
        }
    };
    let text = |a: &ArtifactRecord| -> Result<String> {
        item_file_text(ws, &row, a)?.ok_or_else(|| Error::new(Code::ContentUnavailable, format!("{} ({}) has no text to compare", a.id, a.media_type)))
    };
    let comparison = compare(&text(from)?, &text(to)?);
    let r = |a: &ArtifactRecord| TextRef { artifact_id: a.id.clone(), role: a.role.clone(), label: a.label.clone() };
    Ok(TextComparison {
        edition_id: row.edition.id.clone(),
        title: row.edition.title.clone(),
        from: r(from),
        to: r(to),
        summary: ChangeSummary::of(&comparison),
        comparison,
    })
}
