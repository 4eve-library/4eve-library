"use client";

import Link from "next/link";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import { createContext, useCallback, useContext, useEffect, useId, useState, type FormEvent, type ReactNode } from "react";
import { ApiError, errorCode, getJSON } from "@/lib/api";
import { ADMIN, SIGNED_OUT_CODES, adminSend, recentlyConfirmed, signIn } from "@/lib/admin";
import { useApi, type Loadable } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { href } from "@/lib/links";
import type { AdminOverview, AdminSession } from "@/lib/types";
import { CopyButton, Dialog, ErrorState, Loading, Notice } from "../ui";
import { PlacementView } from "./placement";
import { MediaPanel, RestoreView } from "./recovery";
import { ExportView, KeysView, PolicyView } from "./stewardship";
import { AuditView, CasesView, CustodyView, OverviewView, ProposalsView, ReleaseView, ReviewView } from "./views";

export const VIEWS = ["overview", "review", "release", "proposals", "cases", "policy", "keys", "custody", "placement", "export", "restore", "audit"] as const;
export type View = (typeof VIEWS)[number];
const COLLECTION_VIEWS: View[] = ["review", "release", "cases", "policy", "keys", "custody", "export"];

interface Curate {
  session: AdminSession;
  overview: AdminOverview | null;
  /** The node ended the session (expiry, sign-out elsewhere): show the sign-in form again. */
  expired: () => void;
  /** Reload the session (for example after a confirmation) and the overview counts. */
  refresh: () => void;
  link: (view: View, slug?: string | null) => string;
}

const Ctx = createContext<Curate | null>(null);

export function useCurate(): Curate {
  const value = useContext(Ctx);
  if (!value) throw new Error("useCurate outside the curator workspace");
  return value;
}

/** useApi for the curator workspace: a signed-out answer returns to the sign-in form. */
export function useAdminApi<T>(path: string | null): Loadable<T> {
  const { expired } = useCurate();
  const result = useApi<T>(path === null ? null : `${ADMIN}${path}`);
  const signedOut = SIGNED_OUT_CODES.has(errorCode(result.error));
  useEffect(() => {
    if (signedOut) expired();
  }, [signedOut, expired]);
  return result;
}

export function adminCommand(identity: string) {
  return `4eve admin code --as ${identity}`;
}

export function Command({ text }: { text: string }) {
  return (
    <p className="mt-2 flex flex-wrap items-center gap-2">
      <code className="break-all rounded-md bg-sunken px-2 py-1 font-mono text-sm">{text}</code>
      <CopyButton text={text} />
    </p>
  );
}

