"use client";

import Link from "next/link";
import { useI18n } from "@/lib/i18n";
import { editionHref } from "@/lib/links";
import type { Contributor, EditionSummary } from "@/lib/types";

export function formatKey(value: string): "format.text" | "format.epub" | "format.pdf" | "format.scan" | "format.other" {
  const v = value.split(";")[0]!.trim().toLowerCase();
  if (v === "text" || v.startsWith("text/")) return "format.text";
  if (v === "epub" || v === "application/epub+zip") return "format.epub";
  if (v === "pdf" || v === "application/pdf") return "format.pdf";
  if (v === "scan" || v.startsWith("image/")) return "format.scan";
  return "format.other";
}

export function useContributors() {
  const { tx, list } = useI18n();
  return (people: Contributor[] | undefined) => list((people ?? []).map((p) => (p.role === "author" ? p.name : `${p.name} (${tx(`role.${p.role}`, p.role)})`)));
}

export function FormatBadges({ formats }: { formats: string[] }) {
  const { t } = useI18n();
  const labels = Array.from(new Set(formats.map((f) => t(formatKey(f)))));
  return (
    <span className="inline-flex flex-wrap gap-1">
      {labels.map((label) => (
        <span key={label} className="badge text-muted">
          {label}
        </span>
      ))}
    </span>
  );
}

export function Availability({ readable }: { readable: boolean }) {
  const { t } = useI18n();
  return readable ? (
    <span className="badge text-ok">
      <span aria-hidden="true">●</span> {t("availability.readable")}
    </span>
  ) : (
    <span className="badge text-muted">
      <span aria-hidden="true">○</span> {t("availability.metadataOnly")}
    </span>
  );
}

export function EditionCard({ catalog, edition, headingLevel = 3 }: { catalog: string; edition: EditionSummary; headingLevel?: 2 | 3 | 4 }) {
  const { locale, partialDate, language } = useI18n();
  const names = useContributors();
  const Heading = `h${headingLevel}` as "h2" | "h3" | "h4";
  return (
    <article className="card flex h-full flex-col gap-2 p-4" lang={undefined}>
      <Heading className="font-serif text-lg font-semibold leading-snug">
        <Link href={editionHref(locale, catalog, edition.id)} lang={edition.language}>
          {edition.title}
        </Link>
      </Heading>
      {edition.contributors && edition.contributors.length > 0 && <p className="text-sm text-muted">{names(edition.contributors)}</p>}
      <p className="text-sm text-muted">
        {partialDate(edition.date)} · {language(edition.language)}
        {edition.edition_statement ? ` · ${edition.edition_statement}` : ""}
      </p>
      <div className="mt-auto flex flex-wrap items-center gap-2 pt-1">
        <FormatBadges formats={edition.formats} />
        <Availability readable={edition.readable} />
      </div>
    </article>
  );
}
