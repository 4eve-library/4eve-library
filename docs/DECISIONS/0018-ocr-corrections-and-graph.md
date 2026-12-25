# ADR-0018: OCR as attributed derivatives, corrections as new files, an advisory knowledge graph

Status: accepted (2026-12-24)

**Context.** The specification asks for "OCR with language selection, page coordinates,
confidence, side-by-side review, correction history, and retained source scans" (AI-01), "a
page-level comparison for corrections where possible" (ING-12), and "a knowledge graph of works,
people, editions, citations, concepts, institutions, claims, and supporting or conflicting
evidence", preserving "provenance and confidence for every inferred edge" and allowing "review
and reversal" (AI-03). Scans must never be misrepresented as accessible text, reading permission
does not imply permission to transform or machine-process a text, and every AI dependency must
be removable (ADR-0017). No OCR engine, model or external provider may be assumed.

**Decision.**

1. **OCR output is an attributed derivative, never a replacement.** Recognition adds two files
   derived from the scan: the text (`role: ocr`, `text_access: ocr-uncertain`) and an OCR layer
   (`application/vnd.4eve.ocr-layer+json`, `4eve.ocr-layer/1`, closed schema) with word boxes,
   per-word confidence, languages and engine. The engine, version, configuration and time are the
   artifacts' `transformation`; the mean word confidence is their `quality`, described as the
   engine's estimate, not a measured accuracy. Readers and the importer check every layer (boxes
   inside their page, pages in order, no control characters, confidence at most 100).
2. **Recognition happens before review, locally, behind an interface.** `4eve ocr prepare` writes
   a copy of an import directory with the recognized files added; the result is staged and
   reviewed like any import. The provider interface (`OcrProvider`) has a local Tesseract
   implementation, and hOCR from any engine is accepted. Recognition needs the optional
   `intelligence` feature and runs only when the edition's rights grant `ocr` or `transform`.
   There is no external provider; adding one would require the consent and disclosure rules of
   ADR-0017.
3. **Corrections are new files with history, in every build.** `4eve ocr correct` adds a
   transcription derived from the text it corrects (`transformation` `manual-correction`, the
   corrector as reviewer, the time; `quality` note), keeps everything earlier, records a public
   correction note on the edition and returns a published edition to `approved`, so only a signed
   release publishes it. Correcting requires the `CorrectText` capability (curators and rights
   reviewers of the collection) and an `ocr` or `transform` grant. A text from which another
   transcription derives is *superseded*: still readable and comparable, never searched, cited by
   the assistant, used by the graph or opened first. Reading order, superseded texts and
   derivation order are defined once (`four_eve_core::model`, mirrored by the web client).
4. **Comparison is page and word level with exact offsets.** Pages are split at form feeds and
   compared word by word (longest common subsequence) with character offsets, as citations count
   them; a page larger than 4,000,000 word pairs is reported as changed as a whole rather than
   compared approximately. The CLI (`ocr compare`) and the web reader (struck-through removals,
   underlined additions, both announced to screen readers) use the same rules.
5. **The knowledge graph is derived, permission-scoped and advisory.** `4eve graph export` builds
   it from an authenticated release for one audience, using only editions the audience may list
   and texts it may index, read and machine-process, nothing withdrawn or restricted now. Each edge
   states its basis: `declared` by a signed record (confidence 1000; corrected in the record),
   `quoted` from a verified file (a claim stated by an edition), or `inferred` by a named,
   versioned method (`folded-name/1`, `title-mention/1`, `numeric-statements/1`) with the
   method's own confidence and the records and quotations it used. Names are never merged: a
   person node is a name as recorded, and spelling variants are linked by inferred edges. The
   graph is never part of a bundle and has no authority over the catalog.
6. **Review and reversal of inferences.** Reviewers (`ReviewGraph`) confirm or reject inferred
   edges and can clear either decision; decisions are stored by stable edge identifier in the
   workspace (`graph_reviews`) and every decision is an event. Exports omit rejected edges unless
   asked; decisions on edges a later release no longer yields are kept and reported, not applied.
7. **Formats.** JSON (`4eve.graph/1`, `spec/v1/schemas/graph.schema.json`, validated against the
   closed schema in `packages/contracts/scripts/emitted.mjs`), GraphML and Graphviz DOT, with
   escaping for characters each format cannot carry.
8. **Serving is opt-in and checked again on every answer.** `serve --graph` offers each catalog's
   graph for the public audience (the node's purpose and territory, rejected edges left out) one
   node at a time: an overview of the most connected names and subjects, and one node's
   neighborhood, at most 200 edges per answer (`GET /api/v1/catalogs/{c}/graph`). The node keeps
   the built graph in memory per catalog, keyed by release, restrictions in force and review
   decisions, and rebuilds it at least every ten minutes. Every node and edge in an answer is
   checked again against the policy in force: an edition must be listed, a work must have a
   listed edition, a quotation's text must still be indexable, readable and machine-processable,
   and a name or subject must be named by a record that may be shown. A withdrawal therefore
   applies to the next request, and a hidden node cannot be told from an unknown one. Requests are
   not logged. The web app explores the graph from a Connections page and from each edition page,
   stating each edge's basis, method and confidence.

**Consequences.** Corrections never lose the evidence they correct and take effect only through a
signed release, at the cost of one more release step. Search and the assistant use the best
available text without hiding history. The graph's inferences are heuristics (name folding, exact
title matches, word overlap with numbers): useful leads for reviewers, explicitly labeled, never
facts; richer extraction (named entities, citation parsing, authority files) can be added as new
versioned methods behind the same edge contract. A node serving the graph holds one graph per
catalog in memory and rebuilds it on the first request after a change, so that answer waits for
the build. Recognition quality depends entirely on the engine an operator installs; none is
bundled or was measured here.
