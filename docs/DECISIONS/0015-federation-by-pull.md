# ADR-0015: Federation by pull: feeds, a read-only bundle view and signed node inventories

Status: accepted (2026-12-24)

**Context.** M4 asks for three isolated nodes with trusted feeds, incremental transfers,
conflict handling, authorized peer exchange and offline reconciliation, proven by partition,
correlated-loss and clean-successor drills (A05, A06, A07, A15). Copies must survive the loss
of any one institution, including its identity, billing and update infrastructure, so no node
may depend on another for authority, discovery or coordination. Withdrawals must be in force
before anything newly received is distributed, conflicts must never be settled by majority,
and copy targets (PR-01) and correlated loss (PR-05) must be measured across operators without
assuming independence nobody declared.

**Decision.**

1. *Pull, never push.* A node keeps verified copies of other collections by following their
   feeds (`4eve follow`). Sources are hints: another node's read-only bundle view
   (`serve --share`, `/bundle/v1`) or any bundle directory such as removable media. There is
   no write path between nodes, no gossip, no directory or tracker.
2. *One transport-neutral engine* (`four_eve_core::sync`) over a small `Source` trait (head,
   small reads, resumable verified fetch). The core crate stays free of network code; the CLI
   provides the HTTPS source (`ureq` with rustls, no redirects, `http://` only on loopback or
   with an explicit `--allow-http`).
3. *Authenticate first, restrictions first, switch last.* The newest release is
   authenticated with the follower's own reference; its withdrawals are recorded as pending
   (applied at once by the node) and the bytes they cover removed before the closure is
   fetched into a stage outside the bundle; the release directory is renamed into place
   before the objects are moved, so an interruption leaves either the previous release in use
   or the new one incomplete — never an unauthenticated bundle. The verifier's rule against
   unreferenced objects stays unchanged.
4. *Freeze, keep evidence, let a person decide.* Two authenticated versions of one sequence
   (or a local copy on another fork) freeze that feed alone; every version is kept exactly as
   received. `follow resolve --accept <digest>` (after confirming with the curators) or
   `--trust <new reference>` resolves it. The number of sources carrying a version is never
   used.
5. *Mirrors are bundles in a workspace* (`mirrors/<name>/`, state in migrations 11–12), so they
   share the workspace lease, audit log, node, health metrics and the curator workspace's
   rules. A mirror is served with its feed's reference and its own restriction source.
6. *Node identity by self-signed cards pinned out of band.* A node key signs a card with the
   operator's declared failure domains and signs its inventories. Operators exchange cards or
   contact lists through channels they trust; nothing is learned automatically. Undeclared
   domains are unknown and never count as independent.
7. *Placement is measured, not assumed.* `placement check` verifies signed inventories and
   reads samples (or everything) from peers; only copies read in full or sampled within the
   policy window count toward targets; unreachable copies are unknown, never lost; status and
   correlated-loss reports derive from declared domains only.
8. *Peer distribution* (`peer_distribute`) is reserved for a future public peer transport.
   Mirroring between consenting operators transfers exactly what an export transfers, already
   authorized by the permanent `offline_export` grants every included object needs.

**Consequences.** Any node can disappear without stopping the others from reading, verifying
or (through successor collections) publishing (A15). Followers need a new reference after a
handoff, by design. Placement quality depends on operators declaring domains honestly; the
software reports what is declared and what is unknown, and cannot verify independence.
Bundle-view responses are buffered in memory and the view has no rate limiting; large
deployments put a reverse proxy in front. LAN discovery and a libp2p/QUIC transport remain
open (SY-02), as does cross-device sync of personal data (SY-07).

**Evidence.** `crates/cli/tests/federation.rs` (A05, A06, A07, A15 drills with JSON-lines logs
in `target/drills/`), `spec/v1/SYNC.md`, `spec/openapi/sync-v1.json`, closed validation of the
live bundle view (`apps/web/e2e/contracts.spec.ts`) and of emitted cards, contact lists and
inventories (`packages/contracts/scripts/emitted.mjs`).