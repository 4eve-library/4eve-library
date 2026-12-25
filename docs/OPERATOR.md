# Operating a 4Eve node

Audience: someone serving a library to readers on one computer or a local network.

## Prerequisites

* A built `4eve` binary (`cargo build -p four_eve_cli --release` puts it in
  `target/release/`) and a built web app (`pnpm --filter @4eve/web build` → `apps/web/out`).
* A workspace with at least one published release (`4eve release create`), or a verified
  bundle copy plus its trusted reference.

## Start, check, stop

```sh
4eve serve --root /path/to/library --web apps/web/out                 # http://127.0.0.1:8080/
4eve serve --root /path/to/library --web apps/web/out --listen 127.0.0.1:0 --json   # random port, JSON line with "listening"
curl http://127.0.0.1:8080/api/v1/health                               # {"status":"ok",...}
4eve probe --url http://127.0.0.1:8080 [--ready]                       # the same without curl: exit 0, or 10 when unreachable
```

Containers, a Compose file and a sandboxed systemd unit with a configuration template are in
[`deploy/`](../deploy/README.md), with what was exercised on which platform.

Stop with Ctrl+C. At startup the node authenticates every catalog's release against its
trust reference, checks object sizes, and builds a missing or stale search index. Every
file is checked against its SHA-256 before it is served; a mismatch is refused, never
served. To serve one bundle copy instead of a workspace, pass the bundle directory as
`--root` and its separately obtained reference with `--trust`.

Options: `--collection` serves one collection, `--purpose` and `--territory` set the
policy context (for example `--purpose test` to read the test-only recovery fixture),
`FOUR_EVE_SIMULATED_TIME` (RFC 3339 or `unknown`) sets the clock for exercises,
`FOUR_EVE_LOG=info` logs one line per request with the route template and status only.

## What the node enforces

* Policy at every data-serving endpoint: catalog listings, search, edition details,
  artifact content and raw objects (which must name the authorizing artifact).
