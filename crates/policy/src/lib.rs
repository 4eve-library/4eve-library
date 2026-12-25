//! Rights and permission evaluation.
//!
//! Decisions are made per action, for a subject context (audience, purpose,
//! territory, operator, clock) and an object (an artifact or edition). The
//! most specific scope wins: artifact-level records replace edition-level
//! ones, which replace work-level ones, so an unrelated public record can never
//! grant a restricted use. Ambiguity resolves to denial with a reason code.

use four_eve_core::bundle::Catalog;
use four_eve_core::clock::{ClockReading, ClockStatus};
use four_eve_core::model::{ArtifactRecord, EditionRecord, Grant, RightsRecord};
use serde::{Deserialize, Serialize};

pub const POLICY_VERSION: &str = "4eve-policy/1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Granted,
    Withdrawn,
    NoRightsRecord,
    Disputed,
    ReviewPending,
    RightsUnknown,
    NotGranted,
    AudienceMismatch,
    PurposeMismatch,
    TerritoryUnknown,
    TerritoryMismatch,
    NotYetValid,
    Expired,
    ClockUncertain,
}

impl Reason {
    /// Stable machine code for localized user-facing messages.
    pub fn code(self) -> &'static str {
        match self {
            Reason::Granted => "GRANTED",
            Reason::Withdrawn => "WITHDRAWN",
            Reason::NoRightsRecord => "RIGHTS_NO_RECORD",
            Reason::Disputed => "RIGHTS_DISPUTED",
            Reason::ReviewPending => "RIGHTS_REVIEW_PENDING",
            Reason::RightsUnknown => "RIGHTS_UNKNOWN",
            Reason::NotGranted => "RIGHTS_ACTION_NOT_GRANTED",
            Reason::AudienceMismatch => "RIGHTS_AUDIENCE",
            Reason::PurposeMismatch => "RIGHTS_PURPOSE",
            Reason::TerritoryUnknown => "RIGHTS_TERRITORY_UNKNOWN",
            Reason::TerritoryMismatch => "RIGHTS_TERRITORY",
            Reason::NotYetValid => "RIGHTS_NOT_YET_VALID",
            Reason::Expired => "RIGHTS_EXPIRED",
            Reason::ClockUncertain => "CLOCK_UNCERTAIN",
        }
    }

    /// English explanation (user interfaces localize by `code`).
    pub fn explanation(self) -> &'static str {
        match self {
            Reason::Granted => "Permitted by an approved rights record.",
            Reason::Withdrawn => "This item has been withdrawn.",
            Reason::NoRightsRecord => "No rights information is available, so this action is not permitted.",
            Reason::Disputed => "The rights for this item are disputed and under review.",
            Reason::ReviewPending => "The rights for this item have not been reviewed yet.",
            Reason::RightsUnknown => "The rights status of this item is unknown.",
            Reason::NotGranted => "The rights holder has not permitted this action.",
            Reason::AudienceMismatch => "This action is permitted only for another audience.",
            Reason::PurposeMismatch => "This action is permitted only for another purpose.",
            Reason::TerritoryUnknown => "This permission is limited to certain territories and the territory is not configured.",
            Reason::TerritoryMismatch => "This action is not permitted in this territory.",
            Reason::NotYetValid => "This permission has not started yet.",
            Reason::Expired => "This permission has expired.",
            Reason::ClockUncertain => "The device time cannot be trusted, so a time-limited permission cannot be used.",
        }
    }
}

/// Who is asking, for what purpose, where and when.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Context {
    pub audience: String,
    pub purpose: String,
    pub territory: Option<String>,
    pub operator: Option<String>,
    pub clock: ClockReading,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Decision {
    pub action: String,
    pub allowed: bool,
    pub reason: Reason,
    pub reason_code: String,
    pub explanation: String,
    pub conditions: Vec<String>,
    pub attribution: Option<String>,
    pub policy_version: String,
}

impl Decision {
    fn new(action: &str, reason: Reason, grant: Option<&Grant>, record: Option<&RightsRecord>) -> Self {
        Self {
            action: action.to_owned(),
            allowed: reason == Reason::Granted,
            reason,
            reason_code: reason.code().to_owned(),
            explanation: reason.explanation().to_owned(),
            conditions: grant.map(|g| g.conditions.clone()).unwrap_or_default(),
            attribution: record.and_then(|r| r.attribution.clone()),
            policy_version: POLICY_VERSION.to_owned(),
        }
    }
}

/// Records applicable to an artifact under most-specific-scope precedence.
pub fn records_for_artifact<'a>(catalog: &'a Catalog, artifact: &ArtifactRecord) -> Vec<&'a RightsRecord> {
    let own = catalog.rights_targeting(&artifact.id);
    if !own.is_empty() {
        return own;
    }
    match catalog.editions.get(&artifact.edition_id) {
        Some(edition) => records_for_edition(catalog, edition),
        None => Vec::new(),
    }
}

