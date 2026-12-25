"use client";

import Link from "next/link";
import { useId, useState, type ReactNode } from "react";
import { adminSend } from "@/lib/admin";
import { useI18n } from "@/lib/i18n";
import type { AdminPlacement, AdminPlacementCollection, AdminPlacementCopy, AdminPlacementPriority, AdminPlacementStep, AdminPlacementValues } from "@/lib/types";
import { ErrorState, Loading, Notice } from "../ui";
import { ActionDialog, Command, useAdminApi, useCurate } from "./CurateView";
import { Heading, Result, TD, Table } from "./parts";

/** The storage layer's name for this node's operator until `4eve node init` declares one. */
const UNDECLARED = "this node's operator (undeclared)";
const THIS_NODE = "this node";
const MEDIUM = "medium:";

/** Holders, operators and failure domains in the interface language. */
function useNames(copies: AdminPlacementCopy[] = []) {
  const { t, tx } = useI18n();
  const operator = (o?: string) => (!o || o === UNDECLARED ? t("curate.placement.operatorUndeclared") : o);
  const holder = (h?: string, o?: string) => {
    if (!h || h === THIS_NODE) return t("curate.placement.thisNode");
    if (h.startsWith(MEDIUM)) return t("curate.placement.medium", { label: h.slice(MEDIUM.length) });
    const known = o ?? copies.find((c) => c.holder === h)?.operator;
    return known ? t("curate.placement.peer", { operator: operator(known), node: h }) : t("curate.placement.peerUnnamed", { node: h });
  };
  const domain = (d?: string) => (d ? tx(`curate.placement.domain.${d}`, d) : "");
  const vars = (v: AdminPlacementValues = {}) => ({
    holder: holder(v.holder, v.operator),
    operator: operator(v.operator),
    domain: domain(v.domain),
    value: v.value === UNDECLARED ? operator(v.value) : (v.value ?? ""),
    count: v.count ?? 0,
    have: v.have ?? 0,
    target: v.target ?? 0,
    limit: v.limit ?? 0,
  });
  return { operator, holder, domain, vars };
}

const STATUS_TONE: Record<AdminPlacementCollection["status"], string> = {
  healthy: "",
  below_target: "text-warn",
  critical: "text-error",
  last_verified_copy: "text-error",
  unknown: "text-error",
};

const COPY_TONE: Partial<Record<AdminPlacementCopy["state"], string>> = {
  corrupt: "font-semibold text-error",
  lost: "font-semibold text-error",
  inaccessible: "font-semibold text-warn",
  expired: "font-semibold text-warn",
  stale: "font-semibold text-warn",
  reported: "font-semibold text-warn",
};

type GoKey = "curate.placement.go.custody" | "curate.placement.go.export" | "curate.placement.go.media";

/** A link to the section of the workspace where a step is taken, for this collection. */
function GoTo({ view, label, collection }: { view: "custody" | "export"; label: GoKey; collection: AdminPlacementCollection }) {
  const { t } = useI18n();
  const { link } = useCurate();
  return (
    <Link href={link(view, collection.name)} className="font-semibold">
      {t(label)}
    </Link>
  );
}

/** Steps that a new copy elsewhere answers, and the step that a new offline copy answers. */
const NEW_COPY = new Set<AdminPlacementStep["step"]>(["single_loss", "more_copies", "more_operators", "more_sites"]);

/** What to do about one step: here, in another section, or on this computer's command line. */
function Next({ step, collection }: { step: AdminPlacementStep; collection: AdminPlacementCollection }) {
  const { t } = useI18n();
  const holder = step.values?.holder ?? "";
  switch (step.step) {
    case "repair_here":
      return <GoTo view="custody" label="curate.placement.go.custody" collection={collection} />;
    case "replace_medium":
      return <GoTo view="export" label="curate.placement.go.export" collection={collection} />;
    case "resync_here":
      return step.command ? <Command text={step.command} /> : null;
    case "not_verified":
      if (holder === THIS_NODE) return step.command ? <Command text={step.command} /> : null;
      if (holder.startsWith(MEDIUM)) return <GoTo view="custody" label="curate.placement.go.media" collection={collection} />;
      return <>{t("curate.placement.verifyPeer")}</>;
    default:
      return null;
  }
}

