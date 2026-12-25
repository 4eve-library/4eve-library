//! An optional knowledge graph of one authenticated release for one audience (AI-03).
//!
//! Nodes are works, editions, people, institutions, concepts (subjects) and claims. Every edge
//! says how it was made and keeps its provenance and confidence:
//!
//! * `declared`: a signed catalog record states it (an edition of a work, a contributor, a
//!   publisher, a holding institution, a subject, a relation between editions). Confidence 1000.
//!   It is corrected by correcting the record, never by reviewing the graph.
//! * `quoted`: a verbatim sentence located in a verified file (an edition states a claim).
//! * `inferred`: a judgment of a named, versioned method with the method's own confidence (not a
//!   measured accuracy): names that fold to the same form, a title found in another book's text,
//!   similar statements in different works that agree or disagree on their numbers. Reviewers
//!   confirm or reject inferred edges and can reverse either decision; rejected edges are left out
//!   of exports.
//!
//! Like the passage index it uses only what the audience may see: editions it may list, and text
//! it may index, read and have machine-processed; nothing withdrawn or restricted now. It is
//! derived and disposable: rebuilt from the release whenever it is needed, never published.

use crate::assist::{STOPWORDS, has_negation, numbers, sentences};
use four_eve_catalog::normalize::tokens;
use four_eve_core::bundle::Catalog;
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::Sha256Digest;
use four_eve_core::ids::derived_id;
use four_eve_core::model::{ArtifactRecord, EditionRecord, ReleaseDoc, action, superseded_texts};
use four_eve_policy::{Context, evaluate, records_for_artifact, records_for_edition};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const SCHEMA: &str = "4eve.graph/1";
pub const RECORD_METHOD: &str = "catalog-record";
pub const QUOTE_METHOD: &str = "quotation";
pub const NAME_METHOD: &str = "folded-name/1";
pub const MENTION_METHOD: &str = "title-mention/1";
pub const STATEMENT_METHOD: &str = "numeric-statements/1";
/// A text must permit all of these before anything quoted from it enters the graph.
pub const REQUIRED: [&str; 3] = [action::INDEX, action::READ, action::MACHINE_PROCESS];

/// Bounds that keep inference proportional to the collection; reaching one is reported.
pub const MAX_SENTENCES_PER_TEXT: usize = 5_000;
pub const MAX_STATEMENT_CHARS: usize = 400;
pub const MIN_STATEMENT_WORDS: usize = 3;
/// Words shared by more statements than this do not make two statements candidates.
pub const MAX_WORD_POSTINGS: usize = 64;
pub const MIN_SIMILARITY_PERMILLE: usize = 500;
pub const MAX_STATEMENT_EDGES: usize = 20_000;
pub const MAX_MENTION_EDGES: usize = 50_000;
pub const MIN_TITLE_WORDS: usize = 2;
pub const MIN_TITLE_CHARS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NodeKind {
    Work,
    Edition,
    Person,
    Institution,
    Concept,
    Claim,
}

impl NodeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Edition => "edition",
            Self::Person => "person",
            Self::Institution => "institution",
            Self::Concept => "concept",
            Self::Claim => "claim",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Basis {
    Declared,
    Quoted,
    Inferred,
}

impl Basis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Declared => "declared",
            Self::Quoted => "quoted",
            Self::Inferred => "inferred",
        }
    }
}

