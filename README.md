<!-- site:skip -->
<p align="center">
  <img src="docs/assets/logo.svg" width="112" height="112" alt="4Eve Library logo: an open book with a bookmark">
</p>

<h1 align="center">4Eve Library</h1>

<p align="center"><em>Read today. Preserve for tomorrow.</em></p>

<p align="center">
  <a href="https://github.com/dragoscv/4eve-library/actions/workflows/verify.yml"><img alt="verify" src="https://github.com/dragoscv/4eve-library/actions/workflows/verify.yml/badge.svg"></a>
  <a href="https://github.com/dragoscv/4eve-library/releases/latest"><img alt="latest release" src="https://img.shields.io/github/v/release/dragoscv/4eve-library?color=0b5a5b&amp;label=release"></a>
  <a href="LICENSE"><img alt="code license: Apache-2.0" src="https://img.shields.io/badge/code-Apache--2.0-0b5a5b"></a>
  <a href="docs/LICENSING.md"><img alt="docs license: CC BY 4.0" src="https://img.shields.io/badge/docs-CC%20BY%204.0-b7791f"></a>
</p>

<p align="center">
  <a href="https://dragoscv.github.io/4eve-library/download/"><strong>Download</strong></a> ·
  <a href="https://dragoscv.github.io/4eve-library/">Documentation site</a> ·
  <a href="docs/READER.md">Reader guide</a> ·
  <a href="docs/RECOVERY.md">Recovery</a> ·
  <a href="spec/README.md">Specification</a> ·
  <a href="https://dragoscv.github.io/4eve-library/ro/">Română</a>
</p>
<!-- /site:skip -->

4Eve Library is a public digital library designed so that people other than its founders can
verify, recover, rebuild and read it offline. Every catalog is published as a signed release
that anyone may copy. A trusted reference obtained separately lets an independent librarian
check a copy, recover what is recoverable from damaged copies, name what is missing, rebuild
search and read without the original organization, its servers or its keys.

This repository contains the reference implementation: a Rust core and command-line tool
(`4eve`), a local library node that serves an English/Romanian web app, desktop and Android
apps, an independently written Python verifier and offline reader, public test vectors and the
format specification.

> **Status: 1.0.0, the first stable release.** Milestones M0 (foundation), M1 (recovery first),
> M2 (public library), M3 (stewardship), M4 (federation) and M6 (optional intelligence: OCR and
> corrections, page comparison, knowledge graph, research assistant) are complete with test
> evidence. M5 (portability) and M7 (operational readiness) continue: macOS, iOS, physical phones
> and ARM64 boards are not tested yet, installers are not code-signed, and the project's update
> keys are not provisioned. [docs/STATUS.md](docs/STATUS.md) says what was verified, how, and what
> is missing.

## Download

Release files are built from the tagged source and listed in `SHA256SUMS`; releases built by GitHub
Actions also carry build-provenance attestations (`gh attestation verify <file> --repo
dragoscv/4eve-library`). Version 1.0.0 was built by the maintainer while Actions was unavailable to
the project: it has no attestations and no macOS builds yet (on a Mac, build from source,
[docs/BUILD.md](docs/BUILD.md)).

