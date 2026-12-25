4Eve Library format v1 public test vectors

Each directory holds bundle/, trust.json and expected.json. A conforming verifier must
produce the expected outcome (valid, incomplete, partial or invalid) and, when a code is
given, report that code among its errors. Keys are deterministic TEST-ONLY keys derived
from public labels; never trust them for real collections.

Regenerate: 4eve spec vectors --output <new-dir>  (output is byte-identical)
Check (Python): python tools/recovery/four_eve_recovery.py vectors spec/test-vectors/v1
Check (Rust):   cargo test -p four_eve_cli --test conformance