/// A verbatim quotation: character offsets in the text of a verified file, as citations use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub edition_id: String,
    pub artifact_id: String,
    pub start: usize,
    pub end: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    pub quote: String,
    pub quote_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// Subject vocabulary of a concept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    /// Where a claim is stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Evidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provenance {
    /// Signed records the edge comes from, or whose text it was found in.
    pub records: Vec<String>,
    /// `catalog-record`, `quotation`, or the inference method and its version.
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    /// `confirmed` or `rejected`.
    pub decision: String,
    pub reviewer: String,
    pub at: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Edge {
    /// Stable across rebuilds while what it connects stays the same, so decisions persist.
    pub id: String,
    pub kind: String,
    pub source: String,
    pub target: String,
    pub basis: Basis,
    /// 1000 for declared and quoted edges; for inferences the method's own estimate.
    pub confidence_permille: u16,
    /// Contributor role, relation kind, or the title a mention matched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub provenance: Provenance,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub nodes: u64,
    pub edges: u64,
    pub declared: u64,
    pub quoted: u64,
    pub inferred: u64,
    pub confirmed: u64,
    pub rejected: u64,
    pub unreviewed: u64,
    /// Decisions on edges this release no longer yields: kept, not applied.
    pub orphaned_reviews: u64,
    /// Inference stopped at one of the bounds; declared edges are complete regardless.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Graph {
    pub schema: String,
    pub collection_id: String,
    pub collection_title: String,
    pub release_sequence: u64,
    pub release_sha256: String,
    pub audience: String,
    pub purpose: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_at: Option<String>,
    pub methods: Vec<String>,
    pub counts: Counts,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

pub struct BuildInput<'a> {
    pub release: &'a ReleaseDoc,
    pub release_digest: &'a Sha256Digest,
    pub catalog: &'a Catalog,
    pub context: &'a Context,
    /// Extracted text of an artifact whose bytes verified, if it has any.
    pub text_for: &'a dyn Fn(&ArtifactRecord) -> Option<String>,
    /// Restrictions in force now (withdrawals and open cases since the release) on any of these ids.
    pub restricted: &'a dyn Fn(&[&str]) -> bool,
    pub built_at: Option<Timestamp>,
}

#[derive(Default)]
struct Builder {
    nodes: BTreeMap<String, Node>,
    edges: BTreeMap<String, Edge>,
    truncated: bool,
}

struct EdgeSpec<'a> {
    kind: &'a str,
    source: &'a str,
    target: &'a str,
    basis: Basis,
    confidence: u16,
    role: Option<String>,
    records: Vec<String>,
    method: &'a str,
    note: Option<String>,
    evidence: Vec<Evidence>,
}

impl Builder {
    fn node(&mut self, id: String, kind: NodeKind, label: &str) -> &mut Node {
        self.nodes.entry(id.clone()).or_insert_with(|| Node { id, kind, label: label.to_owned(), language: None, date: None, scheme: None, evidence: None })
    }

    fn edge(&mut self, spec: EdgeSpec<'_>) {
        let id = derived_id("edg", &[spec.kind, spec.source, spec.target, spec.role.as_deref().unwrap_or("")]);
        let entry = self.edges.entry(id.clone()).or_insert_with(|| Edge {
            id,
            kind: spec.kind.to_owned(),
            source: spec.source.to_owned(),
            target: spec.target.to_owned(),
            basis: spec.basis,
            confidence_permille: spec.confidence,
            role: spec.role,
            provenance: Provenance { records: Vec::new(), method: spec.method.to_owned(), note: spec.note },
            evidence: spec.evidence,
            review: None,
        });
        for record in spec.records {
            if !entry.provenance.records.contains(&record) {
                entry.provenance.records.push(record);
            }
        }
    }

    fn declared(&mut self, kind: &str, source: &str, target: &str, role: Option<String>, record: &str) {
        self.edge(EdgeSpec {
            kind,
            source,
            target,
            basis: Basis::Declared,
            confidence: 1000,
            role,
            records: vec![record.to_owned()],
            method: RECORD_METHOD,
            note: None,
            evidence: Vec::new(),
        });
    }

    fn person(&mut self, name: &str) -> String {
        let id = derived_id("per", &[name]);
        self.node(id.clone(), NodeKind::Person, name);
        id
    }

    fn institution(&mut self, name: &str) -> String {
        let id = derived_id("ins", &[name]);
        self.node(id.clone(), NodeKind::Institution, name);
        id
    }

    fn concept(&mut self, value: &str, scheme: Option<&str>) -> String {
        let id = derived_id("cpt", &[scheme.unwrap_or(""), value]);
        self.node(id.clone(), NodeKind::Concept, value).scheme = scheme.map(str::to_owned);
        id
    }
}