* Host allow-list (`421` for other host names, protecting against DNS rebinding; add names with
  `--host-name`) and same-origin writes (`403` for a POST from any origin other than `http` or
  `https` with one of the node's host names).
* Headers: per-page Content-Security-Policy with hashes of inline scripts, no referrer,
  `nosniff`, same-origin opener/resource policies, no camera/microphone/geolocation.
* Errors as RFC 9457 problem documents with a stable `code` and a `correlation_id`.
* No logging of queries, identifiers being read, or client addresses.

## Local network access and HTTPS

The node binds to loopback unless `--allow-remote` is given, for example
`--listen 192.168.1.20:8080 --allow-remote`. Readers on other devices can then browse,
search and read, but **browsers only enable the service worker, offline start, WebCrypto
verification and persistent storage in a secure context**. Plain HTTP on a LAN address is not
a secure context, so the reader cannot verify checksums there and refuses to show files.

Provide HTTPS with a reverse proxy that you control, for example Caddy with an internal CA:

```
library.lan {
    tls internal
    reverse_proxy 127.0.0.1:8080 {
        header_up Host 127.0.0.1:8080
    }
}
```

Install the proxy's root certificate on the reading devices. Keep the node on loopback
behind the proxy. The node answers only to its own host names (a guard against DNS
rebinding), so either rewrite `Host` as above or keep the browser's host name and declare it:
`4eve serve ... --host-name library.lan` (repeatable; exact match, port included when the
browser sends one). The same option admits a published container port, for example
`--host-name 127.0.0.1:8081`. Writes from a browser (search requests, case status) are accepted
only from the node's own origins, `http` or `https` with one of these names.

## The curator workspace (`--admin`)

`4eve serve --root <workspace> --admin` adds the web curator workspace (`/en/curate/`,
`docs/CURATOR.md` §9) to a node that serves a workspace. It is off by default and never
reachable from another computer:

* It answers only connections from this machine, **also when the node serves readers on the
  network with `--allow-remote`**, and refuses any request that carries proxy headers
  (`Forwarded`, `X-Forwarded-For`, `X-Forwarded-Host`, `X-Real-IP`), so the reverse proxy above
  cannot expose it. Do not try to work around this; curators elsewhere use the CLI.
* Sign-in needs a one-time code from `4eve admin code --as <identity> --root <workspace>` on
  this machine; there are no passwords. Anyone who can run that command can already act as
  the identity, so protect the operating-system account and the workspace folder as you
  protect `keys/` (ADR-0014).
* Critical actions (publishing, signing or discarding proposals, deciding cases,
  withdrawals, custodian changes, handoffs, key revocations, delegations, recording an
  offline copy as lost) ask for another code unless one was entered within the confirmation
  window: `--admin-confirm-window 300` (seconds, the default) or `0` to ask for every
  critical action.
* `4eve admin sessions` lists open sessions (identity, start, last activity, expiry);
  `4eve admin end --session <id> | --identity <name> | --all` ends them, and ending by
  identity or all also withdraws unused codes. Sessions also end after 30 minutes without
  activity, after 8 hours, and when the identity loses its roles.
* Every request made through the workspace is in the audit log (`4eve events`) as
  `admin.request` with its route, session and outcome; issued and refused codes appear as
  `admin.code.issued` and `admin.code.refused`. Codes and session tokens are stored only as
  SHA-256 digests.
* A release published through the workspace is authenticated and served at once. If it
  cannot be (for example a `--trust` reference that does not cover a new signer), the
  response reports why and the node keeps serving the previous release until it is restarted
  with a suitable reference.

## Browser limitations (documented, not hidden)

* **Storage eviction.** Browsers may delete offline copies under storage pressure unless
  persistent storage is granted (*My Library → Ask the browser to keep offline copies*).
  Safari may evict script-written storage after weeks without use.
* **Browser copies are not preservation copies.** They never count toward replication
  targets. Use `4eve export` to removable media for that.
* **File access.** Browsers cannot read or write arbitrary folders; offline copies live
  inside the browser profile. Recovery from removable media uses the CLI, the Python
  verifier or `recovery/reader.html`.
* **Mobile background limits.** Mobile browsers suspend pages in the background; saving a
  large edition offline should be done with the page in the foreground.
* **Service worker updates.** A new build installs a new shell version on the next visit;
  the previous version is removed when the new one activates.

## Recovery from failures

| Symptom | Safe action |
| --- | --- |
| Node refuses to start: verification failed | Run `4eve audit <bundle> --trust <trust.json>`; restore from other copies with `4eve restore`. Never edit release files by hand. |
| `INDEX_STALE` or `INDEX_MISSING` | The node rebuilds the index at startup; or run `4eve catalog build --root <bundle>`. The index is disposable. |
| A file is refused as corrupt | Audit and restore; the node never serves bytes that fail their checksum. |
| Port in use | Choose another `--listen` port or `127.0.0.1:0`. |
| Custody copy damaged or missing | `4eve repair plan` then `4eve repair run --as <operator>` (`docs/RECOVERY.md` §1). |
| `WORKSPACE_BUSY` | Another writer holds the workspace lease; wait and retry. A crashed process releases it automatically. |
| Curator workspace: `ADMIN_DISABLED` | Restart the node with `--admin` and `--root` naming the workspace (not a bundle copy). |
| Curator workspace: `ADMIN_LOOPBACK_ONLY` | Open it in a browser on the node's computer, without a proxy in between. |
| Curator workspace: `ADMIN_CODE_INVALID` or `ADMIN_RATE_LIMITED` | Issue a new code for your own identity (`4eve admin code --as <you>`); after 10 wrong codes in a minute, wait a minute. Review `admin.code.refused` events if you did not cause them. |
| A curator's computer was left signed in, or a code was disclosed | `4eve admin end --identity <name>` ends that identity's sessions and withdraws its unused codes. Review `admin.request` events for those sessions. |
| An offline copy is unknown (not reachable at its check) | Find and mount it, then `4eve custody media verify <label>` (`--path` if it is mounted elsewhere). Unknown is not lost: record a loss only after a documented search, with `custody media lost --reason-code MEDIA_MISSING_AFTER_SEARCH --as <you>`. |
| An offline copy is damaged or lost | Write a fresh copy with `4eve export --collection <c> --output <new folder> --label <label>`; keep a damaged medium as evidence until the new copy verifies. |
| The workspace is lost, copies remain | `4eve restore` from the copies with an independently obtained reference (`docs/RECOVERY.md` §3). With a node still running `--admin`, the curator workspace's Restore section runs the same steps. |
| A followed collection is `frozen` | Review the evidence and resolve it (`4eve follow resolve`, above); never by counting sources. Other feeds continue meanwhile. |
| A followed collection `needs_trust` | Obtain the collection's new reference independently (a handoff or revocation happened), compare its fingerprint, then `4eve follow trust <name> --trust <reference> --as <you>`. |
| `follow sync` exits 10 for weeks | The sources are unreachable: the copy you hold stays in use and verifiable. Add another source (a partner's view or media) with a new `follow add` after `follow remove --keep-copy`, or wait; on reconnection the newest release's restrictions apply first (`docs/RECOVERY.md` §9). |
| A peer is `inaccessible` or `corrupt` in `placement status` | Unknown is not lost: contact its operator. For a corrupt copy, the operator runs `4eve audit --collection <name>` then `4eve follow sync`. Check `placement loss` to see what you depend on meanwhile. |

## Health, readiness and alerts

`GET /api/v1/health` returns aggregate metrics only (no paths, identities or infrastructure
details): per-catalog verification outcome, `ready`, and for a workspace the custody vault's
`objects`, `due`, `damaged`, `never_verified`, `oldest_verified`, `quarantined`,
`last_scrub` and `last_repair`, and `custody.offline`: how many copies are registered on
removable media, how many are `current`, `overdue`, `unknown`, `damaged` and `lost`, and the
next due date (never labels or paths); `placement`: how many of the node's collections are
healthy, below target, critical, at their last verified copy or unknown, and how many peers it
checks; and `sync`, when it follows collections: how many are following, frozen or waiting for a
trusted reference, the largest lag and the oldest successful sync. `storage.available_bytes` is
reported only while the node is loopback-only. `GET /api/v1/ready` answers 200 when every catalog authenticated, else
503 (`NOT_READY`) for process supervisors. The same custody figures are available offline
with `4eve custody status` and `4eve custody media list`. `GET /api/v1/catalogs/{c}/trust`
publishes each catalog's trust settings (authentication, keys, threshold, reference
fingerprint, succession, published policy) for the public *Catalogs and trust* page; for a
followed copy it adds its state (following, paused, frozen or waiting for a trusted reference),
the release served and the newest authenticated, so readers learn when a copy is held back.

Proposed alert thresholds (adjust per collection policy):

| Signal | Threshold | Escalation |
| --- | --- | --- |
| `ready` false / `/ready` 503 | any | Immediately: `4eve audit --collection <c> --full`, then `docs/RECOVERY.md` §1 |
| `custody.damaged` | > 0 | Same day: `4eve repair plan`, then `repair run` (supply `--source` if unrepairable) |
| `custody.due` | > 0 for more than 7 days | Schedule or enlarge the scrub budget |
| `custody.oldest_verified` | older than the policy window (90 days online, 180 offline) | Run `4eve custody scrub --all` and review I/O budget |
| `custody.last_scrub` | older than 7 days | The scheduled scrub is not running; check the scheduler |
| `custody.offline.overdue` | > 0 | Within a week: mount those media and verify them (next section) |
| `custody.offline.unknown` | > 0 | Find the medium; verify it where it is mounted. Do not record it as lost before a documented search |
| `custody.offline.damaged` or `lost` | > 0 | Write a fresh copy to new media; keep a damaged medium as evidence |
| `custody.offline.copies` minus `lost` | below the policy's offline target (1 in both pilot classes) | Export a copy to removable media and store it away from the node |
| `placement.critical`, `last_verified_copy` or `unknown` | > 0 | Within a week: `4eve placement status`; ask partners to follow the collection, run `placement check`, export to media |
| `sync.frozen` | > 0 | Same day: review the evidence and resolve (above) |
| `sync.needs_trust` | > 0 | Obtain the new reference independently, then `4eve follow trust` |
| `sync.oldest_success` | older than 7 days | Sources unreachable or the schedule stopped: `4eve follow list`, check the scheduler |
| `storage.available_bytes` | below 20% of the volume | Add capacity before imports, releases or repairs (they refuse to write without headroom) |

## Scheduled scrubbing

Read every custody copy within the policy window: by default the strictest online
verification window among the collections' published policies (90 days for the standard and
priority pilot classes; `4eve collection policy <c>` shows it). With a budget per run:

