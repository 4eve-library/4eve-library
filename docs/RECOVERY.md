# Recovery runbooks

Prerequisites: the `4eve` CLI or, without it, Python 3 with the `cryptography` package and
the recovery kit shipped in every bundle (`recovery/RECOVERY.txt`,
`recovery/four_eve_recovery.py`, `recovery/reader.html`). Always obtain the trust reference
(`trust.json`) and its fingerprint **independently of the copy you are checking**.

Exit codes: 0 ok, 3 verification failed, 4 incomplete, 5 denied, 6 conflict or busy,
7 insufficient resources, 8 destination exists, 10 interrupted (`spec/v1/error-codes.json`).

```mermaid
flowchart TD
  D[Damage suspected] --> A{Workspace still available?}
  A -- yes --> P[4eve repair plan]
  P -- repairable --> R[4eve repair run --as ...]
  P -- unrepairable --> S[add --source with another copy]
  S --> R
  R --> V[4eve audit --collection ... --full]
  A -- no --> X[4eve restore --source A --source B --trust T --output NEW]
  X -- complete --> V2[4eve verify NEW --trust T]
  X -- items missing --> Y[--salvage: labeled partial copy + missing list]
```

## 1. Corruption detected (scenario A08)

Symptoms: `4eve audit --collection <c> --full` or `4eve custody scrub` exits 3 or 4;
`custody status` shows `damaged > 0`; the node refuses a file whose checksum fails.