/// Words of a text with their character offsets, folded as the search index folds them.
/// Combining marks stay inside words, so decomposed text folds like composed text.
fn words(text: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut start: Option<(usize, usize)> = None;
    let push = |word: &str, from: usize, to: usize, out: &mut Vec<(usize, usize, String)>| {
        for token in tokens(word) {
            out.push((from, to, token));
        }
    };
    let mut chars = 0usize;
    for (byte, c) in text.char_indices() {
        let in_word = c.is_alphanumeric() || ('\u{300}'..='\u{36f}').contains(&c);
        match (in_word, start) {
            (true, None) => start = Some((byte, chars)),
            (false, Some((b0, c0))) => {
                push(&text[b0..byte], c0, chars, &mut out);
                start = None;
            }
            _ => {}
        }
        chars += 1;
    }
    if let Some((b0, c0)) = start {
        push(&text[b0..], c0, chars, &mut out);
    }
    out
}

/// One permitted text while it is examined; only what is quoted from it is kept.
struct Text<'a> {
    edition: &'a EditionRecord,
    artifact: &'a ArtifactRecord,
    chars: Vec<char>,
    sentences: Vec<(usize, usize)>,
    paged: bool,
}

impl<'a> Text<'a> {
    fn new(edition: &'a EditionRecord, artifact: &'a ArtifactRecord, text: &str) -> Self {
        Self { edition, artifact, chars: text.chars().collect(), sentences: sentences(text), paged: text.contains('\u{c}') }
    }

    fn evidence(&self, start: usize, end: usize) -> Evidence {
        let quote: String = self.chars[start..end].iter().collect();
        let page = self.paged.then(|| self.chars[..start].iter().filter(|c| **c == '\u{c}').count() as u32 + 1);
        Evidence {
            edition_id: self.edition.id.clone(),
            artifact_id: self.artifact.id.clone(),
            start,
            end,
            page,
            quote_sha256: Sha256Digest::of_bytes(quote.as_bytes()).hex().to_owned(),
            quote,
        }
    }

    /// The sentence around `start..end` when it is short enough to quote, else the span itself.
    fn context(&self, start: usize, end: usize) -> Evidence {
        match self.sentences.iter().find(|(s, e)| *s <= start && end <= *e) {
            Some((s, e)) if e - s <= MAX_STATEMENT_CHARS => self.evidence(*s, *e),
            _ => self.evidence(start, end),
        }
    }
}

