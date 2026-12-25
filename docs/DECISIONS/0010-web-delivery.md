# ADR-0010: Web delivery as a static PWA served by the node

Status: accepted (2026-12-24)

**Decision.** The public portal, reader and personal library are a Next.js 16 App Router
application built with `output: "export"` into plain files (`apps/web/out`). The 4Eve node
serves those files and the `/api/v1` endpoints from one origin, so the browser needs no
cross-origin access, and no Node.js server runs in production.

* **Data.** Pages are static shells; catalog data comes from the node at runtime. Record
  identifiers travel in query strings (`/en/edition/?c=demo&id=…`) because static export
  cannot enumerate runtime records. Search terms never do: they live in the tab's session
  storage and are sent in a POST body. A shareable link is created only on request.
* **Languages.** `[locale]` is the root layout (`<html lang>` is correct before any script
  runs) for `en`, `ro` and the hidden pseudo-locale `en-XA`. `/` opens English unless a
  language was chosen on this device; browser and OS preferences are ignored. A choice made
  through a language link (`#lang` marker) is stored even if the click happens before
  hydration. Messages are passed from the server layout, so each page carries only its own
  catalog.
* **Security.** The node computes a per-page CSP with SHA-256 hashes of inline scripts
  (Next's bootstrap and the pre-paint theme script), sends a worker-compatible CSP for
  JavaScript, and refuses foreign hosts and cross-origin writes. EPUB chapters are sanitized
  with an allow-list and rendered in `srcdoc` iframes with `sandbox="allow-same-origin"` and
  no script permission; they inherit the page CSP, so remote resources are blocked twice.
  PDF.js runs its worker from the node's origin with eval disabled by CSP.
* **Integrity.** The reader shows bytes only after their SHA-256 matches the signed
  release, whether they come from the node or from an offline copy.
* **Offline.** A hand-written service worker precaches the application shell (list and
  version generated after the build) and never caches API responses. Editions saved for
  offline reading are stored in IndexedDB together with their metadata, only when
  `offline_export` is permitted and after verification.
* **Personal data.** Shelves, favorites, progress, annotations and saved searches live in
  IndexedDB and are exported/imported as `4eve.personal-export/1` JSON. Nothing personal is
  sent to the node.

**Workarounds recorded.** Next.js 16.5.3 writes nested segment-prefetch files
(`__next.$d$locale/search/__PAGE__.txt`) but requests flat names
(`__next.$d$locale.search.__PAGE__.txt`); `apps/web/scripts/export-fixes.mjs` copies them to
the requested names after the build. Remove it when Next writes flat names.

**Alternatives.** A Node.js server (`next start`): rejected, it adds a runtime that the
library's survival should not depend on. Hash routing: rejected for poorer accessibility and
link semantics. Workbox/next-pwa: rejected to avoid an unnecessary dependency for a small,
auditable worker. Rendering EPUB XHTML directly into the page: rejected in favour of an
isolated document.

**Consequences.** Any static host can serve the app, but the API (and therefore policy
enforcement) always comes from a 4Eve node. Service workers need a secure context:
loopback works, other LAN origins need HTTPS (docs/OPERATOR.md).
