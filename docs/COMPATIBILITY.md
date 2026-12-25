# Compatibility policy

What 4Eve Library promises to keep working, for how long, and how changes are announced.
Status: in force from 1.0.0 (2026-12-25), the first tagged release.

## Versions

Releases are tagged `vMAJOR.MINOR.PATCH` (Semantic Versioning 2.0.0). A **major** version may
change the CLI, the node API or the formats incompatibly, within the windows below; a **minor**
version adds features, commands, fields or optional format features; a **patch** version fixes
defects and security problems without changing interfaces. Builds before 1.0.0 were development
builds and were never published.

## Format and protocols (the promises that matter most)

* **Bundles** (`spec/v1/INTERCHANGE.md`), **trust references** (`TRUST.md`), **sync and the
  bundle view** (`SYNC.md`), **archival packages** (`ARCHIVAL.md`): version 1 is frozen in
  meaning. A conforming version 1 verifier must keep reading every version 1 bundle ever
  written. New optional fields carry an `x-` prefix or are listed as optional features and are
  preserved on round trip (vector `valid-optional-extension`). Anything a reader must understand
  is a new required feature or a new major version, which old readers refuse with
  `FORMAT_UNSUPPORTED_*` (exit 9) instead of misreading (scenario A13).
* **Major versions are additive in time**: when version 2 exists, the tools keep verifying,
  restoring and reading version 1 for at least **ten years** after version 2 is published, and
  the independent Python tool keeps a version 1 code path for as long as version 1 bundles may
  exist. Conversion to a new version is a new signed release, never a rewrite of old bytes.
* **Public test vectors** (`spec/test-vectors/v1`) never change once published; corrections are
  new vectors. Every implementation can test itself against them.
* **Error codes** (`spec/v1/error-codes.json`): a code's meaning and exit code never change;
  codes are added, never reused. Removing a code requires a major version of the CLI.

## Interfaces

| Interface | Versioning | Compatibility window |
| --- | --- | --- |
| Node HTTP API (`/api/v1`, OpenAPI `spec/openapi/node-v1.json`) | path version; additive changes within v1 | v1 served for at least 24 months after a v2 is published, both side by side |
| Bundle view (`/bundle/v1`, `sync-v1.json`) | path version | as long as version 1 bundles exist (it serves them) |
| Curator workspace API (`/api/v1/admin`) | loopback-only, used by the bundled web app | changes with the app; no external compatibility promise |
| CLI (`4eve`) commands, flags, `--json` output, exit codes | semantic versioning of the CLI | a command or flag is deprecated for at least two minor releases (and 6 months) before removal; `--json` fields are added, not renamed or removed, within a major version |
| Workspace database | forward migrations on open (`PRAGMA user_version`) | a newer workspace is refused by older software; keep a backup before upgrading (deploy/README.md) |
| Web app local data (IndexedDB, saved editions) | versioned stores with migrations | an upgrade keeps saved editions and notes or tells the reader exactly what was not kept |
| Signed application updates (TUF) | TUF 1.0 metadata | root rotation keeps old clients updating (`updates.rs`) |

## Deprecation

1. Announce in `CHANGELOG.md` and the release notes, with the replacement and the date or version
   of removal.
2. The deprecated path keeps working and says so (a warning on stderr for the CLI; a
   `Deprecation` header for HTTP routes).
3. Remove only after the window above, in a release whose notes list the removal first.

Security fixes may shorten a window when keeping the old behavior would leave users exposed;
the release notes then say what changed and why.

## Supported platforms and toolchains

Platforms are supported when the test matrix in `docs/STATUS.md` has run on them; the `verify`
workflow runs it on Linux x86-64 and ARM64, Windows and macOS for every change. The Rust
toolchain is pinned in `rust-toolchain.toml` and moves deliberately (recorded in the changelog);
the minimum supported Rust version is `rust-version` in `Cargo.toml`. Node.js follows the
`engines` field. Python for the independent tool: the oldest maintained CPython 3 release.
