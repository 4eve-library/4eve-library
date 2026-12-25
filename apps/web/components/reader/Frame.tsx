"use client";

import Link from "next/link";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { makeAnchor, resolveAnchor, type Anchor, type Resolution } from "@/lib/anchors";
import { annotationsFor, editionKey, get, newId, put, remove, type Annotation } from "@/lib/db";
import { useLocal } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { editionHref, READER_QUOTE_KEY } from "@/lib/links";
import { PREF_KEYS, readReaderPrefs, writePref, type ReaderPrefs } from "@/lib/prefs";
import { findInBlocks, rangeFor } from "@/lib/text";
import type { ArtifactView, EditionResponse } from "@/lib/types";
import { Notice } from "../ui";
import { HIGHLIGHT_NAMES, setHighlight } from "./highlight";

export interface Unit {
  id: string;
  label: string;
}

export interface TocItem {
  label: string;
  unit: number;
  fragment?: string;
  block?: number;
  depth: number;
}

export interface Source {
  kind: "text" | "epub" | "pdf";
  units: Unit[];
  toc: TocItem[];
  reflowable: boolean;
  lang: string;
  blocks(unit: number): Promise<string[]>;
}

export interface RendererApi {
  win: Window;
  container(block: number): Node | null;
  selection(): { block: number; start: number; end: number } | null;
  reveal(block: number, start?: number, fragment?: string): void;
  visibleBlock(): number;
}

export interface RenderProps {
  unit: number;
  prefs: ReaderPrefs;
  onReady: (api: RendererApi | null) => void;
  /** Renderer-initiated navigation (internal links); recorded in the navigation history. */
  navigate: (unit: number, fragment?: string) => void;
  onKey: (event: KeyboardEvent) => void;
}

const RenderCtx = createContext<RenderProps | null>(null);

/** Props for the format-specific body rendered inside the reader frame. */
export function useRenderProps(): RenderProps {
  const value = useContext(RenderCtx);
  if (!value) throw new Error("reader body outside Frame");
  return value;
}

interface Hit {
  unit: number;
  block: number;
  start: number;
  end: number;
}

interface Place {
  unit: number;
  block: number;
  start?: number;
  fragment?: string;
}

/** The first line of a quotation the research assistant handed to the reader for this file. */
function handedQuote(artifactId: string): string | null {
  if (typeof sessionStorage === "undefined") return null;
  try {
    const value = JSON.parse(sessionStorage.getItem(READER_QUOTE_KEY) ?? "null") as { artifact?: unknown; quote?: unknown } | null;
    if (!value || value.artifact !== artifactId || typeof value.quote !== "string") return null;
    return value.quote.split("\n").find((line) => line.trim())?.trim().slice(0, 160) || null;
  } catch {
    return null;
  }
}

