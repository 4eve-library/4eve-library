/* 4Eve Library service worker.
 * Caches only the application shell so the app can start without a network. Book files saved
 * for offline reading are stored separately (IndexedDB), only after their SHA-256 is verified.
 * API responses are never cached here. A browser cache is not a preservation copy.
 * The precache list and version are injected by scripts/precache.mjs after `next build`.
 */
const VERSION = "__PRECACHE_VERSION__";
const CACHE = "4eve-shell-" + VERSION;
const PRECACHE = /* __PRECACHE_LIST__ */ [];

self.addEventListener("install", (event) => {
  event.waitUntil(
    (async () => {
      const cache = await caches.open(CACHE);
      // addAll is atomic: either the whole shell is stored or installation fails and is retried.
      await cache.addAll(PRECACHE.map((url) => new Request(url, { cache: "reload" })));
      await self.skipWaiting();
    })(),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      for (const key of await caches.keys()) {
        if (key.startsWith("4eve-shell-") && key !== CACHE) await caches.delete(key);
      }
      await self.clients.claim();
    })(),
  );
});

function pagePath(url) {
  let path = url.pathname;
  const last = path.split("/").pop() || "";
  if (!path.endsWith("/") && !last.includes(".")) path += "/";
  return path.endsWith("/") ? path + "index.html" : path;
}

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin || url.pathname.startsWith("/api/")) return;
  if (request.mode === "navigate") {
    event.respondWith(
      (async () => {
        try {
          return await fetch(request);
        } catch (error) {
          const cache = await caches.open(CACHE);
          const page = (await cache.match(pagePath(url))) || (await cache.match("/404.html"));
          if (page) return page;
          throw error;
        }
      })(),
    );
    return;
  }
  event.respondWith(
    (async () => {
      const cache = await caches.open(CACHE);
      const hit = await cache.match(url.pathname, { ignoreSearch: true });
      return hit || fetch(request);
    })(),
  );
});