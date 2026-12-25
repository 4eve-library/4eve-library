"use client";

import Link from "next/link";
import { catalogPath } from "@/lib/api";
import { useCatalogs } from "@/lib/catalogs";
import { all } from "@/lib/db";
import { useApi, useLocal } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { href, readHref } from "@/lib/links";
import type { CatalogDetail } from "@/lib/types";
import { EditionCard, formatKey } from "./EditionCard";
import { BrowseLink, SearchForm } from "./SearchForm";
import { ErrorState, Loading, SectionHeading } from "./ui";

function ContinueReading() {
  const { t, locale } = useI18n();
  const { data } = useLocal(async () => (await all("progress")).sort((a, b) => b.updated.localeCompare(a.updated)).slice(0, 4), []);
  return (
    <section aria-labelledby="continue" className="mt-10">
      <SectionHeading id="continue">{t("home.continue")}</SectionHeading>
      {data && data.length > 0 ? (
        <ul className="mt-3 grid gap-3 sm:grid-cols-2">
          {data.map((p) => (
            <li key={p.key} className="card flex items-center justify-between gap-3 p-4">
              <Link href={readHref(locale, p.catalog, p.edition, p.artifact)} className="font-serif font-semibold">
                {p.title}
              </Link>
              <span className="shrink-0 text-sm text-muted">{t("reader.progress", { percent: Math.round(p.percent) })}</span>
            </li>
          ))}
        </ul>
      ) : (
        <p className="mt-2 text-muted">{t("home.continue.empty")}</p>
      )}
    </section>
  );
}

export function HomeView() {
  const { t, locale, date, language } = useI18n();
  const { catalogs, current, select, loading, error, reload } = useCatalogs();
  const detail = useApi<CatalogDetail>(current ? catalogPath(current.slug) : null);
  const d = detail.data;
  return (
    <>
      <section aria-labelledby="home-title" className="mx-auto max-w-3xl py-6 text-center sm:py-10">
        <h1 id="home-title" className="font-serif text-4xl font-semibold tracking-tight sm:text-5xl">
          {t("home.title")}
        </h1>
        <p className="mt-2 text-lg text-muted">{t("app.tagline")}</p>
        <div className="mt-6">
          <SearchForm large />
        </div>
        {d && (
          <p className="mt-3 text-sm text-muted">
            {t("home.counts", { count: d.counts.editions, works: d.counts.works })} · {t("home.scope", { collection: d.title, sequence: d.release.sequence, date: date(d.release.created) })}
          </p>
        )}
      </section>

      {loading && <Loading />}
      {error ? <ErrorState error={error} onRetry={reload} /> : null}
      {!loading && !error && catalogs.length === 0 && <p className="text-muted">{t("state.noCatalog")}</p>}

      {catalogs.length > 1 && (
        <section aria-labelledby="collections" className="mt-6">
          <SectionHeading id="collections">{t("home.browse.collections")}</SectionHeading>
          <ul className="mt-3 flex flex-wrap gap-2">
            {catalogs.map((c) => (
              <li key={c.slug}>
                <button type="button" aria-pressed={c.slug === current?.slug} onClick={() => select(c.slug)} className={`btn btn-sm ${c.slug === current?.slug ? "btn-primary" : ""}`}>
                  {c.title}
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}

      <ContinueReading />

      {detail.error ? <ErrorState error={detail.error} onRetry={detail.reload} /> : null}
      {d?.facets && (
        <section aria-labelledby="browse" className="mt-10">
          <SectionHeading id="browse">{t("home.browse")}</SectionHeading>
          <div className="mt-3 grid gap-6 md:grid-cols-3">
            <div>
              <h3 className="mb-2 font-semibold">{t("home.browse.subjects")}</h3>
              <ul className="flex flex-wrap gap-2">
                {d.facets.subjects.slice(0, 14).map((f) => (
                  <li key={f.value}>
                    <BrowseLink state={{ subjects: [f.value] }}>
                      {f.value} <span className="ms-1 text-muted">{f.count}</span>
                    </BrowseLink>
                  </li>
                ))}
              </ul>
            </div>
            <div>
              <h3 className="mb-2 font-semibold">{t("home.browse.languages")}</h3>
              <ul className="flex flex-wrap gap-2">
                {d.facets.languages.map((f) => (
                  <li key={f.value}>
                    <BrowseLink state={{ languages: [f.value] }}>
                      {language(f.value)} <span className="ms-1 text-muted">{f.count}</span>
                    </BrowseLink>
                  </li>
                ))}
              </ul>
            </div>
            <div>
              <h3 className="mb-2 font-semibold">{t("home.browse.formats")}</h3>
              <ul className="flex flex-wrap gap-2">
                {d.facets.formats.map((f) => (
                  <li key={f.value}>
                    <BrowseLink state={{ formats: [f.value] }}>
                      {t(formatKey(f.value))} <span className="ms-1 text-muted">{f.count}</span>
                    </BrowseLink>
                  </li>
                ))}
              </ul>
            </div>
          </div>
        </section>
      )}

      {d && d.featured.length > 0 && (
        <section aria-labelledby="featured" className="mt-10">
          <SectionHeading id="featured">{t("home.featured")}</SectionHeading>
          <ul className="mt-3 grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
            {d.featured.map((e) => (
              <li key={e.id}>
                <EditionCard catalog={d.slug} edition={e} />
              </li>
            ))}
          </ul>
        </section>
      )}

      {d && d.recent.length > 0 && (
        <section aria-labelledby="recent" className="mt-10">
          <SectionHeading id="recent">{t("home.recent")}</SectionHeading>
          <ul className="mt-3 grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
            {d.recent.map((e) => (
              <li key={e.id}>
                <EditionCard catalog={d.slug} edition={e} />
              </li>
            ))}
          </ul>
          <p className="mt-4">
            <Link href={href(locale, "search")}>{t("nav.search")} →</Link>
          </p>
        </section>
      )}
    </>
  );
}
