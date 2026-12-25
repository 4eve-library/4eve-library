# Architecture

4Eve Library is a set of small, independently replaceable parts around one durable artifact:
the **signed, self-describing bundle** (`spec/v1/FORMAT.md`). Everything else (databases,
indexes, the web app, the node) can be rebuilt from bundles plus a separately obtained trust
reference. Decisions are recorded in `docs/DECISIONS/`.

## Components

```mermaid
flowchart TB
  subgraph Rust workspace
    core[four_eve_core<br/>format, strict JSON, digests,<br/>signatures, verify, restore, sync engine]
    policy[four_eve_policy<br/>rights evaluation]
    storage[four_eve_storage<br/>workspace, identities, import,<br/>review, release, custody, succession,<br/>feeds, placement]
    catalog[four_eve_catalog<br/>SQLite FTS5 search, citations]
    cli[four_eve_cli: 4eve<br/>commands, local HTTP node,<br/>bundle view, HTTPS sources]
    update[four_eve_update<br/>TUF application updates<br/>via tough]
    intel[four_eve_intelligence<br/>optional: OCR, knowledge graph,<br/>passages, embeddings,<br/>hybrid retrieval, assistant]
  end
  web[apps/web<br/>Next.js static PWA]
  desktop[apps/desktop<br/>Tauri 2: launcher, one window<br/>per library, volunteer mode]
  mobile[apps/mobile<br/>Expo, React Native:<br/>reading, saved subsets]
  py[tools/recovery<br/>independent Python verifier + reader.html]
  contracts[packages/contracts<br/>JSON Schemas, OpenAPI checks, TS types]
  i18n[packages/i18n<br/>en, ro, pseudo]
  core --> policy --> storage --> cli
  core --> catalog --> cli
  update --> cli
  catalog --> intel -. optional feature .-> cli
  cli -- serves --> web
  desktop -- runs and shows --> cli
  i18n --> desktop
  mobile -- public API --> cli
  i18n --> mobile
  contracts -. types .-> mobile
  contracts -. validates .-> cli
  contracts -. types .-> web
  i18n --> web
  py -. same spec, no shared code .-> core
```

