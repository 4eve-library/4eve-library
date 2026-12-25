"use client";

import Link from "next/link";
import { LOCALES, LOCALE_NAMES } from "@4eve/i18n/format";
import { useCatalogs } from "@/lib/catalogs";
import { useApi } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { href, switchLocalePath } from "@/lib/links";
import { applyMotion, applyTheme, PREF_KEYS, THEMES, usePref, writePref, type Theme } from "@/lib/prefs";
import type { Health } from "@/lib/types";
import { ErrorState, Loading } from "./ui";

export function SettingsView() {
  const { t, locale } = useI18n();
  const theme = usePref(PREF_KEYS.theme, "system") as Theme;
  const motion = usePref(PREF_KEYS.motion, "") === "reduce";
  const themeLabel = { system: "theme.system", light: "theme.light", dark: "theme.dark", sepia: "theme.sepia", contrast: "theme.contrast" } as const;
  return (
    <div className="max-w-3xl">
      <h1 className="font-serif text-3xl font-semibold">{t("settings.title")}</h1>
      <fieldset className="card mt-6 p-5">
        <legend className="px-1 font-serif text-xl font-semibold">{t("lang.label")}</legend>
        <p className="mb-3 text-sm text-muted">{t("settings.language.help")}</p>
        <div className="flex flex-col gap-2">
          {LOCALES.map((l) => (
            <label key={l} className="flex min-h-9 items-center gap-2" lang={l}>
              <input
                type="radio"
                name="language"
                checked={locale === l}
                onChange={() => {
                  writePref(PREF_KEYS.locale, l);
                  window.location.assign(switchLocalePath(window.location.pathname, window.location.search, l));
                }}
              />
              {LOCALE_NAMES[l]}
            </label>
          ))}
        </div>
      </fieldset>
      <fieldset className="card mt-6 p-5">
        <legend className="px-1 font-serif text-xl font-semibold">{t("theme.label")}</legend>
        <div className="flex flex-col gap-2">
          {THEMES.map((th) => (
            <label key={th} className="flex min-h-9 items-center gap-2">
              <input type="radio" name="theme" checked={theme === th} onChange={() => applyTheme(th)} />
              {t(themeLabel[th])}
            </label>
          ))}
        </div>
      </fieldset>
      <fieldset className="card mt-6 p-5">
        <legend className="px-1 font-serif text-xl font-semibold">{t("settings.motion")}</legend>
        <label className="flex min-h-9 items-center gap-2">
          <input type="checkbox" checked={motion} onChange={(e) => applyMotion(e.target.checked)} />
          {t("settings.motion")}
        </label>
      </fieldset>
      <section aria-labelledby="privacy" className="card mt-6 p-5">
        <h2 id="privacy" className="font-serif text-xl font-semibold">
          {t("settings.privacy")}
        </h2>
        <p className="mt-2">{t("settings.privacy.text")}</p>
        <p className="mt-3">
          <Link href={href(locale, "library")}>{t("settings.manageData")}</Link>
        </p>
        <button type="button" className="btn btn-sm mt-3" onClick={() => writePref(PREF_KEYS.catalog, null)}>
          {t("settings.resetCatalog")}
        </button>
      </section>
    </div>
  );
}

