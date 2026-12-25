# Optional intelligence: OCR, transcriptions, the knowledge graph and the research assistant

This guide covers machine reading of scans (OCR) and corrected transcriptions (AI-01, ING-12),
the knowledge graph (AI-03) and the research assistant (AI-02, AI-04). Corrections, their history
and comparisons work in every build; recognition, the graph and the assistant need the optional
`intelligence` feature (ADR-0017, ADR-0018). A library works fully without any of them.

## Research assistant and passage index

The research assistant answers a question with **exact quotations** from texts you may read,
each with the edition, file, passage, page (when the text has pages) and character offsets it
comes from, or tells you plainly that the collection does not answer it. It never writes text
of its own. It is optional: a library works fully without it, and a 4eve built without the
`intelligence` feature has no assistant at all (see ADR-0017).

### What it guarantees

* **Only permitted texts.** A text is used only if, for your audience and purpose, the
  library may show the edition's record and may `index`, `read` **and** `machine_process` the
  file. Reading permission alone is not enough. The demo's *Letters from the Delta* may be
  read but not machine-processed, so the assistant never quotes it.
* **Checked twice, applied at once.** Permissions, withdrawals and open rights cases are
  checked before any passage is ranked and again before anything is shown. A withdrawal
  recorded a minute ago applies to the next question, without rebuilding anything.
* **Verbatim and verified.** Every quotation is compared with the release's verified file
  (checksum, then text) at the cited offsets before it is shown. A quotation that does not
  match (for example from a damaged or stale index) is withheld and counted.
* **No side channel.** A question about a restricted or withdrawn text gets the same answer as
  a question about something the library does not have.
* **Instructions in books are only quoted.** Text addressed to an AI system inside a book is
  shown as evidence with a warning; it cannot change what the assistant does.
* **Privacy.** Questions are not logged, stored or sent anywhere; answers are not cached.

### What it is not

The built-in model, `4eve-hashing-ngram-v1`, matches words and their spelling variants (with
or without diacritics, singular or plural); it does not understand synonyms or paraphrases.
Ask with words the text is likely to use. Disagreement detection is a heuristic (different
numbers, or a negation) and never decides which source is right. Question words are ignored
in English and Romanian; in other languages every word counts, so the assistant abstains more
often.

### Using it

Command line (workspace or bundle):

```sh
4eve semantic build --collection demo            # passage index for the public audience
4eve semantic status --collection demo           # current, stale or missing
4eve ask "When is the lamp cleaned?" --collection demo
4eve ask "When was the bridge finished?" --source "River Chronicle" --collection demo
4eve --json ask "..." --audience institution:reading-room --purpose demo
```

`--source` (repeatable) limits answers to editions or works by id or exact title. `--k` sets
how many passages are retrieved (default 8) and `--max-quotes` how many quotations at most
(default 3). The index is rebuilt for each new release; an index from another release is
refused until rebuilt.

Node: `4eve serve --assistant` builds the public passage index when missing or stale and
answers `POST /api/v1/catalogs/{catalog}/ask` with `{"question": "...", "sources": [...],
"k": 8, "max_quotes": 3}` (OpenAPI `Answer`). The web app shows **Ask** in the navigation only
when the node offers it; **Read in context** opens the reader at the quotation (the text is
handed over in session storage, never in the address).

### Answers

`status` is `answered` or `abstained`. An answer lists `statements` (quotation, citation,
coverage, flags `uncertain-ocr` or `quoted-instructions`, and `also_in` for the same sentence
in other editions), a `confidence` (`high`, `medium`, `low`), an optional `disagreement`,
`notes` and `rejected_citations`. An abstention has a `code`:

| Code | Meaning |
| --- | --- |
| `NO_EVIDENCE` | no permitted passage could be considered |
| `INSUFFICIENT_EVIDENCE` | passages were found but cover less than half of the question |
| `CITATIONS_UNVERIFIED` | quotations were found but none matched the verified files |

The citation locator has the form
`4eve:<collection>/<edition>@<release>#[page=N&]passage=N&chars=A-B`; offsets count Unicode
characters of the extracted text.

### Evaluating it

Write cases (`4eve.assistant-cases/1`) and run `4eve semantic evaluate cases.json`:

```json
{"schema": "4eve.assistant-cases/1", "cases": [
  {"id": "lamp", "question": "When is the lamp cleaned?", "expect": "answer", "relevant": ["The Lighthouse Keeper's Almanac"]},
  {"id": "restricted", "question": "Where does the vault key hang?", "expect": "abstain", "forbidden": ["Reading-Room Copy"]}
]}
```