/// Build the graph of the release for the context's audience and purpose.
pub fn build(input: &BuildInput<'_>) -> Graph {
    let catalog = input.catalog;
    let withdrawn: BTreeSet<&str> = input.release.withdrawn.iter().map(|w| w.target.as_str()).collect();
    let mut g = Builder::default();
    let visible: Vec<&EditionRecord> = catalog
        .editions
        .values()
        .filter(|e| !withdrawn.contains(e.id.as_str()) && !withdrawn.contains(e.work_id.as_str()) && !(input.restricted)(&[&e.id, &e.work_id]))
        .filter(|e| evaluate(action::DISPLAY_METADATA, &records_for_edition(catalog, e), input.context, false).allowed)
        .collect();
    let visible_editions: BTreeSet<&str> = visible.iter().map(|e| e.id.as_str()).collect();
    let visible_works: BTreeSet<&str> = visible.iter().map(|e| e.work_id.as_str()).collect();

    for work_id in &visible_works {
        let work = catalog.works.get(*work_id);
        let label = work
            .and_then(|w| w.titles.first().map(|t| t.value.clone()))
            .or_else(|| visible.iter().find(|e| e.work_id == *work_id).map(|e| e.title.clone()))
            .unwrap_or_default();
        g.node((*work_id).to_owned(), NodeKind::Work, &label);
        if let Some(w) = work {
            for c in &w.contributors {
                let person = g.person(&c.name);
                g.declared("contributor", work_id, &person, Some(c.role.clone()), work_id);
            }
            for s in &w.subjects {
                let concept = g.concept(&s.value, s.scheme.as_deref());
                g.declared("about", work_id, &concept, None, work_id);
            }
        }
    }
    for e in &visible {
        let node = g.node(e.id.clone(), NodeKind::Edition, &e.title);
        node.language = Some(e.language.clone());
        node.date = e.date.value.clone();
        g.declared("edition-of", &e.id, &e.work_id, None, &e.id);
        for c in &e.contributors {
            let person = g.person(&c.name);
            g.declared("contributor", &e.id, &person, Some(c.role.clone()), &e.id);
        }
        for s in &e.subjects {
            let concept = g.concept(&s.value, s.scheme.as_deref());
            g.declared("about", &e.id, &concept, None, &e.id);
        }
        if let Some(p) = e.publisher.as_deref().filter(|p| !p.trim().is_empty()) {
            let institution = g.institution(p);
            g.declared("publisher", &e.id, &institution, None, &e.id);
        }
        if let Some(h) = e.source_institution.as_deref().filter(|h| !h.trim().is_empty()) {
            let institution = g.institution(h);
            g.declared("held-by", &e.id, &institution, None, &e.id);
        }
        for rel in &e.relations {
            // Only to what this audience may see: a relation never reveals a hidden edition.
            if visible_editions.contains(rel.target.as_str()) || visible_works.contains(rel.target.as_str()) {
                g.declared("relation", &e.id, &rel.target, Some(rel.kind.clone()), &e.id);
            }
        }
    }
    same_names(&mut g);

    // Texts are examined one at a time; only the statements found in them are kept.
    let titles = title_index(catalog, &visible);
    let (mut statements, mut mentions_made) = (Vec::new(), 0usize);
    for e in &visible {
        let artifacts = catalog.artifacts_of(&e.id);
        let superseded = superseded_texts(artifacts.iter().copied());
        for a in artifacts {
            if withdrawn.contains(a.id.as_str()) || superseded.contains(&a.id) || (input.restricted)(&[&e.id, &e.work_id, &a.id]) {
                continue;
            }
            let records = records_for_artifact(catalog, a);
            if !REQUIRED.iter().all(|act| evaluate(act, &records, input.context, false).allowed) {
                continue;
            }
            if let Some(text) = (input.text_for)(a) {
                let t = Text::new(e, a, &text);
                mentions(&mut g, &titles, &t, &text, &mut mentions_made);
                collect_statements(&mut g, &t, &mut statements);
            }
        }
    }
    pair_statements(&mut g, &statements);

    let mut graph = Graph {
        schema: SCHEMA.to_owned(),
        collection_id: input.release.collection.id.clone(),
        collection_title: input.release.collection.title.clone(),
        release_sequence: input.release.sequence,
        release_sha256: input.release_digest.hex().to_owned(),
        audience: input.context.audience.clone(),
        purpose: input.context.purpose.clone(),
        built_at: input.built_at.map(Timestamp::format),
        methods: [RECORD_METHOD, QUOTE_METHOD, NAME_METHOD, MENTION_METHOD, STATEMENT_METHOD].map(str::to_owned).to_vec(),
        counts: Counts { truncated: g.truncated, ..Counts::default() },
        nodes: g.nodes.into_values().collect(),
        edges: g.edges.into_values().collect(),
    };
    recount(&mut graph, 0);
    graph
}

/// A name node with its folded words in recorded order and its vocabulary.
struct Name {
    id: String,
    order: String,
    scheme: Option<String>,
}

/// People, institutions and concepts recorded under spellings that fold to the same words.
fn same_names(g: &mut Builder) {
    let mut groups: BTreeMap<(NodeKind, String), Vec<Name>> = BTreeMap::new();
    for n in g.nodes.values().filter(|n| matches!(n.kind, NodeKind::Person | NodeKind::Institution | NodeKind::Concept)) {
        let folded = tokens(&n.label);
        let mut sorted = folded.clone();
        sorted.sort();
        if sorted.is_empty() {
            continue;
        }
        groups.entry((n.kind, sorted.join(" "))).or_default().push(Name { id: n.id.clone(), order: folded.join(" "), scheme: n.scheme.clone() });
    }
    for ((kind, _), members) in groups {
        let Some((first, rest)) = members.split_first() else { continue };
        for other in rest {
            let (confidence, note) = match kind {
                NodeKind::Person if other.order == first.order => {
                    (700, "Same name after folding case, accents and punctuation; different people can share a name.")
                }
                NodeKind::Person => (600, "Same name parts in another order; different people can share a name."),
                NodeKind::Institution => (800, "Same name after folding case, accents and punctuation."),
                _ if other.scheme == first.scheme => (900, "Same subject heading after folding case, accents and punctuation."),
                _ => (500, "Same words in subject headings from different vocabularies."),
            };
            g.edge(EdgeSpec {
                kind: "same-name",
                source: &first.id,
                target: &other.id,
                basis: Basis::Inferred,
                confidence,
                role: None,
                records: Vec::new(),
                method: NAME_METHOD,
                note: Some(note.to_owned()),
                evidence: Vec::new(),
            });
        }
    }
}

