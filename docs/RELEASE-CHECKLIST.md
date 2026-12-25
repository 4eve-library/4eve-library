# Release checklist

For whoever cuts a release. Every step names its command and what must be true. A release is
not published if a step fails; write down any exception in the release notes.

## Before

1. **Scope.** The changelog's `Unreleased` section describes every user-visible change, format
   or protocol change (with `spec/` updated), deprecation (`docs/COMPATIBILITY.md`) and security
   fix. Rename it to the version and date.
2. **Version.** `node scripts/set-version.mjs X.Y.Z` sets it in every manifest (Cargo workspaces,
   Tauri configuration, `package.json` files and the mobile lockfile, the Android `versionCode`, the
   recovery tool) and refreshes both `Cargo.lock` files. Format, protocol and API versions change
   only as `COMPATIBILITY.md` allows.
3. **Dependencies.** `node scripts/sbom.mjs` and review `docs/DEPENDENCIES.md`: new licenses in
   "Needs attention", new crates or packages, yanked versions. Record decisions.
4. **Full verification on every platform shipped.** The `verify` workflow
   (`.github/workflows/verify.yml`) runs `node scripts/verify.mjs` on Linux x86-64 and ARM64, Windows
   and macOS for the commit being released, plus `scripts/exercises/readme-posix.sh` and the offline
   build kit on Linux; it must be green. Locally: `node scripts/verify.mjs`;
   `tools/interop/check.py scenario` with the validators installed. No step may be "not run" without
   a recorded reason. Update the platform matrix in `docs/STATUS.md`.
5. **Recovery evidence.** Run `scripts/exercises/restore-exercise.sh` on at least one machine
   that did not build the release, with copies made by the release; record the result in
   `docs/RECOVERY.md` §10.
6. **Vectors and contracts.** `4eve spec vectors` and `spec error-codes` produce no diff;
   `packages/contracts` checks pass. Published vectors never change.

## Build

7. **Dry run.** Start the `release` workflow by hand (Actions → release → Run workflow, or
   `gh workflow run release.yml`): it builds every archive, installer and package on its platform's
   own runner exactly as for a tag, and publishes nothing.
7a. **Tag.** `git tag -a vX.Y.Z -m "4Eve Library X.Y.Z"` and `git push origin vX.Y.Z`. The workflow
   checks that the tag matches every manifest (`node scripts/set-version.mjs --check X.Y.Z`), builds
   the CLI archives with `node scripts/release.mjs` (binary, web app, recovery tools, guides, SBOM,
   inventory, notes, licenses; it refuses a stale SBOM), the desktop installers and the Android
   package, writes `SHA256SUMS`, records build-provenance attestations and publishes the GitHub
   release with this version's changelog section as notes. The documentation site's download page
   follows the new release. Locally, `node scripts/release.mjs --version X.Y.Z --output dist` builds
   the archive for the machine it runs on, also from the offline build kit (`scripts/offline-kit.mjs`).
8. **Reproducibility.** Build twice from clean directories as described in `docs/BUILD.md`
   and compare the binaries' SHA-256. Record the result per platform; investigate any difference
   before publishing.
9. **Smoke test each archive** on a clean machine or container: check it
   (`gh attestation verify <file> --repo 4eve-library/4eve-library` and `sha256sum -c SHA256SUMS`),
   unpack, `4eve --version`,
   `4eve demo --workdir <new dir>`, `python recovery/four_eve_recovery.py vectors <vectors>`
   (or `verify` of the demo's restored copy), `4eve serve` and `4eve probe`. The container image:
   `docker build -f deploy/docker/Dockerfile .` and `scripts/exercises/https-proxy.mjs`.

9a. **Desktop app** (`apps/desktop/README.md`): the release workflow places the release CLI with
    `node apps/desktop/scripts/prepare.mjs --cli <binary>` and builds the installers with
    `npx @tauri-apps/cli@2.13.1 build` (NSIS on Windows, DMG on macOS, DEB and AppImage on Linux);
    `cargo test` of the desktop workspace and the journeys (`apps/desktop/tests/desktop.e2e.mjs`)
    pass in the `verify` workflow, and also against the unpacked installer (`FOUR_EVE_DESKTOP_APP`)
    before publication. Installers are not code-signed until the project has certificates (macOS
    builds are ad-hoc signed; ADR-0022).

9b. **Mobile app** (`apps/mobile/README.md`): `npm ci`, `npm run typecheck`, `npm test`; `expo prebuild`
    and `gradlew assembleRelease` for every ABI shipped; the journeys (`tests/mobile.e2e.mjs`) on
    emulators of the oldest and newest Android versions supported, and on physical devices before
    publication. The release workflow signs the APK with the project's release key (repository
    secrets `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`);
    `apksigner verify --print-certs` must show the fingerprint published on the download page.

