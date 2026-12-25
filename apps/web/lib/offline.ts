"use client";

import { catalogPath, contentUrl, errorCode, getBytes, getJSON } from "./api";
import { editionKey, fileKey, get, removeOffline, saveOffline, type OfflineFile } from "./db";
import { verifyBytes } from "./digest";
import type { ArtifactView, EditionResponse } from "./types";

export class OfflineError extends Error {
  constructor(public readonly code: string) {
    super(code);
  }
}

/** Reasons that end the permission to keep a saved copy. A denial that depends on an unknown
 * territory, this reader's purpose or audience, a pending review or an uncertain clock does
 * not: the copy stays until the library decides. */
const REVOKING = new Set(["WITHDRAWN", "RIGHTS_DISPUTED", "RIGHTS_ACTION_NOT_GRANTED", "RIGHTS_EXPIRED", "RIGHTS_NO_RECORD"]);

export interface LoadedEdition {
  response: EditionResponse;
  /** Read from this device's copy because the node could not be reached. */
  offline: boolean;
  /** When that copy was saved: its permissions are those of the release it was saved from. */
  saved?: string;
  /** The copy saved on this device was removed: the current release no longer allows keeping it. */
  removed?: boolean;
}

/** Edition metadata from the node, or from this device's offline copy when the node is unreachable. */
export async function loadEdition(catalog: string, id: string, signal?: AbortSignal): Promise<LoadedEdition> {
  let response: EditionResponse;
  try {
    response = await getJSON<EditionResponse>(catalogPath(catalog, `/editions/${encodeURIComponent(id)}`), signal);
  } catch (error) {
    const code = errorCode(error);
    if (code === "NETWORK") {
      const saved = await get("editions", editionKey(catalog, id)).catch(() => undefined);
      if (saved) return { response: saved.response, offline: true, saved: saved.saved };
    }
    // A saved copy is a controlled cache: once the library withdraws the edition, its bytes are
    // removed from this device. The reader's own notes, highlights and progress are kept.
    if (code === "WITHDRAWN" && (await get("editions", editionKey(catalog, id)).catch(() => undefined))) {
      await removeOffline(catalog, id);
      throw new OfflineError("WITHDRAWN_SAVED_REMOVED");
    }
    throw error;
  }
  return { response, offline: false, removed: await recheckSaved(catalog, id, response) };
}

/** Remove the copy saved on this device when the current release no longer allows keeping one of its files. */
async function recheckSaved(catalog: string, id: string, fresh: EditionResponse): Promise<boolean> {
  const saved = await get("editions", editionKey(catalog, id)).catch(() => undefined);
  if (!saved) return false;
  const revoked = saved.response.artifacts
    .filter((a) => a.actions.save_offline.allowed)
    .some((a) => {
      const now = fresh.artifacts.find((b) => b.id === a.id)?.actions.save_offline;
      return !now || (!now.allowed && REVOKING.has(now.reason_code));
    });
  if (revoked) await removeOffline(catalog, id);
  return revoked;
}

/**
 * Verified bytes of an artifact: the offline copy when present, else the node. Bytes are
 * returned only when their SHA-256 matches the checksum published in the signed release.
 */
export async function loadArtifactBytes(catalog: string, artifact: ArtifactView, signal?: AbortSignal): Promise<{ data: ArrayBuffer; fromOffline: boolean }> {
  const local = await get("files", fileKey(catalog, artifact.id)).catch(() => undefined);
  if (local && local.sha256 === artifact.sha256 && (await verifyBytes(local.data, artifact.sha256))) return { data: local.data, fromOffline: true };
  const data = await getBytes(contentUrl(catalog, artifact.id), signal);
  if (!(await verifyBytes(data, artifact.sha256))) throw new OfflineError("CHECKSUM_MISMATCH");
  return { data, fromOffline: false };
}

/** Save every file of the edition that may be kept offline, together with its metadata. */
export async function saveEditionOffline(catalog: string, response: EditionResponse): Promise<number> {
  const eligible = response.artifacts.filter((a) => a.actions.save_offline.allowed);
  if (eligible.length === 0) throw new OfflineError("NOTHING_TO_SAVE");
  const needed = eligible.reduce((sum, a) => sum + a.bytes, 0);
  const estimate = await navigator.storage?.estimate?.().catch(() => undefined);
  if (estimate?.quota !== undefined && estimate.usage !== undefined && estimate.quota - estimate.usage < needed * 2) throw new OfflineError("INSUFFICIENT_SPACE");
  const saved = new Date().toISOString();
  const files: OfflineFile[] = [];
  for (const a of eligible) {
    let data: ArrayBuffer;
    try {
      data = await getBytes(contentUrl(catalog, a.id));
    } catch (error) {
      // Files are kept only once every one arrived, so an interruption leaves nothing behind.
      if (["NETWORK", "TRANSFER_INTERRUPTED"].includes(errorCode(error))) throw new OfflineError("TRANSFER_INTERRUPTED");
      throw error;
    }
    if (!(await verifyBytes(data, a.sha256))) throw new OfflineError("CHECKSUM_MISMATCH");
    files.push({ key: fileKey(catalog, a.id), catalog, edition: response.edition.id, artifact: a.id, sha256: a.sha256, media_type: a.media_type, bytes: a.bytes, data, saved });
  }
  try {
    await saveOffline({ key: editionKey(catalog, response.edition.id), catalog, edition: response.edition.id, title: response.edition.title, saved, response }, files);
  } catch {
    throw new OfflineError("INSUFFICIENT_SPACE");
  }
  return files.reduce((sum, f) => sum + f.bytes, 0);
}

/**
 * Whether this browser can start the app without a network: the service worker finished
 * installing (the app shell is cached) and is active. Waits at most `timeoutMs`; false when
 * no worker is registered (development builds, or origins where browsers refuse workers).
 */
export async function appShellReady(timeoutMs = 30_000): Promise<boolean> {
  if (typeof navigator === "undefined" || !("serviceWorker" in navigator)) return false;
  const registration = await navigator.serviceWorker.getRegistration().catch(() => undefined);
  if (!registration) return false;
  if (registration.active) return true;
  return Promise.race([navigator.serviceWorker.ready.then(() => true), new Promise<boolean>((resolve) => setTimeout(() => resolve(false), timeoutMs))]);
}