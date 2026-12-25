# Trust model, signatures and succession (version 1)

## 1. Principles

* Trust is **bootstrapped from a reference that the operator obtains separately** from the
  bundle it verifies (paper, a different medium, a separate institution). A key that arrives
  only inside a bundle is never trusted for that bundle.
* A content checksum proves integrity, not authenticity or authorization. Authenticity comes
  from signatures by trusted keys or from a digest pinned in the trust reference.
  Authorization comes from reviewed rights records.
* There is no global key, no central registry and no blockchain. Each collection has its own
  feed of monotonically numbered releases signed by its curators.

## 2. Trust reference (`trust.json`, schema `4eve.trust/1`)

```json
{"schema": "4eve.trust/1", "label": "...", "created": "2026-12-24T00:00:00Z",
 "anchors": [{"collection_id": "col_...", "collection_title": "...",
   "keys": [{"key_id": "ed25519:<32 hex>", "public_key": "<64 hex>", "name": "...",
             "roles": ["release"], "valid_from": null, "valid_until": null, "revoked_at": null}],
   "threshold": 1,
   "pinned_release": {"sequence": 1, "sha256": "<release.json digest>"},
   "min_sequence": 1}]}
```

* `key_id` MUST equal `ed25519:` + the first 32 hex characters of SHA-256(raw 32-byte key)
  (`TRUST_INVALID` otherwise). `threshold` ≥ 1. An anchor needs keys or a pinned release.
* **Roles.** A key whose `roles` contains `release` (or whose `roles` list is empty) is a
  **custodian key**: its signatures count toward `threshold`, for release manifests and for
  delegations (section 6.4). A key listed only as `delegate` is a publisher key that the anchor
  names so that it can be revoked; it never counts toward the threshold. Other role values are
  ignored.
* The **fingerprint** of a trust reference is the SHA-256 of its exact bytes
  (`4eve trust fingerprint`, `four_eve_recovery.py fingerprint`). Publish it separately.

## 3. Signing procedure (non-circular)

1. Produce the exact bytes of `releases/<n>/release.json` (it never contains signatures).
2. Sign `UTF-8("4eve/release-signature/v1") || 0x0A || bytes` with Ed25519 (RFC 8032, pure).
3. Store `{schema, algorithm: "ed25519", context, key_id, public_key, signed_path:
   "releases/<n>/release.json", signed_sha256, signature, created}` as
   `releases/<n>/signatures/<key_id with ':' replaced by '-'>.json`.

Custodian signatures over a delegation (section 6.4) use the same document format with the
context `4eve/delegation-signature/v1` and `signed_path: "delegation.json"`. The two contexts
separate the purposes: a signature over a delegation never verifies as a release signature and
vice versa (vector `invalid-delegation-replayed-context`).

Implementations MUST use established libraries (the reference uses `ed25519-dalek` with
strict verification; the independent verifier uses PyCA `cryptography`).

## 4. Authenticating a release against an anchor

Let `d` = SHA-256(manifest bytes).

1. `release.collection.id` ≠ anchor → error `TRUST_NO_ANCHOR`.
2. `min_sequence` present and `sequence < min_sequence` → error `RELEASE_ROLLBACK`. The floor
   applies to the **active** release (the highest sequence present, or the release a restorer
   or node is about to activate). Earlier releases carried as history are authenticated with
   the same anchor *without* the floor: they are evidence of succession, not a rollback
   (vector `valid-history-below-floor`). A restorer whose newest authenticated release is
   below the floor refuses with `RELEASE_ROLLBACK`.
3. `pinned_release.sequence == sequence`: if `pinned_release.sha256 == d` the pin is
   satisfied, else error `TRUST_PINNED_DIGEST_MISMATCH` (altered inventory).