/** How a collection gets the copies its steps ask for: from this workspace, or from others. */
function NewCopies({ priority, collection }: { priority: AdminPlacementPriority; collection: AdminPlacementCollection }) {
  const { t } = useI18n();
  const elsewhere = priority.actions.some((a) => NEW_COPY.has(a.step));
  const offline = priority.actions.some((a) => a.step === "more_offline");
  return (
    <>
      {elsewhere && (
        <p className="mt-2">
          {collection.own ? (
            <>
              {t("curate.placement.share.own")} <GoTo view="export" label="curate.placement.go.export" collection={collection} />
            </>
          ) : (
            t("curate.placement.share.followed")
          )}
        </p>
      )}
      {offline && (
        <p className="mt-2">
          {collection.own ? (
            <>
              {t("curate.placement.offline.own")} <GoTo view="export" label="curate.placement.go.export" collection={collection} />
            </>
          ) : (
            t("curate.placement.offline.followed")
          )}
        </p>
      )}
    </>
  );
}

function Copies({ collection }: { collection: AdminPlacementCollection }) {
  const { t, tx, number, dateTime } = useI18n();
  const names = useNames(collection.copies);
  return (
    <Table
      caption={t("curate.placement.copies.caption", { count: collection.copies.length, name: collection.name })}
      head={[
        t("curate.placement.col.copy"),
        t("curate.placement.col.kind"),
        t("curate.col.state"),
        t("curate.placement.col.counts"),
        t("curate.placement.col.release"),
        t("curate.placement.col.verified"),
        t("curate.placement.col.checked"),
      ]}
    >
      {collection.copies.map((c) => {
        const peer = c.holder !== THIS_NODE && !c.holder.startsWith(MEDIUM);
        return (
          <tr key={c.holder}>
            <th scope="row" className={`${TD} text-left font-semibold`}>
              {peer ? names.operator(c.operator) : names.holder(c.holder)}
              {peer && (
                <>
                  <br />
                  <code className="break-all text-xs font-normal text-muted">{c.holder}</code>
                </>
              )}
            </th>
            <td className={TD}>{t(`curate.placement.kind.${c.kind}`)}</td>
            <td className={`${TD} ${COPY_TONE[c.state] ?? ""}`}>{tx(`curate.placement.state.${c.state}`, c.state)}</td>
            <td className={TD}>{c.counts ? t("curate.placement.yes") : t("curate.placement.no")}</td>
            <td className={TD}>{c.release ? t("curate.placement.release", { sequence: number(c.release.sequence) }) : "—"}</td>
            <td className={TD}>{c.verified_at ? dateTime(c.verified_at) : t("curate.never")}</td>
            <td className={TD}>{c.checked ? dateTime(c.checked) : "—"}</td>
          </tr>
        );
      })}
    </Table>
  );
}

