# Licensing

Decided by the owner on 2026-12-25 ([ADR-0021](DECISIONS/0021-licenses.md)). Which license
applies to which path is declared once, in [`REUSE.toml`](../REUSE.toml) at the root of the
repository ([REUSE specification](https://reuse.software/spec-3.2/)); the license texts are in
[`LICENSES/`](../LICENSES).

| Part | License | SPDX identifier |
| --- | --- | --- |
| Software: Rust crates, the `4eve` CLI and node, the web, desktop and mobile apps, scripts and tools | [Apache License 2.0](../LICENSES/Apache-2.0.txt) | `Apache-2.0` |
| Documentation, guides and the prose of the specification (`docs/`, `spec/**/*.md`, README files) | [Creative Commons Attribution 4.0](../LICENSES/CC-BY-4.0.txt) | `CC-BY-4.0` |
| Schemas, OpenAPI documents and the error-code registry (`spec/v1/schemas/`, `spec/openapi/`, `spec/v1/error-codes.json`) | either of the two above, at your choice | `CC-BY-4.0 OR Apache-2.0` |
| Test vectors, fixtures and dependency inventories (`spec/test-vectors/`, `fixtures/`, `sbom/`, `docs/DEPENDENCIES.md`) | [CC0 1.0](../LICENSES/CC0-1.0.txt) (public-domain dedication) | `CC0-1.0` |

## What this means

* **Using and changing the software.** Anyone may use, copy, modify and redistribute it, also
  commercially, under the Apache License 2.0, which includes an explicit patent grant. Keep the
  license and copyright notices; mark files you changed.
* **Implementing the format.** Implementing the specification needs no license at all. Schemas
  and examples may be copied into an implementation under either CC BY 4.0 or the Apache License
  2.0, so that they can live next to the code that uses them.
* **Test vectors and fixtures** may be embedded in any test suite without conditions. The
  fixtures are original texts written for this project.
* **Attribution for the documentation:** "4Eve Library documentation, © 2026 Dragos Catalin and
  the 4Eve Library contributors, CC BY 4.0", with a link to the source and a note of changes.

## Not covered by these licenses

* **Content.** Books, scans, texts and their files are governed by each item's rights record,
  never by the software license ([RIGHTS.md](RIGHTS.md)).
* **Catalog metadata published in a collection's releases** is licensed by that collection's
  curators. The recommended default for factual catalog metadata is CC0 1.0; curators record
  their choice in each release's `policies/` files.
* **Thumbnails and other derivatives** follow the rights of the underlying work.
* **Third-party components** keep their own licenses: Source Serif 4 (SIL Open Font License 1.1,
  shipped with the web build), PDF.js (Apache License 2.0) and the dependencies listed in
  [DEPENDENCIES.md](DEPENDENCIES.md) and the CycloneDX bills of materials in `sbom/`.

## Contributions

Contributions are accepted under the same licenses as the files they change ("inbound =
outbound"): code under Apache-2.0, documentation under CC BY 4.0, test data under CC0 1.0. See
[CONTRIBUTING.md](../CONTRIBUTING.md).

## Names

"4Eve Library" is the product name. No trademark has been registered or cleared; the licenses
above do not grant rights to use the name to suggest endorsement.
