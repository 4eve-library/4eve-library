import type { SearchRequest, SortOrder } from "./types";

export interface SearchState {
  query: string;
  languages: string[];
  formats: string[];
  subjects: string[];
  decade: string | null;
  readable: boolean;
  sort: SortOrder;
}

export const EMPTY_SEARCH: SearchState = { query: "", languages: [], formats: [], subjects: [], decade: null, readable: false, sort: "relevance" };

// Search terms live in this tab's session storage, not in the address bar or history.
export const PENDING_KEY = "4eve.search.pending";
export const LAST_KEY = "4eve.search.last";

const SORTS: SortOrder[] = ["relevance", "title", "year_asc", "year_desc"];

export function toRequest(state: SearchState, pageSize = 20, cursor?: string | null): SearchRequest {
  const decade = state.decade?.match(/^(-?\d+)s$/);
  const from = decade ? Number(decade[1]) : null;
  return {
    query: state.query,
    languages: state.languages,
    formats: state.formats,
    subjects: state.subjects,
    year_from: from,
    year_to: from === null ? null : from + 9,
    readable_only: state.readable,
    sort: state.sort,
    page_size: pageSize,
    cursor: cursor ?? null,
  };
}

/** Parameters for an explicitly shared link. */
export function toShareParams(state: SearchState): URLSearchParams {
  const p = new URLSearchParams();
  if (state.query) p.set("q", state.query);
  if (state.languages.length) p.set("lang", state.languages.join(","));
  if (state.formats.length) p.set("format", state.formats.join(","));
  if (state.subjects.length) p.set("subject", state.subjects.join("|"));
  if (state.decade) p.set("decade", state.decade);
  if (state.readable) p.set("readable", "1");
  if (state.sort !== "relevance") p.set("sort", state.sort);
  return p;
}

export function fromShareParams(p: URLSearchParams): SearchState | null {
  const keys = ["q", "lang", "format", "subject", "decade", "readable", "sort"];
  if (!keys.some((k) => p.has(k))) return null;
  const list = (key: string, sep = ",") => (p.get(key) ?? "").split(sep).map((s) => s.trim()).filter(Boolean).slice(0, 20);
  const sort = p.get("sort") as SortOrder | null;
  const decade = p.get("decade");
  return {
    query: (p.get("q") ?? "").slice(0, 500),
    languages: list("lang"),
    formats: list("format"),
    subjects: list("subject", "|"),
    decade: decade && /^-?\d+s$/.test(decade) ? decade : null,
    readable: p.get("readable") === "1",
    sort: sort && SORTS.includes(sort) ? sort : "relevance",
  };
}

export function readSession(key: string): SearchState | null {
  try {
    const raw = sessionStorage.getItem(key);
    if (!raw) return null;
    return { ...EMPTY_SEARCH, ...(JSON.parse(raw) as Partial<SearchState>) };
  } catch {
    return null;
  }
}

export function writeSession(key: string, state: SearchState | null) {
  try {
    if (state) sessionStorage.setItem(key, JSON.stringify(state));
    else sessionStorage.removeItem(key);
  } catch {
    // Session storage may be disabled; the search still runs.
  }
}

export interface AdvancedFields {
  title: string;
  author: string;
  subject: string;
  identifier: string;
  yearFrom: string;
  yearTo: string;
  language: string;
}

const quote = (v: string) => (/\s/.test(v.trim()) ? `"${v.trim().replace(/"/g, "")}"` : v.trim());

/** Build a query in the documented syntax (title:, author:, subject:, id:, lang:, year:a..b). */
export function buildQuery(f: AdvancedFields): string {
  const parts: string[] = [];
  if (f.title.trim()) parts.push(`title:${quote(f.title)}`);
  if (f.author.trim()) parts.push(`author:${quote(f.author)}`);
  if (f.subject.trim()) parts.push(`subject:${quote(f.subject)}`);
  if (f.identifier.trim()) parts.push(`id:${f.identifier.trim().replace(/\s+/g, "")}`);
  if (/^[a-z]{2,3}(-[A-Za-z0-9]+)*$/.test(f.language.trim())) parts.push(`lang:${f.language.trim()}`);
  const from = f.yearFrom.trim();
  const to = f.yearTo.trim();
  if (/^\d{1,4}$/.test(from) || /^\d{1,4}$/.test(to)) parts.push(`year:${/^\d{1,4}$/.test(from) ? from : ""}..${/^\d{1,4}$/.test(to) ? to : ""}`);
  return parts.join(" ");
}