/// Records applicable to an edition (edition-level, else work-level).
pub fn records_for_edition<'a>(catalog: &'a Catalog, edition: &EditionRecord) -> Vec<&'a RightsRecord> {
    let own = catalog.rights_targeting(&edition.id);
    if !own.is_empty() {
        return own;
    }
    catalog.rights_targeting(&edition.work_id)
}

fn grant_check(grant: &Grant, action: &str, ctx: &Context) -> Reason {
    if !grant.actions.iter().any(|a| a == action) {
        return Reason::NotGranted;
    }
    if grant.audience != ctx.audience && grant.audience != "public" {
        return Reason::AudienceMismatch;
    }
    if !grant.purposes.is_empty() && !grant.purposes.iter().any(|p| p == &ctx.purpose) {
        return Reason::PurposeMismatch;
    }
    if !grant.territories.iter().any(|t| t == "*") {
        match &ctx.territory {
            None => return Reason::TerritoryUnknown,
            Some(t) if !grant.territories.iter().any(|g| g.eq_ignore_ascii_case(t)) => return Reason::TerritoryMismatch,
            Some(_) => {}
        }
    }
    let time_limited = grant.valid_from.is_some() || grant.valid_until.is_some();
    if time_limited && ctx.clock.status != ClockStatus::Consistent {
        // Never silently restore or extend time-limited access on an untrustworthy clock.
        if let (Some(until), Some(seen)) = (grant.valid_until, ctx.clock.effective_for_expiry()) {
            if seen > until {
                return Reason::Expired;
            }
        }
        return Reason::ClockUncertain;
    }
    if let Some(from) = grant.valid_from {
        match ctx.clock.effective_for_start() {
            Some(now) if now >= from => {}
            Some(_) => return Reason::NotYetValid,
            None => return Reason::ClockUncertain,
        }
    }
    if let Some(until) = grant.valid_until {
        match ctx.clock.effective_for_expiry() {
            Some(now) if now <= until => {}
            Some(_) => return Reason::Expired,
            None => return Reason::ClockUncertain,
        }
    }
    Reason::Granted
}

/// Denial reasons ranked by how informative they are to the person asking.
fn denial_rank(reason: Reason) -> u8 {
    match reason {
        Reason::Expired => 9,
        Reason::NotYetValid => 8,
        Reason::ClockUncertain => 7,
        Reason::TerritoryMismatch => 6,
        Reason::TerritoryUnknown => 5,
        Reason::PurposeMismatch => 4,
        Reason::AudienceMismatch => 3,
        _ => 1,
    }
}

/// Evaluate one action against the applicable records.
pub fn evaluate(action: &str, records: &[&RightsRecord], ctx: &Context, withdrawn: bool) -> Decision {
    if withdrawn {
        return Decision::new(action, Reason::Withdrawn, None, None);
    }
    if records.is_empty() {
        return Decision::new(action, Reason::NoRightsRecord, None, None);
    }
    if records.iter().any(|r| r.review.status == "disputed") {
        return Decision::new(action, Reason::Disputed, None, None);
    }
    let approved: Vec<&RightsRecord> = records.iter().copied().filter(|r| r.review.status == "approved").collect();
    if approved.is_empty() {
        return Decision::new(action, Reason::ReviewPending, None, None);
    }
    let known: Vec<&RightsRecord> = approved.into_iter().filter(|r| r.basis != "unknown").collect();
    if known.is_empty() {
        return Decision::new(action, Reason::RightsUnknown, None, None);
    }
    let mut best = Reason::NotGranted;
    for record in known {
        for grant in &record.grants {
            let reason = grant_check(grant, action, ctx);
            if reason == Reason::Granted {
                return Decision::new(action, Reason::Granted, Some(grant), Some(record));
            }
            if denial_rank(reason) > denial_rank(best) {
                best = reason;
            }
        }
    }
    Decision::new(action, best, None, None)
}

/// Evaluate several actions at once (used by detail views to explain every button).
pub fn evaluate_all(actions: &[&str], records: &[&RightsRecord], ctx: &Context, withdrawn: bool) -> Vec<Decision> {
    actions.iter().map(|a| evaluate(a, records, ctx, withdrawn)).collect()
}

/// A restriction recorded by a curator or reviewer that applies immediately, before it reaches
/// a signed release: a withdrawal, or an interim restriction while a rights case is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Restriction {
    Withdrawn,
    Disputed,
}

