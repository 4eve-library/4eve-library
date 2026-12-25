# ADR-0020: A mobile app as a client of a node, with a verified shelf of saved editions

Status: accepted (2026-12-24)

**Context.** The specification asks for a mobile app built with "Expo/React Native, shared typed
contracts, native modules where needed" for "small catalog subsets, reading, selective offline
download" (AR-06), and a native test harness for it. Phones are intermittently connected, have
little storage, and cannot run the Rust node in the background. Saved copies must not outlive a
withdrawal unnoticed, must never show bytes that differ from the signed release, and must not leak
reading to the network. React Native requires the exact React version its renderer was built
with, which differs from the web app's.

**Decision.**

1. **A client of a node's public API.** The app reads `/api/v1` of a node the person chooses, with
   the published contract's TypeScript types (type-only imports). It holds no keys, writes no
   records and runs no node; libraries stay with nodes, desktop apps and removable media.
2. **A dependency tree of its own.** `apps/mobile` is outside the pnpm workspace, installed with npm
   from its own lockfile, with its own bill of materials (`sbom/4eve-mobile.cdx.json`). It shares the
   interface strings (`packages/i18n`) and the contract types by path; Metro watches nothing else.
3. **Addresses.** `https://` anywhere; plain `http://` only to this device, refused by the app before
   any request and by Android's network security configuration. The app also trusts certificate
   authorities the person installed, so that a library on a local network can use its own authority
   (as docs/OPERATOR.md describes); the threat model records the cost.
4. **A verified shelf.** Only files whose `save_offline` decision allows it are saved; every file is
   checked against the SHA-256 in the signed release before anything is kept and again before it is
   shown. With the library unreachable, saved editions open from the shelf. When the app asks the
   library (on opening an edition or with *Check with the library*), withdrawn editions are removed;
   an unreachable library changes nothing. App data is excluded from device backups; the only
   permission is Internet access.
5. **Reading.** Plain text is read in the app with adjustable size; EPUB, PDF and scans are listed and
   open in the web reader or the desktop app, which already render them safely.
6. **Tested through the real app.** Unit tests cover the platform-independent core with Node's test
   runner; journeys drive the release build on an Android emulator through adb and UI Automator
   against a fresh demo node reached through `adb reverse`, and refuse to run on a physical device.

**Consequences.** The mobile app adds no formats, no policy code and no authority; it inherits the
node's decisions and the release's checksums. Saved copies are a controlled cache, removed only when
the app reaches the library again. Reading EPUB and PDF on the phone itself, background downloads,
iOS, and synchronization of personal data between devices (SY-07) remain to be built. On Windows the
Android build needs a CMake whose Ninja handles long paths (apps/mobile/README.md).
