# ADR-0006: Restore through journaled staging with verify-after-write

Status: accepted (2026-12-24)

**Decision.** `4eve restore` authenticates manifests from all sources (pooling signatures),
refuses conflicting authenticated manifests unless pinned, then copies each required item
from the first source whose size and SHA-256 match. Items are written to
`.<output>.4eve-restore-staging/` with a journal, re-read after writing, and the staging
directory is renamed to the destination only after a full verification passes. Existing
destinations are never overwritten. Interrupted restores must be resumed (`--resume`) or
rolled back (`--discard-staging`). Any gap fails the restore; `--salvage` produces a labeled
partial copy with `salvage/missing.json`.

**Alternatives.** Reading every source for every object (more evidence, double I/O; may be
added as `--thorough`). Majority voting across sources (rejected: the trusted digest decides,
not the majority). Restoring in place (rejected: unsafe on interruption).

**Consequences.** Restores need free space for one full copy plus headroom (checked first).
Provenance per item records which source supplied it and which sources failed.
