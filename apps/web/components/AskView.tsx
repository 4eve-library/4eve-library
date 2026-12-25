"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useId, useRef, useState, type MouseEvent } from "react";
import { catalogPath, postJSON } from "@/lib/api";
import { useCatalogs } from "@/lib/catalogs";
import { useOnline } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { editionHref, READER_QUOTE_KEY, readHref } from "@/lib/links";
import type { Answer, AnswerCitation, AnswerStatement, AskRequest } from "@/lib/types";
import { ErrorState, Loading, Notice } from "./ui";

const MAX_QUESTION = 500;

function Place({ citation }: { citation: AnswerCitation }) {
  const { t } = useI18n();
  return <>{citation.page ? t("ask.where.page", { page: citation.page, passage: citation.passage }) : t("ask.where.passage", { passage: citation.passage })}</>;
}

function StatementView({ statement, catalog }: { statement: AnswerStatement; catalog: string }) {
  const { t, locale } = useI18n();
  const router = useRouter();
  const c = statement.citation;
  const reader = readHref(locale, catalog, c.edition_id, c.artifact_id);
  // The reader finds and shows the quotation; the text travels in session storage, not the URL.
  const openInContext = (event: MouseEvent<HTMLAnchorElement>) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return;
    event.preventDefault();
    try {
      sessionStorage.setItem(READER_QUOTE_KEY, JSON.stringify({ artifact: c.artifact_id, quote: statement.quote }));
    } catch {
      // Without session storage the reader simply opens at the start.
    }
    router.push(reader);
  };
  return (
    <li className="rounded-xl border border-line bg-surface p-4">
      <figure>
        <blockquote lang={c.language} className="whitespace-pre-line font-serif text-lg leading-relaxed">
          {"\u201c"}
          {statement.quote}
          {"\u201d"}
        </blockquote>
        <figcaption className="mt-2 text-sm text-muted">
          {"\u2014 "}
          <Link href={editionHref(locale, catalog, c.edition_id)} lang={c.language}>
            {c.title}
          </Link>
          {", "}
          <Place citation={c} />
          {" \u00b7 "}
          <a href={reader} onClick={openInContext}>
            {t("ask.readInContext")}
          </a>
        </figcaption>
      </figure>
      {statement.flags.map((flag) => (
        <div key={flag} className="mt-3">
          <Notice tone="warn">{flag === "uncertain-ocr" ? t("ask.flag.uncertainOcr") : t("ask.flag.quotedInstructions")}</Notice>
        </div>
      ))}
      {statement.also_in.length > 0 && (
        <p className="mt-2 text-sm">
          {t("ask.alsoIn")}{" "}
          {statement.also_in.map((other, i) => (
            <span key={other.locator}>
              {i > 0 ? ", " : ""}
              <Link href={editionHref(locale, catalog, other.edition_id)} lang={other.language}>
                {other.title}
              </Link>
            </span>
          ))}
        </p>
      )}
      <details className="mt-2 text-sm">
        <summary className="cursor-pointer text-muted">{t("ask.exactLocation")}</summary>
        <code className="mt-1 block break-all font-mono text-xs">{c.locator}</code>
      </details>
    </li>
  );
}

function AnswerView({ answer, catalog }: { answer: Answer; catalog: string }) {
  const { t, tx } = useI18n();
  if (answer.status === "abstained") {
    const code = answer.abstention?.code ?? "NO_EVIDENCE";
    return <Notice>{tx(`ask.abstain.${code}`, t("ask.abstain.NO_EVIDENCE"))}</Notice>;
  }
  return (
    <div>
      <h2 className="font-serif text-xl font-semibold">{t("ask.answered")}</h2>
      <p className="mt-1 text-sm text-muted">{tx(`ask.confidence.${answer.confidence}`, "")}</p>
      {answer.disagreement && (
        <div className="mt-3">
          <Notice tone="warn">{t("ask.disagreement")}</Notice>
        </div>
      )}
      <ol className="mt-4 flex flex-col gap-3">
        {answer.statements.map((s) => (
          <StatementView key={s.citation.locator} statement={s} catalog={catalog} />
        ))}
      </ol>
      {answer.rejected_citations > 0 && (
        <div className="mt-3">
          <Notice tone="warn">{t("ask.rejected", { count: answer.rejected_citations })}</Notice>
        </div>
      )}
      <p className="mt-4 text-xs text-muted">{t("ask.method", { model: answer.method.model, sequence: answer.method.release_sequence })}</p>
    </div>
  );
}

/** The research assistant: quotations with exact citations, or an honest "not found". */
export function AskView() {
  const { t } = useI18n();
  const { current, loading, error: catalogError } = useCatalogs();
  const online = useOnline();
  const id = useId();
  const hint = useId();
  const [question, setQuestion] = useState("");
  const [answer, setAnswer] = useState<Answer | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  const pending = useRef<AbortController | null>(null);
  if (loading) return <Loading />;
  if (catalogError) return <ErrorState error={catalogError} />;
  if (!current) return <Notice>{t("ask.unavailable")}</Notice>;
  const submit = async () => {
    const text = question.trim();
    if (!text) return;
    pending.current?.abort();
    const controller = new AbortController();
    pending.current = controller;
    setBusy(true);
    setError(null);
    setAnswer(null);
    try {
      const body: AskRequest = { question: text.slice(0, MAX_QUESTION) };
      setAnswer(await postJSON<Answer>(catalogPath(current.slug, "/ask"), body, controller.signal));
    } catch (e) {
      if (!controller.signal.aborted) setError(e);
    } finally {
      if (pending.current === controller) setBusy(false);
    }
  };
  return (
    <div className="max-w-3xl">
      <h1 className="font-serif text-3xl font-semibold">{t("ask.title")}</h1>
      <p className="mt-2 text-muted">{t("ask.intro")}</p>
      {!current.assistant ? (
        <div className="mt-4">
          <Notice>{t("ask.unavailable")}</Notice>
        </div>
      ) : (
        <>
          <form
            className="mt-6 flex flex-col gap-2"
            onSubmit={(event) => {
              event.preventDefault();
              void submit();
            }}
          >
            <label htmlFor={id} className="font-medium">
              {t("ask.label")}
            </label>
            <textarea
              id={id}
              rows={2}
              maxLength={MAX_QUESTION}
              value={question}
              onChange={(e) => setQuestion(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  void submit();
                }
              }}
              aria-describedby={hint}
              autoComplete="off"
              className="field min-h-20"
            />
            <p id={hint} className="text-sm text-muted">
              {t("ask.hint")}
            </p>
            <div>
              <button type="submit" className="btn btn-primary" disabled={busy || !online || !question.trim()}>
                {t("ask.submit")}
              </button>
            </div>
          </form>
          {!online && (
            <div className="mt-4">
              <Notice tone="warn">{t("ask.offline")}</Notice>
            </div>
          )}
          <section aria-live="polite" aria-busy={busy} className="mt-6">
            {busy && <p className="text-muted">{t("ask.asking")}</p>}
            {error !== null && <ErrorState error={error} />}
            {answer && <AnswerView answer={answer} catalog={current.slug} />}
          </section>
        </>
      )}
    </div>
  );
}
