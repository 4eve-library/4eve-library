# Changelog

All notable changes. Versions follow Semantic Versioning from 1.0.0; what each part of a version
promises is in `docs/COMPATIBILITY.md`. Format and protocol changes are also recorded in `spec/`.

## 1.0.0 — 2026-12-25

The first stable release: the reference implementation of the 4Eve Library format, its library
node and its apps, published with the specification, the test vectors and the independent recovery
tools. From this version, the interchange format, the trust model, the node API and the CLI change
only as `docs/COMPATIBILITY.md` allows.

### Highlights

* **Read** a library in the browser, the desktop app (Windows, macOS, Linux) or the Android app, in
  English or Romanian, online or offline; every file is checked against the signed release first.
* **Verify and recover** with a separately obtained trusted reference: audit copies, restore exact
  originals from damaged ones, name what is missing and read without the original organization,
  with `4eve` or the independent Python verifier and offline reader.
* **Steward collections**: staged import with review, k-of-n custodian approval, delegated
  publishing, withdrawals, corrections and rights cases applied at once to search, serving and
  exports; custody scrubs and ranked repair; a curator workspace in the browser.
* **Federate**: nodes keep each other's collections as verified mirrors, measure where copies are,
  and freeze a feed on conflicting releases until a person decides.
* **Interoperate**: BagIt, OCFL and PREMIS packages checked by independent validators; imports from
  CSV, MARCXML, Dublin Core, OAI-PMH (saved responses or harvesting), OPDS and IIIF.
* **Optional intelligence**: OCR layers, corrected transcriptions, a knowledge graph and a research
  assistant whose citations are verified; the AI-free build leaves all of it out.

### Distribution and licensing

* Licenses: Apache-2.0 for code, CC BY 4.0 for documentation and the specification's prose, CC0 1.0
  for test vectors and fixtures, declared per path in `REUSE.toml` (ADR-0021).
* Hosted at `github.com/dragoscv/4eve-library`, with workflows that verify every change on Linux
  (x86-64 and ARM64), Windows and macOS, build each release from its tag with `SHA256SUMS` and
  build-provenance attestations, and publish the documentation site with its download page in
  English and Romanian (ADR-0022).
* GitHub Actions was not available to the project's account when 1.0.0 was published (a billing
  lock), so the maintainer built 1.0.0's files from the tag: on Windows 11 (the Windows
  command-line archive and installer, the Android package), in a Debian 12 container (the Linux
  command-line archives, x86-64 and ARM64) and on Ubuntu 24.04 under WSL2 (the Linux desktop
  packages). They are listed in `SHA256SUMS` and have no attestations, and there are no macOS
  builds of 1.0.0; the documentation site is published from the `gh-pages` branch meanwhile.
* The desktop and mobile apps' identifier is `io.github.dragoscv.foureve`; settings saved by
  earlier desktop builds (`invalid.foureve.library`) are not carried over. The Android package is
  signed with the project's release key; desktop installers are not code-signed yet.
* Release archives are named after the update client's platforms (for example
  `4eve-1.0.0-windows-x86_64.zip`, `4eve-1.0.0-linux-aarch64.tar.gz`) and carry `LICENSE`,
  `LICENSES/` and `REUSE.toml`.
* `scripts/set-version.mjs` sets the version in every manifest; the release workflow uses it to
  check the tag. `scripts/release-notes.mjs` writes a release's text from this changelog and its
  files; `site/build.mjs` builds the documentation site and its download pages.
* The dependency inventory check no longer depends on the platform it runs on: platform-specific
  optional packages keep the license recorded where they were installed.

### Fixed

* The node no longer lets one slow request hold up the others: a question to the research
  assistant (seconds in a debug build) kept its catalog locked, so searches, editions and the
  curator workspace of that catalog waited behind it (42 s for one 4 s question under test).
  Requests now take a snapshot of the release they serve; only short workspace queries are
  serialized. Found through intermittent "Loading…" stalls in the browser journeys on a busy
  machine; `a_slow_question_never_holds_up_other_readers` covers it (it fails on the old code).
* A node no longer exits when whoever started it stops reading its output (a parent that closed
  the pipe after reading the address, or `4eve serve | head -1`): printing its start-up report
  used to panic ("failed printing to stdout"), which intermittently left the federation drills'
  followers without a source. Output to a closed pipe is now dropped quietly by every command;
  `a_node_keeps_serving_when_nobody_reads_its_output` covers it, and the test harness now drains
  each node's output and keeps its diagnostics, printing them if a node ends on its own.
* Reloading a collection after a publication is serialized: the curator workspace and the node's
  release watcher could reload the same collection at once, and one search-index build then removed
  the other's file in progress, so the new release was not served at once (`reload_error`).

### Case acknowledgments from partners' signed inventories (ING-10)

* A partner notified by a pinned peer's node id (`4eve case notify <case> --partner ed25519:…`)
  acknowledges on its own: `4eve placement check` enters the acknowledgment in the case once the
  peer's inventory, verified with its pinned key, shows a release this workspace published (same
  sequence and SHA-256) at or after the first release that carries the case's outcome. Older
  inventories and same-numbered releases with other content prove nothing; a notification sent
  while the case had nothing to publish waits for the release of its next outcome. Each
  acknowledgment is entered once, by `-` and marked automatic, with the release and the
  inventory's time; `placement check` lists the cases each peer acknowledged. Notifying a node id
  that is not pinned is refused (`PEER_NOT_FOUND`).
* Curator workspace: the Cases section lists cases awaiting a decision, decided but not closed,
  closed, or all; each case file shows its history in words (English and Romanian), marks the
  automatic steps, and names the partners still to acknowledge. The case-file button names its
  case for screen readers.
* Tests: `cases.rs` unit tests (which release a notification needs; only a release this
  workspace published acknowledges, once), the A05 partition drill (the acknowledgment arrives
  only when the partner holds the release that withdrew the edition), and the browser journey
  J-ACK (a second operator's node mirrors the collection; its signed inventory acknowledges and
  the case file shows every step). The curator journeys' export, media and restore steps wait up
  to a minute, as they write or read a whole release.

