"use client";

import type { Anchor } from "./anchors";
import type { EditionResponse, SearchRequest } from "./types";

// Everything here stays in this browser. Nothing is sent to the library node.
export const DB_NAME = "4eve-library";
const DB_VERSION = 2;

/** A failure of this browser's storage or of an import file, with a stable code the interface explains. */
export class LocalError extends Error {
  constructor(public readonly code: string) {
    super(code);
  }
}

export interface ShelfItem {
  catalog: string;
  edition: string;
  title: string;
  added: string;
}
export interface Shelf {
  id: string;
  name: string;
  created: string;
  items: ShelfItem[];
}
export interface Favorite {
  key: string;
  catalog: string;
  edition: string;
  title: string;
  added: string;
}
export interface Progress {
  key: string;
  catalog: string;
  edition: string;
  artifact: string;
  sha256: string;
  title: string;
  position: { chapter?: string; page?: number; block: number };
  percent: number;
  updated: string;
}
export interface Annotation {
  id: string;
  editionKey: string;
  catalog: string;
  edition: string;
  artifact: string;
  title: string;
  kind: "bookmark" | "highlight" | "note";
  anchor: Anchor;
  note?: string;
  created: string;
  updated: string;
}
export interface SavedSearch {
  id: string;
  catalog: string;
  label: string;
  request: SearchRequest;
  saved: string;
}
export interface OfflineEdition {
  key: string;
  catalog: string;
  edition: string;
  title: string;
  saved: string;
  response: EditionResponse;
}
export interface OfflineFile {
  key: string;
  catalog: string;
  edition: string;
  artifact: string;
  sha256: string;
  media_type: string;
  bytes: number;
  data: ArrayBuffer;
  saved: string;
}

/** A rights report or correction request this reader saved; the token lets them follow the case. */
export interface ReportRecord {
  token: string;
  catalog: string;
  collection_id: string;
  edition: string;
  title: string;
  kind: "correction" | "rights" | "privacy";
  created: string;
  description: string;
  review_requested?: string;
}

interface Stores {
  shelves: Shelf;
  favorites: Favorite;
  progress: Progress;
  annotations: Annotation;
  searches: SavedSearch;
  editions: OfflineEdition;
  files: OfflineFile;
  reports: ReportRecord;
}
export type StoreName = keyof Stores;
const STORES: Record<StoreName, string> = { shelves: "id", favorites: "key", progress: "key", annotations: "id", searches: "id", editions: "key", files: "key", reports: "token" };

let opening: Promise<IDBDatabase> | null = null;

function request<T>(req: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error("IndexedDB request failed"));
  });
}

export function openDb(): Promise<IDBDatabase> {
  opening ??= new Promise<IDBDatabase>((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      for (const [name, keyPath] of Object.entries(STORES)) {
        if (!db.objectStoreNames.contains(name)) {
          const store = db.createObjectStore(name, { keyPath });
          if (name === "annotations") store.createIndex("by_edition", "editionKey");
        }
      }
    };
    req.onsuccess = () => {
      req.result.onversionchange = () => {
        req.result.close();
        opening = null;
      };
      resolve(req.result);
    };
    req.onerror = () => {
      opening = null;
      // A newer version of this app already upgraded the library in this browser.
      reject(new LocalError(req.error?.name === "VersionError" ? "STORAGE_NEWER_VERSION" : "STORAGE_UNAVAILABLE"));
    };
    req.onblocked = () => {
      opening = null;
      reject(new LocalError("STORAGE_BLOCKED"));
    };
  });
  return opening;
}

const changeListeners = new Set<() => void>();
export function onDbChange(listener: () => void): () => void {
  changeListeners.add(listener);
  return () => changeListeners.delete(listener);
}
function changed() {
  for (const l of changeListeners) l();
  try {
    new BroadcastChannel("4eve-db").postMessage("changed");
  } catch {
    // BroadcastChannel is optional.
  }
}

export async function all<K extends StoreName>(store: K): Promise<Stores[K][]> {
  const db = await openDb();
  return request(db.transaction(store).objectStore(store).getAll()) as Promise<Stores[K][]>;
}

export async function get<K extends StoreName>(store: K, key: string): Promise<Stores[K] | undefined> {
  const db = await openDb();
  return request(db.transaction(store).objectStore(store).get(key)) as Promise<Stores[K] | undefined>;
}

export async function put<K extends StoreName>(store: K, value: Stores[K]): Promise<void> {
  const db = await openDb();
  const tx = db.transaction(store, "readwrite");
  tx.objectStore(store).put(value);
  await done(tx);
  changed();
}

export async function remove<K extends StoreName>(store: K, key: string): Promise<void> {
  const db = await openDb();
  const tx = db.transaction(store, "readwrite");
  tx.objectStore(store).delete(key);
  await done(tx);
  changed();
}

export async function annotationsFor(editionKey: string): Promise<Annotation[]> {
  const db = await openDb();
  return request(db.transaction("annotations").objectStore("annotations").index("by_edition").getAll(editionKey)) as Promise<Annotation[]>;
}

function done(tx: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error("IndexedDB transaction failed"));
    tx.onabort = () => reject(tx.error ?? new Error("IndexedDB transaction aborted (storage may be full)"));
  });
}

/** Save an edition's metadata and verified files together, or nothing. */
export async function saveOffline(edition: OfflineEdition, files: OfflineFile[]): Promise<void> {
  const db = await openDb();
  const tx = db.transaction(["editions", "files"], "readwrite");
  tx.objectStore("editions").put(edition);
  for (const f of files) tx.objectStore("files").put(f);
  await done(tx);
  changed();
}

