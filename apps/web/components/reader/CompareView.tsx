"use client";

import Link from "next/link";
import { useSearchParams } from "next/navigation";
import { useEffect, useState } from "react";
import { ApiError } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { editionHref } from "@/lib/links";
import { loadArtifactBytes, loadEdition } from "@/lib/offline";
import { splitText, type TextBlock } from "@/lib/text";
import type { EditionResponse } from "@/lib/types";
import { ErrorState, Loading, Notice } from "../ui";

interface Side {
  response: EditionResponse;
  blocks: TextBlock[] | null;
}

async function loadSide(catalog: string, id: string, signal: AbortSignal): Promise<Side> {
  const { response } = await loadEdition(catalog, id, signal);
  const text = response.artifacts.find((a) => a.actions.read.allowed && a.media_type.startsWith("text/"));
  if (!text) return { response, blocks: null };
  const { data } = await loadArtifactBytes(catalog, text, signal);
  return { response, blocks: splitText(new TextDecoder().decode(data)) };
}

/** Parallel reading of two editions (for example an original and its translation), aligned by paragraph. */
export function CompareView() {
  const params = useSearchParams();
  const { t, locale, language } = useI18n();
  const catalog = params.get("c") ?? "";
  const a = params.get("a") ?? "";
  const b = params.get("b") ?? "";
  const [sides, setSides] = useState<[Side, Side] | null>(null);
  const [error, setError] = useState<unknown>(null);
  useEffect(() => {
    if (!catalog || !a || !b) return;
    const controller = new AbortController();
    Promise.all([loadSide(catalog, a, controller.signal), loadSide(catalog, b, controller.signal)]).then(
      (s) => setSides(s),
      (e: unknown) => !controller.signal.aborted && setError(e),
    );
    return () => controller.abort();
  }, [catalog, a, b]);
  if (!catalog || !a || !b) return <ErrorState error={new ApiError("NOT_FOUND", 404, "missing")} />;
  if (error) return <ErrorState error={error} />;
  if (!sides) return <Loading />;
  const [left, right] = sides;
  const rows = Math.max(left.blocks?.length ?? 0, right.blocks?.length ?? 0);
  return (
    <div>
      <h1 className="font-serif text-3xl font-semibold">{t("compare.title")}</h1>
      <p className="mt-1 text-muted">{t("compare.intro")}</p>
      <div className="mt-4 grid grid-cols-1 gap-x-8 md:grid-cols-2">
        {[left, right].map((s) => (
          <div key={s.response.edition.id} className="border-b border-line-strong pb-2">
            <h2 className="font-serif text-xl font-semibold" lang={s.response.edition.language}>
              <Link href={editionHref(locale, catalog, s.response.edition.id)}>{s.response.edition.title}</Link>
            </h2>
            <p className="text-sm text-muted">
              {language(s.response.edition.language)}
              {s.response.edition.edition_statement ? ` · ${s.response.edition.edition_statement}` : ""}
            </p>
            {!s.blocks && (
              <div className="mt-2">
                <Notice tone="warn">{t("reader.noReadable")}</Notice>
              </div>
            )}
          </div>
        ))}
      </div>
      <ol className="mt-2">
        {Array.from({ length: rows }, (_, i) => (
          <li key={i} className="grid grid-cols-1 gap-x-8 border-b border-line py-3 md:grid-cols-2">
            {[left, right].map((s) => (
              <div key={s.response.edition.id} lang={s.response.edition.language} className="whitespace-pre-line font-serif">
                {s.blocks?.[i] ? s.blocks[i]!.kind === "paragraph" ? s.blocks[i]!.text : <strong>{s.blocks[i]!.text}</strong> : <span className="text-muted">—</span>}
              </div>
            ))}
          </li>
        ))}
      </ol>
    </div>
  );
}