### Application updates over HTTPS (SY-10)

* `4eve update check|fetch --repo https://…` reads an update repository from any static web
  server, through a small `tough` transport on the `ureq` client sync already uses: plain HTTP
  only on this machine or with `--allow-http` (`HTTP_NOT_ALLOWED` otherwise, before any contact),
  no redirects, no credentials or queries in the address, bodies streamed to `tough` within its
  size limits, and 403/404/410 reported as missing files. Verification is unchanged: metadata,
  rollback and freeze protection, lengths and hashes as from media.
* Update errors no longer repeat causes that tough's message already contains.
* Tests: `repositories_served_over_http_are_verified_like_local_copies` (check and fetch from a
  web server on this machine, a tampered server refused with nothing written, a redirect not
  followed, plain HTTP to another machine refused, a closed port unavailable), a new installation
  following the root chain 1 → 3 over HTTP, and unit tests for addresses and missing-file
  answers. TLS was checked by hand: example.org connected and answered 404 for the metadata, and
  a self-signed certificate was refused.

### Remaining system states (UX-10)

* Saving an edition for offline use that is interrupted (a dropped connection, a body cut short)
  keeps nothing and says so (`TRANSFER_INTERRUPTED`); a lack of space is refused before anything
  is fetched.
* Stale permissions: a saved copy opened while the library cannot be reached shows when it was
  saved and which release's permissions it carries. Whenever the library is reached again, a
  saved copy is checked against the current release and removed, with an explanation on the
  edition page and in the reader, once keeping it is no longer allowed (expired, disputed, no
  longer granted, no rights record); denials that may be temporary leave it in place.
* Revoked trust: `/api/v1/catalogs/{c}/trust` adds `follow` for a followed copy (state, since,
  the release served, the newest authenticated, the last success; never its sources), and the
  Catalogs page tells readers whether the copy is current or why newer releases are held back:
  paused, conflicting releases, or keys its trusted reference does not list.
* Incompatible versions: a personal-library export or a browser library written by a newer
  version of the app is explained (`IMPORT_NEWER_SCHEMA`, `STORAGE_NEWER_VERSION`), as are other
  import and storage failures; an import is checked in full before anything is written. My
  Library explains when this browser keeps no data (for example a private window).
* Tests: unit tests in `db.test.ts`, the drill
  `readers_of_a_copy_held_back_by_new_keys_are_told_why_until_its_operator_trusts_them`, and
  browser journeys in `library.spec.ts` and `journeys.spec.ts`.

### Repair priorities across nodes (PR-04)

* `4eve placement plan [--collection c]` lists the collections a node holds in the order to
  repair or add copies (product specification §10): no verified copy, then one; the loss after
  any one declared failure-domain value (works, objects, then copies left); missing copies,
  operators, sites and offline copies against the published targets; the oldest verification;
  works and bytes no other collection on the node holds; and the fewest verified copies to
  repair from. Access counts are never an input. Each collection comes with next steps:
  `verify`, `repair`, `reach`, `update`, `add_copy`, `add_independent_copy`, `add_offline_copy`.
* Undeclared failure domains are not treated as one shared domain when ranking (otherwise any
  domain nobody declares would make every collection look one loss away from nothing);
  `placement loss` still groups them, and the reasons say independence is unproven.
* Tests: a unit test proves each criterion outweighs every later one; drill A07 checks the plan
  before and after a provider loss and after a new independent copy; A05 checks uniqueness.

### Copies across nodes in the curator workspace (PR-04, PR-05, UX-09)

* A *Copies* section in the web curator workspace (`serve --admin`): this node's card (or how to
  declare it) and its pinned partner nodes; then every collection the node holds, in the order
  of repairs, with its status against the published copy targets, verified copies, independent
  operators, sites and offline copies against each target, the oldest verification, the worst
  single loss, the reasons, the next steps (with a link to the section that takes them, or the
  command to run on this computer) and a table of its copies with their states. *Check copies
  now* asks every pinned node for its signed inventory and reads four files of each collection
  (or every file); a node that cannot be reached is shown as unknown, not lost. English and
  Romanian, 360 px, axe clean; curators, rights reviewers, operators and auditors.
* `GET /api/v1/admin/placement` and `POST /api/v1/admin/placement/check` (OpenAPI `Placement`,
  closed schemas). A check contacts only the pinned peers' addresses and is audited.
* The JSON of `placement status` and `placement plan` now also carries each reason as a code with
  its values (`findings`) and each next step as `step`, `values` and `command`, so that
  interfaces can say them in their reader's language; the English sentences are unchanged.
  Collections say whether this workspace publishes them (`own`), and offline media name the
  release they hold. The status and the plan come from one look at the copies.
* Tests: `placement_across_nodes_is_read_and_checked_through_the_workspace` (`admin_api.rs`:
  states without contacting anything, a check through the workspace against a real second node,
  a sample and then a full read, an unreachable partner, roles, an unknown option refused, the
  audit log); drill A07 checks the codes against the English text; e2e J-ACK reads the partner's
  copy in full from the browser and shows it as unreachable once it stops; the Romanian 360 px
  journey covers the section.

### Import adapters (ING-02)

* `4eve convert <input> --from csv|marcxml|dc|oai-pmh|opds|iiif --rights <template> --source-name …
  --source-terms … --output <new folder>` turns library metadata into an ordinary import folder
  (`4eve-import.json` plus verified copies of the files it lists), to read and then stage with
  `4eve import`. No workspace is needed and nothing is staged.
* Rights are never inferred: every edition receives the curator's rights template (CSV rows may
  replace its text, never its grants); a record's own rights note is kept in its provenance.
* CSV with a header row (title and language required, contributors by role, dates, subjects,
  identifiers, files, works grouping translations); MARC 21 in MARCXML (titles without ISBD
  punctuation, names in direct order with the inverted form for sorting, relator roles, 041/008
  languages mapped to BCP 47, 264/260 imprints, 6XX subjects with subdivisions, identifiers, 856
  files); Dublin Core; saved OAI-PMH responses with `oai_dc` or MARCXML (deleted records skipped,
  resumption tokens reported).