export async function removeOffline(catalog: string, edition: string): Promise<void> {
  const db = await openDb();
  const files = (await all("files")).filter((f) => f.catalog === catalog && f.edition === edition);
  const tx = db.transaction(["editions", "files"], "readwrite");
  tx.objectStore("editions").delete(`${catalog}/${edition}`);
  for (const f of files) tx.objectStore("files").delete(f.key);
  await done(tx);
  changed();
}

export const editionKey = (catalog: string, edition: string) => `${catalog}/${edition}`;
export const fileKey = (catalog: string, artifact: string) => `${catalog}/${artifact}`;

export function newId(prefix: string): string {
  const bytes = crypto.getRandomValues(new Uint8Array(10));
  return `${prefix}_${Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

export const EXPORT_SCHEMA = "4eve.personal-export/1";

export interface PersonalExport {
  schema: typeof EXPORT_SCHEMA;
  exported: string;
  note: string;
  shelves: Shelf[];
  favorites: Favorite[];
  progress: Progress[];
  annotations: Annotation[];
  searches: SavedSearch[];
  offline: { catalog: string; edition: string; title: string }[];
  reports: ReportRecord[];
}

export async function exportAll(): Promise<PersonalExport> {
  const [shelves, favorites, progress, annotations, searches, editions, reports] = await Promise.all([
    all("shelves"),
    all("favorites"),
    all("progress"),
    all("annotations"),
    all("searches"),
    all("editions"),
    all("reports"),
  ]);
  return {
    schema: EXPORT_SCHEMA,
    exported: new Date().toISOString(),
    note: "Personal data exported from 4Eve Library in a browser. Offline book copies are listed, not included; save them again from a library node.",
    shelves,
    favorites,
    progress,
    annotations,
    searches,
    offline: editions.map((e) => ({ catalog: e.catalog, edition: e.edition, title: e.title })),
    reports,
  };
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const isStr = (v: unknown): v is string => typeof v === "string" && v.length <= 10_000;

/** Validate an export file and merge it; returns the number of records imported. */
export async function importAll(text: string): Promise<number> {
  if (text.length > 20 * 1024 * 1024) throw new LocalError("IMPORT_TOO_LARGE");
  let data: unknown;
  try {
    data = JSON.parse(text);
  } catch {
    throw new LocalError("IMPORT_INVALID_JSON");
  }
  if (!isObj(data) || data.schema !== EXPORT_SCHEMA) {
    // Later versions of this app write the same schema name with a higher number.
    const [name, major] = EXPORT_SCHEMA.split("/");
    const found = isObj(data) && typeof data.schema === "string" ? data.schema.split("/") : [];
    throw new LocalError(found.length === 2 && found[0] === name && Number(found[1]) > Number(major) ? "IMPORT_NEWER_SCHEMA" : "IMPORT_UNSUPPORTED_SCHEMA");
  }
  const checks: { [K in Exclude<StoreName, "editions" | "files">]: (v: Record<string, unknown>) => boolean } = {
    shelves: (v) => isStr(v.id) && isStr(v.name) && Array.isArray(v.items) && v.items.every((i) => isObj(i) && isStr(i.catalog) && isStr(i.edition) && isStr(i.title)),
    favorites: (v) => isStr(v.key) && isStr(v.catalog) && isStr(v.edition) && isStr(v.title),
    progress: (v) => isStr(v.key) && isStr(v.catalog) && isStr(v.edition) && isStr(v.artifact) && typeof v.percent === "number" && isObj(v.position),
    annotations: (v) => isStr(v.id) && isStr(v.editionKey) && isStr(v.artifact) && ["bookmark", "highlight", "note"].includes(v.kind as string) && isObj(v.anchor) && isStr((v.anchor as Record<string, unknown>).quote),
    searches: (v) => isStr(v.id) && isStr(v.label) && isObj(v.request) && isStr((v.request as Record<string, unknown>).query),
    reports: (v) =>
      isStr(v.token) && /^[A-Za-z0-9_-]{26,128}$/.test(v.token) && isStr(v.catalog) && isStr(v.collection_id) && isStr(v.edition) && isStr(v.title) &&
      ["correction", "rights", "privacy"].includes(v.kind as string) && isStr(v.created) && isStr(v.description),
  };
  const names = Object.keys(checks) as (keyof typeof checks)[];
  // Everything is checked before anything is written: a file with one bad entry imports nothing.
  const accepted: [keyof typeof checks, Record<string, unknown>][] = [];
  for (const name of names) {
    const rows = data[name];
    if (rows === undefined) continue;
    if (!Array.isArray(rows)) throw new LocalError("IMPORT_INVALID_RECORD");
    for (const row of rows) {
      if (!isObj(row) || !checks[name](row)) throw new LocalError("IMPORT_INVALID_RECORD");
      accepted.push([name, row]);
    }
  }
  const db = await openDb();
  const tx = db.transaction(names, "readwrite");
  for (const [name, row] of accepted) tx.objectStore(name).put(row);
  await done(tx);
  changed();
  return accepted.length;
}

/** Delete every personal record and offline copy kept by this app in this browser. */
export async function deleteEverything(): Promise<void> {
  if (opening) {
    (await opening).close();
    opening = null;
  }
  await new Promise<void>((resolve, reject) => {
    const req = indexedDB.deleteDatabase(DB_NAME);
    req.onsuccess = () => resolve();
    req.onerror = () => reject(req.error ?? new Error("delete failed"));
    req.onblocked = () => resolve();
  });
  try {
    for (const key of Object.keys(localStorage)) if (key.startsWith("4eve.")) localStorage.removeItem(key);
    for (const key of Object.keys(sessionStorage)) if (key.startsWith("4eve.")) sessionStorage.removeItem(key);
  } catch {
    // Storage may be unavailable.
  }
  changed();
}
