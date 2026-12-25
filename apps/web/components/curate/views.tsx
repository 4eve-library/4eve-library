"use client";

import Link from "next/link";
import { useId, useState } from "react";
import { errorCode } from "@/lib/api";
import { adminSend } from "@/lib/admin";
import { useI18n } from "@/lib/i18n";
import { editionHref } from "@/lib/links";
import type {
  AdminCase,
  AdminCases,
  AdminCustody,
  AdminDecisionRecord,
  AdminEditionLine,
  AdminEvents,
  AdminImportSummary,
  AdminOverview,
  AdminProposal,
  AdminProposals,
  AdminReleaseOutcome,
  AdminReleasePreview,
  AdminRepairReport,
  AdminReviewItem,
  AdminReviewItems,
  AdminSignOutcome,
} from "@/lib/types";
import { ErrorState, Loading, Notice } from "../ui";
import { ActionDialog, useAdminApi, useCurate } from "./CurateView";
import { ErrorText, Findings, Heading, Result, TD, Table, enc } from "./parts";
import { CompareDialog, PolicyChanges } from "./stewardship";

// ---------------------------------------------------------------------------------------------
// Overview
// ---------------------------------------------------------------------------------------------

export function OverviewView({ overview, loading }: { overview: AdminOverview | null; loading: boolean }) {
  const { t, number, dateTime, list } = useI18n();
  const { link } = useCurate();
  const id = useId();
  if (!overview) return loading ? <Loading /> : null;
  if (overview.collections.length === 0) return <Notice>{t("curate.overview.empty")}</Notice>;
  const relation = { curator: t("curate.relation.curator"), reviewer: t("curate.relation.reviewer") };
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.overview.title")}</Heading>
      <Table
        caption={t("curate.overview.caption")}
        head={[
          t("curate.col.collection"),
          t("curate.col.relation"),
          t("curate.col.rule"),
          t("curate.col.release"),
          t("curate.state.staged"),
          t("curate.state.held"),
          t("curate.col.approved"),
          t("curate.col.cases"),
          t("curate.col.proposals"),
          t("curate.col.restrictions"),
        ]}
      >
        {overview.collections.map((c) => (
          <tr key={c.slug}>
            <th scope="row" className={`${TD} text-left font-semibold`}>
              <Link href={link("review", c.slug)}>{c.title}</Link>
              <br />
              <code className="text-xs font-normal text-muted">{c.slug}</code>
              {c.demo && <span className="badge ml-2">{t("curate.demo")}</span>}
            </th>
            <td className={TD}>{c.relation.length ? list(c.relation.map((r) => relation[r])) : t("curate.relation.none")}</td>
            <td className={TD}>{t("curate.rule", { threshold: c.threshold, count: c.curators.length })}</td>
            <td className={TD}>
              {c.latest_release
                ? t("curate.release.label", { sequence: number(c.latest_release.sequence), date: dateTime(c.latest_release.created), signer: c.latest_release.signer })
                : t("curate.release.none")}
            </td>
            <td className={`${TD} tabular-nums`}>{number(c.items.staged ?? 0)}</td>
            <td className={`${TD} tabular-nums`}>{number(c.items.held ?? 0)}</td>
            <td className={`${TD} tabular-nums`}>{number(c.items.approved ?? 0)}</td>
            <td className={`${TD} tabular-nums`}>
              <Link href={link("cases", c.slug)}>{number(c.open_cases)}</Link>
            </td>
            <td className={`${TD} tabular-nums`}>
              <Link href={link("proposals", c.slug)}>{number(c.open_proposals)}</Link>
            </td>
            <td className={`${TD} tabular-nums`}>
              {c.unpublished_restrictions > 0 ? <Link href={link("release", c.slug)}>{number(c.unpublished_restrictions)}</Link> : number(0)}
            </td>
          </tr>
        ))}
      </Table>
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// Review queue, staging and withdrawals
// ---------------------------------------------------------------------------------------------

const QUEUES = ["staged,held", "approved", "published", "rejected", "withdrawn"] as const;
const WITHDRAW_CODES = ["PUBLISHED_IN_ERROR", "RIGHTS_WITHDRAWN", "LEGAL_ORDER", "PRIVACY_REQUEST", "DUPLICATE"] as const;
type Decision = "approve" | "hold" | "reject";

function ImportForm({ slug, onDone }: { slug: string; onDone: (summary: AdminImportSummary) => void }) {
  const { t } = useI18n();
  const { session, expired } = useCurate();
  const [path, setPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = useId();
  return (
    <form
      className="card mt-4 flex flex-col gap-2 p-4"
      aria-labelledby={`${id}-title`}
      onSubmit={async (event) => {
        event.preventDefault();
        setBusy(true);
        setError(null);
        try {
          onDone(await adminSend<AdminImportSummary>("POST", `/collections/${enc(slug)}/imports`, session.csrf, { path: path.trim() }));
          setPath("");
        } catch (e) {
          if (errorCode(e) === "ADMIN_SESSION_EXPIRED") expired();
          setError(errorCode(e));
        } finally {
          setBusy(false);
        }
      }}
    >
      <h3 id={`${id}-title`} className="font-semibold">
        {t("curate.import.title")}
      </h3>
      <p className="text-sm text-muted">{t("curate.import.help")}</p>
      <label htmlFor={`${id}-path`} className="font-semibold">
        {t("curate.import.path")}
      </label>
      <div className="flex flex-wrap gap-2">
        <input id={`${id}-path`} className="field min-w-0 flex-1 font-mono" value={path} onChange={(e) => setPath(e.target.value)} spellCheck={false} required />
        <button type="submit" className="btn" disabled={busy || path.trim() === ""}>
          {t("curate.import.submit")}
        </button>
      </div>
      <ErrorText code={error} />
    </form>
  );
}

function ItemDetails({ item }: { item: AdminReviewItem }) {
  const { t, bytes } = useI18n();
  return (
    <details className="mt-1">
      <summary className="cursor-pointer text-sm text-accent">{t("curate.details")}</summary>
      <dl className="mt-2 grid gap-1 text-sm sm:grid-cols-[10rem_1fr]">
        <dt className="font-semibold text-muted">{t("curate.rightsStatement")}</dt>
        <dd>{item.rights_statement}</dd>
        <dt className="font-semibold text-muted">{t("curate.grants")}</dt>
        <dd>
          {item.grants.length === 0 ? (
            t("curate.none")
          ) : (
            <ul>
              {item.grants.map((g, i) => (
                <li key={i}>
                  <code>{g.actions.join(", ")}</code> → {g.audience}
                  {g.purposes?.length ? ` (${g.purposes.join(", ")})` : ""}
                  {g.valid_until ? ` · ${t("curate.until", { date: g.valid_until })}` : ""}
                </li>
              ))}
            </ul>
          )}
        </dd>
        <dt className="font-semibold text-muted">{t("curate.col.files")}</dt>
        <dd>
          <ul>
            {item.files.map((f) => (
              <li key={f.sha256} className="break-all">
                {f.label ?? f.media_type} · {bytes(f.bytes)} · <code className="text-xs">{f.sha256}</code>
              </li>
            ))}
          </ul>
        </dd>
        <dt className="font-semibold text-muted">{t("curate.col.findings")}</dt>
        <dd>
          <Findings findings={item.findings} />
        </dd>
      </dl>
    </details>
  );
}

export function ReviewView({ slug }: { slug: string }) {
  const { t, tx, bytes, language, dateTime, locale } = useI18n();
  const { session, overview } = useCurate();
  const [queue, setQueue] = useState<(typeof QUEUES)[number]>("staged,held");
  const items = useAdminApi<AdminReviewItems>(`/collections/${enc(slug)}/items?state=${queue}`);
  const [deciding, setDeciding] = useState<{ item: AdminReviewItem; decision: Decision } | null>(null);
  const [withdrawing, setWithdrawing] = useState<AdminReviewItem | null>(null);
  const [comparing, setComparing] = useState<AdminReviewItem | null>(null);
  const [reason, setReason] = useState("");
  const [reasonCode, setReasonCode] = useState<(typeof WITHDRAW_CODES)[number]>("PUBLISHED_IN_ERROR");
  const [result, setResult] = useState<string | null>(null);
  const [imported, setImported] = useState<AdminImportSummary | null>(null);
  const id = useId();
  const col = overview?.collections.find((c) => c.slug === slug);
  const reviewer = col?.relation.includes("reviewer") ?? false;
  const curator = col?.relation.includes("curator") ?? false;
  const queueLabel = { "staged,held": "curate.queue.waiting", approved: "curate.queue.approved", published: "curate.queue.published", rejected: "curate.queue.rejected", withdrawn: "curate.queue.withdrawn" } as const;
  const decisionLabel = { approve: t("curate.decision.approve"), hold: t("curate.decision.hold"), reject: t("curate.decision.reject") };
  const consequence = { approve: t("curate.decision.consequence.approve"), hold: t("curate.decision.consequence.hold"), reject: t("curate.decision.consequence.reject") };
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.review.title", { collection: col?.title ?? slug })}</Heading>
      {curator && (
        <ImportForm
          slug={slug}
          onDone={(summary) => {
            setImported(summary);
            setResult(t("curate.import.done", { count: summary.staged.length }));
            setQueue("staged,held");
            items.reload();
          }}
        />
      )}
      {imported && imported.rejected.length > 0 && (
        <div className="mt-3">
          <Notice tone="warn">
            <p className="font-semibold">{t("curate.import.rejected", { count: imported.rejected.length })}</p>
            <ul className="mt-1">
              {imported.rejected.map((r) => (
                <li key={r.key}>
                  {r.title}: <Findings findings={r.findings} />
                </li>
              ))}
            </ul>
          </Notice>
        </div>
      )}
      <Result message={result} />
      <div className="mt-4 flex flex-wrap items-center gap-2">
        <label htmlFor={`${id}-queue`} className="font-semibold">
          {t("curate.queue")}
        </label>
        <select id={`${id}-queue`} className="field w-auto" value={queue} onChange={(e) => setQueue(e.target.value as (typeof QUEUES)[number])}>
          {QUEUES.map((q) => (
            <option key={q} value={q}>
              {t(queueLabel[q])}
            </option>
          ))}
        </select>
      </div>
      {items.loading && <Loading />}
      {items.error ? <ErrorState error={items.error} onRetry={items.reload} /> : null}
      {items.data && items.data.items.length === 0 && (
        <div className="mt-3">
          <Notice>{t("curate.review.empty")}</Notice>
        </div>
      )}
      {items.data && items.data.items.length > 0 && (
        <Table
          caption={t("curate.review.caption", { count: items.data.total })}
          head={[t("curate.col.title"), t("curate.col.language"), t("curate.col.files"), t("curate.col.rights"), t("curate.col.importedBy"), t("curate.col.state"), t("curate.col.actions")]}
        >
          {items.data.items.map((item) => {
            const size = item.files.reduce((sum, f) => sum + f.bytes, 0);
            const canDecide = reviewer && (item.state === "staged" || item.state === "held");
            const canHold = reviewer && item.state === "approved";
            const canWithdraw = (curator || reviewer) && ["approved", "published", "held"].includes(item.state);
            return (
              <tr key={item.item_id}>
                <th scope="row" className={`${TD} min-w-48 text-left font-semibold`}>
                  {item.state === "published" ? <Link href={editionHref(locale, slug, item.edition_id)}>{item.title}</Link> : item.title}
                  <ItemDetails item={item} />
                </th>
                <td className={TD}>{language(item.language)}</td>
                <td className={`${TD} whitespace-nowrap`}>{t("curate.files", { count: item.files.length, size: bytes(size) })}</td>
                <td className={TD}>
                  <code>{item.rights_basis}</code>
                  {item.findings.some((f) => f.severity !== "info") && <span className="badge ml-2">{t("curate.findings", { count: item.findings.length })}</span>}
                </td>
                <td className={TD}>{item.imported_by}</td>
                <td className={TD}>
                  {tx(`curate.state.${item.state}`, item.state)}
                  <br />
                  <span className="text-xs text-muted">{dateTime(item.updated)}</span>
                </td>
                <td className={TD}>
                  <div className="flex flex-wrap gap-1">
                    {canDecide &&
                      (["approve", "hold", "reject"] as const)
                        .filter((d) => !(d === "hold" && item.state === "held"))
                        .map((d) => (
                          <button
                            key={d}
                            type="button"
                            className={`btn btn-sm ${d === "approve" ? "btn-primary" : ""}`}
                            onClick={() => {
                              setReason("");
                              setDeciding({ item, decision: d });
                            }}
                            aria-label={`${decisionLabel[d]}: ${item.title}`}
                          >
                            {decisionLabel[d]}
                          </button>
                        ))}
                    {canHold && (
                      <button type="button" className="btn btn-sm" onClick={() => setDeciding({ item, decision: "hold" })} aria-label={`${decisionLabel.hold}: ${item.title}`}>
                        {decisionLabel.hold}
                      </button>
                    )}
                    {canWithdraw && (
                      <button type="button" className="btn btn-sm" onClick={() => setWithdrawing(item)} aria-label={`${t("curate.withdraw")}: ${item.title}`}>
                        {t("curate.withdraw")}
                      </button>
                    )}
                    <button type="button" className="btn btn-sm" onClick={() => setComparing(item)} aria-label={`${t("curate.compare")}: ${item.title}`}>
                      {t("curate.compare")}
                    </button>
                  </div>
                </td>
              </tr>
            );
          })}
        </Table>
      )}
      {deciding && (
        <ActionDialog
          open
          title={t("curate.decision.title", { decision: decisionLabel[deciding.decision], title: deciding.item.title })}
          consequences={[consequence[deciding.decision]]}
          critical={false}
          submitLabel={decisionLabel[deciding.decision]}
          canSubmit={reason.trim() !== ""}
          onClose={() => setDeciding(null)}
          onSubmit={async () => {
            const record = await adminSend<AdminDecisionRecord>("POST", `/items/${enc(deciding.item.item_id)}/decision`, session.csrf, { decision: deciding.decision, reason: reason.trim() });
            setResult(t("curate.decision.done", { title: deciding.item.title, state: tx(`curate.state.${record.new_state}`, record.new_state) }));
            items.reload();
          }}
        >
          <label htmlFor={`${id}-reason`} className="font-semibold">
            {t("curate.decision.reason")}
          </label>
          <textarea id={`${id}-reason`} className="field" rows={3} value={reason} onChange={(e) => setReason(e.target.value)} required />
        </ActionDialog>
      )}
      {comparing && (
        <CompareDialog
          item={comparing}
          slug={slug}
          onClose={() => setComparing(null)}
          onChanged={(message) => {
            setResult(message);
            items.reload();
          }}
        />
      )}
      {withdrawing && (
        <ActionDialog
          open
          title={t("curate.withdraw.title", { title: withdrawing.title })}
          consequences={[t("curate.withdraw.consequence"), t("curate.withdraw.consequence2")]}
          critical
          submitLabel={t("curate.withdraw")}
          onClose={() => setWithdrawing(null)}
          onSubmit={async (confirm) => {
            await adminSend("POST", `/editions/${enc(withdrawing.edition_id)}/withdraw`, session.csrf, { reason_code: reasonCode }, confirm);
            setResult(t("curate.withdraw.done", { title: withdrawing.title }));
            items.reload();
          }}
        >
          <label htmlFor={`${id}-code`} className="font-semibold">
            {t("curate.withdraw.reason")}
          </label>
          <select id={`${id}-code`} className="field" value={reasonCode} onChange={(e) => setReasonCode(e.target.value as (typeof WITHDRAW_CODES)[number])}>
            {WITHDRAW_CODES.map((c) => (
              <option key={c} value={c}>
                {t(`curate.withdraw.code.${c}`)}
              </option>
            ))}
          </select>
        </ActionDialog>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// Release preview and publication
// ---------------------------------------------------------------------------------------------

function EditionTable({ caption, lines, slug, linkTo }: { caption: string; lines: AdminEditionLine[]; slug: string; linkTo: boolean }) {
  const { t, language, locale } = useI18n();
  if (lines.length === 0) return null;
  return (
    <Table caption={caption} head={[t("curate.col.title"), t("curate.col.language"), t("curate.col.edition")]}>
      {lines.map((e) => (
        <tr key={e.edition_id}>
          <th scope="row" className={`${TD} text-left font-semibold`}>
            {linkTo ? <Link href={editionHref(locale, slug, e.edition_id)}>{e.title}</Link> : e.title}
          </th>
          <td className={TD}>{language(e.language)}</td>
          <td className={TD}>
            <code className="text-xs">{e.edition_id}</code>
          </td>
        </tr>
      ))}
    </Table>
  );
}

export function ReleaseView({ slug }: { slug: string }) {
  const { t, number, bytes, list } = useI18n();
  const { session } = useCurate();
  const preview = useAdminApi<AdminReleasePreview>(`/collections/${enc(slug)}/release-preview`);
  const [open, setOpen] = useState(false);
  const [result, setResult] = useState<string | null>(null);
  const id = useId();
  const code = errorCode(preview.error);
  const p = preview.data;
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.release.title")}</Heading>
      <Result message={result} />
      {preview.loading && <Loading />}
      {code === "NOTHING_TO_RELEASE" && (
        <div className="mt-3">
          <Notice>{t("curate.release.nothing")}</Notice>
        </div>
      )}
      {code === "ROLE_REQUIRED" && (
        <div className="mt-3">
          <Notice>{t("curate.release.notCurator")}</Notice>
        </div>
      )}
      {preview.error && code !== "NOTHING_TO_RELEASE" && code !== "ROLE_REQUIRED" ? <ErrorState error={preview.error} onRetry={preview.reload} /> : null}
      {p && (
        <>
          <dl className="card mt-3 grid gap-2 p-4 text-sm sm:grid-cols-[16rem_1fr]">
            <dt className="font-semibold text-muted">{t("curate.release.sequence")}</dt>
            <dd>
              {number(p.summary.sequence)}
              {p.previous_sequence ? ` (${t("curate.release.after", { sequence: number(p.previous_sequence) })})` : ""}
            </dd>
            <dt className="font-semibold text-muted">{t("curate.release.editions")}</dt>
            <dd>{number(p.summary.editions)}</dd>
            <dt className="font-semibold text-muted">{t("curate.release.objects")}</dt>
            <dd>{t("curate.release.objectsValue", { count: p.summary.objects_included, size: bytes(p.summary.bytes_included) })}</dd>
            <dt className="font-semibold text-muted">{t("curate.release.metadataOnly")}</dt>
            <dd>{number(p.summary.metadata_only.length)}</dd>
            <dt className="font-semibold text-muted">{t("curate.release.withdrawn")}</dt>
            <dd>{number(p.summary.withdrawn)}</dd>
            <dt className="font-semibold text-muted">{t("curate.col.rule")}</dt>
            <dd>{t("curate.rule", { threshold: p.threshold, count: p.custodians.length })}</dd>
          </dl>
          {p.added.length + p.changed.length + p.removed.length + p.policy_changes.length === 0 && (
            <div className="mt-3">
              <Notice>{t("curate.release.unchanged")}</Notice>
            </div>
          )}
          <EditionTable caption={t("curate.release.added", { count: p.added.length })} lines={p.added} slug={slug} linkTo={false} />
          <EditionTable caption={t("curate.release.changed", { count: p.changed.length })} lines={p.changed} slug={slug} linkTo />
          <EditionTable caption={t("curate.release.removed", { count: p.removed.length })} lines={p.removed} slug={slug} linkTo={false} />
          <PolicyChanges changes={p.policy_changes} caption={t("curate.release.policyChanges", { count: p.policy_changes.length })} />
          {p.summary.not_listed.length > 0 && (
            <div className="mt-3">
              <Notice tone="warn">
                <p className="font-semibold">{t("curate.release.notListed", { count: p.summary.not_listed.length })}</p>
                <Findings findings={p.summary.not_listed} />
              </Notice>
            </div>
          )}
          <div className="mt-4 flex flex-col items-start gap-2">
            <p>
              {t(`curate.release.outcome.${p.outcome}`, { sequence: number(p.summary.sequence), threshold: number(p.threshold), custodians: list(p.custodians) })}
            </p>
            <button type="button" className="btn btn-primary" onClick={() => setOpen(true)}>
              {t(p.outcome === "proposal" ? "curate.release.propose" : "curate.release.sign", { sequence: number(p.summary.sequence) })}
            </button>
          </div>
          <ActionDialog
            open={open}
            title={t(p.outcome === "proposal" ? "curate.release.propose" : "curate.release.sign", { sequence: number(p.summary.sequence) })}
            consequences={
              p.outcome === "proposal"
                ? [t("curate.release.consequence.proposal", { threshold: number(p.threshold) }), t("curate.release.consequence.signed", { sequence: number(p.summary.sequence) })]
                : [t("curate.release.consequence.signed", { sequence: number(p.summary.sequence) }), t("curate.release.consequence.served")]
            }
            critical
            submitLabel={t(p.outcome === "proposal" ? "curate.release.propose" : "curate.release.sign", { sequence: number(p.summary.sequence) })}
            onClose={() => setOpen(false)}
            onSubmit={async (confirm) => {
              const r = await adminSend<AdminReleaseOutcome>("POST", `/collections/${enc(slug)}/releases`, session.csrf, {}, confirm);
              setResult(
                r.outcome === "published"
                  ? t("curate.release.published", { sequence: number(r.release.sequence), sha256: r.release.sha256 })
                  : t("curate.release.proposed", { id: r.proposal.proposal_id }),
              );
              preview.reload();
            }}
          />
        </>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// Proposals
// ---------------------------------------------------------------------------------------------

export function ProposalsView() {
  const { t, number, dateTime, list, tx } = useI18n();
  const { session } = useCurate();
  const proposals = useAdminApi<AdminProposals>("/proposals");
  const [signing, setSigning] = useState<AdminProposal | null>(null);
  const [discarding, setDiscarding] = useState<AdminProposal | null>(null);
  const [reason, setReason] = useState("");
  const [result, setResult] = useState<string | null>(null);
  const id = useId();
  const needed = (p: AdminProposal) => {
    const counting = p.signers.filter((s) => s.counts && p.requirement.custodians.includes(s.name)).length;
    return Math.max(0, p.requirement.threshold - counting) + p.requirement.must_sign.filter((m) => !p.signers.some((s) => s.name === m)).length;
  };
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.proposals.title")}</Heading>
      <Result message={result} />
      {proposals.loading && <Loading />}
      {proposals.error ? <ErrorState error={proposals.error} onRetry={proposals.reload} /> : null}
      {proposals.data && proposals.data.proposals.length === 0 && (
        <div className="mt-3">
          <Notice>{t("curate.proposals.empty")}</Notice>
        </div>
      )}
      {proposals.data && proposals.data.proposals.length > 0 && (
        <Table
          caption={t("curate.proposals.caption", { count: proposals.data.proposals.length })}
          head={[t("curate.col.proposal"), t("curate.col.collection"), t("curate.col.opened"), t("curate.col.signatures"), t("curate.col.status"), t("curate.col.actions")]}
        >
          {proposals.data.proposals.map((p) => {
            const mine = p.signers.some((s) => s.name === session.identity);
            const missing = needed(p);
            return (
              <tr key={p.proposal_id}>
                <th scope="row" className={`${TD} text-left font-semibold`}>
                  {tx(`curate.proposal.kind.${p.kind}`, p.kind)}
                  {p.sequence ? ` ${number(p.sequence)}` : ""}
                  <br />
                  <code className="text-xs font-normal">{p.proposal_id}</code>
                </th>
                <td className={TD}>{p.collection}</td>
                <td className={TD}>
                  {p.opened_by}
                  <br />
                  <span className="text-xs text-muted">{dateTime(p.opened)}</span>
                </td>
                <td className={TD}>{p.signers.length ? list(p.signers.map((s) => s.name)) : t("curate.none")}</td>
                <td className={TD}>{p.satisfied ? t("curate.proposal.ruleMet") : t("curate.proposal.needed", { count: missing })}</td>
                <td className={TD}>
                  <div className="flex flex-wrap gap-1">
                    {!mine && (
                      <button type="button" className="btn btn-sm btn-primary" onClick={() => setSigning(p)} aria-label={`${t("curate.proposal.sign")}: ${p.proposal_id}`}>
                        {t("curate.proposal.sign")}
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => {
                        setReason("");
                        setDiscarding(p);
                      }}
                      aria-label={`${t("curate.proposal.discard")}: ${p.proposal_id}`}
                    >
                      {t("curate.proposal.discard")}
                    </button>
                  </div>
                </td>
              </tr>
            );
          })}
        </Table>
      )}
      {signing && (
        <ActionDialog
          open
          title={t("curate.proposal.signTitle", { id: signing.proposal_id })}
          consequences={[t("curate.proposal.consequence.sign")]}
          critical
          submitLabel={t("curate.proposal.sign")}
          onClose={() => setSigning(null)}
          onSubmit={async (confirm) => {
            const r = await adminSend<AdminSignOutcome>("POST", `/proposals/${enc(signing.proposal_id)}/sign`, session.csrf, {}, confirm);
            setResult(r.release ? t("curate.release.published", { sequence: number(r.release.sequence), sha256: r.release.sha256 }) : t("curate.proposal.signed"));
            proposals.reload();
          }}
        />
      )}
      {discarding && (
        <ActionDialog
          open
          title={t("curate.proposal.discardTitle", { id: discarding.proposal_id })}
          consequences={[t("curate.proposal.consequence.discard")]}
          critical
          submitLabel={t("curate.proposal.discard")}
          canSubmit={reason.trim() !== ""}
          onClose={() => setDiscarding(null)}
          onSubmit={async (confirm) => {
            await adminSend("POST", `/proposals/${enc(discarding.proposal_id)}/discard`, session.csrf, { reason: reason.trim() }, confirm);
            setResult(t("curate.proposal.discarded"));
            proposals.reload();
          }}
        >
          <label htmlFor={`${id}-reason`} className="font-semibold">
            {t("curate.decision.reason")}
          </label>
          <textarea id={`${id}-reason`} className="field" rows={3} value={reason} onChange={(e) => setReason(e.target.value)} required />
        </ActionDialog>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// Rights cases
// ---------------------------------------------------------------------------------------------

const OUTCOMES = ["upheld", "partially-upheld", "rejected"] as const;
const ACTIONS = ["none", "withdraw", "correct", "reinstate"] as const;
// Which cases the list shows, by state (the API's `state` filter; empty means every state).
const CASE_FILTERS = { pending: "open,appealed", decided: "decided", closed: "closed", all: "" } as const;
type CaseFilter = keyof typeof CASE_FILTERS;

function CaseFile({ c }: { c: AdminCase }) {
  const { t, tx, dateTime } = useI18n();
  return (
    <div className="card mt-4 p-4">
      <h3 className="font-serif text-xl font-semibold">{t("curate.case.title", { id: c.case_id })}</h3>
      <p className="mt-1 text-sm text-muted">{t("curate.case.private")}</p>
      <dl className="mt-3 grid gap-2 text-sm sm:grid-cols-[12rem_1fr]">
        <dt className="font-semibold text-muted">{t("curate.col.target")}</dt>
        <dd>
          {c.target_title} <code className="text-xs">{c.target}</code>
        </dd>
        <dt className="font-semibold text-muted">{t("curate.case.summary")}</dt>
        <dd className="whitespace-pre-wrap">{c.summary}</dd>
        <dt className="font-semibold text-muted">{t("curate.case.reporter")}</dt>
        <dd>{c.redacted ? t("curate.case.redacted") : (c.reporter ?? t("curate.none"))}</dd>
        <dt className="font-semibold text-muted">{t("curate.col.restriction")}</dt>
        <dd>{c.restriction ? t("curate.case.restricted") : t("curate.none")}</dd>
      </dl>
      {c.pending_acknowledgments.length > 0 && (
        <div className="mt-3">
          <Notice>{t("curate.case.pendingAcks", { partners: c.pending_acknowledgments.join(", ") })}</Notice>
        </div>
      )}
      <h4 className="mt-4 font-semibold">{t("curate.case.history")}</h4>
      <ol className="mt-1 flex flex-col gap-1 text-sm">
        {c.entries.map((e) => {
          const detail = (e.detail ?? {}) as { partner?: unknown; automatic?: unknown; release?: { sequence?: unknown } };
          const kind = e.kind === "acknowledgment" && detail.automatic === true ? "acknowledgmentAutomatic" : e.kind;
          const vars = { partner: String(detail.partner ?? ""), sequence: Number(detail.release?.sequence ?? 0) };
          return (
            <li key={e.seq}>
              <span className="text-muted">{dateTime(e.at)}</span> · {e.actor === "-" ? t("curate.case.automatic") : e.actor} ·{" "}
              {tx(`curate.case.entry.${kind}`, e.kind, vars)}
            </li>
          );
        })}
      </ol>
    </div>
  );
}

export function CasesView({ slug }: { slug: string }) {
  const { t, tx, dateTime } = useI18n();
  const { session, overview } = useCurate();
  const [filter, setFilter] = useState<CaseFilter>("pending");
  const cases = useAdminApi<AdminCases>(`/collections/${enc(slug)}/cases?state=${CASE_FILTERS[filter]}`);
  const [selected, setSelected] = useState<string | null>(null);
  const [deciding, setDeciding] = useState<AdminCase | null>(null);
  const [form, setForm] = useState({ outcome: "rejected" as (typeof OUTCOMES)[number], action: "none" as (typeof ACTIONS)[number], reason: "", note: "", field: "", value: "", summary: "" });
  const [result, setResult] = useState<string | null>(null);
  const id = useId();
  const reviewer = overview?.collections.find((c) => c.slug === slug)?.relation.includes("reviewer") ?? false;
  const current = cases.data?.cases.find((c) => c.case_id === selected) ?? null;
  const correcting = form.action === "correct";
  const valid = form.reason.trim() !== "" && (!correcting || (form.field.trim() !== "" && form.value.trim() !== "" && form.summary.trim() !== ""));
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.cases.title")}</Heading>
      <Result message={result} />
      <div className="mt-4 flex flex-wrap items-center gap-2">
        <label htmlFor={`${id}-filter`} className="font-semibold">
          {t("curate.cases.filter")}
        </label>
        <select
          id={`${id}-filter`}
          className="field w-auto"
          value={filter}
          onChange={(e) => {
            setFilter(e.target.value as CaseFilter);
            setSelected(null);
          }}
        >
          {(Object.keys(CASE_FILTERS) as CaseFilter[]).map((f) => (
            <option key={f} value={f}>
              {t(`curate.cases.filter.${f}`)}
            </option>
          ))}
        </select>
      </div>
      {cases.loading && <Loading />}
      {cases.error ? <ErrorState error={cases.error} onRetry={cases.reload} /> : null}
      {cases.data && cases.data.cases.length === 0 && (
        <div className="mt-3">
          <Notice>{t(filter === "pending" ? "curate.cases.empty" : "curate.cases.emptyFilter")}</Notice>
        </div>
      )}
      {cases.data && cases.data.cases.length > 0 && (
        <Table
          caption={t("curate.cases.caption", { count: cases.data.cases.length })}
          head={[t("curate.col.case"), t("curate.col.kind"), t("curate.col.target"), t("curate.col.state"), t("curate.col.opened"), t("curate.col.actions")]}
        >
          {cases.data.cases.map((c) => (
            <tr key={c.case_id}>
              <th scope="row" className={`${TD} text-left font-semibold`}>
                <code className="text-xs">{c.case_id}</code>
              </th>
              <td className={TD}>{tx(`curate.caseKind.${c.kind}`, c.kind)}</td>
              <td className={TD}>
                {c.target_title}
                {c.restriction && <span className="badge ml-2">{t("curate.case.restricted")}</span>}
              </td>
              <td className={TD}>{tx(`curate.caseState.${c.state}`, c.state)}</td>
              <td className={TD}>
                {c.opened_by}
                <br />
                <span className="text-xs text-muted">{dateTime(c.opened)}</span>
              </td>
              <td className={TD}>
                <div className="flex flex-wrap gap-1">
                  <button
                    type="button"
                    className="btn btn-sm"
                    aria-pressed={selected === c.case_id}
                    onClick={() => setSelected(selected === c.case_id ? null : c.case_id)}
                    aria-label={`${t("curate.case.show")}: ${c.case_id}`}
                  >
                    {t("curate.case.show")}
                  </button>
                  {reviewer && (c.state === "open" || c.state === "appealed") && (
                    <button
                      type="button"
                      className="btn btn-sm btn-primary"
                      onClick={() => {
                        setForm({ outcome: "rejected", action: "none", reason: "", note: "", field: "", value: "", summary: "" });
                        setDeciding(c);
                      }}
                      aria-label={`${t("curate.case.decide")}: ${c.case_id}`}
                    >
                      {t("curate.case.decide")}
                    </button>
                  )}
                </div>
              </td>
            </tr>
          ))}
        </Table>
      )}
      {current && <CaseFile c={current} />}
      {deciding && (
        <ActionDialog
          open
          title={t("curate.case.decideTitle", { id: deciding.case_id })}
          consequences={[t(`curate.case.consequence.${form.action}`), t("curate.case.consequence.public")]}
          critical
          submitLabel={t("curate.case.decide")}
          canSubmit={valid}
          onClose={() => setDeciding(null)}
          onSubmit={async (confirm) => {
            const body = {
              outcome: form.outcome,
              action: form.action,
              reason: form.reason.trim(),
              ...(form.note.trim() ? { note: form.note.trim() } : {}),
              ...(correcting ? { field: form.field.trim(), value: form.value.trim(), summary: form.summary.trim() } : {}),
            };
            await adminSend("POST", `/cases/${enc(deciding.case_id)}/decision`, session.csrf, body, confirm);
            setResult(t("curate.case.decided"));
            cases.reload();
          }}
        >
          <div className="grid gap-3">
            <label className="flex flex-col gap-1">
              <span className="font-semibold">{t("curate.case.outcome")}</span>
              <select className="field" value={form.outcome} onChange={(e) => setForm({ ...form, outcome: e.target.value as (typeof OUTCOMES)[number] })}>
                {OUTCOMES.map((o) => (
                  <option key={o} value={o}>
                    {t(`case.outcome.${o}`)}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span className="font-semibold">{t("curate.case.action")}</span>
              <select className="field" value={form.action} onChange={(e) => setForm({ ...form, action: e.target.value as (typeof ACTIONS)[number] })}>
                {ACTIONS.map((a) => (
                  <option key={a} value={a}>
                    {t(`curate.case.action.${a}`)}
                  </option>
                ))}
              </select>
            </label>
            {correcting && (
              <>
                <label className="flex flex-col gap-1">
                  <span className="font-semibold">{t("curate.case.field")}</span>
                  <input className="field" value={form.field} onChange={(e) => setForm({ ...form, field: e.target.value })} required />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="font-semibold">{t("curate.case.value")}</span>
                  <input className="field" value={form.value} onChange={(e) => setForm({ ...form, value: e.target.value })} required />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="font-semibold">{t("curate.case.correctionSummary")}</span>
                  <input className="field" value={form.summary} onChange={(e) => setForm({ ...form, summary: e.target.value })} required />
                </label>
              </>
            )}
            <label className="flex flex-col gap-1">
              <span className="font-semibold">{t("curate.case.reason")}</span>
              <textarea className="field" rows={3} value={form.reason} onChange={(e) => setForm({ ...form, reason: e.target.value })} required />
            </label>
            <label className="flex flex-col gap-1">
              <span className="font-semibold">{t("curate.case.note")}</span>
              <textarea className="field" rows={2} value={form.note} onChange={(e) => setForm({ ...form, note: e.target.value })} />
            </label>
          </div>
        </ActionDialog>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// Custody and repair
// ---------------------------------------------------------------------------------------------

export function CustodyView({ slug }: { slug: string | null }) {
  const { t, tx, number, bytes, dateTime } = useI18n();
  const { session } = useCurate();
  const status = useAdminApi<AdminCustody>("/custody");
  const plan = useAdminApi<AdminRepairReport>(slug ? `/collections/${enc(slug)}/repair-plan` : null);
  const [open, setOpen] = useState(false);
  const [result, setResult] = useState<string | null>(null);
  const id = useId();
  const s = status.data;
  const when = (v: string | null) => (v ? dateTime(v) : t("curate.never"));
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.custody.title")}</Heading>
      <Result message={result} />
      {status.loading && <Loading />}
      {status.error ? <ErrorState error={status.error} onRetry={status.reload} /> : null}
      {s && (
        <dl className="card mt-3 grid gap-2 p-4 text-sm sm:grid-cols-[16rem_1fr]">
          <dt className="font-semibold text-muted">{t("curate.custody.objects")}</dt>
          <dd>{t("curate.custody.objectsValue", { count: s.objects, size: bytes(s.bytes) })}</dd>
          <dt className="font-semibold text-muted">{t("curate.custody.neverVerified")}</dt>
          <dd>{number(s.never_verified)}</dd>
          <dt className="font-semibold text-muted">{t("curate.custody.due", { days: number(s.max_age_days) })}</dt>
          <dd>{number(s.due)}</dd>
          <dt className="font-semibold text-muted">{t("curate.custody.damaged")}</dt>
          <dd className={s.damaged > 0 ? "font-semibold text-error" : ""}>{number(s.damaged)}</dd>
          <dt className="font-semibold text-muted">{t("curate.custody.oldest")}</dt>
          <dd>{when(s.oldest_verified)}</dd>
          <dt className="font-semibold text-muted">{t("curate.custody.lastScrub")}</dt>
          <dd>{when(s.last_scrub)}</dd>
          <dt className="font-semibold text-muted">{t("curate.custody.lastRepair")}</dt>
          <dd>{when(s.last_repair)}</dd>
          <dt className="font-semibold text-muted">{t("curate.custody.quarantined")}</dt>
          <dd>{number(s.quarantined)}</dd>
        </dl>
      )}
      {slug && (
        <section aria-labelledby={`${id}-plan`} className="mt-6">
          <h3 id={`${id}-plan`} className="font-serif text-xl font-semibold">
            {t("curate.repair.title", { collection: slug })}
          </h3>
          <p className="mt-1 text-sm text-muted">{t("curate.repair.help")}</p>
          {plan.loading && <Loading label={t("curate.repair.reading")} />}
          {plan.error ? <ErrorState error={plan.error} onRetry={plan.reload} /> : null}
          {plan.data && plan.data.actions.length === 0 && (
            <div className="mt-3">
              <Notice tone="ok">{t("curate.repair.valid", { count: plan.data.checked })}</Notice>
            </div>
          )}
          {plan.data && plan.data.actions.length > 0 && (
            <>
              <Table
                caption={t("curate.repair.caption", { count: plan.data.actions.length })}
                head={[t("curate.col.priority"), t("curate.col.copy"), t("curate.col.problem"), t("curate.col.describedAs"), t("curate.col.source")]}
              >
                {plan.data.actions.map((a) => (
                  <tr key={`${a.location}-${a.path}`}>
                    <th scope="row" className={`${TD} text-left font-semibold`}>
                      {number(a.rank)} · {tx(`curate.priority.${a.priority}`, a.priority)}
                    </th>
                    <td className={TD}>
                      {tx(`curate.location.${a.location}`, a.location)}
                      <br />
                      <code className="break-all text-xs">{a.path}</code>
                    </td>
                    <td className={TD}>{tx(`curate.problem.${a.problem}`, a.problem)}</td>
                    <td className={TD}>{a.described_as.join("; ")}</td>
                    <td className={TD}>{a.source ? <code className="break-all text-xs">{a.source}</code> : t("curate.repair.noSource")}</td>
                  </tr>
                ))}
              </Table>
              <p className="mt-2 text-sm">{t("curate.repair.bytes", { size: bytes(plan.data.bytes_to_write), required: bytes(plan.data.space_required) })}</p>
              <button type="button" className="btn btn-primary mt-2" onClick={() => setOpen(true)}>
                {t("curate.repair.run")}
              </button>
              <ActionDialog
                open={open}
                title={t("curate.repair.run")}
                consequences={[t("curate.repair.consequence"), t("curate.repair.consequence2")]}
                critical={false}
                submitLabel={t("curate.repair.run")}
                onClose={() => setOpen(false)}
                onSubmit={async () => {
                  const r = await adminSend<AdminRepairReport>("POST", `/collections/${enc(slug)}/repairs`, session.csrf, {});
                  setResult(t("curate.repair.done", { outcome: tx(`curate.repair.outcome.${r.outcome}`, r.outcome) }));
                  plan.reload();
                  status.reload();
                }}
              />
            </>
          )}
        </section>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// Audit log
// ---------------------------------------------------------------------------------------------

const LIMITS = [50, 100, 500] as const;

export function AuditView() {
  const { t, dateTime, number } = useI18n();
  const [limit, setLimit] = useState<(typeof LIMITS)[number]>(100);
  const events = useAdminApi<AdminEvents>(`/events?limit=${limit}`);
  const id = useId();
  const time = (at: string) => (/^\d{4}-\d{2}-\d{2}T/.test(at) ? dateTime(at) : at);
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.audit.title")}</Heading>
      <p className="mt-1 text-sm text-muted">{t("curate.audit.help")}</p>
      <div className="mt-3 flex flex-wrap items-center gap-2">
        <label htmlFor={`${id}-limit`} className="font-semibold">
          {t("curate.audit.limit")}
        </label>
        <select id={`${id}-limit`} className="field w-auto" value={limit} onChange={(e) => setLimit(Number(e.target.value) as (typeof LIMITS)[number])}>
          {LIMITS.map((l) => (
            <option key={l} value={l}>
              {number(l)}
            </option>
          ))}
        </select>
      </div>
      {events.loading && <Loading />}
      {events.error ? <ErrorState error={events.error} onRetry={events.reload} /> : null}
      {events.data && (
        <Table
          caption={t("curate.audit.caption", { count: events.data.events.length })}
          head={[t("curate.col.time"), t("curate.col.actor"), t("curate.col.event"), t("curate.col.subject"), t("curate.col.outcome"), t("curate.col.detail")]}
        >
          {events.data.events.map((e) => (
            <tr key={e.seq}>
              <th scope="row" className={`${TD} whitespace-nowrap text-left font-normal`}>
                {time(e.at)}
              </th>
              <td className={TD}>{e.actor}</td>
              <td className={TD}>
                <code>{e.kind}</code>
              </td>
              <td className={TD}>
                <code className="break-all text-xs">{e.subject}</code>
              </td>
              <td className={TD}>
                <code>{e.outcome}</code>
              </td>
              <td className={TD}>
                <code className="break-all text-xs">{JSON.stringify(e.detail)}</code>
              </td>
            </tr>
          ))}
        </Table>
      )}
    </section>
  );
}
