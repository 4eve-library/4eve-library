# ADR-0002: A plain directory bundle with content-addressed objects and signed manifests

Status: accepted (2026-12-24)

**Context.** An independent librarian must verify and read a collection with no network,
no database and none of the founding organization's services. Formats must stay
understandable for decades.

**Decision.** The v1 interchange profile is a normal directory (spec/v1/INTERCHANGE.md):
exact original bytes at `objects/sha256/<aa>/<digest>`; per-release manifests
`releases/<n>/release.json` that list NDJSON catalog segments and support files by SHA-256;
detached signatures beside them. Support files (README, policies, licenses, the recovery kit)
are authenticated inside each release directory, with optional top-level convenience copies
that verifiers compare byte for byte. `local/` holds disposable state that is never trusted.

**Alternatives.** OCFL as the baseline (strong versioning, but more machinery than a
recovery path should require; an OCFL mapping is planned, FMT-05). BagIt (manifest of files
without catalog semantics or signatures; planned as an interchange adapter). A single ZIP or
tar (opaque to people; kept optional as transport only). Signing every object (unneeded:
the manifest closure covers them).

**Consequences.** Any copy can be checked with `sha256sum` plus a JSON reader. Top-level
convenience copies can become stale after an interrupted commit; that is detected
(`SUPPORT_COPY_MISMATCH`) and repaired by re-installing from the authenticated copy.
