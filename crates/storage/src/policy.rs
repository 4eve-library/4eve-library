//! Collection policy: editorial rules and preservation targets (docs/CURATOR.md §2, PR-01).
//!
//! Curators edit a **draft**. It takes effect only when a release that publishes it is signed
//! under the collection's own rule (one curator, or k of n custodians), so no single custodian of
//! a k-of-n collection can change the rules alone, and readers see the rules a release was
//! published under: every release carries `policies/public/collection-policy.json`. The
//! workspace always enforces the published settings.

use crate::access::{Capability, authorize};
use crate::identity::{CollectionRow, load_collection};
use crate::workspace::{Workspace, sql};
use four_eve_core::error::{Code, Error, Result};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const SCHEMA: &str = "4eve.collection-policy/1";
pub const PATH: &str = "policies/public/collection-policy.json";
pub const CLASSES: [&str; 2] = ["standard", "priority"];
const MAX_TEXT: usize = 4000;
const MAX_DAYS: u32 = 3650;
const MAX_COPIES: u32 = 100;

/// Preservation targets: the configurable pilot policies of the specification, never a promise
/// that they are met.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preservation {
    /// `standard` or `priority`.
    pub class: String,
    /// Complete copies to keep.
    pub copies: u32,
    /// Independent operators holding them.
    pub operators: u32,
    /// Distinct sites, when the class requires them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sites: Option<u32>,
    /// At most this many copies with one operator, when limited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_copies_per_operator: Option<u32>,
    /// Copies kept offline, at least.
    pub offline_copies: u32,
    /// Copies normally available online, when a target is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online_copies: Option<u32>,
    /// Every online copy is read in full within this many days.
    pub verify_online_days: u32,
    /// Every offline copy is read in full within this many days.
    pub verify_offline_days: u32,
}

impl Preservation {
    /// Standard originals: 3 complete copies with 3 independent operators, at least 1 offline,
    /// 2 normally online; online copies read within 90 days, offline within 180.
    pub fn standard() -> Preservation {
        Preservation {
            class: "standard".into(),
            copies: 3,
            operators: 3,
            sites: None,
            max_copies_per_operator: None,
            offline_copies: 1,
            online_copies: Some(2),
            verify_online_days: 90,
            verify_offline_days: 180,
        }
    }

    /// Priority originals and unique corrections: 5 complete copies, at least 3 operators and 3
    /// sites, no more than 2 copies per operator, at least 1 offline.
    pub fn priority() -> Preservation {
        Preservation {
            class: "priority".into(),
            copies: 5,
            operators: 3,
            sites: Some(3),
            max_copies_per_operator: Some(2),
            offline_copies: 1,
            online_copies: None,
            verify_online_days: 90,
            verify_offline_days: 180,
        }
    }

    pub fn for_class(class: &str) -> Result<Preservation> {
        match class {
            "standard" => Ok(Preservation::standard()),
            "priority" => Ok(Preservation::priority()),
            other => Err(Error::new(Code::Usage, format!("unknown preservation class {other}; use standard or priority"))),
        }
    }

