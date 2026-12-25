"use client";

import { useId, useState, type FormEvent } from "react";
import { errorCode } from "@/lib/api";
import { adminSend } from "@/lib/admin";
import { useI18n } from "@/lib/i18n";
import type {
  AdminComparison,
  AdminCustodians,
  AdminDelegation,
  AdminDelegationRevocation,
  AdminRestoreReport,
  AdminGrouping,
  AdminHandoffOutcome,
  AdminPolicy,
  AdminPolicyChange,
  AdminPreservation,
  AdminReviewItem,
  AdminRevocation,
  AdminSignOutcome,
  AdminTrustExport,
} from "@/lib/types";
import { CopyButton, Dialog, ErrorState, Loading, Notice } from "../ui";
import { ActionDialog, useAdminApi, useCurate } from "./CurateView";
import { ErrorText, Heading, Result, TD, Table, enc } from "./parts";

const DAY_FIELDS = new Set(["preservation.verify_online_days", "preservation.verify_offline_days"]);

/** A policy value as readers of the interface understand it. */
function useSettingValue() {
  const { t, tx, number, language, list } = useI18n();
  return (field: string, value: unknown): string => {
    if (value === null || value === undefined || value === "") return t("curate.policy.notSet");
    if (field === "separation_of_duties") return t(value ? "curate.policy.required" : "curate.policy.notRequired");
    if (field === "languages" && Array.isArray(value)) return value.length ? list(value.map((v) => language(String(v)))) : t("curate.policy.notSet");
    if (field === "preservation.class") return tx(`curate.class.${String(value)}`, String(value));
    if (typeof value === "number") return DAY_FIELDS.has(field) ? t("curate.days", { count: value }) : number(value);
    return String(value);
  };
}

function useSettingLabel() {
  const { tx } = useI18n();
  return (field: string) => tx(`curate.setting.${field}`, field);
}

/** What a release or a draft changes in the collection's settings. */
export function PolicyChanges({ changes, caption }: { changes: AdminPolicyChange[]; caption: string }) {
  const { t } = useI18n();
  const value = useSettingValue();
  const label = useSettingLabel();
  if (changes.length === 0) return null;
  return (
    <Table caption={caption} head={[t("curate.policy.setting"), t("curate.policy.now"), t("curate.policy.next")]}>
      {changes.map((c) => (
        <tr key={c.field}>
          <th scope="row" className={`${TD} text-left font-semibold`}>
            {label(c.field)}
          </th>
          <td className={TD}>{value(c.field, c.before)}</td>
          <td className={TD}>{value(c.field, c.after)}</td>
        </tr>
      ))}
    </Table>
  );
}

// ---------------------------------------------------------------------------------------------
// Policy
// ---------------------------------------------------------------------------------------------

const optional = (v: string) => (v.trim() === "" ? undefined : Math.max(0, Math.trunc(Number(v))));

function NumberField({ label, value, onChange, optionalField, min = 0, id }: { label: string; value: string; onChange: (v: string) => void; optionalField?: boolean; min?: number; id: string }) {
  const { t } = useI18n();
  return (
    <div className="flex flex-col gap-1">
      <label htmlFor={id} className="font-semibold">
        {label}
      </label>
      <input
        id={id}
        className="field w-32 tabular-nums"
        type="number"
        inputMode="numeric"
        min={min}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        required={!optionalField}
        aria-describedby={optionalField ? `${id}-hint` : undefined}
      />
      {optionalField && (
        <span id={`${id}-hint`} className="text-xs text-muted">
          {t("curate.policy.optional")}
        </span>
      )}
    </div>
  );
}

type PresForm = Record<keyof Omit<AdminPreservation, "class">, string> & { class: AdminPreservation["class"] };

const toForm = (p: AdminPreservation): PresForm => ({
  class: p.class,
  copies: String(p.copies),
  operators: String(p.operators),
  sites: p.sites === undefined ? "" : String(p.sites),
  max_copies_per_operator: p.max_copies_per_operator === undefined ? "" : String(p.max_copies_per_operator),
  offline_copies: String(p.offline_copies),
  online_copies: p.online_copies === undefined ? "" : String(p.online_copies),
  verify_online_days: String(p.verify_online_days),
  verify_offline_days: String(p.verify_offline_days),
});

