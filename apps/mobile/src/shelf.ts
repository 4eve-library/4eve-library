// Editions saved on this device for reading without a connection: a small, chosen subset of a
// library. Every file is checked against the checksum published in the signed release before it
// is kept and again before it is shown. Saved copies are a controlled cache: an edition the
// library has withdrawn is removed when the app next asks the library about it.
import type { EditionResponse } from "@4eve/contracts";
import { type Library, LibraryError } from "./library.ts";
import { encodeUtf8 } from "./utf8.ts";

/** Where saved files and the list of saved editions are kept (the app's own storage). */
export interface Disk {
  readText(name: string): Promise<string | null>;
  writeText(name: string, text: string): Promise<void>;
  readBytes(name: string): Promise<Uint8Array | null>;
  writeBytes(name: string, data: Uint8Array): Promise<void>;
  remove(name: string): Promise<void>;
  /** Free bytes on the device, when known. */
  free(): Promise<number | null>;
}

export interface SavedFile {
  artifact: string;
  label: string | null;
  media_type: string;
  role: string;
  bytes: number;
  sha256: string;
  /** Name of the stored copy on the disk. */
  file: string;
}

export interface SavedEdition {
  key: string;
  base: string;
  catalog: string;
  id: string;
  title: string;
  contributors: string[];
  /** When it was saved (ISO 8601, UTC). */
  saved: string;
  bytes: number;
  files: SavedFile[];
  response: EditionResponse;
}

export type ShelfCode = "NOTHING_TO_SAVE" | "INSUFFICIENT_SPACE" | "CHECKSUM_MISMATCH" | "NOT_SAVED";

export class ShelfError extends Error {
  readonly code: ShelfCode;
  constructor(code: ShelfCode) {
    super(code);
    this.code = code;
  }
}

const INDEX = "shelf.json";

export class Shelf {
  private readonly disk: Disk;
  private readonly digest: (data: Uint8Array) => string;
  private readonly now: () => string;

  constructor(disk: Disk, digest: (data: Uint8Array) => string, now: () => string = () => new Date().toISOString()) {
    this.disk = disk;
    this.digest = digest;
    this.now = now;
  }

  static key(base: string, catalog: string, id: string): string {
    return `${base}|${catalog}|${id}`;
  }

  async list(): Promise<SavedEdition[]> {
    const text = await this.disk.readText(INDEX);
    if (!text) return [];
    try {
      const parsed: unknown = JSON.parse(text);
      return Array.isArray(parsed) ? (parsed as SavedEdition[]) : [];
    } catch {
      return [];
    }
  }

  async get(key: string): Promise<SavedEdition | null> {
    return (await this.list()).find((e) => e.key === key) ?? null;
  }

  /** Total bytes of the saved files. */
  async used(): Promise<number> {
    return (await this.list()).reduce((sum, e) => sum + e.bytes, 0);
  }

  /** Save every file of the edition that the rights allow to keep offline. Nothing is kept unless every file matches its checksum. */
  async save(lib: Library, catalog: string, response: EditionResponse): Promise<SavedEdition> {
    const eligible = response.artifacts.filter((a) => a.actions.save_offline.allowed);
    if (eligible.length === 0) throw new ShelfError("NOTHING_TO_SAVE");
    const needed = eligible.reduce((sum, a) => sum + a.bytes, 0);
    const free = await this.disk.free();
    if (free !== null && free < needed * 2) throw new ShelfError("INSUFFICIENT_SPACE");
    const key = Shelf.key(lib.base, catalog, response.edition.id);
    const fetched: { file: SavedFile; data: Uint8Array }[] = [];
    for (const a of eligible) {
      const data = await lib.content(catalog, a.id);
      if (this.digest(data) !== a.sha256.toLowerCase()) throw new ShelfError("CHECKSUM_MISMATCH");
      const file = `${this.digest(encodeUtf8(`${key}|${a.id}`)).slice(0, 32)}.bin`;
      fetched.push({ file: { artifact: a.id, label: a.label, media_type: a.media_type, role: a.role, bytes: a.bytes, sha256: a.sha256.toLowerCase(), file }, data });
    }
    for (const { file, data } of fetched) await this.disk.writeBytes(file.file, data);
    const entry: SavedEdition = {
      key,
      base: lib.base,
      catalog,
      id: response.edition.id,
      title: response.edition.title,
      contributors: (response.edition.contributors ?? []).map((c) => c.name),
      saved: this.now(),
      bytes: needed,
      files: fetched.map((f) => f.file),
      response,
    };
    await this.disk.writeText(INDEX, JSON.stringify([entry, ...(await this.list()).filter((e) => e.key !== key)]));
    return entry;
  }

  /** The verified bytes of a saved file; a copy that no longer matches its checksum is never shown. */
  async read(key: string, artifact: string): Promise<Uint8Array> {
    const entry = await this.get(key);
    const file = entry?.files.find((f) => f.artifact === artifact);
    if (!file) throw new ShelfError("NOT_SAVED");
    const data = await this.disk.readBytes(file.file);
    if (!data || this.digest(data) !== file.sha256) throw new ShelfError("CHECKSUM_MISMATCH");
    return data;
  }

  async remove(key: string): Promise<void> {
    const list = await this.list();
    const entry = list.find((e) => e.key === key);
    if (!entry) return;
    for (const f of entry.files) await this.disk.remove(f.file);
    await this.disk.writeText(INDEX, JSON.stringify(list.filter((e) => e.key !== key)));
  }

  /**
   * Ask the library about every edition saved from it. Withdrawn editions are removed from this
   * device; when the library cannot be reached, nothing changes (unknown is not withdrawn).
   */
  async check(lib: Library): Promise<{ removed: string[]; reachable: boolean }> {
    const removed: string[] = [];
    for (const entry of (await this.list()).filter((e) => e.base === lib.base)) {
      try {
        await lib.edition(entry.catalog, entry.id);
      } catch (error) {
        if (error instanceof LibraryError && error.code === "NETWORK") return { removed, reachable: false };
        if (error instanceof LibraryError && error.code === "WITHDRAWN") {
          await this.remove(entry.key);
          removed.push(entry.title);
        }
      }
    }
    return { removed, reachable: true };
  }
}