export function PreserveView() {
  const { t, locale, date, dateTime, number } = useI18n();
  const { catalogs, loading, error, reload } = useCatalogs();
  const outcome = { valid: "preserve.outcome.valid", incomplete: "preserve.outcome.incomplete", partial: "preserve.outcome.partial", invalid: "preserve.outcome.invalid" } as const;
  return (
    <div className="max-w-4xl">
      <h1 className="font-serif text-3xl font-semibold">{t("preserve.title")}</h1>
      <p className="mt-2">{t("preserve.intro")}</p>
      {loading && <Loading />}
      {error ? <ErrorState error={error} onRetry={reload} /> : null}
      <ul className="mt-6 flex flex-col gap-4">
        {catalogs.map((c) => {
          const key = outcome[c.verification.outcome as keyof typeof outcome];
          const ok = c.verification.outcome === "valid";
          return (
            <li key={c.slug} className="card p-5">
              <h2 className="font-serif text-xl font-semibold">{c.title}</h2>
              <p className={`mt-1 font-semibold ${ok ? "text-ok" : "text-warn"}`}>
                <span aria-hidden="true">{ok ? "✓ " : "⚠ "}</span>
                {key ? t(key) : c.verification.outcome}
              </p>
              <dl className="mt-3 grid gap-2 text-sm sm:grid-cols-[12rem_1fr]">
                <dt className="font-semibold text-muted">{t("edition.collection")}</dt>
                <dd>
                  <code className="break-all">{c.id}</code>
                </dd>
                <dt className="font-semibold text-muted">{t("preserve.releaseLabel")}</dt>
                <dd>{t("preserve.release", { sequence: number(c.release.sequence), date: date(c.release.created) })}</dd>
                <dt className="font-semibold text-muted">{t("preserve.checksum")}</dt>
                <dd>
                  <code className="break-all">{c.release.sha256}</code>
                </dd>
                <dt className="font-semibold text-muted">{t("preserve.checkedAt")}</dt>
                <dd>{c.verification.checked_at ? dateTime(c.verification.checked_at) : "—"}</dd>
                <dt className="font-semibold text-muted">{t("preserve.method")}</dt>
                <dd>{t("preserve.methodText")}</dd>
              </dl>
            </li>
          );
        })}
      </ul>
      <CustodyPanel />
      <section aria-labelledby="states" className="mt-8">
        <h2 id="states" className="font-serif text-2xl font-semibold">
          {t("preserve.states")}
        </h2>
        <ul className="mt-3 flex flex-col gap-2">
          <li>{t("preserve.state.verified")}</li>
          <li>{t("preserve.state.unknown")}</li>
          <li>{t("preserve.state.lost")}</li>
        </ul>
        <p className="mt-3 text-sm text-muted">{t("preserve.operator")}</p>
        <p className="mt-3 flex flex-wrap gap-4">
          <Link href={href(locale, "catalogs")}>{t("preserve.catalogs")} →</Link>
          <Link href={href(locale, "about")}>{t("preserve.recovery")} →</Link>
        </p>
      </section>
    </div>
  );
}

/** Aggregate custody metrics published by the node: verification age and repair backlog. */
function CustodyPanel() {
  const { t, dateTime, bytes } = useI18n();
  const { data } = useApi<Health>("/api/v1/health");
  if (!data) return null;
  const c = data.custody;
  const when = (iso: string | null) => (iso ? dateTime(iso) : t("preserve.custody.never"));
  const attention = c ? c.damaged > 0 : false;
  return (
    <section aria-labelledby="custody" className="card mt-6 p-5">
      <h2 id="custody" className="font-serif text-xl font-semibold">
        {t("preserve.custody.title")}
      </h2>
      <p className="mt-1 text-sm">{t("preserve.custody.intro")}</p>
      {!c ? (
        <p className="mt-3">{t("preserve.custody.none")}</p>
      ) : (
        <>
          <p className={`mt-3 font-semibold ${attention ? "text-warn" : "text-ok"}`} data-testid="custody-summary">
            <span aria-hidden="true">{attention ? "⚠ " : "✓ "}</span>
            {attention ? t("preserve.custody.attention") : t("preserve.custody.healthy")}
          </p>
          <dl className="mt-3 grid gap-2 text-sm sm:grid-cols-[12rem_1fr]">
            <dt className="font-semibold text-muted">{t("preserve.custody.copies")}</dt>
            <dd>{t("preserve.custody.copiesValue", { count: c.objects, size: bytes(c.bytes) })}</dd>
            <dt className="font-semibold text-muted">{t("preserve.custody.oldest")}</dt>
            <dd>{when(c.oldest_verified)}</dd>
            <dt className="font-semibold text-muted">{t("preserve.custody.newest")}</dt>
            <dd>{when(c.newest_verified)}</dd>
            <dt className="font-semibold text-muted">{t("preserve.custody.due")}</dt>
            <dd>{t("preserve.custody.dueValue", { count: c.due, days: c.max_age_days })}</dd>
            <dt className="font-semibold text-muted">{t("preserve.custody.damaged")}</dt>
            <dd>{t("preserve.custody.damagedValue", { count: c.damaged })}</dd>
            <dt className="font-semibold text-muted">{t("preserve.custody.quarantined")}</dt>
            <dd>{t("preserve.custody.quarantinedValue", { count: c.quarantined })}</dd>
            <dt className="font-semibold text-muted">{t("preserve.custody.lastScrub")}</dt>
            <dd>{when(c.last_scrub)}</dd>
            <dt className="font-semibold text-muted">{t("preserve.custody.lastRepair")}</dt>
            <dd>{when(c.last_repair)}</dd>
            {c.offline && (
              <>
                <dt className="font-semibold text-muted">{t("preserve.offline")}</dt>
                <dd data-testid="offline-summary">
                  {t("preserve.offline.value", { count: c.offline.copies })}{" "}
                  {t("preserve.offline.states", {
                    current: c.offline.current,
                    overdue: c.offline.overdue,
                    unknown: c.offline.unknown,
                    damaged: c.offline.damaged,
                    lost: c.offline.lost,
                  })}
                  {c.offline.next_due && (
                    <>
                      <br />
                      {t("preserve.offline.nextDue", { date: dateTime(c.offline.next_due) })}
                    </>
                  )}
                </dd>
              </>
            )}
          </dl>
          <RiskGroups custody={c} placement={data.placement} />
        </>
      )}
    </section>
  );
}

