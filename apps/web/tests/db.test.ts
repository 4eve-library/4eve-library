import "fake-indexeddb/auto";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { errorCode } from "@/lib/api";
import { createReport, createReviewRequest } from "@/lib/cases";
import { all, DB_NAME, deleteEverything, exportAll, importAll, put, saveOffline } from "@/lib/db";
import { loadEdition, saveEditionOffline } from "@/lib/offline";

describe("personal data store", () => {
  beforeEach(async () => {
    await deleteEverything();
  });

  it("exports without book bytes and re-imports into an empty profile", async () => {
    await put("favorites", { key: "demo/e1", catalog: "demo", edition: "e1", title: "River", added: "2026-01-01T00:00:00Z" });
    await put("shelves", { id: "shelf_1", name: "Winter", created: "2026-01-01T00:00:00Z", items: [{ catalog: "demo", edition: "e1", title: "River", added: "2026-01-01T00:00:00Z" }] });
    await saveOffline(
      { key: "demo/e1", catalog: "demo", edition: "e1", title: "River", saved: "2026-01-01T00:00:00Z", response: {} as never },
      [{ key: "demo/a1", catalog: "demo", edition: "e1", artifact: "a1", sha256: "00", media_type: "text/plain", bytes: 3, data: new ArrayBuffer(3), saved: "2026-01-01T00:00:00Z" }],
    );
    const exported = await exportAll();
    expect(exported.schema).toBe("4eve.personal-export/1");
    expect(JSON.stringify(exported)).not.toContain("ArrayBuffer");
    expect(exported.offline).toEqual([{ catalog: "demo", edition: "e1", title: "River" }]);
    await deleteEverything();
    expect(await all("favorites")).toEqual([]);
    const count = await importAll(JSON.stringify(exported));
    expect(count).toBe(2);
    expect((await all("shelves"))[0]!.items).toHaveLength(1);
    expect(await all("files")).toEqual([]);
  });

  it("rejects malformed or foreign files without partial writes", async () => {
    await expect(importAll("{")).rejects.toThrow("IMPORT_INVALID_JSON");
    await expect(importAll(JSON.stringify({ schema: "other/1" }))).rejects.toThrow("IMPORT_UNSUPPORTED_SCHEMA");
    const bad = { schema: "4eve.personal-export/1", favorites: [{ key: "k", catalog: "c", edition: "e", title: "ok" }], shelves: [{ id: 1 }] };
    await expect(importAll(JSON.stringify(bad))).rejects.toThrow("IMPORT_INVALID_RECORD");
    expect(await all("favorites")).toEqual([]);
    // A valid section followed by a malformed one: nothing is written either.
    const shelf = { id: "shelf_1", name: "Winter", created: "2026-01-01T00:00:00Z", items: [] };
    await expect(importAll(JSON.stringify({ schema: "4eve.personal-export/1", shelves: [shelf], favorites: "not a list" }))).rejects.toMatchObject({ code: "IMPORT_INVALID_RECORD" });
    expect(await all("shelves")).toEqual([]);
  });

  it("tells a file or a library from a newer version of the app apart from a foreign one", async () => {
    await expect(importAll(JSON.stringify({ schema: "4eve.personal-export/2", shelves: [] }))).rejects.toMatchObject({ code: "IMPORT_NEWER_SCHEMA" });
    await expect(importAll(JSON.stringify({ schema: "4eve.other-export/2" }))).rejects.toMatchObject({ code: "IMPORT_UNSUPPORTED_SCHEMA" });
    await deleteEverything();
    await new Promise<void>((resolve, reject) => {
      const req = indexedDB.open(DB_NAME, 99);
      req.onsuccess = () => {
        req.result.close();
        resolve();
      };
      req.onerror = () => reject(req.error);
    });
    const failure = await all("favorites").catch((e: unknown) => e);
    expect(errorCode(failure)).toBe("STORAGE_NEWER_VERSION");
  });
});

