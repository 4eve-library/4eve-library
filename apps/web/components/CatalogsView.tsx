"use client";

import Link from "next/link";
import { useApi } from "@/lib/hooks";
import { useCatalogs } from "@/lib/catalogs";
import { useI18n } from "@/lib/i18n";
import { href } from "@/lib/links";
import type { CatalogInfo, CatalogTrust } from "@/lib/types";
import { CopyButton, ErrorState, Loading, Notice } from "./ui";

const TH = "whitespace-nowrap border-b border-line-strong bg-sunken px-3 py-2 text-left font-semibold";
const TD = "border-b border-line px-3 py-2 align-top";

/** How the active release authenticated, in words. */
function useMethod() {
  const { t, number } = useI18n();
  return (a: CatalogTrust["authentication"]) => {
    if (!a) return t("catalogs.method.unknown");
    const parts = (a.method ?? "").split("_and_");
    const words = parts.map((m) =>
      m === "signatures"
        ? t("catalogs.method.signatures", { count: a.valid_signers, threshold: number(a.threshold) })
        : m === "delegation"
          ? t("catalogs.method.delegation", { delegate: a.delegate ?? a.delegate_key_id ?? "?" })
          : m === "pinned_digest"
            ? t("catalogs.method.pinned")
            : m,
    );
    return words.join(" ");
  };
}

/** Whether a followed copy can still take newer releases: readers see when it is held back, and why. */
function FollowNotice({ follow }: { follow: NonNullable<CatalogTrust["follow"]> }) {
  const { t, number, dateTime } = useI18n();
  if (follow.state === "following") return <p className="mt-1 text-sm text-muted">{t("catalogs.follow.following", { date: dateTime(follow.last_success ?? follow.since) })}</p>;
  return (
    <div className="mt-3">
      <Notice tone="warn">{t(`catalogs.follow.${follow.state}`, { since: dateTime(follow.since), active: number(follow.active ?? 0) })}</Notice>
    </div>
  );
}

