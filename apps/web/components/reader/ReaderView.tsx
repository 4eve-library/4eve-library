"use client";

import Link from "next/link";
import { useSearchParams } from "next/navigation";
import { useEffect, useMemo, useState } from "react";
import type { PDFDocumentProxy } from "pdfjs-dist";
import { ApiError } from "@/lib/api";
import { parseEpub } from "@/lib/epub";
import { useI18n } from "@/lib/i18n";
import { editionHref, readHref } from "@/lib/links";
import { loadArtifactBytes, loadEdition, type LoadedEdition } from "@/lib/offline";
import { OCR_LAYER_MEDIA_TYPE } from "@/lib/ocr";
import { isText, readingOrder, supersededTexts } from "@/lib/texts";
import type { ArtifactView, EditionResponse } from "@/lib/types";
import { useReason } from "../EditionDetails";
import { ErrorState, Loading, Notice } from "../ui";
import { Frame, type Source } from "./Frame";
import { EpubBody, epubSource, openPdf, PdfBody, pdfSource, prepareEpub, TextBody, textSource, type PreparedChapter } from "./Renderers";
import { loadScan, ScanView, type ScanData } from "./ScanView";

type Loaded =
  | { kind: "text"; source: Source; blocks: ReturnType<typeof textSource>["blocks"] }
  | { kind: "epub"; source: Source; chapters: PreparedChapter[]; urls: string[] }
  | { kind: "pdf"; source: Source; doc: PDFDocumentProxy; pdfjs: typeof import("pdfjs-dist"); tagged: boolean }
  | { kind: "scan"; scan: ScanData };

function pickArtifact(response: EditionResponse, requested: string | null): ArtifactView | undefined {
  const arts = response.artifacts;
  if (requested) {
    const found = arts.find((a) => a.id === requested);
    // A word layer is shown over the scan it was made from.
    if (found?.media_type === OCR_LAYER_MEDIA_TYPE && found.derived_from) return arts.find((a) => a.id === found.derived_from) ?? found;
    return found;
  }
  const picked = response.actions.read;
  if (picked.allowed && "artifact" in picked) return arts.find((a) => a.id === picked.artifact);
  // Originals first: a scan opens beside its OCR and transcription rather than as plain text.
  const ordered = [...arts].sort((a, b) => Number(!!a.derived_from) - Number(!!b.derived_from));
  return ordered.find((a) => a.actions.read.allowed) ?? ordered[0];
}

async function load(catalog: string, response: EditionResponse, artifact: ArtifactView, signal: AbortSignal): Promise<{ loaded: Loaded; fromOffline: boolean }> {
  const { data, fromOffline } = await loadArtifactBytes(catalog, artifact, signal);
  const lang = response.edition.language;
  const type = artifact.media_type.split(";")[0]!.trim();
  if (type.startsWith("text/")) {
    const { source, blocks } = textSource(new TextDecoder("utf-8").decode(data), lang);
    return { loaded: { kind: "text", source, blocks }, fromOffline };
  }
  if (type === "application/epub+zip") {
    const book = parseEpub(new Uint8Array(data));
    const { chapters, urls } = prepareEpub(book);
    return { loaded: { kind: "epub", source: epubSource(book, chapters, book.language ?? lang), chapters, urls }, fromOffline };
  }
  if (type === "application/pdf") {
    const { doc, pdfjs } = await openPdf(data);
    const { source, tagged } = await pdfSource(doc, lang);
    return { loaded: { kind: "pdf", source, doc, pdfjs, tagged }, fromOffline };
  }
  if (type.startsWith("image/")) {
    const image = URL.createObjectURL(new Blob([data], { type }));
    try {
      return { loaded: { kind: "scan", scan: await loadScan(catalog, response, artifact, image, signal) }, fromOffline };
    } catch (e) {
      URL.revokeObjectURL(image);
      throw e;
    }
  }
  throw new ApiError("UNSUPPORTED_FORMAT", 415, type);
}