```sh
# POSIX cron: every night at 02:30, at most 50 GB per run
30 2 * * * /usr/local/bin/4eve custody scrub --max-bytes 50000000000 --root /srv/library >> /var/log/4eve-scrub.log 2>&1
```

```powershell
# Windows Task Scheduler (run as the operator account)
$action = New-ScheduledTaskAction -Execute "C:\4eve\4eve.exe" -Argument "custody scrub --max-bytes 50000000000 --root D:\library"
Register-ScheduledTask -TaskName "4Eve custody scrub" -Action $action -Trigger (New-ScheduledTaskTrigger -Daily -At 2:30am)
```

A scrub exits 3 when it finds damage and names the affected collections; a concurrent
release or repair makes it exit 6 (`WORKSPACE_BUSY`) without reading anything — it simply
runs again next time.

## Offline copies on removable media

Offline copies count toward preservation but add nothing to online availability; keep them
disconnected and away from the node between checks. Every complete `4eve export` registers
one (`docs/CURATOR.md` §5), due for a full read within the collection's offline window (180
days in both pilot classes):

```powershell
4eve export --collection demo --output E:\4eve-demo --label "USB stick A" --root D:\library
4eve custody media list --root D:\library             # state and next due date of every medium
4eve custody media verify "USB stick A" --path F:\4eve-demo --root D:\library
```