export function Frame({ catalog, response, artifact, source, fromOffline, canPrint, children, notice }: { catalog: string; response: EditionResponse; artifact: ArtifactView; source: Source; fromOffline: boolean; canPrint: boolean; children: ReactNode; notice?: ReactNode }) {
  const { t, locale, number } = useI18n();
  const edition = response.edition;
  const key = editionKey(catalog, edition.id);
  // A quotation handed over by the research assistant is found once and its first match shown.
  const [handed] = useState(() => handedQuote(artifact.id));
  const showQuote = useRef(handed !== null);
  const [query, setQuery] = useState(handed ?? "");
  const [unit, setUnit] = useState(0);
  const [api, setApi] = useState<RendererApi | null>(null);
  const [panel, setPanel] = useState<null | "toc" | "find" | "notes" | "settings">(handed ? "find" : null);
  const [prefs, setPrefs] = useState<ReaderPrefs>(() => (typeof window === "undefined" ? readReaderPrefsSafe() : readReaderPrefs()));
  const [hits, setHits] = useState<Hit[]>([]);
  const [hitIndex, setHitIndex] = useState(-1);
  const [history, setHistory] = useState<Place[]>([]);
  // Where to go once the renderer is ready; navNonce re-runs the effect for moves within a unit.
  const pending = useRef<Place | null>(null);
  const [navNonce, setNavNonce] = useState(0);
  const [draft, setDraft] = useState<{ anchor: Anchor; kind: "note" } | null>(null);
  const [noteText, setNoteText] = useState("");
  const [status, setStatus] = useState("");
  const [resolutions, setResolutions] = useState<Record<string, Resolution>>({});
  const findInput = useRef<HTMLInputElement>(null);
  const resumed = useRef(false);

  const { data: allNotes } = useLocal(() => annotationsFor(key), [key]);
  const notes = useMemo(() => (allNotes ?? []).filter((a) => a.artifact === artifact.id).sort((a, b) => a.created.localeCompare(b.created)), [allNotes, artifact.id]);

  const where = useCallback((u: number) => (source.kind === "epub" ? { chapter: source.units[u]?.id } : source.kind === "pdf" ? { page: u + 1 } : {}), [source]);
  const unitOf = useCallback((a: Anchor) => (source.kind === "epub" ? source.units.findIndex((u) => u.id === a.chapter) : source.kind === "pdf" ? (a.page ?? 0) - 1 : 0), [source]);

  // Re-attach every annotation to the current version of the text; flag the ones that cannot be.
  useEffect(() => {
    let alive = true;
    (async () => {
      const out: Record<string, Resolution> = {};
      for (const a of notes) {
        const u = unitOf(a.anchor);
        out[a.id] = u < 0 || u >= source.units.length ? { status: "orphaned" } : resolveAnchor(a.anchor, await source.blocks(u), artifact.sha256);
      }
      if (alive) setResolutions(out);
    })();
    return () => {
      alive = false;
    };
  }, [notes, source, artifact.sha256, unitOf]);

  const go = useCallback(
    (place: Place, record = true) => {
      if (record && api) setHistory((h) => [...h.slice(-49), { unit, block: api.visibleBlock() }]);
      pending.current = place;
      setNavNonce((n) => n + 1);
      setUnit(place.unit);
    },
    [api, unit],
  );

  const goRef = useRef(go);
  useEffect(() => {
    goRef.current = go;
  }, [go]);
  useEffect(() => {
    if (handed !== null) sessionStorage.removeItem(READER_QUOTE_KEY);
  }, [handed]);

  // Apply pending navigation and paint highlights once the renderer is ready for this unit.
  useEffect(() => {
    if (!api) return;
    const place = pending.current;
    if (place && place.unit === unit) {
      api.reveal(place.block, place.start, place.fragment);
      pending.current = null;
    }
    const ranges: Range[] = [];
    for (const a of notes) {
      const r = resolutions[a.id];
      if (a.kind === "bookmark" || !r || r.status === "orphaned" || unitOf(a.anchor) !== unit) continue;
      const node = api.container(r.block);
      const range = node ? rangeFor(node, r.start, r.end) : null;
      if (range) ranges.push(range);
    }
    setHighlight(api.win, HIGHLIGHT_NAMES.note, ranges);
    const here = hits.filter((h) => h.unit === unit);
    const findRanges = here.map((h) => api.container(h.block)).map((node, i) => (node ? rangeFor(node, here[i]!.start, here[i]!.end) : null)).filter((r): r is Range => r !== null);
    setHighlight(api.win, HIGHLIGHT_NAMES.find, findRanges);
    const current = hits[hitIndex];
    const currentNode = current && current.unit === unit ? api.container(current.block) : null;
    const currentRange = current && currentNode ? rangeFor(currentNode, current.start, current.end) : null;
    setHighlight(api.win, HIGHLIGHT_NAMES.current, currentRange ? [currentRange] : []);
  }, [api, unit, navNonce, notes, resolutions, hits, hitIndex, unitOf]);

  // Resume from the saved position once.
  useEffect(() => {
    if (!api || resumed.current) return;
    resumed.current = true;
    get("progress", key).then((p) => {
      if (!p || p.artifact !== artifact.id) return;
      const u = source.kind === "epub" ? Math.max(0, source.units.findIndex((x) => x.id === p.position.chapter)) : source.kind === "pdf" ? Math.max(0, (p.position.page ?? 1) - 1) : 0;
      go({ unit: u, block: p.position.block }, false);
    }, () => undefined);
  }, [api, key, artifact.id, source, go]);

  // Save progress locally while reading.
  useEffect(() => {
    if (!api) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const save = async () => {
      const block = api.visibleBlock();
      const total = source.kind === "text" ? (await source.blocks(0)).length : source.units.length;
      const percent = source.kind === "text" ? ((block + 1) / Math.max(1, total)) * 100 : ((unit + 1) / Math.max(1, total)) * 100;
      await put("progress", { key, catalog, edition: edition.id, artifact: artifact.id, sha256: artifact.sha256, title: edition.title, position: { ...where(unit), block }, percent: Math.min(100, percent), updated: new Date().toISOString() });
    };
    const onScroll = () => {
      clearTimeout(timer);
      timer = setTimeout(() => void save().catch(() => undefined), 800);
    };
    onScroll();
    window.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      clearTimeout(timer);
      window.removeEventListener("scroll", onScroll);
    };
  }, [api, unit, key, catalog, edition.id, edition.title, artifact.id, artifact.sha256, source, where]);

  // In-book search across every unit.
  useEffect(() => {
    let alive = true;
    const timer = setTimeout(async () => {
      if (!query.trim()) {
        if (alive) {
          setHits([]);
          setHitIndex(-1);
        }
        return;
      }
      const found: Hit[] = [];
      for (let u = 0; u < source.units.length && found.length < 500; u += 1) {
        for (const h of findInBlocks(await source.blocks(u), query, 500 - found.length)) found.push({ unit: u, ...h });
      }
      if (alive) {
        setHits(found);
        if (showQuote.current && found.length > 0) {
          showQuote.current = false;
          setHitIndex(0);
          goRef.current({ unit: found[0]!.unit, block: found[0]!.block, start: found[0]!.start });
        } else setHitIndex(-1);
      }
    }, 250);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [query, source]);

  const jumpHit = (delta: number) => {
    if (hits.length === 0) return;
    const next = (hitIndex + delta + hits.length) % hits.length;
    setHitIndex(next);
    const h = hits[next]!;
    go({ unit: h.unit, block: h.block, start: h.start });
  };

  const addBookmark = useCallback(async () => {
    if (!api) return;
    const block = api.visibleBlock();
    const blocks = await source.blocks(unit);
    const now = new Date().toISOString();
    await put("annotations", { id: newId("ann"), editionKey: key, catalog, edition: edition.id, artifact: artifact.id, title: edition.title, kind: "bookmark", anchor: makeAnchor(blocks, block, 0, 0, artifact.sha256, where(unit)), created: now, updated: now });
    setStatus(t("reader.bookmark.added"));
  }, [api, source, unit, key, catalog, edition.id, edition.title, artifact.id, artifact.sha256, where, t]);

  const annotate = async (kind: "highlight" | "note") => {
    const sel = api?.selection();
    if (!sel || sel.end <= sel.start) {
      setStatus(t("reader.notes.empty"));
      return;
    }
    const anchor = makeAnchor(await source.blocks(unit), sel.block, sel.start, sel.end, artifact.sha256, where(unit));
    if (kind === "note") {
      setDraft({ anchor, kind });
      setNoteText("");
      setPanel("notes");
      return;
    }
    const now = new Date().toISOString();
    await put("annotations", { id: newId("ann"), editionKey: key, catalog, edition: edition.id, artifact: artifact.id, title: edition.title, kind, anchor, created: now, updated: now });
    setStatus(t("reader.highlight.added"));
  };

  const saveDraft = async () => {
    if (!draft) return;
    const now = new Date().toISOString();
    await put("annotations", { id: newId("ann"), editionKey: key, catalog, edition: edition.id, artifact: artifact.id, title: edition.title, kind: "note", anchor: draft.anchor, note: noteText.trim().slice(0, 10000), created: now, updated: now });
    setDraft(null);
    setStatus(t("reader.note.added"));
  };

  const updatePrefs = (patch: Partial<ReaderPrefs>) => {
    const next = { ...prefs, ...patch };
    setPrefs(next);
    writePref(PREF_KEYS.reader, JSON.stringify(next));
  };

  const onKey = useCallback(
    (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (e.ctrlKey || e.metaKey || e.altKey || (target && (["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName) || target.isContentEditable))) return;
      if (e.key === "/") {
        e.preventDefault();
        setPanel("find");
        setTimeout(() => findInput.current?.focus(), 0);
      } else if (e.key === "b" || e.key === "B") {
        e.preventDefault();
        void addBookmark();
      } else if ((e.key === "j" || e.key === "k") && api && source.kind === "text") {
        e.preventDefault();
        api.reveal(Math.max(0, api.visibleBlock() + (e.key === "j" ? 1 : -1)));
      } else if (e.key === "]" && unit < source.units.length - 1) {
        go({ unit: unit + 1, block: 0 });
      } else if (e.key === "[" && unit > 0) {
        go({ unit: unit - 1, block: 0 });
      } else if (e.key === "Escape") setPanel(null);
    },
    [api, source, unit, go, addBookmark],
  );

  useEffect(() => {
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onKey]);

  const navigate = useCallback((u: number, fragment?: string) => go({ unit: u, block: 0, fragment }), [go]);
  const onReady = useCallback((next: RendererApi | null) => setApi(next), []);
  const renderProps = useMemo<RenderProps>(() => ({ unit, prefs, onReady, navigate, onKey }), [unit, prefs, onReady, navigate, onKey]);

  const toggle = (p: NonNullable<typeof panel>) => setPanel((cur) => (cur === p ? null : p));
  const tool = (p: NonNullable<typeof panel>, label: string, shortcut?: string) => (
    <button type="button" className={`btn btn-sm ${panel === p ? "btn-primary" : ""}`} aria-expanded={panel === p} aria-controls={panel === p ? "reader-panel" : undefined} aria-keyshortcuts={shortcut} onClick={() => toggle(p)}>
      {label}
    </button>
  );

  return (
    <div className="reader">
      <div data-reader-toolbar="" className="no-print sticky top-0 z-20 -mx-4 border-b border-line bg-surface/95 px-4 py-2 backdrop-blur sm:-mx-6 sm:px-6">
        <div className="flex flex-wrap items-center gap-2">
          <Link href={editionHref(locale, catalog, edition.id)} className="btn btn-sm">
            ← {t("reader.back")}
          </Link>
          {source.toc.length > 0 && tool("toc", t("reader.contents"))}
          {tool("find", t("reader.find"), "/")}
          {tool("notes", t("reader.notes"))}
          {source.reflowable && tool("settings", t("reader.settings"))}
          <button type="button" className="btn btn-sm" onClick={() => void annotate("highlight")}>
            {t("reader.highlight")}
          </button>
          <button type="button" className="btn btn-sm" onClick={() => void annotate("note")}>
            {t("reader.note")}
          </button>
          <button type="button" className="btn btn-sm" aria-keyshortcuts="B" onClick={() => void addBookmark()}>
            {t("reader.bookmark")}
          </button>
          {history.length > 0 && (
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => {
                const last = history[history.length - 1]!;
                setHistory((h) => h.slice(0, -1));
                go(last, false);
              }}
            >
              {t("reader.historyBack")}
            </button>
          )}
          {source.units.length > 1 && (
            <span className="ms-auto flex items-center gap-2">
              <button type="button" className="btn btn-sm" disabled={unit === 0} aria-keyshortcuts="[" onClick={() => go({ unit: unit - 1, block: 0 })}>
                {t("reader.prev")}
              </button>
              <span className="text-sm text-muted" aria-live="polite">
                {source.kind === "pdf" ? t("reader.page", { page: number(unit + 1), total: number(source.units.length) }) : t("reader.chapter", { chapter: number(unit + 1), total: number(source.units.length) })}
              </span>
              <button type="button" className="btn btn-sm" disabled={unit >= source.units.length - 1} aria-keyshortcuts="]" onClick={() => go({ unit: unit + 1, block: 0 })}>
                {t("reader.next")}
              </button>
            </span>
          )}
        </div>
        <p role="status" className="mt-1 min-h-5 text-sm text-ok">
          {status}
        </p>
      </div>

      <div className="mt-4 flex flex-col gap-6 lg:flex-row-reverse">
        {panel && (
          <aside id="reader-panel" aria-label={t(panel === "toc" ? "reader.contents" : panel === "find" ? "reader.find" : panel === "notes" ? "reader.notes" : "reader.settings")} className="no-print card h-fit w-full shrink-0 p-4 lg:sticky lg:top-28 lg:w-80">
            {panel === "toc" && (
              <nav aria-label={t("reader.contents")}>
                <ol className="flex flex-col gap-1">
                  {source.toc.map((item, i) => (
                    <li key={i} style={{ paddingInlineStart: `${item.depth}rem` }}>
                      <button type="button" className="text-start text-accent underline" aria-current={item.unit === unit ? "true" : undefined} onClick={() => go({ unit: item.unit, block: item.block ?? 0, fragment: item.fragment })}>
                        {item.label}
                      </button>
                    </li>
                  ))}
                </ol>
              </nav>
            )}
            {panel === "find" && (
              <form role="search" onSubmit={(e) => (e.preventDefault(), jumpHit(1))}>
                <label className="flex flex-col gap-1 text-sm font-medium">
                  {t("reader.find")}
                  <input ref={findInput} type="search" className="field" value={query} onChange={(e) => setQuery(e.target.value)} />
                </label>
                <p role="status" className="mt-2 text-sm text-muted">
                  {query.trim() ? (hits.length ? t("reader.find.count", { count: hits.length }) : t("reader.find.none")) : ""}
                </p>
                <div className="mt-2 flex gap-2">
                  <button type="button" className="btn btn-sm" disabled={!hits.length} onClick={() => jumpHit(-1)}>
                    {t("reader.find.prev")}
                  </button>
                  <button type="submit" className="btn btn-sm" disabled={!hits.length}>
                    {t("reader.find.next")}
                  </button>
                </div>
              </form>
            )}
            {panel === "notes" && (
              <div>
                {draft && (
                  <form className="mb-4" onSubmit={(e) => (e.preventDefault(), void saveDraft())}>
                    <blockquote className="border-s-4 border-amber ps-3 text-sm italic">{draft.anchor.quote}</blockquote>
                    <label className="mt-2 flex flex-col gap-1 text-sm font-medium">
                      {t("reader.note.prompt")}
                      <textarea className="field min-h-24" value={noteText} onChange={(e) => setNoteText(e.target.value)} autoFocus />
                    </label>
                    <div className="mt-2 flex gap-2">
                      <button type="submit" className="btn btn-sm btn-primary">
                        {t("reader.note.save")}
                      </button>
                      <button type="button" className="btn btn-sm" onClick={() => setDraft(null)}>
                        {t("action.close")}
                      </button>
                    </div>
                  </form>
                )}
                {notes.length === 0 ? (
                  <p className="text-sm text-muted">{t("reader.notes.empty")}</p>
                ) : (
                  <ul className="flex flex-col gap-3">
                    {notes.map((a: Annotation) => {
                      const r = resolutions[a.id];
                      const orphan = r?.status === "orphaned";
                      return (
                        <li key={a.id} className="border-t border-line pt-2 first:border-t-0 first:pt-0">
                          <p className="text-xs font-semibold uppercase text-muted">{t(a.kind === "bookmark" ? "reader.kind.bookmark" : a.kind === "note" ? "reader.kind.note" : "reader.kind.highlight")}</p>
                          {a.anchor.quote ? <blockquote className="border-s-4 border-amber ps-2 text-sm">{a.anchor.quote}</blockquote> : <p className="text-sm text-muted">{a.anchor.suffix.slice(0, 60)}…</p>}
                          {a.note && <p className="mt-1 text-sm">{a.note}</p>}
                          {orphan && <p className="mt-1 text-sm text-warn">{t("reader.orphaned")}</p>}
                          <div className="mt-1 flex gap-2">
                            {r && r.status !== "orphaned" && (
                              <button type="button" className="btn btn-sm" onClick={() => go({ unit: unitOf(a.anchor), block: r.block, start: r.start })}>
                                {t("library.open")}
                              </button>
                            )}
                            <button type="button" className="btn btn-sm" onClick={() => void remove("annotations", a.id)}>
                              {t("library.remove")}
                            </button>
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </div>
            )}
            {panel === "settings" && (
              <div className="flex flex-col gap-3">
                <label className="flex flex-col gap-1 text-sm font-medium">
                  {t("reader.fontSize")}: {prefs.fontSize}%
                  <input type="range" min={80} max={220} step={10} value={prefs.fontSize} onChange={(e) => updatePrefs({ fontSize: Number(e.target.value) })} />
                </label>
                <label className="flex flex-col gap-1 text-sm font-medium">
                  {t("reader.lineHeight")}: {(prefs.lineHeight / 100).toFixed(1)}
                  <input type="range" min={120} max={220} step={10} value={prefs.lineHeight} onChange={(e) => updatePrefs({ lineHeight: Number(e.target.value) })} />
                </label>
                <label className="flex flex-col gap-1 text-sm font-medium">
                  {t("reader.width")}: {prefs.width}
                  <input type="range" min={40} max={100} step={2} value={prefs.width} onChange={(e) => updatePrefs({ width: Number(e.target.value) })} />
                </label>
                <fieldset>
                  <legend className="text-sm font-medium">{t("reader.font")}</legend>
                  {(["serif", "sans"] as const).map((f) => (
                    <label key={f} className="me-4 inline-flex min-h-8 items-center gap-2">
                      <input type="radio" name="reader-font" checked={prefs.font === f} onChange={() => updatePrefs({ font: f })} />
                      {t(f === "serif" ? "reader.font.serif" : "reader.font.sans")}
                    </label>
                  ))}
                </fieldset>
              </div>
            )}
          </aside>
        )}

        <div className="min-w-0 flex-1">
          {fromOffline && (
            <div className="no-print mb-3">
              <Notice>{t("reader.fromOffline")}</Notice>
            </div>
          )}
          <p className="no-print mb-3 text-sm text-ok">✓ {t("reader.verified")}</p>
          {notice}
          <RenderCtx.Provider value={renderProps}>{children}</RenderCtx.Provider>
          <div className="no-print mt-8 flex flex-wrap gap-2 border-t border-line pt-4 text-sm text-muted">
            <span>{t("reader.shortcuts")}</span>
            {canPrint && (
              <button type="button" className="btn btn-sm" onClick={() => window.print()}>
                {t("reader.print")}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

function readReaderPrefsSafe(): ReaderPrefs {
  return { fontSize: 100, lineHeight: 160, width: 66, font: "serif" };
}
