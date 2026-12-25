//! Parallel comparison of descriptions and reversible grouping (ING-06, UX-09).
//!
//! Exact duplicate bytes and likely bibliographic matches (a shared identifier or the same
//! title) are identified separately. A curator or reviewer may group an edition with the work of
//! another edition. Both descriptions, their files, rights and claims stay exactly as recorded;
//! only the work the edition is listed under changes, from the next release on, and the grouping
//! can be undone.

use crate::access::{Capability, authorize};
use crate::identity::load_collection;
use crate::import::simple_key;
use crate::review::{ItemRow, load_item, load_items};
use crate::workspace::{Workspace, sql};
use four_eve_core::error::{Code, Error, Result};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub const SAME_BYTES: &str = "same-bytes";
pub const SHARED_IDENTIFIER: &str = "shared-identifier";
pub const SAME_TITLE: &str = "same-title";
/// Not a match but a grouping: the two editions are listed under one work.
pub const SAME_WORK: &str = "same-work";

/// One description in a comparison.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Side {
    pub item_id: String,
    pub edition_id: String,
    pub work_id: String,
    pub state: String,
    pub title: String,
    pub imported_by: String,
    pub source: String,
    /// Why this edition is shown with the compared one: `same-bytes`, `shared-identifier`,
    /// `same-title`, `same-work` (empty for the compared edition itself).
    pub matches: Vec<String>,
    /// The work this edition was listed under before a reviewer grouped it, if grouped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grouped_from: Option<String>,
}

