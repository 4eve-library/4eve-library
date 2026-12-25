//! A disposable passage index bound to one release, one audience and one embedding model.
//! It holds only passages of texts the audience may both index and read; it is rebuilt, never
//! patched, when the release, the model or the policy context changes. Retrieval fuses a BM25
//! ranking of folded words with a vector ranking (reciprocal rank fusion) and applies the
//! caller's permission check before anything is ranked.

use crate::embed::{Embedder, cosine};
use crate::passages::{Passage, slice, split};
use four_eve_catalog::normalize::{NORMALIZER_VERSION, tokens};
use four_eve_core::bundle::Catalog;
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::model::{ArtifactRecord, ReleaseDoc, action};
use four_eve_policy::{Context, evaluate, records_for_artifact, records_for_edition};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "4eve.semantic-index/1";
/// Actions a text needs before any passage of it enters the index or an answer: reading
/// permission alone never implies machine processing.
pub const REQUIRED: [&str; 3] = [action::INDEX, action::READ, action::MACHINE_PROCESS];
pub const PASSAGE_WORDS: usize = 120;
const RRF_K: f32 = 60.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: String,
    pub model: String,
    pub dimensions: usize,
    pub preprocessing: String,
    pub normalizer: String,
    pub passage_words: usize,
    pub collection_id: String,
    pub release_sequence: u64,
    pub release_sha256: String,
    pub audience: String,
    pub purpose: String,
    pub built_at: Option<String>,
    pub editions: u64,
    pub passages: u64,
    pub editions_without_permitted_text: u64,
}

pub struct BuildInput<'a> {
    pub release: &'a ReleaseDoc,
    pub release_digest: &'a Sha256Digest,
    pub catalog: &'a Catalog,
    pub context: &'a Context,
    /// Extracted text of an artifact whose bytes verified, if it has any.
    pub text_for: &'a dyn Fn(&ArtifactRecord) -> Option<String>,
    pub built_at: Option<Timestamp>,
}

/// Where the index for an audience lives inside a bundle (node-local, never published).
pub fn index_dir(bundle_root: &Path, audience: &str) -> PathBuf {
    let safe: String = audience.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    bundle_root.join("local").join("semantic").join(safe)
}

fn io(path: &Path, e: &std::io::Error) -> Error {
    Error::io(path.display(), e)
}

