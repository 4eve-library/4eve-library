"use client";

import Link from "next/link";
import { useSearchParams } from "next/navigation";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { catalogPath, postJSON } from "@/lib/api";
import { useCatalogs } from "@/lib/catalogs";
import { all, newId, put } from "@/lib/db";
import { useLocal } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { editionHref, readHref, workHref } from "@/lib/links";
import { PREF_KEYS, usePref, writePref } from "@/lib/prefs";
import { buildQuery, EMPTY_SEARCH, fromShareParams, LAST_KEY, PENDING_KEY, readSession, toRequest, toShareParams, writeSession, type AdvancedFields, type SearchState } from "@/lib/search";
import type { EditionHit, FacetCount, SearchResponse, SortOrder, WorkGroup } from "@/lib/types";
import { Availability, FormatBadges, formatKey } from "./EditionCard";
import { SearchForm } from "./SearchForm";
import { ErrorState, Loading, Notice } from "./ui";

const NOTE_KEYS: Record<string, "search.note.prefix" | "search.note.accents" | "search.note.identifier" | "search.note.exactTitle"> = {
  "word beginning": "search.note.prefix",
  "matched ignoring accents, case or punctuation": "search.note.accents",
  "exact identifier match": "search.note.identifier",
  "exact title match": "search.note.exactTitle",
};

const hasCriteria = (s: SearchState) => s.query.trim() !== "" || s.languages.length + s.formats.length + s.subjects.length > 0 || s.decade !== null || s.readable;

function Explanation({ hit }: { hit: EditionHit }) {
  const { t, tx, list } = useI18n();
  if (hit.reasons.length === 0) return null;
  const parts = hit.reasons.map((r) => {
    const field = tx(`search.field.${r.field}`, r.field);
    const notes = (r.note ?? "")
      .split("; ")
      .filter(Boolean)
      .map((n) => (NOTE_KEYS[n] ? t(NOTE_KEYS[n]) : n));
    return notes.length ? `${field} (${notes.join(", ")})` : field;
  });
  return <p className="text-sm text-muted">{t("search.matched", { fields: list(Array.from(new Set(parts))) })}</p>;
}

