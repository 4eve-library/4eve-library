"use client";

import { createContext, useContext, useMemo, type ReactNode } from "react";
import { format, intlLocale, type MessageKey, type Messages, type RouteLocale, type Vars } from "@4eve/i18n/format";
import type { PartialDate } from "./types";

export interface I18n {
  locale: RouteLocale;
  /** BCP 47 tag for Intl and lang attributes. */
  tag: string;
  t: (key: MessageKey, vars?: Vars) => string;
  /** Translate a dynamic key (reason codes, roles) with a fallback when the key is unknown. */
  tx: (key: string, fallback: string, vars?: Vars) => string;
  number: (n: number) => string;
  bytes: (n: number) => string;
  date: (iso: string) => string;
  dateTime: (iso: string) => string;
  partialDate: (d: PartialDate | null | undefined) => string;
  language: (tag: string) => string;
  list: (items: string[]) => string;
}

const Ctx = createContext<I18n | null>(null);

const UNITS = ["byte", "kilobyte", "megabyte", "gigabyte", "terabyte"] as const;

export function makeI18n(locale: RouteLocale, messages: Messages): I18n {
  const tag = intlLocale(locale);
  const has = (key: string): key is MessageKey => Object.prototype.hasOwnProperty.call(messages, key);
  let names: Intl.DisplayNames | null = null;
  const t = (key: MessageKey, vars?: Vars) => format(messages, locale, key, vars);
  return {
    locale,
    tag,
    t,
    tx: (key, fallback, vars) => (has(key) ? t(key, vars) : fallback),
    number: (n) => new Intl.NumberFormat(tag).format(n),
    bytes: (n) => {
      let value = n;
      let unit = 0;
      while (value >= 1000 && unit < UNITS.length - 1) {
        value /= 1000;
        unit += 1;
      }
      return new Intl.NumberFormat(tag, { style: "unit", unit: UNITS[unit], unitDisplay: "short", maximumFractionDigits: unit === 0 ? 0 : 1 }).format(value);
    },
    date: (iso) => new Intl.DateTimeFormat(tag, { dateStyle: "long", timeZone: "UTC" }).format(new Date(iso)),
    dateTime: (iso) => `${new Intl.DateTimeFormat(tag, { dateStyle: "medium", timeStyle: "short", timeZone: "UTC" }).format(new Date(iso))} UTC`,
    partialDate: (d) => {
      if (!d?.value) return t("date.unknown");
      const [y, m, day] = d.value.split("-").map(Number);
      let text = d.value;
      if (d.precision === "year" || m === undefined) text = String(y);
      else if (d.precision === "month" || day === undefined) text = new Intl.DateTimeFormat(tag, { year: "numeric", month: "long", timeZone: "UTC" }).format(Date.UTC(y ?? 0, (m ?? 1) - 1, 1));
      else text = new Intl.DateTimeFormat(tag, { dateStyle: "long", timeZone: "UTC" }).format(Date.UTC(y ?? 0, (m ?? 1) - 1, day));
      return d.approximate ? t("date.approximate", { date: text }) : text;
    },
    language: (code) => {
      try {
        names ??= new Intl.DisplayNames([tag], { type: "language" });
        return names.of(code) ?? code;
      } catch {
        return code;
      }
    },
    list: (items) => new Intl.ListFormat(tag, { style: "long", type: "conjunction" }).format(items),
  };
}

export function I18nProvider({ locale, messages, children }: { locale: RouteLocale; messages: Messages; children: ReactNode }) {
  const value = useMemo(() => makeI18n(locale, messages), [locale, messages]);
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useI18n(): I18n {
  const value = useContext(Ctx);
  if (!value) throw new Error("useI18n outside I18nProvider");
  return value;
}
