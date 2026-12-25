# Rights and permissions

This guide describes how 4Eve Library decides what may be done with each item. It is an
engineering description, **not legal advice**. Before any public launch, qualified reviewers
must check copyright, preservation exceptions, contracts, accessibility, privacy, retention
and intermediary obligations for each jurisdiction and operator. The software encodes no
global copyright-expiration formula and claims no universal compliance.

## 1. Rights records

Every edition (or work, or individual artifact) needs an approved rights record before
anything happens with it. A record states a `basis` (for example `permission`,
`public-domain-claim`, `license`, `test-only` or `unknown`), a human-readable `statement`,
an optional `license` and `attribution`, a `review` (status, reviewer, date, reason code)
and a list of **grants**. Each grant names:

| Field | Meaning |
| --- | --- |
| `actions` | `hold`, `copy`, `preserve`, `index`, `display_metadata`, `read`, `lend`, `download`, `peer_distribute`, `offline_export`, `transform`, `ocr`, `translate`, `machine_process`, `train` (`crates/core/src/model.rs` › `action`). |
| `audience` | `public`, or a named audience such as `institution:reading-room`. |
| `purposes` | Optional list (for example `research`, `test`, `demo`); empty means any purpose. |
| `territories` | ISO 3166-1 codes, or `*` for worldwide. |
| `valid_from`, `valid_until` | Optional time limits (UTC). |
| `conditions` | Conditions shown to the reader (for example attribution wording). |

## 2. Evaluation (policy version `4eve-policy/1`)

Implemented in `crates/policy`, decided per action for a context (audience, purpose,
territory, operator, clock):

1. **Withdrawn** items deny every action (`WITHDRAWN`).
2. The **most specific** records apply: artifact-level records replace edition-level ones,
   which replace work-level ones. A public record for one edition never grants use of other
   bytes, even identical ones.
3. No record → `RIGHTS_NO_RECORD`. Any **disputed** record → `RIGHTS_DISPUTED`. No approved
   record → `RIGHTS_REVIEW_PENDING`. Approved but basis `unknown` → `RIGHTS_UNKNOWN`.
4. A grant permits the action only if action, audience, purpose and territory all match.
   A territorial grant with no configured territory denies (`RIGHTS_TERRITORY_UNKNOWN`).
5. **Time-limited grants need a trustworthy clock.** Expiry is checked against the latest
   time this device has ever observed (a persisted high-water mark), so setting the clock
   back never reopens expired access; an unknown or inconsistent clock denies time-limited
   grants (`CLOCK_UNCERTAIN`) while unrestricted grants keep working offline.
6. Otherwise the most informative denial is returned (expiry before territory before
   purpose before audience) with a stable reason code and an English explanation that the
   interfaces localize.

Every interface shows the reason for a disabled action; tests cover each branch
(`crates/policy` unit tests, `node_api.rs`, e2e A03).

## 3. Publication and offline distribution

* A release lists only approved records whose rights permit `display_metadata` for the
  public audience; production workspaces never publish `test-only` material.
* Bytes are included in public bundles only with an approved, permanent, worldwide
  `offline_export` grant for the public audience. Restricted or time-limited items are
  metadata-only; their bytes stay in controlled custody, because exported files cannot be
  recalled.
* The verifier rejects bundles that include bytes without such a grant
  (`OBJECT_NOT_AUTHORIZED`, vector `invalid-unauthorized-object`).
* Withdrawals remove records and bytes from the next release and are listed by identifier
  and reason code; a rollback never restores them (`docs/RECOVERY.md` §5).

## 4. Review, cases and appeals

Imports never publish: a rights reviewer approves, rejects or holds each item with a reason;
with separation of duties the importer cannot approve.

Corrections, rights and privacy concerns, valid orders and expiry renewals are handled as
**cases** (`4eve case …`, `crates/storage/src/cases.rs`):

```mermaid
stateDiagram-v2
  [*] --> open: case open (optionally from a reader's report file; optional interim restriction)
  open --> decided: case decide (assigned reviewer; not the opener under separation of duties)
  decided --> appealed: case appeal (once)
  appealed --> decided: case decide (a different reviewer than the first decision)
  decided --> closed: case close
  closed --> closed: case redact (erase private data)
```