A check needs the medium mounted, so it cannot run unattended: put the due dates from
`custody media list` (or the Custody section of the curator workspace) in the operators'
calendar, and watch `custody.offline` in the health answer. When a newer release exists,
write a fresh copy rather than refreshing an old medium by hand. A medium that is not mounted
at its check is recorded as unknown, never as lost; recording a loss is a separate,
documented determination (`custody media lost --reason-code ... --as <you>`) that a later
successful read reverses.

## Sharing with and following other nodes (federation)

Nodes keep verified copies of each other's collections by **pulling** (`spec/v1/SYNC.md`,
ADR-0015). Nothing is pushed, no directory or tracker exists, and every byte is checked against
the follower's own trusted reference.

Volunteers who do not run a node can keep verified copies with the desktop app (*Help preserve
collections*, `apps/desktop/README.md`). It uses the same commands on a workspace of its own (an
operator identity named `volunteer`): `follow add` with a storage limit, `follow sync` with a
data limit per update, on a schedule only while the app is open and outside quiet hours, and
`audit`. Such a workspace can later be served by a node like any other (`4eve serve --root
<folder> --share`) if its owner decides to share it.

```powershell
# On the publishing node: share published and followed collections (read-only, opt-in).
4eve serve --root D:\library --share
# On another operator's node (a workspace with an operator identity):
4eve follow add --trust E:\reference-demo --source https://library-a.example/bundle/v1/demo --source F:\demo-copy --name demo --as olga --sync
4eve follow list
4eve sync --collection demo --dry-run # what a sync would remove and fetch; changes nothing
4eve sync --peer "Archive B" --collection demo   # only from one pinned peer
4eve follow sync                      # all feeds; schedule it, or let the node do it:
4eve serve --root D:\mirror --share --follow-interval 3600
```

* **Sources.** `https://` bundle views of other nodes, or bundle directories (removable media,
  another local copy). Plain `http://` is refused except on this machine; `--allow-http` accepts
  it on a network you trust. Put HTTPS in front with the same reverse proxy as for readers (the
  `/bundle/v1` routes need no special handling).
