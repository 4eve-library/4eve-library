"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useRef, useState } from "react";
import { errorCode } from "@/lib/api";
import { caseStatus, createReviewRequest, download } from "@/lib/cases";
import { all, deleteEverything, exportAll, importAll, newId, put, remove, removeOffline, type Annotation, type ReportRecord } from "@/lib/db";
import { useLocal } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { editionHref, href, readHref } from "@/lib/links";
import { EMPTY_SEARCH, PENDING_KEY, writeSession } from "@/lib/search";
import type { CaseStatus } from "@/lib/types";
import { Dialog, ErrorState, SectionHeading } from "./ui";

function ReportItem({ report }: { report: ReportRecord }) {
  const { t, locale, date, dateTime } = useI18n();
  const [status, setStatus] = useState<CaseStatus | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [grounds, setGrounds] = useState("");
  const [savedReview, setSavedReview] = useState(false);
  const kindLabel = { correction: "report.kind.correction", rights: "report.kind.rights", privacy: "report.kind.privacy" } as const;
  const stateLabel = { open: "case.state.open", decided: "case.state.decided", appealed: "case.state.appealed", closed: "case.state.closed" } as const;
  const stageLabel = { decision: "case.stage.decision", review: "case.stage.review" } as const;
  const outcomeLabel = { upheld: "case.outcome.upheld", "partially-upheld": "case.outcome.partially-upheld", rejected: "case.outcome.rejected" } as const;
  const actionLabel = { none: "case.action.none", withdraw: "case.action.withdraw", correct: "case.action.correct", reinstate: "case.action.reinstate" } as const;
  const check = async () => {
    try {
      setStatus(await caseStatus(report.token));
      setProblem(null);
    } catch (e) {
      const code = errorCode(e);
      setStatus(null);
      setProblem(code === "NOT_FOUND" ? t("case.notRegistered") : code === "NETWORK" ? t("case.unavailable") : t("state.error.code", { code }));
    }
  };
  const requestReview = async () => {
    if (!status) return;
    const file = await createReviewRequest(report, status.case_id, grounds);
    download(file.name, file.text, "application/json");
    setSavedReview(true);
  };
  const reviewRequested = !!report.review_requested || status?.review_requested;
  return (
    <li className="card p-4" data-report={report.token.slice(0, 8)}>
      <p className="font-semibold">
        <Link href={editionHref(locale, report.catalog, report.edition)}>{report.title}</Link>
      </p>
      <p className="text-sm text-muted">
        {t(kindLabel[report.kind])} · {t("library.reports.sent", { date: date(report.created) })}
      </p>
      <p className="mt-1 text-sm">{report.description}</p>
      <div className="mt-2 flex flex-wrap gap-2">
        <button type="button" className="btn btn-sm" onClick={() => void check()}>
          {t("library.reports.check")}
        </button>
        <button type="button" className="btn btn-sm" onClick={() => void remove("reports", report.token)}>
          {t("library.reports.forget")}
        </button>
      </div>
      <div role="status" className="mt-2 text-sm">
        {problem && <p>{problem}</p>}
        {status && (
          <>
            <p className="font-semibold">
              {t("case.ref", { id: status.case_id })}: {t(stateLabel[status.state])}
            </p>
            {status.decisions.map((d) => (
              <div key={`${d.stage}-${d.decided}`} className="mt-2 border-s-4 border-line ps-3">
                <p>
                  <strong>{t(stageLabel[d.stage])}</strong> · {dateTime(d.decided)} · {t(outcomeLabel[d.outcome])}
                </p>
                <p>{t(actionLabel[d.action])}</p>
                <blockquote className="mt-1 italic">{d.reason}</blockquote>
              </div>
            ))}
            {reviewRequested && <p className="mt-2">{t("case.reviewRequested")}</p>}
          </>
        )}
      </div>
      {status?.review_possible && !reviewRequested && (
        <div className="mt-3">
          <label className="flex flex-col gap-1 text-sm font-medium">
            {t("case.grounds")}
            <textarea className="field min-h-20" value={grounds} onChange={(e) => setGrounds(e.target.value)} maxLength={4000} />
          </label>
          <button type="button" className="btn btn-sm btn-primary mt-2" disabled={!grounds.trim()} onClick={() => void requestReview()}>
            {t("case.saveReview")}
          </button>
        </div>
      )}
      {savedReview && <p className="mt-2 text-sm text-ok">{t("case.reviewSaved")}</p>}
    </li>
  );
}

