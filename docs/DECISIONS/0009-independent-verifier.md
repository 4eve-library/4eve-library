# ADR-0009: An independent verifier in Python

Status: accepted (2026-12-24)

**Decision.** `tools/recovery/four_eve_recovery.py` re-implements format negotiation, strict
JSON, path rules, authentication, closure checks and outcomes from the specification,
without importing the Rust core or reading any database. Hashing and inventory checks use
only the standard library. Ed25519 uses PyCA `cryptography`; if it is missing, signatures are
reported as NOT CHECKED and verification fails closed (exit 3). The script ships inside every
release (`recovery/four_eve_recovery.py`), together with a plain-text guide and a browser
reader that works from local files.

**Alternatives.** A pure-Python Ed25519 (possible, but "never design custom cryptography"
argues for a maintained library); Go or C (less likely to be preinstalled on a librarian's
computer).

**Consequences.** Both implementations are compared on every test vector in CI; any
disagreement fails the build.
