# ADR-0012: Multi-party approval through proposals; in-band delegations authenticated by custodians

Status: accepted (2026-12-24)

**Context.** The specification asks for a configurable k-of-n custodian policy (3 of 5 proposed)
that is explicitly provisioned and never simulated on one machine as institutional
independence, and for delegated routine publishing, rotation and revocation (SY-08).

**Decision.**

* A collection's threshold applies to every release and to every change of its custodians.
  The workspace never publishes a partially signed release: it opens a **proposal** holding the
  exact bytes to sign. Custodians sign locally or on their own devices (exported proposal,
  `4eve sign`, detached signature attached by the coordinator). Before publishing, the release
  is rebuilt from the workspace and must match the signed bytes exactly; otherwise the proposal
  is stale and custodians propose again.
* A custodian change is a transition release that needs k signatures of the current set, k' of
  the next set and every incoming custodian, so it verifies under both trust references.
* A **delegation** (`4eve.delegation/1`) lets one publisher key sign routine releases alone for
  a bounded period and scope. It is signed by k custodian keys in a distinct context
  (`4eve/delegation-signature/v1`) and travels with every release the delegate signs, so
  readers need no new trust reference for each delegation. Revocation lists the delegate key as
  `delegate` with `revoked_at` in the trust reference.

**Alternatives.** Listing delegate keys in trust references (every delegation would require
redistributing references out of band, which pushes readers to trust whatever arrives with a
bundle). Threshold signature schemes such as FROST (one aggregate signature, but new
cryptography, a dealer or distributed key generation, and no support in the independent
verifier's library). Rebuilding a release at each signature (custodians could sign different
bytes). Majority votes among peers (rejected by the specification).

**Consequences.** Both verifiers implement the delegation rules (TRUST.md §6.4) with public
vectors. A compromised delegate can sign releases dated within its period until readers receive
the revoking reference, so periods stay short (at most 366 days in the tooling). Whether
custodians are independent people and institutions remains a governance fact.