function CatalogCard({ catalog }: { catalog: CatalogInfo }) {
  const { t, tx, number, date, dateTime } = useI18n();
  const method = useMethod();
  const trust = useApi<CatalogTrust>(`/api/v1/catalogs/${encodeURIComponent(catalog.slug)}/trust`);
  const c = trust.data;
  const ok = catalog.verification.outcome === "valid";
  return (
    <li className="card p-5">
      <h2 className="font-serif text-xl font-semibold">{catalog.title}</h2>
      <p className={`mt-1 font-semibold ${ok ? "text-ok" : "text-warn"}`}>
        <span aria-hidden="true">{ok ? "✓ " : "⚠ "}</span>
        {tx(`preserve.outcome.${catalog.verification.outcome}`, catalog.verification.outcome)}
      </p>
      {trust.loading && <Loading />}
      {trust.error ? <ErrorState error={trust.error} onRetry={trust.reload} /> : null}
      {c && (
        <>
          {c.follow && <FollowNotice follow={c.follow} />}
          <dl className="mt-3 grid gap-2 text-sm sm:grid-cols-[14rem_1fr]">
            <dt className="font-semibold text-muted">{t("edition.collection")}</dt>
            <dd>
              <code className="break-all">{c.collection_id}</code>
            </dd>
            <dt className="font-semibold text-muted">{t("preserve.releaseLabel")}</dt>
            <dd>{t("preserve.release", { sequence: number(catalog.release.sequence), date: date(catalog.release.created) })}</dd>
            <dt className="font-semibold text-muted">{t("preserve.checksum")}</dt>
            <dd>
              <code className="break-all">{catalog.release.sha256}</code>
            </dd>
            <dt className="font-semibold text-muted">{t("catalogs.authentication")}</dt>
            <dd>{method(c.authentication)}</dd>
            <dt className="font-semibold text-muted">{t("catalogs.source")}</dt>
            <dd>{t(c.source === "workspace" ? "catalogs.source.workspace" : "catalogs.source.reference")}</dd>
            {c.fingerprint && (
              <>
                <dt className="font-semibold text-muted">{t("catalogs.fingerprint")}</dt>
                <dd className="flex flex-wrap items-center gap-2">
                  <code className="break-all">{c.fingerprint}</code>
                  <CopyButton text={c.fingerprint} />
                </dd>
              </>
            )}
            {c.anchor?.pinned_release && (
              <>
                <dt className="font-semibold text-muted">{t("catalogs.pinned")}</dt>
                <dd>{t("catalogs.pinnedValue", { sequence: number(c.anchor.pinned_release.sequence) })}</dd>
              </>
            )}
            <dt className="font-semibold text-muted">{t("catalogs.succession")}</dt>
            <dd>{c.succession ?? t("catalogs.none")}</dd>
            {c.successor_of && (
              <>
                <dt className="font-semibold text-muted">{t("catalogs.successorOf")}</dt>
                <dd>
                  {t("catalogs.successorOfValue", { sequence: number(c.successor_of.release.sequence) })} <code className="break-all">{c.successor_of.collection_id}</code>
                  <br />
                  {c.successor_of.statement}
                </dd>
              </>
            )}
          </dl>
          {c.anchor && (
            <div role="region" aria-labelledby={`keys-${catalog.slug}`} tabIndex={0} className="mt-4 overflow-x-auto rounded-lg border border-line bg-surface">
              <table className="w-full border-collapse text-sm">
                <caption id={`keys-${catalog.slug}`} className="px-3 py-2 text-left font-semibold">
                  {t("catalogs.keys", { count: c.anchor.keys.length, threshold: c.anchor.threshold })}
                </caption>
                <thead>
                  <tr>
                    <th scope="col" className={TH}>
                      {t("catalogs.col.name")}
                    </th>
                    <th scope="col" className={TH}>
                      {t("catalogs.col.key")}
                    </th>
                    <th scope="col" className={TH}>
                      {t("catalogs.col.status")}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {c.anchor.keys.map((k) => (
                    <tr key={k.key_id}>
                      <th scope="row" className={`${TD} text-left font-semibold`}>
                        {k.name ?? "—"}
                        {k.roles.includes("delegate") && <span className="badge ml-2">{t("catalogs.delegate")}</span>}
                      </th>
                      <td className={TD}>
                        <code className="break-all text-xs">{k.key_id}</code>
                      </td>
                      <td className={TD}>
                        {k.revoked_at
                          ? t("catalogs.key.revoked", { date: dateTime(k.revoked_at) })
                          : k.valid_until
                            ? t("catalogs.key.until", { date: dateTime(k.valid_until) })
                            : t("catalogs.key.current")}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <section aria-labelledby={`policy-${catalog.slug}`} className="mt-4">
            <h3 id={`policy-${catalog.slug}`} className="font-semibold">
              {c.policy ? t("catalogs.policy", { version: number(c.policy.version) }) : t("catalogs.policy.none")}
            </h3>
            {c.policy && (
              <ul className="mt-1 list-disc pl-5 text-sm">
                <li>{t(c.policy.separation_of_duties ? "catalogs.policy.separation" : "catalogs.policy.noSeparation")}</li>
                <li>
                  {t("catalogs.policy.preservation", {
                    class: tx(`curate.class.${c.policy.preservation.class}`, c.policy.preservation.class),
                    copies: number(c.policy.preservation.copies),
                    operators: number(c.policy.preservation.operators),
                    offline: number(c.policy.preservation.offline_copies),
                  })}
                </li>
                <li>{t("catalogs.policy.windows", { online: number(c.policy.preservation.verify_online_days), offline: number(c.policy.preservation.verify_offline_days) })}</li>
              </ul>
            )}
            {c.policy && <p className="mt-1 text-sm text-muted">{t("catalogs.policy.note")}</p>}
          </section>
        </>
      )}
    </li>
  );
}

export function CatalogsView() {
  const { t, locale } = useI18n();
  const { catalogs, loading, error, reload } = useCatalogs();
  return (
    <div className="max-w-4xl">
      <h1 className="font-serif text-3xl font-semibold">{t("catalogs.title")}</h1>
      <p className="mt-2">{t("catalogs.intro")}</p>
      <div className="mt-3">
        <Notice>{t("catalogs.compare")}</Notice>
      </div>
      {loading && <Loading />}
      {error ? <ErrorState error={error} onRetry={reload} /> : null}
      <ul className="mt-6 flex flex-col gap-4">
        {catalogs.map((c) => (
          <CatalogCard key={c.slug} catalog={c} />
        ))}
      </ul>
      <p className="mt-6">
        <Link href={href(locale, "preserve")}>{t("catalogs.preserve")} →</Link>{" "}
        <Link href={href(locale, "about")} className="ml-4">
          {t("preserve.recovery")} →
        </Link>
      </p>
    </div>
  );
}