/// Build the passage index: only editions whose metadata the audience may see, only texts it
/// may both index and read, nothing withdrawn in the release.
pub fn build(dir: &Path, input: &BuildInput<'_>, embedder: &dyn Embedder) -> Result<Manifest> {
    let catalog = input.catalog;
    let withdrawn: BTreeSet<&str> = input.release.withdrawn.iter().map(|w| w.target.as_str()).collect();
    let mut passages = Vec::new();
    let (mut editions, mut without) = (0u64, 0u64);
    for edition in catalog.editions.values() {
        if withdrawn.contains(edition.id.as_str()) || withdrawn.contains(edition.work_id.as_str()) {
            continue;
        }
        if !evaluate(action::DISPLAY_METADATA, &records_for_edition(catalog, edition), input.context, false).allowed {
            continue;
        }
        let mut found = false;
        let artifacts = catalog.artifacts_of(&edition.id);
        // A corrected text replaces the one it corrects: only the newest is cited.
        let superseded = four_eve_core::model::superseded_texts(artifacts.iter().copied());
        for artifact in artifacts.into_iter().filter(|a| !withdrawn.contains(a.id.as_str()) && !superseded.contains(&a.id)) {
            let records = records_for_artifact(catalog, artifact);
            if !REQUIRED.iter().all(|a| evaluate(a, &records, input.context, false).allowed) {
                continue;
            }
            let Some(text) = (input.text_for)(artifact) else { continue };
            for (n, (start, end, page)) in split(&text, PASSAGE_WORDS).into_iter().enumerate() {
                let body = slice(&text, start, end);
                passages.push(Passage {
                    edition_id: edition.id.clone(),
                    artifact_id: artifact.id.clone(),
                    work_id: edition.work_id.clone(),
                    title: edition.title.clone(),
                    language: edition.language.clone(),
                    role: artifact.role.clone(),
                    uncertain: artifact.text_access.as_deref() == Some("ocr-uncertain"),
                    number: n as u32 + 1,
                    page,
                    start,
                    end,
                    sha256: Sha256Digest::of_bytes(body.as_bytes()).hex().to_owned(),
                    text: body,
                });
                found = true;
            }
        }
        if found {
            editions += 1;
        } else {
            without += 1;
        }
    }
    let manifest = Manifest {
        schema: SCHEMA.to_owned(),
        model: embedder.model().to_owned(),
        dimensions: embedder.dimensions(),
        preprocessing: embedder.preprocessing(),
        normalizer: NORMALIZER_VERSION.to_owned(),
        passage_words: PASSAGE_WORDS,
        collection_id: input.release.collection.id.clone(),
        release_sequence: input.release.sequence,
        release_sha256: input.release_digest.hex().to_owned(),
        audience: input.context.audience.clone(),
        purpose: input.context.purpose.clone(),
        built_at: input.built_at.map(Timestamp::format),
        editions,
        passages: passages.len() as u64,
        editions_without_permitted_text: without,
    };
    let parent = dir.parent().ok_or_else(|| Error::new(Code::Usage, "index directory has no parent"))?;
    std::fs::create_dir_all(parent).map_err(|e| io(parent, &e))?;
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temp = parent.join(format!(".{name}.building-{}", &four_eve_core::ids::random_id("b")?[2..14]));
    std::fs::create_dir_all(&temp).map_err(|e| io(&temp, &e))?;
    let write = || -> Result<()> {
        let mut lines = Vec::new();
        for p in &passages {
            lines.extend(serde_json::to_vec(p).map_err(|e| Error::new(Code::Internal, e.to_string()))?);
            lines.push(b'\n');
        }
        std::fs::write(temp.join("passages.ndjson"), &lines).map_err(|e| io(&temp, &e))?;
        let mut vectors = std::fs::File::create(temp.join("vectors.f32")).map_err(|e| io(&temp, &e))?;
        for p in &passages {
            let mut buf = Vec::with_capacity(embedder.dimensions() * 4);
            for x in embedder.embed(&p.text) {
                buf.extend(x.to_le_bytes());
            }
            vectors.write_all(&buf).map_err(|e| io(&temp, &e))?;
        }
        vectors.sync_all().map_err(|e| io(&temp, &e))?;
        let json = serde_json::to_vec_pretty(&manifest).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
        std::fs::write(temp.join("manifest.json"), json).map_err(|e| io(&temp, &e))
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(e);
    }
    let old = parent.join(format!(".{name}.old"));
    let _ = std::fs::remove_dir_all(&old);
    if dir.exists() {
        four_eve_core::fsutil::rename_retrying(dir, &old).map_err(|e| io(dir, &e))?;
    }
    four_eve_core::fsutil::rename_retrying(&temp, dir).map_err(|e| io(dir, &e))?;
    let _ = std::fs::remove_dir_all(&old);
    Ok(manifest)
}

pub struct SemanticIndex {
    pub manifest: Manifest,
    pub passages: Vec<Passage>,
    vectors: Vec<f32>,
    postings: HashMap<String, Vec<(usize, f32)>>,
    lengths: Vec<f32>,
    avg_length: f32,
}

/// One retrieved passage with how each ranking saw it.
#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub passage: usize,
    pub bm25: f32,
    pub cosine: f32,
    pub lexical_rank: Option<usize>,
    pub vector_rank: Option<usize>,
    pub fused: f32,
}

