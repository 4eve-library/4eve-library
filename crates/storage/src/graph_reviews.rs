//! Reviewers' decisions on inferred knowledge-graph edges (AI-03). The graph itself is derived
//! from a release and rebuilt at will; a decision is kept here, by the stable id of the edge it
//! concerns, and applied whenever the graph is exported. Every decision, and every reversal, is
//! an event in the workspace log.

use crate::access::{Capability, authorize};
use crate::identity::load_collection;
use crate::workspace::{Workspace, sql};
use four_eve_core::clock::Timestamp;
use four_eve_core::error::{Code, Error, Result};
use rusqlite::params;
use serde::{Deserialize, Serialize};

pub const MAX_REASON_CHARS: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EdgeDecision {
    Confirmed,
    Rejected,
}

impl EdgeDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Rejected => "rejected",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "confirmed" => Some(Self::Confirmed),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeReview {
    pub edge_id: String,
    pub decision: EdgeDecision,
    pub reviewer: String,
    pub reason: String,
    pub at: Timestamp,
    /// What the edge said when it was reviewed, for people reading the decision later.
    pub summary: String,
}

/// A decision to record: `None` reverses (clears) the current decision.
pub struct ReviewRequest<'a> {
    pub collection: &'a str,
    pub edge_id: &'a str,
    pub decision: Option<EdgeDecision>,
    pub reason: &'a str,
    pub summary: &'a str,
    pub actor: &'a str,
}

/// Record, change or clear the decision on an inferred edge; returns the previous decision.
pub fn review_edge(ws: &mut Workspace, request: &ReviewRequest<'_>) -> Result<Option<EdgeReview>> {
    let col = load_collection(ws, request.collection)?;
    authorize(ws, request.actor, Capability::ReviewGraph, Some(&col))?;
    let reason = request.reason.trim();
    if reason.is_empty() || reason.chars().count() > MAX_REASON_CHARS || reason.chars().any(char::is_control) {
        return Err(Error::new(Code::Usage, format!("give a reason of 1 to {MAX_REASON_CHARS} characters on one line")));
    }
    let now = ws.now()?;
    let collection_id = col.collection_id.clone();
    ws.atomically(|ws| {
        let previous = reviews(ws, &collection_id)?.into_iter().find(|r| r.edge_id == request.edge_id);
        match request.decision {
            Some(decision) => {
                ws.db
                    .execute(
                        "INSERT INTO graph_reviews(collection_id, edge_id, decision, reviewer, reason, at, summary) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                         ON CONFLICT(collection_id, edge_id) DO UPDATE SET decision = ?3, reviewer = ?4, reason = ?5, at = ?6, summary = ?7",
                        params![collection_id, request.edge_id, decision.as_str(), request.actor, reason, now.format(), request.summary],
                    )
                    .map_err(sql)?;
            }
            None => {
                if previous.is_none() {
                    return Err(Error::new(Code::NotFound, format!("{} has no decision to reverse", request.edge_id)));
                }
                ws.db.execute("DELETE FROM graph_reviews WHERE collection_id = ?1 AND edge_id = ?2", params![collection_id, request.edge_id]).map_err(sql)?;
            }
        }
        ws.event(
            "graph.edge_reviewed",
            request.actor,
            request.edge_id,
            "ok",
            serde_json::json!({
                "collection": collection_id,
                "decision": request.decision.map_or("cleared", EdgeDecision::as_str),
                "previous": previous.as_ref().map(|p| p.decision.as_str()),
                "reason": reason,
                "summary": request.summary,
            }),
        )?;
        Ok(previous)
    })
}

/// The current decisions for a collection (by id), in edge id order.
pub fn reviews(ws: &Workspace, collection_id: &str) -> Result<Vec<EdgeReview>> {
    let mut stmt =
        ws.db.prepare("SELECT edge_id, decision, reviewer, reason, at, summary FROM graph_reviews WHERE collection_id = ?1 ORDER BY edge_id").map_err(sql)?;
    let rows = stmt
        .query_map(params![collection_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
        })
        .map_err(sql)?;
    let mut out = Vec::new();
    for row in rows {
        let (edge_id, decision, reviewer, reason, at, summary) = row.map_err(sql)?;
        let decision = EdgeDecision::parse(&decision).ok_or_else(|| Error::new(Code::Internal, format!("unknown graph decision {decision}")))?;
        out.push(EdgeReview { edge_id, decision, reviewer, reason, at: Timestamp::parse(&at)?, summary });
    }
    Ok(out)
}