    /// Refuse impossible targets; note where a target is weaker than its class's pilot policy.
    pub fn check(&self) -> Result<Vec<PilotNote>> {
        let bad = |m: String| Err(Error::new(Code::Usage, m));
        if !CLASSES.contains(&self.class.as_str()) {
            return bad(format!("unknown preservation class {}; use standard or priority", self.class));
        }
        if !(1..=MAX_COPIES).contains(&self.copies) {
            return bad(format!("copies must be between 1 and {MAX_COPIES}"));
        }
        if self.operators == 0 || self.operators > self.copies {
            return bad("operators must be between 1 and the number of copies".into());
        }
        if self.sites.is_some_and(|s| s == 0 || s > self.copies) {
            return bad("sites must be between 1 and the number of copies".into());
        }
        if let Some(max) = self.max_copies_per_operator {
            if max == 0 || max > self.copies {
                return bad("the copies per operator must be between 1 and the number of copies".into());
            }
            if u64::from(max) * u64::from(self.operators) < u64::from(self.copies) {
                return bad(format!("{} operators holding at most {max} copies each cannot hold {} copies", self.operators, self.copies));
            }
        }
        if self.offline_copies > self.copies || self.online_copies.unwrap_or(0) + self.offline_copies > self.copies {
            return bad("online and offline copies together cannot exceed the number of copies".into());
        }
        for (name, days) in [("online", self.verify_online_days), ("offline", self.verify_offline_days)] {
            if !(1..=MAX_DAYS).contains(&days) {
                return bad(format!("the {name} verification window must be between 1 and {MAX_DAYS} days"));
            }
        }
        let pilot = Preservation::for_class(&self.class)?;
        let mut notes = Vec::new();
        let mut weaker = |field: &str, value: u32, target: u32, weaker: bool| {
            if weaker {
                notes.push(PilotNote { field: format!("preservation.{field}"), value, pilot: target });
            }
        };
        weaker("copies", self.copies, pilot.copies, self.copies < pilot.copies);
        weaker("operators", self.operators, pilot.operators, self.operators < pilot.operators);
        weaker("offline_copies", self.offline_copies, pilot.offline_copies, self.offline_copies < pilot.offline_copies);
        if let Some(sites) = pilot.sites {
            let value = self.sites.unwrap_or(1);
            weaker("sites", value, sites, value < sites);
        }
        weaker("verify_online_days", self.verify_online_days, pilot.verify_online_days, self.verify_online_days > pilot.verify_online_days);
        weaker("verify_offline_days", self.verify_offline_days, pilot.verify_offline_days, self.verify_offline_days > pilot.verify_offline_days);
        Ok(notes)
    }
}

/// A preservation target weaker than the pilot policy of its class: fewer copies, operators,
/// offline copies or sites, or a longer verification window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PilotNote {
    pub field: String,
    pub value: u32,
    pub pilot: u32,
}

/// What the policy editor controls. Description, languages and the succession statement are
/// published in `collection.json`; separation of duties and preservation in the policy document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub languages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub succession: Option<String>,
    pub separation_of_duties: bool,
    pub preservation: Preservation,
}

/// A complete set of settings proposed by an editor (the version is assigned here).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposed {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub succession: Option<String>,
    pub separation_of_duties: bool,
    pub preservation: Preservation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Draft {
    pub settings: Settings,
    pub updated: String,
    pub updated_by: String,
}

/// One difference between the published settings and a draft.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Change {
    pub field: String,
    pub before: Value,
    pub after: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyView {
    pub collection: String,
    /// The published settings, enforced by this workspace.
    pub active: Settings,
    /// The release that first carried the active settings, once one has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_in: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<Draft>,
    /// What the next release would change.
    pub changes: Vec<Change>,
    /// Targets weaker than the pilot policy of their class (of the draft, or else the active settings).
    pub notes: Vec<PilotNote>,
    pub threshold: u32,
    pub custodians: Vec<String>,
    pub next_step: String,
}

/// The published (enforced) settings of a collection.
pub fn active(col: &CollectionRow) -> Settings {
    Settings {
        version: col.policy_version,
        description: col.description.clone(),
        languages: col.languages.clone(),
        succession: col.succession.clone(),
        separation_of_duties: col.separation_of_duties,
        preservation: col.preservation.clone(),
    }
}

fn load_draft(ws: &Workspace, slug: &str) -> Result<Option<Draft>> {
    let text: Option<Option<String>> =
        ws.db.query_row("SELECT policy_draft FROM collections WHERE slug = ?1", params![slug], |r| r.get(0)).optional().map_err(sql)?;
    match text.flatten() {
        Some(t) => serde_json::from_str(&t).map(Some).map_err(|e| Error::new(Code::Internal, format!("stored policy draft: {e}"))),
        None => Ok(None),
    }
}

/// Field-by-field differences between two settings (the version is not a field).
pub fn diff(before: &Settings, after: &Settings) -> Vec<Change> {
    let flat = |s: &Settings| -> Vec<(String, Value)> {
        let mut out = vec![
            ("description".to_owned(), json!(s.description)),
            ("languages".to_owned(), json!(s.languages)),
            ("succession".to_owned(), json!(s.succession)),
            ("separation_of_duties".to_owned(), json!(s.separation_of_duties)),
        ];
        if let Value::Object(p) = json!({
            "class": s.preservation.class, "copies": s.preservation.copies, "operators": s.preservation.operators,
            "sites": s.preservation.sites, "max_copies_per_operator": s.preservation.max_copies_per_operator,
            "offline_copies": s.preservation.offline_copies, "online_copies": s.preservation.online_copies,
            "verify_online_days": s.preservation.verify_online_days, "verify_offline_days": s.preservation.verify_offline_days,
        }) {
            out.extend(p.into_iter().map(|(k, v)| (format!("preservation.{k}"), v)));
        }
        out
    };
    flat(before).into_iter().zip(flat(after)).filter(|((_, a), (_, b))| a != b).map(|((field, a), (_, b))| Change { field, before: a, after: b }).collect()
}

