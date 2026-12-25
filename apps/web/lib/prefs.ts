"use client";

import { useSyncExternalStore } from "react";

import { PREF_KEYS } from "./pref-keys";

export { PREF_KEYS, PREPAINT_SCRIPT } from "./pref-keys";

// Preferences live in localStorage so they apply before first paint and need no account.
export type Theme = "system" | "light" | "dark" | "sepia" | "contrast";
export const THEMES: Theme[] = ["system", "light", "dark", "sepia", "contrast"];

export interface ReaderPrefs {
  fontSize: number; // percent
  lineHeight: number; // x100
  width: number; // characters
  font: "serif" | "sans";
}

export const DEFAULT_READER: ReaderPrefs = { fontSize: 100, lineHeight: 160, width: 66, font: "serif" };

const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

export function readPref(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function writePref(key: string, value: string | null) {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    // Storage may be disabled; the preference then lasts for this page only.
  }
  emit();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  const onStorage = (event: StorageEvent) => {
    if (event.key?.startsWith("4eve.")) listener();
  };
  window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", onStorage);
  };
}

/** Reactive localStorage value; `fallback` is used during prerender and when unset. */
export function usePref(key: string, fallback: string): string {
  return useSyncExternalStore(subscribe, () => readPref(key) ?? fallback, () => fallback);
}

export function readReaderPrefs(): ReaderPrefs {
  try {
    const parsed = JSON.parse(readPref(PREF_KEYS.reader) ?? "{}") as Partial<ReaderPrefs>;
    return { ...DEFAULT_READER, ...parsed };
  } catch {
    return DEFAULT_READER;
  }
}

export function applyTheme(theme: Theme) {
  document.documentElement.setAttribute("data-theme", theme);
  writePref(PREF_KEYS.theme, theme === "system" ? null : theme);
}

export function applyMotion(reduce: boolean) {
  if (reduce) document.documentElement.setAttribute("data-motion", "reduce");
  else document.documentElement.removeAttribute("data-motion");
  writePref(PREF_KEYS.motion, reduce ? "reduce" : null);
}
