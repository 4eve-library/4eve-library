// Unit tests of the mobile app's platform-independent core (Node's test runner, which runs
// TypeScript directly): addresses, interface strings, UTF-8, checksums, the node client and the
// shelf of editions kept on the device.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import type { EditionResponse } from "@4eve/contracts";
import { isLoopback, normalizeAddress } from "../src/address.ts";
import { sha256Hex } from "../src/digest.ts";
import { formatSize, type Messages, pluralCategory, translator } from "../src/i18n.ts";
import { type Library, LibraryError, library } from "../src/library.ts";
import { type Disk, Shelf, ShelfError } from "../src/shelf.ts";
import { decodeUtf8, encodeUtf8 } from "../src/utf8.ts";

const messages = (name: string) => JSON.parse(readFileSync(new URL(`../../../packages/i18n/messages/${name}.json`, import.meta.url), "utf8")) as Messages;

test("addresses: https anywhere, plain http only for a node on this device", () => {
  assert.equal(normalizeAddress(" https://Library.Example.org/ "), "https://library.example.org");
  assert.equal(normalizeAddress("https://library.example.org:8443/node/"), "https://library.example.org:8443/node");
  assert.equal(normalizeAddress("http://127.0.0.1:8080"), "http://127.0.0.1:8080");
  assert.equal(normalizeAddress("HTTP://localhost:9/"), "http://localhost:9");
  for (const refused of ["http://192.168.1.5:8080", "http://library.example.org", "ftp://x", "library.example.org", "https://", "https://a b", "https://x:70000", "https://x/?q=1", "https://x/#a"]) {
    assert.equal(normalizeAddress(refused), null, refused);
  }
  assert.ok(isLoopback("http://127.0.0.1:1") && !isLoopback("https://library.example.org"));
});

test("plural categories follow CLDR for English and Romanian whole numbers", () => {
  assert.deepEqual([0, 1, 2, 19, 20, 101, 119, 120].map((n) => pluralCategory("en", n)), ["other", "one", "other", "other", "other", "other", "other", "other"]);
  assert.deepEqual([0, 1, 2, 19, 20, 101, 119, 120].map((n) => pluralCategory("ro", n)), ["few", "one", "few", "few", "other", "few", "few", "other"]);
});

test("the shared catalog has every mobile string in English and Romanian, with the same placeholders", () => {
  const en = messages("en");
  const ro = messages("ro");
  const keys = Object.keys(en).filter((k) => k.startsWith("mobile."));
  assert.ok(keys.length > 40, `${keys.length} mobile strings`);
  const holes = (v: unknown) => [...new Set(JSON.stringify(v).match(/\{\w+\}/g) ?? [])].sort().join(",");
  for (const k of keys) assert.equal(holes(ro[k]), holes(en[k]), k);
  const t = translator(ro, "ro");
  assert.equal(t("mobile.search.count", { count: 21 }), "21 de ediții");
  assert.equal(t("mobile.search.count", { count: 3 }), "3 ediții");
  assert.equal(translator(en, "en")("mobile.search.count", { count: 1 }), "1 edition");
  assert.equal(t("no.such.key"), "no.such.key");
  assert.equal(formatSize(1_500_000, "ro"), "1,5 MB");
  assert.equal(formatSize(2_048, "en"), "2 kB");
});

test("UTF-8 decoding matches the platform decoder and replaces invalid sequences", () => {
  const text = "Țesătoarea din Șiret · lamp at four · 📚 · ﬁ";
  assert.equal(decodeUtf8(encodeUtf8(text)), text);
  assert.deepEqual(encodeUtf8(text), new Uint8Array(Buffer.from(text, "utf8")));
  assert.equal(decodeUtf8(new Uint8Array([0xef, 0xbb, 0xbf, 0x41])), "A", "a byte order mark is dropped");
  for (const bad of [[0xc0, 0x80], [0xed, 0xa0, 0x80], [0xf4, 0x90, 0x80, 0x80], [0xe2, 0x82], [0xff], [0x41, 0x80, 0x42]]) {
    const bytes = new Uint8Array(bad);
    assert.equal(decodeUtf8(bytes), new TextDecoder("utf-8").decode(bytes), JSON.stringify(bad));
  }
  const big = randomBytes(100_000).toString("base64");
  assert.equal(decodeUtf8(encodeUtf8(big)), big);
});