function ReportsSection({ reports }: { reports: ReportRecord[] | undefined }) {
  const { t } = useI18n();
  return (
    <section aria-labelledby="lib-reports" className="mt-8">
      <SectionHeading id="lib-reports">{t("library.reports")}</SectionHeading>
      {reports?.length ? (
        <ul className="mt-3 flex flex-col gap-3">
          {reports.map((r) => (
            <ReportItem key={r.token} report={r} />
          ))}
        </ul>
      ) : (
        <p className="mt-2 text-muted">{t("library.reports.empty")}</p>
      )}
    </section>
  );
}

function notesMarkdown(notes: Annotation[]): string {
  const byEdition = new Map<string, Annotation[]>();
  for (const n of notes) byEdition.set(n.editionKey, [...(byEdition.get(n.editionKey) ?? []), n]);
  const out = ["# Notes from 4Eve Library", "", `Exported ${new Date().toISOString()}. Kept only in this browser until exported.`, ""];
  for (const list of byEdition.values()) {
    out.push(`## ${list[0]!.title}`, "", `Edition: ${list[0]!.edition} · file: ${list[0]!.artifact}`, "");
    for (const n of list) {
      const quote = n.anchor.quote ? n.anchor.quote.split("\n").map((l) => `> ${l}`).join("\n") : `> (${n.kind}) ${n.anchor.suffix}`;
      out.push(quote, "");
      if (n.note) out.push(n.note, "");
      out.push(`<small>${n.kind} · ${n.created} · version sha256:${n.anchor.sha256.slice(0, 16)}…</small>`, "");
    }
  }
  return out.join("\n");
}

