import { unzipSync, strFromU8 } from "fflate";
import { resolvePath } from "./sanitize";

export const EPUB_LIMITS = { files: 5000, entryBytes: 64 * 1024 * 1024, totalBytes: 256 * 1024 * 1024 };

export interface TocEntry {
  label: string;
  target: string;
  children: TocEntry[];
}

export interface SpineItem {
  path: string;
  mediaType: string;
  linear: boolean;
}

export interface EpubBook {
  title: string;
  language: string | null;
  spine: SpineItem[];
  toc: TocEntry[];
  files: Map<string, Uint8Array>;
  mediaTypes: Map<string, string>;
}

export class EpubError extends Error {
  constructor(public readonly code: string, message: string) {
    super(message);
  }
}

function xml(text: string, what: string): Document {
  const doc = new DOMParser().parseFromString(text, "application/xml");
  if (doc.getElementsByTagName("parsererror").length > 0) throw new EpubError("EPUB_INVALID", `${what} is not well-formed XML`);
  return doc;
}

function safeEntryName(name: string): boolean {
  return !(name.startsWith("/") || name.includes("\\") || name.split("/").includes("..") || /^[a-z]:/i.test(name));
}

/** Parse an EPUB 2/3 container without executing or fetching anything. */
export function parseEpub(data: Uint8Array): EpubBook {
  let count = 0;
  let total = 0;
  let files: Record<string, Uint8Array>;
  try {
    files = unzipSync(data, {
      filter: (file) => {
        count += 1;
        total += file.originalSize;
        if (count > EPUB_LIMITS.files || file.originalSize > EPUB_LIMITS.entryBytes || total > EPUB_LIMITS.totalBytes) {
          throw new EpubError("EPUB_TOO_LARGE", "the EPUB exceeds the reader's size limits");
        }
        return safeEntryName(file.name) && !file.name.endsWith("/");
      },
    });
  } catch (error) {
    if (error instanceof EpubError) throw error;
    throw new EpubError("EPUB_INVALID", "the file is not a readable ZIP container");
  }
  const map = new Map(Object.entries(files));
  const container = map.get("META-INF/container.xml");
  if (!container) throw new EpubError("EPUB_INVALID", "META-INF/container.xml is missing");
  const rootfile = xml(strFromU8(container), "container.xml").getElementsByTagName("rootfile")[0]?.getAttribute("full-path");
  if (!rootfile || !safeEntryName(rootfile) || !map.has(rootfile)) throw new EpubError("EPUB_INVALID", "the package document is missing");
  const opf = xml(strFromU8(map.get(rootfile)!), "package document");
  const meta = opf.getElementsByTagName("metadata")[0];
  const dc = (name: string) => meta?.getElementsByTagNameNS("http://purl.org/dc/elements/1.1/", name)[0]?.textContent?.trim() ?? null;
  const items = new Map<string, { path: string; mediaType: string; properties: string }>();
  const mediaTypes = new Map<string, string>();
  for (const item of Array.from(opf.getElementsByTagName("item"))) {
    const id = item.getAttribute("id");
    const path = resolvePath(rootfile, item.getAttribute("href") ?? "");
    if (!id || !path) continue;
    const mediaType = item.getAttribute("media-type") ?? "application/octet-stream";
    items.set(id, { path, mediaType, properties: item.getAttribute("properties") ?? "" });
    mediaTypes.set(path, mediaType);
  }
  const spine: SpineItem[] = [];
  for (const ref of Array.from(opf.getElementsByTagName("itemref"))) {
    const item = items.get(ref.getAttribute("idref") ?? "");
    if (item && map.has(item.path) && /xhtml|html/.test(item.mediaType)) spine.push({ path: item.path, mediaType: item.mediaType, linear: ref.getAttribute("linear") !== "no" });
  }
  if (spine.length === 0) throw new EpubError("EPUB_INVALID", "the reading order (spine) is empty");
  const nav = Array.from(items.values()).find((i) => i.properties.split(/\s+/).includes("nav"));
  let toc: TocEntry[] = [];
  if (nav && map.has(nav.path)) toc = navToc(xml(strFromU8(map.get(nav.path)!), "navigation document"), nav.path);
  if (toc.length === 0) {
    const ncx = Array.from(items.values()).find((i) => i.mediaType === "application/x-dtbncx+xml");
    if (ncx && map.has(ncx.path)) toc = ncxToc(xml(strFromU8(map.get(ncx.path)!), "NCX"), ncx.path);
  }
  if (toc.length === 0) toc = spine.map((s, i) => ({ label: String(i + 1), target: s.path, children: [] }));
  return { title: dc("title") ?? "", language: dc("language"), spine, toc, files: map, mediaTypes };
}

