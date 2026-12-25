// The node's public API (`/api/v1`), as the web reader uses it. Types come from the published
// contract (packages/contracts/generated/contracts.ts); nothing here redefines them.
import type { CatalogInfo, EditionResponse, SearchResponse } from "@4eve/contracts";

/** A failure with a stable code: the node's problem code, `NETWORK`, or `HTTP_<status>`. */
export class LibraryError extends Error {
  readonly code: string;
  readonly status: number;
  constructor(code: string, status = 0) {
    super(code);
    this.code = code;
    this.status = status;
  }
}

export interface Library {
  readonly base: string;
  catalogs(): Promise<CatalogInfo[]>;
  search(catalog: string, query: string, cursor?: string | null): Promise<SearchResponse>;
  edition(catalog: string, id: string): Promise<EditionResponse>;
  content(catalog: string, artifact: string): Promise<Uint8Array>;
}

type Fetch = (url: string, init?: RequestInit) => Promise<Response>;

/** A client for the node at `base` (a normalized address, see address.ts). */
export function library(base: string, fetcher: Fetch = (url, init) => fetch(url, init)): Library {
  const api = (path: string) => `${base}/api/v1${path}`;
  const catalogPath = (slug: string, rest: string) => api(`/catalogs/${encodeURIComponent(slug)}${rest}`);

  async function send(url: string, init: RequestInit = {}): Promise<Response> {
    let response: Response;
    try {
      response = await fetcher(url, init);
    } catch {
      throw new LibraryError("NETWORK");
    }
    if (!response.ok) {
      let code = `HTTP_${response.status}`;
      try {
        const problem = (await response.json()) as { code?: unknown };
        if (typeof problem.code === "string") code = problem.code;
      } catch {
        // Not a problem document: the status code says what happened.
      }
      throw new LibraryError(code, response.status);
    }
    return response;
  }

  async function json<T>(url: string, init: RequestInit = {}): Promise<T> {
    const response = await send(url, { ...init, headers: { accept: "application/json", ...(init.headers as Record<string, string> | undefined) } });
    return (await response.json()) as T;
  }

  return {
    base,
    catalogs: async () => (await json<{ catalogs: CatalogInfo[] }>(api("/catalogs"))).catalogs,
    search: (catalog, query, cursor = null) =>
      json<SearchResponse>(catalogPath(catalog, "/search"), {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ query, languages: [], formats: [], subjects: [], year_from: null, year_to: null, readable_only: false, sort: "relevance", page_size: 20, cursor }),
      }),
    edition: (catalog, id) => json<EditionResponse>(catalogPath(catalog, `/editions/${encodeURIComponent(id)}`)),
    content: async (catalog, artifact) => new Uint8Array(await (await send(catalogPath(catalog, `/artifacts/${encodeURIComponent(artifact)}/content`))).arrayBuffer()),
  };
}
