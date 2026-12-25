# ADR-0004: Ed25519 detached signatures with a context prefix; trust from separate references

Status: accepted (2026-12-24)

**Decision.** Releases are signed with pure Ed25519 over
`"4eve/release-signature/v1\n" + release.json bytes`. Trust references (`trust.json`) are
distributed separately and fingerprinted. A release is authenticated by a threshold of
trusted keys or by a pinned manifest digest. Equivocation by a trusted key is an error that
freezes the feed.

**Alternatives.** Ed25519ctx or Ed25519ph (RFC 8032 variants with a context parameter):
PyCA `cryptography` does not expose them, which would block an independent verifier built
on a mainstream library; the explicit prefix gives the same domain separation. OpenPGP or
X.509 (heavier formats and trust semantics not needed here). Minisign/signify (good tools,
but a project-specific document keeps the key identity and threshold logic explicit).

**Consequences.** Verifiers must never trust keys found inside a bundle. Key rotation and
succession require publishing a new trust reference out of band (spec/v1/TRUST.md §6–7).