/** One collection in the order of repairs: its status, why, what to do and where its copies are. */
function CollectionCard({ priority, collection }: { priority: AdminPlacementPriority; collection: AdminPlacementCollection }) {
  const { t, tx, number, bytes } = useI18n();
  const names = useNames(collection.copies);
  const id = useId();
  const policy = collection.policy;
  const of = (have: number, target: number) => t("curate.placement.of", { have: number(have), target: number(target) });
  const loss = priority.worst_single_loss;
  return (
    <li className="card p-4" aria-labelledby={id}>
      <h3 id={id} className="font-serif text-xl font-semibold">
        {t("curate.placement.rank", { rank: number(priority.rank), name: collection.name })}{" "}
        <span className={`ml-1 text-base font-semibold ${STATUS_TONE[collection.status]}`}>{tx(`curate.placement.status.${collection.status}`, collection.status)}</span>
      </h3>
      <p className="mt-1 text-sm text-muted">
        {collection.own ? t("curate.placement.own") : t("curate.placement.followed")} · {t("curate.placement.release", { sequence: number(collection.release.sequence) })}
      </p>
      <dl className="mt-3 grid gap-2 text-sm sm:grid-cols-[16rem_1fr]">
        <dt className="font-semibold text-muted">{t("curate.placement.verified")}</dt>
        <dd>{of(collection.verified_copies, policy.copies)}</dd>
        <dt className="font-semibold text-muted">{t("curate.placement.operators")}</dt>
        <dd>{of(collection.independent_operators, policy.operators)}</dd>
        {policy.sites !== undefined && (
          <>
            <dt className="font-semibold text-muted">{t("curate.placement.sites")}</dt>
            <dd>{of(collection.sites, policy.sites)}</dd>
          </>
        )}
        <dt className="font-semibold text-muted">{t("curate.placement.offline")}</dt>
        <dd>{of(collection.offline_copies, policy.offline_copies)}</dd>
        <dt className="font-semibold text-muted">{t("curate.placement.oldest")}</dt>
        <dd>
          {priority.oldest_verification_days === undefined
            ? t("curate.placement.neverVerified")
            : priority.oldest_verification_days === 0
              ? t("curate.placement.today")
              : t("curate.placement.days", { count: priority.oldest_verification_days })}
        </dd>
        <dt className="font-semibold text-muted">{t("curate.placement.worst")}</dt>
        <dd>
          {loss
            ? t("curate.placement.worstValue", {
                domain: names.domain(loss.domain),
                value: names.vars({ value: loss.value }).value,
                count: loss.verified_after,
                works: number(loss.works.recoverable),
                total: number(loss.works.total),
              })
            : t("curate.placement.worstNone")}
        </dd>
        <dt className="font-semibold text-muted">{t("curate.placement.unique")}</dt>
        <dd>{t("curate.placement.uniqueValue", { count: priority.unique_works, size: bytes(priority.unique_bytes) })}</dd>
      </dl>
      {collection.findings.length > 0 && (
        <>
          <h4 className="mt-4 font-semibold">{t("curate.placement.reasons")}</h4>
          <ul className="mt-1 list-disc pl-5">
            {collection.findings.map((f, i) => (
              <li key={`${f.code}-${i}`}>{tx(`curate.placement.finding.${f.code}`, collection.reasons[i] ?? f.code, names.vars(f.values))}</li>
            ))}
          </ul>
        </>
      )}
      <h4 className="mt-4 font-semibold">{t("curate.placement.steps")}</h4>
      {priority.actions.length === 0 ? (
        <p className="mt-1">{t("curate.placement.noSteps")}</p>
      ) : (
        <ol className="mt-1 flex list-decimal flex-col gap-2 pl-5">
          {priority.actions.map((step, i) => (
            <li key={`${step.step}-${i}`}>
              {tx(`curate.placement.step.${step.step}`, step.detail, names.vars(step.values))} <Next step={step} collection={collection} />
            </li>
          ))}
        </ol>
      )}
      <NewCopies priority={priority} collection={collection} />
      <Copies collection={collection} />
    </li>
  );
}

