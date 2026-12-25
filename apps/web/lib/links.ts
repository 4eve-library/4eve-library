import type { RouteLocale } from "@4eve/i18n/format";

export type Page = "" | "search" | "ask" | "connections" | "work" | "edition" | "read" | "compare" | "library" | "settings" | "preserve" | "catalogs" | "about" | "curate";

/** Session storage key: a quotation the reader should find and show once (kept out of URLs). */
export const READER_QUOTE_KEY = "4eve.reader.quote";

/** Internal link. Record identifiers travel in the query string; search terms never do by default. */
export function href(locale: RouteLocale, page: Page, params: Record<string, string | undefined> = {}): string {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) if (value) query.set(key, value);
  const qs = query.toString();
  return `/${locale}/${page ? `${page}/` : ""}${qs ? `?${qs}` : ""}`;
}

export function editionHref(locale: RouteLocale, catalog: string, id: string) {
  return href(locale, "edition", { c: catalog, id });
}

export function workHref(locale: RouteLocale, catalog: string, id: string) {
  return href(locale, "work", { c: catalog, id });
}

export function readHref(locale: RouteLocale, catalog: string, edition: string, artifact?: string) {
  return href(locale, "read", { c: catalog, id: edition, a: artifact });
}

/** Same page in another locale, keeping record identifiers. */
export function switchLocalePath(pathname: string, search: string, target: RouteLocale): string {
  const parts = pathname.split("/");
  parts[1] = target;
  return `${parts.join("/") || "/"}${search}`;
}