describe("rights reports and controlled caches", () => {
  beforeEach(async () => {
    await deleteEverything();
  });

  const response = {
    collection: { id: "col_aaaaaaaaaaaaaaaaaaaaaaaaaa", title: "Demo", release: { sequence: 2, sha256: "ab".repeat(32) } },
    edition: { id: "edn_bbbbbbbbbbbbbbbbbbbbbbbbbb", title: "River" },
  } as unknown as import("@/lib/types").EditionResponse;

  it("keeps contact and evidence out of this device and lets the reader follow the case", async () => {
    const { record, text } = await createReport("demo", response, { kind: "privacy", description: "My address is printed on page 3.", evidence: "Letter of 2 May", contact: "me@example.invalid" });
    expect(record.token).toMatch(/^[0-9a-f]{64}$/);
    const file = JSON.parse(text);
    expect(file).toMatchObject({ schema: "4eve.case-report/1", request: "report", kind: "privacy", token: record.token, edition_id: response.edition.id, collection_id: response.collection.id, evidence: "Letter of 2 May", contact: "me@example.invalid" });
    const stored = await all("reports");
    expect(stored).toHaveLength(1);
    expect(JSON.stringify(stored)).not.toContain("me@example.invalid");
    expect(JSON.stringify(stored)).not.toContain("Letter of 2 May");
    const review = JSON.parse((await createReviewRequest(stored[0]!, "cas_cccccccccccccccccccccccccc", "Please look again.")).text);
    expect(review).toMatchObject({ request: "review", token: record.token, case_id: "cas_cccccccccccccccccccccccccc", grounds: "Please look again." });
    expect((await all("reports"))[0]!.review_requested).toBeTruthy();
    const exported = await exportAll();
    expect(exported.reports).toHaveLength(1);
    await deleteEverything();
    expect(await importAll(JSON.stringify(exported))).toBe(1);
    expect((await all("reports"))[0]!.token).toBe(record.token);
  });

  it("removes a withdrawn edition's saved bytes but keeps the reader's notes", async () => {
    await saveOffline(
      { key: "demo/e1", catalog: "demo", edition: "e1", title: "River", saved: "2026-01-01T00:00:00Z", response: {} as never },
      [{ key: "demo/a1", catalog: "demo", edition: "e1", artifact: "a1", sha256: "00", media_type: "text/plain", bytes: 3, data: new ArrayBuffer(3), saved: "2026-01-01T00:00:00Z" }],
    );
    const note = { id: "ann_1", editionKey: "demo/e1", catalog: "demo", edition: "e1", artifact: "a1", title: "River", kind: "note" as const, anchor: { quote: "q", prefix: "", suffix: "", block: 0, offset: 0, sha256: "00" } as never, note: "mine", created: "2026-01-01T00:00:00Z", updated: "2026-01-01T00:00:00Z" };
    await put("annotations", note);
    const gone = { type: "urn:4eve:problem:WITHDRAWN", title: "Gone", status: 410, code: "WITHDRAWN", detail: "withdrawn", correlation_id: "req_x" };
    const fetchMock = vi.fn(async () => new Response(JSON.stringify(gone), { status: 410, headers: { "content-type": "application/problem+json" } }));
    vi.stubGlobal("fetch", fetchMock);
    try {
      await expect(loadEdition("demo", "e1")).rejects.toMatchObject({ code: "WITHDRAWN_SAVED_REMOVED" });
    } finally {
      vi.unstubAllGlobals();
    }
    expect(await all("files")).toEqual([]);
    expect(await all("editions")).toEqual([]);
    expect(await all("annotations")).toHaveLength(1);
  });

  const artifact = (allowed: boolean, reason_code: string) => ({ id: "a1", sha256: "00", bytes: 3, media_type: "text/plain", actions: { save_offline: { allowed, reason_code, explanation: "" } } });
  const answering = (body: unknown) => vi.fn(async () => new Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } }));
  const keep = () =>
    saveOffline(
      { key: "demo/e1", catalog: "demo", edition: "e1", title: "River", saved: "2026-01-01T00:00:00Z", response: { ...response, artifacts: [artifact(true, "GRANTED")] } as never },
      [{ key: "demo/a1", catalog: "demo", edition: "e1", artifact: "a1", sha256: "00", media_type: "text/plain", bytes: 3, data: new ArrayBuffer(3), saved: "2026-01-01T00:00:00Z" }],
    );

  it("opens a saved copy with the date of its permissions and removes it once the library no longer allows keeping it", async () => {
    await keep();
    try {
      vi.stubGlobal("fetch", vi.fn(async () => Promise.reject(new TypeError("Failed to fetch"))));
      expect(await loadEdition("demo", "e1")).toMatchObject({ offline: true, saved: "2026-01-01T00:00:00Z" });
      // A denial that may be temporary keeps the copy.
      vi.stubGlobal("fetch", answering({ ...response, artifacts: [artifact(false, "CLOCK_UNCERTAIN")] }));
      expect(await loadEdition("demo", "e1")).toMatchObject({ offline: false, removed: false });
      expect(await all("files")).toHaveLength(1);
      vi.stubGlobal("fetch", answering({ ...response, artifacts: [artifact(false, "RIGHTS_EXPIRED")] }));
      expect(await loadEdition("demo", "e1")).toMatchObject({ offline: false, removed: true });
    } finally {
      vi.unstubAllGlobals();
    }
    expect(await all("files")).toEqual([]);
    expect(await all("editions")).toEqual([]);
  });

  it("keeps nothing when a transfer stops before every file arrived", async () => {
    const broken = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new Uint8Array([1, 2]));
        controller.error(new TypeError("network connection lost"));
      },
    });
    vi.stubGlobal("fetch", vi.fn(async () => new Response(broken, { status: 200 })));
    try {
      await expect(saveEditionOffline("demo", { ...response, artifacts: [artifact(true, "GRANTED")] } as never)).rejects.toMatchObject({ code: "TRANSFER_INTERRUPTED" });
      // The connection is lost before the file starts arriving.
      vi.stubGlobal("fetch", vi.fn(async () => Promise.reject(new TypeError("Failed to fetch"))));
      await expect(saveEditionOffline("demo", { ...response, artifacts: [artifact(true, "GRANTED")] } as never)).rejects.toMatchObject({ code: "TRANSFER_INTERRUPTED" });
    } finally {
      vi.unstubAllGlobals();
    }
    expect(await all("files")).toEqual([]);
    expect(await all("editions")).toEqual([]);
  });

  it("refuses to save when this device lacks the space, before anything is fetched", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("navigator", { storage: { estimate: async () => ({ quota: 1000, usage: 999 }) } });
    try {
      await expect(saveEditionOffline("demo", { ...response, artifacts: [artifact(true, "GRANTED")] } as never)).rejects.toMatchObject({ code: "INSUFFICIENT_SPACE" });
    } finally {
      vi.unstubAllGlobals();
    }
    expect(fetchMock).not.toHaveBeenCalled();
  });
});