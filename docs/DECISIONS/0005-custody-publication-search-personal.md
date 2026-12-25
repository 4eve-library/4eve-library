# ADR-0005: Separate custody, publication, search and personal data

Status: accepted (2026-12-24)

**Decision.**
* **Custody:** accepted bytes live in the workspace vault (`vault/objects/...`), including
  restricted and time-limited material. The vault is never exported publicly.
* **Publication:** the signed public bundle contains only records whose metadata may be shown
  to the public, and only bytes with a permanent, worldwide `offline_export` grant. Other
  artifacts are listed with `included: false`.
* **Search:** disposable SQLite indexes per audience under `local/index/`, built only from
  permitted records and permitted full text.
* **Personal:** shelves, progress, notes and saved searches stay in the reader's browser
  (or local profile) and never enter the workspace database or logs.

**Consequences.** A time-limited loan can be read through the node until it expires but can
never leak into an uncontrolled offline copy. Possessing bytes, recognizing a digest,
finding metadata and having permission to distribute remain different facts.