function target(base: string, href: string): string | null {
  const [file = "", fragment] = href.split("#");
  const path = file ? resolvePath(base, file) : base;
  if (!path) return null;
  return fragment ? `${path}#${fragment}` : path;
}

function navToc(doc: Document, base: string): TocEntry[] {
  const navs = Array.from(doc.getElementsByTagName("nav"));
  const toc = navs.find((n) => (n.getAttributeNS("http://www.idpf.org/2007/ops", "type") ?? n.getAttribute("epub:type") ?? "").split(/\s+/).includes("toc")) ?? navs[0];
  const list = toc ? Array.from(toc.children).find((c) => c.localName === "ol") : undefined;
  const walk = (ol: Element): TocEntry[] =>
    Array.from(ol.children)
      .filter((li) => li.localName === "li")
      .flatMap((li) => {
        const a = Array.from(li.children).find((c) => c.localName === "a" || c.localName === "span");
        const sub = Array.from(li.children).find((c) => c.localName === "ol");
        const href = a?.getAttribute("href");
        const resolved = href ? target(base, href) : null;
        const label = a?.textContent?.replace(/\s+/g, " ").trim() ?? "";
        return resolved && label ? [{ label, target: resolved, children: sub ? walk(sub) : [] }] : [];
      });
  return list ? walk(list) : [];
}

function ncxToc(doc: Document, base: string): TocEntry[] {
  const walk = (parent: Element): TocEntry[] =>
    Array.from(parent.children)
      .filter((c) => c.localName === "navPoint")
      .flatMap((point) => {
        const label = point.getElementsByTagName("text")[0]?.textContent?.trim() ?? "";
        const src = point.getElementsByTagName("content")[0]?.getAttribute("src");
        const resolved = src ? target(base, src) : null;
        return resolved && label ? [{ label, target: resolved, children: walk(point) }] : [];
      });
  const navMap = doc.getElementsByTagName("navMap")[0];
  return navMap ? walk(navMap) : [];
}

/** Parse one spine document; returns its <body> and the CSS it references (unsanitized). */
export function chapterSource(book: EpubBook, path: string): { body: Element; css: string[]; lang: string | null } {
  const bytes = book.files.get(path);
  if (!bytes) throw new EpubError("EPUB_INVALID", `${path} is missing`);
  const doc = xml(strFromU8(bytes), path);
  const css: string[] = [];
  for (const link of Array.from(doc.getElementsByTagName("link"))) {
    if ((link.getAttribute("rel") ?? "").toLowerCase().includes("stylesheet")) {
      const file = resolvePath(path, link.getAttribute("href") ?? "");
      const data = file ? book.files.get(file) : undefined;
      if (data) css.push(strFromU8(data));
    }
  }
  for (const style of Array.from(doc.getElementsByTagName("style"))) css.push(style.textContent ?? "");
  const body = doc.getElementsByTagName("body")[0];
  if (!body) throw new EpubError("EPUB_INVALID", `${path} has no body`);
  const root = doc.documentElement;
  const lang = root.getAttribute("xml:lang") ?? root.getAttribute("lang");
  return { body, css, lang };
}
