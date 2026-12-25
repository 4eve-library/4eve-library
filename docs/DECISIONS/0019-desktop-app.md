# ADR-0019: A desktop app around the same node: launcher, one window per library, opt-in preservation

Status: accepted (2026-12-24)

**Context.** The specification asks for a desktop app built with "Tauri 2 with shared React
components and Rust core", for "native file handles, durable offline libraries, removable media"
(AR-05), a native test harness for desktop flows, and opt-in volunteer hosting whose "storage,
traffic, CPU, power, and content preferences are explicit, bounded, and reversible" (J-PRESERVE).
The desktop app must not become a second implementation of reading, verification, policy or
sync: those already exist in the Rust core, the CLI and the node, are covered by the recovery,
federation and policy tests, and must behave identically everywhere. The core must keep building
on machines without a web view (servers, containers, the offline build kit).

**Decision.**

1. **A separate Cargo workspace.** `apps/desktop/src-tauri` is its own workspace with its own
   lockfile (and its own bill of materials, `sbom/4eve-desktop.cdx.json`), so the platform web view
   (WebView2, WebKitGTK, WKWebView) never becomes a dependency of the core, CLI or node. Tauri and
   its plugins are pinned exactly (Tauri 2.13; the 3.0 line is not used).
2. **The node is the engine, shipped as a sidecar.** The app runs the `4eve` CLI that it ships
   (`binaries/4eve-<target>`, copied next to the app) instead of linking the core crates: libraries
   are read, verified and served by exactly the program every other installation runs, and a fix
   to the node reaches the desktop by rebuilding with it. Each library opens in a window of its own
   that loads the shared web interface (the same React app, `apps/web/out`, bundled as a resource)
   from a `4eve serve` child bound to `127.0.0.1` on a port remembered per library, so the web view's
   origin, and with it the reader's saved books and notes, stays the same across sessions.
3. **Isolation between the app and what it shows.** The launcher is a small page of plain HTML,
   CSS and JavaScript with a self-only content security policy; its strings come from the shared
   catalog (`packages/i18n`). The app's commands are granted by capability to the launcher window
   only and each command checks the window again. Library windows get no access to the app;
   they may navigate only within their node's origin, and other links open in the system browser.
   Nodes are started without `--admin` or `--share`.
4. **Nodes never outlive the app.** A node stops when its window closes and when the app exits,
   and by itself when the app ends in any other way (a crash, a forced stop): it is started with
   `serve --stop-with-stdin` and the app holds the pipe, which the operating system closes when the
   app's process ends.
5. **Removable media are checked against a reference obtained separately.** A copy that does not
   carry a reference written by `4eve restore` opens only with a `trust.json` the person chooses;
   "Check a copy" runs `4eve verify`, reads every file and refuses to open a copy that is not valid.
   Libraries are never moved or uploaded.
6. **Volunteer preservation is opt-in and bounded.** Nothing is fetched until a person chooses a
   folder and adds a collection with its trusted reference and a source (a folder on removable
   media, an `https://` bundle view, or `http://` on this machine). The folder is an ordinary
   workspace with one operator identity (`volunteer`); a curator's workspace or a folder with
   other files is refused. Each collection has a storage limit (`follow add --quota-bytes`), each
   update a data limit (`follow sync --max-bytes`); automatic updates are off unless chosen (every
   6 or 24 hours), run only while the app is open and never in the quiet hours chosen (local
   time), one at a time. Collections can be checked (`audit`: damaged files are set aside and
   fetched again), paused, resumed and stopped (deleting the copy or keeping its files); stopping
   helping keeps the folder. The app serves nothing to other computers: sharing a kept copy means
   exporting it to removable media or running a node.
7. **Tested through the real window.** Rust tests run every command against the real CLI and a
   fresh demo; WebDriver journeys (tauri-driver with Microsoft Edge WebDriver on Windows,
   WebKitWebDriver on Linux) drive the real app with its own configuration folder and web view
   profile, check WCAG 2.2 AA with axe, and confirm that every node stops.

**Consequences.** The desktop app adds no new data paths, formats or policy code: what it can do
is what the CLI and node can do, and it inherits their tests and fixes. The cost is a second
process per open library and a launcher that is not React (it has a few screens and no shared
components to reuse). Power and network-type preferences (only on mains power, not on metered
connections) are not detected; people control them with the schedule, quiet hours and pause.
The application identifier (`invalid.foureve.library` at first, `io.github.dragoscv.foureve` since
ADR-0022), installer signing and the app's own update channel waited for owner decisions (domain,
signing keys, update roots); ADR-0022 records the identifier and signing chosen.