function Hit({ catalog, hit, offline }: { catalog: string; hit: EditionHit; offline: boolean }) {
  const { t, locale, language } = useI18n();
  return (
    <li className="flex flex-col gap-1.5 border-t border-line pt-3 first:border-t-0 first:pt-0">
      <p className="font-serif text-lg font-semibold leading-snug">
        <Link href={editionHref(locale, catalog, hit.edition_id)} data-result="" lang={hit.language}>
          {hit.title}
        </Link>
      </p>
      {hit.contributors.length > 0 && <p className="text-sm">{hit.contributors.join("; ")}</p>}
      <p className="text-sm text-muted">
        {hit.year ?? t("date.unknown")} · {language(hit.language)}
        {hit.publisher ? ` · ${hit.publisher}` : ""}
      </p>
      {(hit.source || hit.license) && (
        <p className="text-sm text-muted">
          {hit.source ? t("search.source", { source: hit.source }) : ""}
          {hit.source && hit.license ? " · " : ""}
          {hit.license ? t("search.license", { license: hit.license }) : ""}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <FormatBadges formats={hit.formats} />
        <Availability readable={hit.readable} />
        {offline && <span className="badge text-accent">{t("search.localCopy")}</span>}
      </div>
      <Explanation hit={hit} />
      {hit.readable && (
        <p>
          <Link href={readHref(locale, catalog, hit.edition_id)} className="btn btn-sm">
            {t("action.read")}
          </Link>
        </p>
      )}
    </li>
  );
}

function FacetGroup({ legend, values, selected, label, onToggle }: { legend: string; values: FacetCount[]; selected: string[]; label: (v: string) => string; onToggle: (value: string) => void }) {
  const shown = [...values];
  for (const s of selected) if (!shown.some((v) => v.value === s)) shown.push({ value: s, count: 0 });
  if (shown.length === 0) return null;
  return (
    <fieldset className="mb-5">
      <legend className="mb-1 font-semibold">{legend}</legend>
      <ul className="flex flex-col gap-1">
        {shown.slice(0, 15).map((f) => (
          <li key={f.value}>
            <label className="flex min-h-8 cursor-pointer items-center gap-2">
              <input type="checkbox" className="h-4 w-4 accent-[var(--accent)]" checked={selected.includes(f.value)} onChange={() => onToggle(f.value)} />
              <span>{label(f.value)}</span>
              <span className="text-sm text-muted">{f.count}</span>
            </label>
          </li>
        ))}
      </ul>
    </fieldset>
  );
}

function Advanced({ onBuild }: { onBuild: (query: string) => void }) {
  const { t } = useI18n();
  const [f, setF] = useState<AdvancedFields>({ title: "", author: "", subject: "", identifier: "", yearFrom: "", yearTo: "", language: "" });
  const id = useId();
  const field = (key: keyof AdvancedFields, label: string, inputMode?: "numeric") => (
    <label className="flex flex-col gap-1 text-sm font-medium" htmlFor={`${id}-${key}`}>
      {label}
      <input id={`${id}-${key}`} className="field" value={f[key]} inputMode={inputMode} onChange={(e) => setF({ ...f, [key]: e.target.value })} />
    </label>
  );
  return (
    <details className="card mt-3 p-4">
      <summary className="cursor-pointer font-semibold">{t("search.advanced")}</summary>
      <form
        className="mt-3 grid gap-3 sm:grid-cols-2"
        onSubmit={(e) => {
          e.preventDefault();
          onBuild(buildQuery(f));
        }}
      >
        {field("title", t("search.adv.title"))}
        {field("author", t("search.adv.author"))}
        {field("subject", t("search.adv.subject"))}
        {field("identifier", t("search.adv.identifier"))}
        {field("yearFrom", t("search.adv.yearFrom"), "numeric")}
        {field("yearTo", t("search.adv.yearTo"), "numeric")}
        {field("language", t("search.adv.language"))}
        <div className="flex items-end">
          <button type="submit" className="btn">
            {t("search.adv.apply")}
          </button>
        </div>
      </form>
    </details>
  );
}

export function SearchView() {
  const { t, locale, language, number } = useI18n();
  const { catalogs, current, select } = useCatalogs();
  const view = usePref(PREF_KEYS.view, "list");
  // useSearchParams makes this view client-rendered, so session storage can seed the state directly.
  const params = useSearchParams();
  const [state, setState] = useState<SearchState>(() => fromShareParams(new URLSearchParams(params.toString())) ?? readSession(PENDING_KEY) ?? readSession(LAST_KEY) ?? EMPTY_SEARCH);
  const [status, setStatus] = useState("");
  const heading = useRef<HTMLHeadingElement>(null);
  const { data: offline } = useLocal(async () => new Set((await all("editions")).map((e) => e.key)), []);
  const key = current && hasCriteria(state) ? `${current.slug}\n${JSON.stringify(state)}` : "";
  // Results are keyed by request: a result for an older request is never shown.
  const [result, setResult] = useState<{ key: string; response: SearchResponse | null; error: unknown; more: WorkGroup[]; cursor: string | null }>({ key: "", response: null, error: null, more: [], cursor: null });

  useEffect(() => writeSession(PENDING_KEY, null), []);
  useEffect(() => writeSession(LAST_KEY, state), [state]);

  useEffect(() => {
    if (!key || !current) return;
    const controller = new AbortController();
    postJSON<SearchResponse>(catalogPath(current.slug, "/search"), toRequest(state), controller.signal).then(
      (r) => setResult({ key, response: r, error: null, more: [], cursor: r.next_cursor ?? null }),
      (e: unknown) => !controller.signal.aborted && setResult({ key, response: null, error: e, more: [], cursor: null }),
    );
    return () => controller.abort();
  }, [key, current, state]);

  const fresh = key !== "" && result.key === key;
  const response = fresh ? result.response : null;
  const error = fresh ? result.error : null;
  const loading = key !== "" && !fresh;
  const more = fresh ? result.more : [];
  const cursor = fresh ? result.cursor : null;

  const update = useCallback((patch: Partial<SearchState>) => {
    setStatus("");
    setState((s) => ({ ...s, ...patch }));
  }, []);
  const toggle = (name: "languages" | "formats" | "subjects", value: string) =>
    update({ [name]: state[name].includes(value) ? state[name].filter((v) => v !== value) : [...state[name], value] });

  const loadMore = async () => {
    if (!current || !cursor) return;
    try {
      const r = await postJSON<SearchResponse>(catalogPath(current.slug, "/search"), toRequest(state, 20, cursor));
      setResult((prev) => (prev.key === key ? { ...prev, more: [...prev.more, ...r.groups], cursor: r.next_cursor ?? null } : prev));
    } catch (e) {
      setResult((prev) => (prev.key === key ? { ...prev, error: e } : prev));
    }
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      if (e.key === "/" && !["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName) && !target.isContentEditable) {
        e.preventDefault();
        document.querySelector<HTMLInputElement>("[data-search-input]")?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const onResultsKey = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const links = Array.from(document.querySelectorAll<HTMLAnchorElement>("a[data-result]"));
    const index = links.indexOf(document.activeElement as HTMLAnchorElement);
    if (index < 0) return;
    e.preventDefault();
    links[Math.max(0, Math.min(links.length - 1, index + (e.key === "ArrowDown" ? 1 : -1)))]?.focus();
  };

  useEffect(() => {
    if (response) heading.current?.focus();
  }, [response]);

  const groups = response ? [...response.groups, ...more] : [];
  const facets = response?.facets;
  const s = state;

  const share = async () => {
    const url = `${window.location.origin}/${locale}/search/?${toShareParams(s).toString()}`;
    try {
      await navigator.clipboard.writeText(url);
      setStatus(t("search.share.done"));
    } catch {
      setStatus(url);
    }
  };
  const save = async () => {
    if (!current) return;
    await put("searches", { id: newId("srch"), catalog: current.slug, label: s.query || [...s.subjects, ...s.languages, ...s.formats].join(", ") || t("search.title"), request: toRequest(s), saved: new Date().toISOString() });
    setStatus(t("search.saved"));
  };

  return (
    <div>
      <h1 className="font-serif text-3xl font-semibold">{t("search.title")}</h1>
      <div className="mt-4 max-w-3xl">
        <SearchForm initial={s.query} onSearch={(query) => update({ query })} />
        <p className="mt-2 text-sm text-muted">{t("search.privacy")}</p>
        <Advanced onBuild={(query) => update({ query })} />
      </div>

      {catalogs.length > 1 && (
        <label className="mt-4 flex max-w-sm flex-col gap-1 text-sm font-medium">
          {t("edition.collection")}
          <select className="field" value={current?.slug ?? ""} onChange={(e) => select(e.target.value)}>
            {catalogs.map((c) => (
              <option key={c.slug} value={c.slug}>
                {c.title}
              </option>
            ))}
          </select>
        </label>
      )}

      <div className="mt-6 grid gap-8 lg:grid-cols-[16rem_1fr]">
        <aside aria-label={t("search.filters")} className="order-2 lg:order-1">
          {facets && (
            <>
              <h2 className="mb-3 font-serif text-xl font-semibold">{t("search.filters")}</h2>
              <label className="mb-4 flex min-h-8 items-center gap-2">
                <input type="checkbox" className="h-4 w-4 accent-[var(--accent)]" checked={s.readable} onChange={(e) => update({ readable: e.target.checked })} />
                {t("search.filter.readable")}
              </label>
              <FacetGroup legend={t("search.filter.language")} values={facets.languages} selected={s.languages} label={language} onToggle={(v) => toggle("languages", v)} />
              <FacetGroup legend={t("search.filter.format")} values={facets.formats} selected={s.formats} label={(v) => t(formatKey(v))} onToggle={(v) => toggle("formats", v)} />
              <FacetGroup legend={t("search.filter.subject")} values={facets.subjects} selected={s.subjects} label={(v) => v} onToggle={(v) => toggle("subjects", v)} />
              {facets.decades.length > 0 && (
                <fieldset className="mb-5">
                  <legend className="mb-1 font-semibold">{t("search.filter.decade")}</legend>
                  <select className="field" value={s.decade ?? ""} onChange={(e) => update({ decade: e.target.value || null })} aria-label={t("search.filter.decade")}>
                    <option value="">—</option>
                    {facets.decades.map((d) => (
                      <option key={d.value} value={d.value}>
                        {d.value} ({d.count})
                      </option>
                    ))}
                  </select>
                </fieldset>
              )}
              <button type="button" className="btn btn-sm" onClick={() => update({ languages: [], formats: [], subjects: [], decade: null, readable: false })}>
                {t("search.filter.clear")}
              </button>
            </>
          )}
        </aside>

        <section aria-labelledby="results-heading" className="order-1 min-w-0 lg:order-2">
          {loading && <Loading />}
          {error ? <ErrorState error={error} /> : null}
          {!hasCriteria(s) && !loading && <p className="text-muted">{t("search.start")}</p>}
          {response && (
            <>
              <div className="flex flex-wrap items-end justify-between gap-3">
                <div>
                  <h2 id="results-heading" ref={heading} tabIndex={-1} className="font-serif text-2xl font-semibold outline-none">
                    {t("search.results", { count: response.total_editions })} {t("search.inWorks", { count: response.total_works })}
                  </h2>
                  {response.interpretation.length > 0 && <p className="text-sm text-muted">{t("search.interpreted", { terms: response.interpretation.join(" · ") })}</p>}
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <label className="flex items-center gap-2 text-sm">
                    {t("search.sort")}
                    <select className="field w-auto" value={s.sort} onChange={(e) => update({ sort: e.target.value as SortOrder })}>
                      <option value="relevance">{t("search.sort.relevance")}</option>
                      <option value="title">{t("search.sort.title")}</option>
                      <option value="year_asc">{t("search.sort.yearAsc")}</option>
                      <option value="year_desc">{t("search.sort.yearDesc")}</option>
                    </select>
                  </label>
                  <div role="group" aria-label={t("search.view")} className="flex gap-1">
                    {(["list", "grid"] as const).map((v) => (
                      <button key={v} type="button" aria-pressed={view === v} className={`btn btn-sm ${view === v ? "btn-primary" : ""}`} onClick={() => writePref(PREF_KEYS.view, v)}>
                        {t(v === "list" ? "search.view.list" : "search.view.grid")}
                      </button>
                    ))}
                  </div>
                </div>
              </div>
              {response.corrected_query && (
                <div className="mt-3">
                  <Notice tone="warn">{t("search.corrected", { query: response.query, corrected: response.corrected_query })}</Notice>
                </div>
              )}
              {response.truncated && (
                <div className="mt-3">
                  <Notice>{t("search.truncated")}</Notice>
                </div>
              )}
              {response.total_editions === 0 ? (
                <div className="mt-4">
                  <p className="font-semibold">{t("search.none", { query: s.query })}</p>
                  <p className="text-muted">{t("search.none.hint")}</p>
                </div>
              ) : (
                <ol onKeyDown={onResultsKey} className={`mt-4 ${view === "grid" ? "grid gap-4 sm:grid-cols-2 xl:grid-cols-3" : "flex flex-col gap-4"}`}>
                  {groups.map((g) => (
                    <li key={g.work_id} className="card p-4">
                      <h3 className="mb-1 text-sm font-semibold uppercase tracking-wide text-muted">
                        <Link href={workHref(locale, current!.slug, g.work_id)} className="text-muted">
                          {t("edition.work")}: {g.work_title}
                        </Link>
                        {" · "}
                        {t("search.editions", { count: g.editions.length })}
                      </h3>
                      <ul className="flex flex-col gap-3">
                        {g.editions.map((hit) => (
                          <Hit key={hit.edition_id} catalog={current!.slug} hit={hit} offline={offline?.has(`${current!.slug}/${hit.edition_id}`) ?? false} />
                        ))}
                      </ul>
                    </li>
                  ))}
                </ol>
              )}
              {cursor && (
                <button type="button" className="btn mt-4" onClick={loadMore}>
                  {t("search.more")}
                </button>
              )}
              <div className="mt-6 flex flex-wrap gap-2 border-t border-line pt-4">
                <button type="button" className="btn btn-sm" onClick={share}>
                  {t("search.share")}
                </button>
                <button type="button" className="btn btn-sm" onClick={save}>
                  {t("search.save")}
                </button>
              </div>
              <p role="status" className="mt-2 text-sm text-ok">
                {status}
              </p>
              <p className="mt-2 text-xs text-muted">
                {response.snapshot.collection_title} · {t("preserve.release", { sequence: response.snapshot.release_sequence, date: response.snapshot.release_created.slice(0, 10) })} · {number(Math.round(response.elapsed_us / 100) / 10)} ms
              </p>
            </>
          )}
        </section>
      </div>
    </div>
  );
}
