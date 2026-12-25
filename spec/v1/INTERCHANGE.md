# 4Eve Library interchange format, version 1 (normative)

Status: implemented by the Rust core (`crates/core`) and independently by
`tools/recovery/four_eve_recovery.py`. Both pass the 31 public test vectors in
`spec/test-vectors/v1`. The key words MUST, MUST NOT, SHOULD and MAY are used as in RFC 2119.

## 1. Purpose and scope

A **bundle** is an ordinary directory that carries one collection's authenticated catalog
and the exact bytes of every distributable object. A bundle can be verified, read and
restored with no network, no database and nothing from the original organization except a
separately obtained **trust reference** (see `TRUST.md`). Archives (ZIP, tar) are optional
transport containers and are not part of this profile.

## 2. Layout

```text
README.txt                         convenience copy (authenticated copy: releases/<n>/files/README.txt)
format.json                        format version, mandatory features, completeness label
collection.json                    convenience pointer to the active release (never authoritative)
releases/<n>/release.json          signed manifest of release n (authoritative)
releases/<n>/signatures/*.json     detached signatures over release.json
releases/<n>/delegation/           only for a release signed by a delegate: delegation.json and
                                   signatures/*.json by custodian keys (TRUST.md section 6.4)
releases/<n>/segments/<sha256>.ndjson   catalog records, named by their SHA-256
releases/<n>/files/<path>          authenticated copies of support files
objects/sha256/<aa>/<sha256>       exact original bytes; <aa> = first two hex digits
policies/  licenses/  recovery/    convenience copies of support files listed in the release
events/                            optional, unauthenticated preservation event logs
local/                             regenerable local state (indexes, reports); never authoritative
salvage/                           present only in labeled partial salvages (missing.json, README.txt)
```

`<n>` is a positive decimal integer without leading zeros. Directory names that are not
canonical MUST be ignored with a warning (`PATH_NONCANONICAL`). Any other top-level entry
MUST be ignored with a warning (`BUNDLE_UNKNOWN_FILE`). Symbolic links anywhere in a bundle
are errors (`PATH_INVALID`). Implementations MUST NOT derive filesystem paths from incoming
names other than validated digests and sequence numbers.

## 3. Encoding rules for protocol documents

All JSON documents (format.json, release.json, signatures, trust references) and every
NDJSON record line MUST satisfy:

| Rule | Error code |
| --- | --- |
| UTF-8 without byte order mark | `JSON_BOM`, `JSON_INVALID_UTF8` |
| Valid JSON with no trailing content; no NaN/Infinity | `JSON_INVALID` |
| No duplicate object keys (compared after unescaping) | `JSON_DUPLICATE_KEY` |
| Object keys non-empty printable ASCII (U+0020–U+007E) | `JSON_KEY_INVALID` |
| No fractional or exponent numbers | `JSON_FLOAT_NOT_ALLOWED` |
| Integers within ±(2^53−1) | `JSON_INTEGER_OUT_OF_RANGE` |
| No U+0000 and no unpaired surrogates in strings | `JSON_STRING_INVALID`, `JSON_INVALID` |
| Nesting depth ≤ 32 (documents) or ≤ 16 (records); a container adds one level | `JSON_TOO_DEEP` |
| Size ≤ 16 MiB per document, ≤ 1 MiB per record line; strings ≤ 1 MiB / 256 KiB; ≤ 1,000,000 / 10,000 entries | `JSON_TOO_LARGE` |

Generators SHOULD write documents deterministically: keys sorted by code point, two-space
indentation, LF line ends and a final LF. Record lines are compact (no whitespace) with keys
sorted. Verifiers MUST NOT re-serialize; digests and signatures always cover exact bytes.

Timestamps are UTC strings `YYYY-MM-DDTHH:MM:SSZ`. Language tags are BCP 47 (syntax check).
Identifiers are `<prefix>_<26 lowercase base32 characters>` (see `IDENTIFIERS.md`).
Digests are 64 lowercase hex characters of SHA-256 over the exact bytes.

**NDJSON** files are sequences of record lines, each terminated by LF. Empty lines, CR
characters before LF and non-object lines are errors (`SCHEMA_INVALID`).

## 4. Documents

### 4.1 format.json

```json
{"schema": "4eve.format/1", "format": "4eve-bundle", "version": 1,
 "required_features": ["sha256", "ed25519-detached-v1", "ndjson-records-v1"],
 "optional_features": [], "completeness": "complete", "generator": "4eve 1.0.0"}
```

