# Building 4Eve Library

## Toolchain

| Tool | Version | Where it is pinned |
| --- | --- | --- |
| Rust | 1.100.1 (MSVC on Windows) | `rust-toolchain.toml` (rustup installs it on first use) |
| Node.js | 22 or newer (26.12.1 used for the recorded evidence on Windows, 20.20.2 worked on Linux) | `package.json` `engines` |
| pnpm | 12.3.4 | `package.json` `packageManager` (corepack) |
| Python | 3.8 or newer, with `cryptography` for signature checks | only for the independent recovery tool and tests |

Obtain toolchains from their projects' own distribution channels and check their published
checksums or signatures; the build does not download or run anything else that the lockfiles
do not pin (`Cargo.lock`, `pnpm-lock.yaml`, both used with `--locked`/`--frozen-lockfile`).

## Commands

```sh
cargo build --release --locked -p four_eve_cli     # target/release/4eve
pnpm install --frozen-lockfile
pnpm --filter @4eve/web build                      # apps/web/out (static, served by the node)
node scripts/verify.mjs                            # everything that is checked before a release
node scripts/release.mjs --version X.Y.Z --output dist   # archive, SHA256SUMS, SBOM (docs/RELEASE-CHECKLIST.md)
docker build -f deploy/docker/Dockerfile -t 4eve-library:dev .   # container image (deploy/README.md)
```

The desktop app (`apps/desktop`) is a Cargo workspace of its own that needs the platform's web view
(WebView2, WebKitGTK 4.1 development files, or WKWebView); its build, installer and tests are
described in [apps/desktop/README.md](../apps/desktop/README.md). Its lockfile is
`apps/desktop/src-tauri/Cargo.lock`, with its own bill of materials (`sbom/4eve-desktop.cdx.json`).
The mobile app (`apps/mobile`) installs its dependencies with npm from its own lockfile (`npm ci`)
and builds with the Android SDK, a JDK and Gradle, which download further Android artifacts; see
[apps/mobile/README.md](../apps/mobile/README.md). Neither app is part of the offline build kit.

## Without network access: the offline build kit

`node scripts/offline-kit.mjs --output <new dir>` (needs network once) writes a kit with the
sources, every crate vendored (`source/vendor`, used through `source/.cargo/config.toml`), every
JavaScript package of the lockfile for Windows, Linux and macOS on x64 and arm64
(`pnpm-store/`), the package metadata pnpm's supply-chain checks read (`pnpm-cache/`), pnpm itself
as standalone executables per platform (`tools/`), instructions (`BUILD-OFFLINE.md`), `KIT.json`
and `SHA256SUMS`. About 2.7 GB (2.9 GB in decimal units); only the Rust toolchain and Node.js
must be installed beforehand.

`node <kit>/source/scripts/offline-kit.mjs --check <kit>` verifies every checksum and then builds
the CLI and the web app from a scratch copy, with a fresh cargo home, an empty pnpm state and
`--offline --frozen-store`, so nothing can come from this computer's caches or the network.

| Kit made on | Checked on | Network during the check | Result |
| --- | --- | --- | --- |
| Windows 11 x64 | the same machine | present but refused by the tools (`--offline`, fresh caches) | 38,343 files match; CLI built in 84–107 s; web app built |
| Windows 11 x64 | Ubuntu 24.04 (WSL2) after copying the kit as files | none: a network namespace with only loopback (`unshare -rn`, `ip link set lo up`) | 38,343 files match; CLI built in 76 s; web app built (232 files) |

## Reproducibility

Release builds of the CLI compared byte for byte:

| Build | Profile | Paths | Result (Ubuntu 24.04, Rust 1.100.1) |
| --- | --- | --- | --- |
| two clean builds, different source and target directories | `release` (thin LTO, 4 units) | remapped source, cargo and rustup prefixes | differ: the remapping rule is part of the compiler flags, so symbol hashes differ |
| two clean builds, same directories | `release` | same | differ only in the symbol table (`.llvm.<hash>` suffixes of parallel thin LTO) and the build id; code and data sections identical |
| two clean builds, same directories | `reproducible` (fat LTO, 1 unit) | same | **identical** (SHA-256 `fa0e084b…9996ee`, about 2 min 50 s each) |

Use `cargo build --profile reproducible --locked -p four_eve_cli` with
`RUSTFLAGS="--remap-path-prefix=<repo>=/build --remap-path-prefix=<cargo home>=/cargo --remap-path-prefix=<rustup home>=/rustup"`
from the same directory path (`scripts/release.mjs` does this; the container image builds in
`/src`). Windows builds were not compared; the MSVC linker's defaults differ from GNU ld and
are untested here.

Rust embeds absolute paths unless they are remapped; the release script and this test use
`--remap-path-prefix` for the source directory, cargo home and rustup home. Builds on different
platforms are different binaries by nature; compare like with like. The web app's output is
plain files: compare its precache manifest (`apps/web/out/precache-manifest.json`, version hash
of every file) between two builds.
