import { ApiError, problemFrom } from "./api";
import type { AdminSession } from "./types";

/** The curator workspace API: loopback only, separate from the public read API. */
export const ADMIN = "/api/v1/admin";

/** Codes that mean "sign in (again)". */
export const SIGNED_OUT_CODES = new Set(["ADMIN_SIGN_IN_REQUIRED", "ADMIN_SESSION_EXPIRED"]);

async function request<T>(method: "POST" | "PUT" | "DELETE", path: string, headers: Record<string, string>, body?: unknown): Promise<T> {
  let response: Response;
  try {
    response = await fetch(`${ADMIN}${path}`, {
      method,
      credentials: "same-origin",
      referrerPolicy: "no-referrer",
      cache: "no-store",
      headers: { accept: "application/json", ...(body === undefined ? {} : { "content-type": "application/json" }), ...headers },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch {
    throw new ApiError("NETWORK", 0, "The library node could not be reached.");
  }
  if (!response.ok) throw await problemFrom(response);
  return (await response.json()) as T;
}

/** Start a session with a one-time code from `4eve admin code --as <identity>`. */
export function signIn(code: string): Promise<AdminSession> {
  return request<AdminSession>("POST", "/session", {}, { code });
}

/**
 * A write with the session's anti-forgery token. Critical actions may carry a fresh one-time
 * code; without one the node answers ADMIN_CONFIRMATION_REQUIRED outside the confirmation window.
 */
export function adminSend<T>(method: "POST" | "PUT" | "DELETE", path: string, csrf: string, body?: unknown, confirm?: string): Promise<T> {
  return request<T>(method, path, { "x-4eve-csrf": csrf, ...(confirm ? { "x-4eve-confirm": confirm } : {}) }, body);
}

/** Whether critical actions are possible now without a new code (with a margin for clock skew). */
export function recentlyConfirmed(session: AdminSession, now = Date.now()): boolean {
  return session.confirm_window_seconds > 0 && Date.parse(session.confirmed_until) - now > 15_000;
}