* **What is shared.** Exactly what an export of the release in use contains: never custody-only
  material, never bytes that fail their checksum, never items withdrawn or disputed since the
  release. The bundle view has no rate limiting yet: restrict it at the reverse proxy (for
  example to your partners' addresses or with client certificates) if bandwidth matters.
* **Order of work in a sync.** The newest release is authenticated first; its withdrawals are in
  force (the node hides those items) and their bytes removed before anything new is fetched;
  the new release is switched in only when complete and verified. `--max-bytes` caps one run;
  `--quota-bytes` on `follow add` caps what you agree to hold for a collection; `follow pause`
  and `follow resume` stop and restart a feed without losing its copy. Schedule syncs outside
  your quiet hours with the operating system's scheduler or `--follow-interval`.
* **Outcomes and exit codes.** `updated`/`repaired`/`up_to_date` (0), `incomplete` (4: a file
  was unavailable everywhere, the space or quota check refused, or the run budget ended — the
  next run continues), `needs_trust` (3: newer releases are signed by keys your reference does
  not list, for example after a handoff), `frozen` (6: conflicting releases), `unreachable`
  (10: no source answered; the copies there are unknown, not lost).
* **A frozen feed** keeps serving its last release and waits for you. Read
  `state/feeds/<id>/evidence/<release>/conflict.json` and the versions beside it, confirm the
  right version with the collection's curators through another channel, then
  `4eve follow resolve demo --accept <sha256> --reason-code CONFIRMED_WITH_CURATORS --as olga`
  (or `--trust <new reference>` when a key was compromised). Never resolve by counting sources.
* **Damaged mirror files.** `4eve audit --collection <name>` reads the mirror in full and moves
  damaged files to `state/feeds/<id>/quarantine/`; the next `follow sync` fetches verified
  copies (`repaired`).

## Node identity, peers and placement

```powershell
4eve node init --operator "Archive B" --domain provider=cloudco --domain site=fra-1 --url https://archive-b.example/bundle/v1 --as olga
4eve node card --output archive-b-card.json      # hand it to partners through a channel they trust
4eve peer add archive-a-card.json --as olga      # pin a partner from its card (or a contact list)
4eve placement check --sample 4                  # daily: signed inventories plus sampled reads
4eve placement check --full                      # periodically: every object (witnessed copies)
4eve placement status
4eve placement loss --domain provider
4eve placement plan                              # what to repair or add first, and how
```

* **Declare failure domains honestly and coarsely**: administration, identity, billing,
  provider, site, power, network, update_channel, subcontractor. Use labels, not addresses
  (`site=fra-1`, not a street). Undeclared domains are reported as unknown and never count as
  independent; the software cannot verify a declaration.
* **Case acknowledgments.** Curators who notify a pinned peer by its node id
  (`4eve case notify <case> --partner ed25519:… --as ana`) need no reply from its operator:
  `placement check` enters the acknowledgment in the case once the peer's signed inventory
  shows the release that carries the case's outcome (`docs/RIGHTS.md` §4). Run the check
  after partners had time to sync.
* **Cards** carry the node key and declarations, signed by the node. Pin a card only when it
  reached you through a channel you trust (in person, a signed letter, a call where you compare
  the node id). `4eve node card --contacts` writes a contact list of your card and your pinned
  peers' cards; importing one trusts whoever handed it over.
* **States.** A copy counts toward targets only when read in full by its holder
  (`fully_verified`) or sampled/read in full by another node (`sampled`, `witnessed`) within the
  collection's online window. `reported`, `expired`, `stale`, `corrupt` and `inaccessible`
  (unknown, not lost) copies do not count. Collections are `healthy`, `below_target`,
  `critical` (every counting copy under one administration or sharing one declared domain),
  `last_verified_copy` or `unknown`.
* **Correlated loss** (`placement loss`) answers "what if this operator, provider or site
  disappeared?" with the copies, objects, bytes and works that would remain recoverable here.
* **Repair priorities** (`placement plan`) list every collection this node holds in the order
  to act on: first those with no verified copy, then those with one; then those that losing
  one declared operator, provider, site or other domain would hurt most (fewest works, then
  objects, then copies left); then those missing more copies, operators, sites or offline
  copies against their targets; then the oldest verification, the most works and bytes no
  other collection here holds, and the fewest copies to repair from. How often a collection is
  read is never an input, so popular items cannot push rare ones down. Each collection comes
  with its next steps: `verify` (copies not read within the window), `repair`, `reach`
  (inaccessible: unknown, not lost), `update` (an older release), `add_copy`,
  `add_independent_copy` and `add_offline_copy`. Undeclared domains do not count as one shared
  domain here; `placement loss` still shows them grouped.
* **In the curator workspace** (`serve --admin`), the *Copies* section shows the same status
  and order of repairs, with each reason and next step in the reader's language, and checks the
  pinned peers on request (four files of each collection, or every file). Declaring this node
  and pinning peers stay on the command line. The JSON of `placement status` and `placement
  plan` carries each reason and step as a code with its values (`findings`; `step`, `values`
  and `command`) besides the English sentence.

## Archival packages (BagIt, OCFL, PREMIS)

```sh
4eve package bagit <bundle> --trust <reference> --output <new dir>             # transfer: BagIt 1.0, PREMIS inside
4eve package ocfl <bundle> --trust <reference> --storage-root <ocfl root>      # custody: one OCFL version per release
4eve package premis <bundle> --trust <reference> --output <new file.xml>       # preservation description
4eve package checkout --storage-root <ocfl root> --object-id <id> [--object-version v1] --output <new dir>
```

Only a bundle that verifies in full is packaged. Run `package ocfl` after each release (for
example after `follow sync` or `release create`) to keep a versioned repository copy; an
unchanged release adds nothing. An OCFL storage root keeps withdrawn content in earlier
versions, so keep it with the custody vault, never on a public share. Check packages with
independent tools before handing them to another system: `python tools/interop/check.py bag|ocfl|premis <path>`
(setup and results: `spec/v1/ARCHIVAL.md`, `docs/STATUS.md`).

## Research assistant (optional)

```sh
4eve serve --assistant                    # builds the public passage index if missing or stale
4eve semantic build --collection <slug>   # or build it beforehand (and after each release)
4eve semantic status --collection <slug>
4eve semantic evaluate cases.json --collection <slug>
```

The assistant is off unless the node starts with `--assistant`; the web app shows **Ask** only
then. It quotes permitted passages verbatim with exact citations or abstains, never logs
questions and never sends anything elsewhere (details, guarantees and limits:
`docs/INTELLIGENCE.md`, ADR-0017). Building the index reads every permitted text once; it
lives in `local/semantic/` next to the search index and can be deleted at any time. A 4eve
built without the `intelligence` feature refuses `--assistant` with `FEATURE_UNAVAILABLE`.
Run the evaluator with your own cases before offering the assistant to readers, and treat any
forbidden or invalid citation as a blocker.

## Knowledge graph (optional)

```sh
4eve serve --graph                                     # offer each catalog's public graph
4eve graph pending --collection <slug>                 # inferred edges awaiting review
4eve graph review <edge> --confirm|--reject --reason "..." --as <reviewer> --collection <slug>
```

The graph is off unless the node starts with `--graph`; the web app shows **Connections** only
then. The node builds each catalog's graph for the public audience, in memory and off its
request threads, rebuilds it when the release, the restrictions or a review decision changes
(and every ten minutes), and checks every node and edge again before answering, so withdrawals
and open cases apply at once (details: `docs/INTELLIGENCE.md`, ADR-0018). Building reads every
permitted text once; nothing is written to disk. A 4eve built without the `intelligence`
feature refuses `--graph` with `FEATURE_UNAVAILABLE`. Review inferred edges before offering the
graph to readers: unreviewed inferences are shown, labeled as leads to check.

## Configuration

`4eve-workspace.json` at the workspace root (created by `4eve init`; see
`docs/examples/4eve-workspace.sample.json`). Safe defaults:

| Field | Default | Meaning |
| --- | --- | --- |
| `deployment` | `production` (`demo` with `--demo`) | Demo workspaces allow test identities and test-only material and are labeled everywhere |
| `network` | `offline` | Networking is always opt-in |
| `purpose` | `reading` (`demo` for demos) | Default purpose for permission checks |
| `territory` | `null` | ISO 3166-1 code; territorial grants deny until it is set |
| `operator` | `null` | Operator identifier used by operator-scoped grants |

Edit the file only while no command is running. Secrets never belong in it; keys live in
`keys/` (see `SECURITY.md`).

## Signing keys and custodians

* Each identity created with `4eve identity create` keeps its secret key in
  `keys/<name>.json` of the workspace where it was created. For collections with a threshold
  above 1, create each custodian's identity **in that custodian's own workspace on their own
  device**, export only the public part (`4eve identity export`), and register it in the
  library workspace with `4eve identity import --role curator` after comparing the key id by
  an independent channel (phone, paper, video call). Their approvals then arrive as detached
  signatures (`4eve proposal export` → `4eve sign` → `4eve proposal attach`).
* A delegate (`publisher`) key signs routine releases without the custodians, so keep it on
  the publishing host only, back it up separately from custodian keys, and keep delegation
  periods short. On suspicion run `4eve collection undelegate` and distribute the new trust
  reference.
* Back up `keys/` offline and encrypted; losing more than n − k custodian keys freezes a
  collection until a successor continues it (`docs/SUCCESSION.md`).
* Open proposals live in the workspace database with review copies under
  `state/proposals/`; they never contain secret keys.

## Application updates (signed with TUF)

Updates of the 4Eve program are protected separately from collection publication
(`docs/DECISIONS/0013-application-updates-tuf.md`): a standard TUF 1.0 repository, signed
with **update keys** that are never collection keys. The repository is a plain directory
(`metadata/`, `targets/`); copying it to a mirror or to removable media is the distribution
and the independent offline installation path. Project root keys and their holders are an
owner decision; until they exist only test and demo repositories do.

**Keys.** Each holder generates their own key on their own device and shares only the public
file, after confirming its `key_id` with whoever builds root metadata by an independent
channel:

```
4eve dist keygen --output root-a.pk8      # writes root-a.pk8 (secret, stays here) and root-a.pub.json
```

| Role | Signs | Held | Default expiry |
| --- | --- | --- | --- |
| root (k of n) | which keys hold every role | offline, by different people | 365 days |
| targets | the list of artifacts: versions, channels, platforms, hashes, rollout | offline, release manager | 180 days |
| snapshot | the consistent set of metadata | release host | 90 days |
| timestamp | freshness; clients refuse an expired one (freeze protection) | release host or a scheduled job | 30 days |

**Initial ceremony.** Signing is sequential: the repository holds no secrets, so pass it (on
removable media) from holder to holder; each signs with their own key.

```
4eve dist init updates --root-key root-a.pk8 --root-key root-b.pub.json --root-key root-c.pub.json --root-threshold 2 \
  --targets-key targets.pub.json --snapshot-key snapshot.pub.json --timestamp-key timestamp.pub.json
4eve dist sign-root updates --key root-b.pk8   # holder B, on their device
4eve dist status updates                       # 2 of 2 root signatures: complete
```

Ship `updates/metadata/1.root.json` with every installation (installer or package) as its
trusted root, and publish its SHA-256 where readers can compare it independently.

**Publishing.** Versions are immutable per channel and platform; `--recommend` makes a
version the one installations should run, optionally for a share of installations first.

```
4eve dist publish updates --artifact 4eve-1.4.0-windows-x86_64.zip --version 1.4.0 --platform windows-x86_64 \
  --recommend --rollout-percent 10 --key targets.pk8 --key snapshot.pk8 --key timestamp.pk8
4eve dist promote updates --version 1.4.0 --platform windows-x86_64 --rollout-percent 100 --key ...   # widen
```

Each installation decides privately whether it falls within the percentage, from a random
identifier it keeps in its update state; nothing is reported to the publisher. Writes are
ordered so an interrupted publication never damages what clients use: the artifact first
(verified while copying), new versioned metadata next, `timestamp.json` last and atomically.
Rerun an interrupted command; partial files are replaced.

**Routine renewal.** Renew the timestamp well before it expires (weekly, like scrubbing):
`4eve dist refresh updates --key timestamp.pk8`. Before the snapshot or targets metadata
expire, re-sign every role (`refresh` with the targets, snapshot and timestamp keys, or any
publication). `4eve dist status` shows each expiry and the date to refresh before.

**Installing an update** (on each installation; `--state` defaults to
`<workspace>/state/updates` when `--root` names a workspace):

```
4eve update check --repo E:\4eve-updates --trusted-root C:\4eve\trusted-root.json --root C:\4eve\library
4eve update fetch --repo E:\4eve-updates --trusted-root C:\4eve\trusted-root.json --root C:\4eve\library \
  --output C:\4eve\incoming\4eve-1.4.0.zip
```

`fetch` writes the artifact only after its length and hashes match the signed metadata. Then:
stop the node; keep the current program as the rollback copy (for example `4eve.previous`);
install the new one; run `4eve doctor` and `4eve audit --collection <c>` as the smoke test;
start the node and check `/api/v1/health/ready`. If any step fails, stop, restore the kept
program, start again and report the failure (`docs/RECOVERY.md` §8).

* The update state holds the newest metadata and root this installation verified (rollback
  protection) and its rollout identifier. Back it up with the workspace; do not delete it to
  silence an error.
* Removable media and mirrors: `--repo F:\4eve-updates` or `--repo file:///F:/4eve-updates`.
  Sites offline longer than the timestamp validity may pass `--allow-expired`, which prints a
  warning: signatures, hashes and rollback protection still apply, freeze protection does not.
* Over the network: `--repo https://updates.example.org/4eve/` (any static web server that
  serves the repository's `metadata/` and `targets/` folders as they are). Plain `http://` is
  accepted only on this machine, or with `--allow-http` on a network you trust; redirects are
  refused, so give the final address. The transport adds no trust: metadata and artifacts are
  verified exactly as from media. A server learns that an installation checked for updates
  and which files it fetched, nothing more (the rollout identifier stays on the installation).
  A server that cannot be reached, or answers with an error, ends the command with
  `UPDATE_UNAVAILABLE` and nothing changes; run it again later or use media.

**Rollback.** An operator may always restore the program they kept. For every installation,
the trusted rollback is to recommend the previous version:
`4eve dist promote updates --version 1.3.2 --platform windows-x86_64 --key ...`; `check`
then reports `sanctioned-rollback` and `fetch` accepts the older version. Any other downgrade
is refused unless the operator passes `--allow-downgrade`. A defective or compromised build
is then withdrawn from the signed targets and its file deleted:
`4eve dist retract updates --version 1.4.0 --platform windows-x86_64 --key ...` (the
recommended version cannot be retracted; promote another one first).

**Rotation, loss and compromise of update keys.** Keys change through a new root version,
which installations follow without a new installer:

1. Draft: `4eve dist rotate updates --timestamp-key timestamp-2.pub.json` (any of
   `--root-key`, `--root-threshold`, `--targets-key`, `--snapshot-key`, `--timestamp-key`,
   `--root-expires`). The draft waits in `root-draft/`, invisible to clients.
2. Sign: a threshold of the **current** root keys and a threshold of the **next** root keys
   run `4eve dist sign-root`; a retiring holder's signature counts for the current root. Once
   both thresholds are met the root moves into `metadata/`.
3. Re-sign immediately with the new keys: `refresh --key timestamp-2.pk8` if only the
   timestamp key changed, otherwise `refresh` with the targets, snapshot and timestamp keys.
   Until then installations refuse the repository (they fail closed).

Installations walk the chain of root versions from the one they trust and remember the newest,
so a mirror that hides newer root versions cannot hold them on retired keys.

* A lost or compromised timestamp, snapshot or targets key: rotate that role. After a
  compromise, review `4eve dist status` before re-signing (a stolen targets key can list a
  build) and retract anything you did not publish.
* A lost root key: while at least k root keys remain, rotate it out. With fewer than k left the
  repository can no longer change its keys: start a new repository with new root keys and ship
  its root with a new installer; installations adopt it with a new `--state` directory.
* Keep root and targets keys offline, encrypted and backed up separately; never on the host
  that serves the repository.

## Capacity model (formulas)

Decimal units. All numbers are hypotheses until measured on your hardware.

* Replica storage = unique bytes × Σ(share of bytes × copies). Example: 100 million files ×
  5 MB = 500 TB unique; 10% of bytes at 5 copies and 90% at 3 gives a factor of 3.2, so
  1.6 PB of replicas; keeping 20% free means 1.6 / 0.8 = 2 PB installed, before filesystem
  overhead, versions, derivatives, indexes, growth and staging.
* Transfer seconds = bytes × 8 / (nominal bit/s × observed utilization). Example: 500 TB at
  1 Gbit/s and 70% utilization ≈ 5.7 million s ≈ 66 days of ideal continuous transfer.
* Scrub budget per day = custody bytes / policy window in days. Example: 2 TB over 90 days
  ≈ 22 GB per day of full reads, on top of repair and restore traffic.

`4eve capacity` computes these from stated assumptions and repeats inputs, formulas and what
is not included (filesystem overhead and parity, versions and derivatives, growth and staging,
repair traffic and media logistics). The specification's example:

```sh
4eve capacity --files 100000000 --average 5MB --tier 10%:5 --tier 90%:3 \
  --committed 1.5PB --volunteer 1PB --cost storage_tb_month=2 --cost staff=12000
# replica factor 3.200, replica storage 1.600 PB, installed (20% free) 2.000 PB,
# first full copy 66.1 days at 1 Gbit/s and 70%, committed shortfall 500 TB
```

* `--tier SHARE:COPIES` (shares of bytes add to 100%), `--free-percent`, `--link-bps`,
  `--utilization-percent`, `--paths` (independent network paths used at once),
  `--failed-percent` (transfers repeated), `--read-rate` and `--scrub-days` (full-read cycle).
* `--committed` is capacity backed by agreements; `--volunteer` is reported but never counted
  toward the target. Size the committed capacity, and a twelve-month continuity budget for it,
  before expanding (GOVERNANCE.md).
* `--cost NAME=RATE`: `storage_tb_month` (per installed TB), `replica_tb_month`, `egress_tb`
  (one full copy per month), any other name is a fixed monthly amount (staff, audit, rights
  review, accessibility work, recovery exercises). No vendor prices are built in: label your
  own assumptions and their dates when you publish a plan.
* Units are decimal (kB, MB, GB, TB, PB); binary units are refused rather than converted.

Measured benchmarks for this machine are in `docs/BENCHMARKS.md`.