/// The policy of a collection: published settings, draft and pending changes.
pub fn view(ws: &Workspace, collection: &str) -> Result<PolicyView> {
    let col = load_collection(ws, collection)?;
    let active = active(&col);
    let draft = load_draft(ws, &col.slug)?;
    let changes = draft.as_ref().map(|d| diff(&active, &d.settings)).unwrap_or_default();
    let notes = draft.as_ref().map_or(&active.preservation, |d| &d.settings.preservation).check().unwrap_or_default();
    let published_in: Option<i64> = ws.db.query_row("SELECT policy_release FROM collections WHERE slug = ?1", params![col.slug], |r| r.get(0)).map_err(sql)?;
    let next_step = match (&draft, col.threshold) {
        (None, _) => "Edit the settings to prepare a change; it takes effect when the next release publishes it.".to_owned(),
        (Some(_), 1) => format!("Create a release of {} to publish and apply these changes (4eve release create).", col.slug),
        (Some(_), k) => format!("The next release of {} publishes these changes once {k} custodians have signed it.", col.slug),
    };
    Ok(PolicyView {
        collection: col.slug.clone(),
        active,
        published_in: published_in.map(|s| s as u64),
        draft,
        changes,
        notes,
        threshold: col.threshold,
        custodians: col.curators.clone(),
        next_step,
    })
}

fn clean_text(value: Option<String>, what: &str) -> Result<Option<String>> {
    let value = value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    if value.as_ref().is_some_and(|v| v.chars().count() > MAX_TEXT || v.chars().any(|c| c.is_control() && c != '\n')) {
        return Err(Error::new(Code::Usage, format!("the {what} must be at most {MAX_TEXT} characters of text")));
    }
    Ok(value)
}

/// Save a draft of the collection's settings (curators of the collection). Saving the published
/// settings unchanged discards the draft.
pub fn save_draft(ws: &mut Workspace, collection: &str, actor: &str, proposed: Proposed) -> Result<PolicyView> {
    let _lease = ws.lease("policy")?;
    let col = load_collection(ws, collection)?;
    authorize(ws, actor, Capability::EditPolicy, Some(&col))?;
    let mut languages = Vec::new();
    for lang in proposed.languages {
        let lang = lang.trim().to_owned();
        four_eve_core::ids::validate_language_tag(&lang)?;
        if !languages.contains(&lang) {
            languages.push(lang);
        }
    }
    proposed.preservation.check()?;
    let active = active(&col);
    let settings = Settings {
        version: active.version + 1,
        description: clean_text(proposed.description, "description")?,
        languages,
        succession: clean_text(proposed.succession, "succession statement")?,
        separation_of_duties: proposed.separation_of_duties,
        preservation: proposed.preservation,
    };
    let changes = diff(&active, &settings);
    if changes.is_empty() {
        ws.db.execute("UPDATE collections SET policy_draft = NULL WHERE slug = ?1", params![col.slug]).map_err(sql)?;
        ws.event("collection.policy.draft", actor, &col.collection_id, "unchanged", json!({}))?;
        return view(ws, &col.slug);
    }
    let draft = Draft { settings, updated: ws.now()?.format(), updated_by: actor.to_owned() };
    ws.db
        .execute("UPDATE collections SET policy_draft = ?1 WHERE slug = ?2", params![serde_json::to_string(&draft).unwrap_or_default(), col.slug])
        .map_err(sql)?;
    let fields: Vec<&str> = changes.iter().map(|c| c.field.as_str()).collect();
    ws.event("collection.policy.draft", actor, &col.collection_id, "ok", json!({"version": draft.settings.version, "fields": fields}))?;
    view(ws, &col.slug)
}