* **Opening.** A curator or an assigned reviewer of the collection opens a case about an
  edition, a work or a file, on behalf of a reporter. Readers do not need accounts: the web
  reader saves a report file (`4eve.case-report/1`) with a random tracking token, which the
  reader sends to the curator through any channel they trust; `case open --from-report`
  registers it. The library stores only a hash of the token.
* **Interim restriction** (`--interim`): the target is treated as *disputed* at once. Nothing
  is served, listed or found in search; it is left out of the next release; exports wait for
  that release.
* **Decision.** An assigned reviewer records an outcome (`upheld`, `partially-upheld`,
  `rejected`), an action (`none`, `withdraw`, `correct`) and a **public reason**. The
  reporter reads the outcome and public reason by presenting their token
  (`POST /api/v1/case-status`); nothing else about the case is public. Any decision ends
  the interim restriction.
* **Review.** One request for review per case (`case appeal`, also from the reader's review
  request file). It is decided by a **different** reviewer than the first decision. A review
  is the only way to **reinstate** an edition withdrawn by the case's first decision; the
  reinstatement is published by a new signed release. Plain `review approve` never undoes a
  withdrawal, and a rollback never restores one.
* **Partners.** `case notify` and `case ack` record delivery to and acknowledgment by
  participating nodes or operators. Withdrawals reach following nodes with each release
  through sync, which applies them before anything new (`spec/v1/SYNC.md`). A partner named
  by a pinned peer's node id (`ed25519:…`, see `4eve peer add`) acknowledges on its own: each
  `4eve placement check` verifies the peer's signed inventory with its pinned key, and once
  the inventory shows that the peer holds a release this workspace published (same sequence
  and SHA-256) at or after the first release that carries the case's outcome, the
  acknowledgment is entered in the case as automatic, with that release and the inventory's
  time. A notification sent while the case had nothing to publish waits for the release of
  its next outcome. An inventory that is unsigned, signed by another key, older than that
  release, or shows a release of the same number with other content proves nothing. Closing
  a case with unacknowledged notifications is allowed but recorded.
* **Privacy.** The case file (summary, reporter contact, evidence files, grounds, private
  notes) stays in the workspace (`state/node.sqlite`, `state/cases/`), is never exported or
  logged, and `case redact` erases it after closure, keeping outcomes and public reasons.
  Audit events record identifiers and outcomes only.
* **Expiry.** Time-limited grants stop working on their own (§2). `4eve rights expiring`
  lists grants that expired or expire soon so curators can renew them or plan removal; a case
  of kind `expiry` tracks a renewal.

### What takes effect immediately

| Change | Serving, search, listings, feeds | Next release | Exports |
| --- | --- | --- | --- |
| Withdrawal (`withdraw`, or a decision with action `withdraw`) | at once (`410 WITHDRAWN` for the edition) | removed, listed as withdrawn | refused until that release (`RESTRICTIONS_UNPUBLISHED`) |
| Interim restriction of an open case | at once (`403 RIGHTS_DISPUTED`) | not listed | refused until that release |
| Correction | after the next release | corrected record with a public correction note | — |
| Reinstatement on review | after the next release | listed again | — |

Copies exported or saved before a restriction cannot be recalled. The web reader treats its
saved copies as a controlled cache: whenever it reaches the library it checks a saved edition
against the current release, and removes the saved bytes from the device when the edition is
withdrawn or the library no longer allows keeping it (the permission expired, is disputed, is no
longer granted, or the rights record is gone). A denial that may be temporary (an unconfigured
territory, another purpose or audience, a pending review, an uncertain clock) leaves the copy
until the library decides. The reader's own notes are kept. While the library cannot be reached,
a saved copy opens with the date it was saved and the release whose permissions it carries, so
a reader can see how current those permissions are.

## 5. Reading permission is not training permission

Each action is granted separately: `read` never implies `machine_process` or `train`, and
`ocr`, `translate` and `transform` are distinct. The research assistant (M6, optional) uses a
text only when `index`, `read` and `machine_process` are all granted for the audience and
purpose, checks again before retrieval and before output, and never sends text to an external
processor (none exists; one would need explicit consent and an eligible grant). In the demo,
*Letters from the Delta* may be read but not machine-processed, and the reading-room copy is
machine-processable only for its institution's audience. Nothing in 4eve trains models;
`train` is never assumed from any other grant.