/// Titles of visible works (two words and eight letters at least), by their first folded word.
type Titles = HashMap<String, Vec<(Vec<String>, String, String)>>;

fn title_index(catalog: &Catalog, visible: &[&EditionRecord]) -> Titles {
    let mut by_first: Titles = HashMap::new();
    let mut seen: BTreeSet<(String, Vec<String>)> = BTreeSet::new();
    let mut add = |work: &str, title: &str| {
        let folded: Vec<String> = words(title).into_iter().map(|(_, _, t)| t).collect();
        if folded.len() < MIN_TITLE_WORDS || folded.join(" ").chars().count() < MIN_TITLE_CHARS || !seen.insert((work.to_owned(), folded.clone())) {
            return;
        }
        if let Some(first) = folded.first().cloned() {
            by_first.entry(first).or_default().push((folded, work.to_owned(), title.to_owned()));
        }
    };
    for e in visible {
        if let Some(w) = catalog.works.get(&e.work_id) {
            for t in &w.titles {
                add(&w.id, &t.value);
            }
        }
        add(&e.work_id, &e.title);
        for t in &e.alternate_titles {
            add(&e.work_id, &t.value);
        }
    }
    by_first
}

/// One mentioned work: the word positions of its title, the first span, the matched title and its length.
struct Found<'a> {
    positions: BTreeSet<usize>,
    span: (usize, usize),
    title: &'a str,
    length: usize,
}

/// Titles of other visible works found in one permitted text.
fn mentions(g: &mut Builder, titles: &Titles, text: &Text<'_>, raw: &str, made: &mut usize) {
    let ws = words(raw);
    let mut found: BTreeMap<&str, Found<'_>> = BTreeMap::new();
    for i in 0..ws.len() {
        for (title, work, display) in titles.get(&ws[i].2).into_iter().flatten() {
            if *work == text.edition.work_id || i + title.len() > ws.len() || !(0..title.len()).all(|k| ws[i + k].2 == title[k]) {
                continue;
            }
            let span = (ws[i].0, ws[i + title.len() - 1].1);
            found
                .entry(work.as_str())
                .or_insert_with(|| Found { positions: BTreeSet::new(), span, title: display.as_str(), length: title.len() })
                .positions
                .insert(i);
        }
    }
    for (work, Found { positions, span: (start, end), title, length }) in found {
        if *made >= MAX_MENTION_EDGES {
            g.truncated = true;
            return;
        }
        *made += 1;
        g.edge(EdgeSpec {
            kind: "mentions",
            source: &text.edition.id,
            target: work,
            basis: Basis::Inferred,
            confidence: if length >= 3 { 850 } else { 650 },
            role: Some(title.to_owned()),
            records: vec![text.edition.id.clone(), text.artifact.id.clone()],
            method: MENTION_METHOD,
            note: Some(format!(
                "The title \u{201c}{title}\u{201d} appears {} time(s) in the text; a mention is not necessarily a citation of this work.",
                positions.len()
            )),
            evidence: vec![text.context(start, end)],
        });
    }
}
/// A sentence with numbers, kept (as a verbatim quotation) after its text is released.
struct Statement {
    edition_id: String,
    work_id: String,
    language: String,
    evidence: Evidence,
    numbers: BTreeSet<String>,
    negated: bool,
    words: Vec<String>,
}

/// At most this many statements are compared across the whole collection.
pub const MAX_STATEMENTS: usize = 200_000;