`relevant` and `forbidden` name editions or works by id or title. The report gives decision
accuracy, recall of relevant sources, citation validity (every citation re-checked against the
verified files), forbidden citations and timing. Treat any forbidden citation or invalid
citation as a release blocker.

### Index format

`local/semantic/<audience>/manifest.json` (`4eve.semantic-index/1`) records the model,
dimensions, preprocessing, normalizer, passage size (120 words, cut at paragraph or page
breaks), collection, release sequence and SHA-256, audience and purpose;
`passages.ndjson` holds one passage per line with its offsets and SHA-256; `vectors.f32` holds
little-endian float32 vectors in passage order. The index is disposable and node-local.

## OCR: machine reading of scans

A scan stays the primary source. Recognition adds two files to an edition, both derived from the
scan (`derived_from`) and attributed to the engine (`transformation`: tool, version,
configuration, time; `quality`: the engine's mean word confidence, which is its own estimate, not
a measured accuracy):

* the **text** (`role: ocr`, `text_access: ocr-uncertain`), readable and searchable but labeled as
  machine OCR everywhere it is shown;
* the **OCR layer** (`role: ocr-layer`, `application/vnd.4eve.ocr-layer+json`,
  `spec/v1/schemas/ocr-layer.schema.json`): every word with its page coordinates
  `[left, top, right, bottom]` and confidence (0–100), lines and paragraphs, the languages that
  were requested and the engine. The layer's text is exactly the OCR text.

Recognition runs on an import directory before review, so OCR goes through the same staging and
rights review as any import:

```sh
4eve ocr prepare ./scans --output ./scans-ocr --language ro --language en   # local Tesseract
4eve ocr prepare ./scans --output ./scans-ocr --hocr ./hocr                 # any engine's hOCR
4eve import ./scans-ocr --collection demo --stage --as ana-curator
```

`prepare` never changes the source directory. It recognizes each original image that has no OCR
text yet, **only when the edition's rights grant `ocr` (or `transform`)** for the time of the run:
reading permission is not permission to transform a text. `--tesseract` names the binary and
`--tesseract-args` passes extra settings (recorded with the result); `--hocr` takes
`<scan file name>.hocr` from another engine instead. No text or image leaves the machine; there is
no external OCR provider in this release. The importer checks every layer (boxes inside their
page, pages numbered from 1, no control characters in words, confidence at most 100) and refuses a
malformed one with `IMPORT_INVALID`.

In the web reader a scan opens beside its texts. **Show recognized words on the scan** draws the
word boxes from the layer (words below 60% confidence are highlighted); the same words are listed
below the image as text, so the information does not depend on seeing the boxes.

## Transcriptions, corrections and their history

A correction is a **new file**: a transcription derived from the text it corrects, with the
corrector as `reviewer`, the time, and a public note. Nothing is overwritten: the scan, the OCR
and every earlier transcription stay in the bundle as history. Work in every build:

```sh
4eve ocr history <edition>                      # every file made from the scan, in derivation order
4eve ocr compare <edition>                      # current text vs. the text it corrects (or the OCR)
4eve ocr compare <edition> --from <artifact> --to <artifact>
4eve ocr correct <edition> --file fixed.txt --note "Restored the diacritics of line 3." --as radu-reviewer
4eve read <edition> --artifact <earlier text>   # any earlier version, verified
```

* Curators and rights reviewers of the collection may correct (`CorrectText`); the edition's rights
  must grant `ocr` or `transform`. The text must be UTF-8 without control characters other than
  line, tab and page breaks, at most 16 MiB, and differ from every file of the edition.
* By default the correction applies to the text opened first (the newest correction, else a
  transcription, else the OCR). A published edition goes back to `approved`; the next signed
  release publishes the correction, and the correction note travels in the edition record.
* **Opened first, searched and cited:** the newest correction. A text that a correction replaced is
  still readable (and says so in the reader, with a link to the current text) but it is not
  searched, quoted by the assistant or used by the knowledge graph.
* **Comparison** is page by page (pages are separated by form feeds) and word by word, with
  character offsets; a page too large to compare word by word (more than 4,000,000 word pairs) is
  reported as changed as a whole. In the web reader the current transcription is shown with the
  differences from the machine OCR marked (removed words struck through, added words underlined,
  both also announced to screen readers), and the full history is listed with who checked each
  version, when, and why.

## Knowledge graph

`4eve graph export` builds the knowledge graph of the active release for an audience: works,
editions, people, institutions, subjects (concepts) and claims. Every edge says how it was made:

| Basis | Made from | Confidence | Reviewed? |
| --- | --- | --- | --- |
| `declared` | a signed catalog record: `edition-of`, `contributor` (with role), `publisher`, `held-by`, `about` (subject), `relation` (with kind) | 1000 | no: correct the record instead |
| `quoted` | a verbatim sentence in a verified file: `states` (edition → claim) | 1000 | no |
| `inferred` | a named, versioned method | the method's own estimate | yes |

Inference methods, each with provenance (the records and quotations it used):

* `folded-name/1` (`same-name`): people, institutions or subjects recorded under spellings that
  fold to the same words (case, accents, comma-below and cedilla, punctuation): 700 for people
  (different people can share a name), 600 when the name parts are in another order, 800 for
  institutions, 900 for subject headings (500 across vocabularies). Names are never merged: a
  person node is a name as recorded.
* `title-mention/1` (`mentions`): the title of another work (two words and eight letters at least)
  found in an edition's permitted text, with the sentence as evidence: 850 for titles of three
  words or more, 650 for two. A mention is not necessarily a citation.
* `numeric-statements/1` (`supports`, `conflicts`): sentences with numbers in editions of
  *different* works that share at least three words and half of their words; the same numbers
  support each other, different numbers (or a negation) conflict. Both sentences are quoted as
  claims. Confidence is the word overlap, at most 900. It never decides which source is right.

The graph uses only editions the audience may list and texts it may `index`, `read` **and**
`machine_process` (the demo's *Letters from the Delta* is listed but never read for the graph);
texts a correction replaced are not used; withdrawals and open rights cases apply at once, without
a new release. Bounds keep inference proportional (statements per text, words shared by many
statements, edges in total); when one is reached `counts.truncated` is set and declared edges are
still complete.

```sh
4eve graph export --collection demo --output graph.json            # JSON, spec/v1/schemas/graph.schema.json
4eve graph export --collection demo --format graphml --output g.graphml   # Gephi, yEd, Cytoscape
4eve graph export --collection demo --format dot --output g.dot          # Graphviz
4eve graph pending --collection demo                               # inferred edges awaiting review
4eve graph review <edge> --reject --reason "Different millers." --as radu-reviewer --collection demo
4eve graph review <edge> --clear --reason "Rejected in error." --as radu-reviewer --collection demo
```

Reviewers (curators and rights reviewers, `ReviewGraph`) confirm or reject inferred edges; every
decision and every reversal is an event in the workspace log. Edge identifiers stay the same across
rebuilds while what they connect stays the same, so decisions persist; a decision whose edge a later
release no longer yields is kept and counted (`orphaned_reviews`), not applied. Exports leave out
rejected edges (`--with-rejected` keeps them, marked). The graph is derived and disposable: it is
built from the release when needed and never published in a bundle. The demo records one author
under two Romanian spellings (comma-below ș and cedilla ş), which the graph links with an inferred,
reviewable `same-name` edge.

### On the node and in the web app

`4eve serve --graph` offers each catalog's graph for the public audience, with the node's
purpose and territory, at `GET /api/v1/catalogs/{catalog}/graph` (OpenAPI `GraphOverview` and
`GraphNeighborhood`):

* without parameters: the counts as built and the most connected people, institutions and
  subjects to start from (`hubs`);
* `?node=<id>`: that node, its edges and the nodes at their other ends, declared edges first,
  then quotations, then inferences (confirmed before unreviewed, the more confident first).
  `limit` (1 to 200, default 100) caps the edges; `omitted` counts the rest.

The node builds the graph off its request threads and keeps it per catalog until the release,
the restrictions in force or a reviewer's decision changes, and for ten minutes at most, so a
grant that starts later is included. Rejected edges are never served. Whatever an answer
contains is checked again against the policy in force at that moment: an edition must still be
listed, a work needs a listed edition, a quotation needs a text that may still be indexed, read
and machine-processed, and a person, institution or subject appears only while a record that may
be shown names it (a link between two spellings rests on no record of its own). A withdrawal, an
open case or an expired grant therefore applies to the next request, before any rebuild, and a
hidden node is answered like an unknown one (`404 NOT_FOUND`). Requests are not logged: the node
records only the route and the status.

The web app shows **Connections** in the navigation, and a **Connections** section on each
edition page, only when the node offers the graph. Readers explore one node at a time; every
connection says how it was made (from the catalog record, quoted from the text, or inferred by a
named method with its confidence and whether a reviewer confirmed it), and **Back** returns to
the previous node. A node started without `--graph` answers `501 FEATURE_UNAVAILABLE`, and a 4eve
built without the `intelligence` feature refuses `--graph` with `FEATURE_UNAVAILABLE`.