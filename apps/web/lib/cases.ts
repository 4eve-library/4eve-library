"use client";

import { postJSON } from "./api";
import { put, type ReportRecord } from "./db";
import type { CaseStatus, EditionResponse } from "./types";

// Reports never travel through the library node: the reader saves a file and sends it to the
// curator through a channel they trust. The tracking token stays on this device and in the
// file; the library keeps only its hash and answers status requests that present it.
export const REPORT_SCHEMA = "4eve.case-report/1";
export type ReportKind = ReportRecord["kind"];
export const REPORT_KINDS: readonly ReportKind[] = ["correction", "rights", "privacy"];

/** A random tracking token (256 bits, hexadecimal). */
export function newToken(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(32)), (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Save a browser download of `text`. */
export function download(name: string, text: string, type: string) {
  const url = URL.createObjectURL(new Blob([text], { type }));
  const a = Object.assign(document.createElement("a"), { href: url, download: name });
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export interface ReportInput {
  kind: ReportKind;
  description: string;
  /** Evidence the reporter holds (sent in the file only; not kept on this device). */
  evidence: string;
  /** Optional private contact (sent in the file only; not kept on this device). */
  contact: string;
}

/** Keep a local record of the report and return the file to send to the curator. */
export async function createReport(catalog: string, response: EditionResponse, input: ReportInput): Promise<{ record: ReportRecord; name: string; text: string }> {
  const record: ReportRecord = {
    token: newToken(),
    catalog,
    collection_id: response.collection.id,
    edition: response.edition.id,
    title: response.edition.title,
    kind: input.kind,
    created: new Date().toISOString(),
    description: input.description.trim(),
  };
  const file = {
    schema: REPORT_SCHEMA,
    request: "report",
    token: record.token,
    created: record.created,
    kind: record.kind,
    collection_id: record.collection_id,
    collection_title: response.collection.title,
    release: { sequence: response.collection.release.sequence, sha256: response.collection.release.sha256 },
    edition_id: record.edition,
    edition_title: record.title,
    description: record.description,
    ...(input.evidence.trim() ? { evidence: input.evidence.trim() } : {}),
    ...(input.contact.trim() ? { contact: input.contact.trim() } : {}),
  };
  await put("reports", record);
  return { record, name: `4eve-report-${record.edition}.json`, text: `${JSON.stringify(file, null, 2)}\n` };
}

/** A request for review by a different person, for the curator to record. */
export async function createReviewRequest(record: ReportRecord, caseId: string, grounds: string): Promise<{ name: string; text: string }> {
  const requested = new Date().toISOString();
  const file = { schema: REPORT_SCHEMA, request: "review", token: record.token, case_id: caseId, created: requested, grounds: grounds.trim() };
  await put("reports", { ...record, review_requested: requested });
  return { name: `4eve-review-${caseId}.json`, text: `${JSON.stringify(file, null, 2)}\n` };
}

/** The public status of the case opened from a report (no private data). */
export function caseStatus(token: string, signal?: AbortSignal): Promise<CaseStatus> {
  return postJSON<CaseStatus>("/api/v1/case-status", { token }, signal);
}