fn collect_statements(g: &mut Builder, text: &Text<'_>, list: &mut Vec<Statement>) {
    if text.sentences.len() > MAX_SENTENCES_PER_TEXT {
        g.truncated = true;
    }
    for &(start, end) in text.sentences.iter().take(MAX_SENTENCES_PER_TEXT) {
        if end - start > MAX_STATEMENT_CHARS {
            continue;
        }
        let sentence: String = text.chars[start..end].iter().collect();
        let nums = numbers(&sentence);
        if nums.is_empty() {
            continue;
        }
        let mut w: Vec<String> = tokens(&sentence).into_iter().filter(|x| !STOPWORDS.contains(&x.as_str()) && !x.chars().all(|c| c.is_ascii_digit())).collect();
        w.sort();
        w.dedup();
        if w.len() < MIN_STATEMENT_WORDS {
            continue;
        }
        if list.len() >= MAX_STATEMENTS {
            g.truncated = true;
            return;
        }
        list.push(Statement {
            edition_id: text.edition.id.clone(),
            work_id: text.edition.work_id.clone(),
            language: text.edition.language.clone(),
            evidence: text.evidence(start, end),
            numbers: nums,
            negated: has_negation(&sentence),
            words: w,
        });
    }
}

/// Similar statements in editions of different works that agree or disagree on their numbers.
fn pair_statements(g: &mut Builder, list: &[Statement]) {
    let mut postings: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, s) in list.iter().enumerate() {
        for w in &s.words {
            postings.entry(w.as_str()).or_default().push(i);
        }
    }
    let mut made = 0usize;
    for (i, a) in list.iter().enumerate() {
        let mut candidates: BTreeSet<usize> = BTreeSet::new();
        for w in &a.words {
            let p = &postings[w.as_str()];
            if p.len() <= MAX_WORD_POSTINGS {
                candidates.extend(p.iter().copied().filter(|&j| j > i && list[j].work_id != a.work_id));
            }
        }
        for j in candidates {
            let b = &list[j];
            let shared: Vec<&String> = a.words.iter().filter(|w| b.words.binary_search(w).is_ok()).collect();
            let union = a.words.len() + b.words.len() - shared.len();
            let similarity = shared.len() * 1000 / union.max(1);
            if shared.len() < MIN_STATEMENT_WORDS || similarity < MIN_SIMILARITY_PERMILLE {
                continue;
            }
            let shared_list = shared.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
            let (kind, note) = if a.numbers == b.numbers && a.negated == b.negated {
                ("supports", format!("Similar statements (shared words: {shared_list}) give the same number(s): {}.", join(&a.numbers)))
            } else if a.numbers == b.numbers {
                ("conflicts", format!("Similar statements (shared words: {shared_list}) give the same number(s), but one of them is negated."))
            } else if a.numbers.is_disjoint(&b.numbers) {
                ("conflicts", format!("Similar statements (shared words: {shared_list}) give different numbers: {} / {}.", join(&a.numbers), join(&b.numbers)))
            } else {
                continue;
            };
            if made >= MAX_STATEMENT_EDGES {
                g.truncated = true;
                return;
            }
            made += 1;
            let (claim_a, claim_b) = (claim(g, a), claim(g, b));
            let (source, target, evidence) = if claim_a <= claim_b {
                (claim_a, claim_b, vec![a.evidence.clone(), b.evidence.clone()])
            } else {
                (claim_b, claim_a, vec![b.evidence.clone(), a.evidence.clone()])
            };
            g.edge(EdgeSpec {
                kind,
                source: &source,
                target: &target,
                basis: Basis::Inferred,
                confidence: similarity.min(900) as u16,
                role: None,
                records: vec![a.edition_id.clone(), b.edition_id.clone()],
                method: STATEMENT_METHOD,
                note: Some(note),
                evidence,
            });
        }
    }
}
fn join(set: &BTreeSet<String>) -> String {
    set.iter().cloned().collect::<Vec<_>>().join(", ")
}

/// A claim node for a quoted sentence, stated by its edition.
fn claim(g: &mut Builder, s: &Statement) -> String {
    let id = derived_id("clm", &[&s.edition_id, &s.evidence.quote_sha256]);
    let node = g.node(id.clone(), NodeKind::Claim, &s.evidence.quote);
    node.language = Some(s.language.clone());
    node.evidence = Some(s.evidence.clone());
    g.edge(EdgeSpec {
        kind: "states",
        source: &s.edition_id,
        target: &id,
        basis: Basis::Quoted,
        confidence: 1000,
        role: None,
        records: vec![s.edition_id.clone(), s.evidence.artifact_id.clone()],
        method: QUOTE_METHOD,
        note: None,
        evidence: vec![s.evidence.clone()],
    });
    id
}
fn recount(graph: &mut Graph, orphaned: u64) {
    let truncated = graph.counts.truncated;
    let mut c = Counts { nodes: graph.nodes.len() as u64, edges: graph.edges.len() as u64, orphaned_reviews: orphaned, truncated, ..Counts::default() };
    for e in &graph.edges {
        match e.basis {
            Basis::Declared => c.declared += 1,
            Basis::Quoted => c.quoted += 1,
            Basis::Inferred => {
                c.inferred += 1;
                match e.review.as_ref().map(|r| r.decision.as_str()) {
                    Some("confirmed") => c.confirmed += 1,
                    Some("rejected") => c.rejected += 1,
                    _ => c.unreviewed += 1,
                }
            }
        }
    }
    graph.counts = c;
}

