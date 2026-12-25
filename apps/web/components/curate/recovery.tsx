"use client";

import { useId, useState, type FormEvent, type ReactNode } from "react";
import { errorCode } from "@/lib/api";
import { adminSend } from "@/lib/admin";
import { useI18n } from "@/lib/i18n";
import type { AdminAuditSummary, AdminMedia, AdminMediaCheck, AdminMediaList, AdminRestoreReport, AdminTrustSummary } from "@/lib/types";
import { CopyButton, ErrorState, Loading, Notice } from "../ui";
import { ActionDialog, Command, useAdminApi, useCurate } from "./CurateView";
import { ErrorText, Heading, Result, TD, Table, enc } from "./parts";

const LOST_CODES = ["MEDIA_DESTROYED", "MEDIA_MISSING_AFTER_SEARCH", "MEDIA_UNREADABLE"] as const;

/** Offline copies on removable media: state, due dates, verification and recorded loss. */
export function MediaPanel() {
  const { t, tx, number, dateTime, bytes } = useI18n();
  const { session } = useCurate();
  const media = useAdminApi<AdminMediaList>("/media");
  const [verifying, setVerifying] = useState<AdminMedia | null>(null);
  const [losing, setLosing] = useState<AdminMedia | null>(null);
  const [path, setPath] = useState("");
  const [reason, setReason] = useState<string>(LOST_CODES[0]);
  const [result, setResult] = useState<string | null>(null);
  const id = useId();
  const list = media.data?.media ?? [];
  const state = (m: AdminMedia) => tx(`curate.media.state.${m.state}`, m.state);
  return (
    <section aria-labelledby={id} className="mt-6">
      <h3 id={id} className="font-serif text-xl font-semibold">
        {t("curate.media.title")}
      </h3>
      <p className="mt-1 max-w-3xl text-sm text-muted">{t("curate.media.help")}</p>
      <Result message={result} />
      {media.loading && !media.data && <Loading />}
      {media.error ? <ErrorState error={media.error} onRetry={media.reload} /> : null}
      {media.data && list.length === 0 && (
        <div className="mt-3">
          <Notice>{t("curate.media.none")}</Notice>
        </div>
      )}
      {list.length > 0 && (
        <Table
          caption={t("curate.media.caption", { count: list.length })}
          head={[t("curate.media.label"), t("curate.col.collection"), t("curate.col.release"), t("curate.col.state"), t("curate.media.verified"), t("curate.media.due"), t("curate.col.actions")]}
        >
          {list.map((m) => (
            <tr key={m.media_id}>
              <th scope="row" className={`${TD} text-left font-semibold`}>
                {m.label}
                <br />
                <code className="break-all text-xs font-normal text-muted">{m.path}</code>
              </th>
              <td className={TD}>{m.collection}</td>
              <td className={TD}>
                {t("curate.media.release", { sequence: number(m.sequence), count: m.objects, size: bytes(m.bytes) })}
                {m.superseded && (
                  <>
                    <br />
                    <span className="text-xs text-muted">{t("curate.media.superseded")}</span>
                  </>
                )}
              </td>
              <td className={`${TD} ${m.state === "damaged" || m.state === "lost" ? "font-semibold text-error" : m.state === "current" ? "" : "font-semibold text-warn"}`}>
                {state(m)}
                {m.lost_reason && (
                  <>
                    <br />
                    <span className="text-xs">{tx(`curate.reason.${m.lost_reason}`, m.lost_reason)}</span>
                  </>
                )}
              </td>
              <td className={TD}>{m.last_verified ? dateTime(m.last_verified) : t("curate.never")}</td>
              <td className={TD}>{m.state === "lost" ? "—" : dateTime(m.due)}</td>
              <td className={TD}>
                <div className="flex flex-wrap gap-1">
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      setPath("");
                      setVerifying(m);
                    }}
                    aria-label={`${t("curate.media.verify")}: ${m.label}`}
                  >
                    {t("curate.media.verify")}
                  </button>
                  {m.state !== "lost" && (
                    <button type="button" className="btn btn-sm" onClick={() => setLosing(m)} aria-label={`${t("curate.media.lost")}: ${m.label}`}>
                      {t("curate.media.lost")}
                    </button>
                  )}
                </div>
              </td>
            </tr>
          ))}
        </Table>
      )}
      {verifying && (
        <ActionDialog
          open
          title={t("curate.media.verifyTitle", { label: verifying.label })}
          consequences={[t("curate.media.verify.consequence"), t("curate.media.verify.unknown")]}
          critical={false}
          submitLabel={t("curate.media.verify")}
          onClose={() => setVerifying(null)}
          onSubmit={async () => {
            const r = await adminSend<AdminMediaCheck>("POST", `/media/${enc(verifying.media_id)}/verify`, session.csrf, path.trim() ? { path: path.trim() } : {});
            setResult(tx(`curate.media.outcome.${r.outcome}`, r.outcome, { label: verifying.label, count: r.objects_checked }));
            media.reload();
          }}
        >
          <label htmlFor={`${id}-path`} className="font-semibold">
            {t("curate.media.path")}
          </label>
          <input id={`${id}-path`} className="field font-mono" value={path} onChange={(e) => setPath(e.target.value)} placeholder={verifying.path} spellCheck={false} />
        </ActionDialog>
      )}
      {losing && (
        <ActionDialog
          open
          title={t("curate.media.lostTitle", { label: losing.label })}
          consequences={[t("curate.media.lost.consequence"), t("curate.media.lost.reverse")]}
          critical
          submitLabel={t("curate.media.lost")}
          onClose={() => setLosing(null)}
          onSubmit={async (confirm) => {
            await adminSend("POST", `/media/${enc(losing.media_id)}/lost`, session.csrf, { reason_code: reason }, confirm);
            setResult(t("curate.media.lostDone", { label: losing.label }));
            media.reload();
          }}
        >
          <label htmlFor={`${id}-reason`} className="font-semibold">
            {t("curate.col.reason")}
          </label>
          <select id={`${id}-reason`} className="field w-auto" value={reason} onChange={(e) => setReason(e.target.value)}>
            {LOST_CODES.map((c) => (
              <option key={c} value={c}>
                {tx(`curate.reason.${c}`, c)}
              </option>
            ))}
          </select>
        </ActionDialog>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// Restore wizard
// ---------------------------------------------------------------------------------------------

function useCall() {
  const { session, expired } = useCurate();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const call = async <T,>(path: string, body: unknown): Promise<T | null> => {
    setBusy(true);
    setError(null);
    try {
      return await adminSend<T>("POST", path, session.csrf, body);
    } catch (e) {
      if (errorCode(e) === "ADMIN_SESSION_EXPIRED") expired();
      setError(errorCode(e));
      return null;
    } finally {
      setBusy(false);
    }
  };
  return { busy, error, call };
}

function Step({ n, title, done, children }: { n: number; title: string; done: boolean; children: ReactNode }) {
  const { t } = useI18n();
  const id = useId();
  return (
    <li className="card p-4" aria-labelledby={id}>
      <h3 id={id} className="text-lg font-semibold">
        <span className="text-muted">{t("curate.restore.step", { n, total: 3 })}</span> {title}
        {done && <span className="badge ml-2">{t("curate.restore.done")}</span>}
      </h3>
      <div className="mt-2 flex flex-col gap-3">{children}</div>
    </li>
  );
}

export function RestoreView() {
  const { t, tx, number, bytes, dateTime, list } = useI18n();
  const { session } = useCurate();
  const id = useId();
  const trustCall = useCall();
  const auditCall = useCall();
  const [trustPath, setTrustPath] = useState("");
  const [trust, setTrust] = useState<AdminTrustSummary | null>(null);
  const [compared, setCompared] = useState(false);
  const [source, setSource] = useState("");
  const [sources, setSources] = useState<AdminAuditSummary[]>([]);
  const [output, setOutput] = useState("");
  const [salvage, setSalvage] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [report, setReport] = useState<AdminRestoreReport | null>(null);
  const readTrust = async (event: FormEvent) => {
    event.preventDefault();
    const summary = await trustCall.call<AdminTrustSummary>("/restore/trust", { path: trustPath.trim() });
    if (summary) {
      setTrust(summary);
      setCompared(false);
      setSources([]);
      setReport(null);
    }
  };
  const audit = async (event: FormEvent) => {
    event.preventDefault();
    if (!trust) return;
    const summary = await auditCall.call<AdminAuditSummary>("/restore/audit", { trust: trust.path, source: source.trim() });
    if (summary) {
      setSources((s) => [...s.filter((x) => x.source !== summary.source), summary]);
      setSource("");
    }
  };
  // Every audited copy is offered: the restore takes each object from whichever copy verifies,
  // so a copy with one damaged file still supplies the others.
  const usable = sources.length > 0;
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.restore.title")}</Heading>
      <p className="mt-2 max-w-3xl">{t("curate.restore.intro")}</p>
      <ol className="mt-4 flex flex-col gap-4">
        <Step n={1} title={t("curate.restore.trust")} done={trust !== null && compared}>
          <p className="text-sm text-muted">{t("curate.restore.trustHelp")}</p>
          <form className="flex flex-col gap-2" onSubmit={readTrust}>
            <label htmlFor={`${id}-trust`} className="font-semibold">
              {t("curate.restore.trustPath")}
            </label>
            <div className="flex flex-wrap gap-2">
              <input id={`${id}-trust`} className="field min-w-0 flex-1 font-mono" value={trustPath} onChange={(e) => setTrustPath(e.target.value)} spellCheck={false} required />
              <button type="submit" className="btn" disabled={trustCall.busy || trustPath.trim() === ""}>
                {t("curate.restore.read")}
              </button>
            </div>
          </form>
          <ErrorText code={trustCall.error} />
          {trust && (
            <>
              <dl className="grid gap-1 text-sm sm:grid-cols-[12rem_1fr]">
                <dt className="font-semibold text-muted">{t("catalogs.fingerprint")}</dt>
                <dd className="flex flex-wrap items-center gap-2">
                  <code className="break-all">{trust.fingerprint}</code>
                  <CopyButton text={trust.fingerprint} />
                </dd>
                <dt className="font-semibold text-muted">{t("curate.restore.label")}</dt>
                <dd>{trust.label}</dd>
                <dt className="font-semibold text-muted">{t("curate.restore.created")}</dt>
                <dd>{dateTime(trust.created)}</dd>
                {trust.anchors.map((a) => (
                  <div key={a.collection_id} className="contents">
                    <dt className="font-semibold text-muted">{a.collection_title ?? a.collection_id}</dt>
                    <dd>
                      {t("curate.rule", { threshold: a.threshold, count: a.keys.filter((k) => !k.revoked_at && !k.valid_until).length })}: {list(a.keys.map((k) => `${k.name ?? "?"} (${k.key_id})`))}
                    </dd>
                  </div>
                ))}
              </dl>
              <div className="flex items-start gap-2">
                <input id={`${id}-compared`} type="checkbox" className="mt-1 h-5 w-5" checked={compared} onChange={(e) => setCompared(e.target.checked)} />
                <label htmlFor={`${id}-compared`}>{t("curate.restore.compared")}</label>
              </div>
            </>
          )}
        </Step>
        <Step n={2} title={t("curate.restore.sources")} done={usable}>
          <p className="text-sm text-muted">{t("curate.restore.sourcesHelp")}</p>
          <form className="flex flex-col gap-2" onSubmit={audit}>
            <label htmlFor={`${id}-source`} className="font-semibold">
              {t("curate.restore.sourcePath")}
            </label>
            <div className="flex flex-wrap gap-2">
              <input id={`${id}-source`} className="field min-w-0 flex-1 font-mono" value={source} onChange={(e) => setSource(e.target.value)} spellCheck={false} disabled={!trust || !compared} required />
              <button type="submit" className="btn" disabled={!trust || !compared || auditCall.busy || source.trim() === ""}>
                {t("curate.restore.audit")}
              </button>
            </div>
          </form>
          {auditCall.busy && <Loading label={t("curate.restore.reading")} />}
          <ErrorText code={auditCall.error} />
          {sources.length > 0 && (
            <Table caption={t("curate.restore.sourcesCaption", { count: sources.length })} head={[t("curate.restore.copy"), t("curate.col.status"), t("curate.col.release"), t("curate.restore.objects"), t("curate.col.actions")]}>
              {sources.map((s) => (
                <tr key={s.source}>
                  <th scope="row" className={`${TD} text-left`}>
                    <code className="break-all text-xs">{s.source}</code>
                  </th>
                  <td className={`${TD} font-semibold ${s.outcome === "valid" ? "text-ok" : "text-warn"}`}>{tx(`preserve.outcome.${s.outcome}`, s.outcome)}</td>
                  <td className={TD}>{s.active_release ? number(s.active_release.sequence) : "—"}</td>
                  <td className={TD}>{t("curate.restore.objectsValue", { valid: number(s.objects_valid), expected: number(s.objects_expected), missing: number(s.missing), corrupt: number(s.corrupt) })}</td>
                  <td className={TD}>
                    <button type="button" className="btn btn-sm" onClick={() => setSources((list) => list.filter((x) => x.source !== s.source))} aria-label={`${t("curate.restore.remove")}: ${s.source}`}>
                      {t("curate.restore.remove")}
                    </button>
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Step>
        <Step n={3} title={t("curate.restore.run")} done={report !== null}>
          <p className="text-sm text-muted">{t("curate.restore.runHelp")}</p>
          <label htmlFor={`${id}-output`} className="font-semibold">
            {t("curate.export.path")}
          </label>
          <input id={`${id}-output`} className="field font-mono" value={output} onChange={(e) => setOutput(e.target.value)} spellCheck={false} disabled={!usable} />
          <div className="flex items-start gap-2">
            <input id={`${id}-salvage`} type="checkbox" className="mt-1 h-5 w-5" checked={salvage} onChange={(e) => setSalvage(e.target.checked)} disabled={!usable} />
            <label htmlFor={`${id}-salvage`}>{t("curate.restore.salvage")}</label>
          </div>
          <div>
            <button type="button" className="btn btn-primary" disabled={!usable || output.trim() === ""} onClick={() => setConfirming(true)}>
              {t("curate.restore.submit")}
            </button>
          </div>
          {report && (
            <>
              <Result message={t(report.outcome === "complete" ? "curate.restore.complete" : "curate.restore.partial", { count: report.objects_restored, size: bytes(report.bytes_restored) })} />
              {report.missing.length > 0 && (
                <Notice tone="warn">
                  <p className="font-semibold">{t("curate.restore.missing", { count: report.missing.length })}</p>
                  <ul className="mt-1">
                    {report.missing.map((m) => (
                      <li key={m.path}>
                        <code className="break-all text-xs">{m.path}</code> {m.described_as?.join("; ")}
                      </li>
                    ))}
                  </ul>
                </Notice>
              )}
              <p className="text-sm">{t("curate.restore.next")}</p>
              <Command text={`python "${report.output}/recovery/four_eve_recovery.py" verify "${report.output}" --trust "${trust?.path ?? "trust.json"}"`} />
              <Command text={`4eve serve --root "${report.output}"`} />
            </>
          )}
        </Step>
      </ol>
      <ActionDialog
        open={confirming}
        title={t("curate.restore.submit")}
        consequences={[t("curate.restore.consequence.write", { path: output.trim(), count: sources.length }), t(salvage ? "curate.restore.consequence.salvage" : "curate.restore.consequence.complete")]}
        critical={false}
        submitLabel={t("curate.restore.submit")}
        onClose={() => setConfirming(false)}
        onSubmit={async () => {
          setReport(null);
          setReport(
            await adminSend<AdminRestoreReport>("POST", "/restore", session.csrf, {
              trust: trust?.path,
              sources: sources.map((s) => s.source),
              output: output.trim(),
              salvage,
            }),
          );
        }}
      />
    </section>
  );
}
