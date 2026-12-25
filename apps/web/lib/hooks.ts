"use client";

import { useCallback, useEffect, useEffectEvent, useRef, useState, useSyncExternalStore } from "react";
import { getJSON } from "./api";
import { onDbChange } from "./db";

export interface Loadable<T> {
  data: T | null;
  error: unknown;
  loading: boolean;
  reload: () => void;
}

/** Fetch JSON from the node; `path === null` skips the request. */
export function useApi<T>(path: string | null): Loadable<T> {
  const [state, setState] = useState<{ data: T | null; error: unknown; loading: boolean; key: string | null }>({ data: null, error: null, loading: path !== null, key: path });
  const [nonce, setNonce] = useState(0);
  if (state.key !== path) setState({ data: null, error: null, loading: path !== null, key: path });
  useEffect(() => {
    if (path === null) return;
    const controller = new AbortController();
    getJSON<T>(path, controller.signal).then(
      (data) => setState({ data, error: null, loading: false, key: path }),
      (error: unknown) => {
        if (!controller.signal.aborted) setState({ data: null, error, loading: false, key: path });
      },
    );
    return () => controller.abort();
  }, [path, nonce]);
  const reload = useCallback(() => {
    setState((s) => ({ ...s, loading: true, error: null }));
    setNonce((n) => n + 1);
  }, []);
  return { data: state.data, error: state.error, loading: state.loading, reload };
}

function subscribeOnline(listener: () => void) {
  window.addEventListener("online", listener);
  window.addEventListener("offline", listener);
  return () => {
    window.removeEventListener("online", listener);
    window.removeEventListener("offline", listener);
  };
}

export function useOnline(): boolean {
  return useSyncExternalStore(subscribeOnline, () => navigator.onLine, () => true);
}

/** Load local data and reload it whenever this app changes IndexedDB (in any tab). */
export function useLocal<T>(loader: () => Promise<T>, deps: unknown[]): { data: T | null; error: unknown } {
  const [state, setState] = useState<{ data: T | null; error: unknown }>({ data: null, error: null });
  const load = useEffectEvent(loader);
  useEffect(() => {
    let alive = true;
    const run = () =>
      load().then(
        (data) => alive && setState({ data, error: null }),
        (error: unknown) => alive && setState({ data: null, error }),
      );
    void run();
    const off = onDbChange(() => void run());
    let channel: BroadcastChannel | null = null;
    try {
      channel = new BroadcastChannel("4eve-db");
      channel.onmessage = () => void run();
    } catch {
      channel = null;
    }
    return () => {
      alive = false;
      off();
      channel?.close();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);
  return state;
}

/** Move focus to an element (for example a results heading) after content changes. */
export function useFocusOnChange<T extends HTMLElement>(key: unknown) {
  const ref = useRef<T>(null);
  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    ref.current?.focus();
  }, [key]);
  return ref;
}