/// Apply reviewers' decisions (by edge id). Rejected edges are left out unless `keep_rejected`;
/// claims left without an agreement or disagreement go with them.
pub fn apply_reviews(graph: &mut Graph, reviews: &BTreeMap<String, Review>, keep_rejected: bool) {
    let present: BTreeSet<&str> = graph.edges.iter().map(|e| e.id.as_str()).collect();
    let orphaned = reviews.keys().filter(|k| !present.contains(k.as_str())).count() as u64;
    for e in graph.edges.iter_mut().filter(|e| e.basis == Basis::Inferred) {
        e.review = reviews.get(&e.id).cloned();
    }
    if !keep_rejected {
        graph.edges.retain(|e| e.review.as_ref().is_none_or(|r| r.decision != "rejected"));
        let claims: BTreeSet<String> =
            graph.edges.iter().filter(|e| e.kind == "supports" || e.kind == "conflicts").flat_map(|e| [e.source.clone(), e.target.clone()]).collect();
        graph.nodes.retain(|n| n.kind != NodeKind::Claim || claims.contains(&n.id));
        graph.edges.retain(|e| e.kind != "states" || claims.contains(&e.target));
    }
    recount(graph, orphaned);
}

/// A label for an edge in review lists: `source —kind→ target`.
pub fn describe(graph: &Graph, edge: &Edge) -> String {
    let label = |id: &str| graph.nodes.iter().find(|n| n.id == id).map_or_else(|| id.to_owned(), |n| n.label.clone());
    format!("{} \u{2014}{}\u{2192} {}", label(&edge.source), edge.kind, label(&edge.target))
}

fn xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Characters XML 1.0 cannot carry.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => out.push(' '),
            '\u{fffe}' | '\u{ffff}' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// GraphML for graph tools (Gephi, yEd, Cytoscape and graph databases).
pub fn to_graphml(graph: &Graph) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<graphml xmlns=\"http://graphml.graphdrawing.org/xmlns\">\n");
    for (id, for_, name, ty) in [
        ("n_kind", "node", "kind", "string"),
        ("n_label", "node", "label", "string"),
        ("n_language", "node", "language", "string"),
        ("n_date", "node", "date", "string"),
        ("n_scheme", "node", "scheme", "string"),
        ("e_kind", "edge", "kind", "string"),
        ("e_basis", "edge", "basis", "string"),
        ("e_confidence", "edge", "confidence_permille", "int"),
        ("e_role", "edge", "role", "string"),
        ("e_method", "edge", "method", "string"),
        ("e_records", "edge", "records", "string"),
        ("e_note", "edge", "note", "string"),
        ("e_evidence", "edge", "evidence", "string"),
        ("e_review", "edge", "review", "string"),
    ] {
        s.push_str(&format!("  <key id=\"{id}\" for=\"{for_}\" attr.name=\"{name}\" attr.type=\"{ty}\"/>\n"));
    }
    s.push_str(&format!(
        "  <graph id=\"{}\" edgedefault=\"directed\">\n    <desc>{} release {} (sha256 {}), audience {}</desc>\n",
        xml(&graph.collection_id),
        xml(&graph.collection_title),
        graph.release_sequence,
        graph.release_sha256,
        xml(&graph.audience)
    ));
    let data = |key: &str, value: &str| format!("      <data key=\"{key}\">{}</data>\n", xml(value));
    for n in &graph.nodes {
        s.push_str(&format!("    <node id=\"{}\">\n", xml(&n.id)));
        s.push_str(&data("n_kind", n.kind.as_str()));
        s.push_str(&data("n_label", &n.label));
        for (key, value) in [("n_language", &n.language), ("n_date", &n.date), ("n_scheme", &n.scheme)] {
            if let Some(v) = value {
                s.push_str(&data(key, v));
            }
        }
        s.push_str("    </node>\n");
    }
    for e in &graph.edges {
        s.push_str(&format!("    <edge id=\"{}\" source=\"{}\" target=\"{}\">\n", xml(&e.id), xml(&e.source), xml(&e.target)));
        s.push_str(&data("e_kind", &e.kind));
        s.push_str(&data("e_basis", e.basis.as_str()));
        s.push_str(&data("e_confidence", &e.confidence_permille.to_string()));
        s.push_str(&data("e_method", &e.provenance.method));
        s.push_str(&data("e_records", &e.provenance.records.join(" ")));
        if let Some(r) = &e.role {
            s.push_str(&data("e_role", r));
        }
        if let Some(n) = &e.provenance.note {
            s.push_str(&data("e_note", n));
        }
        if !e.evidence.is_empty() {
            let quotes: Vec<String> = e.evidence.iter().map(|q| format!("{} [{} {}..{}]", q.quote, q.artifact_id, q.start, q.end)).collect();
            s.push_str(&data("e_evidence", &quotes.join(" | ")));
        }
        if let Some(r) = &e.review {
            s.push_str(&data("e_review", &format!("{} by {} at {}: {}", r.decision, r.reviewer, r.at, r.reason)));
        }
        s.push_str("    </edge>\n");
    }
    s.push_str("  </graph>\n</graphml>\n");
    s
}

