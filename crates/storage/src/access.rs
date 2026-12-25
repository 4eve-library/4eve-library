//! The capability matrix: which role may perform which action, and in which scope.
//!
//! Identities hold workspace roles; most capabilities are additionally scoped to one
//! collection (its listed curators or its assigned rights reviewers). Reading, verifying,
//! auditing and exporting trust references need no identity. One table drives enforcement,
//! `4eve identity capabilities` and docs/CURATOR.md.

use crate::identity::{CollectionRow, Identity, load_identity};
use crate::workspace::Workspace;
use four_eve_core::error::{Code, Error, Result};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    StageImport,
    DecideReview,
    CreateRelease,
    SetFeatured,
    Withdraw,
    Correct,
    HandOff,
    AcceptHandoff,
    RevokeKey,
    StartSuccessor,
    RepairCustody,
    OpenCase,
    DecideCase,
    ManageCase,
    AssignReviewers,
    SignProposal,
    DiscardProposal,
    ChangeCustodians,
    Delegate,
    RevokeDelegation,
    EditPolicy,
    GroupEditions,
    ManageFeeds,
    ManageNodes,
    CorrectText,
    ReviewGraph,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scope {
    /// Any identity holding one of the roles in this workspace.
    Workspace,
    /// Listed as a current curator of the collection.
    CollectionCurators,
    /// Assigned as a reviewer of the collection; any rights reviewer when none are assigned.
    CollectionReviewers,
    /// A current curator of the collection, or any identity holding the operator role.
    CuratorsOrOperators,
    /// A current curator or an assigned rights reviewer of the collection.
    CollectionStaff,
    /// A current curator of the collection, or a publisher holding an active delegation for it.
    CuratorsOrDelegates,
}

#[derive(Debug, Clone, Serialize)]
pub struct Rule {
    pub capability: Capability,
    pub command: &'static str,
    pub roles: &'static [&'static str],
    pub scope: Scope,
    pub notes: &'static str,
}

