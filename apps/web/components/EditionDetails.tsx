"use client";

import Link from "next/link";
import { useEffect, useId, useState, type ReactNode } from "react";
import { catalogPath, contentUrl, errorCode, getText } from "@/lib/api";
import { all, editionKey, get, newId, put, remove, removeOffline, type Shelf } from "@/lib/db";
import { useLocal } from "@/lib/hooks";
import { useI18n } from "@/lib/i18n";
import { editionHref, href, readHref, workHref } from "@/lib/links";
import { supersededTexts } from "@/lib/texts";
import { createReport, download, REPORT_KINDS, type ReportKind } from "@/lib/cases";
import { appShellReady, saveEditionOffline, type LoadedEdition } from "@/lib/offline";
import { isPicked, type ActionState, type ArtifactView, type Decision, type EditionResponse } from "@/lib/types";
import { useContributors, Availability, EditionCard } from "./EditionCard";
import { Connections, useGraphOffered } from "./ConnectionsView";
import { CopyButton, Dialog, Notice } from "./ui";

export function useReason() {
  const { tx } = useI18n();
  return (d: Pick<Decision, "reason_code" | "explanation">) => tx(`reason.${d.reason_code}`, d.explanation);
}

function Unavailable({ label, reason }: { label: string; reason: string }) {
  const id = useId();
  return (
    <span className="inline-flex flex-col gap-1">
      <button type="button" className="btn" aria-disabled="true" aria-describedby={id} onClick={(e) => e.preventDefault()}>
        {label}
      </button>
      <span id={id} className="max-w-56 text-sm text-muted">
        {reason}
      </span>
    </span>
  );
}

function decisionOf(state: ActionState, artifacts: ArtifactView[], act: "read" | "download" | "save_offline"): { ok: boolean; artifact?: ArtifactView; decision?: Decision } {
  if (isPicked(state)) return { ok: true, artifact: artifacts.find((a) => a.id === state.artifact) };
  const decision = state as Decision;
  return { ok: false, decision: decision.reason_code ? decision : artifacts[0]?.actions[act] };
}

function CiteDialog({ open, onClose, catalog, edition }: { open: boolean; onClose: () => void; catalog: string; edition: string }) {
  const { t } = useI18n();
  const [format, setFormat] = useState("text");
  const [locator, setLocator] = useState("");
  const [text, setText] = useState<string>("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!open) return;
    const controller = new AbortController();
    const qs = new URLSearchParams({ format, ...(locator.trim() ? { locator: locator.trim() } : {}) });
    getText(catalogPath(catalog, `/editions/${encodeURIComponent(edition)}/citation?${qs}`), controller.signal).then(
      (value) => {
        setText(value);
        setError(null);
      },
      (e: unknown) => !controller.signal.aborted && setError(errorCode(e)),
    );
    return () => controller.abort();
  }, [open, format, locator, catalog, edition]);
  const ext = { text: "txt", bibtex: "bib", ris: "ris", "csl-json": "json" }[format] ?? "txt";
  const download = () => {
    const url = URL.createObjectURL(new Blob([text], { type: "text/plain;charset=utf-8" }));
    const a = Object.assign(document.createElement("a"), { href: url, download: `citation-${edition}.${ext}` });
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };
  return (
    <Dialog open={open} onClose={onClose} title={t("cite.title")} footer={text && !error ? <><CopyButton text={text} /><button type="button" className="btn btn-sm" onClick={download}>{t("action.download")}</button></> : undefined}>
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="flex flex-col gap-1 text-sm font-medium">
          {t("cite.format")}
          <select className="field" value={format} onChange={(e) => setFormat(e.target.value)}>
            <option value="text">{t("cite.format.text")}</option>
            <option value="bibtex">{t("cite.format.bibtex")}</option>
            <option value="ris">{t("cite.format.ris")}</option>
            <option value="csl-json">{t("cite.format.csl-json")}</option>
          </select>
        </label>
        <label className="flex flex-col gap-1 text-sm font-medium">
          {t("cite.locator")}
          <input className="field" value={locator} onChange={(e) => setLocator(e.target.value)} maxLength={80} />
        </label>
      </div>
      {error ? (
        <p className="mt-3 text-error" role="alert">
          {error === "NETWORK" ? t("state.offline") : t("state.error.code", { code: error })}
        </p>
      ) : (
        <pre data-citation="" className="mt-3 overflow-x-auto whitespace-pre-wrap rounded-lg bg-sunken p-3 text-sm">
          {text}
        </pre>
      )}
    </Dialog>
  );
}