| To… | Get |
| --- | --- |
| read and keep libraries on a computer | the **desktop app**: Windows installer (`.exe`), Linux (`.AppImage`, `.deb`) |
| read on a phone or tablet | the **Android app** (`.apk`, signed with the project's key) |
| run a library node, curate, verify or restore | the **`4eve` command-line tool and node** for Windows and Linux (x86-64 and ARM64), with the web app, the recovery tools and the guides |

**[Download page](https://dragoscv.github.io/4eve-library/download/)** (direct links, checksums,
first-start help; also [in Romanian](https://dragoscv.github.io/4eve-library/ro/download/)) ·
[all releases](https://github.com/dragoscv/4eve-library/releases). Installers are not code-signed
yet, so Windows SmartScreen asks before the first start.

From a downloaded archive, the demo library is two commands away:

```sh
./4eve demo --workdir demo                              # .\4eve.exe on Windows
./4eve serve --root demo/library --web web              # then open http://127.0.0.1:8080/
```

## Five-minute local path (from source)

Prerequisites (versions used for the recorded evidence):

| Tool | Version | Needed for |
| --- | --- | --- |
| Rust (MSVC on Windows) | 1.100.1, pinned in `rust-toolchain.toml` | CLI, node, core |
| Node.js | 26.12.1 (22 or newer) | web app build and tests |
| pnpm | 12.3.4 | JavaScript dependencies |
| Python 3 | 3.14.11 with `cryptography` 48.0.0 | independent verifier (signature checks need `cryptography`) |
| Microsoft Edge or Chromium | current | browser journeys only |

```sh
cargo build -p four_eve_cli                       # builds target/debug/4eve
pnpm install                                      # JavaScript dependencies
pnpm --filter @4eve/web build                     # static web app in apps/web/out
./target/debug/4eve demo --workdir .demo/run      # demo library, damage, audit and restore
./target/debug/4eve serve --root .demo/run/library --web apps/web/out
```

Open the printed address (default `http://127.0.0.1:8080/`). On Windows use backslashes
(`.\target\debug\4eve.exe`). The node listens on loopback only unless `--allow-remote` is
given. Expected results:

* `demo` prints each step (fixtures, approvals by a second identity, signing, damaged copies,
  audits, restore, final-copy loss, salvage, tampered inventory) and writes
  `demo-report.json`. It refuses a non-empty directory.
* The web app opens in English even when the browser prefers another language. Choose
  *Română* in the header to switch; the choice is remembered on this device.
* The demo collection is clearly labeled: original sample works with fictional metadata and
  test-only permissions. It is never presented as a real library.

## First recovery exercise

`4eve demo` leaves everything needed in the work directory. The trusted reference is
written separately in `trusted-reference/`, as it would be obtained from an independent
channel.

```sh
W=.demo/run
./target/debug/4eve audit $W/media/copy-a --trust $W/trusted-reference/trust.json   # river.txt missing: incomplete, exit 4
./target/debug/4eve audit $W/media/copy-b --trust $W/trusted-reference/trust.json   # lamp.txt altered: invalid, exit 3
./target/debug/4eve restore --source $W/media/copy-a --source $W/media/copy-b \
    --trust $W/trusted-reference/trust.json --output $W/restored-again             # exact originals, per-object provenance
python $W/restored-again/recovery/four_eve_recovery.py verify $W/restored-again \
    --trust $W/trusted-reference/trust.json                                         # independent verifier: valid, exit 0
./target/debug/4eve catalog build --root $W/restored-again
./target/debug/4eve search river --root $W/restored-again
./target/debug/4eve read River --purpose test --root $W/restored-again
```

The same steps, without this repository, are in `recovery/RECOVERY.txt` inside every
published bundle, and `recovery/reader.html` reads a bundle from local files in a browser.

## Stewardship exercise (custody, repair, handoff)

```sh
W=.demo/run
./target/debug/4eve custody status --root $W/library                  # verification age, damaged copies
./target/debug/4eve custody scrub --all --root $W/library             # full re-read, least recently verified first
./target/debug/4eve repair plan --collection demo --root $W/library   # ranked plan; writes nothing
./target/debug/4eve repair run --collection demo --as ana-curator --root $W/library
./target/debug/4eve identity capabilities --root $W/library           # who may do what, per collection
./target/debug/4eve identity create bea --role curator --root $W/library
./target/debug/4eve collection handoff demo --to bea --as ana-curator --root $W/library   # transition signed by both keys
./target/debug/4eve identity create cy --role curator --root $W/library
./target/debug/4eve collection custodians demo --add cy --threshold 2 --as bea --root $W/library   # proposal: cy must sign
./target/debug/4eve proposal list --state open --root $W/library
./target/debug/4eve proposal sign <proposal-id> --as cy --root $W/library   # 2 of 2: published
```

Damage a file under `$W/library/vault` or `$W/library/collections/demo/objects` first to see
a repair: damaged bytes are quarantined as evidence, verified copies are written and re-read,
and `4eve events` records the result. With a threshold of 2, `release create` opens a proposal
that the other custodian signs, here or on their own device (`proposal export`, `4eve sign`,
`proposal attach`); custodians can also delegate routine publishing to a `publisher`
identity for a bounded period (`collection delegate`). Guides: [curator](docs/CURATOR.md),
[recovery](docs/RECOVERY.md), [succession](docs/SUCCESSION.md).

## Curator workspace exercise (browser)

```sh
W=.demo/curate
./target/debug/4eve demo --workdir $W
./target/debug/4eve serve --root $W/library --web apps/web/out --admin      # answers this machine only
./target/debug/4eve admin code --as ana-curator --root $W/library           # second terminal: one-time code
```

Open `http://127.0.0.1:8080/en/curate/` and enter the code. In *Review queue*, stage the
folder `fixtures/recovery` (give its absolute path). Sign out, sign in with a code for
`radu-reviewer` and approve River, Lamp and Shelf with a reason. Sign in again as
`ana-curator`, open *Release*, check the three editions listed for the first time and publish;
a fresh code confirms it. The node serves release 3 at once, and *Audit log* lists every
request. Details: [curator guide §9](docs/CURATOR.md), [operator guide](docs/OPERATOR.md).

## Federation exercise (two nodes)

```sh
F=.demo/federation
./target/debug/4eve demo --workdir $F/a
./target/debug/4eve trust export --collection demo --output $F/reference --root $F/a/library
./target/debug/4eve serve --root $F/a/library --share --listen 127.0.0.1:8081   # node A shares (leave running)
./target/debug/4eve init --demo --root $F/b                                         # second terminal: node B
./target/debug/4eve identity create olga --role operator --root $F/b
./target/debug/4eve follow add --trust $F/reference --source http://127.0.0.1:8081/bundle/v1/demo --name demo --as olga --sync --root $F/b
./target/debug/4eve verify $F/b/mirrors/demo --trust $F/reference
./target/debug/4eve serve --root $F/b --listen 127.0.0.1:8082                      # B serves its verified mirror
```

B authenticated A's newest release with the reference it was given, fetched only what it
lacked and verified every file; `4eve follow sync` keeps it current, applying withdrawals
before anything new. Node identities, peers and placement checks (`4eve node`, `4eve peer`,
`4eve placement`, and the curator workspace's *Copies* section) measure where verified copies
are: [operator guide](docs/OPERATOR.md), [sync specification](spec/v1/SYNC.md).

## Signed update exercise (TUF)

```sh
U=.demo/updates
./target/debug/4eve dist keygen --output $U/keys/root.pk8      # each holder on their own device
./target/debug/4eve dist keygen --output $U/keys/release.pk8   # one key for targets, snapshot and timestamp here
./target/debug/4eve dist init $U/repo --root-key $U/keys/root.pk8 --targets-key $U/keys/release.pub.json \
  --snapshot-key $U/keys/release.pub.json --timestamp-key $U/keys/release.pub.json
./target/debug/4eve dist publish $U/repo --artifact ./target/debug/4eve --version 0.1.1 --platform demo --recommend --key $U/keys/release.pk8
./target/debug/4eve update check --repo $U/repo --trusted-root $U/repo/metadata/1.root.json --state $U/client --platform demo --installed 0.1.0
./target/debug/4eve update fetch --repo $U/repo --trusted-root $U/repo/metadata/1.root.json --state $U/client --platform demo --installed 0.1.0 --output $U/incoming/4eve
./target/debug/4eve dist status $U/repo
```

`fetch` writes the file only after it matches the signed metadata. Promote an older version
for a trusted rollback (`dist promote`), retract a defective build (`dist retract`), renew
the timestamp routinely (`dist refresh`) and rotate keys through a new root version
(`dist rotate`, `dist sign-root`). Real deployments keep root keys offline with different
people ([operator guide](docs/OPERATOR.md), application updates).

## Screenshots of working screens

Captured by the browser tests (`apps/web/e2e/layout.spec.ts`) against the demo library.

| Home (1280 px) | Search (1280 px) | Edition (1280 px) |
| --- | --- | --- |
| ![Home](docs/screenshots/1280-home.png) | ![Search](docs/screenshots/1280-search.png) | ![Edition](docs/screenshots/1280-edition.png) |
| **Reader (1280 px)** | **My Library (1280 px)** | **Home in Romanian** |
| ![Reader](docs/screenshots/1280-reader.png) | ![My Library](docs/screenshots/1280-library.png) | ![Home in Romanian](docs/screenshots/1280-home-ro.png) |
| **Home (360 px)** | **Reader (360 px)** | **Search (3440 px)** |
| ![Home on a phone](docs/screenshots/360-home.png) | ![Reader on a phone](docs/screenshots/360-reader.png) | ![Search on an ultrawide display](docs/screenshots/3440-search.png) |

## Verification

```sh
node scripts/verify.mjs          # everything: Rust fmt/clippy/tests, Python vectors, i18n, web types/lint/unit/build, browser journeys, desktop and mobile apps
node scripts/verify.mjs --fast   # formatting, unit tests, i18n, vectors, web types/lint/unit (about 20 s)
```

Every step is listed in the summary, including the steps `--fast` does not run. Browser
journeys use the installed Microsoft Edge; set `PW_CHANNEL=chromium` after
`npx playwright install chromium` to use Playwright's Chromium instead.

## Supported platforms

| Platform | State |
| --- | --- |
| Windows 11 x64 | built and tested (all evidence in `docs/STATUS.md`); the 1.0.0 archive and installer were smoke-tested |
| Linux x86-64 | built and tested on Ubuntu 24.04 (WSL2): Rust test suite, README shell exercises, restore exercise; the 1.0.0 archive, built on Debian 12, needs glibc 2.34 and ran its demo on Debian 12 and Ubuntu 22.04; container image and systemd unit in [`deploy/`](deploy/README.md) |
| Linux ARM64 (for example Raspberry Pi 4B) | the 1.0.0 archive and the container image are cross-compiled and were run under emulation only; real hardware not yet exercised |
| macOS | expected to work (no platform-specific code); not built or executed yet (the `verify` workflow covers it once GitHub Actions runs for the project) |
| Desktop app (Tauri 2, [`apps/desktop`](apps/desktop/README.md)) | built and tested through its real window on Windows 11 and on Ubuntu 24.04 (WSL2, Xvfb); 1.0.0 ships a Windows installer and a Linux AppImage and `.deb` (glibc 2.39: Ubuntu 24.04, Debian 13 or later), not code-signed; macOS not built |
| Mobile app (Expo, [`apps/mobile`](apps/mobile/README.md)) | Android: built and tested through the real app on an Android 15 emulator; the 1.0.0 APK (arm64-v8a, armeabi-v7a, x86_64) is signed with the project's key; iOS not built; no physical device used |

## Offline behavior and its limits

* The CLI, the node and the recovery tools contain no network code paths beyond the local
  HTTP listener. Verification, restore, search and reading work with networking disabled.
* The web app installs an application shell for offline start. Editions saved offline are
  kept in the browser after their SHA-256 matches the signed release. Browsers may evict
  this storage; *My Library* can request persistent storage, but **a browser copy never
  counts as a preservation copy**.
* Service workers require a secure context: `http://127.0.0.1` and `http://localhost` work;
  other LAN addresses need HTTPS (see [docs/OPERATOR.md](docs/OPERATOR.md)).

## Repository map

| Path | Contents |
| --- | --- |
| `crates/core` | format, strict JSON, digests, signatures, trust, verification, restore |
| `crates/policy` | rights evaluation with reason codes |
| `crates/storage` | workspace, roles and capability matrix, staged import, review, releases, custody vault, scrub and repair, handoff and succession |
| `crates/catalog` | search index (SQLite FTS5), normalization, citations |
| `crates/update` | signed application updates: TUF repository tooling and verifying client (`tough`) |
| `crates/intelligence` | optional intelligence: OCR providers and layers, the knowledge graph, and the research assistant (passages, local embeddings, hybrid retrieval, extractive answers with verified citations) |
| `crates/cli` | `4eve` CLI and local node (`4eve serve`) |
| `apps/web` | Next.js 16 static PWA: portal, reader, personal library |
| `apps/desktop` | Tauri 2 desktop app: libraries from folders and removable media, one window per library, opt-in volunteer preservation |
| `apps/mobile` | Expo (React Native) mobile app: a node's collections, search, reading, a chosen subset kept on the device |
| `packages/i18n` | English (canonical), Romanian and pseudo-locale UI strings with checks |
| `tools/recovery` | independent Python verifier, offline reader, plain-text recovery guide |
| `spec/` | interchange format, trust model, data dictionary, error codes, test vectors |
| `fixtures/` | the mandatory recovery fixture (river, lamp, shelf) |
| `docs/` | status, requirements matrix, decisions and guides |
| `site/` | the documentation site and its download pages (MkDocs; `node site/build.mjs`) |
| `scripts/` | verification, releases, versions, bills of materials, the offline build kit |
| `.github/workflows/` | continuous verification on four platforms, releases built from tags, the site |

## Documentation

* [Product](docs/PRODUCT.md), [architecture](docs/ARCHITECTURE.md) and
  [architecture decisions](docs/DECISIONS/README.md)
* [Status and evidence](docs/STATUS.md) and [requirements matrix](docs/REQUIREMENTS.md)
* Guides: [reader](docs/READER.md), [desktop app](apps/desktop/README.md), [mobile app](apps/mobile/README.md), [curator](docs/CURATOR.md), [operator](docs/OPERATOR.md),
  [OCR, knowledge graph and research assistant](docs/INTELLIGENCE.md),
  [benchmarks](docs/BENCHMARKS.md),
  [recovery](docs/RECOVERY.md), [succession](docs/SUCCESSION.md), [rights](docs/RIGHTS.md),
  [privacy](docs/PRIVACY.md), [accessibility](docs/ACCESSIBILITY.md), [languages](docs/I18N.md),
  [governance (proposal)](docs/GOVERNANCE.md)
* Security: [policy](SECURITY.md) and [threat model](docs/THREAT-MODEL.md)
* [Contributing](CONTRIBUTING.md), [code of conduct](CODE_OF_CONDUCT.md), [changelog](CHANGELOG.md),
  [release checklist](docs/RELEASE-CHECKLIST.md), [compatibility](docs/COMPATIBILITY.md)
* Specification: [spec/README.md](spec/README.md)
* Everything above, searchable: <https://dragoscv.github.io/4eve-library/>

## License

* **Code**: [Apache License 2.0](LICENSE).
* **Documentation and the specification's prose**: [CC BY 4.0](LICENSES/CC-BY-4.0.txt); schemas,
  OpenAPI documents and the error-code registry: CC BY 4.0 or Apache-2.0, so implementations can
  copy them next to their code.
* **Test vectors, fixtures and dependency inventories**: [CC0 1.0](LICENSES/CC0-1.0.txt).

Each path's license is declared in [REUSE.toml](REUSE.toml); [docs/LICENSING.md](docs/LICENSING.md)
explains what each means in practice (ADR-0021). Collection metadata is licensed by each
collection's curators, and content is governed by each item's rights record, never by these
licenses. Third-party components keep their own licenses: Source Serif 4 (SIL Open Font License
1.1), PDF.js (Apache License 2.0) and the dependencies listed in
[docs/DEPENDENCIES.md](docs/DEPENDENCIES.md).