1. `4eve repair plan --collection <c> --root <workspace>` — lists every missing or damaged
   copy (signed manifest, segments, authenticated files, published objects, custody copies,
   and the active release's signatures and delegation), the verified source for each, the
   ranking and the space needed. Nothing is written. No manifest digest covers signatures
   and delegations, so the workspace records their digests and an exact copy under
   `state/authentication/` when it publishes a release; repair restores them from another
   copy with the same digest or from that record.
2. `4eve repair run --collection <c> --as <curator-or-operator> --root <workspace>` —
   reserves space for all writes first, writes verified copies atomically, moves damaged
   files to `state/quarantine/` as evidence, re-reads every repaired file and records
   `repair.completed` in `4eve events`.
3. Exit 4 `CUSTODY_UNREPAIRABLE`: no verified copy is available locally. Other published
   bundles in the same workspace are searched automatically. Otherwise mount another copy
   (exported media, a partner's copy) and add `--source <path>`; its bytes are used only if
   their SHA-256 equals the digest this workspace already trusts. Restricted items exist
   only in custody: for them, `--source` may point at a backup of the workspace's `vault`
   directory (same `objects/sha256/…` layout).
4. Confirm with `4eve audit --collection <c> --full` (exit 0).

Never edit or "fix" release files by hand: a manifest is accepted only with the exact digest
recorded when it was signed. Keep quarantined evidence according to your retention policy.

## 2. Disk exhaustion

`repair run` and `restore` check free space with headroom before writing and fail with
`INSUFFICIENT_SPACE` (exit 7) without changing anything. Free space or choose another
destination volume, then run the same command again. Interrupted restores keep a staging
directory: continue with `--resume` or remove it with `--discard-staging`.

## 3. Accidental deletion of a workspace or bundle

The workspace is not needed to recover published material.

```powershell
4eve restore --source E:\copy-a --source F:\copy-b --trust .\trusted-reference --output .\restored
4eve verify .\restored --trust .\trusted-reference
4eve serve --root .\restored
```

The restorer authenticates every manifest, picks the newest authenticated release, takes
each file from whichever copy has a valid one, refuses an existing destination, stages and
verifies before publishing, and rebuilds the search index. With `--salvage` it produces a
clearly labeled partial copy and a missing list when some items have no valid copy anywhere.
Lost custody-only material (restricted items that are never in public bundles) needs the
operator's own offline custody copies.

`4eve custody media list` (if the workspace survives) names every registered offline copy,
its release and when it was last read in full: start with current ones.

On a computer whose node still runs with `--admin`, the curator workspace's **Restore**
section runs the same restore step by step (`docs/CURATOR.md` §9):

1. **Trusted reference.** Give the path of a `trust.json` (or its folder) obtained separately
   from the copies. The wizard shows its fingerprint, label, date and each collection's keys;
   confirm that you compared the fingerprint with one published through another channel.
2. **Copies.** Add each copy; every file is read. Each copy is listed with its outcome,
   release and valid, missing and damaged files. A damaged copy stays useful: the restore
   takes each file from whichever copy has a valid one.
3. **Restore.** Choose a new or empty folder (and, if you accept it, a labeled partial
   salvage); after confirmation the bundle is written, verified and indexed, and the wizard
   shows the commands that check it with the independent verifier inside it and serve it.

The workspace's collections are not changed (the request is recorded in the audit log).
Without a running node, use the commands above.

## 4. Without the 4Eve software (clean computer)

```sh
python recovery/four_eve_recovery.py fingerprint trust.json
python recovery/four_eve_recovery.py verify <copy> --trust trust.json
python recovery/four_eve_recovery.py list <copy> --trust trust.json
python recovery/four_eve_recovery.py read <copy> "<title or edition id>" --trust trust.json
python recovery/four_eve_recovery.py html <copy> --output <reading-copy> --trust trust.json
python recovery/four_eve_recovery.py restore --source <copy-a> --source <copy-b> --trust trust.json --output <new-folder> [--salvage]
python recovery/four_eve_recovery.py extract <bundle> --trust trust.json --output <new-folder>
```

The independent tool (Python standard library plus `cryptography`, written from the
specification without the Rust core) verifies, reads, restores and extracts:

* `restore` follows INTERCHANGE §9 exactly as `4eve restore` does: manifests and detached
  signatures are pooled from every copy, the highest authenticated release is chosen
  (equivocation and conflicting releases are refused, the rollback floor applies), each file
  is taken from the first copy whose size and SHA-256 match, written to a staging folder,
  re-read, verified as a whole and only then renamed into place. A release that still
  contains a withdrawn item or an object without a permanent `offline_export` grant is
  refused before anything is written (exit 5). Gaps fail with `RESTORE_INCOMPLETE` (exit 4)
  unless `--salvage` asks for a labeled partial copy. `local/restore-report.txt` names the
  copy that supplied each file. The two restorers publish byte-identical bundles apart from
  `format.json`'s generator (`conformance.rs`, `recovery_fixture.rs` step 7).
* `extract` writes only included files whose digest verified, named by artifact id, with
  `catalog.json` and `catalog.csv` (titles, languages, contributors, rights statements and
  attributions, digests) for import into another system. The output is a working copy, not
  a bundle: keep the bundle and its trust reference as the authenticated source.

To combine copies entirely by hand, follow `recovery/RECOVERY.txt` step 3. `recovery/reader.html`
opens text editions in a browser.

## 5. Rollback attempts and withdrawn material

A trust reference exported after release *n* refuses any copy whose newest release is older
than *n* (`RELEASE_ROLLBACK`), in verification and in restore, so an old copy cannot
re-publish something withdrawn later. History below the floor inside a current copy is still
verified by signature (vector `valid-history-below-floor`). A withdrawn item cannot be
re-approved, is not carried to successors, and its bytes are not repaired into custody
unless an operator passes `--include-withdrawn` deliberately. Tested by
`stewardship.rs` › `rollback_never_restores_a_withdrawn_item`.

## 6. Key loss, compromise and operator exit

* **Outgoing curator available:** planned handoff (`docs/SUCCESSION.md` §1).
* **Key lost, other curators available:** a remaining curator hands off to a new identity;
  publish the new trust reference. Releases signed earlier stay verifiable.
* **Key compromised or lost, another curator available:**
  `4eve collection revoke <c> --curator <name> --reason-code KEY_COMPROMISED --as <other>`
  removes the curator, marks the key `revoked_at` in exported references and signs a fresh
  release with the remaining authority. Export and deliver the new reference; readers who
  keep an older reference still trust the key and cannot detect its misuse.
* **No authority left:** succession (`docs/SUCCESSION.md` §2). Keep the last verified
  release pinned and readable.

## 7. Concurrent operations

Writers take an exclusive workspace lease (an operating-system file lock released when the
process exits, so a crash leaves no stale lease). A second writer fails fast with
`WORKSPACE_BUSY` (exit 6) naming the operation and process that holds it.

## 8. Failed software update, network loss, policy disputes

Application updates are verified with TUF before anything is written
(`docs/OPERATOR.md`, application updates). Never bypass a refusal: it means the copy in hand
cannot be trusted, not that the check is wrong.

| Symptom | Meaning | Action |
| --- | --- | --- |
| `UPDATE_VERIFICATION_FAILED` | A signature, threshold, hash or length does not match: damaged media, a tampered mirror, or a trusted root from another repository | Do not install. Obtain another copy, compare `4eve update check` against a second mirror, report it to the publisher with the message |
| `UPDATE_EXPIRED` | The copy is older than its timestamp allows: a frozen mirror or old media | Obtain a current copy. An offline site that knowingly uses older media may add `--allow-expired` (signatures, hashes and rollback protection still apply) |
| `UPDATE_ROLLBACK` | The copy is older than one this installation already accepted | Use the newest copy; an old copy cannot be made current |
| `UPDATE_DOWNGRADE_REFUSED` | The version is older than the installed one and not recommended | Use `--allow-downgrade` only for a deliberate local rollback |
| `UPDATE_NOT_IN_ROLLOUT` | Staged rollout has not reached this installation | Wait, or choose the version explicitly with `--version` |
| `UPDATE_ROOT_INCOMPLETE` (publisher) | Root metadata lack signatures | Collect the remaining `4eve dist sign-root` signatures |

* **The new program fails its smoke test** (`4eve doctor`, `4eve audit --collection <c>`,
  `/api/v1/health/ready`): stop the node, restore the kept previous program, start it and
  verify again. Report the failure; the publisher promotes the previous version (a sanctioned
  rollback for every installation) and retracts the defective one.
* **An installation was interrupted:** the previous program was kept; restore it.
* **A publication was interrupted** (publisher): rerun the command. Clients keep using the
  previous publication until `timestamp.json` is replaced, which happens last.
* **The update state is lost or damaged:** it is rebuilt from the shipped trusted root on the
  next check. Until then the installation has forgotten what it saw, so compare against two
  independent copies before installing.
* **Update keys lost or compromised:** rotate them (`docs/OPERATOR.md`, rotation). With fewer
  than the root threshold of root keys left, a new repository and installer are required.
* Network loss does not affect reading, verification, export or restore, which are local;
  updates travel on removable media just as well.
* Rights disputes: hold or withdraw the item (`docs/CURATOR.md` §4); disputed records deny
  every action until resolved (`docs/RIGHTS.md`).

## 9. Federation: partitions, conflicting releases, lost partners

Followed collections are verified copies kept by pulling (`spec/v1/SYNC.md`,
`docs/OPERATOR.md`, federation). Every situation below leaves the copy in use readable and
verifiable.

| Situation | What the node does | What a person does |
| --- | --- | --- |
| Sources unreachable (exit 10) | Keeps the release in use; the sources are *unknown*, not lost | Nothing urgent. On reconnection the newest release is authenticated first and its withdrawals apply before anything new is fetched, served or shared (drill A05) |
| Conflicting releases (exit 6, `frozen`) | Freezes that feed only, keeps every version under `state/feeds/<id>/evidence/`, keeps serving the release in use | Confirm the right version with the curators through another channel; `4eve follow resolve <name> --accept <sha256>` or `--trust <new reference>`; never decide by the number of sources (drill A06) |
| New keys (exit 3, `needs_trust`) | Waits at the last release its reference authenticates | Obtain the new reference independently (a handoff or revocation happened), compare its fingerprint, `4eve follow trust` |
| A partner's copy damaged | `placement status` shows it `corrupt` and no longer counts it | The partner runs `4eve audit --collection <name>` (damaged files are quarantined) and `4eve follow sync` (`repaired`) |
| A provider hosting several nodes fails | Their copies become `inaccessible` (unknown, not lost); collections that depended on them turn `critical` or `last_verified_copy` | `4eve placement loss` shows what remains recoverable and `4eve placement plan` which collections to act on first; ask an operator at an independent provider to follow the collection, and export to media (drill A07) |
| An institution disappears with its keys and infrastructure | Mirrors keep serving and verifying the last authenticated release; nothing depends on the lost node | Continue publishing as a successor collection from a verified mirror (`4eve collection succeed --from mirrors/<name>`, `docs/SUCCESSION.md`); readers choose to trust the successor's new reference (drill A15) |

## 10. Exercise log

The decisive exercise (founding organization gone, clean machine, independent librarian) is
automated as `crates/cli/tests/recovery_fixture.rs` and `stewardship.rs` (A08, A09). The
federation drills — a 90-day partition, conflicting releases, the loss of a provider hosting two
nodes, and an institution that disappears — run with three or more isolated nodes in
`crates/cli/tests/federation.rs` and write their verification logs to `target/drills/`.
The restore exercise (A14) on a second platform is scripted as
`scripts/exercises/restore-exercise.sh COPIES TRUST FINGERPRINT WORK`: it follows
`recovery/RECOVERY.txt` with only the documented tools and records the machine, each step's
exit code and time, verified counts, missing objects and deviations in `WORK/exercise.json`.

| Date | Machine | Copies | Result |
| --- | --- | --- | --- |
| 2026-12-24 | Ubuntu 24.04 in WSL2 (kernel 6.18) on the Windows reference machine (i9-14900K, 16 threads visible); Python 3.12.3 with cryptography 41.0.7; the Linux build of `4eve` | made on Windows by `4eve demo` and carried over as files: A without river.txt, B with lamp.txt altered, C with a tampered manifest | fingerprint matched; A incomplete, B invalid, C invalid (refused as a source); the independent Python tool restored all 3 objects (1,620 bytes) taking river.txt from B; result valid; the first book (Lamp) was read 3.6 s after the start, 4.5 s in total; `4eve restore` produced identical files; no deviations |

This is a second platform, not separate hardware or an independent institution: a
librarian's own machine remains to be exercised.
