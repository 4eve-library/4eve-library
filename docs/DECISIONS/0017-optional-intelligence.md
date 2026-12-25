# ADR-0017: Optional intelligence: extractive, permission-checked, removable

Status: accepted (2026-12-24)

**Context.** The specification asks for local embeddings and hybrid retrieval "explicitly
versioned by model, vector dimensions, preprocessing, source release, and access scope", and
for a research assistant with "source selection, grounded answers, exact edition and page or
passage links, uncertainty, abstention when evidence is insufficient, and permission checks
before retrieval and before output", tested against invented citations, contradictory
evidence, prompt injection in books, withdrawal and restricted passages (AI-02, AI-04). It
also requires local inference first, no silent external processing, "reading permission does
not imply training permission", and an installation with every AI dependency removed as a
release test (AI-05). No model files, GPU or external provider is available to this project,
and none may be assumed.

**Decision.**

1. **A separate, optional crate.** `crates/intelligence` (`four_eve_intelligence`) holds the
   passage segmentation, the embedder interface, the passage index and the assistant. The CLI
   includes it through the default cargo feature `intelligence`; built without it
   (`--no-default-features`), `semantic` and `ask` report `FEATURE_UNAVAILABLE` (exit 9) and
   every other command and test is unchanged. `scripts/ai-free.mjs` checks the dependency tree
   and runs the whole CLI suite in that build; `scripts/verify.mjs` runs it.
2. **Extractive answers only.** The assistant quotes sentences verbatim from retrieved
   passages and generates no text. Consequently text inside a book cannot instruct it: such
   text is quoted, flagged (`quoted-instructions`) and never followed. A generative adapter may
   come later behind the same answer contract, but only if it keeps every claim tied to a
   verified quotation.
3. **Permissions.** A passage enters the index only if the audience may see the edition's
   metadata and may `index`, `read` and `machine_process` its file, and nothing in the release
   withdraws it (reading permission is not machine-processing permission). At question time
   the gate is applied again before ranking (current policy context, withdrawals and interim
   case restrictions in force now, source selection) and once more before output. Restricted,
   withdrawn and unknown subjects produce the same abstention; sources the audience may not
   see are refused exactly like unknown ones.
4. **Verified quotations.** Every quotation and its citation (edition, file, passage, page,
   character offsets, passage SHA-256, locator) is checked against the release's verified file
   (size and SHA-256, then text extraction) before output. A mismatch (a tampered or stale
   index, an invented citation) withholds the quotation and is counted; if nothing remains the
   answer is `CITATIONS_UNVERIFIED`.
5. **A disposable, versioned index.** `local/semantic/<audience>/` holds `manifest.json`
   (`4eve.semantic-index/1`: model, dimensions, preprocessing, normalizer, passage size,
   collection, release sequence and SHA-256, audience, purpose), `passages.ndjson` and
   `vectors.f32`. It is rebuilt, never patched; an index from another release or model is
   refused (`INDEX_MISSING`) until `4eve semantic build` runs. It is node-local and never part
   of a published bundle.
6. **The built-in model is honest about what it is.** `4eve-hashing-ngram-v1` hashes folded
   words and character trigrams into 384 signed dimensions (FNV-1a, 1 + ln tf, L2). It needs
   no files or network and runs anywhere the CLI runs, but it is lexical, not semantic: it
   matches spelling variants and shared stems, not synonyms. Retrieval fuses BM25 over folded
   words with cosine over these vectors (reciprocal rank fusion, k = 60). Other models plug in
   behind `Embedder` with their own identifiers; switching models invalidates indexes.
7. **Abstention and uncertainty are explicit.** Coverage is the IDF-weighted share of the
   question's content words found in a passage or sentence (question words of the interface
   languages, English and Romanian, are ignored; other languages are measured on every word,
   which can only increase abstention). Below half coverage the assistant abstains. Confidence
   (`high`, `medium`, `low`) is reported; disagreement between editions (different numbers or
   a negation) is flagged heuristically and both sources are quoted; quotations from
   uncorrected OCR are flagged and a checked text of the same edition is preferred.
8. **Opt-in on nodes, never logged.** `serve --assistant` enables
   `POST /api/v1/catalogs/{catalog}/ask` (public audience). Questions are not logged or
   recorded, answers are `Cache-Control: no-store`, input is validated strictly
   (`QUESTION_INVALID`). No external processor exists; adding one would require explicit
   consent, eligible content (`machine_process` for that destination's purpose), a disclosed
   destination and configured credentials.
9. **Evaluation.** `4eve semantic evaluate <cases.json>` (`4eve.assistant-cases/1`) reports
   decision accuracy (answer versus abstain), recall of relevant sources, citation validity
   (re-checked against verified files) and forbidden citations.

**Consequences.** Answers are less fluent than generated prose and miss paraphrases a neural
model would catch; in exchange every word shown is in the cited edition at the cited place,
permission and withdrawal take effect at once, and the feature can be removed without
affecting preservation, search or reading. OCR providers, corrections and the knowledge graph
(AI-01, ING-12, AI-03) are decided in ADR-0018.