function PolicyForm({ slug, policy, editable, onSaved }: { slug: string; policy: AdminPolicy; editable: boolean; onSaved: (p: AdminPolicy) => void }) {
  const { t, tx } = useI18n();
  const { session, expired } = useCurate();
  const base = policy.draft?.settings ?? policy.active;
  const [description, setDescription] = useState(base.description ?? "");
  const [languages, setLanguages] = useState(base.languages.join(", "));
  const [succession, setSuccession] = useState(base.succession ?? "");
  const [separation, setSeparation] = useState(base.separation_of_duties);
  const [pres, setPres] = useState<PresForm>(toForm(base.preservation));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = useId();
  const label = useSettingLabel();
  const set = (key: keyof PresForm) => (v: string) => setPres((p) => ({ ...p, [key]: v }));
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const preservation: AdminPreservation = {
        class: pres.class,
        copies: Number(pres.copies),
        operators: Number(pres.operators),
        sites: optional(pres.sites),
        max_copies_per_operator: optional(pres.max_copies_per_operator),
        offline_copies: Number(pres.offline_copies),
        online_copies: optional(pres.online_copies),
        verify_online_days: Number(pres.verify_online_days),
        verify_offline_days: Number(pres.verify_offline_days),
      };
      const body = {
        description: description.trim() || null,
        languages: languages
          .split(",")
          .map((l) => l.trim())
          .filter(Boolean),
        succession: succession.trim() || null,
        separation_of_duties: separation,
        preservation,
      };
      onSaved(await adminSend<AdminPolicy>("PUT", `/collections/${enc(slug)}/policy`, session.csrf, body));
    } catch (e) {
      if (errorCode(e) === "ADMIN_SESSION_EXPIRED") expired();
      setError(errorCode(e));
    } finally {
      setBusy(false);
    }
  };
  const num = (key: keyof Omit<PresForm, "class">, optionalField = false, min = 0) => (
    <NumberField id={`${id}-${key}`} label={label(`preservation.${key}`)} value={pres[key]} onChange={set(key)} optionalField={optionalField} min={min} />
  );
  return (
    <form className="card mt-4 p-4" aria-labelledby={`${id}-title`} onSubmit={submit}>
      <h3 id={`${id}-title`} className="text-lg font-semibold">
        {t("curate.policy.edit")}
      </h3>
      {!editable && <p className="mt-1 text-sm text-muted">{t("curate.policy.readOnly")}</p>}
      <fieldset disabled={!editable || busy} className="mt-3 flex min-w-0 flex-col gap-4">
        <div className="flex flex-col gap-1">
          <label htmlFor={`${id}-description`} className="font-semibold">
            {label("description")}
          </label>
          <textarea id={`${id}-description`} className="field" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} />
        </div>
        <div className="flex flex-col gap-1">
          <label htmlFor={`${id}-languages`} className="font-semibold">
            {t("curate.policy.languages")}
          </label>
          <input id={`${id}-languages`} className="field max-w-md font-mono" value={languages} onChange={(e) => setLanguages(e.target.value)} spellCheck={false} />
        </div>
        <div className="flex flex-col gap-1">
          <label htmlFor={`${id}-succession`} className="font-semibold">
            {label("succession")}
          </label>
          <textarea id={`${id}-succession`} className="field" rows={3} value={succession} onChange={(e) => setSuccession(e.target.value)} />
        </div>
        <div className="flex items-start gap-2">
          <input id={`${id}-separation`} type="checkbox" className="mt-1 h-5 w-5" checked={separation} onChange={(e) => setSeparation(e.target.checked)} />
          <label htmlFor={`${id}-separation`}>{t("curate.policy.separation")}</label>
        </div>
        <fieldset className="flex min-w-0 flex-col gap-3 rounded-lg border border-line p-3">
          <legend className="px-1 font-semibold">{t("curate.policy.preservation")}</legend>
          <p className="text-sm text-muted">{t("curate.policy.preservationHelp")}</p>
          <div className="flex flex-wrap items-end gap-3">
            <div className="flex flex-col gap-1">
              <label htmlFor={`${id}-class`} className="font-semibold">
                {label("preservation.class")}
              </label>
              <select id={`${id}-class`} className="field w-auto" value={pres.class} onChange={(e) => setPres((p) => ({ ...p, class: e.target.value as PresForm["class"] }))}>
                {(["standard", "priority"] as const).map((c) => (
                  <option key={c} value={c}>
                    {tx(`curate.class.${c}`, c)}
                  </option>
                ))}
              </select>
            </div>
            <button type="button" className="btn btn-sm" onClick={() => setPres(toForm(policy.pilots[pres.class]))}>
              {t("curate.policy.usePilot")}
            </button>
          </div>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            {num("copies", false, 1)}
            {num("operators", false, 1)}
            {num("sites", true, 1)}
            {num("max_copies_per_operator", true, 1)}
            {num("offline_copies")}
            {num("online_copies", true)}
            {num("verify_online_days", false, 1)}
            {num("verify_offline_days", false, 1)}
          </div>
        </fieldset>
        <div>
          <button type="submit" className="btn btn-primary">
            {t("curate.policy.save")}
          </button>
        </div>
      </fieldset>
      <ErrorText code={error} />
    </form>
  );
}

