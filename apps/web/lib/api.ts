import type { Problem } from "./types";

/** Error with a stable machine code; the UI localizes the code, never the raw detail. */
export class ApiError extends Error {
  constructor(
    public readonly code: string,
    public readonly status: number,
    public readonly detail: string,
    public readonly correlationId?: string,
  ) {
    super(`${code}: ${detail}`);
  }
}

export const API = "/api/v1";

export function catalogPath(slug: string, rest = ""): string {
  return `${API}/catalogs/${encodeURIComponent(slug)}${rest}`;
}

export function contentUrl(slug: string, artifactId: string, download = false): string {
  return catalogPath(slug, `/artifacts/${encodeURIComponent(artifactId)}/content${download ? "?disposition=attachment" : ""}`);
}

export async function problemFrom(response: Response): Promise<ApiError> {
  let problem: Partial<Problem> = {};
  try {
    problem = (await response.json()) as Problem;
  } catch {
    // Not a problem document; fall through to the status code.
  }
  return new ApiError(problem.code ?? `HTTP_${response.status}`, response.status, problem.detail ?? response.statusText, problem.correlation_id);
}

async function send(path: string, init: RequestInit = {}): Promise<Response> {
  let response: Response;
  try {
    response = await fetch(path, { credentials: "same-origin", referrerPolicy: "no-referrer", ...init });
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    throw new ApiError("NETWORK", 0, "The library node could not be reached.");
  }
  if (!response.ok) throw await problemFrom(response);
  return response;
}

export async function getJSON<T>(path: string, signal?: AbortSignal): Promise<T> {
  const response = await send(path, { signal, headers: { accept: "application/json" } });
  return (await response.json()) as T;
}

export async function postJSON<T>(path: string, body: unknown, signal?: AbortSignal): Promise<T> {
  const response = await send(path, { method: "POST", signal, headers: { "content-type": "application/json", accept: "application/json" }, body: JSON.stringify(body) });
  return (await response.json()) as T;
}

export async function getText(path: string, signal?: AbortSignal): Promise<string> {
  const response = await send(path, { signal });
  return response.text();
}

export async function getBytes(path: string, signal?: AbortSignal): Promise<ArrayBuffer> {
  const response = await send(path, { signal });
  try {
    return await response.arrayBuffer();
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    throw new ApiError("TRANSFER_INTERRUPTED", 0, "The transfer stopped before the whole file arrived.");
  }
}

export function errorCode(error: unknown): string {
  if (error instanceof ApiError) return error.code;
  if (error instanceof DOMException && error.name === "AbortError") return "ABORTED";
  // Local errors that carry a stable machine code (for example OfflineError).
  const code = error instanceof Error ? (error as Error & { code?: unknown }).code : undefined;
  if (typeof code === "string" && /^[A-Z][A-Z0-9_]*$/.test(code)) return code;
  return "INTERNAL";
}