pub const MATRIX: &[Rule] = &[
    Rule {
        capability: Capability::StageImport,
        command: "4eve import --stage",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "Staging never publishes.",
    },
    Rule {
        capability: Capability::DecideReview,
        command: "4eve review approve|reject|hold",
        roles: &["rights-reviewer"],
        scope: Scope::CollectionReviewers,
        notes: "With separation of duties, the importer cannot approve the item.",
    },
    Rule {
        capability: Capability::CreateRelease,
        command: "4eve release create",
        roles: &["curator", "publisher"],
        scope: Scope::CuratorsOrDelegates,
        notes: "Only reviewed items are listed. A curator signs; with a threshold above 1 a proposal opens for the other custodians. A publisher with an active delegation signs routine releases alone.",
    },
    Rule {
        capability: Capability::SetFeatured,
        command: "4eve collection feature",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "Published with the next release.",
    },
    Rule {
        capability: Capability::Withdraw,
        command: "4eve withdraw",
        roles: &["curator", "rights-reviewer"],
        scope: Scope::CollectionCurators,
        notes: "Curators of the collection, or its rights reviewers; serving stops at once.",
    },
    Rule {
        capability: Capability::Correct,
        command: "4eve correct",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "The item returns to review before the next release.",
    },
    Rule {
        capability: Capability::HandOff,
        command: "4eve collection handoff",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "Needs both keys: the outgoing curator and the incoming one co-sign the transition release.",
    },
    Rule {
        capability: Capability::AcceptHandoff,
        command: "4eve collection handoff --to",
        roles: &["curator"],
        scope: Scope::Workspace,
        notes: "The incoming identity must hold the curator role and must not be a retired curator.",
    },
    Rule {
        capability: Capability::RevokeKey,
        command: "4eve collection revoke",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "A different current curator revokes a compromised or lost key; at least one curator must remain.",
    },
    Rule {
        capability: Capability::StartSuccessor,
        command: "4eve collection succeed",
        roles: &["curator"],
        scope: Scope::Workspace,
        notes: "The actor must be a curator of the new successor collection; every carried item returns to review.",
    },
    Rule {
        capability: Capability::RepairCustody,
        command: "4eve repair run",
        roles: &["curator", "operator"],
        scope: Scope::CuratorsOrOperators,
        notes: "Writes only bytes that match digests already recorded in signed releases or the vault inventory.",
    },
    Rule {
        capability: Capability::OpenCase,
        command: "4eve case open",
        roles: &["curator", "rights-reviewer"],
        scope: Scope::CollectionStaff,
        notes: "Records a correction request, rights or privacy concern, order or expiry on behalf of a reporter; may restrict the target at once while the case is open.",
    },
    Rule {
        capability: Capability::DecideCase,
        command: "4eve case decide",
        roles: &["rights-reviewer"],
        scope: Scope::CollectionReviewers,
        notes: "A reasoned decision. With separation of duties the opener cannot decide; an appeal is decided by a different reviewer than the first decision.",
    },
    Rule {
        capability: Capability::ManageCase,
        command: "4eve case appeal|notify|ack|close|redact",
        roles: &["curator", "rights-reviewer"],
        scope: Scope::CollectionStaff,
        notes: "Records an appeal, partner notifications and acknowledgments; closes cases; erases private case data after closure.",
    },
    Rule {
        capability: Capability::AssignReviewers,
        command: "4eve collection reviewers",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "Replaces the collection's assigned rights reviewers (each must hold the rights-reviewer role).",
    },
    Rule {
        capability: Capability::SignProposal,
        command: "4eve proposal sign|attach, 4eve sign",
        roles: &["curator"],
        scope: Scope::Workspace,
        notes: "Only a current or incoming custodian of the proposal's collection counts; a proposal takes effect when its threshold rule is met.",
    },
    Rule {
        capability: Capability::DiscardProposal,
        command: "4eve proposal discard",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "The opener or any current curator; a reason is recorded.",
    },
    Rule {
        capability: Capability::ChangeCustodians,
        command: "4eve collection custodians",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "Adds or retires custodians or changes the threshold through a transition release signed under both the current and the next rule.",
    },
    Rule {
        capability: Capability::Delegate,
        command: "4eve collection delegate",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "Proposes a bounded delegation of routine publishing to a publisher identity; it takes effect when the collection's threshold of curators have signed it.",
    },
    Rule {
        capability: Capability::RevokeDelegation,
        command: "4eve collection undelegate",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "Any one curator may reduce authority at once; the delegate key is listed as revoked in the next trust reference.",
    },
    Rule {
        capability: Capability::EditPolicy,
        command: "4eve collection policy",
        roles: &["curator"],
        scope: Scope::CollectionCurators,
        notes: "Saves a draft of the collection's settings and preservation targets; it takes effect when a release signed under the collection's rule publishes it (never by a delegate).",
    },
    Rule {
        capability: Capability::GroupEditions,
        command: "4eve review group|ungroup",
        roles: &["curator", "rights-reviewer"],
        scope: Scope::CollectionStaff,
        notes: "Groups an edition with the work of a likely match, reversibly; both descriptions, files and rights stay separate.",
    },
    Rule {
        capability: Capability::ManageFeeds,
        command: "4eve follow add|pause|resume|trust|resolve|remove",
        roles: &["operator"],
        scope: Scope::Workspace,
        notes: "Follows another collection's releases with a trusted reference the operator supplies; conflicting releases are resolved by a person after reviewing the evidence, never by vote.",
    },
    Rule {
        capability: Capability::ManageNodes,
        command: "4eve node init|peer add|peer remove",
        roles: &["operator"],
        scope: Scope::Workspace,
        notes: "Declares this node's operator and failure domains, and pins other nodes' keys from cards exchanged out of band; undeclared domains count as unknown, never as independent.",
    },
    Rule {
        capability: Capability::CorrectText,
        command: "4eve ocr correct",
        roles: &["curator", "rights-reviewer"],
        scope: Scope::CollectionStaff,
        notes: "Adds a corrected transcription as a new file derived from the text it corrects; the scan and every earlier text are kept, and the edition returns to review before the next release.",
    },
    Rule {
        capability: Capability::ReviewGraph,
        command: "4eve graph review",
        roles: &["curator", "rights-reviewer"],
        scope: Scope::CollectionStaff,
        notes: "Confirms or rejects an inferred knowledge-graph edge, or reverses an earlier decision; edges a signed record asserts are corrected in the record instead.",
    },
];

