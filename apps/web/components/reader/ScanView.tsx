"use client";

import Link from "next/link";
import { Fragment, useMemo, useState } from "react";
import type { OcrLayer } from "@4eve/contracts";
import { diffTexts, type TextDiff } from "@/lib/diff";
import { useI18n } from "@/lib/i18n";
import { readHref } from "@/lib/links";
import { loadArtifactBytes } from "@/lib/offline";
import { meanConfidence, OCR_LAYER_MEDIA_TYPE, parseOcrLayer, UNCERTAIN_BELOW, uncertainWords } from "@/lib/ocr";
import { derivedFrom, isText, readingOrder, supersededTexts, type Derived } from "@/lib/texts";
import type { ArtifactView, EditionResponse } from "@/lib/types";
import { Notice } from "../ui";

export interface ScanData {
  image: string;
  /** Files made from the scan (OCR, word layers, transcriptions, corrections), each after its source. */
  derived: Derived[];
  /** Verified text of each readable text file, by artifact id. */
  texts: Map<string, string>;
  layer: { artifact: ArtifactView; layer: OcrLayer } | null;
}

/** The scan with everything made from it that this reader may read, each file checked against its checksum. */
export async function loadScan(catalog: string, response: EditionResponse, scan: ArtifactView, image: string, signal: AbortSignal): Promise<ScanData> {
  const derived = derivedFrom(response.artifacts, scan.id);
  const texts = new Map<string, string>();
  let layer: ScanData["layer"] = null;
  for (const { artifact } of derived) {
    if (!artifact.actions.read.allowed) continue;
    if (isText(artifact)) {
      texts.set(artifact.id, new TextDecoder("utf-8").decode((await loadArtifactBytes(catalog, artifact, signal)).data));
    } else if (artifact.media_type === OCR_LAYER_MEDIA_TYPE && !layer) {
      const parsed = parseOcrLayer((await loadArtifactBytes(catalog, artifact, signal)).data);
      if (parsed) layer = { artifact, layer: parsed };
    }
  }
  return { image, derived, texts, layer };
}

function Provenance({ artifact }: { artifact: ArtifactView }) {
  const { t, dateTime } = useI18n();
  const made = artifact.transformation;
  if (!made) return null;
  return (
    <p className="text-sm text-muted">
      {t("file.madeWith", { tool: `${made.tool} ${made.tool_version}` })}
      {made.reviewer ? ` · ${t("file.checkedBy", { name: made.reviewer })}` : ""}
      {made.performed ? ` · ${dateTime(made.performed)}` : ""}
    </p>
  );
}

function DiffBody({ diff }: { diff: TextDiff }) {
  const { t } = useI18n();
  return (
    <>
      {diff.pages.map((page, p) => (
        <Fragment key={page.page}>
          {p > 0 && <hr className="my-3 border-line" />}
          {page.segments.map((s, i) => {
            const before = i === 0 ? "" : s.before || " ";
            if (s.kind === "same")
              return (
                <Fragment key={i}>
                  {before}
                  {s.text}
                </Fragment>
              );
            const Tag = s.kind === "removed" ? "del" : "ins";
            return (
              <Fragment key={i}>
                {before}
                <Tag className={s.kind === "removed" ? "rounded-sm bg-error-soft px-0.5 text-ink line-through" : "rounded-sm bg-ok-soft px-0.5 text-ink underline"}>
                  <span className="sr-only">{t(s.kind === "removed" ? "reader.diff.removed" : "reader.diff.added")} </span>
                  {s.text}
                </Tag>
              </Fragment>
            );
          })}
        </Fragment>
      ))}
    </>
  );
}