/// Discard the draft (curators of the collection).
pub fn discard_draft(ws: &mut Workspace, collection: &str, actor: &str) -> Result<PolicyView> {
    let _lease = ws.lease("policy")?;
    let col = load_collection(ws, collection)?;
    authorize(ws, actor, Capability::EditPolicy, Some(&col))?;
    if load_draft(ws, &col.slug)?.is_none() {
        return Err(Error::new(Code::InvalidState, format!("{} has no policy draft", col.slug)));
    }
    ws.db.execute("UPDATE collections SET policy_draft = NULL WHERE slug = ?1", params![col.slug]).map_err(sql)?;
    ws.event("collection.policy.discarded", actor, &col.collection_id, "ok", json!({}))?;
    view(ws, &col.slug)
}

/// Whether a draft waits for publication (a delegate never publishes one).
pub fn has_draft(ws: &Workspace, slug: &str) -> Result<bool> {
    Ok(load_draft(ws, slug)?.is_some())
}

/// The settings the next release publishes: the draft if there is one, else the active ones.
pub(crate) fn for_release(ws: &Workspace, col: &CollectionRow) -> Result<(Settings, bool)> {
    Ok(match load_draft(ws, &col.slug)? {
        Some(d) => (d.settings, true),
        None => (active(col), false),
    })
}

/// The public policy document of a release.
pub(crate) fn document(col: &CollectionRow, settings: &Settings) -> Result<Vec<u8>> {
    four_eve_core::strict_json::to_document_bytes(&json!({
        "schema": SCHEMA,
        "collection_id": col.collection_id,
        "version": settings.version,
        "separation_of_duties": settings.separation_of_duties,
        "preservation": settings.preservation,
        "note": "Preservation targets are this collection's configurable policy, not a statement that they are met.",
    }))
}

/// After a release published `settings`, enforce them.
pub(crate) fn activate(ws: &mut Workspace, col: &CollectionRow, settings: Option<&Settings>, sequence: u64) -> Result<()> {
    let Some(s) = settings else {
        ws.db
            .execute("UPDATE collections SET policy_release = COALESCE(policy_release, ?1) WHERE slug = ?2", params![sequence as i64, col.slug])
            .map_err(sql)?;
        return Ok(());
    };
    ws.db
        .execute(
            "UPDATE collections SET description = ?1, languages = ?2, succession = ?3, separation_of_duties = ?4, preservation = ?5, policy_version = ?6, policy_release = ?7 WHERE slug = ?8",
            params![
                s.description,
                serde_json::to_string(&s.languages).unwrap_or_default(),
                s.succession,
                s.separation_of_duties,
                serde_json::to_string(&s.preservation).unwrap_or_default(),
                s.version,
                sequence as i64,
                col.slug
            ],
        )
        .map_err(sql)?;
    if load_draft(ws, &col.slug)?.is_some_and(|d| d.settings == *s) {
        ws.db.execute("UPDATE collections SET policy_draft = NULL WHERE slug = ?1", params![col.slug]).map_err(sql)?;
    }
    ws.event("collection.policy.published", "-", &col.collection_id, "ok", json!({"version": s.version, "sequence": sequence}))?;
    Ok(())
}

/// The verification window this workspace keeps for its online copies: the strictest of its
/// collections' published policies (90 days when it has none).
pub fn verification_window(ws: &Workspace) -> Result<u32> {
    let collections = crate::identity::list_collections(ws)?;
    Ok(collections.iter().map(|c| c.preservation.verify_online_days).min().unwrap_or(Preservation::standard().verify_online_days))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pilot_classes_are_valid_and_impossible_targets_are_refused() {
        assert_eq!(Preservation::standard().check().expect("standard"), Vec::<PilotNote>::new());
        assert_eq!(Preservation::priority().check().expect("priority"), Vec::<PilotNote>::new());
        let mut p = Preservation::priority();
        p.operators = 2;
        assert!(p.check().is_err(), "2 operators with at most 2 copies each cannot hold 5 copies");
        p.max_copies_per_operator = Some(3);
        let notes = p.check().expect("possible");
        assert!(notes.contains(&PilotNote { field: "preservation.operators".into(), value: 2, pilot: 3 }), "{notes:?}");
        let mut s = Preservation::standard();
        s.offline_copies = 2;
        assert!(s.check().is_err(), "2 online and 2 offline copies exceed 3 copies");
        s.offline_copies = 1;
        s.verify_online_days = 0;
        assert!(s.check().is_err());
        s.verify_online_days = 365;
        assert_eq!(s.check().expect("long window").len(), 1);
    }
}