## Sign and publish

10. **Signed updates.** Publish each archive to the update repository:
    `node scripts/release.mjs ... --tuf-repo <repo> --tuf-key <targets key>` (or
    `4eve dist publish`), on the machine that holds the targets key. Root keys stay offline;
    a root change follows the ceremony in `docs/OPERATOR.md` (application updates). Promote
    gradually with staged rollout; keep the previous version available for rollback.
11. **Checksums.** `SHA256SUMS` is published with the release and every checksum is repeated on the
    site's download page, a second channel, so that a mirror cannot change both an archive and its
    checksum; attestations tie each file to the workflow run that built it.
12. **Release notes**: the GitHub release takes this version's `CHANGELOG.md` section, and
    `RELEASE-NOTES.md` in each archive adds upgrade and rollback steps (`deploy/README.md`), known
    limitations from `docs/STATUS.md`, and unresolved external prerequisites.
13. **After.** Renew the update timestamp on schedule (`4eve dist refresh`) once the update
    repository exists; open the next `Unreleased` section; archive the verification logs with the
    release.

## When GitHub Actions is unavailable

What 1.0.0 needed (GitHub started no job for the account). The same files are built by hand from the
tag's commit; they have no attestations, and the release text says so (`--built-locally`).

1. **Windows**: `node scripts/release.mjs --version X.Y.Z --output dist --platform windows-x86_64`;
   the installer with the steps of 9a (`cargo build --release -p four_eve_cli`,
   `pnpm --filter @4eve/web build`, `prepare.mjs`, `npx @tauri-apps/cli@2.13.1 build`), renamed
   `4eve-desktop-X.Y.Z-windows-x86_64-setup.exe`.
2. **Linux command-line tools** in a `rust:<toolchain>-bookworm` container (glibc 2.36): the
   reproducible build for `x86_64-unknown-linux-gnu` and, with `gcc-aarch64-linux-gnu`, for
   `aarch64-unknown-linux-gnu`, with the settings of `deploy/docker/Dockerfile`; then, on Linux,
   `node scripts/release.mjs --version X.Y.Z --output dist --bin <binary> --platform linux-x86_64`
   (and `linux-aarch64`).
3. **Linux desktop packages**: on Linux with WebKitGTK 4.1, the steps of 9a with the Linux CLI as the
   sidecar (`APPIMAGE_EXTRACT_AND_RUN=1` where FUSE is missing), renamed
   `4eve-desktop-X.Y.Z-linux-x86_64.AppImage` and `.deb`.
4. **Android**: 9b with `FOUR_EVE_ANDROID_KEYSTORE`, `FOUR_EVE_ANDROID_KEYSTORE_PASSWORD` and
   `FOUR_EVE_ANDROID_KEY_ALIAS` set (`plugins/release-signing.js`) and
   `-PreactNativeArchitectures=arm64-v8a,armeabi-v7a,x86_64`; `apksigner verify --print-certs` must
   show the digest in `apps/mobile/release-certificate.txt`. Renamed `4eve-android-X.Y.Z.apk`.
5. **Publish**: smoke-test every file as in 9; copy `sbom/*.cdx.json` next to them; `sha256sum *`
   into `SHA256SUMS`;
   `node scripts/release-notes.mjs --version X.Y.Z --dist dist --built-locally "on …" > notes.md`;
   push the tag, then `gh release create vX.Y.Z dist/* --verify-tag --title "4Eve Library X.Y.Z"
   --notes-file notes.md`.
6. **Site**: `node site/build.mjs`, then publish `target/site/html` (with an empty `.nojekyll`) to
   the `gh-pages` branch, with Pages building from that branch.

## Not available yet

* Project root keys, their holders and the timestamp host are owner decisions
  (`docs/STATUS.md`, decisions for the owner). Until they exist, releases are verified by checksum
  and provenance attestation only, and the apps do not update themselves.
* Windows and macOS installers are not code-signed (no certificates; macOS builds are ad-hoc
  signed), so SmartScreen and Gatekeeper warn; the download page explains how to check a file first.
* iOS is not built (it needs a Mac and an Apple developer account).
