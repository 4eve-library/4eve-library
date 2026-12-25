# ADR-0021: Apache-2.0 for code, CC BY 4.0 for documentation, CC0 for test data

Status: accepted (2026-12-25)

**Context.** The repository was unlicensed: nobody could legally reuse the code, implement the
format from the published schemas, or embed the test vectors. A licensing proposal (replaced by
`docs/LICENSING.md`) separated the software, the specification and documentation, the test
data, collection metadata and content, because each is reused differently. The owner approved it
before the first public release.

**Decision.**

1. **Software: Apache License 2.0** for the Rust crates, the CLI and node, the web, desktop and
   mobile apps, scripts and tools: permissive, widely accepted by institutions, with an explicit
   patent grant.
2. **Documentation and the prose of the specification: CC BY 4.0.** Schemas, OpenAPI documents and
   the error-code registry are `CC-BY-4.0 OR Apache-2.0`, so implementations can copy them next to
   their code. Implementing the specification needs no license.
3. **Test vectors, fixtures and dependency inventories: CC0 1.0**, so any test suite can embed them.
4. **Collection metadata** is licensed by each collection's curators (recommended default CC0 1.0,
   recorded in the release's `policies/`); **content** is governed by each item's rights record and
   never by these licenses.
5. Licenses are declared per path in `REUSE.toml` (REUSE specification 3.2), with the texts in
   `LICENSES/`; the root `LICENSE` is the Apache License 2.0. Manifests declare `Apache-2.0`, and
   release archives carry `LICENSE`, `LICENSES/` and `REUSE.toml`. Contributions come in under the
   license of the files they change.

**Consequences.** Institutions can adopt, fork and redistribute the software, and independent
implementations can reuse schemas and vectors freely; anyone may also build proprietary products
on it, which the permissive choice accepts. Copyleft alternatives (MPL 2.0, AGPL 3.0) were not
chosen. No trademark is registered; the licenses grant no right to suggest endorsement. The
decision and its practical meaning are in `docs/LICENSING.md`.