* OPDS 1 (Atom) and OPDS 2 (JSON) catalog feeds, including the OPDS 2 feeds of 4Eve nodes:
  publications with their roles, subjects, identifiers and summaries (HTML removed); relative
  open acquisition links become files, absolute ones addresses, paths on the source's server,
  purchases, loans, subscriptions and samples only notes; navigation entries are skipped.
* IIIF Presentation 3 and 2 manifests: label in the object's language, metadata pairs, summary,
  `navDate`, provider as the source institution, homepage and manifest address as identifiers.
  The manifest's images are never fetched; `--files` takes a folder of PNG or JPEG scans, one
  per canvas in natural name order, labeled like the canvases. Collections are refused.
* Languages given as common names ("Latin", "Romanian", "Deutsch") are read as their codes.
* `4eve harvest <base URL> [--metadata-prefix] [--set] [--since] [--until] [--max-pages]
  [--pause] --output <folder>` saves the pages of an OAI-PMH `ListRecords` list exactly as
  received, with `harvest.json` (`4eve.harvest/1`: request, fetch times, addresses, SHA-256 of
  each page). HTTPS only (plain HTTP on this machine or with `--allow-http`), no redirects, a
  pause between requests, HTTP 503 `Retry-After` honored, 64 MB per page; a limited or
  interrupted harvest continues with the same command. `4eve convert <harvest folder> --from
  oai-pmh` reads it offline, checks each page's digest and records the harvest as provenance.
  New error codes `HARVEST_UNAVAILABLE` and `HARVEST_REFUSED` (139 in all).
* XML that declares a DTD is refused; inputs up to 64 MB and manifests up to 16 MB; file
  references must stay inside `--files`. New dependencies: `csv` 1.4.0 and `roxmltree` 0.21.3
  (inventory in `docs/DEPENDENCIES.md`).
* Tests: unit tests in `adapters.rs` and `crates/cli/tests/adapters.rs`, where every format is
  converted, staged, reviewed and published and unsafe or incomplete input is refused; a live
  node's OPDS 2 feed converts into catalog records.
* A language given as a word ("English") is no longer taken for a language tag (a five- to
  eight-letter primary subtag is well formed in BCP 47): converted records need a two- or
  three-letter language or a name the converter knows. Record keys no longer carry runs of
  dashes (`https---host` became `https-host`).

### Knowledge graph on the node and in the web app (AI-03)

* `4eve serve --graph` offers each catalog's knowledge graph for the public audience at
  `GET /api/v1/catalogs/{c}/graph`: without parameters, the counts and the most connected people,
  institutions and subjects; with `?node=`, that node's edges (declared, then quoted, then
  inferred; at most `limit`, 1 to 200) and the nodes at their other ends (OpenAPI `GraphOverview`
  and `GraphNeighborhood`; the catalog listing says whether the graph is offered). Unknown or
  repeated parameters and malformed identifiers are refused (`USAGE`); a node started without
  `--graph` answers `501 FEATURE_UNAVAILABLE`, and a build without the `intelligence` feature
  refuses the flag.
* The node keeps each catalog's graph in memory. It builds graphs off the request threads, one at
  a time, again when the release, the restrictions or a review decision changes, and at least every
  ten minutes. Every node and edge in an answer is checked again against the policy in force, so a
  withdrawal, an open case or an expired grant applies to the next request; names and subjects
  appear only while a record that may be shown names them, and hidden nodes answer like unknown
  ones. Requests are not logged.
* Web app: a **Connections** page (in the navigation only when the node offers the graph) starts
  from the most connected names and subjects, and each edition page has a **Connections**
  section. Readers explore one node at a time, see how each connection was made (catalog record,
  quotation, or a named method with its confidence and review state) and go **Back**; focus moves
  to the new heading only after the reader's own step. English and Romanian; axe clean.
* Tests: `the_node_serves_the_public_graph_and_applies_reviews_and_withdrawals_at_once`
  (`intelligence.rs`); `e2e/connections.spec.ts` (an edition's connections, the inferred link
  between the demo author's two spellings, focus, Romanian, a node without the graph); contract
  checks of every hub, edition and work neighborhood and of the problem responses
  (`contracts.spec.ts`); the Connections page in the axe matrix (`a11y.spec.ts`).

### M5 Mobile app

* `apps/mobile` (AR-06): Expo SDK 58 and React Native 0.88.2 with their own npm lockfile (outside
  the pnpm workspace: React Native needs its exact React version). It connects to a node (`https://`
  anywhere, plain `http://` only to this device, also enforced by Android's network security
  configuration), lists collections, searches, reads text editions after their SHA-256 matches the
  signed release, keeps a chosen subset on the device (only files the rights allow offline, checked
  when saved and again when read), opens saved editions with the library unreachable, and removes
  editions the library has withdrawn when it checks with the library. English and Romanian from the
  shared catalog; only the Internet permission; app data excluded from device backups.
* Tests: unit tests with Node's test runner (addresses, CLDR plurals, UTF-8, checksums, the node client,
  the shelf of saved editions) and journeys through the real app on an Android emulator (adb, UI
  Automator; 20 checks; never a physical device), run by `scripts/verify.mjs`.
* `sbom/4eve-mobile.cdx.json` and a mobile section in `docs/DEPENDENCIES.md` from its lockfile.

### M5 Desktop app

* `apps/desktop` (AR-05, ADR-0019): a Tauri 2 app, a Cargo workspace of its own. The launcher
  opens a curator workspace, a restored copy, or any copy with a trusted reference chosen from
  this computer or removable media; "Check a copy" reads every file with `4eve verify` and refuses
  to open a copy that is not valid. Each library opens in its own window, served by the shipped
  `4eve` node on loopback with the shared web interface; the port is kept per library so saved
  books and notes stay with it. Library windows get no access to the app's commands (granted to
  the launcher window only) and open other sites in the system browser. Recent libraries and the
  language (English by default, Romanian) stay on this computer.