/// One field across all sides, in the order of `Comparison::sides`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldRow {
    pub field: String,
    pub values: Vec<Option<String>>,
    /// Every side records the same value.
    pub same: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Comparison {
    pub collection: String,
    /// The compared edition first, then its likely matches.
    pub sides: Vec<Side>,
    pub fields: Vec<FieldRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grouping {
    pub item_id: String,
    pub edition_id: String,
    pub work_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grouped_from: Option<String>,
    pub next_step: String,
}

fn grouped_from(ws: &Workspace, item_id: &str) -> Result<Option<String>> {
    ws.db.query_row("SELECT merged_from FROM items WHERE item_id = ?1", params![item_id], |r| r.get(0)).map_err(sql)
}

fn source(ws: &Workspace, import_id: &str) -> Result<String> {
    let row: Option<(String, Option<String>)> = ws
        .db
        .query_row("SELECT source_name, provenance FROM imports WHERE import_id = ?1", params![import_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(sql)?;
    Ok(match row {
        Some((name, Some(provenance))) if !provenance.is_empty() => format!("{name} ({provenance})"),
        Some((name, _)) => name,
        None => import_id.to_owned(),
    })
}

/// Why `other` is a likely match of `item`, if it is.
fn reasons(item: &ItemRow, other: &ItemRow) -> Vec<String> {
    let mut out = Vec::new();
    if item.artifacts.iter().any(|a| other.artifacts.iter().any(|b| a.sha256 == b.sha256)) {
        out.push(SAME_BYTES.to_owned());
    }
    let ids = |i: &ItemRow| i.edition.identifiers.iter().map(|x| simple_key(&x.value)).filter(|v| !v.is_empty()).collect::<Vec<_>>();
    let theirs = ids(other);
    if ids(item).iter().any(|v| theirs.contains(v)) {
        out.push(SHARED_IDENTIFIER.to_owned());
    }
    if simple_key(&item.edition.title) == simple_key(&other.edition.title) {
        out.push(SAME_TITLE.to_owned());
    }
    out
}

fn text(values: impl IntoIterator<Item = String>) -> Option<String> {
    let joined = values.into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join("; ");
    (!joined.is_empty()).then_some(joined)
}

fn fields(ws: &Workspace, items: &[&ItemRow]) -> Result<Vec<FieldRow>> {
    type Getter = fn(&ItemRow) -> Option<String>;
    let getters: [(&str, Getter); 14] = [
        ("title", |i| Some(i.edition.title.clone())),
        ("alternate_titles", |i| text(i.edition.alternate_titles.iter().map(|t| t.value.clone()))),
        ("contributors", |i| text(i.edition.contributors.iter().map(|c| format!("{} ({})", c.name, c.role)))),
        ("language", |i| Some(i.edition.language.clone())),
        ("date", |i| i.edition.date.value.clone().map(|v| if i.edition.date.approximate { format!("about {v}") } else { v })),
        ("edition_statement", |i| i.edition.edition_statement.clone()),
        ("publisher", |i| i.edition.publisher.clone()),
        ("place", |i| i.edition.place.clone()),
        ("identifiers", |i| text(i.edition.identifiers.iter().map(|x| format!("{}:{}", x.scheme, x.value)))),
        ("subjects", |i| text(i.edition.subjects.iter().map(|s| s.value.clone()))),
        ("description", |i| i.edition.description.clone()),
        ("provenance", |i| i.edition.provenance.clone().or_else(|| i.edition.source_institution.clone())),
        ("files", |i| text(i.artifacts.iter().map(|a| format!("{} {} {} bytes sha256:{}", a.role, a.media_type, a.bytes, &a.sha256.hex()[..12])))),
        ("rights", |i| Some(format!("{}: {}", i.rights.basis, i.rights.statement))),
    ];
    let mut rows: Vec<FieldRow> = getters
        .iter()
        .map(|(field, get)| {
            let values: Vec<Option<String>> = items.iter().map(|i| get(i)).collect();
            let same = values.windows(2).all(|w| w[0] == w[1]);
            FieldRow { field: (*field).to_owned(), values, same }
        })
        .collect();
    let mut sources = Vec::new();
    for i in items {
        sources.push(Some(source(ws, &i.import_id)?));
    }
    let same = sources.windows(2).all(|w| w[0] == w[1]);
    rows.push(FieldRow { field: "source".into(), values: sources, same });
    let works: Vec<Option<String>> = items.iter().map(|i| Some(i.edition.work_id.clone())).collect();
    let same = works.windows(2).all(|w| w[0] == w[1]);
    rows.push(FieldRow { field: "work".into(), values: works, same });
    Ok(rows)
}

/// Compare an item's description with its likely matches in the same collection, field by field.
pub fn compare(ws: &Workspace, item: &str) -> Result<Comparison> {
    let item = load_item(ws, item)?;
    let others: Vec<ItemRow> = load_items(ws, &item.collection, &["staged", "held", "approved", "published"])?
        .into_iter()
        .filter(|o| o.item_id != item.item_id)
        .filter(|o| !reasons(&item, o).is_empty() || o.edition.work_id == item.edition.work_id)
        .collect();
    let side = |row: &ItemRow, matches: Vec<String>| -> Result<Side> {
        Ok(Side {
            item_id: row.item_id.clone(),
            edition_id: row.edition.id.clone(),
            work_id: row.edition.work_id.clone(),
            state: row.state.clone(),
            title: row.edition.title.clone(),
            imported_by: row.imported_by.clone(),
            source: source(ws, &row.import_id)?,
            matches,
            grouped_from: grouped_from(ws, &row.item_id)?,
        })
    };
    let mut sides = vec![side(&item, Vec::new())?];
    for o in &others {
        let mut why = reasons(&item, o);
        if o.edition.work_id == item.edition.work_id {
            why.push(SAME_WORK.to_owned());
        }
        sides.push(side(o, why)?);
    }
    let all: Vec<&ItemRow> = std::iter::once(&item).chain(others.iter()).collect();
    Ok(Comparison { collection: item.collection.clone(), sides, fields: fields(ws, &all)? })
}

fn set_work(ws: &mut Workspace, item: &ItemRow, work_id: &str, grouped_from: Option<&str>) -> Result<()> {
    let mut edition = item.edition.clone();
    edition.work_id = work_id.to_owned();
    ws.db
        .execute(
            "UPDATE items SET edition = ?1, merged_from = ?2, updated = ?3 WHERE item_id = ?4",
            params![serde_json::to_string(&edition).unwrap_or_default(), grouped_from, ws.now()?.format(), item.item_id],
        )
        .map_err(sql)?;
    Ok(())
}

/// List `item`'s edition under the work of `with` (an edition of the same collection), keeping
/// its own description; undone by `ungroup`.
pub fn group(ws: &mut Workspace, item: &str, with: &str, actor: &str) -> Result<Grouping> {
    let _lease = ws.lease("grouping")?;
    let row = load_item(ws, item)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, actor, Capability::GroupEditions, Some(&col))?;
    if matches!(row.state.as_str(), "withdrawn" | "rejected") {
        return Err(Error::new(Code::InvalidState, format!("{} is {}; only current editions are grouped", row.edition.title, row.state)));
    }
    let target = load_item(ws, with)?;
    if target.collection != row.collection || target.item_id == row.item_id {
        return Err(Error::new(Code::Usage, "group an edition with another edition of the same collection"));
    }
    if target.edition.work_id == row.edition.work_id {
        return Err(Error::new(Code::InvalidState, format!("{} is already listed under the same work as {}", row.edition.title, target.edition.title)));
    }
    let original = grouped_from(ws, &row.item_id)?.unwrap_or_else(|| row.edition.work_id.clone());
    let stays = (original != target.edition.work_id).then_some(original.as_str());
    set_work(ws, &row, &target.edition.work_id, stays)?;
    ws.event(
        "item.grouped",
        actor,
        &row.edition.id,
        "ok",
        serde_json::json!({"from_work": row.edition.work_id, "to_work": target.edition.work_id, "with": target.edition.id, "reasons": reasons(&row, &target)}),
    )?;
    Ok(Grouping {
        item_id: row.item_id,
        edition_id: row.edition.id,
        work_id: target.edition.work_id,
        grouped_from: stays.map(str::to_owned),
        next_step: "Both descriptions are kept. The next release lists the editions under one work; undo with `4eve review ungroup`.".into(),
    })
}

/// Undo a grouping: the edition returns to the work it was imported under.
pub fn ungroup(ws: &mut Workspace, item: &str, actor: &str) -> Result<Grouping> {
    let _lease = ws.lease("grouping")?;
    let row = load_item(ws, item)?;
    let col = load_collection(ws, &row.collection)?;
    authorize(ws, actor, Capability::GroupEditions, Some(&col))?;
    let original =
        grouped_from(ws, &row.item_id)?.ok_or_else(|| Error::new(Code::InvalidState, format!("{} is not grouped with another work", row.edition.title)))?;
    set_work(ws, &row, &original, None)?;
    ws.event("item.ungrouped", actor, &row.edition.id, "ok", serde_json::json!({"from_work": row.edition.work_id, "to_work": original}))?;
    Ok(Grouping {
        item_id: row.item_id,
        edition_id: row.edition.id,
        work_id: original,
        grouped_from: None,
        next_step: "The next release lists the edition under its own work again.".into(),
    })
}