test("checksums are SHA-256 in lowercase hex", () => {
  const data = randomBytes(70_000);
  assert.equal(sha256Hex(new Uint8Array(data)), createHash("sha256").update(data).digest("hex"));
});

function respond(status: number, body: unknown): Response {
  return new Response((typeof body === "string" || body instanceof Uint8Array ? body : JSON.stringify(body)) as BodyInit, { status, headers: { "content-type": "application/json" } });
}

test("the client speaks the node's API and reports stable codes", async () => {
  const seen: { url: string; init?: RequestInit }[] = [];
  const lib = library("https://library.example.org", async (url, init) => {
    seen.push({ url, init });
    if (url.endsWith("/api/v1/catalogs")) return respond(200, { catalogs: [{ slug: "demo", title: "Demo" }] });
    if (url.endsWith("/search")) return respond(200, { total_editions: 0, groups: [], next_cursor: null });
    if (url.includes("/editions/edn_gone")) return respond(410, { code: "WITHDRAWN", detail: "withdrawn" });
    if (url.includes("/editions/")) return respond(500, "not a problem document");
    if (url.includes("/content")) return respond(200, new Uint8Array([1, 2, 3]));
    throw new TypeError("network down");
  });
  assert.equal((await lib.catalogs())[0].slug, "demo");
  await lib.search("de mo", "river");
  const search = seen.find((s) => s.url.endsWith("/search"))!;
  assert.equal(search.url, "https://library.example.org/api/v1/catalogs/de%20mo/search");
  assert.equal(search.init?.method, "POST");
  assert.deepEqual(Object.keys(JSON.parse(String(search.init?.body))).sort(), ["cursor", "formats", "languages", "page_size", "query", "readable_only", "sort", "subjects", "year_from", "year_to"]);
  await assert.rejects(lib.edition("demo", "edn_gone"), (e: unknown) => e instanceof LibraryError && e.code === "WITHDRAWN" && e.status === 410);
  await assert.rejects(lib.edition("demo", "edn_x"), (e: unknown) => e instanceof LibraryError && e.code === "HTTP_500");
  assert.deepEqual(await lib.content("demo", "art_1"), new Uint8Array([1, 2, 3]));
  const offline = library("http://127.0.0.1:1", async () => {
    throw new TypeError("refused");
  });
  await assert.rejects(offline.catalogs(), (e: unknown) => e instanceof LibraryError && e.code === "NETWORK");
});

class MemoryDisk implements Disk {
  files = new Map<string, Uint8Array>();
  freeBytes: number | null = null;
  async readText(name: string) {
    const f = this.files.get(name);
    return f ? new TextDecoder().decode(f) : null;
  }
  async writeText(name: string, text: string) {
    this.files.set(name, new TextEncoder().encode(text));
  }
  async readBytes(name: string) {
    return this.files.get(name) ?? null;
  }
  async writeBytes(name: string, data: Uint8Array) {
    this.files.set(name, data);
  }
  async remove(name: string) {
    this.files.delete(name);
  }
  async free() {
    return this.freeBytes;
  }
}

const RIVER = encodeUtf8("The river rises in April.\n");
const allow = { allowed: true, reason_code: "GRANTED", explanation: "" };
const deny = { allowed: false, reason_code: "RIGHTS_ACTION_NOT_GRANTED", explanation: "" };

function edition(id: string, files: { id: string; data: Uint8Array; offline: boolean; sha256?: string }[]): EditionResponse {
  return {
    edition: { type: "edition", id, work_id: "wrk_1", title: `Title ${id}`, language: "en", date: { year: 1900 }, contributors: [{ name: "Ana", role: "author" }] },
    artifacts: files.map((f) => ({ id: f.id, label: null, media_type: "text/plain", role: "original", bytes: f.data.length, sha256: f.sha256 ?? sha256Hex(f.data), included: true, actions: { read: allow, download: allow, save_offline: f.offline ? allow : deny } })),
  } as unknown as EditionResponse;
}

