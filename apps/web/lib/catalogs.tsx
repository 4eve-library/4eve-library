"use client";

import { createContext, useCallback, useContext, useMemo, type ReactNode } from "react";
import { useApi } from "./hooks";
import { PREF_KEYS, usePref, writePref } from "./prefs";
import type { CatalogInfo } from "./types";

interface CatalogState {
  catalogs: CatalogInfo[];
  current: CatalogInfo | null;
  loading: boolean;
  error: unknown;
  select: (slug: string) => void;
  reload: () => void;
}

const Ctx = createContext<CatalogState | null>(null);

/** Catalogs served by this node; the reader's choice of catalog is remembered locally. */
export function CatalogProvider({ children }: { children: ReactNode }) {
  const { data, error, loading, reload } = useApi<{ catalogs: CatalogInfo[] }>("/api/v1/catalogs");
  const saved = usePref(PREF_KEYS.catalog, "");
  const catalogs = useMemo(() => data?.catalogs ?? [], [data]);
  const current = catalogs.find((c) => c.slug === saved) ?? catalogs.find((c) => c.slug === "demo") ?? catalogs[0] ?? null;
  const select = useCallback((slug: string) => writePref(PREF_KEYS.catalog, slug), []);
  const value = useMemo(() => ({ catalogs, current, loading, error, select, reload }), [catalogs, current, loading, error, select, reload]);
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useCatalogs(): CatalogState {
  const value = useContext(Ctx);
  if (!value) throw new Error("useCatalogs outside CatalogProvider");
  return value;
}
