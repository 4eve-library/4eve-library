# Sync between nodes (version 1)

Status: **implemented** (M4). Verified removable-media transfer, a read-only HTTPS bundle view
between consenting nodes, followed collections (feeds) with conflict freezing, signed node
inventories and placement measurement are in the reference implementation and exercised by
the federation drills in `crates/cli/tests/federation.rs`. Opt-in LAN discovery and a
libp2p/QUIC peer transport are **not** implemented (§4); personal data is never synced (§7).

## 1. Principles

* A **feed** is one collection's ordered sequence of signed releases, identified by its
  collection id and authenticated only through a trust reference the follower's operator
  obtained separately. A replacement key that arrives with the content it claims to verify is
  never trusted: after a handoff the follower stops at the transition release until its
  operator supplies the new reference (`FEED_TRUST_REQUIRED`).
* Nothing a source says is trusted. Heads are hints; every manifest is authenticated, every
  file is checked against the digest the authenticated release lists before it is kept.
* Sync never decides by majority. Conflicting authenticated releases freeze that feed alone,
  with evidence, until a person resolves it. Claims from independent curators stay attributed.
* Restrictions travel with the release and take effect first: the newest release's
  withdrawals are recorded and applied to the local copy before anything new is fetched or
  served. A rollback never restores a withdrawn grant.
* Sharing is opt-in on both sides (`4eve serve --share`, `4eve follow add`), bounded and
  reversible; a reader never becomes a host by reading.

## 2. Update procedure (all transports)

1. **Heads.** Ask every source what it holds (`GET {view}/head`, or the listing of a bundle
   directory). A source that does not answer is *unreachable*: its copy is unknown, not lost,
   and the release in use stays in use (`SOURCE_UNREACHABLE`).
2. **Authenticate.** For each source's newest release, every version of a sequence that
   sources describe differently, and the sequence in use when a source describes it
   differently, read the manifest and its authentication files and authenticate them with the
   follower's reference (TRUST.md §4), refusing other collections and rollbacks below the
   release in use or the reference's floor. A source that offers bytes differing from the
   digest it listed, or a release that does not authenticate, is reported (`SOURCE_INVALID`)
   and not used.
3. **Conflicts.** Two authenticated versions of one sequence, an authenticated version that
   differs from the local copy, or a newer release naming a different predecessor digest than
   another authenticated version, freeze the feed (§3). Nothing else happens in this run.
4. **Restrictions first.** Pick the newest authenticated release above the one in use. Record
   its withdrawals as *pending* (a node serving the copy hides those items at once) and
   remove local objects used only by withdrawn items.
5. **Closure.** Read the release's segments (from the local copy when present, else from a
   source that holds the release) and compute the objects it requires. Fetch only what the
   local copy lacks into a stage outside the bundle: free space is checked with headroom
   first (`INSUFFICIENT_SPACE`); transfers resume from partial files with single byte ranges,
   run with bounded parallelism (1–16, default 4), retry transient failures a limited number
   of times, rotate between sources and stop at a per-run byte budget (`--max-bytes`,
   `QUOTA_EXCEEDED`); a file is kept only after its SHA-256 and size match. A per-feed quota
   (`--quota-bytes`) refuses releases larger than the follower agreed to hold. Earlier
   releases named by the predecessor chain are fetched as history when a source has them; a
   gap is reported (`RELEASE_HISTORY_GAP`) and is not an error.
6. **Switch.** When the closure is complete: move history in, rename the new release directory
   into the bundle (the switch), move the objects, remove objects the release no longer
   includes, refresh the convenience copies, verify the result and clear the pending
   restrictions. An interruption before the switch leaves the previous release in use; after
   it, the new release active but *incomplete*, which the next run completes. The bundle never
   authenticates as something it is not.
7. **Record.** Every run records its outcome (sources used, sequence, digest, bytes and
   objects transferred, removed objects, duration) as audit events. Reading activity is never
   recorded.

Outcomes: `up_to_date`, `updated`, `repaired` (missing files of the release in use fetched
again), `incomplete` (exit 4), `frozen` (exit 6), `needs_trust` (exit 3), `unreachable`
(exit 10), `paused`.

