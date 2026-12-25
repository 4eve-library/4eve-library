"use client";

import { useEffect, useMemo, useRef, useState } from "react";
import type { PDFDocumentProxy } from "pdfjs-dist";
import { chapterSource, type EpubBook, type TocEntry } from "@/lib/epub";
import { useI18n } from "@/lib/i18n";
import { sanitizeCss, sanitizeInto } from "@/lib/sanitize";
import { offsetWithin, rangeFor, splitText, type TextBlock } from "@/lib/text";
import { PREF_KEYS, usePref } from "@/lib/prefs";
import { useRenderProps, type Source, type TocItem } from "./Frame";
import { highlightCss, themeColors } from "./highlight";

function toolbarBottom(): number {
  return (document.querySelector("[data-reader-toolbar]")?.getBoundingClientRect().bottom ?? 0) + 8;
}

function scrollToRect(rectTop: number) {
  window.scrollTo({ top: Math.max(0, window.scrollY + rectTop - toolbarBottom()) });
}

/* ---------- Plain text ---------- */

export function textSource(text: string, lang: string): { source: Source; blocks: TextBlock[] } {
  const blocks = splitText(text);
  const texts = blocks.map((b) => b.text);
  const toc: TocItem[] = blocks.flatMap((b, i) => (b.kind === "paragraph" ? [] : [{ label: b.text, unit: 0, block: i, depth: b.kind === "title" ? 0 : 1 }]));
  return { source: { kind: "text", units: [{ id: "text", label: "" }], toc: toc.length > 1 ? toc : [], reflowable: true, lang, blocks: async () => texts }, blocks };
}

export function TextBody({ blocks, lang }: { blocks: TextBlock[]; lang: string }) {
  const { prefs, onReady } = useRenderProps();
  const ref = useRef<HTMLElement>(null);
  useEffect(() => {
    const root = ref.current;
    if (!root) return;
    const container = (b: number) => root.querySelector<HTMLElement>(`[data-block="${b}"]`);
    const blockOf = (node: Node | null) => (node instanceof Element ? node : node?.parentElement)?.closest<HTMLElement>("[data-block]") ?? null;
    onReady({
      win: window,
      container,
      selection: () => {
        const sel = window.getSelection();
        if (!sel || sel.rangeCount === 0 || sel.isCollapsed) return null;
        const range = sel.getRangeAt(0);
        const first = blockOf(range.startContainer);
        if (!first || !root.contains(first)) return null;
        const last = blockOf(range.endContainer);
        const start = offsetWithin(first, range.startContainer, range.startOffset);
        const end = last === first ? offsetWithin(first, range.endContainer, range.endOffset) : (first.textContent ?? "").length;
        return { block: Number(first.dataset.block), start, end };
      },
      reveal: (block, start) => {
        const el = container(block);
        if (!el) return;
        const range = start !== undefined ? rangeFor(el, start, start) : null;
        scrollToRect((range?.getBoundingClientRect() ?? el.getBoundingClientRect()).top);
        el.focus({ preventScroll: true });
      },
      visibleBlock: () => {
        const limit = toolbarBottom();
        for (const el of Array.from(root.querySelectorAll<HTMLElement>("[data-block]"))) if (el.getBoundingClientRect().bottom > limit) return Number(el.dataset.block);
        return 0;
      },
    });
    return () => onReady(null);
  }, [blocks, onReady]);
  return (
    <article
      ref={ref}
      lang={lang}
      className="prose-reading mx-auto"
      style={{ fontSize: `${prefs.fontSize}%`, lineHeight: prefs.lineHeight / 100, maxWidth: `${prefs.width}ch`, fontFamily: prefs.font === "sans" ? "var(--font-sans)" : "var(--font-serif)" }}
    >
      {blocks.map((b, i) =>
        b.kind === "title" ? (
          <h1 key={i} data-block={i} tabIndex={-1} className="mb-6 font-serif text-[1.9em] font-semibold leading-tight outline-none">
            {b.text}
          </h1>
        ) : b.kind === "heading" ? (
          <h2 key={i} data-block={i} tabIndex={-1} className="mb-3 mt-8 font-serif text-[1.35em] font-semibold outline-none">
            {b.text}
          </h2>
        ) : (
          <p key={i} data-block={i} tabIndex={-1} className="whitespace-pre-line outline-none">
            {b.text}
          </p>
        ),
      )}
    </article>
  );
}