4. For each signature file (sorted by name): unparseable, wrong schema, algorithm or context
   → warning, ignored. Let *trusted* mean that `public_key` equals a key of the anchor.
   * `signed_path` or `signed_sha256` differs from this manifest → `SIGNATURE_DIGEST_MISMATCH`
     (error if trusted, warning otherwise).
   * Not trusted, or trusted but not a custodian key (listed only as `delegate`) → warning
     `SIGNATURE_UNTRUSTED_KEY` (unless step 6a accepts it as the delegate's signature).
   * Signature does not verify → error `SIGNATURE_INVALID`.
   * Key revoked → warning `SIGNATURE_KEY_REVOKED`; release `created` outside
     `valid_from..valid_until` → warning `SIGNATURE_KEY_EXPIRED`. Neither counts.
   * Otherwise the key counts once toward the threshold.
5. A trusted key that appears with two or more different `signed_sha256` values for this
   release → error `SIGNATURE_CONFLICT` (equivocation; freeze the feed). The same applies to the
   delegate key of an accepted delegation.
6. If fewer distinct custodian keys than `threshold` counted:
   a. if `releases/<n>/delegation/delegation.json` is present, check it as in section 6.4. When
      the delegation authenticates, the release lies within its period and scope, and a
      signature file in `releases/<n>/signatures/` by its delegate key verifies over this
      manifest, the release is authenticated **by delegation**. Otherwise the delegation's
      errors are reported (`DELEGATION_INVALID`, `DELEGATION_EXPIRED`,
      `DELEGATION_SCOPE_EXCEEDED`, `DELEGATION_REVOKED`).
   b. if neither the delegation nor the pin authenticates the release → error
      `SIGNATURE_MISSING` (no signature files) or `SIGNATURE_THRESHOLD_NOT_MET`.
7. The release is authenticated if (threshold met, delegation accepted or pin satisfied) and no
   error occurred. Reports name the method: `signatures`, `delegation`, `pinned_digest`, or
   their combination.

**History in a bundle.** Verifiers authenticate the active release (the highest sequence)
first and then walk down the predecessor links. An earlier release whose manifest digest
equals the `predecessor.sha256` of an already authenticated release is **authenticated
through the chain**, without evaluating its own signatures: it stays verifiable after its
signer is retired or revoked (vector `valid-history-signed-by-revoked-key`). Any other
release present in the bundle must authenticate by its own signatures under the anchor
without the rollback floor; otherwise its errors are reported (vector
`invalid-history-forged-by-revoked-key`). Restorers apply the same rule when choosing which
history to carry.

## 5. Conflicts across copies

Two different manifests for the same sequence that both authenticate are a conflict
(`RELEASE_CONFLICT`). Restorers and sync MUST freeze that feed, preserve both manifests as
evidence and continue unrelated collections. A pinned digest in the trust reference resolves
the conflict explicitly. Majority votes among unknown peers are never used.

## 6. Rotation, revocation, thresholds and delegation

### 6.1 Rotation

Publish a new trust reference listing the new key (and the old key with a `valid_until`),
deliver and fingerprint it separately, then sign new releases with the new key. A replacement
key is never accepted only because a release signed by it says so. The reference tooling does
this with a transition release signed under both the current and the next rule
(`4eve collection handoff`, `4eve collection custodians`).

### 6.2 Revocation

Set `revoked_at` in the trust reference; no signature by that key counts. Releases already
verified and pinned remain readable through their pin, and history keeps verifying through the
predecessor chain of a later release signed by a trusted key. The reference tooling revokes with
`4eve collection revoke`, which a *different* curator runs and which immediately proposes a fresh
release under the remaining authority. If fewer custodians than `threshold` remain, the
collection can no longer publish and continues as a successor (section 7).

### 6.3 Thresholds and multi-party approval

`threshold: k` with `n` custodian keys requires k distinct valid custodian signatures. The
proposed policy for high-impact collections is 3 of 5 custodians held by different people and
institutions. Simulating five signers on one machine does not establish institutional
independence; the reference tests do so only to exercise the mechanism.

The reference tooling never publishes a partially signed release. A release (or a custodian
change, or a delegation) is first a **proposal** holding the exact bytes to sign; custodians sign
it locally or on their own devices (`4eve proposal export`, `4eve sign`, `4eve proposal attach`).
It is published only when the rule is met, after rebuilding it from the workspace and checking
that the bytes are unchanged (otherwise `PROPOSAL_STALE`). A transition that changes the
custodians or the threshold needs k signatures of the current set, k' of the next set, and the
signature of every incoming custodian, so it verifies under both the previous and the next trust
reference.

### 6.4 Delegated routine publishing

Custodians may authorize one **delegate** key to sign routine releases alone for a bounded
period, without convening k custodians for each release. The authority is a delegation document
(schema `4eve.delegation/1`, `spec/v1/schemas/delegation.schema.json`):

```json
{"schema": "4eve.delegation/1", "collection_id": "col_...",
 "delegate": {"key_id": "ed25519:<32 hex>", "public_key": "<64 hex>", "name": "publisher"},
 "scope": "routine-release", "audiences": ["public"], "after_sequence": 4,
 "valid_from": "2026-03-01T00:00:00Z", "valid_until": "2026-05-31T00:00:00Z",
 "created": "2026-03-01T00:00:00Z"}
```

Each release the delegate signs carries the delegation and the custodians' signatures over it in
`releases/<n>/delegation/delegation.json` and `releases/<n>/delegation/signatures/*.json`, so the
release directory is verifiable on its own and restorers copy it with the release. A verifier
accepts the delegation for release R only if **all** of the following hold:

1. The document parses as `4eve.delegation/1` (`DELEGATION_INVALID`; an unsupported major version
   is `SCHEMA_UNSUPPORTED_VERSION`), names the anchor's collection, has scope `routine-release`,
   a non-empty audience list, `valid_from ≤ valid_until`, and a delegate `key_id` that matches its
   public key (`DELEGATION_INVALID`).
2. At least `threshold` distinct **custodian** keys of the anchor signed its exact bytes in the
   context `4eve/delegation-signature/v1`, each valid at the delegation's `created` time under
   the rules of section 4 step 4 (`DELEGATION_INVALID` with "k of n required custodian
   signatures"). Keys that arrive with the delegation are never trusted on their own.
3. The anchor does not list the delegate key with `revoked_at` (`DELEGATION_REVOKED`).
4. `R.audience` is in `audiences`, `R.sequence > after_sequence`, and `R.successor_of` equals the
   delegation's `successor_of` (both absent, or identical) (`DELEGATION_SCOPE_EXCEEDED`).
5. `valid_from ≤ R.created ≤ valid_until` (`DELEGATION_EXPIRED`).
6. A signature by the delegate key in `releases/<n>/signatures/` verifies over R's manifest
   (`DELEGATION_INVALID`: "the delegate did not sign this release").

Delegation does not change what a release may contain: rights, withdrawals and every other
check of the bundle apply unchanged. Trust changes (keys, thresholds, succession) are never
delegated. **Limits:** a delegate who still holds its key can sign releases dated within its
period until readers receive a trust reference that revokes it; keep periods short (the
reference tooling issues at most 366 days) and use `min_sequence` pins after a revocation.
Releases that a revoked delegate signed earlier stay verifiable through the predecessor chain of
a later custodian-signed release (section 4).

Vectors: `valid-delegated-release`, `invalid-delegation-under-threshold`,
`invalid-delegation-replayed-context`, `invalid-delegation-expired`, `invalid-delegation-scope`,
`invalid-delegate-revoked`, `invalid-delegate-key-not-custodian`; thresholds:
`valid-threshold-two-of-three`, `invalid-threshold-not-met`.

## 7. Succession

If the original signing authority is unavailable and no authorized recovery procedure exists,
the last verified release stays readable (pin it). A successor creates a **new collection with
its own keys** whose releases carry `successor_of: {collection_id, release: {sequence, sha256},
statement}` linking to the prior authenticated release, subject to rights. Readers decide
explicitly whether to trust the successor's trust reference. Authorship and history of the
original collection are preserved unchanged. See `docs/SUCCESSION.md`.

## 8. Test identities

Public test vectors use deterministic keys derived from public labels
(`SHA-256("4eve/test-vector-key/v1\0" + label)` as the Ed25519 seed). They are public and
MUST never be trusted. Production workspaces refuse to sign with them.