| Part | Responsibility | Can be removed without losing data? |
| --- | --- | --- |
| Bundle (`collections/<slug>/`, exports) | Authoritative published releases, original bytes | No: this is what is preserved |
| Vault (`vault/`) | Custody copies of every approved file, including restricted ones | No (custody-only material exists nowhere else) |
| Workspace database (`state/node.sqlite`) | Workflow state: items, decisions, events, tombstones, verification ages | Published state survives in bundles; workflow history does not |
| Search index (`local/index`) | Disposable FTS5 index per bundle | Yes (rebuilt from the bundle) |
| Passage index (`local/semantic/<audience>`) | Optional research assistant: permitted passages and their vectors for one release and audience | Yes (`4eve semantic build`); the whole feature can be left out of the build |
| Knowledge graph (in memory on a node started with `--graph`; files from `4eve graph export`) | Optional connections between works, editions, names, subjects and quoted statements of one release, for one audience | Yes (rebuilt from the release); reviewers' decisions on inferred edges live in the workspace database (`graph_reviews`) |
| Web app | Reader interface and (with `serve --admin`) the curator workspace, served by the node | Yes (`recovery/reader.html` and the CLI remain) |
| Curator sessions (`admin_codes`, `admin_sessions` in the workspace database) | One-time codes and browser sessions of the curator workspace, stored as digests | Yes (curators sign in again) |
| Offline media register (`media` in the workspace database) | Where each verified export was written, its release, label, last full read and state | The copies are unaffected; their schedule is lost until they are exported again or re-registered |
| Mirrors (`mirrors/<name>/`) | Verified bundles of followed collections, kept current by sync | Yes (followed again from any source); they are copies, not originals |
| Feed state (`feeds`, `feed_sources`, `state/feeds/<id>/`) | Each followed collection's trusted reference, sources, state, pending restrictions, stage, conflict evidence and quarantine | The mirror stays readable; the reference and evidence must be kept to resume following and to resolve conflicts |
| Node identity and placement (`keys/node/`, `node_self`, `peers`, `placements`, `bundle_audits`) | This node's key and declared failure domains, pinned peers, the last check of each peer's copies | Yes for placements (rerun `placement check`); a lost node key means a new identity that partners pin again |
| Python verifier | Independent second implementation | Yes, but it proves the format is implementable |
| Desktop app settings (`recent.json`, `settings.json`, `volunteer.json` in the app's configuration folder) | Recent libraries, language, volunteer choices on one computer | Yes (libraries and kept copies are untouched; the choices are made again) |
| Update repository (`metadata/`, `targets/`) and update state (`state/updates/`) | Signed application updates (TUF) and each installation's newest verified update metadata | The repository is rebuilt only by its key holders; a lost update state is rebuilt from the shipped root, forgetting rollback history |

### Optional intelligence (M6)

* `four_eve_intelligence` (cargo feature `intelligence`, on by default): citable passages,
  the `Embedder` interface with a local lexical hashing model, a disposable passage index per
  release and audience, hybrid retrieval (BM25 + vectors, reciprocal rank fusion) and an
  extractive assistant with citation validation and an evaluator (ADR-0017,
  `docs/INTELLIGENCE.md`). Permissions are checked when the index is built, before retrieval
  and before output; every quotation is checked against the verified file. Built without the
  feature, `semantic` and `ask` report `FEATURE_UNAVAILABLE` and nothing else changes
  (`scripts/ai-free.mjs`).
* The knowledge graph (ADR-0018) is built from a release for one audience and never stored in a
  bundle. A node started with `--graph` keeps each catalog's public graph in memory, rebuilds it
  (one build at a time) when the release, the restrictions or a review decision changes, and
  checks every node and edge against the policy in force before answering
  `GET /api/v1/catalogs/{c}/graph` (the web app's **Connections**).

### Archival adapters and deployment (M5)

* `four_eve_core::archival`: BagIt 1.0 bags (write and validate), OCFL 1.1 storage roots and
  objects (deposit a verified bundle as a new version, check out a version) and PREMIS 3.0
  records of a verified release. The bundle stays canonical; packages are made only from a
  bundle that verified in full (ADR-0016, `spec/v1/ARCHIVAL.md`). `4eve import` validates a
  BagIt bag before staging its payload. `tools/interop/check.py` runs independent validators.
* `tools/recovery/four_eve_recovery.py` also restores from several copies and extracts verified
  files with a plain catalog, independently of the Rust code.
* `deploy/`: a container image (non-root, read-only root, `4eve probe` health check, ARM64 by
  cross-compilation) and a sandboxed systemd unit.

### Desktop app (M5)

* `apps/desktop` (Tauri 2, a Cargo workspace of its own; ADR-0019) adds no data paths of its
  own: it runs the `4eve` CLI it ships. Each library opens in a window served by a `4eve serve`
  child bound to loopback (`--stop-with-stdin`, so no node outlives the app) with the shared web
  interface; copies are checked with `4eve verify`; the volunteer mode keeps verified copies in a
  workspace of mirrors through `4eve follow` and `4eve audit`. The launcher's commands are granted
  to the launcher window only; library windows get no access to the app.

### Mobile app (M5)

* `apps/mobile` (Expo, React Native; its own npm lockfile) is a client of a node's public API, typed
  by the published contract. It keeps a chosen subset of editions in the app's storage (`src/shelf.ts`):
  only files the rights allow offline, each checked against the signed release's SHA-256 when saved
  and when read, removed when the library withdraws them. It holds no keys and writes no records.

## Data flow

```mermaid
flowchart TB
  OAI[OAI-PMH repository] -->|harvest<br/>metadata pages| LM
  LM[CSV, MARCXML, Dublin Core,<br/>OAI-PMH, OPDS, IIIF] -->|convert<br/>with a rights template| F
  F[Authorized files +<br/>4eve-import.json] -->|import --stage| ST[staging]
  ST -->|review approve| VA[(vault)]
  ST -->|reject / hold| ST
  VA -->|release create<br/>signed| BU[(published bundle)]
  BU -->|export, registered<br/>with a due date| MEDIA[removable media]
  BU -->|serve| NODE[node API] --> UI[web reader]
  CW[web curator workspace<br/>loopback, one-time codes] -->|same storage calls| ST
  MEDIA -->|restore from copies<br/>CLI or web wizard| NEW[(fresh bundle)]
  NEW --> NODE
  BU -. repair .-> VA
  VA -. repair .-> BU
```

## Authority boundaries

* **Curators** sign releases with keys listed in trust references; nothing else authorizes
  content. Trust references are obtained independently of the bundles they verify
  (`spec/v1/TRUST.md`).
* **Rights reviewers** decide what may be published; the policy engine enforces their
  records at every boundary (release builder, exporter, node endpoints, raw objects).
* **Operators** host and repair copies; repair can only restore bytes whose digests are
  already trusted.
* **Readers** decide whom to trust; a successor collection is never trusted implicitly.
* Roles are scoped per collection (`docs/CURATOR.md` §1); writers take an exclusive
  workspace lease.
* The **web curator workspace** (`/api/v1/admin`, ADR-0014) is an interface over the same
  authority, not a new one: it answers only on the workspace's own machine, signs people in
  with one-time codes issued by the CLI there, asks for a fresh code before critical actions,
  and calls the storage functions behind the CLI commands, so every rule above applies
  unchanged.

## Release lifecycle

```mermaid
stateDiagram-v2
  [*] --> staged: import --stage
  staged --> approved: review approve
  staged --> held: review hold
  held --> approved: review approve
  staged --> rejected: review reject
  held --> rejected: review reject
  approved --> held: review hold
  approved --> published: release create
  published --> approved: correct (back to review)
  approved --> withdrawn: withdraw
  published --> withdrawn: withdraw
  held --> withdrawn: withdraw
  withdrawn --> [*]
```

A release is written to a staging directory and appears by atomic rename; the manifest
links to its predecessor's digest. Sequences increase monotonically. With a threshold above 1,
a release is first a proposal that custodians sign (locally or on their own devices) and is
published only when the rule is met and its rebuilt bytes still match; a handoff or custodian
change is a transition release signed under both the current and the next rule; a delegate
signs routine releases under a delegation that the custodians signed (`proposals.rs`,
`spec/v1/TRUST.md` §6); a successor collection starts a new feed with `successor_of`.

## Verification

```mermaid
flowchart TD
  A[format.json supported?] --> B[for each release manifest]
  B --> C{anchor for collection?}
  C -- no --> X1[TRUST_NO_ANCHOR]
  C -- yes --> D[signatures by trusted keys within validity,<br/>threshold met or pinned digest]
  D --> E{active release below min_sequence?}
  E -- yes --> X2[RELEASE_ROLLBACK]
  E -- no --> F[predecessor chain matches]
  F --> G[segments, files, objects by SHA-256;<br/>rights permit included bytes;<br/>withdrawn targets absent]
  G --> H[outcome: valid / incomplete / partial / invalid]
```

Both the Rust verifier and the independent Python verifier implement this procedure and must
agree on all public test vectors (`spec/test-vectors/v1`, 31 cases). History below the active release authenticates through the predecessor chain, so retiring or revoking a key never invalidates the releases it signed earlier.

## Recovery

Recovery uses only bundles, the trust reference and documented tools: `4eve restore`
merges damaged copies into a fresh destination (stage, verify, publish by rename), and
`4eve repair` heals a live workspace from verified copies. See `docs/RECOVERY.md`.

## Sync and placement (M4)

Nodes keep verified copies of each other's collections by pulling (`spec/v1/SYNC.md`,
ADR-0015). The transport-neutral engine in `four_eve_core::sync` authenticates the newest
release a source offers with the follower's own reference, applies its withdrawals to the local
copy first, fetches only the missing closure into a stage, and switches by renaming the release
directory into place. Sources are other nodes' read-only bundle views (`serve --share`,
`/bundle/v1`, `spec/openapi/sync-v1.json`) or bundle directories on media. Conflicting
authenticated releases freeze that feed with evidence until a person resolves them.

