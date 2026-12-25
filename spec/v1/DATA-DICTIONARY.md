# Data dictionary, identifiers and compatibility (version 1)

## 1. Identifiers

| Kind | Form | Notes |
| --- | --- | --- |
| Collection | `col_<26 base32>` | Random at creation. Stable forever; a successor gets a new one. |
| Work / edition / artifact / rights | `wrk_`, `edn_`, `art_`, `rgt_` + 26 base32 | Scoped to a collection. Imports derive them deterministically from the collection id and stable source keys (SHA-256, first 16 bytes, RFC 4648 lowercase base32 without padding). |
| Global reference | `4eve:<collection id>/<local id>@<release sequence>[#locator]` | Used in citations. |
| Object | SHA-256 of exact bytes | Content identity. Never derived from ISBN/DOI. |
| Key | `ed25519:` + 32 hex of SHA-256(public key) | |

ISBN, DOI and catalogue numbers are aliases in `identifiers[]`; two editions may claim the
same alias (conflicting claims are preserved, not merged).

## 2. Records

All records keep unknown fields (`x-` prefixes are recommended for extensions).

**work** — `id`, `titles[]` (`{value, lang?, kind: main|alternate|translated|original}`, ≥ 1),
`contributors[]` (`{name, role, sort_name?}`), `subjects[]` (`{value, scheme?, lang?}`),
`original_language?`, `summary?`.

**edition** — `id`, `work_id`, `title` (non-empty, original spelling and diacritics kept),
`alternate_titles[]`, `language` (BCP 47), `contributors[]`, `edition_statement?`,
`publisher?`, `place?`, `date` (`{value, precision: year|month|day|unknown, approximate?}`;
`value` is `YYYY`, `YYYY-MM`, `YYYY-MM-DD` or `null` for unknown), `identifiers[]`
(`{scheme, value}`), `subjects[]`, `relations[]` (`{kind: translation_of|revision_of|
reprint_of|..., target}`), `description?`, `accessibility?` (`{access_modes[], features[],
hazards[], summary?, conforms_to?}`), `source_institution?`, `provenance?`,
`corrections[]` (`{id, date, field, summary}`).

**artifact** — `id`, `edition_id`, `sha256`, `bytes`, `media_type` (with parameters),
`format_version?`, `role` (`original`, `transcription`, `ocr`, `derivative`, `cover`, …),
`label?` (display only, never a path), `derived_from?` (artifact id), `transformation?`
(`{tool, tool_version, configuration?, performed?, reviewer?}`), `quality?`
(`{kind, score_permille?, note?}`), `pages?`, `text_access?` (`text`, `image-only`,
`ocr-uncertain` — scans are never presented as accessible text), `included` (boolean).

**rights** — `id`, `target` (artifact, edition or work id; the most specific scope wins),
`basis` (`public-domain`, `licensed`, `permission`, `test-only`, `institution-agreement`,
`unknown`), `statement`, `license?`, `attribution?`, `grants[]`, `review`
(`{status: approved|pending|rejected|disputed, reviewer?, decided?, reason_code?}`),
`policy_version`. A grant is `{actions[], audience, territories[] (default ["*"]),
purposes[] (empty = any), valid_from?, valid_until?, conditions[]}`. Actions: `hold`,
`copy`, `preserve`, `index`, `display_metadata`, `read`, `lend`, `download`,
`peer_distribute`, `offline_export`, `transform`, `ocr`, `translate`, `machine_process`,
`train`. Reading permission never implies training permission. Private evidence is never
placed in public bundles.

## 3. Permission evaluation (informative; reference: `crates/policy`)

Inputs: action, applicable records (artifact-level, else edition-level, else work-level),
audience, purpose, territory, operator, clock reading, withdrawn flag. Denial reasons, in
order of checks: withdrawn; no record; any record disputed; no approved record; only
`unknown` basis; then per grant: action, audience (`public` grants apply to everyone),
purpose, territory (a territorial grant with an unknown territory is denied), time. A
time-limited grant is never used when the clock is unknown or has moved backward; expiry is
evaluated against the latest time ever observed. Unrestricted grants stay usable offline.

## 4. Versioning and compatibility

* Every document names its schema as `family/major`. Readers accept only majors they
  implement; another major of a known family is **unsupported** (quarantine, do not guess).
* Minor additions are new optional fields. Readers ignore and preserve them on round-trip.
* A record type unknown to a reader is ignored and preserved, unless `"critical": true`.
* `format.json` `required_features` lists everything a reader must understand; unknown
  required features make the whole bundle unsupported. `optional_features` may be ignored.
* Old clients that receive a new mandatory schema keep their last usable release active
  and report `SCHEMA_UNSUPPORTED_VERSION` or `FORMAT_UNSUPPORTED_FEATURE` (exit code 9).
* The 31 test vectors in `spec/test-vectors/v1` are the conformance baseline. Changes to
  the format require new vectors and a migration note in `CHANGELOG.md`.