export function ReaderView() {
  const params = useSearchParams();
  const catalog = params.get("c") ?? "";
  const id = params.get("id") ?? "";
  const requested = params.get("a");
  const { t, tx, locale } = useI18n();
  const reason = useReason();
  const [edition, setEdition] = useState<LoadedEdition | null>(null);
  const [state, setState] = useState<{ loaded: Loaded | null; fromOffline: boolean; error: unknown }>({ loaded: null, fromOffline: false, error: null });

  useEffect(() => {
    if (!catalog || !id) return;
    const controller = new AbortController();
    loadEdition(catalog, id, controller.signal).then(setEdition, (error: unknown) => !controller.signal.aborted && setState({ loaded: null, fromOffline: false, error }));
    return () => controller.abort();
  }, [catalog, id]);

  const artifact = useMemo(() => (edition ? pickArtifact(edition.response, requested) : undefined), [edition, requested]);
  const allowed = artifact?.actions.read.allowed ?? false;

  useEffect(() => {
    if (!edition || !artifact || !allowed) return;
    const controller = new AbortController();
    let urls: string[] = [];
    load(catalog, edition.response, artifact, controller.signal).then(
      ({ loaded, fromOffline }) => {
        if (loaded.kind === "epub") urls = loaded.urls;
        if (loaded.kind === "scan") urls = [loaded.scan.image];
        setState({ loaded, fromOffline: fromOffline || edition.offline, error: null });
      },
      (error: unknown) => !controller.signal.aborted && setState({ loaded: null, fromOffline: false, error }),
    );
    return () => {
      controller.abort();
      for (const u of urls) URL.revokeObjectURL(u);
    };
  }, [catalog, edition, artifact, allowed]);

  useEffect(() => {
    if (edition) document.title = `${edition.response.edition.title} · ${t("app.name")}`;
  }, [edition, t]);

  if (!catalog || !id) return <ErrorState error={new ApiError("NOT_FOUND", 404, "missing")} />;
  if (state.error && !state.loaded) {
    const code = (state.error as { code?: unknown }).code;
    if (code === "CHECKSUM_MISMATCH")
      return (
        <div role="alert" className="mt-6">
          <Notice tone="error">{t("reader.verifyFailed")}</Notice>
        </div>
      );
    if (!(state.error instanceof ApiError) && typeof code === "string")
      return (
        <div role="alert" className="mt-6">
          <Notice tone="error">{tx(`reason.${code}`, t("state.error.code", { code }))}</Notice>
        </div>
      );
    return <ErrorState error={state.error} />;
  }
  if (!edition) return <Loading />;
  const response = edition.response;
  // The library no longer allows keeping this edition on devices: the saved copy was just removed.
  const removedNotice = edition.removed ? (
    <div className="mb-3">
      <Notice tone="warn">{t("reason.SAVE_NO_LONGER_ALLOWED")}</Notice>
    </div>
  ) : null;
  if (!artifact) return <Notice>{t("reader.noReadable")}</Notice>;
  if (!allowed)
    return (
      <div className="mt-4">
        <h1 className="font-serif text-3xl font-semibold" lang={response.edition.language}>
          {response.edition.title}
        </h1>
        <div className="mt-4">
          {removedNotice}
          <Notice tone="warn">{t("reader.notAllowed", { reason: reason(artifact.actions.read) })}</Notice>
        </div>
        <p className="mt-4">
          <Link href={editionHref(locale, catalog, id)}>← {t("reader.back")}</Link>
        </p>
      </div>
    );
  if (!state.loaded) return <Loading />;
  const loaded = state.loaded;
  const canPrint = artifact.actions.download.allowed;
  const header = (
    <h1 className="sr-only" lang={response.edition.language}>
      {response.edition.title}
    </h1>
  );
  if (loaded.kind === "scan")
    return (
      <div>
        <p className="no-print mb-2">
          <Link href={editionHref(locale, catalog, id)} className="btn btn-sm">
            ← {t("reader.back")}
          </Link>
        </p>
        <h1 className="mb-1 font-serif text-3xl font-semibold" lang={response.edition.language}>
          {response.edition.title}
        </h1>
        <p className="no-print mb-3 text-sm text-ok">✓ {t("reader.verified")}</p>
        {removedNotice}
        <ScanView catalog={catalog} response={response} artifact={artifact} scan={loaded.scan} />
      </div>
    );
  const superseded = supersededTexts(response.artifacts);
  const replacedBy = superseded.has(artifact.id)
    ? readingOrder(response.artifacts).find((a) => isText(a) && a.actions.read.allowed && a.role !== "ocr" && !superseded.has(a.id))
    : undefined;
  const supersededNotice = superseded.has(artifact.id) ? (
    <div className="mb-3">
      <Notice tone="warn">
        {t("reader.superseded")}
        {replacedBy && (
          <>
            {" "}
            <Link className="underline" href={readHref(locale, catalog, id, replacedBy.id)}>
              {t("reader.superseded.current")}
            </Link>
          </>
        )}
      </Notice>
    </div>
  ) : null;
  const ocrNotice = artifact.text_access === "ocr-uncertain" ? <div className="mb-3"><Notice tone="warn">{t("textAccess.ocr-uncertain")}</Notice></div> : null;
  const pdfNotice = loaded.kind === "pdf" && !loaded.tagged ? <div className="mb-3"><Notice>{t("reader.pdf.untagged")}</Notice></div> : null;
  return (
    <>
      {header}
      <Frame
        catalog={catalog}
        response={response}
        artifact={artifact}
        source={loaded.source}
        fromOffline={state.fromOffline}
        canPrint={canPrint}
        notice={
          removedNotice || supersededNotice || ocrNotice || pdfNotice ? (
            <>
              {removedNotice}
              {supersededNotice ?? ocrNotice ?? pdfNotice}
            </>
          ) : null
        }
      >
        {loaded.kind === "text" ? (
          <TextBody blocks={loaded.blocks} lang={response.edition.language} />
        ) : loaded.kind === "epub" ? (
          <EpubBody chapters={loaded.chapters} lang={loaded.source.lang} title={response.edition.title} />
        ) : (
          <PdfBody doc={loaded.doc} pdfjs={loaded.pdfjs} title={response.edition.title} />
        )}
      </Frame>
    </>
  );
}