impl SemanticIndex {
    /// Open the index for this release and model; a missing, stale or foreign index is an
    /// error (`INDEX_MISSING`), never silently used.
    pub fn open(dir: &Path, release_sha256: &str, embedder: &dyn Embedder) -> Result<Self> {
        let missing = |why: &str| Error::new(Code::IndexMissing, format!("{why}; run `4eve semantic build`"));
        let bytes = std::fs::read(dir.join("manifest.json")).map_err(|_| missing("no passage index"))?;
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|_| missing("the passage index is unreadable"))?;
        if manifest.schema != SCHEMA || manifest.model != embedder.model() || manifest.dimensions != embedder.dimensions() {
            return Err(missing("the passage index was built with another model or format"));
        }
        if manifest.release_sha256 != release_sha256 {
            return Err(missing("the passage index was built from another release"));
        }
        let text = std::fs::read_to_string(dir.join("passages.ndjson")).map_err(|_| missing("passages are missing"))?;
        let passages: Vec<Passage> = text
            .lines()
            .filter(|l| !l.is_empty())
            .map(serde_json::from_str)
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| missing("passages are unreadable"))?;
        let raw = std::fs::read(dir.join("vectors.f32")).map_err(|_| missing("vectors are missing"))?;
        if raw.len() != passages.len() * manifest.dimensions * 4 {
            return Err(missing("vectors do not match the passages"));
        }
        let vectors: Vec<f32> = raw.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let mut postings: HashMap<String, Vec<(usize, f32)>> = HashMap::new();
        let mut lengths = Vec::with_capacity(passages.len());
        for (i, p) in passages.iter().enumerate() {
            let words = tokens(&p.text);
            lengths.push(words.len() as f32);
            let mut tf: HashMap<String, f32> = HashMap::new();
            for w in words {
                *tf.entry(w).or_default() += 1.0;
            }
            for (w, n) in tf {
                postings.entry(w).or_default().push((i, n));
            }
        }
        let avg_length = if lengths.is_empty() { 1.0 } else { lengths.iter().sum::<f32>() / lengths.len() as f32 };
        Ok(Self { manifest, passages, vectors, postings, lengths, avg_length })
    }

    fn vector(&self, i: usize) -> &[f32] {
        let d = self.manifest.dimensions;
        &self.vectors[i * d..(i + 1) * d]
    }

    /// Which passages `allowed` accepts now; computed once per question, before ranking.
    pub fn permitted(&self, allowed: &dyn Fn(&Passage) -> bool) -> Vec<bool> {
        self.passages.iter().map(allowed).collect()
    }

    /// Number of permitted passages, and how many of them contain a word `matches` accepts
    /// for `term`.
    pub fn document_frequency(&self, term: &str, permitted: &[bool], matches: &dyn Fn(&str, &str) -> bool) -> (usize, usize) {
        let total = permitted.iter().filter(|p| **p).count();
        let mut seen = vec![false; self.passages.len()];
        for (word, list) in &self.postings {
            if matches(term, word) {
                for (i, _) in list {
                    seen[*i] |= permitted[*i];
                }
            }
        }
        (total, seen.iter().filter(|s| **s).count())
    }

    /// The `k` best passages among the `permitted` ones.
    pub fn retrieve(&self, query: &str, k: usize, permitted: &[bool], embedder: &dyn Embedder) -> Vec<Hit> {
        let n = permitted.iter().filter(|p| **p).count() as f32;
        let mut bm25: HashMap<usize, f32> = HashMap::new();
        let mut terms = tokens(query);
        terms.sort();
        terms.dedup();
        for term in &terms {
            let Some(list) = self.postings.get(term) else { continue };
            // Statistics over permitted passages only, so hidden texts do not shape the ranking.
            let df = list.iter().filter(|(i, _)| permitted[*i]).count() as f32;
            let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
            for (i, tf) in list {
                if !permitted[*i] {
                    continue;
                }
                let norm = tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * self.lengths[*i] / self.avg_length));
                *bm25.entry(*i).or_default() += idf * norm;
            }
        }
        let q = embedder.embed(query);
        let mut by_vector: Vec<(usize, f32)> = (0..self.passages.len()).filter(|i| permitted[*i]).map(|i| (i, cosine(&q, self.vector(i)))).collect();
        by_vector.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        by_vector.truncate(200);
        let mut by_lexical: Vec<(usize, f32)> = bm25.into_iter().collect();
        by_lexical.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        by_lexical.truncate(200);
        let mut fused: HashMap<usize, Hit> = HashMap::new();
        for (rank, (i, score)) in by_lexical.iter().enumerate() {
            let hit = fused.entry(*i).or_insert(Hit {
                passage: *i,
                bm25: 0.0,
                cosine: cosine(&q, self.vector(*i)),
                lexical_rank: None,
                vector_rank: None,
                fused: 0.0,
            });
            hit.bm25 = *score;
            hit.lexical_rank = Some(rank + 1);
            hit.fused += 1.0 / (RRF_K + rank as f32 + 1.0);
        }
        for (rank, (i, c)) in by_vector.iter().enumerate() {
            let hit = fused.entry(*i).or_insert(Hit { passage: *i, bm25: 0.0, cosine: *c, lexical_rank: None, vector_rank: None, fused: 0.0 });
            hit.vector_rank = Some(rank + 1);
            hit.fused += 1.0 / (RRF_K + rank as f32 + 1.0);
        }
        let mut hits: Vec<Hit> = fused.into_values().collect();
        hits.sort_by(|a, b| b.fused.total_cmp(&a.fused).then(a.passage.cmp(&b.passage)));
        hits.truncate(k);
        hits
    }
}