`completeness` is `complete` or `partial`. Version 1 readers support exactly the three
features above. An unknown `required_features` entry → `FORMAT_UNSUPPORTED_FEATURE`;
`version` other than 1 → `FORMAT_UNSUPPORTED_VERSION`; missing file → `FORMAT_MISSING`.

### 4.2 release.json

Required fields: `schema` (`4eve.release/1`), `collection` (object with `id`, `title`, and
optional `description`, `languages`, `curators`, `succession`), `sequence` (equal to `<n>`),
`kind` (`complete` or `metadata-only`), `audience` (for example `public`), `created`
(timestamp), `predecessor` (`null` or `{sequence, sha256}` with a lower sequence),
`segments`, `files`, `objects` (`{count, bytes}` summary). Optional: `withdrawn`,
`successor_of`. Unknown fields MUST be preserved by tools that rewrite manifests and
ignored by verifiers.

* `segments[]`: `{kind, schema: "4eve.records/1", path, sha256, bytes, records}`;
  `path` MUST equal `releases/<n>/segments/<sha256>.ndjson`; `bytes` ≤ 256 MiB; unique.
* `files[]`: `{path, role, sha256, bytes}`. `path` is a logical path that MUST be
  `README.txt` or start with `policies/`, `licenses/` or `recovery/`, MUST pass the path
  rules in §6, and MUST NOT collide with another entry (§6). The authenticated copy is
  stored at `releases/<n>/files/<path>`; a top-level convenience copy MAY exist at `<path>`.
  Releases written by the reference implementation include
  `policies/public/collection-policy.json` (`4eve.collection-policy/1`,
  `schemas/collection-policy.schema.json`): the collection's editorial rule and preservation
  targets as published by that release. Like every support file it is authenticated by the
  release; verifiers that do not know it ignore it.
* `withdrawn[]`: `{target, since_sequence, reason_code}` — identifiers only, never personal data.

### 4.3 Records (segment lines)

Every line has a string `type`. Version 1 defines `work`, `edition`, `artifact` and
`rights`; their fields are listed in `DATA-DICTIONARY.md`. Records of an unknown type are
preserved and ignored unless they contain `"critical": true`, in which case the release is
unsupported (`RECORD_UNSUPPORTED_CRITICAL`). Identifiers are unique per type
(`RECORD_DUPLICATE_ID`), and every reference resolves (`RECORD_DANGLING_REFERENCE`).

An artifact with `"included": true` names bytes that MUST be present at
`objects/sha256/<aa>/<sha256>` with exactly `bytes` bytes. Artifacts sharing a digest MUST
agree on `bytes`. `"included": false` means the bytes are deliberately not distributed in
this bundle (metadata-only listing, time-limited or restricted material).

### 4.4 Authorization rule for included objects

An included artifact MUST be covered by at least one rights record whose `target` is the
artifact, its edition or its work, with `review.status = "approved"`, `basis ≠ "unknown"`,
and a grant that lists `offline_export`, has `audience` equal to the release `audience`,
has no `valid_until`, has no `valid_from` later than the release `created`, and whose
`territories` contain `"*"` (absent means `["*"]`). Otherwise → `OBJECT_NOT_AUTHORIZED`.
This keeps time-limited, territorial or restricted material out of uncontrolled copies.

## 5. Signatures (summary; full rules in TRUST.md)

A signature document `{schema: "4eve.signature/1", algorithm: "ed25519", context:
"4eve/release-signature/v1", key_id, public_key, signed_path, signed_sha256, signature,
created}` is a detached Ed25519 signature (RFC 8032) over the byte string

```text
UTF-8("4eve/release-signature/v1") || 0x0A || <exact bytes of releases/<n>/release.json>
```

`signature` and `public_key` are lowercase hex. The public key inside a signature file is
only a hint: verification uses keys from the trust reference.

## 6. Path rules

A portable relative path is non-empty, at most 512 bytes, `/`-separated, NFC-normalized
(`PATH_NONCANONICAL` otherwise) and has no component that is empty, `.`, or `..`, longer
than 200 bytes, contains control characters or any of `< > " | ? *`, starts with a space,
ends with a space or a dot, or whose part before the first dot is a Windows device name
(`con`, `prn`, `aux`, `nul`, `com1`–`com9`, `lpt1`–`lpt9`, case-insensitive) → `PATH_INVALID`.
Absolute paths, backslashes, colons and `..` components → `PATH_TRAVERSAL`.
Two paths **collide** (`PATH_COLLISION`) if their NFC form after Unicode default case
folding is equal, or if one such key is a directory prefix (`key + "/"`) of another.
The authenticated copy path `releases/<n>/files/<path>` MUST also pass these rules.

