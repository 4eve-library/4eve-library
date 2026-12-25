# Governance (proposal)

Status: **proposal for the owner and future custodians.** Nothing here is adopted, legally
binding, or enforced by software beyond what is stated. Items marked *Owner decision* need a
human decision before any public launch.

## 1. Authority is per collection

* There is no universal administrator, global signing key, central domain or mandatory
  bootstrap service. Each collection has its own curators, keys, release feed, policies and
  succession rules (`spec/v1/TRUST.md`).
* A collection's authority is whoever holds the keys listed in the trust references its
  readers chose to trust, with the threshold stated there. Node operators host copies; they
  do not gain authority over content by hosting it.
* Critical decisions (publishing, withdrawing, handing off, declaring succession) apply only
  inside the collection that made them and are recorded in its audit log and releases.

## 2. Roles and onboarding

Software roles are listed in `docs/CURATOR.md` §1. Proposed onboarding for a curator:

1. Identity created on the curator's own device or keystore; never a shared key.
2. Declaration of conflicts of interest (funding, publishing interests, rights-holder ties).
3. A supervised period in a collection with separation of duties enabled.
4. Publication of the curator's key fingerprint in the next trust reference.

Proposed thresholds: one curator for small collections; **3 of 5 custodians** for
high-impact policy and trust changes in institutional collections, provisioned explicitly
with keys held by different people and institutions. Simulating five signers on one machine
does not establish independence.

The reference tooling supports this (`docs/CURATOR.md` §7): a collection's threshold is set at
creation (`--threshold`) and changed only by a transition that the current and the next
custodians sign (`4eve collection custodians`); custodians may keep their keys on their own
devices and sign exported proposals there; nothing is published until the rule is met.
Proposed practice:

* Choose n > k so that losing a key does not freeze the collection (3 of 5 tolerates two
  losses). Revoke a compromised key at once; if fewer than k custodians remain, the collection
  continues as a successor.
* **Delegated routine publishing.** Custodians may delegate routine releases (new reviewed
  items, corrections, withdrawals) to a publisher identity for a short period (proposed: 90
  days; the tooling refuses more than 366). Trust changes are never delegated. The delegate
  is a separate identity on separate infrastructure, revoked at once on suspicion
  (`4eve collection undelegate`), and the custodians review its releases.
* Publish each collection's threshold and the custodians' institutional affiliations with
  its trust reference, so readers can judge independence themselves.

## 3. Decisions, proposals and compatibility

* Changes to the bundle format, protocols or schemas follow `spec/README.md`: a written
  proposal, a new or updated public test vector, agreement of the reference and independent
  verifiers, and a compatibility note (major versions are never silently reinterpreted).
* Decision records live in `docs/DECISIONS/`. Meeting minutes and coverage reports should be
  published without personal data or reading activity: aggregate counts of collections,
  copies, verification age and repairs only (the node's `/api/v1/health` provides these).

## 4. Rights cases and appeals

Corrections, rights concerns, valid orders and appeals follow the documented case workflow
with a second reviewer (`docs/RIGHTS.md` §4, `4eve case`): reasoned decisions, one review by a
different reviewer, partner notifications and acknowledgments, and erasure of private case
data after closure. Reason codes and public reasons never contain personal data.

## 5. Custody agreements

An operator hosting copies for a collection should commit in writing to: the copy policy
(pilot: 3 complete copies, at least 1 offline; 5 for priority originals), the verification
cadence (90 days online, 180 days offline), notice before exit, handing back or destroying
restricted material, and reporting damage. Unknown independence never counts as proven
independence.

## 6. Emergency handoff and succession

Each collection records its `succession` rules at creation. Planned handoffs and successor
collections follow `docs/SUCCESSION.md`. *Owner decision:* who may declare a succession for
collections the project itself curates, and how the statement is authenticated publicly.

**Application updates.** The program's update channel is a separate authority from every
collection: a k-of-n root of update keys (ADR-0013). Its holders should be different people,
ideally at different institutions, so that the channel survives the loss of any one of them;
installations follow key rotations without a new installer. If the channel itself ends,
installations keep running the version they have, every collection stays readable and
verifiable, and a successor project ships a new trusted root with a new installer
(`docs/SUCCESSION.md` §4). *Owner decision:* who holds the project's update root keys and
which host renews update timestamps.

## 7. Funding and services

* Funding sources and material conflicts of interest should be disclosed publicly.
* Paid hosting, managed preservation, digitization, enterprise search, research compute,
  hardware and support stay outside the public core and are disabled in recovery tests.
  Ordinary public reading never depends on payment or checkout.
* *Owner decision:* a twelve-month continuity budget for existing commitments before
  expanding.

## 8. Licensing

Decided (ADR-0021, `docs/LICENSING.md`): Apache-2.0 for the software, CC BY 4.0 for the
documentation and the prose of the specification, CC0 1.0 for test vectors and fixtures, declared
per path in `REUSE.toml`. Collection metadata is licensed by each collection's curators; content is
governed by its rights records.

## 9. Open owner decisions

| Decision | Where |
| --- | --- |
| Succession authority for project-curated collections | §6 |
| Holders of the project's update root keys; host that renews update timestamps | §6, `docs/OPERATOR.md` |
| Continuity budget and funding disclosure format | §7 |
| Jurisdictions and qualified rights review before launch | `docs/RIGHTS.md` |
