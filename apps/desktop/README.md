# 4Eve Library for desktop computers

`apps/desktop` is the desktop app (AR-05, Tauri 2). It opens libraries kept in folders on this
computer or on removable media, checks copies against a trusted reference obtained separately,
and reads them offline through the same web interface every 4Eve node serves. People who choose to
can also help preserve collections by keeping verified copies on their computer. The design is
recorded in [ADR-0019](../../docs/DECISIONS/0019-desktop-app.md).

## What it does

- **Open a library**: a curator workspace (`4eve-workspace.json`), a copy restored or checked
  before (it carries `local/trust.json`, written by `4eve restore`), or any copy together with its
  trusted reference. Libraries stay where they are; nothing is uploaded.
- **Check a copy**, for example on a USB drive: `4eve verify` reads every file and authenticates
  the release with the reference the person chose. A copy that is not valid cannot be opened from
  the check; an incomplete one can be read as far as it goes.
- **One window per library**, served by a `4eve serve` child process on `127.0.0.1` and a port kept
  per library (so books saved for offline reading and notes in the web view stay with it). The
  window shows only that origin; other links open in the system browser; it has no access to the
  app's commands.
- **Help preserve collections** (optional): choose an empty folder, add a collection with its
  trusted reference and a source (a folder on removable media, an `https://…/bundle/v1/…` address,
  or `http://` on this computer), set a storage limit per collection and a data limit per update,
  update automatically every 6 or 24 hours while the app is open (outside chosen quiet hours) or
  only on request; check, pause, resume or stop each collection; stop helping at any time. Every
  file is authenticated before it is kept. The app serves nothing to other computers.
- **Recent libraries** and the **language** (English by default, Romanian) are remembered on this
  computer only.

The launcher (`ui/`) is plain HTML, CSS and JavaScript with a self-only content security policy.
Its strings come from the shared catalog (`packages/i18n/messages`, keys `desktop.*`). It is usable
by keyboard, at 360 px and with screen readers, and it is checked with axe (WCAG 2.2 AA) in the
journeys.

## Layout

| Path | What |
| --- | --- |
| `src-tauri/src/lib.rs` | commands, library windows, automatic volunteer updates |
| `src-tauri/src/node.rs` | the CLI as a child process: `serve`, start-up, errors, ports |
| `src-tauri/src/library.rs` | what a folder holds, checking a copy, recent libraries, settings |
| `src-tauri/src/volunteer.rs` | volunteer preservation: folder, collections, limits, schedule |
| `src-tauri/capabilities/launcher.json` | the app's commands, granted to the launcher window only |
| `src-tauri/tauri.conf.json` | windows, content security policy, bundle (sidecar, resources) |
| `ui/` | the launcher |
| `scripts/prepare.mjs` | puts the CLI sidecar in place and checks that the web interface is built |
| `scripts/icons.mjs` | regenerates the icons from `ui/icon.svg` |
| `tests/desktop.e2e.mjs` | journeys through the real app window (WebDriver) |

`src-tauri` is a Cargo workspace of its own, so the core, CLI and node never depend on a web view.

## Build

Prerequisites: Rust 1.85 or later, Node.js 22 and pnpm (for the web interface), and the platform's
web view with its development files:

- Windows 10 or 11: Microsoft Edge WebView2 (part of Windows 11) and the MSVC build tools.
- Linux: WebKitGTK 4.1 and libsoup 3 development files (Ubuntu 24.04: `libwebkit2gtk-4.1-dev`
  and `libsoup-3.0-dev`; see Tauri's list of Linux prerequisites for the rest of a build machine).
- macOS: the Xcode command line tools. Built and tested by the `verify` workflow (macOS 15, Apple
  silicon); the launcher journeys need a WebDriver for macOS's web view, which `tauri-driver` lacks.

```sh
pnpm --filter @4eve/web build                         # the web interface, apps/web/out
cargo build -p four_eve_cli                           # the CLI shipped as the sidecar
node apps/desktop/scripts/prepare.mjs --cli target/debug/4eve   # 4eve.exe on Windows
cargo build --manifest-path apps/desktop/src-tauri/Cargo.toml
apps/desktop/src-tauri/target/debug/4eve-desktop      # run it
```

The build copies the CLI next to the app, and the web interface and the recovery tools
(`tools/recovery`) into its resources. An installer is made with the Tauri CLI after placing a
release CLI (`cargo build --release -p four_eve_cli`, then `prepare.mjs --cli target/release/4eve`):
`npx @tauri-apps/cli@2.13.1 build` in `apps/desktop` writes the installers of the platform it runs
on under `src-tauri/target/release/bundle/`: NSIS on Windows (`tauri.conf.json`), a DMG on macOS,
ad-hoc signed (`tauri.macos.conf.json`), and an AppImage and a `.deb` on Linux
(`tauri.linux.conf.json`). The release workflow (`.github/workflows/release.yml`) builds them for
every release. Installers are not code-signed yet: there are no certificates (ADR-0022).

## Test

```sh
FOUR_EVE_BIN=target/debug/4eve cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
node apps/desktop/tests/desktop.e2e.mjs
```

The Rust tests run against the real CLI and a fresh demo library: folders are recognized, copies
are checked (valid, incomplete, tampered), a node serves a library and the web interface and stops
with its owner, and by itself when the app ends without stopping it; the volunteer mode refuses
unsuitable folders, refuses a release larger than the storage limit, keeps, checks, pauses and
resumes a collection, finds a damaged file and fetches it again, runs updates on schedule outside
quiet hours and stops.

The journeys drive the real app through WebDriver: `tauri-driver` (`TAURI_DRIVER`) with Microsoft
Edge WebDriver matching the installed WebView2 (`MSEDGEDRIVER`) on Windows, or WebKitWebDriver
(`WEBKIT_WEBDRIVER`, package `webkit2gtk-driver`) on Linux, where `xvfb-run` provides a display.
They use a fresh demo, their own configuration folder and web view profile, and never touch the
user's settings or libraries. `node scripts/verify.mjs` runs the tests and the journeys and says
why when a machine cannot run them.

## Configuration and data

| What | Where |
| --- | --- |
| Recent libraries, language, volunteer choices (`recent.json`, `settings.json`, `volunteer.json`) | the platform's configuration folder for the app, or `FOUR_EVE_DESKTOP_CONFIG` (for example a portable setup on removable media) |
| Books saved for offline reading, notes, shelves | the web view's own storage for each library's origin (on Windows, `WEBVIEW2_USER_DATA_FOLDER` overrides its folder) |
| Copies kept as a volunteer | the folder chosen, an ordinary 4eve workspace (`4eve follow list --root <folder>`) |

`FOUR_EVE_BIN` and `FOUR_EVE_WEB` point the app to another CLI or web interface. Automatic updates
are checked every minute (`FOUR_EVE_DESKTOP_TICK` seconds in tests).

## Open items

- The application identifier is `io.github.dragoscv.foureve` (ADR-0022); builds made before 1.0.0
  used `invalid.foureve.library`, so their configuration folder is not carried over.
- Installers are not code-signed (no certificates yet): Windows SmartScreen and macOS Gatekeeper
  warn before the first start. An update channel for the app itself (the signed update repository
  of ADR-0013 serves the CLI) needs the owner's update keys.
- macOS is not built or tested (no machine); Linux runs under WSL2 with Xvfb only.
- Volunteer mode does not detect mains power or metered connections; people use the schedule,
  quiet hours and pause. Kept copies are not served to other computers from the app.
- Opt-in synchronization of personal data between devices (SY-07) is not built.