* Help preserve collections (J-PRESERVE), opt-in: a folder of verified copies (an ordinary
  workspace with a `volunteer` operator identity; curators' workspaces are refused), collections
  added with their trusted reference from a folder or an `https://` bundle view, a storage limit
  per collection and a data limit per update, automatic updates every 6 or 24 hours only while
  the app is open and outside chosen quiet hours, check (damaged files set aside and fetched
  again), pause, resume and stop (deleting the copy or keeping its files). Nothing is served to
  other computers.
* `4eve serve --stop-with-stdin`: a node run as a child stops when its parent ends, however it
  ends (the desktop app uses it, so a crash or a forced stop leaves no node running).
* Tests: Rust tests against the real CLI (library inspection and checks, node lifecycle including
  a node outliving its app, the volunteer lifecycle) and WebDriver journeys through the real window
  (40 checks, axe, 360 px in English and Romanian) on Windows 11 and Ubuntu 24.04 (WSL2, Xvfb);
  `scripts/verify.mjs` runs them and says why when a machine cannot. An NSIS installer is built with
  the Tauri CLI; the same journeys pass against the app unpacked from it (`FOUR_EVE_DESKTOP_APP`).
* `sbom/4eve-desktop.cdx.json` and a desktop section in `docs/DEPENDENCIES.md` from the desktop
  lockfile (five MPL-2.0 crates from Tauri's HTML tooling are listed for review).
### M6 Intelligence (optional)

* OCR (AI-01; ADR-0018, `docs/INTELLIGENCE.md`): `4eve ocr prepare` adds recognized text and an
  OCR layer to a copy of an import directory, from a local Tesseract binary or any engine's hOCR,
  only where the edition's rights grant `ocr` or `transform`. The layer format
  (`application/vnd.4eve.ocr-layer+json`, `spec/v1/schemas/ocr-layer.schema.json`) keeps word
  boxes, per-word confidence, lines, paragraphs, languages and the engine; both files derive from
  the retained scan and are attributed to the engine. The importer validates layers
  (`IMPORT_INVALID` for boxes outside the page, control characters, out-of-range confidence).
  The demo's mill register has a simulated layer computed from its generated scan.
* Corrected transcriptions, in every build: `4eve ocr correct` adds a transcription derived from
  the text it corrects (corrector, time, public note; `CorrectText` capability; `ocr`/`transform`
  grant; the edition returns to `approved`), `ocr history` lists every file made from the scan in
  derivation order, `read --artifact` reads any earlier version. A text a correction replaced stays
  readable but is no longer searched, cited by the assistant or opened first. The demo corrects
  the mill transcription once.
* Page comparison (ING-12): `four_eve_core::textdiff` compares texts page by page (form feeds) and
  word by word with character offsets; `4eve ocr compare`.
* Web reader: a scan opens beside its current transcription (differences from the machine OCR
  marked, also for screen readers) and the machine OCR; recognized words can be drawn over the
  scan from the OCR layer, uncertain words are listed as text, and the full correction history is
  shown with who checked each version and when. Opening a replaced text says so and links the
  current one. File cards show how each file was made and whether it was replaced.
* Knowledge graph (AI-03): `4eve graph export` (JSON `4eve.graph/1` with a published schema,
  GraphML, DOT) for an audience: works, editions, people, institutions, subjects and claims;
  declared edges from signed records, quoted claims, and inferred edges (`folded-name/1`,
  `title-mention/1`, `numeric-statements/1`) with provenance and confidence; only listable
  editions and texts the audience may index, read and machine-process; withdrawals at once.
  `graph pending` and `graph review --confirm|--reject|--clear` (`ReviewGraph`, workspace schema
  migration 14, events); exports leave out rejected edges. The demo records one author under two
  Romanian spellings, linked by an inferred edge.
* The AI-free build reports `FEATURE_UNAVAILABLE` for `ocr prepare` and `graph`; corrections,
  history and comparison work without the feature.
* Research assistant (AI-02, AI-04; ADR-0017, `docs/INTELLIGENCE.md`): a new optional crate,
  `four_eve_intelligence`, behind the CLI's default `intelligence` feature. Citable passages
  (120 words, paragraph and page aware, character offsets, SHA-256), an `Embedder` interface
  with a local lexical hashing model (`4eve-hashing-ngram-v1`, honestly labeled: no model files,
  no synonyms), a disposable passage index per release and audience versioned by model,
  dimensions, preprocessing and release, and hybrid retrieval (BM25 + vectors, reciprocal rank
  fusion).
* Answers are verbatim quotations with exact citations (edition, file, passage, page,
  character offsets, locator), or an abstention (`NO_EVIDENCE`, `INSUFFICIENT_EVIDENCE`,
  `CITATIONS_UNVERIFIED`). Permissions are checked when the index is built, before retrieval
  and before output: display, `index`, `read` and `machine_process` for the audience, live
  withdrawals and case restrictions, source selection. Every quotation is checked against the
  release's verified file before it is shown. Disagreeing editions are both quoted and flagged;
  uncorrected OCR is flagged and a checked text preferred; instructions inside books are only
  quoted and flagged. Restricted and unknown subjects abstain identically.
* `4eve semantic build|status|evaluate` and `4eve ask`; `serve --assistant` with
  `POST /api/v1/catalogs/{catalog}/ask` (questions never logged, answers `no-store`, strict input,
  new codes `QUESTION_INVALID` and `FEATURE_UNAVAILABLE`, 137 codes); OpenAPI schemas `AskRequest`
  and `Answer`; the catalog listing says whether the assistant is offered. The demo builds the
  passage index.
* Web: an **Ask** page in English and Romanian, shown only where the node offers it, with
  quotations in their language, sources, exact locators, flags and a **Read in context** link
  that opens the reader at the quotation (handed over in session storage, never in the URL).
* Demo fixture: `machine_process` is granted for the public demo texts except *Letters from the
  Delta* (lending only) and, for the reading-room copy, only to the institution's audience.
* AI-free release test (AI-05): `scripts/ai-free.mjs` checks that the CLI built without default
  features has no intelligence crate and passes its whole test suite (`tests/ai_free.rs`); it is
  part of `scripts/verify.mjs`.
* Tests: unit tests for embeddings, passages, sentences, citation validation, contradictions,
  quoted instructions and OCR preference; `crates/cli/tests/intelligence.rs` (permitted-only
  index, contradictory sources, source selection, identical abstentions for restricted,
  non-machine-processable and unknown subjects, quoted instructions, the reading-room audience,
  withdrawal applied at once, stale index refused, evaluator at 100%, a tampered index whose
  quotations are withheld); `node_api.rs` (opt-in, validation, permissions); browser journey,
  axe and closed-contract checks of the answers.

### Scale fixes found by the 1,000- and 100,000-record benchmarks

* `release create` held every record of a release three times besides the segment bytes (the
  items read from the workspace, the records built from them and the catalog built from those):
  items are now read one at a time and their records moved into the catalog the segments are
  written from, and a first release stores only which items to mark rather than a copy of each
  edition. Peak memory at 100,000 metadata records fell from 2,300 MB to 880 MB, with the same
  release bytes (the same digest on copies of one workspace; test vectors unchanged).
  `scripts/bench/release_memory.py` measures it (docs/BENCHMARKS.md, "Release memory"); a test
  checks that editions keep the release they were first published in.
* Import compared each new edition with every stored one (JSON-parsing the whole collection per
  edition): now one match index per import, kept current as editions are added; a 100,000-item
  import is linear.
* Looking up one item (`review`, `withdraw`, `correct`) loaded and parsed every item of the
  collection: now a single indexed query, with a new index on `items(edition_id)` (schema
  migration 13).
* Imports are staged in one database transaction (complete or not at all) and each review
  decision is one transaction (item, decision, custody record and audit event together); a
  batch of decisions takes the workspace lease once.
* The benchmark harness always stops the node it starts, also when a request fails.
* Releases looked up each edition's rights and files by scanning the whole catalog (quadratic):
  the catalog now indexes rights by target and files by edition, kept current as records are added.
* `release create` compared every listed edition with every record to trim relations (quadratic)
  and committed two database updates per item separately: now one pass and one transaction
  (100,000 records: 623.8 s → 13.2 s; 1,000 records with files: 13.2 s → 5.5 s).
* `scripts/ai-free.mjs` also runs clippy on the build without the optional features (it found an
  import used only by feature-gated tests).
* Search evaluated the display permission of every edition on each request to hide what is
  restricted now (about 190 ms per request at 100,000 records): the node now computes the
  undated part once per release and re-evaluates only dated grants and restrictions recorded
  since; hits and their explanations are built only for the page returned. Warm search at
  100,000 records: p95 234 ms → 51 ms (`docs/BENCHMARKS.md`).
* A release of records without any files no longer fails while pruning the public bundle's
  objects (regression test in `curation.rs`).
* `scripts/bench/run.py --search-only` re-measures search on an existing export, with per-query
  medians; pilot results are in `docs/BENCHMARKS.md`.
### M7 Operational readiness (groundwork)

* `4eve capacity` (SC-01): the operator guide's capacity model as a calculator with stated
  assumptions, committed versus volunteer capacity and cost lines; reproduces the
  specification's example (500 TB, factor 3.2, 1.6 PB, 2 PB, 66 days).
* Dependency inventory (SEC-07, DOC-01): `scripts/sbom.mjs` writes a CycloneDX 1.5 SBOM
  (`sbom/4eve-library.cdx.json`) and `docs/DEPENDENCIES.md` from the lockfiles, flags licenses
  that need attention, and `--check` fails on drift (part of `scripts/verify.mjs`). The web build
  now ships the Source Serif 4 font's OFL license text next to the fonts.
* Releases: `scripts/release.mjs` (archive, SHA256SUMS, notes, SBOM, optional TUF publication),
  `docs/RELEASE-CHECKLIST.md`, `docs/COMPATIBILITY.md` (proposed versioning and deprecation
  windows), `docs/BUILD.md`; Cargo profile `reproducible` (fat LTO, one codegen unit): two clean
  Linux builds were identical. `.github/workflows/verify.yml` is prepared (no repository yet).

### M5 Portability (in progress)

* Independent restore and extract (PB-01, FMT-05): the Python recovery tool gains `restore`
  (INTERCHANGE §9 from the specification: pooled signatures, equivocation and rollback refused,
  first valid copy per item, staging, re-read, whole-bundle verification, salvage on request)
  and `extract` (verified, included files plus `catalog.json`/`catalog.csv` for other
  systems). Both restorers publish byte-identical bundles on the recovery fixture and agree on
  every public vector (`conformance.rs`). Both now refuse, before writing anything, a release
  that still contains a withdrawn item or an object without an offline grant.
* Archival adapters (ADR-0016, `spec/v1/ARCHIVAL.md`): `4eve package bagit` (BagIt 1.0 with
  SHA-256/SHA-512 manifests and a PREMIS tag file), `package ocfl` (OCFL 1.1, one version per
  release, layout extension 0003), `package premis` (PREMIS 3.0), `package checkout`; `4eve
  import` validates a BagIt bag completely before staging its payload. Error codes
  `BAG_INVALID`, `OCFL_INVALID` (135). Independent validation: `tools/interop/check.py`.
* Deployment (AR-07, SEC-07): `deploy/docker` (multi-stage image, non-root, read-only root,
  health check; ARM64 by cross-compilation), Compose file, `deploy/systemd` (sandboxed unit and
  configuration template without secrets). `4eve probe [--ready]` checks a node without curl.
  `serve --host-name` admits a reverse proxy's public name or a published port; browser writes
  are accepted from `http` or `https` origins of the node's own names (searches through an HTTPS
  proxy were refused before).
* Offline build kit (AR-10): `scripts/offline-kit.mjs --output|--check` vendors every crate,
  fetches every JavaScript package for Windows, Linux and macOS with pnpm's metadata and pnpm
  itself, records SHA256SUMS, and checks a kit by building from a scratch copy with fresh caches.
* Evidence on Linux and in containers (CLI-04, A14): `scripts/exercises/readme-posix.sh`,
  `restore-exercise.sh` and `https-proxy.mjs`; the platform test matrix in docs/STATUS.md.

### M4 Federation

* Followed collections (ADR-0015, `spec/v1/SYNC.md` v1; SY-02, SY-04, SY-05, SY-06): `4eve follow
  add|list|show|sync|pause|resume|trust|resolve|remove` keep verified mirrors of other collections
  under `mirrors/<name>/`, served like the node's own. A transport-neutral engine
  (`four_eve_core::sync`) authenticates the newest release with the follower's own reference,
  applies its withdrawals first (pending restrictions the node enforces at once, bytes removed),
  fetches only the missing closure into a stage (space reservation, single-range resume, bounded
  parallelism, limited retries across sources, per-run budget `--max-bytes`, per-feed quota
  `--quota-bytes`), keeps chain-verified history, and switches by renaming the release directory
  into place. Conflicting authenticated releases freeze that feed alone with evidence; a person
  resolves with `--accept <sha256>` and/or `--trust <reference>`; releases signed by unlisted keys
  wait in `needs_trust`. Storage migration 11 (`feeds`, `feed_sources`).
* Bundle view (`4eve serve --share`, `spec/openapi/sync-v1.json`): `/bundle/v1`, `head`, `files`
  with ranges and digests, and `inventory`; only what an export contains, never custody-only
  bytes, bytes failing fixity, or withdrawn or disputed items. The HTTPS source uses rustls via
  `ureq`, never follows redirects and refuses plain HTTP beyond loopback without `--allow-http`.
  `serve --follow-interval` syncs on a schedule; a running node picks up releases switched by
  another process or made with the CLI without a restart.
* Node identity and placement (PR-01, PR-02, PR-03, PR-05, DM-05): `4eve node init|show|card|inventory`
  (Ed25519 node key, operator, nine declarable failure domains, signed cards and contact lists,
  schemas `node-card` and `contact-list`), `4eve peer add|list|remove` (cards pinned out of band),
  `4eve placement check|status|loss` (signed inventories, sampled or full reads, copy states
  reported/sampled/fully verified/witnessed/expired/inaccessible/corrupt/stale, status against
  the published policy, correlated loss per declared domain). Full reads are recorded at
  publication, full audits and complete syncs; `4eve audit --collection <mirror>` quarantines
  damaged mirror files for the next sync. Storage migration 12. Health adds `placement` and
  `sync` aggregates (counts only); the Preserve page shows copy-target risks.
* Error codes: `SOURCE_UNREACHABLE`, `SOURCE_WITHHELD`, `SOURCE_STALE`, `SOURCE_INVALID`,
  `FEED_NOT_FOUND`, `FEED_EXISTS`, `FEED_FROZEN`, `FEED_TRUST_REQUIRED`, `HTTP_NOT_ALLOWED`,
  `SHARING_DISABLED`, `NODE_NOT_INITIALIZED`, `PEER_NOT_FOUND`, `CARD_INVALID`, `INVENTORY_INVALID`
  (133 in total). Capabilities `ManageFeeds` and `ManageNodes` (operators).
* Evidence: `crates/cli/tests/federation.rs` drills with JSON-lines logs in `target/drills/`:
  A05 (90-day partition: restrictions before new content, downstream never receives a withdrawn
  item), A06 (equivocation: one feed frozen with evidence, the unrelated feed continues, a person
  resolves; pause and quota), A07 (a provider hosting two nodes: predicted and actual correlated
  loss, damage detected by a full read and repaired), A15 (an institution disappears: reading,
  two verifiers and a successor collection continue elsewhere); closed validation of the live
  bundle view and health aggregates (`contracts.spec.ts`) and of emitted cards, contact lists and
  inventories; seven threat-model rows; RECOVERY.md §9; OPERATOR.md federation and placement.
* Sync dry runs and the spec's command family (CLI-03): `4eve follow sync --dry-run` and
  `4eve sync [--collection <name>] [--peer <node>] [--dry-run]` authenticate and report the newest
  release, its withdrawals, the objects a run would remove and the files and bytes it would fetch,
  changing nothing; `--peer` uses only that pinned peer's bundle view. Every sync report carries
  `pending_files`/`pending_bytes` (the transfer queue left after the run).

### M3 Stewardship

* Preserve, Catalogs and Restore (UX-08; PR-02, PR-03, PR-05, SEC-05):
  * Offline copies: every complete export is registered with a label (`4eve export --label`,
    default the folder name), its release and a due date from the collection's offline
    window. `4eve custody media list|verify|lost`. States: current, overdue, unknown
    (unreachable; never lost), damaged (missing or altered files, or an older release than
    the one written) and lost (a determination with a reason code by a curator of the
    collection or an operator, reversed by a verified read). Storage migration 10 (`media`).
  * Public: a Catalogs and trust page (`/catalogs/`) and `GET /api/v1/catalogs/{c}/trust`
    (authentication, trusted keys and threshold, reference fingerprint, pinned release,
    succession rules, published policy); the Preserve page adds offline copies (counts and
    the next due date) and failure risks grouped by node storage, removable media and
    administration; `/api/v1/health` adds `custody.offline`. No paths or labels in public
    answers.
  * Curator workspace: offline copies in the Custody section (verify; record as lost, a
    critical action) and a Restore section that rebuilds a verified bundle step by step
    (trusted reference and fingerprint, full read of each copy, restore with optional
    salvage, commands to check and serve the result). Six more admin routes (39 in
    `spec/openapi/admin-v1.json`); `ExportReport` is now `RestoreReport`.
  * Evidence: `policy.rs` › `offline_copies_fall_due_by_policy_and_an_unreachable_medium_is_unknown_not_lost`;
    media, restore and public trust assertions in `admin_api.rs`; e2e Catalogs and Preserve
    tests, J-STEWARD media verification and a full restore through the wizard, closed
    contract validation of the new answers, axe and layout checks on the Catalogs page;
    three threat-model rows.
* Web curator workspace (ADR-0014, UX-09, SEC-03): `4eve serve --admin` adds
  `/api/v1/admin` (20 routes, contract `spec/openapi/admin-v1.json`) and the `/curate/` page
  in English and Romanian.
  * Sections: overview; review queue (stage a folder from this machine, findings, approve,
    hold or reject with a reason, withdraw); release preview (editions added, changed and
    removed against the latest release; publish, proposal or delegated) and publication;
    proposals (read, sign, discard); rights cases (read, decide); custody and repair; audit
    log. Consequences are stated before every lasting action; data in captioned tables.
  * Security: answers only loopback peers (also with `--allow-remote`) and refuses proxy
    headers; sign-in with one-time codes from `4eve admin code --as <identity>` (no
    passwords; 80-bit, 10 minutes, spent on first presentation, stored as digests, 10 wrong
    codes per minute); `HttpOnly`, `SameSite=Strict` session cookie scoped to the API (30
    minutes idle, 8 hours); anti-forgery header on writes; a fresh code for publishing,
    signing or discarding proposals, deciding cases and withdrawals
    (`--admin-confirm-window`, default 300 s); `admin.request` audit events.
    `4eve admin sessions` and `4eve admin end` (which also withdraws unused codes).
  * Every route calls the storage function behind the matching CLI command; a release
    published through the workspace is authenticated and served at once.
  * Storage: migration 8 (codes and sessions), `release::preview_release`. Error codes
    `ADMIN_DISABLED`, `ADMIN_LOOPBACK_ONLY`, `ADMIN_SIGN_IN_REQUIRED`, `ADMIN_CODE_INVALID`,
    `ADMIN_SESSION_EXPIRED`, `ADMIN_CONFIRMATION_REQUIRED`, `ADMIN_REQUEST_FORGERY`,
    `ADMIN_RATE_LIMITED`.
  * Evidence: `crates/cli/tests/admin_api.rs` (2 tests), storage and guard unit tests,
    e2e `curate.spec.ts` (J-CURATE journey with closed contract validation and axe, Romanian
    at 360 px, disabled node); four threat-model rows.
* Collection policy (PR-01, UX-09): `4eve collection policy` and the web Policy section edit a
  draft of separation of duties, description, languages, succession rules and preservation
  targets (standard and priority pilot classes; impossible targets refused, weaker ones
  noted). A draft takes effect only when a release signed under the collection's rule
  publishes it; delegates never publish one (`DELEGATION_SCOPE_EXCEEDED`). Every release
  carries `policies/public/collection-policy.json` (schema `collection-policy`). Custody
  status and scrubs default to the strictest published online verification window.
  `4eve release preview` shows editions added, changed and removed and policy changes.
* Parallel comparison and reversible grouping (ING-06): `4eve review compare` and the web
  comparison dialog show an edition beside its likely matches field by field, telling exact
  bytes apart from shared identifiers and titles; `review group/ungroup` list it under
  another work and back, keeping both descriptions.
* Web curator workspace: Keys (custodians, retired and revoked keys, delegations; handoff as
  key rotation, custodian and threshold changes, revocation, delegation, all confirmed with a
  fresh code) and Export (verified copy of the release, trusted reference with fingerprint)
  sections; 13 more admin routes (33 in `spec/openapi/admin-v1.json`); every admin answer in
  the browser journeys is validated against the closed contract.
* CLI: commands run on a thread with a 16 MB stack, so the command tree no longer overflows
  the 1 MB main-thread stack of Windows in unoptimized builds.
* Evidence: `crates/cli/tests/policy.rs`, `curation.rs` (grouping), a third `admin_api.rs`
  test, e2e `curate.spec.ts` J-STEWARD and Romanian checks of the new sections.
* Web: the curator workspace keeps its current view while data reloads after an action.
* Signed application updates (ADR-0013, new crate `crates/update` on awslabs `tough`): a
  standard TUF 1.0 repository with update keys separate from collection keys.
  * Publisher (`4eve dist`): `keygen` (PKCS#8 secret and a shareable `4eve.update-key/1`
    file), `init` and `sign-root` (k-of-n root ceremony, one holder at a time), `publish`
    (immutable versions per channel and platform, recommendation, staged rollout
    percentage), `promote` (the trusted rollback procedure), `retract` (withdraw a defective
    or compromised build), `refresh` (timestamp-only renewal, or every role after a
    rotation), `rotate` (root version N+1 drafted in `root-draft/` and signed by a threshold
    of the current and the next root keys) and `status`. Writes are ordered so that an
    interrupted publication never damages what clients use.
  * Installation (`4eve update check|fetch`): metadata verified from a separately shipped
    root, starting from the newest root the installation verified before (a mirror hiding
    newer roots cannot hold it on retired keys); rollback and freeze protection; artifacts
    written only after their length and hashes match; downgrades only when recommended or
    with `--allow-downgrade`; `--allow-expired` for long-offline sites; directories and
    `file://` media as the offline installation path.
  * Error codes `UPDATE_VERIFICATION_FAILED`, `UPDATE_EXPIRED`, `UPDATE_ROLLBACK`,
    `UPDATE_UNAVAILABLE`, `UPDATE_NOT_FOUND`, `UPDATE_NOT_IN_ROLLOUT`,
    `UPDATE_DOWNGRADE_REFUSED`, `UPDATE_ROOT_INCOMPLETE`. Schemas `update-key` and
    `update-target` (the `x-4eve` target metadata), checked against real CLI output.
  * Evidence: `crates/cli/tests/updates.rs` (3 scenarios) and unit tests; operator procedure,
    failed-update runbook and five threat-model rows.
* CLI: `--version` arguments of `dist publish|promote|retract` and `update fetch` no longer
  collide with the program's version flag; a unit test now checks every command definition.
* Multi-party authority (`crates/storage/src/proposals.rs`): per-collection signing
  thresholds (`collection create --threshold`). With a threshold above 1, `release create`
  opens a **proposal** holding the exact bytes to sign; custodians sign it locally
  (`proposal sign`) or on their own devices (`proposal export`, `4eve sign`,
  `proposal attach`); it is published only when the rule is met and after a byte-exact
  rebuild (`PROPOSAL_STALE` otherwise). `proposal list|show|discard`.
* External custodians: `identity export` (public part only) and `identity import --role`
  register a custodian whose secret key never enters the workspace.
* Custodian changes: `collection custodians --add/--remove/--threshold` through a transition
  release signed under the current and the next rule and by every incoming custodian;
  `collection handoff` is now this change and works under thresholds; `collection revoke`
  proposes the fresh release under the remaining authority, marks open release proposals
  stale and reports delegations that need renewal.
* Delegated routine publishing: `collection delegate|undelegate|delegations`; a `publisher`
  identity signs routine releases alone within a bounded period (at most 366 days) under a
  delegation that the custodians signed; revocation lists the delegate key as revoked and,
  when the active release is the delegate's, proposes a fresh custodian release.
* Protocol (`spec/v1/TRUST.md` §2, §6.4): trust-anchor key roles (`release` counts toward the
  threshold; `delegate` never does); delegation documents (`4eve.delegation/1`) carried in
  `releases/<n>/delegation/` and authenticated by `threshold` custodian signatures in the new
  context `4eve/delegation-signature/v1`; restore carries them. Both verifiers implement it;
  9 new public vectors (threshold 2-of-3 met and not met, delegate key not a custodian, valid
  delegated release, delegation under threshold, replayed signature context, expired, out of
  scope, revoked delegate). New error codes `DELEGATION_INVALID`, `DELEGATION_EXPIRED`,
  `DELEGATION_SCOPE_EXCEEDED`, `DELEGATION_REVOKED`, `PROPOSAL_NOT_FOUND`, `PROPOSAL_STALE`.
* Contracts: schemas for delegations, exported proposals and public identities; signatures
  accept both contexts; `packages/contracts/scripts/emitted.mjs` validates the documents the
  CLI emits against the closed schemas.
* Repair: signatures and delegations (which no manifest digest covers) are recorded with
  their digests when a release is published and restored by `repair run` from another copy
  or from that record (`state/authentication/`).
* Rights cases (`4eve case open|list|show|decide|appeal|notify|ack|close|redact`): reader report
  files with tracking tokens, interim restrictions, reasoned decisions with public reasons,
  one review decided by a different reviewer (the only way to reinstate a withdrawal),
  partner notifications and acknowledgments, erasure of private case data;
  `4eve rights expiring`; `4eve collection reviewers`.
* Fix: withdrawals stayed visible in node and CLI search, and `4eve export` copied withdrawn
  bytes, until the next release. Withdrawals and interim restrictions now apply at once to
  search, listings, content and feeds; exports are refused (`RESTRICTIONS_UNPUBLISHED`) until
  a release publishes them; the edition endpoint answers `410 WITHDRAWN` / `403 RIGHTS_DISPUTED`.
* Node: `POST /api/v1/case-status` (token in the body; outcomes and public reasons only).
* Web: structured reports from the edition page, "Your reports" in My Library with status and
  review requests; saved copies of withdrawn editions are removed (notes kept).

* Capability matrix enforced in one place (`crates/storage/src/access.rs`): staging,
  corrections, editorial selections and releases are scoped to the collection's curators;
  review to its assigned reviewers; withdrawals to its curators or reviewers; new `operator`
  role for custody repair. `4eve identity capabilities` prints the matrix;
  `collection create --reviewer` assigns reviewers.
* Custody: `4eve custody status` (verification age, due and damaged copies, quarantine,
  last scrub and repair) and `4eve custody scrub` (least recently verified first, object
  and byte budgets). Vault rows record the last check result separately from verification
  age.
* Repair: `4eve repair plan` (ranked, read-only) and `4eve repair run` (space reserved for
  all writes, verified copies, damaged bytes quarantined as evidence, re-read, audit event;
  `CUSTODY_UNREPAIRABLE` with `--source` fallback; withdrawn-only copies skipped unless
  `--include-withdrawn`).
* Continuity: `4eve collection handoff` (co-signed transition release; outgoing key retired
  with `valid_until`), `4eve collection revoke` (by a different curator, with a fresh
  release) and `4eve collection succeed` (new collection linked by `successor_of`; every
  item back to review; withdrawals kept).
* Protocol: history below the active release authenticates through the predecessor chain
  (both verifiers and the restorer); new vectors `valid-history-signed-by-revoked-key` and
  `invalid-history-forged-by-revoked-key` (31 vectors).
* Exclusive workspace lease for writers (`WORKSPACE_BUSY`), SQLite busy timeout, and
  retrying renames for transient Windows `Access is denied` during atomic publication.
* Fix (both verifiers and the restorer): the `min_sequence` rollback floor applies to the
  active release only; history below it still authenticates by signature. Restore refuses
  sources whose newest release is below the floor. New public vector
  `valid-history-below-floor`.
* Node: `/api/v1/health` adds readiness, aggregate custody metrics and free space
  (withheld when reachable beyond loopback); new `/api/v1/ready` probe.
* Web: Preserve page shows custody verification age and repair backlog; "Saved offline" is
  announced only when the app itself can start offline.
* Docs: CURATOR, RECOVERY, SUCCESSION, RIGHTS, GOVERNANCE, THREAT-MODEL, ARCHITECTURE,
  PRODUCT, SECURITY, CONTRIBUTING, CODE_OF_CONDUCT.
* New stable codes: `CUSTODY_UNREPAIRABLE`, `SUCCESSION_REVIEW_REQUIRED`, `WORKSPACE_BUSY`.

### M2 Reader and node API

* Static PWA reader (search, editions, reader for text, EPUB, PDF and scans, compare,
  My Library, settings, preserve, about) in English and Romanian with a pseudo-locale.
* Node API with OpenAPI 3.1 contract, RFC 9457 problems, cursor pagination, conditional and
  range requests; editorial selections in releases.
* Published JSON Schemas and contract checks with generated TypeScript types.

### M1 Core and recovery

* Bundle format v1, strict JSON, Ed25519 signatures, trust references, verification,
  staged restore from damaged copies with salvage, independent Python verifier, public test
  vectors, search index, rights evaluation, workspace with import, review and release.

### M0 Foundation

* Repository layout, toolchain, requirements traceability, decision records, fixtures.