export function LibraryView() {
  const { t, tx, locale, bytes, date } = useI18n();
  const router = useRouter();
  const { data, error } = useLocal(async () => {
    const [shelves, favorites, progress, annotations, searches, editions, files, reports] = await Promise.all([all("shelves"), all("favorites"), all("progress"), all("annotations"), all("searches"), all("editions"), all("files"), all("reports")]);
    const sizes = new Map<string, number>();
    for (const f of files) sizes.set(`${f.catalog}/${f.edition}`, (sizes.get(`${f.catalog}/${f.edition}`) ?? 0) + f.bytes);
    return { shelves, favorites, progress: progress.sort((a, b) => b.updated.localeCompare(a.updated)), annotations, searches, editions, sizes, reports: reports.sort((a, b) => b.created.localeCompare(a.created)) };
  }, []);
  const [storage, setStorage] = useState<string>("");
  const [message, setMessage] = useState<{ tone: "ok" | "error"; text: string } | null>(null);
  const [confirm, setConfirm] = useState(false);
  const [shelfName, setShelfName] = useState("");
  const fileInput = useRef<HTMLInputElement>(null);

  const estimate = async () => {
    const e = await navigator.storage?.estimate?.().catch(() => undefined);
    setStorage(e?.usage !== undefined && e.quota !== undefined ? t("library.storage", { used: bytes(e.usage), quota: bytes(e.quota) }) : t("library.storage.unknown"));
  };
  const persist = async () => {
    const granted = await navigator.storage?.persist?.().catch(() => false);
    setMessage({ tone: granted ? "ok" : "error", text: granted ? t("library.persisted") : t("library.persist.denied") });
  };

  if (error) return <ErrorState error={error} />;
  const d = data;
  return (
    <div>
      <h1 className="font-serif text-3xl font-semibold">{t("library.title")}</h1>
      <p className="mt-2 max-w-3xl">{t("library.local")}</p>
      <p className="mt-1 max-w-3xl text-sm text-muted">{t("library.cacheNote")}</p>
      <div role="status" className="mt-3 min-h-6">
        {message && <span className={message.tone === "ok" ? "text-ok" : "text-error"}>{message.text}</span>}
      </div>

      <section aria-labelledby="lib-progress" className="mt-6">
        <SectionHeading id="lib-progress">{t("library.progress")}</SectionHeading>
        {d?.progress.length ? (
          <ul className="mt-3 grid gap-3 md:grid-cols-2">
            {d.progress.map((p) => (
              <li key={p.key} className="card flex flex-wrap items-center justify-between gap-2 p-3">
                <Link href={readHref(locale, p.catalog, p.edition, p.artifact)} className="font-serif font-semibold">
                  {p.title}
                </Link>
                <span className="flex items-center gap-2 text-sm text-muted">
                  {t("reader.progress", { percent: Math.round(p.percent) })}
                  <button type="button" className="btn btn-sm" onClick={() => void remove("progress", p.key)}>
                    {t("library.remove")}
                  </button>
                </span>
              </li>
            ))}
          </ul>
        ) : (
          <p className="mt-2 text-muted">{t("library.empty")}</p>
        )}
      </section>

      <section aria-labelledby="lib-fav" className="mt-8">
        <SectionHeading id="lib-fav">{t("library.favorites")}</SectionHeading>
        {d?.favorites.length ? (
          <ul className="mt-3 flex flex-col gap-2">
            {d.favorites.map((f) => (
              <li key={f.key} className="flex flex-wrap items-center gap-3">
                <Link href={editionHref(locale, f.catalog, f.edition)}>{f.title}</Link>
                <button type="button" className="btn btn-sm" onClick={() => void remove("favorites", f.key)}>
                  {t("library.remove")}
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="mt-2 text-muted">{t("library.empty")}</p>
        )}
      </section>

      <section aria-labelledby="lib-shelves" className="mt-8">
        <SectionHeading id="lib-shelves">{t("library.shelves")}</SectionHeading>
        <form
          className="mt-3 flex max-w-xl flex-col gap-2 sm:flex-row sm:items-end"
          onSubmit={async (e) => {
            e.preventDefault();
            if (!shelfName.trim()) return;
            await put("shelves", { id: newId("shelf"), name: shelfName.trim().slice(0, 120), created: new Date().toISOString(), items: [] });
            setShelfName("");
          }}
        >
          <label className="flex flex-1 flex-col gap-1 text-sm font-medium">
            {t("library.shelf.new")}
            <input className="field" value={shelfName} onChange={(e) => setShelfName(e.target.value)} maxLength={120} />
          </label>
          <button type="submit" className="btn">
            {t("library.shelf.create")}
          </button>
        </form>
        {d?.shelves.length ? (
          <ul className="mt-4 grid gap-4 md:grid-cols-2">
            {d.shelves.map((s) => (
              <li key={s.id} className="card p-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <h3 className="font-serif text-lg font-semibold">{s.name}</h3>
                  <button type="button" className="btn btn-sm" onClick={() => void remove("shelves", s.id)}>
                    {t("library.shelf.delete")}
                  </button>
                </div>
                {s.items.length ? (
                  <ul className="mt-2 flex flex-col gap-1">
                    {s.items.map((i) => (
                      <li key={`${i.catalog}/${i.edition}`} className="flex flex-wrap items-center gap-2">
                        <Link href={editionHref(locale, i.catalog, i.edition)}>{i.title}</Link>
                        <button type="button" className="btn btn-sm" onClick={() => void put("shelves", { ...s, items: s.items.filter((x) => x !== i) })}>
                          {t("library.remove")}
                        </button>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="mt-2 text-sm text-muted">{t("library.shelf.empty")}</p>
                )}
              </li>
            ))}
          </ul>
        ) : (
          <p className="mt-2 text-muted">{t("library.shelf.none")}</p>
        )}
      </section>

      <section aria-labelledby="lib-offline" className="mt-8">
        <SectionHeading id="lib-offline">{t("library.offline")}</SectionHeading>
        {d?.editions.length ? (
          <ul className="mt-3 flex flex-col gap-2">
            {d.editions.map((e) => (
              <li key={e.key} className="flex flex-wrap items-center gap-3">
                <Link href={readHref(locale, e.catalog, e.edition)}>{e.title}</Link>
                <span className="text-sm text-muted">
                  {bytes(d.sizes.get(e.key) ?? 0)} · {date(e.saved)}
                </span>
                <button type="button" className="btn btn-sm" onClick={() => void removeOffline(e.catalog, e.edition)}>
                  {t("action.removeOffline")}
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="mt-2 text-muted">{t("library.empty")}</p>
        )}
      </section>

      <section aria-labelledby="lib-notes" className="mt-8">
        <SectionHeading id="lib-notes">{t("library.notes")}</SectionHeading>
        {d?.annotations.length ? (
          <>
            <ul className="mt-3 flex flex-col gap-3">
              {d.annotations.map((n) => (
                <li key={n.id} className="card p-3">
                  <p className="text-xs font-semibold uppercase text-muted">
                    {t(n.kind === "bookmark" ? "reader.kind.bookmark" : n.kind === "note" ? "reader.kind.note" : "reader.kind.highlight")} ·{" "}
                    <Link href={readHref(locale, n.catalog, n.edition, n.artifact)}>{n.title}</Link>
                  </p>
                  {n.anchor.quote && <blockquote className="mt-1 border-s-4 border-amber ps-2">{n.anchor.quote}</blockquote>}
                  {n.note && <p className="mt-1">{n.note}</p>}
                  <button type="button" className="btn btn-sm mt-2" onClick={() => void remove("annotations", n.id)}>
                    {t("library.remove")}
                  </button>
                </li>
              ))}
            </ul>
            <button type="button" className="btn mt-3" onClick={() => download("4eve-notes.md", notesMarkdown(d.annotations), "text/markdown;charset=utf-8")}>
              {t("library.exportNotes")}
            </button>
          </>
        ) : (
          <p className="mt-2 text-muted">{t("library.empty")}</p>
        )}
      </section>

      <section aria-labelledby="lib-searches" className="mt-8">
        <SectionHeading id="lib-searches">{t("library.searches")}</SectionHeading>
        {d?.searches.length ? (
          <ul className="mt-3 flex flex-col gap-2">
            {d.searches.map((s) => (
              <li key={s.id} className="flex flex-wrap items-center gap-3">
                <button
                  type="button"
                  className="text-start text-accent underline"
                  onClick={() => {
                    const r = s.request;
                    const decade = r.year_from != null && r.year_to === r.year_from + 9 && r.year_from % 10 === 0 ? `${r.year_from}s` : null;
                    writeSession(PENDING_KEY, { ...EMPTY_SEARCH, query: r.query, languages: r.languages, formats: r.formats, subjects: r.subjects, readable: r.readable_only, sort: r.sort, decade });
                    router.push(href(locale, "search"));
                  }}
                >
                  {s.label}
                </button>
                <span className="text-sm text-muted">{date(s.saved)}</span>
                <button type="button" className="btn btn-sm" onClick={() => void remove("searches", s.id)}>
                  {t("library.remove")}
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="mt-2 text-muted">{t("library.empty")}</p>
        )}
      </section>

      <ReportsSection reports={d?.reports} />

      <section aria-labelledby="lib-data" className="mt-8">
        <SectionHeading id="lib-data">{t("settings.privacy")}</SectionHeading>
        <div className="mt-3 flex flex-wrap gap-2">
          <button type="button" className="btn" onClick={() => void estimate()}>
            {t("library.storage.check")}
          </button>
          <button type="button" className="btn" onClick={() => void persist()}>
            {t("library.persist")}
          </button>
          <button type="button" className="btn" onClick={async () => download(`4eve-personal-${new Date().toISOString().slice(0, 10)}.json`, JSON.stringify(await exportAll(), null, 2), "application/json")}>
            {t("library.export")}
          </button>
          <button type="button" className="btn" onClick={() => fileInput.current?.click()}>
            {t("library.import")}
          </button>
          <input
            ref={fileInput}
            type="file"
            accept="application/json,.json"
            className="hidden"
            aria-hidden="true"
            tabIndex={-1}
            onChange={async (e) => {
              const file = e.target.files?.[0];
              e.target.value = "";
              if (!file) return;
              try {
                const count = await importAll(await file.text());
                setMessage({ tone: "ok", text: t("library.imported", { count }) });
              } catch (err) {
                const code = errorCode(err);
                setMessage({ tone: "error", text: tx(`reason.${code}`, t("state.error.code", { code })) });
              }
            }}
          />
          <button type="button" className="btn border-error text-error" onClick={() => setConfirm(true)}>
            {t("library.deleteAll")}
          </button>
        </div>
        {storage && <p className="mt-2 text-sm text-muted">{storage}</p>}
      </section>

      <Dialog
        open={confirm}
        onClose={() => setConfirm(false)}
        title={t("library.deleteAll")}
        footer={
          <button
            type="button"
            className="btn border-error bg-error-soft text-error"
            onClick={async () => {
              await deleteEverything();
              setConfirm(false);
              setMessage({ tone: "ok", text: t("library.deleted") });
            }}
          >
            {t("library.deleteAll")}
          </button>
        }
      >
        <p>{t("library.deleteConfirm")}</p>
      </Dialog>
    </div>
  );
}