## 3. Conflicts, gaps and partitions

| Situation | Behaviour |
| --- | --- |
| Two different authenticated releases with the same sequence | `RELEASE_CONFLICT`: freeze this feed only, keep every version's manifest and authentication files exactly as received under `state/feeds/<id>/evidence/`, keep serving the release in use. Other feeds continue. |
| One trusted key signed both versions | `SIGNATURE_CONFLICT`: the same freeze; treat the key as compromised. |
| Resolution | A person reviews the evidence, confirms the right version with the curators through another channel, and runs `4eve follow resolve <feed> --accept <sha256>` and/or `--trust <new reference>` with a reason code. Versions of that sequence other than the accepted one, and releases descending from them, are ignored afterwards; a local copy of a rejected version is replaced. More sources carrying a version never decide anything. |
| Sequence gap (for example 4 then 7) | Accepted when 7 authenticates; intermediate releases are optional history. Withdrawals are not lost: every release lists all active withdrawals. |
| Stale source (older than the local release) | Ignored and reported (`SOURCE_STALE`). |
| Long partition (for example 90 days) | On reconnection the newest release is authenticated first and its restrictions are in force before anything else is fetched, served or redistributed (drill A05). |
| Newer releases signed by keys the reference does not list | `FEED_TRUST_REQUIRED`: the feed waits in `needs_trust`; `4eve follow trust <feed> --trust <new reference>` after obtaining it independently. |

## 4. Transports

* **Removable media and other local copies.** A source may be a bundle directory (an export, a
  mounted disk, another node's copy). The same procedure applies, without a network.
* **Bundle view (HTTP).** A node started with `4eve serve --share` exposes a read-only view
  (`spec/openapi/sync-v1.json`):
  `GET /bundle/v1` (protocol versions and shared collections), `GET /bundle/v1/{c}/head`,
  `GET /bundle/v1/{c}/files/{path}` (single ranges, `ETag` and `x-4eve-sha256` with the
  listed digest) and `GET /bundle/v1/inventory` (§6). It serves what an export of the release
  in use contains — the format and pointer files, release manifests and their authentication
  files, the active release's segments and support files, and the objects it includes — and
  never custody-only bytes, bytes that fail their checksum (`OBJECT_DIGEST_MISMATCH`, 503), or
  bytes of items withdrawn or disputed since that release. Followers accept `https://`
  addresses, `http://` only on the same machine or with an explicit `--allow-http` for a
  network the operator trusts (`HTTP_NOT_ALLOWED`). TLS is the operator's reverse proxy
  (OPERATOR.md); content authenticity never depends on it.
* **Not implemented:** opt-in LAN discovery on trusted networks and a compatible peer
  transport over maintained libp2p/QUIC implementations for authorized public collections
  (objects whose grants permit `peer_distribute`). Until then peers are configured
  explicitly; no directory, discovery service or tracker is required or contacted.

## 5. Following a collection

```
4eve follow add --trust <reference> --source https://node.example/bundle/v1/<c> --source E:\copy --as <operator> [--name <local>] [--quota-bytes N] [--sync]
4eve follow sync [<name>] [--parallel 4] [--retries 2] [--max-bytes N] [--dry-run]
4eve sync [--collection <name>] [--peer <node id | operator>] [--dry-run]   # same, optionally from one pinned peer only
4eve follow list | show <name> | pause <name> | resume <name> | trust <name> --trust <ref> | resolve <name> ... | remove <name> [--keep-copy]
4eve serve --root <workspace> --share [--follow-interval <seconds>]
```

A followed collection is kept as a bundle under `mirrors/<name>/` in a workspace and served
like the node's own collections; its stage, evidence and quarantine live under
`state/feeds/<id>/`. `4eve audit --collection <name>` reads the mirror in full, moves damaged
files aside as evidence, and the next sync fetches verified copies (`repaired`).

`--dry-run` authenticates the sources' newest release exactly as a sync does and reports what a
run would do — the newest release, its withdrawals, the objects it would remove, and the files
and bytes it would fetch (`pending_files`, `pending_bytes`) — without recording, removing,
fetching or switching anything; a conflict it sees is reported as `frozen` but freezes nothing.
`--peer` keeps only the sources that are that pinned peer's bundle view (its card's address or
an address under it); a collection not followed from that peer is refused (`USAGE`). Every sync
report carries `pending_files`/`pending_bytes`: what is still to transfer after the run (the
queue depth an operator watches).