/**
 * Failure risks grouped by what the copies share. Everything this node counts shares one
 * administration, so independence is stated as unproven rather than assumed.
 */
function RiskGroups({ custody: c, placement: p }: { custody: NonNullable<Health["custody"]>; placement: Health["placement"] }) {
  const { t } = useI18n();
  const present = (risks: (string | false)[]) => risks.filter((r): r is string => r !== false);
  const overdue = Math.max(0, c.due - c.never_verified);
  const node = present([
    c.never_verified > 0 && t("preserve.risks.neverRead", { count: c.never_verified }),
    overdue > 0 && t("preserve.risks.overdue", { count: overdue, days: c.max_age_days }),
    c.damaged > 0 && t("preserve.risks.damaged", { count: c.damaged }),
  ]);
  const o = c.offline;
  const offline =
    !o || o.copies === 0
      ? [t("preserve.risks.noOffline")]
      : present([
          o.overdue > 0 && t("preserve.risks.offlineOverdue", { count: o.overdue }),
          o.unknown > 0 && t("preserve.risks.offlineUnknown", { count: o.unknown }),
          o.damaged > 0 && t("preserve.risks.offlineDamaged", { count: o.damaged }),
          o.lost > 0 && t("preserve.risks.offlineLost", { count: o.lost }),
        ]);
  const targets = p
    ? present([
        p.critical > 0 && t("preserve.risks.targetsCritical", { count: p.critical }),
        p.last_verified_copy > 0 && t("preserve.risks.targetsLast", { count: p.last_verified_copy }),
        p.unknown > 0 && t("preserve.risks.targetsUnknown", { count: p.unknown }),
        p.below_target > 0 && t("preserve.risks.targetsBelow", { count: p.below_target }),
      ])
    : [];
  const group = (title: string, risks: string[]) => (
    <li>
      <span className="font-semibold">{title}</span>
      {risks.length > 0 ? (
        <ul className="mt-1 flex flex-col gap-1">
          {risks.map((r) => (
            <li key={r}>
              <span aria-hidden="true">⚠ </span>
              {r}
            </li>
          ))}
        </ul>
      ) : (
        <p className="mt-1 text-muted">{t("preserve.risks.none")}</p>
      )}
    </li>
  );
  return (
    <section aria-labelledby="risks" className="mt-5">
      <h3 id="risks" className="text-lg font-semibold">
        {t("preserve.risks.title")}
      </h3>
      <p className="mt-1 text-sm">{t("preserve.risks.intro")}</p>
      <ul className="mt-2 flex flex-col gap-3 text-sm">
        {group(t("preserve.risks.node"), node)}
        {group(t("preserve.risks.offline"), offline)}
        {p && p.collections > 0 && (
          <li data-testid="copy-targets">
            <span className="font-semibold">{t("preserve.risks.targets")}</span>
            {targets.length > 0 ? (
              <ul className="mt-1 flex flex-col gap-1">
                {targets.map((r) => (
                  <li key={r}>
                    <span aria-hidden="true">⚠ </span>
                    {r}
                  </li>
                ))}
              </ul>
            ) : (
              <p className="mt-1 text-muted">{t("preserve.risks.targetsMet")}</p>
            )}
            {p.peers > 0 && <p className="mt-1">{t("preserve.risks.peers", { count: p.peers })}</p>}
          </li>
        )}
        {(!p || p.peers === 0) && (
          <li>
            <span className="font-semibold">{t("preserve.risks.administration")}</span>
            <p className="mt-1">{t("preserve.risks.administrationText")}</p>
          </li>
        )}
      </ul>
    </section>
  );
}

export function PrintButton() {
  const { t } = useI18n();
  return (
    <button type="button" className="btn no-print" onClick={() => window.print()}>
      {t("about.print")}
    </button>
  );
}