/* ---------- EPUB ---------- */

export interface PreparedChapter {
  path: string;
  html: string;
  css: string;
  lang: string | null;
  text: string;
}

/** Sanitize every chapter once; images become object URLs that the caller must revoke. */
export function prepareEpub(book: EpubBook): { chapters: PreparedChapter[]; urls: string[] } {
  const urls = new Map<string, string>();
  const imageUrl = (path: string) => {
    const type = book.mediaTypes.get(path) ?? "";
    const data = book.files.get(path);
    if (!data || !/^image\/(png|jpeg|gif|webp|avif)$/.test(type)) return null;
    if (!urls.has(path)) urls.set(path, URL.createObjectURL(new Blob([data as Uint8Array<ArrayBuffer>], { type })));
    return urls.get(path)!;
  };
  const docs = new Set(book.spine.map((s) => s.path));
  const scratch = document.implementation.createHTMLDocument("");
  const chapters = book.spine.map((item) => {
    const { body, css, lang } = chapterSource(book, item.path);
    const clean = sanitizeInto(body, scratch, { path: item.path, imageUrl, isDocument: (p) => docs.has(p) });
    const html = clean.innerHTML;
    const parsed = new DOMParser().parseFromString(`<!doctype html><html><head></head><body>${html}</body></html>`, "text/html");
    return { path: item.path, html, css: css.map(sanitizeCss).join("\n").replace(/</g, ""), lang, text: parsed.body.textContent ?? "" };
  });
  return { chapters, urls: Array.from(urls.values()) };
}

export function epubSource(book: EpubBook, chapters: PreparedChapter[], lang: string): Source {
  const index = (path: string) => chapters.findIndex((c) => c.path === path);
  const toc: TocItem[] = [];
  const walk = (entries: TocEntry[], depth: number) => {
    for (const e of entries) {
      const [path = "", fragment] = e.target.split("#");
      const unit = index(path);
      if (unit >= 0) toc.push({ label: e.label, unit, fragment, depth });
      walk(e.children, depth + 1);
    }
  };
  walk(book.toc, 0);
  const label = (i: number) => toc.find((t) => t.unit === i)?.label ?? String(i + 1);
  return { kind: "epub", units: chapters.map((c, i) => ({ id: c.path, label: label(i) })), toc, reflowable: true, lang, blocks: async (u) => [chapters[u]?.text ?? ""] };
}