function ThisNode({ data }: { data: AdminPlacement }) {
  const { t, list, dateTime } = useI18n();
  const names = useNames();
  const id = useId();
  const domains = (d: Record<string, string>) => {
    const declared = Object.entries(d);
    return declared.length === 0 ? t("curate.placement.node.noDomains") : list(declared.map(([k, v]) => `${names.domain(k)}: ${v}`));
  };
  return (
    <section aria-labelledby={id} className="mt-4">
      <h3 id={id} className="font-serif text-xl font-semibold">
        {t("curate.placement.node.title")}
      </h3>
      {data.node ? (
        <dl className="card mt-2 grid gap-2 p-4 text-sm sm:grid-cols-[16rem_1fr]">
          <dt className="font-semibold text-muted">{t("curate.placement.node.operator")}</dt>
          <dd>{data.node.operator}</dd>
          <dt className="font-semibold text-muted">{t("curate.placement.node.id")}</dt>
          <dd>
            <code className="break-all">{data.node.node_id}</code>
          </dd>
          <dt className="font-semibold text-muted">{t("curate.placement.node.domains")}</dt>
          <dd>{domains(data.node.domains)}</dd>
        </dl>
      ) : (
        <div className="mt-2">
          <Notice tone="warn">
            <p>{t("curate.placement.node.none")}</p>
            <Command text={'4eve node init --operator "<name>" --domain provider=<provider> --domain site=<site> --url https://<host>/bundle/v1 --as <identity>'} />
          </Notice>
        </div>
      )}
      {data.peers.length === 0 ? (
        <div className="mt-3">
          <Notice>
            <p>{t("curate.placement.peers.none")}</p>
            <Command text="4eve peer add <node-card.json> --as <identity>" />
          </Notice>
        </div>
      ) : (
        <Table
          caption={t("curate.placement.peers.caption", { count: data.peers.length })}
          head={[t("curate.placement.node.operator"), t("curate.placement.node.domains"), t("curate.placement.peers.address"), t("curate.placement.peers.added")]}
        >
          {data.peers.map((p) => (
            <tr key={p.node_id}>
              <th scope="row" className={`${TD} text-left font-semibold`}>
                {p.operator}
                <br />
                <code className="break-all text-xs font-normal text-muted">{p.node_id}</code>
              </th>
              <td className={TD}>{domains(p.domains)}</td>
              <td className={TD}>{p.url ? <code className="break-all text-xs">{p.url}</code> : t("curate.placement.peers.noAddress")}</td>
              <td className={TD}>{t("curate.placement.peers.addedBy", { time: dateTime(p.added), identity: p.added_by })}</td>
            </tr>
          ))}
        </Table>
      )}
    </section>
  );
}

/** Copies across nodes: where every collection's verified copies are, against its copy targets. */
export function PlacementView() {
  const { t, list } = useI18n();
  const { session } = useCurate();
  const placement = useAdminApi<AdminPlacement>("/placement");
  const [open, setOpen] = useState(false);
  const [full, setFull] = useState(false);
  const [result, setResult] = useState<string | null>(null);
  const id = useId();
  const data = placement.data;
  const byId = new Map((data?.collections ?? []).map((c) => [c.collection_id, c]));
  const checkable = (data?.peers ?? []).some((p) => p.url);
  let body: ReactNode = null;
  if (data) {
    body = (
      <>
        <ThisNode data={data} />
        {checkable && (
          <button type="button" className="btn btn-primary mt-4" onClick={() => setOpen(true)}>
            {t("curate.placement.check")}
          </button>
        )}
        {data.plan.length === 0 ? (
          <div className="mt-4">
            <Notice>{t("curate.placement.none")}</Notice>
          </div>
        ) : (
          <ol className="mt-4 flex flex-col gap-4" aria-label={t("curate.placement.order")}>
            {data.plan.map((p) => {
              const collection = byId.get(p.collection_id);
              return collection ? <CollectionCard key={p.collection_id} priority={p} collection={collection} /> : null;
            })}
          </ol>
        )}
      </>
    );
  }
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.placement.title")}</Heading>
      <p className="mt-1 max-w-3xl text-sm text-muted">{t("curate.placement.help")}</p>
      <Result message={result} />
      {placement.loading && !data && <Loading />}
      {placement.error ? <ErrorState error={placement.error} onRetry={placement.reload} /> : null}
      {body}
      <ActionDialog
        open={open}
        title={t("curate.placement.check")}
        consequences={[t("curate.placement.check.consequence"), t("curate.placement.check.unknown")]}
        critical={false}
        submitLabel={t("curate.placement.check")}
        onClose={() => setOpen(false)}
        onSubmit={async () => {
          const r = await adminSend<AdminPlacement>("POST", "/placement/check", session.csrf, full ? { full: true } : {});
          const checks = r.checks ?? [];
          const unreachable = checks.filter((c) => !c.reachable).map((c) => c.operator);
          const answered = t("curate.placement.checked", { answered: checks.length - unreachable.length, count: checks.length });
          setResult(unreachable.length ? `${answered} ${t("curate.placement.checkedUnreachable", { nodes: list(unreachable) })}` : answered);
          placement.reload();
        }}
      >
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={full} onChange={(e) => setFull(e.target.checked)} />
          {t("curate.placement.check.full")}
        </label>
      </ActionDialog>
    </section>
  );
}
