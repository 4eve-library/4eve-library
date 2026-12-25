# 4Eve Library specifications

Canonical language: English. Protocol keys and codes are never translated.

| Document | Status |
| --- | --- |
| [v1/INTERCHANGE.md](v1/INTERCHANGE.md) | Normative bundle format, encoding, path rules, verification order and outcomes. Implemented twice (Rust core, independent Python verifier). |
| [v1/TRUST.md](v1/TRUST.md) | Trust references, detached signatures, conflicts, rotation, succession. |
| [v1/DATA-DICTIONARY.md](v1/DATA-DICTIONARY.md) | Identifiers, record fields, permission model, versioning and compatibility. |
| [v1/IMPLEMENTATION-GUIDE.md](v1/IMPLEMENTATION-GUIDE.md) | How to write an independent verifier and reader. |
| [v1/schemas/](v1/schemas/) | JSON Schemas (draft 2020-12): `format`, `collection`, `release`, `signature`, `trust`, `missing-list`, records (`work`, `edition`, `artifact`, `rights`, and the `record` envelope that keeps unknown types), `personal-export`, shared `common` definitions. |
| [openapi/node-v1.json](openapi/node-v1.json) | OpenAPI 3.1 description of the local node API (`/api/v1`). |
| [v1/error-codes.json](v1/error-codes.json) | Stable error codes and exit codes (generated, drift-checked). |
| [test-vectors/v1/](test-vectors/v1/) | 31 public positive and negative vectors (generated, drift-checked). |
| [v1/SYNC.md](v1/SYNC.md) | Transport-neutral sync between nodes. **Draft**: removable-media transfer is implemented; network sync is not. |

## Using the schemas

* Schemas use relative `$ref`s (`common.schema.json#/$defs/sha256`,
  `../v1/schemas/edition.schema.json`); resolve them against the file location. They carry no
  `$id`, so no domain is implied.
* Published schemas are **open**: readers must accept and preserve unknown fields. Producers
  should name extensions `x-…`; extension values must follow the strict JSON profile (no
  fractional numbers, integers within ±(2^53−1)).
* Schema validation is necessary, not sufficient: signatures, digests, path normalization,
  duplicate keys and rights rules are checked by the verification procedure in
  INTERCHANGE.md and TRUST.md. Five negative vectors are schema-level defects; the others are
  schema-valid on purpose.
* `node packages/contracts/scripts/check.mjs` compiles every schema in strict mode, resolves
  every reference, checks the vectors' verdicts and the generated TypeScript types.

The prose of the specification is licensed under CC BY 4.0, the schemas and OpenAPI documents under
CC BY 4.0 or the Apache License 2.0 at your choice, and the test vectors under CC0 1.0
(`REUSE.toml`, `docs/LICENSING.md`). Implementing the specification needs no license.
