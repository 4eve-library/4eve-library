import { zipSync, strToU8 } from "fflate";
import { describe, expect, it, vi } from "vitest";
import { makeAnchor, resolveAnchor } from "@/lib/anchors";
import { diffTexts, MAX_PAGE_CELLS } from "@/lib/diff";
import { sha256Hex, verifyBytes } from "@/lib/digest";
import { EPUB_LIMITS, EpubError, chapterSource, parseEpub } from "@/lib/epub";
import { meanConfidence, parseOcrLayer, uncertainWords } from "@/lib/ocr";
import { resolvePath, sanitizeCss, sanitizeInto } from "@/lib/sanitize";
import { buildQuery, EMPTY_SEARCH, fromShareParams, toRequest, toShareParams } from "@/lib/search";
import { findInBlocks, foldWithMap, rangeFor, splitText } from "@/lib/text";
import { derivedFrom, readingOrder, supersededTexts } from "@/lib/texts";
import type { ArtifactView } from "@/lib/types";
import { format, LOCALES } from "@4eve/i18n/format";
import { messagesFor } from "@4eve/i18n";

describe("anchors", () => {
  const v1 = ["The keeper climbed the stairs.", "Light swept the water at night.", "Morning came slowly."];
  it("resolve exactly on the same version", () => {
    const a = makeAnchor(v1, 1, 6, 11, "aaa");
    expect(a.quote).toBe("swept");
    expect(resolveAnchor(a, v1, "aaa")).toEqual({ status: "exact", block: 1, start: 6, end: 11 });
  });
  it("re-attach after the text moves in a new version", () => {
    const a = makeAnchor(v1, 1, 6, 11, "aaa");
    const v2 = ["A new preface.", ...v1];
    expect(resolveAnchor(a, v2, "bbb")).toEqual({ status: "moved", block: 2, start: 6, end: 11 });
  });
  it("use context to choose between repeated quotes", () => {
    const blocks = ["the light and the light again"];
    const second = makeAnchor(blocks, 0, 18, 23, "x");
    expect(resolveAnchor(second, blocks, "y")).toMatchObject({ block: 0, start: 18 });
  });
  it("flag orphaned annotations when the passage is gone", () => {
    const a = makeAnchor(v1, 2, 0, 7, "aaa");
    expect(resolveAnchor(a, ["Entirely different text."], "ccc")).toEqual({ status: "orphaned" });
  });
});

describe("plain text", () => {
  it("splits title, headings and paragraphs", () => {
    const blocks = splitText("The Almanac\r\n\r\nChapter One\n\nThe lamp was lit.\nTwice.\n\nIt rained.");
    expect(blocks.map((b) => b.kind)).toEqual(["title", "heading", "paragraph", "paragraph"]);
    expect(blocks[2]!.text).toBe("The lamp was lit.\nTwice.");
  });
  it("finds text ignoring case and diacritics, including decomposed input", () => {
    const blocks = ["Drumul spre Târgu Jiu", "Ţesătoarea din Şiria", "Ca\u0302ntec de leagăn"];
    expect(findInBlocks(blocks, "targu jiu")).toEqual([{ block: 0, start: 12, end: 21 }]);
    expect(findInBlocks(blocks, "tesatoarea")[0]).toMatchObject({ block: 1, start: 0, end: 10 });
    const [hit] = findInBlocks(blocks, "cântec");
    expect(blocks[2]!.slice(hit!.start, hit!.end)).toBe("Ca\u0302ntec");
  });
  it("keeps a folded-to-original offset map", () => {
    const { folded, map } = foldWithMap("Şa");
    expect(folded).toBe("sa");
    expect(map).toEqual([0, 1, 2]);
  });
  it("maps text offsets to DOM ranges across nodes", () => {
    document.body.innerHTML = "<p>Hello <b>wide</b> world</p>";
    const range = rangeFor(document.body, 4, 10);
    expect(range?.toString()).toBe("o wide");
  });
});