function ReviewersForm({ slug, policy, editable, onSaved }: { slug: string; policy: AdminPolicy; editable: boolean; onSaved: (p: AdminPolicy) => void }) {
  const { t, list } = useI18n();
  const { session } = useCurate();
  const [chosen, setChosen] = useState<string[]>(policy.reviewers);
  const [open, setOpen] = useState(false);
  const id = useId();
  const changed = chosen.length !== policy.reviewers.length || chosen.some((r) => !policy.reviewers.includes(r));
  return (
    <section className="card mt-4 p-4" aria-labelledby={`${id}-title`}>
      <h3 id={`${id}-title`} className="text-lg font-semibold">
        {t("curate.reviewers.title")}
      </h3>
      <p className="mt-1 text-sm text-muted">{t("curate.reviewers.help")}</p>
      {policy.reviewer_candidates.length === 0 ? (
        <p className="mt-2">{t("curate.reviewers.none")}</p>
      ) : (
        <fieldset disabled={!editable} className="mt-2 flex min-w-0 flex-col gap-2">
          <legend className="sr-only">{t("curate.reviewers.title")}</legend>
          {policy.reviewer_candidates.map((name) => (
            <div key={name} className="flex items-center gap-2">
              <input
                id={`${id}-${name}`}
                type="checkbox"
                className="h-5 w-5"
                checked={chosen.includes(name)}
                onChange={(e) => setChosen((c) => (e.target.checked ? [...c, name] : c.filter((n) => n !== name)))}
              />
              <label htmlFor={`${id}-${name}`}>{name}</label>
            </div>
          ))}
          <div>
            <button type="button" className="btn" disabled={!changed} onClick={() => setOpen(true)}>
              {t("curate.reviewers.save")}
            </button>
          </div>
        </fieldset>
      )}
      <ActionDialog
        open={open}
        title={t("curate.reviewers.title")}
        consequences={[chosen.length ? t("curate.reviewers.consequence.some", { names: list(chosen) }) : t("curate.reviewers.consequence.any")]}
        critical={false}
        submitLabel={t("curate.reviewers.save")}
        onClose={() => setOpen(false)}
        onSubmit={async () => onSaved(await adminSend<AdminPolicy>("PUT", `/collections/${enc(slug)}/reviewers`, session.csrf, { reviewers: chosen }))}
      />
    </section>
  );
}

