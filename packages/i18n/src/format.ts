// Pure formatting helpers; no message catalogs are imported here so client bundles stay small.
import type en from "../messages/en.json";

export type Plural = { zero?: string; one?: string; two?: string; few?: string; many?: string; other: string };
type English = typeof en;
export type MessageKey = keyof English;
export type Messages = { [K in MessageKey]: English[K] extends string ? string : Plural };
export type Vars = Record<string, string | number>;

/** Locales offered to people. English is the default, canonical and fallback language. */
export const LOCALES = ["en", "ro"] as const;
export type Locale = (typeof LOCALES)[number];
/** Route locales include the pseudo-locale used to test layouts with longer strings; it is never offered in menus. */
export const ROUTE_LOCALES = ["en", "ro", "en-XA"] as const;
export type RouteLocale = (typeof ROUTE_LOCALES)[number];
export const DEFAULT_LOCALE: Locale = "en";
export const LOCALE_NAMES: Record<Locale, string> = { en: "English", ro: "Română" };

export function isLocale(value: unknown): value is Locale {
  return typeof value === "string" && (LOCALES as readonly string[]).includes(value);
}

export function isRouteLocale(value: unknown): value is RouteLocale {
  return typeof value === "string" && (ROUTE_LOCALES as readonly string[]).includes(value);
}

/** BCP 47 tag used for Intl APIs and the document language. */
export function intlLocale(locale: RouteLocale): string {
  return locale === "en-XA" ? "en" : locale;
}

/** Format a message with `{name}` interpolation and CLDR plural selection on `count`. */
export function format(messages: Messages, locale: RouteLocale, key: MessageKey, vars: Vars = {}): string {
  let value: string | Plural | undefined = messages[key];
  if (value === undefined) return key;
  if (typeof value !== "string") {
    const category = new Intl.PluralRules(intlLocale(locale)).select(Number(vars.count ?? 0)) as keyof Plural;
    value = value[category] ?? value.other;
  }
  return value.replace(/\{(\w+)\}/g, (match, name: string) => (name in vars ? String(vars[name]) : match));
}