function fakeLibrary(content: Map<string, Uint8Array>, editionStatus: Map<string, string> = new Map()): Library {
  return {
    base: "https://library.example.org",
    catalogs: async () => [],
    search: async () => {
      throw new Error("unused");
    },
    edition: async (_c, id) => {
      const code = editionStatus.get(id);
      if (code) throw new LibraryError(code, code === "WITHDRAWN" ? 410 : 0);
      return edition(id, []);
    },
    content: async (_c, artifact) => content.get(artifact) ?? new Uint8Array(),
  };
}

test("saving keeps only files the rights allow, each checked against its published checksum", async () => {
  const disk = new MemoryDisk();
  const shelf = new Shelf(disk, sha256Hex, () => "2027-01-01T00:00:00Z");
  const content = new Map([["art_text", RIVER], ["art_scan", new Uint8Array([9, 9])]]);
  const lib = fakeLibrary(content);
  const response = edition("edn_river", [{ id: "art_text", data: RIVER, offline: true }, { id: "art_scan", data: new Uint8Array([9, 9]), offline: false }]);
  const saved = await shelf.save(lib, "demo", response);
  assert.deepEqual(saved.files.map((f) => f.artifact), ["art_text"], "only what may be kept offline");
  assert.equal(saved.bytes, RIVER.length);
  assert.equal(decodeUtf8(await shelf.read(saved.key, "art_text")), "The river rises in April.\n");
  await assert.rejects(shelf.read(saved.key, "art_scan"), (e: unknown) => e instanceof ShelfError && e.code === "NOT_SAVED");

  // A copy altered on the device is never shown.
  disk.files.set(saved.files[0].file, encodeUtf8("The river rises in May.\n"));
  await assert.rejects(shelf.read(saved.key, "art_text"), (e: unknown) => e instanceof ShelfError && e.code === "CHECKSUM_MISMATCH");

  // Bytes that do not match the signed release are not kept at all.
  const tampered = edition("edn_bad", [{ id: "art_text", data: RIVER, offline: true, sha256: "0".repeat(64) }]);
  const before = disk.files.size;
  await assert.rejects(shelf.save(lib, "demo", tampered), (e: unknown) => e instanceof ShelfError && e.code === "CHECKSUM_MISMATCH");
  assert.equal(disk.files.size, before, "nothing was written");
  assert.equal((await shelf.list()).length, 1);

  await assert.rejects(shelf.save(lib, "demo", edition("edn_none", [{ id: "art_scan", data: new Uint8Array([9, 9]), offline: false }])), (e: unknown) => e instanceof ShelfError && e.code === "NOTHING_TO_SAVE");
  disk.freeBytes = RIVER.length;
  await assert.rejects(shelf.save(lib, "demo", edition("edn_big", [{ id: "art_text", data: RIVER, offline: true }])), (e: unknown) => e instanceof ShelfError && e.code === "INSUFFICIENT_SPACE");
});

test("withdrawn editions leave the device; an unreachable library changes nothing", async () => {
  const disk = new MemoryDisk();
  const shelf = new Shelf(disk, sha256Hex);
  const content = new Map([["art_text", RIVER]]);
  const status = new Map<string, string>();
  const lib = fakeLibrary(content, status);
  for (const id of ["edn_a", "edn_b"]) await shelf.save(lib, "demo", edition(id, [{ id: "art_text", data: RIVER, offline: true }]));
  assert.equal((await shelf.list()).length, 2);
  assert.deepEqual(await shelf.check(lib), { removed: [], reachable: true });

  status.set("edn_a", "NETWORK");
  assert.deepEqual(await shelf.check(lib), { removed: [], reachable: false }, "unknown is not withdrawn");
  assert.equal((await shelf.list()).length, 2);

  status.set("edn_a", "WITHDRAWN");
  assert.deepEqual(await shelf.check(lib), { removed: ["Title edn_a"], reachable: true });
  const left = await shelf.list();
  assert.deepEqual(left.map((e) => e.id), ["edn_b"]);
  assert.equal([...disk.files.keys()].filter((k) => k.endsWith(".bin")).length, 1, "the withdrawn copy's bytes are gone");
  await shelf.remove(left[0].key);
  assert.deepEqual(await shelf.list(), []);
});
