"use client";

import { useId, type ReactNode } from "react";
import { useI18n } from "@/lib/i18n";
import type { AdminFinding } from "@/lib/types";
import { Notice } from "../ui";

export const enc = encodeURIComponent;
export const TH = "whitespace-nowrap border-b border-line-strong bg-sunken px-3 py-2 text-left font-semibold";
export const TD = "border-b border-line px-3 py-2 align-top";

/** Exact operational data: a captioned table in a keyboard-scrollable region. */
export function Table({ caption, head, children }: { caption: string; head: string[]; children: ReactNode }) {
  const id = useId();
  return (
    <div role="region" aria-labelledby={id} tabIndex={0} className="mt-3 overflow-x-auto rounded-lg border border-line bg-surface">
      <table className="w-full border-collapse text-sm">
        <caption id={id} className="px-3 py-2 text-left font-semibold">
          {caption}
        </caption>
        <thead>
          <tr>
            {head.map((h) => (
              <th key={h} scope="col" className={TH}>
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>{children}</tbody>
      </table>
    </div>
  );
}

export function Heading({ children, id }: { children: ReactNode; id: string }) {
  return (
    <h2 id={id} className="font-serif text-2xl font-semibold">
      {children}
    </h2>
  );
}

export function Findings({ findings }: { findings: AdminFinding[] }) {
  const { t } = useI18n();
  if (findings.length === 0) return <span className="text-muted">{t("curate.none")}</span>;
  return (
    <ul className="flex flex-col gap-1">
      {findings.map((f, i) => (
        <li key={`${f.code}-${i}`}>
          <code className={f.severity === "error" ? "text-error" : f.severity === "warning" ? "text-warn" : ""}>{f.code}</code>{" "}
          <span className="text-muted">{f.message}</span>
        </li>
      ))}
    </ul>
  );
}

/** Reloadable result message after an action (announced to assistive technology). */
export function Result({ message }: { message: string | null }) {
  if (!message) return null;
  return (
    <div className="mt-3">
      <Notice tone="ok" live>
        {message}
      </Notice>
    </div>
  );
}

/** A refused request explained in the interface language, with its stable code. */
export function ErrorText({ code, id }: { code: string | null; id?: string }) {
  const { t, tx } = useI18n();
  if (!code) return null;
  return (
    <p id={id} role="alert" className="font-semibold text-error">
      {tx(`reason.${code}`, t("state.error.title"))} <span className="text-sm font-normal text-muted">({t("state.error.code", { code })})</span>
    </p>
  );
}