export function EpubBody({ chapters, lang, title }: { chapters: PreparedChapter[]; lang: string; title: string }) {
  const { unit, prefs, onReady, navigate, onKey } = useRenderProps();
  const frame = useRef<HTMLIFrameElement>(null);
  const { t } = useI18n();
  // Book documents cannot read the page's CSS variables, so resolved colours are passed in.
  const theme = usePref(PREF_KEYS.theme, "system");
  const colors = useMemo(() => (theme && typeof document !== "undefined" ? themeColors() : null), [theme]);
  const chapter = chapters[unit];
  const doc = useMemo(() => {
    if (!chapter || !colors) return "";
    const font = prefs.font === "sans" ? 'system-ui, "Segoe UI", Roboto, Arial, sans-serif' : '"Source Serif 4 Variable", Georgia, "Times New Roman", serif';
    const base = `html,body{background:${colors.paper}!important;color:${colors.ink}!important}body{margin:0 auto;padding:0.5rem 0 2rem;max-width:${prefs.width}ch;font-family:${font};font-size:${prefs.fontSize}%;line-height:${prefs.lineHeight / 100};overflow-wrap:break-word}a{color:${colors.accent}}img{max-width:100%;height:auto}h1,h2,h3{line-height:1.25}:focus-visible{outline:3px solid ${colors.focus};outline-offset:2px}`;
    const hl = highlightCss({ mark: colors.mark, markInk: colors.markInk, find: colors.amberSoft, findInk: colors.ink, current: colors.accent, currentInk: colors.accentInk });
    return `<!doctype html><html lang="${(chapter.lang ?? lang).replace(/[^A-Za-z0-9-]/g, "")}"><head><meta charset="utf-8"><meta name="referrer" content="no-referrer"><style>${chapter.css}</style><style>${base}${hl}</style></head><body>${chapter.html}</body></html>`;
  }, [chapter, colors, prefs, lang]);

  useEffect(() => () => onReady(null), [onReady]);

  const onLoad = () => {
    const f = frame.current;
    const d = f?.contentDocument;
    const w = f?.contentWindow;
    if (!f || !d || !w || !d.body) return;
    const fit = () => {
      f.style.height = `${d.documentElement.scrollHeight + 4}px`;
    };
    fit();
    for (const img of Array.from(d.images)) img.addEventListener("load", fit);
    window.setTimeout(fit, 300);
    d.addEventListener("keydown", onKey);
    d.addEventListener("click", (event) => {
      const a = (event.target as Element | null)?.closest?.("a");
      if (!a) return;
      event.preventDefault();
      const internal = a.getAttribute("data-internal");
      const external = a.getAttribute("data-external");
      if (internal) {
        const [path = "", fragment] = internal.split("#");
        const target = chapters.findIndex((c) => c.path === path);
        if (target >= 0) navigate(target, fragment);
      } else if (external && window.confirm(t("reader.externalLink", { url: external }))) {
        window.open(external, "_blank", "noopener,noreferrer");
      }
    });
    onReady({
      win: w,
      container: () => d.body,
      selection: () => {
        const sel = w.getSelection();
        if (!sel || sel.rangeCount === 0 || sel.isCollapsed) return null;
        const r = sel.getRangeAt(0);
        return { block: 0, start: offsetWithin(d.body, r.startContainer, r.startOffset), end: offsetWithin(d.body, r.endContainer, r.endOffset) };
      },
      reveal: (_block, start, fragment) => {
        const el = fragment ? d.getElementById(fragment) : null;
        const range = start !== undefined ? rangeFor(d.body, start, start) : null;
        const inner = el?.getBoundingClientRect().top ?? range?.getBoundingClientRect().top ?? 0;
        scrollToRect(f.getBoundingClientRect().top + inner);
        const heading = el ?? d.querySelector<HTMLElement>("h1,h2,h3,h4,h5,h6");
        if (heading) {
          heading.setAttribute("tabindex", "-1");
          heading.focus({ preventScroll: true });
        }
      },
      visibleBlock: () => 0,
    });
  };

  if (!chapter) return null;
  return <iframe ref={frame} title={`${title}: ${t("reader.chapter", { chapter: unit + 1, total: chapters.length })}`} sandbox="allow-same-origin" srcDoc={doc} onLoad={onLoad} className="block w-full border-0" style={{ minHeight: "60vh" }} />;
}

/* ---------- PDF ---------- */

export async function openPdf(data: ArrayBuffer): Promise<{ doc: PDFDocumentProxy; pdfjs: typeof import("pdfjs-dist") }> {
  const pdfjs = await import("pdfjs-dist");
  pdfjs.GlobalWorkerOptions.workerSrc = "/vendor/pdfjs/pdf.worker.min.mjs";
  const doc = await pdfjs.getDocument({ data: new Uint8Array(data.slice(0)), useSystemFonts: true, enableXfa: false, useWasm: false, stopAtErrors: false }).promise;
  return { doc, pdfjs };
}

export async function pdfSource(doc: PDFDocumentProxy, lang: string): Promise<{ source: Source; tagged: boolean }> {
  const cache = new Map<number, string[]>();
  const blocks = async (u: number) => {
    if (!cache.has(u)) {
      const page = await doc.getPage(u + 1);
      const content = await page.getTextContent();
      cache.set(u, [content.items.map((i) => ("str" in i ? i.str : "")).join("")]);
    }
    return cache.get(u)!;
  };
  const toc: TocItem[] = [];
  try {
    const outline = (await doc.getOutline()) ?? [];
    const walk = async (items: typeof outline, depth: number) => {
      for (const item of items) {
        let unit = -1;
        try {
          const dest = typeof item.dest === "string" ? await doc.getDestination(item.dest) : item.dest;
          const ref = dest?.[0];
          if (ref && typeof ref === "object") unit = await doc.getPageIndex(ref as Parameters<PDFDocumentProxy["getPageIndex"]>[0]);
        } catch {
          unit = -1;
        }
        if (unit >= 0) toc.push({ label: item.title, unit, depth });
        await walk(item.items ?? [], depth + 1);
      }
    };
    await walk(outline, 0);
  } catch {
    // No usable outline.
  }
  const mark = await doc.getMarkInfo().catch(() => null);
  const units = Array.from({ length: doc.numPages }, (_, i) => ({ id: String(i + 1), label: String(i + 1) }));
  return { source: { kind: "pdf", units, toc, reflowable: false, lang, blocks }, tagged: !!mark?.Marked };
}

