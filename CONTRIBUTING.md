# Contributing

Thank you for helping a library outlive its founders. Contributions follow the brief in
`4Eve-Library-Master-Prompt.md` and the decisions in `docs/DECISIONS/`.

## Ground rules

* English is the canonical language for code, comments, documentation, CLI help and
  diagnostics. User-facing web text goes through `packages/i18n` (English and Romanian must
  both be complete; run `node packages/i18n/scripts/check.mjs --write` after adding keys).
* Never commit secrets, real personal data, or material without a documented license.
  Fixtures are original works with test-only permission.
* Text files use UTF-8 and LF line endings (`.editorconfig`, `.gitattributes`).
* Do not weaken verification to make a test pass. Do not remove a requirement silently;
  update `docs/REQUIREMENTS.md` and `docs/STATUS.md` honestly instead.

## How to contribute

1. For anything larger than a small fix, open an issue first (bug report or feature request
   template) so the approach can be agreed; security problems go through `SECURITY.md`, never a
   public issue.
2. Fork the repository, create a branch, make focused commits with clear English messages.
3. Run `node scripts/verify.mjs --fast` locally (and the full verification for changes to the
   format, the node or the apps), then open a pull request using its template. Continuous
   verification (`.github/workflows/verify.yml`) runs on Linux, Windows, macOS and ARM64 and must
   pass.
4. Contributions are accepted under the licenses of the files they change: Apache-2.0 for code,
   CC BY 4.0 for documentation, CC0 1.0 for test vectors and fixtures (`docs/LICENSING.md`). By
   opening a pull request you confirm you have the right to contribute it under those terms.

## Set up

Prerequisites: Rust (see `rust-toolchain.toml`), Node.js with pnpm, Python 3 with the
`cryptography` package, and Microsoft Edge or Chromium for end-to-end tests.

```sh
pnpm install
cargo build -p four_eve_cli
node scripts/verify.mjs --fast    # formatting, lint, types, unit tests, contracts, i18n
node scripts/verify.mjs           # everything, including builds and browser tests
```

## Changing the format or protocol

1. Write or update the rule in `spec/v1/*.md`.
2. Add a public test vector in `crates/cli/src/vectors.rs`, regenerate with
   `4eve spec vectors --output <new-dir>` and replace `spec/test-vectors/v1`.
3. Make both verifiers agree (Rust in `crates/core`, Python in `tools/recovery`); the
   conformance test compares them on every vector.
4. Update JSON Schemas or OpenAPI under `spec/` and run
   `node packages/contracts/scripts/generate.mjs --write` and `check.mjs`.
5. New stable error codes go in `crates/core/src/error.rs`; regenerate
   `spec/v1/error-codes.json` with `4eve spec error-codes --output spec/v1/error-codes.json`.

## Tests

Add focused tests for behavior you introduce or fix: Rust unit or integration tests
(`crates/*/tests`), web unit tests (`apps/web/tests`), Playwright journeys
(`apps/web/e2e`). Tests use temporary directories, local identities and isolated nodes;
they must never touch a real collection.

## Documentation site

The site at <https://4eve-library.github.io/4eve-library/> is built from the repository's Markdown:
pages keep their paths, and `site/mkdocs.yml` lists them. A new guide needs a line in its `nav`.
To build and check it locally (`scripts/verify.mjs` does the same when MkDocs is installed):

```sh
python -m pip install -r site/requirements.txt
node site/build.mjs --no-release      # target/site/html; fails on broken links
```

## Releases

`docs/RELEASE-CHECKLIST.md`: `node scripts/set-version.mjs X.Y.Z`, a changelog section, a dry run
of the `release` workflow, then a tag `vX.Y.Z`; CI builds and publishes everything from the tag.

## Conduct

See `CODE_OF_CONDUCT.md`. Report security issues privately (`SECURITY.md`).
