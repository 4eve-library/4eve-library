"use client";

import { useEffect, useId, useRef, type ReactNode } from "react";
import { ApiError, errorCode } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useOnline } from "@/lib/hooks";

export function Loading({ label }: { label?: string }) {
  const { t } = useI18n();
  return (
    <p role="status" className="flex items-center gap-2 py-8 text-muted">
      <span aria-hidden="true" className="inline-block h-3 w-3 animate-pulse rounded-full bg-accent" />
      {label ?? t("state.loading")}
    </p>
  );
}

/** Localized error state: never shows raw server text as the main message. */
export function ErrorState({ error, onRetry, notFound }: { error: unknown; onRetry?: () => void; notFound?: ReactNode }) {
  const { t, tx } = useI18n();
  const online = useOnline();
  const code = errorCode(error);
  if (error instanceof ApiError && (error.status === 404 || code === "NOT_FOUND")) {
    return (
      <div role="alert" className="card my-6 p-5">
        <p className="font-semibold">{notFound ?? t("state.notFound")}</p>
      </div>
    );
  }
  const message = code === "NETWORK" ? (online ? t("state.error.network") : t("state.offline")) : tx(`reason.${code}`, t("state.error.title"));
  return (
    <div role="alert" className="my-6 rounded-xl border border-error bg-error-soft p-5 text-ink">
      <p className="font-semibold text-error">{t("state.error.title")}</p>
      <p className="mt-1">{message}</p>
      <p className="mt-1 text-sm text-muted">{t("state.error.code", { code })}</p>
      {onRetry && (
        <button type="button" className="btn btn-sm mt-3" onClick={onRetry}>
          {t("state.retry")}
        </button>
      )}
    </div>
  );
}

export function Notice({ tone = "info", children, live = false }: { tone?: "info" | "ok" | "warn" | "error"; children: ReactNode; live?: boolean }) {
  const styles = {
    info: "border-line bg-sunken text-ink",
    ok: "border-ok bg-ok-soft text-ink",
    warn: "border-warn bg-warn-soft text-ink",
    error: "border-error bg-error-soft text-ink",
  }[tone];
  return (
    <div role={live ? "status" : undefined} className={`rounded-lg border px-4 py-3 ${styles}`}>
      {children}
    </div>
  );
}

/** Modal dialog built on <dialog>; focus returns to the opener on close. */
export function Dialog({ open, title, onClose, children, footer }: { open: boolean; title: string; onClose: () => void; children: ReactNode; footer?: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const { t } = useI18n();
  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    if (!open && dialog.open) dialog.close();
  }, [open]);
  return (
    <dialog
      ref={ref}
      aria-labelledby={titleId}
      onClose={onClose}
      onCancel={onClose}
      className="m-auto w-[min(40rem,calc(100vw-2rem))] rounded-xl border border-line-strong bg-surface p-0 text-ink backdrop:bg-black/50"
    >
      <div className="flex items-start justify-between gap-4 border-b border-line px-5 py-4">
        <h2 id={titleId} className="font-serif text-xl font-semibold">
          {title}
        </h2>
        <button type="button" className="btn btn-sm" onClick={onClose}>
          {t("action.close")}
        </button>
      </div>
      <div className="max-h-[70dvh] overflow-auto px-5 py-4">{children}</div>
      {footer && <div className="flex flex-wrap justify-end gap-2 border-t border-line px-5 py-3">{footer}</div>}
    </dialog>
  );
}

export function CopyButton({ text, label }: { text: string; label?: string }) {
  const { t } = useI18n();
  const status = useRef<HTMLSpanElement>(null);
  return (
    <span className="inline-flex items-center gap-2">
      <button
        type="button"
        className="btn btn-sm"
        onClick={async () => {
          try {
            await navigator.clipboard.writeText(text);
            if (status.current) status.current.textContent = t("action.copied");
          } catch {
            if (status.current) status.current.textContent = "";
          }
        }}
      >
        {label ?? t("action.copy")}
      </button>
      <span ref={status} role="status" className="text-sm text-ok" />
    </span>
  );
}

export function SectionHeading({ id, children, as: Tag = "h2" }: { id?: string; children: ReactNode; as?: "h2" | "h3" }) {
  return (
    <Tag id={id} className={`font-serif font-semibold tracking-tight ${Tag === "h2" ? "text-2xl" : "text-lg"}`}>
      {children}
    </Tag>
  );
}
