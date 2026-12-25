# ADR-0003: Strict JSON and deterministic generation

Status: accepted (2026-12-24)

**Decision.** Protocol JSON is parsed by a strict wrapper (duplicate keys, floats,
out-of-range integers, BOM, U+0000, non-ASCII keys, depth and size limits are errors).
Generators write sorted keys, two-space indentation, LF, final LF; NDJSON lines are compact
with sorted keys. Verification is always over exact bytes, never over re-serialized values,
so no canonicalization algorithm has to be implemented by verifiers.

**Alternatives.** RFC 8785 JCS canonicalization and signing the canonical form (forces
every implementation to canonicalize correctly; floats are notoriously hard). CBOR
(compact, but not human-readable on a clean computer).

**Consequences.** Implementations need a strict parser; Python's `json` hooks are enough
(see the independent verifier). Fractional values must be encoded as integers (for
example `score_permille`).