function SignIn({ onSignedIn, notice }: { onSignedIn: (s: AdminSession) => void; notice: string | null }) {
  const { t, tx } = useI18n();
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = useId();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      onSignedIn(await signIn(code));
    } catch (e) {
      setError(errorCode(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section aria-labelledby={`${id}-title`} className="card mt-6 max-w-2xl p-5">
      <h2 id={`${id}-title`} className="font-serif text-2xl font-semibold">
        {t("curate.signIn.title")}
      </h2>
      {notice && (
        <div className="mt-3">
          <Notice tone="warn" live>
            {notice}
          </Notice>
        </div>
      )}
      <p className="mt-2">{t("curate.signIn.help")}</p>
      <Command text={t("curate.signIn.command")} />
      <form className="mt-4 flex flex-col gap-3" onSubmit={submit}>
        <label htmlFor={`${id}-code`} className="font-semibold">
          {t("curate.code")}
        </label>
        <input
          id={`${id}-code`}
          className="field max-w-sm font-mono tracking-wider"
          value={code}
          onChange={(e) => setCode(e.target.value)}
          autoComplete="one-time-code"
          autoCapitalize="characters"
          spellCheck={false}
          required
          aria-describedby={error ? `${id}-error` : undefined}
        />
        <div>
          <button type="submit" className="btn btn-primary" disabled={busy || code.trim() === ""}>
            {t("curate.signIn.submit")}
          </button>
        </div>
        {error && (
          <p id={`${id}-error`} role="alert" className="font-semibold text-error">
            {tx(`reason.${error}`, t("state.error.title"))}
          </p>
        )}
      </form>
      <p className="mt-4 text-sm text-muted">{t("curate.signIn.limits")}</p>
    </section>
  );
}

function Unavailable({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  const { t } = useI18n();
  const code = errorCode(error);
  if (code === "ADMIN_DISABLED" || code === "ADMIN_LOOPBACK_ONLY") {
    return (
      <div className="mt-6 max-w-2xl">
        <Notice tone="info">
          <p className="font-semibold">{t(code === "ADMIN_DISABLED" ? "curate.disabled.title" : "curate.localOnly.title")}</p>
          <p className="mt-1">{t(code === "ADMIN_DISABLED" ? "curate.disabled" : "curate.localOnly")}</p>
          {code === "ADMIN_DISABLED" && <Command text="4eve serve --admin --root <workspace>" />}
        </Notice>
      </div>
    );
  }
  return <ErrorState error={error} onRetry={onRetry} />;
}

function Sections({ view, slug }: { view: View; slug: string | null }) {
  const { t } = useI18n();
  const { link } = useCurate();
  const label = {
    overview: "curate.view.overview",
    review: "curate.view.review",
    release: "curate.view.release",
    proposals: "curate.view.proposals",
    cases: "curate.view.cases",
    policy: "curate.view.policy",
    keys: "curate.view.keys",
    custody: "curate.view.custody",
    placement: "curate.view.placement",
    export: "curate.view.export",
    restore: "curate.view.restore",
    audit: "curate.view.audit",
  } as const;
  return (
    <nav aria-label={t("curate.sections")} className="mt-4 border-b border-line">
      <ul className="flex flex-wrap gap-1">
        {VIEWS.map((v) => (
          <li key={v}>
            <Link
              href={link(v, slug)}
              aria-current={v === view ? "page" : undefined}
              className={`block rounded-t-md px-3 py-2 font-medium no-underline ${v === view ? "bg-accent-soft text-ink" : "text-ink hover:bg-sunken"}`}
            >
              {t(label[v])}
            </Link>
          </li>
        ))}
      </ul>
    </nav>
  );
}

function CollectionPicker({ view, slug }: { view: View; slug: string | null }) {
  const { t } = useI18n();
  const { overview, link } = useCurate();
  const router = useRouter();
  const id = useId();
  if (!overview || overview.collections.length < 2) return null;
  return (
    <div className="mt-4 flex flex-wrap items-center gap-2">
      <label htmlFor={id} className="font-semibold">
        {t("curate.collection")}
      </label>
      <select id={id} className="field w-auto" value={slug ?? ""} onChange={(e) => router.replace(link(view, e.target.value))}>
        {overview.collections.map((c) => (
          <option key={c.slug} value={c.slug}>
            {c.title}
          </option>
        ))}
      </select>
    </div>
  );
}

function SessionBar({ session, onSignOut }: { session: AdminSession; onSignOut: () => void }) {
  const { t, tx, dateTime, list } = useI18n();
  const [busy, setBusy] = useState(false);
  return (
    <div className="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-line bg-sunken px-4 py-3 text-sm">
      <p>
        <span className="font-semibold">{t("curate.signedInAs", { identity: session.identity })}</span>{" "}
        <span className="text-muted">({list(session.roles.map((r) => tx(`curate.role.${r}`, r)))})</span>
        <br />
        <span className="text-muted">{t("curate.sessionEnds", { time: dateTime(session.idle_expires) })}</span>
      </p>
      <button
        type="button"
        className="btn btn-sm"
        disabled={busy}
        onClick={async () => {
          setBusy(true);
          try {
            await adminSend("DELETE", "/session", session.csrf);
          } catch {
            // Signed out here either way; the node ends an expired session when it next sees it.
          }
          onSignOut();
        }}
      >
        {t("curate.signOut")}
      </button>
    </div>
  );
}

export function CurateView() {
  const { t, locale } = useI18n();
  const params = useSearchParams();
  const pathname = usePathname();
  const requested = params.get("view");
  const view: View = VIEWS.includes(requested as View) ? (requested as View) : "overview";
  const [state, setState] = useState<{ session: AdminSession | null; error: unknown; loading: boolean }>({ session: null, error: null, loading: true });
  const [notice, setNotice] = useState<"curate.expired" | "curate.signedOut" | null>(null);
  const [nonce, setNonce] = useState(0);
  useEffect(() => {
    let alive = true;
    getJSON<AdminSession>(`${ADMIN}/session`).then(
      (session) => alive && setState({ session, error: null, loading: false }),
      (error: unknown) => alive && setState({ session: null, error, loading: false }),
    );
    return () => {
      alive = false;
    };
  }, [nonce]);
  const expired = () => {
    setState({ session: null, error: new ApiError("ADMIN_SESSION_EXPIRED", 401, ""), loading: false });
    setNotice("curate.expired");
  };
  // Reloading keeps the current overview on screen, so views that depend on it stay mounted.
  const overview = useApi<AdminOverview>(state.session ? `${ADMIN}/overview` : null);
  const reloadOverview = overview.reload;
  const refresh = useCallback(() => {
    setNonce((n) => n + 1);
    reloadOverview();
  }, [reloadOverview]);
  const slugParam = params.get("c");
  const fallback = overview.data?.collections.find((c) => c.relation.length > 0)?.slug ?? overview.data?.collections[0]?.slug ?? null;
  const slug = slugParam ?? (COLLECTION_VIEWS.includes(view) ? fallback : null);
  const link = useCallback((v: View, s?: string | null) => href(locale, "curate", { view: v === "overview" ? undefined : v, c: s ?? undefined }), [locale]);
  const signedOut = !state.session && SIGNED_OUT_CODES.has(errorCode(state.error));
  return (
    <div className="max-w-6xl" data-path={pathname}>
      <h1 className="font-serif text-3xl font-semibold">{t("curate.title")}</h1>
      <p className="mt-2 max-w-3xl">{t("curate.intro")}</p>
      {state.loading && <Loading />}
      {signedOut && (
        <SignIn
          notice={notice ? t(notice) : null}
          onSignedIn={(session) => {
            setNotice(null);
            setState({ session, error: null, loading: false });
          }}
        />
      )}
      {!state.loading && !state.session && !signedOut && <Unavailable error={state.error} onRetry={refresh} />}
      {state.session && (
        <Ctx.Provider value={{ session: state.session, overview: overview.data, expired, refresh, link }}>
          <SessionBar
            session={state.session}
            onSignOut={() => {
              setNotice("curate.signedOut");
              setState({ session: null, error: new ApiError("ADMIN_SIGN_IN_REQUIRED", 401, ""), loading: false });
            }}
          />
          <Sections view={view} slug={slug} />
          {COLLECTION_VIEWS.includes(view) && <CollectionPicker view={view} slug={slug} />}
          <div className="mt-6">
            {overview.error && !SIGNED_OUT_CODES.has(errorCode(overview.error)) ? <ErrorState error={overview.error} onRetry={overview.reload} /> : null}
            {view === "overview" && <OverviewView overview={overview.data} loading={overview.loading} />}
            {view === "review" && slug && <ReviewView key={slug} slug={slug} />}
            {view === "release" && slug && <ReleaseView key={slug} slug={slug} />}
            {view === "proposals" && <ProposalsView />}
            {view === "cases" && slug && <CasesView key={slug} slug={slug} />}
            {view === "policy" && slug && <PolicyView key={slug} slug={slug} />}
            {view === "keys" && slug && <KeysView key={slug} slug={slug} />}
            {view === "custody" && (
              <>
                <CustodyView slug={slug} />
                <MediaPanel />
              </>
            )}
            {view === "placement" && <PlacementView />}
            {view === "export" && slug && <ExportView key={slug} slug={slug} />}
            {view === "restore" && <RestoreView />}
            {view === "audit" && <AuditView />}
            {COLLECTION_VIEWS.includes(view) && !slug && !overview.loading && <Notice>{t("curate.overview.empty")}</Notice>}
          </div>
        </Ctx.Provider>
      )}
    </div>
  );
}

/**
 * Confirmation for actions with lasting effects: what will happen and, for critical actions
 * outside the confirmation window, a fresh one-time code. `onSubmit` receives the code, if any.
 */
export function ActionDialog({
  open,
  title,
  consequences,
  critical,
  submitLabel,
  canSubmit = true,
  onSubmit,
  onClose,
  children,
}: {
  open: boolean;
  title: string;
  consequences: string[];
  critical: boolean;
  submitLabel: string;
  canSubmit?: boolean;
  onSubmit: (confirm?: string) => Promise<void>;
  onClose: () => void;
  children?: ReactNode;
}) {
  const { t, tx, dateTime } = useI18n();
  const { session, refresh, expired } = useCurate();
  const [code, setCode] = useState("");
  const [needCode, setNeedCode] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = useId();
  const askCode = critical && (needCode || !recentlyConfirmed(session));
  const close = () => {
    setCode("");
    setError(null);
    setNeedCode(false);
    onClose();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await onSubmit(askCode && code.trim() ? code.trim() : undefined);
      refresh();
      close();
    } catch (e) {
      const c = errorCode(e);
      if (SIGNED_OUT_CODES.has(c)) {
        expired();
        return;
      }
      if (c === "ADMIN_CONFIRMATION_REQUIRED") setNeedCode(true);
      setCode("");
      setError(c);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog open={open} title={title} onClose={close}>
      <form onSubmit={submit} className="flex flex-col gap-4">
        <section aria-labelledby={`${id}-what`}>
          <h3 id={`${id}-what`} className="font-semibold">
            {t("curate.confirm.consequences")}
          </h3>
          <ul className="mt-1 list-disc pl-5">
            {consequences.map((c) => (
              <li key={c}>{c}</li>
            ))}
          </ul>
        </section>
        {children}
        {critical && !askCode && <p className="text-sm text-muted">{t("curate.confirm.recent", { time: dateTime(session.confirmed_until) })}</p>}
        {askCode && (
          <div className="flex flex-col gap-2">
            <p>{t("curate.confirm.needCode")}</p>
            <Command text={adminCommand(session.identity)} />
            <label htmlFor={`${id}-code`} className="font-semibold">
              {t("curate.code")}
            </label>
            <input
              id={`${id}-code`}
              className="field max-w-sm font-mono tracking-wider"
              value={code}
              onChange={(e) => setCode(e.target.value)}
              autoComplete="one-time-code"
              autoCapitalize="characters"
              spellCheck={false}
              required
            />
          </div>
        )}
        {error && (
          <p role="alert" className="font-semibold text-error">
            {tx(`reason.${error}`, t("state.error.title"))} <span className="text-sm font-normal text-muted">({t("state.error.code", { code: error })})</span>
          </p>
        )}
        <div className="flex flex-wrap justify-end gap-2 border-t border-line pt-3">
          <button type="button" className="btn" onClick={close}>
            {t("action.cancel")}
          </button>
          <button type="submit" className="btn btn-primary" disabled={busy || !canSubmit || (askCode && code.trim() === "")}>
            {submitLabel}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
