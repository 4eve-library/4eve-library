# ADR-0013: Application updates through TUF with the `tough` library

Status: accepted (2026-12-24)

**Context.** The specification requires application updates to be protected separately from
publication updates, using an established framework such as TUF, with staged rollout, trusted
rollback procedures and an independent offline installation path (SY-10, SEC-07; M3 "signed
package updates").

**Decision.**

* Updates are distributed as a standard **TUF 1.0 repository** (root, targets, snapshot,
  timestamp roles; consistent snapshots). The reference tooling uses
  [`tough`](https://github.com/awslabs/tough) (awslabs, MIT/Apache-2.0) for repository editing,
  signing and client verification; nothing in the update path is custom cryptography.
* Update keys are separate from collection keys. Root keys are Ed25519 (PKCS#8 files usable with
  standard TUF tooling), held offline, k of n; `4eve dist sign-root` adds signatures one holder
  at a time. Targets, snapshot and timestamp keys sign each publication.
* Targets carry 4Eve metadata in TUF `custom`: version, channel, platform, an optional staged
  rollout percentage and whether the publisher recommends the version. A client installs the
  recommended version for its channel and platform; a lower version is accepted only when the
  signed metadata recommends it (a sanctioned rollback) or with an explicit `--allow-downgrade`.
* Staged rollout is deterministic and private: each installation draws a random identifier
  once, kept in its own update state, and is included when SHA-256(identifier, version) falls
  under the published percentage. Nothing is reported to the publisher.
* Clients keep TUF state (the newest verified metadata) in a datastore, so metadata rollback is
  refused, and enforce expiry, so a frozen mirror is refused. The repository is a plain
  directory: copying it to removable media is the independent offline installation path.
* Verification starts from the newest root the installation verified before (kept in its
  state), not only from the shipped root: `tough` persists the newest root but begins from the
  root it is given, and a mirror hiding newer root versions could otherwise hold a client on
  retired keys, where the cached newer timestamp no longer verifies and its rollback check is
  skipped.
* Keys change through new root versions. `4eve dist rotate` drafts version N+1 in
  `root-draft/`, outside `metadata/`, so mirrors never serve a root that clients would reject;
  holders sign it with `sign-root` until a threshold of both the current and the next root
  keys is met, and it then moves into `metadata/`. A publisher verifies existing metadata under
  the root version that signed it (a transport that hides newer roots) and re-signs every role
  with the new keys.
* Routine renewal re-signs only the timestamp (`4eve dist refresh` with the timestamp key) when
  snapshot and targets metadata still verify under the newest root. Default expiries: root 365,
  targets 180, snapshot 90 and timestamp 30 days.
* A defective or compromised build is retracted from the signed targets (`4eve dist retract`);
  the recommended version cannot be retracted, so a rollback is always promoted first.
* Writes are ordered so that an interruption never damages what clients use: the artifact is
  verified while copied into `targets/` (a partial copy is replaced on retry), versioned
  metadata follow, and `timestamp.json` is written last and atomically.
* The client verifies and writes the artifact; it does not replace a running program.
  Installation, smoke test and rollback to the kept previous binary follow docs/OPERATOR.md.

**Alternatives.** Reusing collection release signatures (mixes publication and software
authority, no snapshot/timestamp freeze protection). A custom update manifest (would be new
security-critical code). `rust-tuf` (`tuf` crate; pre-release for years). Sigstore (needs online
transparency services, which contradicts the offline path).

**Consequences.** `tough` brings `aws-lc-rs` (C and assembly) into the build; it builds here with
the MSVC toolchain. TUF expiry uses the device clock, so the simulated clock does not apply to
update checks. Clients read a repository from a directory, a `file://` URL or an `https://`
address through a small `tough` transport over the `ureq` client already used for sync (not
`tough`'s `http` feature, which would bring a second HTTP stack); plain HTTP only on this machine
or when the operator allows it, and no redirects. Project root keys and their holders are an owner
decision; until then only test and demo repositories exist. Losing more than n − k root keys
cannot be repaired inside a repository: a new repository and installer are needed, which is why
root keys are held offline by different people. Evidence: `crates/cli/tests/updates.rs`.
