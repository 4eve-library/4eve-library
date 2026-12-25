//! Optional intelligence commands (feature `intelligence`): the passage index and the research
//! assistant. Everything works on an authenticated release. Permissions are checked when the
//! index is built, before retrieval and again before output, and every quotation is checked
//! against the verified bytes of the cited file before it is shown.

use crate::bundle_cmds::{text_for, verified_bytes};
use crate::common::{Out, Restrictions, Target};
use crate::{AskArgs, AssistScope, SemanticCmd};
use four_eve_catalog::extract::extract_text;
use four_eve_catalog::normalize::fold;
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_core::model::{EditionRecord, action};
use four_eve_core::strict_json::{self, Limits};
use four_eve_intelligence::assist::{self, Abstention, Answer, CASES_SCHEMA, Cases, Citation, Confidence, Question, Status};
use four_eve_intelligence::embed::HashingEmbedder;
use four_eve_intelligence::semantic::{self, Manifest, REQUIRED, SemanticIndex, index_dir};
use four_eve_policy::{Context, evaluate, records_for_artifact, records_for_edition};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::time::Instant;

pub fn semantic(root: Option<&Path>, cmd: &SemanticCmd, out: &Out) -> Result<u8> {
    match cmd {
        SemanticCmd::Build { collection, trust, audience, purpose } => {
            let target = Target::open(root, collection.as_deref(), trust.as_deref(), false)?;
            out.progress(&format!("Building the {audience} passage index for release {} of {}...", target.release.sequence, target.release.collection.title));
            let manifest = build_passages(&target, audience, purpose.as_deref())?;
            out.emit(&manifest, || {
                format!(
                    "Indexed {} passages from {} editions for audience {} (purpose {}).\n{} other visible editions have no text this audience may index, read and have machine-processed.\nSnapshot: release {} sha256:{}\nModel: {} ({} dimensions; lexical hashing, not a neural model)",
                    manifest.passages,
                    manifest.editions,
                    manifest.audience,
                    manifest.purpose,
                    manifest.editions_without_permitted_text,
                    manifest.release_sequence,
                    manifest.release_sha256,
                    manifest.model,
                    manifest.dimensions
                )
            });
            Ok(exit::OK)
        }
        SemanticCmd::Status { collection, trust, audience } => {
            let target = Target::open(root, collection.as_deref(), trust.as_deref(), false)?;
            let dir = index_dir(&target.bundle, audience);
            let manifest: Option<Manifest> = std::fs::read(dir.join("manifest.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
            let current = manifest.as_ref().is_some_and(|m| m.release_sha256 == target.digest.hex());
            let value = serde_json::json!({
                "audience": audience,
                "path": dir.display().to_string(),
                "built": manifest.is_some(),
                "current": current,
                "active_release_sequence": target.release.sequence,
                "active_release_sha256": target.digest.hex(),
                "manifest": manifest,
            });
            out.emit(&value, || match &manifest {
                None => format!("No passage index for audience {audience}. Build it with `4eve semantic build --audience {audience}`."),
                Some(m) if current => format!("Current: {} passages from {} editions, release {} ({}).", m.passages, m.editions, m.release_sequence, m.model),
                Some(m) => format!(
                    "Stale: built from release {}, the active release is {}. It will not be used; rebuild it with `4eve semantic build --audience {audience}`.",
                    m.release_sequence, target.release.sequence
                ),
            });
            Ok(exit::OK)
        }
        SemanticCmd::Evaluate { cases, scope } => evaluate_cases(root, cases, scope, out),
    }
}

/// Build the passage index of the target's active release for an audience.
pub fn build_passages(target: &Target, audience: &str, purpose: Option<&str>) -> Result<Manifest> {
    let ctx = target.context(audience, purpose, None)?;
    let extractor = text_for(target);
    let input = semantic::BuildInput {
        release: &target.release,
        release_digest: &target.digest,
        catalog: &target.catalog,
        context: &ctx,
        text_for: &extractor,
        built_at: ctx.clock.now,
    };
    semantic::build(&index_dir(&target.bundle, audience), &input, &HashingEmbedder::default())
}

/// Build the public passage index when it is missing or from another release; true if built.
pub fn ensure_passages(target: &Target, purpose: Option<&str>) -> Result<bool> {
    if open_semantic(target, "public").is_ok() {
        return Ok(false);
    }
    build_passages(target, "public", purpose)?;
    Ok(true)
}

/// The permission check for one question: the policy context now, the restrictions in force
/// now (withdrawals and open cases apply before the next release) and the source selection.
struct Gate<'a> {
    target: &'a Target,
    ctx: Context,
    restrictions: Restrictions,
}

impl<'a> Gate<'a> {
    fn new(target: &'a Target, scope: &AssistScope) -> Result<Self> {
        Ok(Self { target, ctx: target.context(&scope.audience, scope.purpose.as_deref(), scope.territory.as_deref())?, restrictions: target.restrictions()? })
    }

    fn edition_visible(&self, edition: &EditionRecord) -> bool {
        self.restrictions.of(&[&edition.id, &edition.work_id]).is_none()
            && evaluate(action::DISPLAY_METADATA, &records_for_edition(&self.target.catalog, edition), &self.ctx, false).allowed
    }

    fn allows(&self, artifact_id: &str, edition_id: &str, work_id: &str, sources: &BTreeSet<String>) -> bool {
        let catalog = &self.target.catalog;
        let (Some(artifact), Some(edition)) = (catalog.artifacts.get(artifact_id), catalog.editions.get(edition_id)) else { return false };
        if artifact.edition_id != edition.id || edition.work_id != work_id {
            return false;
        }
        if !sources.is_empty() && !sources.contains(&edition.id) && !sources.contains(&edition.work_id) {
            return false;
        }
        if self.restrictions.of(&[&edition.id, &edition.work_id, &artifact.id]).is_some() || !self.edition_visible(edition) {
            return false;
        }
        let records = records_for_artifact(catalog, artifact);
        REQUIRED.iter().all(|a| evaluate(a, &records, &self.ctx, false).allowed)
    }

    fn permitted(&self, index: &SemanticIndex, sources: &BTreeSet<String>) -> Vec<bool> {
        let mut cache: HashMap<(&str, &str, &str), bool> = HashMap::new();
        index
            .passages
            .iter()
            .map(|p| {
                *cache.entry((&p.artifact_id, &p.edition_id, &p.work_id)).or_insert_with(|| self.allows(&p.artifact_id, &p.edition_id, &p.work_id, sources))
            })
            .collect()
    }

    /// Editions or works named by id or exact title, among those the audience may see. A name
    /// the audience may not see is reported exactly like one that does not exist.
    fn resolve_sources(&self, names: &[String]) -> Result<BTreeSet<String>> {
        let catalog = &self.target.catalog;
        let mut out = BTreeSet::new();
        for name in names {
            let not_found = || Error::new(Code::NotFound, format!("no edition or work you may see matches {name:?}"));
            if let Some(edition) = catalog.editions.get(name) {
                if !self.edition_visible(edition) {
                    return Err(not_found());
                }
                out.insert(edition.id.clone());
                continue;
            }
            if catalog.works.contains_key(name) {
                if !catalog.editions.values().any(|e| &e.work_id == name && self.edition_visible(e)) {
                    return Err(not_found());
                }
                out.insert(name.clone());
                continue;
            }
            let wanted = fold(name);
            let hits: Vec<&EditionRecord> = catalog.editions.values().filter(|e| fold(&e.title) == wanted && self.edition_visible(e)).collect();
            match hits.as_slice() {
                [] => return Err(not_found()),
                [one] => {
                    out.insert(one.id.clone());
                }
                many => {
                    return Err(Error::new(
                        Code::Usage,
                        format!(
                            "{} editions are titled {name:?}; name one by id: {}",
                            many.len(),
                            many.iter().map(|e| e.id.as_str()).collect::<Vec<_>>().join(", ")
                        ),
                    ));
                }
            }
        }
        Ok(out)
    }
}

pub(crate) fn open_semantic(target: &Target, audience: &str) -> Result<SemanticIndex> {
    SemanticIndex::open(&index_dir(&target.bundle, audience), target.digest.hex(), &HashingEmbedder::default())
}

/// Check a citation against the active release and the verified text of the cited file.
fn check_citation(target: &Target, texts: &mut HashMap<String, Option<String>>, citation: &Citation, quote: &str) -> std::result::Result<(), String> {
    if citation.release_sha256 != target.digest.hex()
        || citation.release_sequence != target.release.sequence
        || citation.collection_id != target.release.collection.id
    {
        return Err("the citation names another release".to_owned());
    }
    let Some(artifact) = target.catalog.artifacts.get(&citation.artifact_id) else { return Err("the cited file is not in the release".to_owned()) };
    if artifact.edition_id != citation.edition_id {
        return Err("the cited file belongs to another edition".to_owned());
    }
    let text =
        texts.entry(artifact.id.clone()).or_insert_with(|| verified_bytes(target, artifact).ok().and_then(|bytes| extract_text(&artifact.media_type, &bytes)));
    let Some(text) = text else { return Err("the cited file could not be read and verified".to_owned()) };
    assist::validate_citation(citation, quote, text)
}

/// Answer one question; returns the answer and how many of its citations were verified.
pub(crate) fn answer_question(target: &Target, index: &SemanticIndex, question: &str, sources: &[String], scope: &AssistScope) -> Result<(Answer, usize)> {
    let embedder = HashingEmbedder::default();
    let gate = Gate::new(target, scope)?;
    let selected = gate.resolve_sources(sources)?;
    // Before retrieval: only permitted passages are ranked at all.
    let permitted = gate.permitted(index, &selected);
    let request = Question { text: question, k: scope.k, max_quotes: scope.max_quotes, sources: selected.iter().cloned().collect() };
    let mut answer = assist::answer(index, &request, &permitted, &embedder);
    if index.manifest.purpose != gate.ctx.purpose {
        answer.notes.push(format!(
            "The passage index was built for purpose {}; passages were checked again for purpose {}, so texts permitted only for {} are missing. Rebuild with --purpose {}.",
            index.manifest.purpose, gate.ctx.purpose, gate.ctx.purpose, gate.ctx.purpose
        ));
    }
    // Before output: a fresh permission check (restrictions recorded meanwhile apply), then
    // every quotation against the verified text of its file.
    let gate = Gate::new(target, scope)?;
    let mut texts = HashMap::new();
    let (mut valid, mut rejected, mut withheld) = (0usize, 0usize, 0usize);
    let before = answer.statements.len();
    let mut kept = Vec::new();
    for mut statement in std::mem::take(&mut answer.statements) {
        let c = &statement.citation;
        if !gate.allows(&c.artifact_id, &c.edition_id, &c.work_id, &selected) {
            withheld += 1;
            continue;
        }
        if check_citation(target, &mut texts, c, &statement.quote).is_err() {
            rejected += 1;
            continue;
        }
        valid += 1;
        let quote = statement.quote.clone();
        statement
            .also_in
            .retain(|a| gate.allows(&a.artifact_id, &a.edition_id, &a.work_id, &selected) && check_citation(target, &mut texts, a, &quote).is_ok());
        valid += statement.also_in.len();
        kept.push(statement);
    }
    answer.statements = kept;
    answer.rejected_citations = rejected;
    if rejected > 0 {
        answer.notes.push(format!(
            "{rejected} quotation(s) did not match the verified text of the cited file and were withheld. Rebuild the passage index with `4eve semantic build`."
        ));
    }
    if answer.statements.len() != before {
        answer.disagreement = assist::find_disagreement(&answer.statements);
    }
    if answer.status == Status::Answered && answer.statements.is_empty() {
        answer.status = Status::Abstained;
        answer.confidence = Confidence::None;
        answer.disagreement = None;
        answer.abstention = Some(if rejected > 0 && withheld == 0 {
            Abstention { code: "CITATIONS_UNVERIFIED".into(), message: "No quotation could be verified against the release's files.".into() }
        } else {
            Abstention { code: "NO_EVIDENCE".into(), message: "No passage you may read answers this question.".into() }
        });
    }
    Ok((answer, valid))
}

fn render(answer: &Answer) -> String {
    let m = &answer.method;
    let mut s = String::new();
    match answer.status {
        Status::Abstained => {
            let a = answer.abstention.as_ref();
            s.push_str(&format!("No answer: {} ({})\n", a.map(|a| a.message.as_str()).unwrap_or(""), a.map(|a| a.code.as_str()).unwrap_or("")));
        }
        Status::Answered => {
            s.push_str(&format!("Answer from quotations (confidence: {}):\n", format!("{:?}", answer.confidence).to_lowercase()));
            for (i, st) in answer.statements.iter().enumerate() {
                let c = &st.citation;
                let page = c.page.map(|p| format!("page {p}, ")).unwrap_or_default();
                s.push_str(&format!(
                    "\n{}. \u{201c}{}\u{201d}\n   \u{2014} {}, {page}passage {}, characters {}\u{2013}{}\n   {}\n",
                    i + 1,
                    st.quote,
                    c.title,
                    c.passage,
                    c.start,
                    c.end,
                    c.locator
                ));
                if !st.flags.is_empty() {
                    s.push_str(&format!("   flags: {}\n", st.flags.join(", ")));
                }
                for other in &st.also_in {
                    s.push_str(&format!("   also in: {} ({})\n", other.title, other.locator));
                }
            }
            if let Some(d) = &answer.disagreement {
                s.push_str(&format!("\nThe sources disagree ({}): {}\n", d.kind, d.explanation));
            }
        }
    }
    for note in &answer.notes {
        s.push_str(&format!("Note: {note}\n"));
    }
    s.push_str(&format!(
        "\nMethod: {} quotations; {} ({} dimensions); {} passages considered; release {} sha256:{}; audience {}.",
        m.kind, m.model, m.dimensions, m.passages_considered, m.release_sequence, m.release_sha256, m.audience
    ));
    s
}

pub fn ask(root: Option<&Path>, args: &AskArgs, out: &Out) -> Result<u8> {
    if args.question.trim().is_empty() {
        return Err(Error::new(Code::Usage, "ask a question in words"));
    }
    let target = Target::open(root, args.scope.collection.as_deref(), args.scope.trust.as_deref(), false)?;
    let index = open_semantic(&target, &args.scope.audience)?;
    let (answer, _) = answer_question(&target, &index, &args.question, &args.sources, &args.scope)?;
    out.emit(&answer, || render(&answer));
    Ok(exit::OK)
}

fn evaluate_cases(root: Option<&Path>, path: &Path, scope: &AssistScope, out: &Out) -> Result<u8> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path.display(), &e))?;
    let cases: Cases = strict_json::parse_typed(&bytes, &Limits::DOCUMENT)?;
    four_eve_core::model::check_schema(&cases.schema, CASES_SCHEMA)?;
    if let Some(bad) = cases.cases.iter().find(|c| c.expect != "answer" && c.expect != "abstain") {
        return Err(Error::new(Code::Usage, format!("case {}: expect must be answer or abstain", bad.id)));
    }
    let target = Target::open(root, scope.collection.as_deref(), scope.trust.as_deref(), false)?;
    let index = open_semantic(&target, &scope.audience)?;
    let mut results = Vec::new();
    for case in &cases.cases {
        let started = Instant::now();
        let (answer, valid) = answer_question(&target, &index, &case.question, &case.sources, scope)?;
        results.push(assist::score_case(case, &answer, valid, started.elapsed().as_secs_f64() * 1000.0));
    }
    let evaluation = assist::summarize(&index.manifest.model, &index.manifest.release_sha256, &scope.audience, results);
    let pct = |v: Option<f32>| v.map(|v| format!("{:.1}%", v * 100.0)).unwrap_or_else(|| "n/a".to_owned());
    out.emit(&evaluation, || {
        let mut s = format!(
            "{} cases: decisions {:.1}% correct, relevant source cited {}, citations valid {}, forbidden citations {}, mean {:.1} ms\n",
            evaluation.cases,
            evaluation.decision_accuracy * 100.0,
            pct(evaluation.recall_at_k),
            pct(evaluation.citation_validity),
            evaluation.forbidden_citations,
            evaluation.mean_ms
        );
        for r in &evaluation.results {
            s.push_str(&format!(
                "  {:<28} expected {:<8} got {:<10} {}{}\n",
                r.id,
                r.expected,
                format!("{:?}", r.got).to_lowercase(),
                if r.correct_decision { "ok" } else { "WRONG" },
                if r.forbidden_cited { " FORBIDDEN SOURCE CITED" } else { "" }
            ));
        }
        s
    });
    Ok(exit::OK)
}