/// [`evaluate`] with an operator restriction, which always denies with its own reason.
pub fn evaluate_restricted(action: &str, records: &[&RightsRecord], ctx: &Context, restriction: Option<Restriction>) -> Decision {
    match restriction {
        Some(Restriction::Withdrawn) => Decision::new(action, Reason::Withdrawn, None, None),
        Some(Restriction::Disputed) => Decision::new(action, Reason::Disputed, None, None),
        None => evaluate(action, records, ctx, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use four_eve_core::clock::{FixedClock, MonotonicGuard, Timestamp};
    use four_eve_core::model::Review;

    fn t(s: &str) -> Timestamp {
        Timestamp::parse(s).expect("time")
    }

    fn record(status: &str, basis: &str, grants: Vec<Grant>) -> RightsRecord {
        RightsRecord {
            id: "rgt_aaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            target: "edn_aaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            basis: basis.into(),
            statement: "test".into(),
            license: None,
            attribution: Some("Credit".into()),
            grants,
            review: Review { status: status.into(), reviewer: None, decided: None, reason_code: None },
            policy_version: POLICY_VERSION.into(),
            extensions: Default::default(),
        }
    }

    fn grant(actions: &[&str], audience: &str) -> Grant {
        Grant {
            actions: actions.iter().map(|s| (*s).to_owned()).collect(),
            audience: audience.into(),
            territories: vec!["*".into()],
            purposes: vec![],
            valid_from: None,
            valid_until: None,
            conditions: vec!["attribution".into()],
        }
    }

    fn ctx_at(now: Option<&str>) -> Context {
        let mut guard = MonotonicGuard::default();
        let clock = guard.observe(&FixedClock(now.map(t)));
        Context { audience: "public".into(), purpose: "reading".into(), territory: Some("RO".into()), operator: None, clock }
    }

    #[test]
    fn grants_and_conservative_denials() {
        let pd = record("approved", "public-domain", vec![grant(&["read", "download"], "public")]);
        let ctx = ctx_at(Some("2026-12-24T00:00:00Z"));
        let d = evaluate("read", &[&pd], &ctx, false);
        assert!(d.allowed);
        assert_eq!(d.attribution.as_deref(), Some("Credit"));
        assert_eq!(evaluate("train", &[&pd], &ctx, false).reason, Reason::NotGranted);
        assert_eq!(evaluate("read", &[&pd], &ctx, true).reason, Reason::Withdrawn);
        assert_eq!(evaluate("read", &[], &ctx, false).reason, Reason::NoRightsRecord);
        let pending = record("pending", "public-domain", vec![grant(&["read"], "public")]);
        assert_eq!(evaluate("read", &[&pending], &ctx, false).reason, Reason::ReviewPending);
        let unknown = record("approved", "unknown", vec![grant(&["read"], "public")]);
        assert_eq!(evaluate("read", &[&unknown], &ctx, false).reason, Reason::RightsUnknown);
        let disputed = record("disputed", "licensed", vec![grant(&["read"], "public")]);
        assert_eq!(evaluate("read", &[&pd, &disputed], &ctx, false).reason, Reason::Disputed);
        let inst = record("approved", "institution-agreement", vec![grant(&["read"], "institution:a")]);
        assert_eq!(evaluate("read", &[&inst], &ctx, false).reason, Reason::AudienceMismatch);
    }

    #[test]
    fn territory_and_purpose() {
        let mut g = grant(&["read"], "public");
        g.territories = vec!["RO".into()];
        g.purposes = vec!["demo".into()];
        let r = record("approved", "permission", vec![g]);
        let mut ctx = ctx_at(Some("2026-12-24T00:00:00Z"));
        assert_eq!(evaluate("read", &[&r], &ctx, false).reason, Reason::PurposeMismatch);
        ctx.purpose = "demo".into();
        assert!(evaluate("read", &[&r], &ctx, false).allowed);
        ctx.territory = Some("FR".into());
        assert_eq!(evaluate("read", &[&r], &ctx, false).reason, Reason::TerritoryMismatch);
        ctx.territory = None;
        assert_eq!(evaluate("read", &[&r], &ctx, false).reason, Reason::TerritoryUnknown);
    }

    #[test]
    fn expiry_respects_clock_uncertainty() {
        let mut g = grant(&["read"], "public");
        g.valid_until = Some(t("2027-01-31T23:59:59Z"));
        let lend = record("approved", "permission", vec![g]);
        assert!(evaluate("read", &[&lend], &ctx_at(Some("2027-01-01T00:00:00Z")), false).allowed);
        assert_eq!(evaluate("read", &[&lend], &ctx_at(Some("2027-02-01T00:00:00Z")), false).reason, Reason::Expired);
        assert_eq!(evaluate("read", &[&lend], &ctx_at(None), false).reason, Reason::ClockUncertain);
        // A clock moved backward after expiry must not reopen access.
        let mut guard = MonotonicGuard::default();
        guard.observe(&FixedClock(Some(t("2027-03-01T00:00:00Z"))));
        let back = guard.observe(&FixedClock(Some(t("2027-01-10T00:00:00Z"))));
        let ctx = Context { clock: back, ..ctx_at(None) };
        assert_eq!(evaluate("read", &[&lend], &ctx, false).reason, Reason::Expired);
        // Unrestricted works stay readable with an unknown clock.
        let pd = record("approved", "public-domain", vec![grant(&["read"], "public")]);
        assert!(evaluate("read", &[&pd], &ctx_at(None), false).allowed);
    }
}