describe("sanitizer", () => {
  const hostile = `<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
    <h1 epub:type="title" onclick="steal()">Title</h1>
    <script>parent.pwned = true</script>
    <p style="background:url(https://evil.example/x.png)">styled</p>
    <p style="text-align:center">centred</p>
    <img src="https://evil.example/track.png" onerror="steal()"/>
    <img src="images/ok.png" alt="A map"/>
    <a href="javascript:steal()">js</a> <a href="chapter-2.xhtml#s1">next</a> <a href="https://example.org/">ext</a> <a href="#n1">note</a>
    <iframe src="https://evil.example"></iframe><form action="https://evil.example"><input name="x"/></form>
    <svg><script>steal()</script></svg><object data="x.swf"></object><custom-tag>kept text</custom-tag>
    <math><mi>x</mi></math>
  </body></html>`;
  const doc = new DOMParser().parseFromString(hostile, "application/xml");
  const out = sanitizeInto(doc.getElementsByTagName("body")[0]!, document, {
    path: "OEBPS/chapter-1.xhtml",
    imageUrl: (p) => (p === "OEBPS/images/ok.png" ? "blob:ok" : null),
    isDocument: (p) => p === "OEBPS/chapter-2.xhtml",
  });
  const html = out.innerHTML;
  it("removes scripts, handlers, frames, forms, plugins and SVG", () => {
    expect(html).not.toMatch(/<script|onclick|onerror|<iframe|<form|<input|<object|<svg|steal/i);
  });
  it("removes remote references and keeps safe styling", () => {
    expect(html).not.toContain("evil.example");
    expect(html).toContain('style="text-align:center"');
    expect(out.querySelectorAll("img")).toHaveLength(1);
    expect(out.querySelector("img")?.getAttribute("src")).toBe("blob:ok");
  });
  it("rewrites links to internal targets or explicit external markers", () => {
    const links = Array.from(out.querySelectorAll("a"));
    expect(links.every((a) => a.getAttribute("href") === "#")).toBe(true);
    expect(links.map((a) => a.getAttribute("data-internal") ?? a.getAttribute("data-external"))).toEqual([null, "OEBPS/chapter-2.xhtml#s1", "https://example.org/", "OEBPS/chapter-1.xhtml#n1"]);
  });
  it("unwraps unknown elements, keeps MathML and EPUB semantics", () => {
    expect(out.textContent).toContain("kept text");
    expect(out.querySelector("math mi")?.textContent).toBe("x");
    expect(out.querySelector("h1")?.getAttribute("data-epub-type")).toBe("title");
  });
  it("neutralizes CSS imports, remote URLs and fixed overlays", () => {
    const css = sanitizeCss('@import "https://evil.example/a.css"; body{background:url(https://evil.example/b.png); position: fixed} @font-face{src:url(x.woff)}');
    expect(css).not.toMatch(/evil|@import|@font-face|fixed/);
  });
  it("refuses paths that escape the container", () => {
    expect(resolvePath("OEBPS/a.xhtml", "../../etc/passwd")).toBeNull();
    expect(resolvePath("OEBPS/a.xhtml", "/abs")).toBeNull();
    expect(resolvePath("OEBPS/a.xhtml", "https://x")).toBeNull();
    expect(resolvePath("OEBPS/text/a.xhtml", "../img/b.png")).toBe("OEBPS/img/b.png");
  });
});

function epub(files: Record<string, string>): Uint8Array {
  return zipSync(Object.fromEntries(Object.entries(files).map(([k, v]) => [k, strToU8(v)])));
}

const CONTAINER = `<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>`;
const OPF = `<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Small Things</dc:title><dc:language>en</dc:language></metadata>
<manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/></manifest>
<spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>`;
const NAV = `<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">One</a></li><li><a href="c2.xhtml#s">Two</a><ol><li><a href="c2.xhtml#t">Two.1</a></li></ol></li></ol></nav></body></html>`;
const chapter = (n: number) => `<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xml:lang="en"><head><style>p{margin:0}</style></head><body><h1>Chapter ${n}</h1><p>Text ${n}</p></body></html>`;