function ReportDialog({ open, onClose, response, catalog }: { open: boolean; onClose: () => void; response: EditionResponse; catalog: string }) {
  const { t } = useI18n();
  const [kind, setKind] = useState<ReportKind>("correction");
  const [what, setWhat] = useState("");
  const [evidence, setEvidence] = useState("");
  const [contact, setContact] = useState("");
  const [saved, setSaved] = useState(false);
  const kindLabel = { correction: "report.kind.correction", rights: "report.kind.rights", privacy: "report.kind.privacy" } as const;
  const report = [
    "4Eve Library issue report (draft; not sent automatically)",
    `Collection: ${response.collection.title} (${response.collection.id})`,
    `Release: ${response.collection.release.sequence} sha256:${response.collection.release.sha256}`,
    `Edition: ${response.edition.title} (${response.edition.id})`,
    `Kind: ${kind}`,
    "",
    what.trim() || "…",
  ].join("\n");
  const save = async () => {
    const file = await createReport(catalog, response, { kind, description: what, evidence, contact });
    download(file.name, file.text, "application/json");
    setSaved(true);
  };
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={t("report.title")}
      footer={
        <>
          <CopyButton text={report} />
          <button type="button" className="btn btn-primary" disabled={!what.trim()} onClick={() => void save()}>
            {t("report.save")}
          </button>
        </>
      }
    >
      <p>{t("report.intro")}</p>
      <fieldset className="mt-3">
        <legend className="text-sm font-medium">{t("report.kind")}</legend>
        <div className="mt-1 flex flex-col gap-1">
          {REPORT_KINDS.map((k) => (
            <label key={k} className="flex min-h-9 items-center gap-2 text-sm">
              <input type="radio" name="report-kind" checked={kind === k} onChange={() => setKind(k)} />
              {t(kindLabel[k])}
            </label>
          ))}
        </div>
      </fieldset>
      <label className="mt-3 flex flex-col gap-1 text-sm font-medium">
        {t("report.what")}
        <textarea className="field min-h-28" value={what} onChange={(e) => setWhat(e.target.value)} maxLength={4000} />
      </label>
      <label className="mt-3 flex flex-col gap-1 text-sm font-medium">
        {t("report.evidence")}
        <textarea className="field min-h-16" value={evidence} onChange={(e) => setEvidence(e.target.value)} maxLength={2000} aria-describedby="report-evidence-help" />
        <span id="report-evidence-help" className="font-normal text-muted">
          {t("report.evidence.help")}
        </span>
      </label>
      <label className="mt-3 flex flex-col gap-1 text-sm font-medium">
        {t("report.contact")}
        <input className="field" value={contact} onChange={(e) => setContact(e.target.value)} maxLength={300} autoComplete="off" aria-describedby="report-contact-help" />
        <span id="report-contact-help" className="font-normal text-muted">
          {t("report.contact.help")}
        </span>
      </label>
      <p role="status" className="mt-3 min-h-6 text-sm text-ok">
        {saved ? t("report.saved") : ""}
      </p>
      <pre className="mt-3 whitespace-pre-wrap rounded-lg bg-sunken p-3 text-sm">{report}</pre>
    </Dialog>
  );
}
function ShelfDialog({ open, onClose, catalog, edition, title }: { open: boolean; onClose: () => void; catalog: string; edition: string; title: string }) {
  const { t } = useI18n();
  const { data: shelves } = useLocal(() => all("shelves"), []);
  const [name, setName] = useState("");
  const toggle = async (shelf: Shelf) => {
    const has = shelf.items.some((i) => i.catalog === catalog && i.edition === edition);
    const items = has ? shelf.items.filter((i) => !(i.catalog === catalog && i.edition === edition)) : [...shelf.items, { catalog, edition, title, added: new Date().toISOString() }];
    await put("shelves", { ...shelf, items });
  };
  return (
    <Dialog open={open} onClose={onClose} title={t("action.addToShelf")}>
      {shelves && shelves.length > 0 ? (
        <ul className="flex flex-col gap-2">
          {shelves.map((s) => (
            <li key={s.id}>
              <label className="flex min-h-8 items-center gap-2">
                <input type="checkbox" className="h-4 w-4 accent-[var(--accent)]" checked={s.items.some((i) => i.catalog === catalog && i.edition === edition)} onChange={() => void toggle(s)} />
                {s.name}
              </label>
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-muted">{t("library.shelf.none")}</p>
      )}
      <form
        className="mt-4 flex flex-col gap-2 sm:flex-row sm:items-end"
        onSubmit={async (e) => {
          e.preventDefault();
          if (!name.trim()) return;
          await put("shelves", { id: newId("shelf"), name: name.trim().slice(0, 120), created: new Date().toISOString(), items: [{ catalog, edition, title, added: new Date().toISOString() }] });
          setName("");
        }}
      >
        <label className="flex flex-1 flex-col gap-1 text-sm font-medium">
          {t("library.shelf.new")}
          <input className="field" value={name} onChange={(e) => setName(e.target.value)} maxLength={120} />
        </label>
        <button type="submit" className="btn">
          {t("library.shelf.create")}
        </button>
      </form>
    </Dialog>
  );
}

function Section({ id, title, children }: { id: string; title: string; children: ReactNode }) {
  return (
    <section aria-labelledby={id} className="mt-8 break-inside-avoid">
      <h2 id={id} className="mb-3 font-serif text-2xl font-semibold">
        {title}
      </h2>
      {children}
    </section>
  );
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  if (children === null || children === undefined || children === "") return null;
  return (
    <div className="grid gap-1 border-t border-line py-2 sm:grid-cols-[12rem_1fr]">
      <dt className="font-semibold text-muted">{label}</dt>
      <dd className="min-w-0">{children}</dd>
    </div>
  );
}

const humanize = (v: string) => v.replace(/([a-z])([A-Z])/g, "$1 $2").replace(/[-_]/g, " ").toLowerCase();

function FileCard({ catalog, edition, artifact, source, superseded }: { catalog: string; edition: string; artifact: ArtifactView; source?: ArtifactView; superseded: boolean }) {
  const { t, tx, locale, bytes, number, dateTime } = useI18n();
  const made = artifact.transformation;
  const reason = useReason();
  const read = artifact.actions.read;
  const download = artifact.actions.download;
  return (
    <li className="card p-4">
      <h3 className="font-semibold">{artifact.label ?? tx(`fileRole.${artifact.role}`, artifact.role)}</h3>
      <dl className="mt-2 text-sm">
        <Row label={t("file.role")}>{tx(`fileRole.${artifact.role}`, artifact.role)}</Row>
        <Row label={t("file.format")}>
          {artifact.media_type}
          {artifact.format_version ? ` ${artifact.format_version}` : ""}
        </Row>
        <Row label={t("file.size")}>
          {bytes(artifact.bytes)} ({number(artifact.bytes)} B)
        </Row>
        {artifact.pages ? <Row label={t("file.pages")}>{number(artifact.pages)}</Row> : null}
        <Row label={t("file.textAccess")}>{artifact.text_access ? tx(`textAccess.${artifact.text_access}`, artifact.text_access) : null}</Row>
        <Row label={t("file.quality")}>
          {artifact.quality ? `${artifact.quality.kind}${artifact.quality.score_permille != null ? ` · ${t("quality.permille", { value: artifact.quality.score_permille })}` : ""}${artifact.quality.note ? ` · ${artifact.quality.note}` : ""}` : null}
        </Row>
        <Row label={t("file.source")}>{source ? (source.label ?? tx(`fileRole.${source.role}`, source.role)) : null}</Row>
        <Row label={t("file.made")}>
          {made
            ? `${t("file.madeWith", { tool: `${made.tool} ${made.tool_version}` })}${made.reviewer ? ` · ${t("file.checkedBy", { name: made.reviewer })}` : ""}${made.performed ? ` · ${dateTime(made.performed)}` : ""}`
            : null}
        </Row>
        <Row label={t("file.status")}>{superseded ? t("file.superseded") : null}</Row>
        <Row label={t("file.included")}>{artifact.included ? t("file.yes") : t("file.no")}</Row>
        <Row label={t("file.checksum")}>
          <code className="break-all text-xs">{artifact.sha256}</code>
        </Row>
      </dl>
      <div className="mt-3 flex flex-wrap gap-2">
        {read.allowed ? (
          <Link className="btn btn-sm" href={readHref(locale, catalog, edition, artifact.id)}>
            {t("action.read")}
          </Link>
        ) : (
          <span className="text-sm text-muted">
            {t("action.read")}: {reason(read)}
          </span>
        )}
        {download.allowed ? (
          <a className="btn btn-sm" href={contentUrl(catalog, artifact.id, true)} download>
            {t("action.download")}
          </a>
        ) : (
          <span className="text-sm text-muted">
            {t("action.download")}: {reason(download)}
          </span>
        )}
      </div>
    </li>
  );
}

export function EditionDetails({ catalog, loaded }: { catalog: string; loaded: LoadedEdition }) {
  const { t, tx, locale, language, partialDate, date, dateTime, list } = useI18n();
  const reason = useReason();
  const names = useContributors();
  const { response, offline } = loaded;
  const { edition, work, artifacts, rights } = response;
  const superseded = supersededTexts(artifacts);
  const key = editionKey(catalog, edition.id);
  const { data: local } = useLocal(async () => ({ saved: !!(await get("editions", key)), favorite: !!(await get("favorites", key)) }), [key]);
  const [dialog, setDialog] = useState<"cite" | "report" | "shelf" | null>(null);
  const [status, setStatus] = useState<{ tone: "ok" | "error"; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const read = decisionOf(response.actions.read, artifacts, "read");
  const download = decisionOf(response.actions.download, artifacts, "download");
  const save = decisionOf(response.actions.save_offline, artifacts, "save_offline");
  const graph = useGraphOffered(catalog);

  useEffect(() => {
    document.title = `${edition.title} · ${t("app.name")}`;
  }, [edition.title, t]);

  const onSave = async () => {
    setBusy(true);
    setStatus(null);
    try {
      if (local?.saved) {
        await removeOffline(catalog, edition.id);
        setStatus({ tone: "ok", text: t("action.removeOffline") });
      } else {
        await saveEditionOffline(catalog, response);
        // Announce "saved offline" only when the app itself can also start without a network.
        setStatus({ tone: "ok", text: (await appShellReady()) ? t("action.savedOffline") : t("action.savedOfflineNoShell") });
      }
    } catch (e) {
      const code = errorCode(e);
      setStatus({ tone: "error", text: tx(`reason.${code}`, t("state.error.code", { code })) });
    } finally {
      setBusy(false);
    }
  };

  const toggleFavorite = async () => {
    if (local?.favorite) await remove("favorites", key);
    else await put("favorites", { key, catalog, edition: edition.id, title: edition.title, added: new Date().toISOString() });
  };

  return (
    <article lang={undefined}>
      {offline && (
        <div className="mb-4">
          <Notice tone="warn">
            {loaded.saved
              ? t("edition.offlineSnapshot", { date: dateTime(loaded.saved), sequence: response.collection.release.sequence })
              : t("reader.fromOffline")}
          </Notice>
        </div>
      )}
      {loaded.removed && (
        <div className="mb-4">
          <Notice tone="warn">{t("reason.SAVE_NO_LONGER_ALLOWED")}</Notice>
        </div>
      )}
      <p className="text-sm text-muted">
        {work ? (
          <Link href={workHref(locale, catalog, edition.work_id)}>
            {t("edition.work")}: {work.titles[0]?.value ?? edition.title}
          </Link>
        ) : null}
      </p>
      <h1 className="mt-1 font-serif text-3xl font-semibold leading-tight sm:text-4xl" lang={edition.language}>
        {edition.title}
      </h1>
      {edition.alternate_titles && edition.alternate_titles.length > 0 && (
        <p className="mt-1 text-muted">
          {edition.alternate_titles.map((a, i) => (
            <span key={i} lang={a.lang ?? undefined}>
              {i > 0 ? " · " : ""}
              {a.value}
            </span>
          ))}
        </p>
      )}
      {edition.contributors && edition.contributors.length > 0 && <p className="mt-2 text-lg">{t("edition.by", { names: names(edition.contributors) })}</p>}
      <p className="mt-1 text-muted">
        {partialDate(edition.date)} · {language(edition.language)}
        {edition.edition_statement ? ` · ${edition.edition_statement}` : ""}
      </p>
      <div className="mt-2">
        <Availability readable={read.ok} />
      </div>

      <section aria-label={t("edition.actions")} className="no-print mt-5 flex flex-wrap items-start gap-3">
        {read.ok && read.artifact ? (
          <Link className="btn btn-primary" href={readHref(locale, catalog, edition.id, read.artifact.id)}>
            {t("action.read")}
          </Link>
        ) : (
          <Unavailable label={t("action.read")} reason={read.decision ? reason(read.decision) : t("reason.NO_FILES")} />
        )}
        {save.ok ? (
          <button type="button" className="btn" onClick={onSave} disabled={busy} aria-pressed={local?.saved ?? false}>
            {local?.saved ? t("action.removeOffline") : t("action.saveOffline")}
          </button>
        ) : (
          <Unavailable label={t("action.saveOffline")} reason={save.decision ? reason(save.decision) : t("reason.NO_FILES")} />
        )}
        {download.ok && download.artifact ? (
          <a className="btn" href={contentUrl(catalog, download.artifact.id, true)} download>
            {t("action.download")}
          </a>
        ) : (
          <Unavailable label={t("action.download")} reason={download.decision ? reason(download.decision) : t("reason.NO_FILES")} />
        )}
        <button type="button" className="btn" onClick={() => setDialog("cite")}>
          {t("action.cite")}
        </button>
        <button type="button" className="btn" onClick={() => setDialog("report")}>
          {t("action.report")}
        </button>
        <button type="button" className="btn" aria-pressed={local?.favorite ?? false} onClick={() => void toggleFavorite()}>
          {local?.favorite ? t("action.unfavorite") : t("action.favorite")}
        </button>
        <button type="button" className="btn" onClick={() => setDialog("shelf")}>
          {t("action.addToShelf")}
        </button>
      </section>
      <div role="status" className="mt-2 min-h-6 text-sm">
        {status && <span className={status.tone === "ok" ? "text-ok" : "text-error"}>{status.text}</span>}
      </div>
      {local?.saved && <p className="text-sm text-muted">{t("library.cacheNote")}</p>}

      <Section id="details" title={t("edition.details")}>
        <dl>
          <Row label={t("edition.language")}>{language(edition.language)}</Row>
          <Row label={t("edition.date")}>{partialDate(edition.date)}</Row>
          <Row label={t("edition.statement")}>{edition.edition_statement}</Row>
          <Row label={t("edition.publisher")}>{edition.publisher}</Row>
          <Row label={t("edition.place")}>{edition.place}</Row>
          <Row label={t("edition.identifiers")}>{edition.identifiers?.length ? edition.identifiers.map((i) => `${i.scheme.toUpperCase()} ${i.value}`).join(" · ") : null}</Row>
          <Row label={t("edition.subjects")}>{[...(edition.subjects ?? []), ...(work?.subjects ?? [])].map((s) => s.value).filter((v, i, a) => a.indexOf(v) === i).join(" · ") || null}</Row>
          <Row label={t("edition.description")}>{edition.description ?? work?.summary ?? null}</Row>
          <Row label={t("edition.collection")}>{response.collection.title}</Row>
          <Row label={t("edition.source")}>{edition.source_institution}</Row>
          <Row label={t("edition.provenance")}>{edition.provenance}</Row>
        </dl>
      </Section>

      {(response.relations.length > 0 || response.other_editions.length > 0) && (
        <Section id="relations" title={t("edition.otherEditions")}>
          {response.relations.length > 0 && (
            <ul className="mb-4 flex flex-col gap-1">
              {response.relations.map((r) => (
                <li key={`${r.kind}-${r.target}`}>
                  {tx(`relation.${r.kind}`, t("relation.other"))}:{" "}
                  <Link href={editionHref(locale, catalog, r.target)} lang={r.language}>
                    {r.title}
                  </Link>
                </li>
              ))}
            </ul>
          )}
          <ul className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
            {response.other_editions.map((o) => (
              <li key={o.id} className="flex flex-col gap-2">
                <EditionCard catalog={catalog} edition={o} />
                {read.ok && o.readable && (
                  <Link className="text-sm" href={href(locale, "compare", { c: catalog, a: edition.id, b: o.id })}>
                    {t("compare.link")}
                  </Link>
                )}
              </li>
            ))}
          </ul>
        </Section>
      )}

      {graph && (
        <Section id="connections" title={t("graph.title")}>
          <Connections key={edition.id} catalog={catalog} start={edition.id} level={3} />
        </Section>
      )}

      {edition.corrections && edition.corrections.length > 0 && (
        <Section id="corrections" title={t("edition.corrections")}>
          <ul className="flex flex-col gap-2">
            {edition.corrections.map((c) => (
              <li key={c.id} className="card p-3">
                <p className="text-sm text-muted">
                  {date(c.date)} · {c.field}
                </p>
                <p>{c.summary}</p>
              </li>
            ))}
          </ul>
        </Section>
      )}

      <Section id="rights" title={t("edition.rights")}>
        {rights.map((r, i) => (
          <dl key={i} className="mb-3">
            <Row label={t("edition.rights")}>{r.statement}</Row>
            <Row label={t("edition.license")}>{r.license ?? r.basis}</Row>
            <Row label={t("edition.attribution")}>{r.attribution}</Row>
            <Row label={t("rights.review")}>
              {r.review}
              {r.decided ? ` · ${date(r.decided)}` : ""}
            </Row>
          </dl>
        ))}
      </Section>

      {edition.accessibility && (
        <Section id="accessibility" title={t("edition.accessibility")}>
          <dl>
            <Row label={t("a11y.summary")}>{edition.accessibility.summary}</Row>
            <Row label={t("a11y.features")}>{edition.accessibility.features?.length ? list(edition.accessibility.features.map(humanize)) : null}</Row>
            <Row label={t("a11y.modes")}>{edition.accessibility.access_modes?.length ? list(edition.accessibility.access_modes.map(humanize)) : null}</Row>
            <Row label={t("a11y.hazards")}>{edition.accessibility.hazards?.length ? list(edition.accessibility.hazards.map(humanize)) : null}</Row>
            <Row label={t("a11y.conformance")}>{edition.accessibility.conforms_to}</Row>
          </dl>
        </Section>
      )}

      <Section id="files" title={t("edition.files")}>
        {artifacts.length === 0 ? (
          <p className="text-muted">{t("reason.NO_FILES")}</p>
        ) : (
          <ul className="grid gap-4 lg:grid-cols-2">
            {artifacts.map((a) => (
              <FileCard key={a.id} catalog={catalog} edition={edition.id} artifact={a} source={artifacts.find((s) => s.id === a.derived_from)} superseded={superseded.has(a.id)} />
            ))}
          </ul>
        )}
      </Section>

      <Section id="verification" title={t("edition.verification")}>
        <p>{response.collection.verification.outcome === "valid" ? t("verification.valid") : t("verification.other", { outcome: response.collection.verification.outcome })}</p>
        <dl className="mt-2 text-sm">
          <Row label={t("edition.collection")}>{response.collection.title}</Row>
          <Row label={t("preserve.checksum")}>
            {t("preserve.release", { sequence: response.collection.release.sequence, date: date(response.collection.release.created) })}
            <br />
            <code className="break-all text-xs">{response.collection.release.sha256}</code>
          </Row>
          <Row label={t("preserve.checkedAt")}>{response.collection.verification.checked_at ? dateTime(response.collection.verification.checked_at) : null}</Row>
        </dl>
      </Section>

      <CiteDialog open={dialog === "cite"} onClose={() => setDialog(null)} catalog={catalog} edition={edition.id} />
      <ReportDialog open={dialog === "report"} onClose={() => setDialog(null)} response={response} catalog={catalog} />
      <ShelfDialog open={dialog === "shelf"} onClose={() => setDialog(null)} catalog={catalog} edition={edition.id} title={edition.title} />
    </article>
  );
}