## 6. Nodes, inventories and placement

* **Node card** (`spec/v1/schemas/node-card.schema.json`). `4eve node init --operator <name>
  --domain <name>=<value> ...` gives the node an Ed25519 key and declares its failure domains:
  administration, identity, billing, provider, site, power, network, update_channel,
  subcontractor. Undeclared domains are unknown and never count as independent. The card is
  signed by the node key (context `4eve-node-card-v1`); the signature proves possession, not
  trustworthiness. Operators exchange cards, or contact lists of cards
  (`contact-list.schema.json`), through channels they trust and pin them with
  `4eve peer add`. Cards are not published by the bundle view.
* **Inventory** (`sync-v1.json` `SignedInventory`). Each sharing node signs (context
  `4eve-inventory-v1`) the list of copies it holds: release, objects expected and present,
  missing digests and its last full read of each copy.
* **Placement check.** `4eve placement check [--sample N | --full]` fetches every peer's
  inventory, verifies it with the pinned key (`INVENTORY_INVALID` otherwise), and reads a
  random sample (or all) of the objects the peer holds of collections this node knows,
  checking each digest without storing the bytes. A verified inventory also acknowledges case
  notifications sent to that peer's node id: when it shows a release this node published
  (same sequence and SHA-256) at or after the first release carrying the case's outcome, the
  acknowledgment is entered in the case as automatic (`docs/RIGHTS.md` §4). The result lists
  such cases under `acknowledged` for each peer.
* **Copy states.** `fully_verified` (the holder read the copy in full within the policy's
  online window), `sampled` and `witnessed` (another node read a sample, or every object,
  within the window), `reported` (listed, never read in full), `expired` (the last full read
  is older than the window), `inaccessible` (not reachable at the last check: unknown, not
  lost), `corrupt` (missing objects, or a read that did not match), `stale` (an older
  release), and for offline media `lost` (a recorded determination). Only `fully_verified`,
  `sampled` and `witnessed` copies count toward targets.
* **Collection status** against the published policy (`collection-policy.json`):
  `unknown` (no counting copy), `last_verified_copy` (one), `critical` (every counting copy
  under one administration, or sharing one declared provider, site or other domain),
  `below_target` (copies, independent operators, declared sites, offline copies or the
  per-operator limit below target) or `healthy`. Confirmed loss is never inferred.
* **Correlated loss.** `4eve placement loss` removes, in turn, every counting copy that shares
  one declared value of one domain (including the group of copies that leave it undeclared)
  and reports, per collection, the counting copies left and the objects, bytes and distinct
  works still recoverable, with the status that would follow (drill A07).
* **Repair priorities.** `4eve placement plan` orders the collections a node holds for repair
  across nodes (§10 of the product specification): by the number of verified copies (none,
  then one), the loss after any one declared failure-domain value (works, objects, then copies
  left), missing independent placements against the published targets, the age of the oldest
  verification, the works and bytes no other collection on the node holds, and the verified
  copies left to repair from (online first). Access counts are never an input. Each entry lists
  its next steps (`verify`, `repair`, `reach`, `update`, `add_copy`, `add_independent_copy`,
  `add_offline_copy`); nodes act on them through `follow`, `export`, `audit` and `repair`.
* **Public aggregates.** `/api/v1/health` adds `placement` (collections per status, peers
  checked) and `sync` (followed collections per state, largest lag, oldest success): counts
  only, never addresses, node ids, operators or locations.

## 7. Personal data

Personal annotations, bookmarks and reading data are never synced by nodes. If cross-device
sync is added it will be opt-in, end-to-end encrypted and limited to data with defined merge
rules (annotations, drafts); rights, approvals and trust changes are never merged
automatically.