pub fn rule(capability: Capability) -> &'static Rule {
    MATRIX.iter().find(|r| r.capability == capability).unwrap_or(&MATRIX[0])
}

/// Check that `actor` may exercise `capability` (in `collection`, for scoped rules).
pub fn authorize(ws: &Workspace, actor: &str, capability: Capability, collection: Option<&CollectionRow>) -> Result<Identity> {
    let identity = load_identity(ws, actor)?;
    let rule = rule(capability);
    let holds = |role: &str| identity.roles.iter().any(|r| r == role);
    if !rule.roles.iter().any(|r| holds(r)) {
        return Err(Error::new(Code::RoleRequired, format!("{actor} needs the {} role for {}", rule.roles.join(" or "), rule.command)));
    }
    let is_curator = |c: &CollectionRow| c.curators.iter().any(|n| n == actor);
    let is_reviewer = |c: &CollectionRow| if c.reviewers.is_empty() { holds("rights-reviewer") } else { c.reviewers.iter().any(|n| n == actor) };
    let allowed = match (rule.scope, collection) {
        (Scope::Workspace, _) => true,
        (_, None) => false,
        (Scope::CollectionCurators, Some(c)) if capability == Capability::Withdraw => is_curator(c) || (holds("rights-reviewer") && is_reviewer(c)),
        (Scope::CollectionCurators, Some(c)) => is_curator(c),
        (Scope::CollectionReviewers, Some(c)) => is_reviewer(c),
        (Scope::CuratorsOrOperators, Some(c)) => is_curator(c) || holds("operator"),
        (Scope::CollectionStaff, Some(c)) => is_curator(c) || (holds("rights-reviewer") && is_reviewer(c)),
        (Scope::CuratorsOrDelegates, Some(c)) => {
            (holds("curator") && is_curator(c)) || (holds("publisher") && crate::proposals::has_active_delegation(ws, &c.slug, actor)?)
        }
    };
    if !allowed {
        let slug = collection.map_or("-", |c| c.slug.as_str());
        let who = match rule.scope {
            Scope::CollectionReviewers => "an assigned rights reviewer",
            Scope::CuratorsOrOperators => "a curator or an operator",
            Scope::CollectionStaff => "a curator or an assigned rights reviewer",
            Scope::CuratorsOrDelegates => "a curator or a publisher with an active delegation",
            _ => "a curator",
        };
        return Err(Error::new(Code::RoleRequired, format!("{actor} is not {who} of {slug}; {} is scoped to the collection", rule.command)));
    }
    Ok(identity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_capability_has_exactly_one_rule() {
        for cap in [
            Capability::StageImport,
            Capability::DecideReview,
            Capability::CreateRelease,
            Capability::SetFeatured,
            Capability::Withdraw,
            Capability::Correct,
            Capability::HandOff,
            Capability::AcceptHandoff,
            Capability::RevokeKey,
            Capability::StartSuccessor,
            Capability::RepairCustody,
            Capability::OpenCase,
            Capability::DecideCase,
            Capability::ManageCase,
            Capability::AssignReviewers,
            Capability::SignProposal,
            Capability::DiscardProposal,
            Capability::ChangeCustodians,
            Capability::Delegate,
            Capability::RevokeDelegation,
            Capability::EditPolicy,
            Capability::GroupEditions,
            Capability::ManageFeeds,
            Capability::ManageNodes,
            Capability::CorrectText,
            Capability::ReviewGraph,
        ] {
            assert_eq!(MATRIX.iter().filter(|r| r.capability == cap).count(), 1, "{cap:?}");
        }
        for r in MATRIX {
            assert!(r.roles.iter().all(|role| crate::identity::ROLES.contains(role)), "{:?} names an unknown role", r.capability);
        }
    }
}