fn dot(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' | '\u{c}' => out.push_str("\\n"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Graphviz DOT; inferred edges are dashed and labeled with their confidence.
pub fn to_dot(graph: &Graph) -> String {
    let mut s = format!(
        "digraph {} {{\n  graph [label={}];\n",
        dot(&graph.collection_id),
        dot(&format!("{} release {}", graph.collection_title, graph.release_sequence))
    );
    for n in &graph.nodes {
        let shape = match n.kind {
            NodeKind::Work => "box",
            NodeKind::Edition => "note",
            NodeKind::Person => "ellipse",
            NodeKind::Institution => "house",
            NodeKind::Concept => "hexagon",
            NodeKind::Claim => "plaintext",
        };
        let label: String = if n.label.chars().count() > 80 { format!("{}\u{2026}", n.label.chars().take(80).collect::<String>()) } else { n.label.clone() };
        s.push_str(&format!("  {} [label={}, shape={shape}];\n", dot(&n.id), dot(&label)));
    }
    for e in &graph.edges {
        let mut label = e.kind.clone();
        if let Some(r) = &e.role {
            label.push_str(&format!(" ({r})"));
        }
        let style = match e.basis {
            Basis::Inferred => {
                label.push_str(&format!(" {}\u{2030}", e.confidence_permille));
                if let Some(r) = &e.review {
                    label.push_str(&format!(" {}", r.decision));
                }
                "dashed"
            }
            Basis::Quoted => "dotted",
            Basis::Declared => "solid",
        };
        s.push_str(&format!("  {} -> {} [label={}, style={style}];\n", dot(&e.source), dot(&e.target), dot(&label)));
    }
    s.push_str("}\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_keep_character_offsets_and_fold_like_the_index() {
        let w = words("Drumul spre Târgu-Jiu, 1887.");
        let folded: Vec<&str> = w.iter().map(|(_, _, t)| t.as_str()).collect();
        assert_eq!(folded, ["drumul", "spre", "targu", "jiu", "1887"]);
        assert_eq!((w[2].0, w[2].1), (12, 17), "character offsets of Târgu");
        let decomposed = words("Ta\u{302}rgu");
        assert_eq!(decomposed.iter().map(|(_, _, t)| t.as_str()).collect::<Vec<_>>(), ["targu"], "combining marks stay in the word");
    }

    #[test]
    fn exports_escape_what_their_formats_cannot_carry() {
        assert_eq!(xml("a<b & \"c\"\u{1}"), "a&lt;b &amp; &quot;c&quot; ");
        assert_eq!(dot("say \"hi\"\\\n"), "\"say \\\"hi\\\"\\\\\\n\"");
    }
}