export function PolicyView({ slug }: { slug: string }) {
  const { t, number, dateTime, list, tx } = useI18n();
  const { session, overview } = useCurate();
  const policy = useAdminApi<AdminPolicy>(`/collections/${enc(slug)}/policy`);
  const [saved, setSaved] = useState<AdminPolicy | null>(null);
  const [result, setResult] = useState<string | null>(null);
  const [discarding, setDiscarding] = useState(false);
  const id = useId();
  const label = useSettingLabel();
  const value = useSettingValue();
  const col = overview?.collections.find((c) => c.slug === slug);
  const curator = col?.relation.includes("curator") ?? false;
  const p = saved ?? policy.data;
  const update = (next: AdminPolicy, message: string) => {
    setSaved(next);
    setResult(message);
  };
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.policy.title", { collection: col?.title ?? slug })}</Heading>
      <p className="mt-2 max-w-3xl">{t("curate.policy.intro")}</p>
      <Result message={result} />
      {!p && policy.loading && <Loading />}
      {!p && errorCode(policy.error) === "ROLE_REQUIRED" && (
        <div className="mt-3">
          <Notice>{t("curate.notStaff")}</Notice>
        </div>
      )}
      {!p && policy.error && errorCode(policy.error) !== "ROLE_REQUIRED" ? <ErrorState error={policy.error} onRetry={policy.reload} /> : null}
      {p && (
        <>
          <p className="mt-3">
            {p.published_in
              ? t("curate.policy.inEffect", { version: number(p.active.version), release: number(p.published_in) })
              : t("curate.policy.inEffectUnpublished", { version: number(p.active.version) })}{" "}
            {t("curate.rule", { threshold: p.threshold, count: p.custodians.length })}: {list(p.custodians)}.
          </p>
          {p.draft && (
            <div className="mt-3">
              <Notice tone="warn">
                <p className="font-semibold">{t("curate.policy.draft", { version: number(p.draft.settings.version), who: p.draft.updated_by, date: dateTime(p.draft.updated) })}</p>
                <p className="mt-1">{p.threshold > 1 ? t("curate.policy.next.custodians", { threshold: number(p.threshold) }) : t("curate.policy.next.release")}</p>
                {curator && (
                  <button type="button" className="btn btn-sm mt-2" onClick={() => setDiscarding(true)}>
                    {t("curate.policy.discard")}
                  </button>
                )}
              </Notice>
            </div>
          )}
          <PolicyChanges changes={p.changes} caption={t("curate.policy.changes", { count: p.changes.length })} />
          {p.notes.length > 0 && (
            <div className="mt-3">
              <Notice tone="warn">
                <p className="font-semibold">{t("curate.policy.notes", { class: tx(`curate.class.${(p.draft?.settings ?? p.active).preservation.class}`, "") })}</p>
                <ul className="mt-1 list-disc pl-5">
                  {p.notes.map((n) => (
                    <li key={n.field}>{t("curate.policy.note", { setting: label(n.field), value: value(n.field, n.value), pilot: value(n.field, n.pilot) })}</li>
                  ))}
                </ul>
              </Notice>
            </div>
          )}
          <PolicyForm
            key={`${p.draft?.settings.version ?? "active"}-${p.draft?.updated ?? ""}`}
            slug={slug}
            policy={p}
            editable={curator}
            onSaved={(next) => update(next, next.draft ? t("curate.policy.saved", { version: number(next.draft.settings.version) }) : t("curate.policy.unchangedSaved"))}
          />
          <ReviewersForm key={p.reviewers.join(",")} slug={slug} policy={p} editable={curator} onSaved={(next) => update(next, t("curate.reviewers.saved"))} />
          {p.draft && (
            <ActionDialog
              open={discarding}
              title={t("curate.policy.discardTitle", { version: number(p.draft.settings.version) })}
              consequences={[t("curate.policy.discardConsequence")]}
              critical={false}
              submitLabel={t("curate.policy.discard")}
              onClose={() => setDiscarding(false)}
              onSubmit={async () => update(await adminSend<AdminPolicy>("DELETE", `/collections/${enc(slug)}/policy/draft`, session.csrf), t("curate.policy.discarded"))}
            />
          )}
        </>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// Keys and custodians: rotation by handoff, custodian changes, revocation, delegation
// ---------------------------------------------------------------------------------------------

const REVOKE_CODES = ["KEY_COMPROMISED", "KEY_LOST", "CUSTODIAN_DEPARTED"] as const;
const UNDELEGATE_CODES = ["KEY_COMPROMISED", "DELEGATION_ENDED", "KEY_LOST"] as const;
type KeyAction = { kind: "handoff" } | { kind: "custodians" } | { kind: "revoke" } | { kind: "delegate" } | { kind: "undelegate"; delegation: AdminDelegation };

function Select({ label, value, onChange, options, id }: { label: string; value: string; onChange: (v: string) => void; options: [string, string][]; id: string }) {
  return (
    <div className="flex flex-col gap-1">
      <label htmlFor={id} className="font-semibold">
        {label}
      </label>
      <select id={id} className="field w-auto" value={value} onChange={(e) => onChange(e.target.value)}>
        {options.map(([v, text]) => (
          <option key={v} value={v}>
            {text}
          </option>
        ))}
      </select>
    </div>
  );
}

function plusDays(days: number): string {
  return new Date(Date.now() + days * 86_400_000).toISOString().slice(0, 10);
}

export function KeysView({ slug }: { slug: string }) {
  const { t, tx, number, dateTime, list } = useI18n();
  const { session, overview } = useCurate();
  const data = useAdminApi<AdminCustodians>(`/collections/${enc(slug)}/custodians`);
  const [action, setAction] = useState<KeyAction | null>(null);
  const [result, setResult] = useState<string | null>(null);
  const [to, setTo] = useState("");
  const [add, setAdd] = useState<string[]>([]);
  const [remove, setRemove] = useState<string[]>([]);
  const [threshold, setThreshold] = useState("1");
  const [who, setWho] = useState("");
  const [reason, setReason] = useState<string>(REVOKE_CODES[0]);
  const [until, setUntil] = useState(plusDays(90));
  const id = useId();
  const col = overview?.collections.find((c) => c.slug === slug);
  const curator = col?.relation.includes("curator") ?? false;
  const k = data.data;
  const title = col?.title ?? slug;
  const revocable = k ? [...k.custodians.map((c) => c.name).filter((n) => n !== session.identity), ...k.retired.map((r) => r.name)].filter((n) => !k.revoked.some((r) => r.name === n)) : [];
  const start = (a: KeyAction) => {
    if (!k) return;
    setTo(a.kind === "delegate" ? (k.publisher_candidates[0] ?? "") : (k.curator_candidates[0] ?? ""));
    setAdd([]);
    setRemove([]);
    setThreshold(String(k.threshold));
    setWho(revocable[0] ?? "");
    setReason(a.kind === "undelegate" ? UNDELEGATE_CODES[0] : REVOKE_CODES[0]);
    setUntil(plusDays(90));
    setAction(a);
  };
  const done = (message: string) => {
    setResult(message);
    data.reload();
  };
  const proposed = (id: string) => t("curate.keys.proposed", { id });
  const kindLabel = (kind: string) => tx(`curate.keys.kind.${kind}`, kind);
  const reasonOptions = (codes: readonly string[]): [string, string][] => codes.map((c) => [c, tx(`curate.reason.${c}`, c)]);
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.keys.title", { collection: title })}</Heading>
      <p className="mt-2 max-w-3xl">{t("curate.keys.intro")}</p>
      <Result message={result} />
      {!k && data.loading && <Loading />}
      {errorCode(data.error) === "ROLE_REQUIRED" && (
        <div className="mt-3">
          <Notice>{t("curate.notStaff")}</Notice>
        </div>
      )}
      {data.error && errorCode(data.error) !== "ROLE_REQUIRED" ? <ErrorState error={data.error} onRetry={data.reload} /> : null}
      {k && (
        <>
          <p className="mt-3 font-semibold">{t("curate.rule", { threshold: k.threshold, count: k.custodians.length })}</p>
          <Table caption={t("curate.keys.custodians", { count: k.custodians.length })} head={[t("curate.col.name"), t("curate.col.key"), t("curate.col.held")]}>
            {k.custodians.map((c) => (
              <tr key={c.key_id}>
                <th scope="row" className={`${TD} text-left font-semibold`}>
                  {c.name}
                </th>
                <td className={TD}>
                  <code className="break-all text-xs">{c.key_id}</code>
                </td>
                <td className={TD}>{kindLabel(c.kind)}</td>
              </tr>
            ))}
          </Table>
          {k.retired.length > 0 && (
            <Table caption={t("curate.keys.retired", { count: k.retired.length })} head={[t("curate.col.name"), t("curate.col.key"), t("curate.col.validUntil")]}>
              {k.retired.map((r) => (
                <tr key={`${r.key_id}-${r.until}`}>
                  <th scope="row" className={`${TD} text-left font-semibold`}>
                    {r.name}
                  </th>
                  <td className={TD}>
                    <code className="break-all text-xs">{r.key_id}</code>
                  </td>
                  <td className={TD}>{dateTime(r.until)}</td>
                </tr>
              ))}
            </Table>
          )}
          {k.revoked.length > 0 && (
            <Table caption={t("curate.keys.revoked", { count: k.revoked.length })} head={[t("curate.col.name"), t("curate.col.key"), t("curate.col.revokedAt"), t("curate.col.reason")]}>
              {k.revoked.map((r) => (
                <tr key={`${r.key_id}-${r.at}`}>
                  <th scope="row" className={`${TD} text-left font-semibold`}>
                    {r.name}
                  </th>
                  <td className={TD}>
                    <code className="break-all text-xs">{r.key_id}</code>
                  </td>
                  <td className={TD}>{dateTime(r.at)}</td>
                  <td className={TD}>{tx(`curate.reason.${r.reason_code}`, r.reason_code)}</td>
                </tr>
              ))}
            </Table>
          )}
          {k.delegations.length > 0 && (
            <Table
              caption={t("curate.keys.delegations", { count: k.delegations.length })}
              head={[t("curate.keys.delegate.to"), t("curate.col.status"), t("curate.col.period"), t("curate.col.afterRelease"), t("curate.col.actions")]}
            >
              {k.delegations.map((d) => (
                <tr key={d.delegation_id}>
                  <th scope="row" className={`${TD} text-left font-semibold`}>
                    {d.delegate}
                  </th>
                  <td className={TD}>{tx(`curate.keys.status.${d.status}`, d.status)}</td>
                  <td className={TD}>
                    {dateTime(d.valid_from)} – {dateTime(d.valid_until)}
                  </td>
                  <td className={`${TD} tabular-nums`}>{number(d.after_sequence)}</td>
                  <td className={TD}>
                    {curator && d.status === "active" ? (
                      <button type="button" className="btn btn-sm" onClick={() => start({ kind: "undelegate", delegation: d })} aria-label={`${t("curate.keys.undelegate")}: ${d.delegate}`}>
                        {t("curate.keys.undelegate")}
                      </button>
                    ) : (
                      <span className="text-muted">—</span>
                    )}
                  </td>
                </tr>
              ))}
            </Table>
          )}
          {curator ? (
            <div className="mt-4 flex flex-col gap-3">
              <p className="max-w-3xl text-sm text-muted">{t("curate.keys.handoffHelp")}</p>
              <div className="flex flex-wrap gap-2">
                <button type="button" className="btn" onClick={() => start({ kind: "handoff" })}>
                  {t("curate.keys.handoff")}
                </button>
                <button type="button" className="btn" onClick={() => start({ kind: "custodians" })}>
                  {t("curate.keys.change")}
                </button>
                <button type="button" className="btn" onClick={() => start({ kind: "revoke" })}>
                  {t("curate.keys.revoke")}
                </button>
                <button type="button" className="btn" onClick={() => start({ kind: "delegate" })}>
                  {t("curate.keys.delegate")}
                </button>
              </div>
            </div>
          ) : (
            <p className="mt-4 text-sm text-muted">{t("curate.keys.readOnly")}</p>
          )}

          {action?.kind === "handoff" && (
            <ActionDialog
              open
              title={t("curate.keys.handoffTitle", { collection: title })}
              consequences={[t("curate.keys.handoff.consequence.sign", { to: to || "…" }), t("curate.keys.handoff.consequence.retire"), t("curate.keys.consequence.trust")]}
              critical
              canSubmit={to !== ""}
              submitLabel={t("curate.keys.handoff")}
              onClose={() => setAction(null)}
              onSubmit={async (confirm) => {
                const r = await adminSend<AdminHandoffOutcome>("POST", `/collections/${enc(slug)}/handoff`, session.csrf, { to }, confirm);
                done(r.outcome === "completed" && r.handoff ? t("curate.keys.handoff.done", { to, sequence: number(r.handoff.release.sequence) }) : proposed(r.proposal?.proposal_id ?? ""));
              }}
            >
              {k.curator_candidates.length === 0 ? (
                <Notice tone="warn">{t("curate.keys.noCandidates")}</Notice>
              ) : (
                <Select id={`${id}-to`} label={t("curate.keys.handoff.to")} value={to} onChange={setTo} options={k.curator_candidates.map((c) => [c, c])} />
              )}
            </ActionDialog>
          )}

          {action?.kind === "custodians" && (
            <ActionDialog
              open
              title={t("curate.keys.changeTitle", { collection: title })}
              consequences={[t("curate.keys.change.consequence"), t("curate.keys.change.consequence.retire"), t("curate.keys.consequence.trust")]}
              critical
              canSubmit={add.length + remove.length > 0 || Number(threshold) !== k.threshold}
              submitLabel={t("curate.keys.change")}
              onClose={() => setAction(null)}
              onSubmit={async (confirm) => {
                const r = await adminSend<AdminSignOutcome>("POST", `/collections/${enc(slug)}/custodians`, session.csrf, { add, remove, threshold: Number(threshold) }, confirm);
                done(r.release ? t("curate.keys.changed", { sequence: number(r.release.sequence) }) : proposed(r.proposal.proposal_id));
              }}
            >
              <fieldset className="flex min-w-0 flex-col gap-2">
                <legend className="font-semibold">{t("curate.keys.change.add")}</legend>
                {k.curator_candidates.length === 0 && <p className="text-sm text-muted">{t("curate.none")}</p>}
                {k.curator_candidates.map((c) => (
                  <div key={c} className="flex items-center gap-2">
                    <input id={`${id}-add-${c}`} type="checkbox" className="h-5 w-5" checked={add.includes(c)} onChange={(e) => setAdd((a) => (e.target.checked ? [...a, c] : a.filter((n) => n !== c)))} />
                    <label htmlFor={`${id}-add-${c}`}>{c}</label>
                  </div>
                ))}
              </fieldset>
              <fieldset className="flex min-w-0 flex-col gap-2">
                <legend className="font-semibold">{t("curate.keys.change.remove")}</legend>
                {k.custodians.map((c) => (
                  <div key={c.name} className="flex items-center gap-2">
                    <input
                      id={`${id}-remove-${c.name}`}
                      type="checkbox"
                      className="h-5 w-5"
                      checked={remove.includes(c.name)}
                      onChange={(e) => setRemove((r) => (e.target.checked ? [...r, c.name] : r.filter((n) => n !== c.name)))}
                    />
                    <label htmlFor={`${id}-remove-${c.name}`}>{c.name}</label>
                  </div>
                ))}
              </fieldset>
              <NumberField id={`${id}-threshold`} label={t("curate.keys.change.threshold")} value={threshold} onChange={setThreshold} min={1} />
              <p className="text-sm text-muted">{t("curate.keys.change.after", { names: list([...k.custodians.map((c) => c.name).filter((n) => !remove.includes(n)), ...add]) })}</p>
            </ActionDialog>
          )}

          {action?.kind === "revoke" && (
            <ActionDialog
              open
              title={t("curate.keys.revokeTitle", { collection: title })}
              consequences={[t("curate.keys.revoke.consequence.now"), t("curate.keys.revoke.consequence.fresh"), t("curate.keys.consequence.trust")]}
              critical
              canSubmit={who !== ""}
              submitLabel={t("curate.keys.revoke")}
              onClose={() => setAction(null)}
              onSubmit={async (confirm) => {
                const r = await adminSend<AdminRevocation>("POST", `/collections/${enc(slug)}/revocations`, session.csrf, { curator: who, reason_code: reason }, confirm);
                done([t("curate.keys.revokedDone", { name: who }), r.release ? t("curate.keys.changed", { sequence: number(r.release.sequence) }) : r.proposal ? proposed(r.proposal.proposal_id) : ""].filter(Boolean).join(" "));
              }}
            >
              {revocable.length === 0 ? (
                <Notice tone="warn">{t("curate.keys.revokeNone")}</Notice>
              ) : (
                <>
                  <Select id={`${id}-who`} label={t("curate.keys.revoke.who")} value={who} onChange={setWho} options={revocable.map((n) => [n, n])} />
                  <Select id={`${id}-reason`} label={t("curate.col.reason")} value={reason} onChange={setReason} options={reasonOptions(REVOKE_CODES)} />
                </>
              )}
            </ActionDialog>
          )}

          {action?.kind === "delegate" && (
            <ActionDialog
              open
              title={t("curate.keys.delegateTitle", { collection: title })}
              consequences={[t("curate.keys.delegate.consequence", { to: to || "…", date: until }), t("curate.keys.delegate.consequence.threshold", { threshold: number(k.threshold) })]}
              critical
              canSubmit={to !== "" && until !== ""}
              submitLabel={t("curate.keys.delegate")}
              onClose={() => setAction(null)}
              onSubmit={async (confirm) => {
                const r = await adminSend<AdminSignOutcome>("POST", `/collections/${enc(slug)}/delegations`, session.csrf, { to, until: `${until}T23:59:59Z` }, confirm);
                done(r.delegation ? t("curate.keys.delegated", { to }) : proposed(r.proposal.proposal_id));
              }}
            >
              {k.publisher_candidates.length === 0 ? (
                <Notice tone="warn">{t("curate.keys.noPublishers")}</Notice>
              ) : (
                <>
                  <Select id={`${id}-publisher`} label={t("curate.keys.delegate.to")} value={to} onChange={setTo} options={k.publisher_candidates.map((c) => [c, c])} />
                  <div className="flex flex-col gap-1">
                    <label htmlFor={`${id}-until`} className="font-semibold">
                      {t("curate.keys.delegate.until")}
                    </label>
                    <input id={`${id}-until`} type="date" className="field w-auto" value={until} min={plusDays(1)} max={plusDays(366)} onChange={(e) => setUntil(e.target.value)} required />
                  </div>
                </>
              )}
            </ActionDialog>
          )}

          {action?.kind === "undelegate" && (
            <ActionDialog
              open
              title={t("curate.keys.undelegateTitle", { to: action.delegation.delegate })}
              consequences={[t("curate.keys.undelegate.consequence", { to: action.delegation.delegate }), t("curate.keys.consequence.trust")]}
              critical
              submitLabel={t("curate.keys.undelegate")}
              onClose={() => setAction(null)}
              onSubmit={async (confirm) => {
                await adminSend<AdminDelegationRevocation>(
                  "POST",
                  `/collections/${enc(slug)}/delegations/${enc(action.delegation.delegate)}/revoke`,
                  session.csrf,
                  { reason_code: reason },
                  confirm,
                );
                done(t("curate.keys.undelegated", { to: action.delegation.delegate }));
              }}
            >
              <Select id={`${id}-undelegate`} label={t("curate.col.reason")} value={reason} onChange={setReason} options={reasonOptions(UNDELEGATE_CODES)} />
            </ActionDialog>
          )}
        </>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// Export: a verified copy of the published release, and the trusted reference
// ---------------------------------------------------------------------------------------------

function PathForm({ label, submit, busy, onSubmit, id }: { label: string; submit: string; busy: boolean; onSubmit: (path: string) => void; id: string }) {
  const [path, setPath] = useState("");
  return (
    <form
      className="flex flex-col gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        onSubmit(path.trim());
      }}
    >
      <label htmlFor={id} className="font-semibold">
        {label}
      </label>
      <div className="flex flex-wrap gap-2">
        <input id={id} className="field min-w-0 flex-1 font-mono" value={path} onChange={(e) => setPath(e.target.value)} spellCheck={false} required />
        <button type="submit" className="btn" disabled={busy || path.trim() === ""}>
          {submit}
        </button>
      </div>
    </form>
  );
}

export function ExportView({ slug }: { slug: string }) {
  const { t, tx, number, bytes } = useI18n();
  const { session, overview, expired } = useCurate();
  const [copyPath, setCopyPath] = useState<string | null>(null);
  const [report, setReport] = useState<AdminRestoreReport | null>(null);
  const [label, setLabel] = useState("");
  const [trust, setTrust] = useState<AdminTrustExport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = useId();
  const col = overview?.collections.find((c) => c.slug === slug);
  const sequence = col?.latest_release?.sequence;
  return (
    <section aria-labelledby={id}>
      <Heading id={id}>{t("curate.export.title", { collection: col?.title ?? slug })}</Heading>
      <p className="mt-2 max-w-3xl">{t("curate.export.intro")}</p>
      {!sequence && (
        <div className="mt-3">
          <Notice>{t("curate.export.nothing")}</Notice>
        </div>
      )}
      <div className="card mt-4 flex flex-col gap-3 p-4">
        <h3 className="text-lg font-semibold">{t("curate.export.copy")}</h3>
        <div className="flex flex-col gap-1">
          <label htmlFor={`${id}-label`} className="font-semibold">
            {t("curate.export.label")}
          </label>
          <input id={`${id}-label`} className="field max-w-md" value={label} onChange={(e) => setLabel(e.target.value)} />
          <span className="text-xs text-muted">{t("curate.export.labelHelp")}</span>
        </div>
        <PathForm id={`${id}-copy`} label={t("curate.export.path")} submit={t("curate.export.submit")} busy={busy || !sequence} onSubmit={setCopyPath} />
        {report && (
          <>
            <Result message={t("curate.export.done", { sequence: number(report.release?.sequence ?? 0), count: report.objects_restored, size: bytes(report.bytes_restored) })} />
            <dl className="grid gap-1 text-sm sm:grid-cols-[14rem_1fr]">
              <dt className="font-semibold text-muted">{t("curate.export.output")}</dt>
              <dd className="break-all font-mono">{report.output}</dd>
              <dt className="font-semibold text-muted">{t("curate.export.outcome")}</dt>
              <dd>{tx(`curate.outcome.${report.outcome}`, report.outcome)}</dd>
              <dt className="font-semibold text-muted">{t("curate.export.verification")}</dt>
              <dd>{report.final_verification ? tx(`curate.verify.${report.final_verification}`, report.final_verification) : t("curate.none")}</dd>
              <dt className="font-semibold text-muted">{t("curate.export.elapsed")}</dt>
              <dd>{t("curate.export.ms", { count: report.elapsed_ms })}</dd>
            </dl>
          </>
        )}
      </div>
      <div className="card mt-4 flex flex-col gap-3 p-4">
        <h3 className="text-lg font-semibold">{t("curate.export.trust")}</h3>
        <p className="text-sm text-muted">{t("curate.export.trustHelp")}</p>
        <PathForm
          id={`${id}-trust`}
          label={t("curate.export.path")}
          submit={t("curate.export.trustSubmit")}
          busy={busy || !sequence}
          onSubmit={async (path) => {
            setBusy(true);
            setError(null);
            try {
              setTrust(await adminSend<AdminTrustExport>("POST", `/collections/${enc(slug)}/trust-exports`, session.csrf, { path }));
            } catch (e) {
              if (errorCode(e) === "ADMIN_SESSION_EXPIRED") expired();
              setError(errorCode(e));
            } finally {
              setBusy(false);
            }
          }}
        />
        {trust && (
          <>
            <Result message={t("curate.export.trustDone", { path: trust.trust })} />
            <p className="text-sm font-semibold">{t("curate.export.fingerprint")}</p>
            <p className="flex flex-wrap items-center gap-2">
              <code className="break-all rounded-md bg-sunken px-2 py-1 font-mono text-sm">{trust.fingerprint}</code>
              <CopyButton text={trust.fingerprint} />
            </p>
          </>
        )}
      </div>
      <ErrorText code={error} />
      <ActionDialog
        open={copyPath !== null}
        title={t("curate.export.copy")}
        consequences={[t("curate.export.consequence.write", { path: copyPath ?? "", sequence: number(sequence ?? 0) }), t("curate.export.consequence.public")]}
        critical={false}
        submitLabel={t("curate.export.submit")}
        onClose={() => setCopyPath(null)}
        onSubmit={async () => {
          setReport(null);
          setReport(await adminSend<AdminRestoreReport>("POST", `/collections/${enc(slug)}/exports`, session.csrf, { path: copyPath, label: label.trim() || null }));
        }}
      />
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// Parallel comparison of descriptions and reversible grouping
// ---------------------------------------------------------------------------------------------

export function CompareDialog({ item, slug, onClose, onChanged }: { item: AdminReviewItem; slug: string; onClose: () => void; onChanged: (message: string) => void }) {
  const { t, tx } = useI18n();
  const { session, overview, expired } = useCurate();
  const comparison = useAdminApi<AdminComparison>(`/items/${enc(item.item_id)}/comparison`);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const col = overview?.collections.find((c) => c.slug === slug);
  const staff = (col?.relation.length ?? 0) > 0;
  const c = comparison.data;
  const act = async (path: string, body: unknown, message: (g: AdminGrouping) => string) => {
    setBusy(true);
    setError(null);
    try {
      const g = await adminSend<AdminGrouping>("POST", path, session.csrf, body);
      onChanged(message(g));
      comparison.reload();
    } catch (e) {
      if (errorCode(e) === "ADMIN_SESSION_EXPIRED") expired();
      setError(errorCode(e));
    } finally {
      setBusy(false);
    }
  };
  const self = c?.sides[0];
  return (
    <Dialog open title={t("curate.compare.title", { title: item.title })} onClose={onClose}>
      <p>{t("curate.compare.intro")}</p>
      {!c && comparison.loading && <Loading />}
      {comparison.error ? <ErrorState error={comparison.error} onRetry={comparison.reload} /> : null}
      {c && self && (
        <>
          {self.grouped_from && (
            <div className="mt-3">
              <Notice>
                <p>{t("curate.compare.groupedNote")}</p>
                {staff && (
                  <button
                    type="button"
                    className="btn btn-sm mt-2"
                    disabled={busy}
                    onClick={() => act(`/items/${enc(item.item_id)}/ungroup`, {}, () => t("curate.compare.ungrouped", { title: item.title }))}
                  >
                    {t("curate.compare.ungroup")}
                  </button>
                )}
              </Notice>
            </div>
          )}
          {c.sides.length === 1 ? (
            <div className="mt-3">
              <Notice>{t("curate.compare.none")}</Notice>
            </div>
          ) : (
            <ol className="mt-3 flex flex-col gap-2">
              {c.sides.slice(1).map((s, i) => (
                <li key={s.item_id} className="flex flex-wrap items-center gap-2">
                  <span className="font-semibold">{t("curate.compare.other", { n: i + 1 })}:</span> {s.title}{" "}
                  <span className="text-sm text-muted">({tx(`curate.state.${s.state}`, s.state)})</span>
                  {s.matches.map((m) => (
                    <span key={m} className="badge">
                      {tx(`curate.compare.why.${m}`, m)}
                    </span>
                  ))}
                  {staff && s.work_id !== self.work_id && (
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={busy}
                      onClick={() => act(`/items/${enc(item.item_id)}/group`, { with: s.edition_id }, () => t("curate.compare.grouped", { title: item.title, other: s.title }))}
                    >
                      {t("curate.compare.group", { n: i + 1 })}
                    </button>
                  )}
                </li>
              ))}
            </ol>
          )}
          <ErrorText code={error} />
          <Table caption={t("curate.compare.caption")} head={[t("curate.compare.field"), ...c.sides.map((_, i) => (i === 0 ? t("curate.compare.this") : t("curate.compare.other", { n: i })))]}>
            {c.fields.map((f) => (
              <tr key={f.field}>
                <th scope="row" className={`${TD} whitespace-nowrap text-left font-semibold`}>
                  {tx(`curate.field.${f.field}`, f.field)}
                  {!f.same && <span className="badge ml-2">{t("curate.compare.differs")}</span>}
                </th>
                {f.values.map((v, i) => (
                  <td key={i} className={`${TD} min-w-40 break-words`}>
                    {v ?? <span className="text-muted">—</span>}
                  </td>
                ))}
              </tr>
            ))}
          </Table>
        </>
      )}
    </Dialog>
  );
}