```mermaid
flowchart LR
  A[(node A<br/>publishes)] -->|bundle view| B[(node B<br/>mirror)]
  B -->|bundle view| C[(node C<br/>mirror)]
  M[removable media] -->|directory source| C
  A -. signed inventory, sampled reads .-> P{placement check}
  B -. signed inventory .-> P
  P --> S[copy states, status against<br/>the published policy,<br/>correlated loss]
```

Each node signs a card with its key and declared failure domains; operators pin each other's
cards out of band. `placement check` verifies signed inventories and reads samples from peers;
`placement status` and `placement loss` evaluate copy targets and correlated loss from declared
domains only, treating undeclared ones as unknown; `placement plan` orders collections for
repair across nodes from the same evaluation, which the curator workspace's *Copies* section
also shows.

## Technology choices

Rust 2024 (MSRV 1.85) for the core, CLI and node (axum); SQLite (bundled) with FTS5;
Next.js 16 static export with React 19, strict TypeScript and Tailwind CSS 4 for the reader;
Tauri 2 (WebView2, WebKitGTK, WKWebView) for the desktop app; Expo and React Native for the mobile app;
Python 3 with PyCA `cryptography` for the independent verifier. Exact versions are pinned in
`Cargo.lock`, `rust-toolchain.toml` and `pnpm-lock.yaml`.
