"use client";

import Link from "next/link";
import { useSearchParams } from "next/navigation";
import { useEffect, useState } from "react";
import { ApiError, catalogPath } from "@/lib/api";
import { useApi } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { editionHref } from "@/lib/links";
import { loadEdition, type LoadedEdition } from "@/lib/offline";
import type { WorkResponse } from "@/lib/types";
import { Availability, FormatBadges, useContributors } from "./EditionCard";
import { EditionDetails } from "./EditionDetails";
import { ErrorState, Loading } from "./ui";

export function EditionView() {
  const params = useSearchParams();
  const catalog = params.get("c") ?? "";
  const id = params.get("id") ?? "";
  const [nonce, setNonce] = useState(0);
  const key = `${catalog}/${id}/${nonce}`;
  // Results are keyed by request so a stale result is never shown for a new request.
  const [state, setState] = useState<{ key: string; loaded: LoadedEdition | null; error: unknown }>({ key: "", loaded: null, error: null });
  useEffect(() => {
    if (!catalog || !id) return;
    const controller = new AbortController();
    loadEdition(catalog, id, controller.signal).then(
      (loaded) => setState({ key, loaded, error: null }),
      (error: unknown) => !controller.signal.aborted && setState({ key, loaded: null, error }),
    );
    return () => controller.abort();
  }, [catalog, id, key]);
  if (!catalog || !id) return <ErrorState error={new ApiError("NOT_FOUND", 404, "missing parameters")} />;
  if (state.key !== key) return <Loading />;
  if (state.error || !state.loaded) return <ErrorState error={state.error} onRetry={() => setNonce((n) => n + 1)} />;
  return <EditionDetails catalog={catalog} loaded={state.loaded} />;
}

export function WorkView() {
  const params = useSearchParams();
  const { t, locale, language, partialDate } = useI18n();
  const names = useContributors();
  const catalog = params.get("c") ?? "";
  const id = params.get("id") ?? "";
  const { data, error, loading, reload } = useApi<WorkResponse>(catalog && id ? catalogPath(catalog, `/works/${encodeURIComponent(id)}`) : null);
  useEffect(() => {
    if (data) document.title = `${data.work.titles[0]?.value ?? ""} · ${t("app.name")}`;
  }, [data, t]);
  if (loading) return <Loading />;
  if (error || !data) return <ErrorState error={error} onRetry={reload} />;
  const { work, editions } = data;
  return (
    <article>
      <p className="text-sm text-muted">{t("edition.work")}</p>
      <h1 className="font-serif text-3xl font-semibold sm:text-4xl">{work.titles[0]?.value}</h1>
      {work.titles.length > 1 && (
        <p className="mt-1 text-muted">
          {work.titles.slice(1).map((ti, i) => (
            <span key={i} lang={ti.lang ?? undefined}>
              {i > 0 ? " · " : ""}
              {ti.value}
            </span>
          ))}
        </p>
      )}
      {work.contributors && work.contributors.length > 0 && <p className="mt-2 text-lg">{t("edition.by", { names: names(work.contributors) })}</p>}
      {work.summary && <p className="mt-3 max-w-3xl">{work.summary}</p>}
      {work.subjects && work.subjects.length > 0 && <p className="mt-2 text-sm text-muted">{work.subjects.map((s) => s.value).join(" · ")}</p>}
      <h2 className="mt-8 font-serif text-2xl font-semibold">{t("search.editions", { count: editions.length })}</h2>
      <div className="mt-3 overflow-x-auto">
        <table className="w-full min-w-[36rem] border-collapse text-left">
          <caption className="visually-hidden">{t("work.compare")}</caption>
          <thead>
            <tr className="border-b border-line-strong">
              <th scope="col" className="py-2 pe-4">
                {t("edition.statement")}
              </th>
              <th scope="col" className="py-2 pe-4">
                {t("edition.language")}
              </th>
              <th scope="col" className="py-2 pe-4">
                {t("edition.date")}
              </th>
              <th scope="col" className="py-2 pe-4">
                {t("file.format")}
              </th>
              <th scope="col" className="py-2">
                {t("work.availability")}
              </th>
            </tr>
          </thead>
          <tbody>
            {editions.map((e) => (
              <tr key={e.id} className="border-b border-line align-top">
                <th scope="row" className="py-3 pe-4 font-normal">
                  <Link href={editionHref(locale, catalog, e.id)} className="font-serif font-semibold" lang={e.language}>
                    {e.title}
                  </Link>
                  {e.edition_statement && <span className="block text-sm text-muted">{e.edition_statement}</span>}
                </th>
                <td className="py-3 pe-4">{language(e.language)}</td>
                <td className="py-3 pe-4">{partialDate(e.date)}</td>
                <td className="py-3 pe-4">
                  <FormatBadges formats={e.formats} />
                </td>
                <td className="py-3">
                  <Availability readable={e.readable} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </article>
  );
}
