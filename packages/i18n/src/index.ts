// Message catalogs for server components and tools. Client code imports "./format" only.
import en from "../messages/en.json";
import ro from "../messages/ro.json";
import pseudo from "../messages/pseudo.json";
import { format, type MessageKey, type Messages, type RouteLocale, type Vars } from "./format";

export * from "./format";

// Compile-time parity: every catalog must provide every English key with the right shape.
const romanian: Messages = ro;
const pseudoLocale: Messages = pseudo;
const CATALOGS: Record<RouteLocale, Messages> = { en: en as Messages, ro: romanian, "en-XA": pseudoLocale };

export function messagesFor(locale: RouteLocale): Messages {
  return CATALOGS[locale];
}

export function translate(locale: RouteLocale, key: MessageKey, vars?: Vars): string {
  return format(CATALOGS[locale], locale, key, vars);
}