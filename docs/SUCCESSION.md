# Succession guide

A collection must survive its curators. 4Eve Library supports two continuity paths, both
verifiable by anyone with an independently obtained trust reference (`spec/v1/TRUST.md`).

```mermaid
flowchart LR
  subgraph Planned handoff
    A1[Release n signed by A] --> A2[Transition release n+1<br/>signed under the current<br/>and the next rule]
    A2 --> A3[Release n+2 signed by B]
  end
  subgraph Succession after loss
    P1[Predecessor's last verified release] -. successor_of link .-> S1[New collection, new id,<br/>new keys, release 1]
  end
```

| | Handoff | Succession |
| --- | --- | --- |
| When | The outgoing curator is available | The signing authority is lost (founder unreachable, keys gone) and no authorized recovery procedure exists |
| Identity | Same collection id | **New** collection id and keys |
| Old trust reference | Verifies the transition release; not later ones | Verifies the predecessor only |
| Reader action | Obtain the new reference for releases after the transition | Explicitly decide to trust the successor's reference |
| Items | Unchanged | Every carried item returns to rights review |

## 1. Planned handoff

Prerequisites: both identities exist in the workspace with the `curator` role (the incoming
key may be held on its owner's device: `4eve identity import`); the outgoing identity curates
the collection.

```powershell
4eve collection handoff demo --to bea --as ana --root .\library
4eve trust export --collection demo --output .\trusted-reference-2 --root .\library
4eve trust fingerprint .\trusted-reference-2
```

A handoff is a custodian change (`4eve collection custodians demo --add bea --remove ana`):

1. A **transition release** is proposed. It needs `threshold` signatures of the current
   custodians, `threshold` signatures of the next set, and the incoming curator's signature
   (proof that bea holds her key), so it verifies with the old trust reference and with the
   new one. With a threshold of 1 and both keys in the workspace it is published at once;
   otherwise the remaining custodians sign it (`4eve proposal sign`, or on their own devices
   with `4eve proposal export`, `4eve sign`, `4eve proposal attach`; see `docs/CURATOR.md` §7).
2. `ana` becomes a *retired* curator: the new trust reference keeps ana's key with
   `valid_until` = the transition release's creation time, so ana's earlier releases stay
   verifiable but any later release signed by ana alone is refused (`SIGNATURE_KEY_EXPIRED`
   does not count toward the threshold).
3. `ana` can no longer create releases (`ROLE_REQUIRED`), and a retired identity cannot be
   handed authority back; use a new identity instead.

Deliver the new reference and its fingerprint through an independent channel. Releases
after the transition verify only with it (`SIGNATURE_THRESHOLD_NOT_MET` with the old one).
The new reference refuses copies older than the release it pins (`RELEASE_ROLLBACK`).

Tested by `crates/cli/tests/stewardship.rs` ›
`handoff_cosigns_a_transition_and_retires_the_outgoing_key` (Rust and Python verifiers) and,
under a threshold of 2 with custodians added and retired, by `crates/cli/tests/signing.rs` ›
`custodian_changes_verify_under_both_the_old_and_the_new_reference`.

## 2. Revoking a lost or compromised key

Prerequisites: the collection has at least one other current curator whose key is in the
workspace.

```powershell
4eve collection revoke demo --curator ana --reason-code KEY_COMPROMISED --as bea --root .\library
4eve trust export --collection demo --output .\trusted-reference-3 --root .\library
```

What happens: `ana` is removed from the curators; trust references exported afterwards list
ana's key with `revoked_at`, so none of its signatures count; `bea` immediately proposes a
fresh release, so the active release never depends on the revoked key (with a threshold of 1
it is published at once; otherwise the remaining custodians sign it). Open release proposals
become stale, and delegations that relied on ana's signature are reported for renewal. If
fewer custodians than the threshold remain, the collection can no longer publish: continue
it with a successor (section 3). Earlier releases signed by
ana stay verifiable through the predecessor chain of bea's release (`spec/v1/TRUST.md` §4),
while any altered history signed with the stolen key is rejected. A curator cannot revoke
their own key (hand off instead), and revoking the last curator is impossible (use
succession). Readers who keep an older reference still trust the key: deliver the new one.

Tested by `stewardship.rs` › `revocation_needs_another_curator_and_stops_the_key_counting`.

## 3. Succession after the authority is lost (scenario A09)

Prerequisites: a copy of the predecessor's bundle (for example exported media), the
predecessor's trust reference obtained independently of that copy, a new workspace with the
successor's own identities, and a public succession statement: who continues, why, and under
which authority (for example the custodians' decision recorded in the collection's
`succession` rules).

```powershell
4eve init --root .\successor
4eve identity create carol --role curator --root .\successor
4eve identity create dan --role rights-reviewer --root .\successor
4eve collection succeed demo-continued --from E:\media\demo --trust .\trusted-reference `
  --title "Demo collection (continued)" --curator carol --reviewer dan --separation-of-duties `
  --statement "Carol continues the collection after its founding curator became unreachable; decision of the custodians' meeting of 2026-07-01." `
  --as carol --root .\successor
4eve review list --collection demo-continued --root .\successor
4eve review approve <item-id> --as dan --reason "Rights re-confirmed for the successor" --root .\successor
4eve release create --collection demo-continued --as carol --root .\successor
4eve trust export --collection demo-continued --output .\successor-trust --root .\successor
```

What happens:

1. The predecessor copy is verified with the supplied reference; an unauthenticated copy is
   refused and nothing is created.
2. A new collection with its **own identifier and keys** is created. Its releases carry
   `successor_of: {collection_id, release: {sequence, sha256}, statement}` naming the exact
   predecessor release it continues.
3. Works and editions keep their identifiers, authorship and history. Every item is staged
   with its rights review reset to `pending` and the finding `SUCCESSION_REVIEW_REQUIRED`;
   nothing is published until reviewers approve each item again.
4. Verified bytes are carried into staging; artifacts whose bytes were not in the copy are
   listed as `x-4eve-custody: not-held` (metadata only).
5. The predecessor's withdrawals stay in force: withdrawn items are not carried and are
   listed as withdrawn in the successor's releases.
6. Readers of the predecessor are **not** silently moved: the predecessor's reference does
   not verify the successor (`TRUST_NO_ANCHOR`). Each reader decides whether to trust the
   successor's reference, published with its fingerprint and statement.

The predecessor's last verified release stays readable with its own reference (pin it).

Tested by `crates/cli/tests/stewardship.rs` ›
`a09_successor_continues_after_the_founder_disappears`, including the independent Python
verifier on the successor release.

## 4. Limits and owner decisions

* Institutional independence of signers (for example 3-of-5 custodians) cannot be shown on
  one machine. The tooling supports it: thresholds per collection, custodians whose keys stay
  on their own devices (detached signatures through exported proposals), and delegated
  routine publishing with expiry and revocation. Whether the custodians are actually
  independent people and institutions is a governance fact the software cannot verify.
  Keystore and hardware-token integration is planned.
* Who may declare a succession is a governance decision (`docs/GOVERNANCE.md`); the tooling
  records the statement and the actor but cannot judge legitimacy.
* The program's update channel is not part of any collection's authority. Collections never
  depend on it: if it ends, installations keep the version they run and every collection stays
  readable, verifiable and restorable. Update keys rotate within the channel while at least the
  root threshold of root keys survives; beyond that, a successor ships a new trusted root with
  a new installer, and installations adopt it with a new update state directory
  (`docs/OPERATOR.md`, application updates).