describe("EPUB container", () => {
  it("parses metadata, spine and nested navigation", () => {
    const book = parseEpub(epub({ "mimetype": "application/epub+zip", "META-INF/container.xml": CONTAINER, "OEBPS/content.opf": OPF, "OEBPS/nav.xhtml": NAV, "OEBPS/c1.xhtml": chapter(1), "OEBPS/c2.xhtml": chapter(2) }));
    expect(book.title).toBe("Small Things");
    expect(book.spine.map((s) => s.path)).toEqual(["OEBPS/c1.xhtml", "OEBPS/c2.xhtml"]);
    expect(book.toc.map((t) => t.target)).toEqual(["OEBPS/c1.xhtml", "OEBPS/c2.xhtml#s"]);
    expect(book.toc[1]!.children[0]!.label).toBe("Two.1");
    const { body, css, lang } = chapterSource(book, "OEBPS/c2.xhtml");
    expect(body.textContent).toContain("Text 2");
    expect(css).toEqual(["p{margin:0}"]);
    expect(lang).toBe("en");
  });
  it("rejects damaged containers with stable codes", () => {
    expect(() => parseEpub(strToU8("not a zip"))).toThrowError(EpubError);
    expect(() => parseEpub(epub({ "OEBPS/c1.xhtml": chapter(1) }))).toThrow(/container\.xml/);
    try {
      parseEpub(epub({ "META-INF/container.xml": "<container><oops" }));
    } catch (e) {
      expect((e as EpubError).code).toBe("EPUB_INVALID");
    }
  });
  it("enforces entry-count limits (zip bombs)", () => {
    const many: Record<string, string> = { "META-INF/container.xml": CONTAINER };
    for (let i = 0; i <= EPUB_LIMITS.files; i += 1) many[`f/${i}.txt`] = "";
    expect(() => parseEpub(epub(many))).toThrow(/size limits/);
  });
});

describe("search state", () => {
  it("never needs the URL: share links are explicit and round-trip", () => {
    const state = { ...EMPTY_SEARCH, query: 'title:"winter bees"', languages: ["en", "ro"], subjects: ["Bees, honey"], decade: "1880s", readable: true, sort: "year_desc" as const };
    const params = toShareParams(state);
    expect(fromShareParams(params)).toEqual(state);
    expect(fromShareParams(new URLSearchParams("c=demo&id=x"))).toBeNull();
    expect(toRequest(state)).toMatchObject({ year_from: 1880, year_to: 1889, readable_only: true });
  });
  it("builds advanced queries in the documented syntax", () => {
    expect(buildQuery({ title: "Winter bees", author: "Ana", subject: "", identifier: "978 0 00 000001 9", yearFrom: "1900", yearTo: "", language: "ro" })).toBe('title:"Winter bees" author:Ana id:9780000000019 lang:ro year:1900..');
  });
});

