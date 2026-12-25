# ADR-0011: Published contracts with closed validation and generated types

Status: accepted (2026-12-24)

**Decision.** JSON Schemas (draft 2020-12) in `spec/v1/schemas/` describe every interchange
document (format declaration, collection pointer, release manifest, signature, trust
reference, salvage missing list), every record type, and the reader's personal-data export.
`spec/openapi/node-v1.json` (OpenAPI 3.1) describes the node API and reuses the record
schemas by relative reference. `packages/contracts` validates and generates from them:

* **Open for readers, closed for the reference implementation.** Published schemas accept
  unknown properties, as the compatibility rules require (unknown fields are preserved). The
  checks validate the reference implementation's real output against a *closed* copy in
  which every object that declares properties rejects undeclared ones. An undocumented field
  therefore fails the build instead of drifting silently. Unknown record types stay open.
* **Strict JSON profile in the schemas.** Extension fields (`x-…`) accept only strict JSON
  values (no fractions, integers within ±(2^53−1)), so the `invalid-float` vector is rejected
  by schema validation as well as by the parsers.
* **Vectors get a documented verdict.** Five negative vectors are schema-level defects and
  must be rejected; the other 23 must be schema-valid because their defect is cryptographic
  or semantic. Both directions are checked.
* **Real output, not samples.** Browser-suite tests validate every node API response and
  every document and record written by `4eve demo` (published bundles, an exported copy, a
  restored copy and a partial salvage) in closed mode.
* **Generated TypeScript.** `packages/contracts/scripts/generate.mjs` emits
  `generated/contracts.ts`; the web app imports its API and record types from it, so a
  schema change that breaks the client fails type checking. The checker fails when the
  generated file is stale.

**Alternatives.** Deriving schemas from Rust types (for example with `schemars`): rejected
because the derived schemas would be looser than the specification (no identifier,
timestamp or path patterns) and would make the Rust code the specification. An OpenAPI code
generator dependency: rejected for a ~150-line generator covering the subset of JSON Schema
the contracts use. Hand-maintained TypeScript interfaces: replaced, they could drift.

**Consequences.** Adding a field to any document or response requires documenting it in the
schema (or naming it `x-…`). Schema identifiers are relative file references; tools resolve
them against the file location. No domain is assumed for `$id`.