## 7. Verification order and outcomes

A verifier MUST perform these steps; findings have severity `error`, `warning` or `info`.

1. Read and check `format.json` (§4.1). On failure: one error, stop.
2. If `completeness` is `partial`, add info `BUNDLE_PARTIAL`.
3. Layout check (§2): warnings for unknown top-level entries; errors for links.
4. List canonical release directories. None → `RELEASE_MISSING`, stop.
5. For each release in ascending order: read and strictly parse `release.json` (§3),
   check `schema` (other major of the same family → `SCHEMA_UNSUPPORTED_VERSION`, other
   family → `SCHEMA_INVALID`), validate structure and paths (§4.2, §6), find the trust
   anchor for `collection.id` (`TRUST_NO_ANCHOR`), and authenticate it (TRUST.md §4).
   Errors skip that release.
6. For each authenticated release with a `predecessor`: if that release is present and
   authenticated, its digest MUST match (`RELEASE_PREDECESSOR_MISMATCH`); if absent, warn
   `RELEASE_HISTORY_GAP`.
7. The **active release** is the highest sequence present. If it did not authenticate, the
   outcome is `invalid`; stop.
8. Segments: check size and digest (`SEGMENT_MISSING`, `SEGMENT_DIGEST_MISMATCH`); parse
   records from valid segments (§4.3).
9. Files: check each authenticated copy (`FILE_MISSING`, `FILE_DIGEST_MISMATCH`) and each
   top-level copy (absent → warning `SUPPORT_COPY_MISSING`; different → error
   `SUPPORT_COPY_MISMATCH`).
10. References (`RECORD_DANGLING_REFERENCE`); a `withdrawn` target still present → `WITHDRAWN`.
11. Authorization of included artifacts (§4.4).
12. Objects: for each unique digest of included artifacts, check presence, size and digest
    (`OBJECT_MISSING`, `OBJECT_SIZE_MISMATCH`, `OBJECT_DIGEST_MISMATCH`).
13. Every regular file under `objects/` that is not a required object → `OBJECT_UNREFERENCED`.

**Outcome.** `invalid` if the active release did not authenticate or any error has a code
other than `OBJECT_MISSING`, `SEGMENT_MISSING` or `FILE_MISSING`; otherwise `partial` if
`BUNDLE_PARTIAL` was reported; otherwise `valid` if there are no errors; otherwise
`incomplete`. **Exit codes:** valid 0; incomplete or partial 4; invalid → 9 if any error has
an unsupported-class code, else 6 if any error is `SIGNATURE_CONFLICT` or `RELEASE_CONFLICT`,
else 3. Codes and their classes: `spec/v1/error-codes.json`.

## 8. Release kinds and packages

* **Complete snapshot** (`kind: complete`): the closure lists every record of the collection;
  every included object is present. A new release re-lists unchanged segments by digest, so
  transfers only need new segments and objects.
* **Metadata-only catalog** (`kind: metadata-only`): artifacts are listed with
  `included: false`; no objects are required.
* **Incremental transfer package** (reserved for sync, M4): a bundle carrying only new
  segments and objects relative to a named base release. It is not independently complete
  and MUST be applied onto a verified base; version 1 verifiers treat it like any bundle and
  will report missing items.
* **Partial recovery (salvage)**: `completeness: partial`, the original signed release,
  only the items that verified, plus `salvage/missing.json` (`4eve.missing-list/1`) and
  `salvage/README.txt`. It MUST never be presented as complete.

## 9. Restore (informative, normative behavior in RECOVERY guide)

Given sources S1..Sk and a trust reference, a restorer authenticates every release manifest
found (pooling detached signatures from all sources), refuses sequences with two different
authenticated manifests unless the trust reference pins one (`RELEASE_CONFLICT`), selects
the highest authenticated sequence, and copies each required item from the first source
whose copy has the right size and digest, writing to a staging directory, re-reading after
writing, then renaming atomically. If any required item has no valid copy, it fails with
`RESTORE_INCOMPLETE` and publishes nothing, unless salvage was explicitly requested.