/** A page scan beside its machine OCR and checked transcription, with word positions, uncertain words, differences and correction history. */
export function ScanView({ catalog, response, artifact, scan }: { catalog: string; response: EditionResponse; artifact: ArtifactView; scan: ScanData }) {
  const { t, tx, locale, number } = useI18n();
  const lang = response.edition.language;
  const [zoom, setZoom] = useState(100);
  const [showWords, setShowWords] = useState(false);
  const [showDiff, setShowDiff] = useState(true);
  const superseded = useMemo(() => supersededTexts(response.artifacts), [response.artifacts]);
  const ordered = readingOrder(scan.derived.map((d) => d.artifact).filter((a) => scan.texts.has(a.id)));
  const primary = ordered.find((a) => a.role !== "ocr" && !superseded.has(a.id));
  const ocr = ordered.find((a) => a.role === "ocr");
  const diff = useMemo(
    () => (primary && ocr && showDiff ? diffTexts(scan.texts.get(ocr.id) ?? "", scan.texts.get(primary.id) ?? "") : null),
    [primary, ocr, showDiff, scan.texts],
  );
  const layer = scan.layer?.layer;
  const page = layer?.pages[0];
  const uncertain = layer ? uncertainWords(layer) : [];
  const mean = layer ? meanConfidence(layer) : null;
  const columns = [primary, ocr].filter(Boolean).length;
  const heading = (a: ArtifactView) => a.label ?? (a.role === "ocr" ? t("reader.scan.ocr") : t("reader.scan.transcription"));
  return (
    <div>
      <Notice tone="warn">{t("reader.scanNotice")}</Notice>
      <div className={`mt-4 grid gap-6 ${columns === 2 ? "lg:grid-cols-2 xl:grid-cols-3" : columns === 1 ? "lg:grid-cols-2" : ""}`}>
        <figure className="min-w-0">
          <figcaption className="mb-2 font-semibold">
            {t("reader.scan.image")} · {tx(`textAccess.${artifact.text_access ?? "image-only"}`, artifact.text_access ?? "")}
          </figcaption>
          <div className="no-print mb-2 flex flex-wrap items-center gap-2">
            <button type="button" className="btn btn-sm" onClick={() => setZoom((z) => Math.max(50, z - 25))}>
              {t("reader.zoomOut")}
            </button>
            <span className="text-sm text-muted">{zoom}%</span>
            <button type="button" className="btn btn-sm" onClick={() => setZoom((z) => Math.min(400, z + 25))}>
              {t("reader.zoomIn")}
            </button>
            {page && (
              <button type="button" className="btn btn-sm" aria-pressed={showWords} onClick={() => setShowWords((s) => !s)}>
                {t("reader.scan.showWords")}
              </button>
            )}
          </div>
          <div className="overflow-auto rounded-lg border border-line bg-white">
            <div className="relative" style={{ width: `${zoom}%` }}>
              {/* eslint-disable-next-line @next/next/no-img-element */}
              <img src={scan.image} alt={t("reader.scan.alt", { page: 1, title: response.edition.title })} className="block w-full max-w-none" />
              {showWords && page && (
                <div aria-hidden="true" className="absolute inset-0" data-testid="ocr-words">
                  {page.lines.flatMap((line, l) =>
                    line.words.map((word, w) => {
                      const [x0 = 0, y0 = 0, x1 = 0, y1 = 0] = word.bbox;
                      const low = word.confidence !== undefined && word.confidence < UNCERTAIN_BELOW;
                      return (
                        <span
                          key={`${l}-${w}`}
                          title={word.confidence !== undefined ? `${word.text} · ${t("reader.scan.confidence", { value: word.confidence })}` : word.text}
                          className={`absolute rounded-sm ${low ? "border-2 border-warn bg-warn-soft/40" : "border border-accent/60"}`}
                          style={{ left: `${(x0 / page.width) * 100}%`, top: `${(y0 / page.height) * 100}%`, width: `${((x1 - x0) / page.width) * 100}%`, height: `${((y1 - y0) / page.height) * 100}%` }}
                        />
                      );
                    }),
                  )}
                </div>
              )}
            </div>
          </div>
          {layer && scan.layer && (
            <div className="mt-3 text-sm">
              <p className="text-muted">
                {t("reader.scan.layer", { engine: `${layer.engine.name} ${layer.engine.version}` })}
                {mean !== null ? ` ${t("reader.scan.mean", { value: mean })}` : ""}
              </p>
              {uncertain.length ? (
                <>
                  <h2 className="mt-2 font-semibold">{t("reader.scan.uncertain", { value: UNCERTAIN_BELOW })}</h2>
                  <ul className="mt-1 flex flex-wrap gap-2">
                    {uncertain.map((w, i) => (
                      <li key={i} className="rounded border border-warn bg-warn-soft px-2 py-0.5">
                        <span lang={lang}>{w.text}</span> · {t("reader.scan.confidence", { value: w.confidence })}
                      </li>
                    ))}
                  </ul>
                </>
              ) : (
                <p className="mt-1">{t("reader.scan.noUncertain", { value: UNCERTAIN_BELOW })}</p>
              )}
            </div>
          )}
        </figure>
        {primary && (
          <section aria-labelledby={`h-${primary.id}`} className="min-w-0">
            <h2 id={`h-${primary.id}`} className="mb-1 font-semibold">
              {heading(primary)}
            </h2>
            <Provenance artifact={primary} />
            {primary.quality?.note && <p className="mb-2 text-sm text-muted">{primary.quality.note}</p>}
            {ocr && (
              <label className="no-print my-2 flex items-center gap-2 text-sm">
                <input type="checkbox" checked={showDiff} onChange={(e) => setShowDiff(e.target.checked)} />
                {t("reader.diff.toggle")}
              </label>
            )}
            {diff && (
              <p className="mb-2 text-sm" role="status">
                {t("reader.diff.summary", { count: diff.changes, unchanged: number(diff.unchanged), words: number(diff.wordsA) })}
              </p>
            )}
            <div lang={lang} className="whitespace-pre-line rounded-lg border border-line bg-surface p-4 font-serif" data-testid="current-text">
              {diff ? <DiffBody diff={diff} /> : scan.texts.get(primary.id)}
            </div>
          </section>
        )}
        {ocr && (
          <section aria-labelledby={`h-${ocr.id}`} className="min-w-0">
            <h2 id={`h-${ocr.id}`} className="mb-1 font-semibold">
              {t("reader.scan.ocr")}
              {ocr.quality?.score_permille != null ? ` · ${t("quality.permille", { value: ocr.quality.score_permille })}` : ""}
            </h2>
            <Provenance artifact={ocr} />
            {ocr.quality?.note && <p className="mb-2 text-sm text-muted">{ocr.quality.note}</p>}
            <div lang={lang} className="whitespace-pre-line rounded-lg border border-dashed border-warn bg-warn-soft p-4 font-serif">
              {scan.texts.get(ocr.id)}
            </div>
          </section>
        )}
      </div>
      {scan.derived.length > 0 && (
        <details className="mt-6 rounded-lg border border-line p-4">
          <summary className="cursor-pointer font-semibold">{t("reader.history", { count: scan.derived.length })}</summary>
          <p className="mt-2 text-sm text-muted">{t("reader.history.intro")}</p>
          <ol className="mt-3 space-y-3">
            {scan.derived.map(({ artifact: a, depth }) => (
              <li key={a.id} style={{ marginInlineStart: `${(depth - 1) * 1.5}rem` }} className="border-s-2 border-line ps-3">
                <p className="font-semibold">{a.label ?? tx(`fileRole.${a.role}`, a.role)}</p>
                <Provenance artifact={a} />
                {a.quality?.note && <p className="text-sm">{a.quality.note}</p>}
                <p className="text-sm">
                  {a.id === primary?.id
                    ? t("reader.history.current")
                    : superseded.has(a.id)
                      ? t("reader.history.superseded")
                      : a.media_type === OCR_LAYER_MEDIA_TYPE
                        ? t("reader.history.layer")
                        : null}
                  {isText(a) && a.actions.read.allowed && (
                    <>
                      {" "}
                      <Link className="underline" href={readHref(locale, catalog, response.edition.id, a.id)}>
                        {t("reader.history.read")}
                      </Link>
                    </>
                  )}
                </p>
              </li>
            ))}
          </ol>
        </details>
      )}
    </div>
  );
}