export function PdfBody({ doc, pdfjs, title }: { doc: PDFDocumentProxy; pdfjs: typeof import("pdfjs-dist"); title: string }) {
  const { unit, onReady } = useRenderProps();
  const { t } = useI18n();
  const box = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const layer = useRef<HTMLDivElement>(null);
  const page = useRef<HTMLDivElement>(null);
  const [zoom, setZoom] = useState(1);
  const [width, setWidth] = useState(0);
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(Math.round(el.clientWidth)));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  useEffect(() => {
    if (!width || !canvas.current || !layer.current || !page.current) return;
    let cancelled = false;
    let task: { cancel: () => void } | null = null;
    (async () => {
      const p = await doc.getPage(unit + 1);
      const base = p.getViewport({ scale: 1 });
      const scale = Math.min(4, Math.max(0.3, (Math.min(width, 1100) / base.width) * zoom));
      const viewport = p.getViewport({ scale });
      const ratio = window.devicePixelRatio || 1;
      const c = canvas.current!;
      c.width = Math.floor(viewport.width * ratio);
      c.height = Math.floor(viewport.height * ratio);
      c.style.width = `${Math.floor(viewport.width)}px`;
      c.style.height = `${Math.floor(viewport.height)}px`;
      page.current!.style.width = `${Math.floor(viewport.width)}px`;
      page.current!.style.setProperty("--total-scale-factor", String(scale));
      const render = p.render({ canvas: c, viewport, transform: ratio !== 1 ? [ratio, 0, 0, ratio, 0, 0] : undefined });
      task = render;
      await render.promise;
      if (cancelled) return;
      layer.current!.replaceChildren();
      const text = new pdfjs.TextLayer({ textContentSource: await p.getTextContent(), container: layer.current!, viewport });
      await text.render();
      if (cancelled) return;
      const container = layer.current!;
      onReady({
        win: window,
        container: () => container,
        selection: () => {
          const sel = window.getSelection();
          if (!sel || sel.rangeCount === 0 || sel.isCollapsed) return null;
          const r = sel.getRangeAt(0);
          if (!container.contains(r.startContainer)) return null;
          const end = container.contains(r.endContainer) ? offsetWithin(container, r.endContainer, r.endOffset) : (container.textContent ?? "").length;
          return { block: 0, start: offsetWithin(container, r.startContainer, r.startOffset), end };
        },
        reveal: (_b, start) => {
          const range = start !== undefined ? rangeFor(container, start, start + 1) : null;
          scrollToRect((range?.getBoundingClientRect() ?? container.getBoundingClientRect()).top);
          page.current?.focus({ preventScroll: true });
        },
        visibleBlock: () => 0,
      });
    })().catch(() => undefined);
    return () => {
      cancelled = true;
      task?.cancel();
      onReady(null);
    };
  }, [doc, pdfjs, unit, zoom, width, onReady]);
  return (
    <div ref={box} className="w-full">
      <div className="no-print mb-3 flex flex-wrap items-center gap-2">
        <button type="button" className="btn btn-sm" onClick={() => setZoom((z) => Math.max(0.5, +(z - 0.25).toFixed(2)))}>
          {t("reader.zoomOut")}
        </button>
        <span className="text-sm text-muted">{Math.round(zoom * 100)}%</span>
        <button type="button" className="btn btn-sm" onClick={() => setZoom((z) => Math.min(3, +(z + 0.25).toFixed(2)))}>
          {t("reader.zoomIn")}
        </button>
      </div>
      <div className="overflow-x-auto pb-2">
        <div ref={page} className="pdf-page" tabIndex={-1} role="region" aria-label={`${title}: ${t("reader.page", { page: unit + 1, total: doc.numPages })}`}>
          <canvas ref={canvas} aria-hidden="true" />
          <div ref={layer} className="textLayer" />
        </div>
      </div>
    </div>
  );
}