describe("integrity", () => {
  it("verifies bytes against the published SHA-256", async () => {
    const bytes = new TextEncoder().encode("abc");
    expect(await verifyBytes(bytes.buffer, "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD")).toBe(true);
    expect(await verifyBytes(bytes.buffer, "0".repeat(64))).toBe(false);
  });
  it("refuses to verify, rather than skip verification, without WebCrypto", async () => {
    vi.stubGlobal("crypto", {});
    try {
      await expect(sha256Hex(new Uint8Array([1]))).rejects.toMatchObject({ code: "INSECURE_CONTEXT" });
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("i18n", () => {
  it("selects CLDR plural forms per locale", () => {
    const ro = messagesFor("ro");
    expect(format(ro, "ro", "search.results", { count: 1 })).toBe("1 ediție");
    expect(format(ro, "ro", "search.results", { count: 3 })).toBe("3 ediții");
    expect(format(ro, "ro", "search.results", { count: 20 })).toBe("20 de ediții");
    expect(format(messagesFor("en"), "en", "search.results", { count: 1 })).toBe("1 edition");
    expect(LOCALES).toEqual(["en", "ro"]);
  });
  it("uses comma-below Romanian letters, never cedillas", () => {
    expect(JSON.stringify(messagesFor("ro"))).not.toMatch(/[ŞşŢţ]/);
  });
});

describe("text comparison", () => {
  it("finds OCR corrections word by word and keeps line breaks", () => {
    const d = diffTexts("REG1STER OF THE OLD Mlll\n1887 MARCH 3\n", "REGISTER OF THE OLD MILL\n1887 MARCH 3\n");
    expect([d.changes, d.unchanged, d.wordsA, d.wordsB, d.changedPages]).toEqual([2, 6, 8, 8, 1]);
    expect(d.pages[0]!.segments).toEqual([
      { kind: "removed", text: "REG1STER", before: "" },
      { kind: "added", text: "REGISTER", before: "" },
      { kind: "same", text: "OF THE OLD", before: " " },
      { kind: "removed", text: "Mlll", before: " " },
      { kind: "added", text: "MILL", before: " " },
      { kind: "same", text: "1887 MARCH 3", before: "\n" },
    ]);
  });
  it("compares page by page, with insertions and pages only one text has", () => {
    const d = diffTexts("Ana are mere.\fPagina doi rămâne.", "Ana are multe mere.\fPagina doi.\fO pagină nouă");
    expect(d.pages.map((p) => p.changes)).toEqual([1, 1, 1]);
    expect(d.pages[0]!.segments.filter((s) => s.kind !== "same")).toEqual([{ kind: "added", text: "multe", before: " " }]);
    expect(d.pages[1]!.segments.filter((s) => s.kind !== "same").map((s) => s.text)).toEqual(["doi rămâne.", "doi."]);
    expect(d.pages[2]!.segments).toEqual([{ kind: "added", text: "O pagină nouă", before: "" }]);
    expect(diffTexts("same text", "same\ntext").changes).toBe(0);
  });
  it("reports a page too large to compare word by word as one change", () => {
    const words = Math.floor(Math.sqrt(MAX_PAGE_CELLS)) + 1;
    const a = Array.from({ length: words }, (_, i) => `w${i}`).join(" ");
    const d = diffTexts(a, `${a} extra`);
    expect(d.pages[0]!.wholePage).toBe(true);
    expect(d.changes).toBe(1);
    expect(diffTexts(a, a).pages[0]!.segments.map((s) => s.kind)).toEqual(["same"]);
  });
});

describe("OCR word layers", () => {
  const layer = (words: unknown[], extra: Record<string, unknown> = {}) =>
    new TextEncoder().encode(
      JSON.stringify({ schema: "4eve.ocr-layer/1", engine: { name: "tesseract", version: "5.3.0" }, languages: ["en"], pages: [{ number: 1, width: 100, height: 40, lines: [{ bbox: [0, 0, 100, 20], words }] }], ...extra }),
    );
  it("lists the words the engine was unsure of, least confident first", () => {
    const parsed = parseOcrLayer(layer([{ text: "REG1STER", bbox: [0, 0, 40, 20], confidence: 42 }, { text: "OF", bbox: [44, 0, 60, 20], confidence: 95 }, { text: "Mlll", bbox: [64, 0, 100, 20], confidence: 30 }, { text: "?", bbox: [0, 0, 1, 1] }]));
    expect(parsed).not.toBeNull();
    expect(uncertainWords(parsed!)).toEqual([{ text: "Mlll", confidence: 30, page: 1 }, { text: "REG1STER", confidence: 42, page: 1 }]);
    expect(meanConfidence(parsed!)).toBe(56);
  });
  it("refuses layers readers must not trust", () => {
    expect(parseOcrLayer(layer([{ text: "far", bbox: [0, 0, 400, 20] }]))).toBeNull();
    expect(parseOcrLayer(layer([{ text: "bell\u0007", bbox: [0, 0, 10, 10] }]))).toBeNull();
    expect(parseOcrLayer(layer([{ text: "x", bbox: [0, 0, 10, 10], confidence: 101 }]))).toBeNull();
    expect(parseOcrLayer(layer([], { schema: "4eve.ocr-layer/2" }))).toBeNull();
    expect(parseOcrLayer(new TextEncoder().encode("{not json"))).toBeNull();
  });
});

describe("text versions", () => {
  const art = (id: string, role: string, derived_from: string | null, media_type = "text/plain; charset=utf-8", performed?: string): ArtifactView =>
    ({ id, role, derived_from, media_type, transformation: performed ? { tool: "manual-correction", tool_version: "1", performed } : null }) as unknown as ArtifactView;
  const files = [
    art("scan", "original", null, "image/png"),
    art("ocr", "ocr", "scan"),
    art("layer", "ocr-layer", "scan", "application/vnd.4eve.ocr-layer+json"),
    art("checked", "transcription", "scan"),
    art("fix-1", "transcription", "checked", undefined, "2026-01-01T00:00:00Z"),
    art("fix-2", "transcription", "fix-1", undefined, "2026-02-01T00:00:00Z"),
  ];
  it("follow the rules of the reference implementation", () => {
    expect([...supersededTexts(files)].sort()).toEqual(["checked", "fix-1"]);
    expect(readingOrder(files).map((a) => a.id)).toEqual(["fix-2", "ocr", "fix-1", "checked", "scan", "layer"]);
    expect(derivedFrom(files, "scan").map((d) => `${d.artifact.id}:${d.depth}`)).toEqual(["ocr:1", "layer:1", "checked:1", "fix-1:2", "fix-2:3"]);
  });
});