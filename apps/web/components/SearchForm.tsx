"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useId, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { href } from "@/lib/links";
import { EMPTY_SEARCH, PENDING_KEY, writeSession, type SearchState } from "@/lib/search";

/** Start a search without putting the terms in the URL. */
export function useStartSearch() {
  const router = useRouter();
  const { locale } = useI18n();
  return (state: Partial<SearchState>) => {
    writeSession(PENDING_KEY, { ...EMPTY_SEARCH, ...state });
    router.push(href(locale, "search"));
  };
}

export function SearchForm({ initial = "", onSearch, large = false }: { initial?: string; onSearch?: (query: string) => void; large?: boolean }) {
  const { t } = useI18n();
  const start = useStartSearch();
  const [query, setQuery] = useState(initial);
  const [seen, setSeen] = useState(initial);
  const id = useId();
  if (initial !== seen) {
    setSeen(initial);
    setQuery(initial);
  }
  return (
    <form
      role="search"
      className="flex w-full flex-col gap-2 sm:flex-row"
      onSubmit={(event) => {
        event.preventDefault();
        if (onSearch) onSearch(query);
        else start({ query });
      }}
    >
      <label htmlFor={id} className="visually-hidden">
        {t("search.label")}
      </label>
      <input
        id={id}
        type="search"
        name="q"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder={t("search.placeholder")}
        autoComplete="off"
        spellCheck={false}
        enterKeyHint="search"
        data-search-input=""
        className={`field ${large ? "min-h-14 text-lg" : ""}`}
      />
      <button type="submit" className={`btn btn-primary ${large ? "min-h-14 px-6 text-lg" : ""}`}>
        {t("search.submit")}
      </button>
    </form>
  );
}

export function BrowseLink({ state, children }: { state: Partial<SearchState>; children: React.ReactNode }) {
  const { locale } = useI18n();
  const start = useStartSearch();
  return (
    <Link
      href={href(locale, "search")}
      onClick={(event) => {
        if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return;
        event.preventDefault();
        start(state);
      }}
      className="inline-flex min-h-9 items-center rounded-full border border-line-strong bg-surface px-3 py-1 text-sm text-ink no-underline hover:border-accent"
    >
      {children}
    </Link>
  );
}
