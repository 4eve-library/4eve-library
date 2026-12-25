import path from "node:path";
import { expect, test } from "@playwright/test";
import { createValidator, validateBundle } from "../../../packages/contracts/src/index.mjs";
import { base } from "./helpers";

// Closed validation: every field the node or the bundle writer emits must be documented in
// spec/openapi (node-v1.json, sync-v1.json) or spec/v1/schemas. A failure here means the contract drifted.
const contract = createValidator({ closed: true });

function expectValid(schema: string, data: unknown, where: string) {
  expect(contract.validate(schema, data), `${where} against ${schema}`).toEqual([]);
}

test("node API responses match the published OpenAPI contract", async ({ request }) => {
  const api = `${base()}/api/v1`;
  const json = async (url: string, schema: string, init?: { data: unknown }) => {
    const response = init ? await request.post(url, { data: init.data }) : await request.get(url);
    expect(response.ok(), url).toBeTruthy();
    const body = await response.json();
    expectValid(schema, body, url);
    return body;
  };
  const health = await json(`${api}/health`, "api:Health");
  expect(health.ready).toBe(true);
  expect(health.custody.damaged).toBe(0);
  expect(health.custody.offline).toMatchObject({ copies: 1, current: 1, lost: 0 });
  expect(health.placement).toMatchObject({ collections: 2, peers: 0 });
  expect(health.sync, "no followed collections, no sync summary").toBeUndefined();
  await json(`${api}/ready`, "api:Ready");
  await json(`${api}/context`, "api:Context");
  const list = await json(`${api}/catalogs`, "api:CatalogList");
  expect(list.catalogs.length).toBeGreaterThanOrEqual(2);
  for (const c of list.catalogs) {
    await json(`${api}/catalogs/${c.slug}`, "api:CatalogDetail");
    await json(`${api}/catalogs/${c.slug}/snapshot`, "api:Snapshot");
    await json(`${api}/catalogs/${c.slug}/opds`, "api:OpdsFeed");
    const trust = await json(`${api}/catalogs/${c.slug}/trust`, "api:CatalogTrust");
    expect(JSON.stringify(trust)).not.toMatch(/[A-Za-z]:\\|\/collections\/|vault|keys\//);
  }
  for (const data of [{}, { query: "lighthouse" }, { query: "lighthuose" }, { query: "Targu Jiu", languages: ["ro"], sort: "year_desc" }, { query: "", page_size: 2 }, { query: "isbn:9780000000019" }]) {
    await json(`${api}/catalogs/demo/search`, "api:SearchResponse", { data });
  }
  for (const data of [{ question: "When is the lamp cleaned?" }, { question: "How often does the ferry run?" }, { question: "Cine cobora primul la Târgu Jiu?", k: 4, max_quotes: 1 }]) {
    const answer = await json(`${api}/catalogs/demo/ask`, "api:Answer", { data });
    expect(["answered", "abstained"]).toContain(answer.status);
  }
  const page = await json(`${api}/catalogs/demo/search?q=bees&readable=true&sort=title`, "api:SearchResponse");
  expect(page.total_editions).toBeGreaterThan(0);

  const everything = await json(`${api}/catalogs/demo/search`, "api:SearchResponse", { data: { query: "", page_size: 100 } });
  const editions = everything.groups.flatMap((g: { editions: { edition_id: string }[] }) => g.editions.map((e) => e.edition_id));
  const works = new Set<string>(everything.groups.map((g: { work_id: string }) => g.work_id));
  expect(editions.length).toBeGreaterThanOrEqual(12);
  for (const id of editions) await json(`${api}/catalogs/demo/editions/${id}`, "api:EditionResponse");
  for (const id of works) await json(`${api}/catalogs/demo/works/${id}`, "api:WorkResponse");

  // The knowledge graph (serve --graph): the overview, and the neighborhood of every starting point,
  // edition and work, each revalidated against the policy in force.
  expect(list.catalogs.map((c: { graph: boolean }) => c.graph)).toEqual(list.catalogs.map(() => true));
  for (const c of list.catalogs) {
    const overview = await json(`${api}/catalogs/${c.slug}/graph`, "api:GraphOverview");
    expect(overview.audience).toBe("public");
    expect(overview.hubs.length).toBeGreaterThan(0);
    for (const hub of overview.hubs) await json(`${api}/catalogs/${c.slug}/graph?node=${hub.node.id}`, "api:GraphNeighborhood");
  }
  for (const id of [...editions, ...works]) {
    const hood = await json(`${api}/catalogs/demo/graph?node=${id}&limit=2`, "api:GraphNeighborhood");
    expect(hood.focus.id).toBe(id);
    expect(hood.edges.length).toBeLessThanOrEqual(2);
  }
});

test("the bundle view between nodes matches its contract and shares only what an export contains", async ({ request }) => {
  const view = `${base()}/bundle/v1`;
  const caps = await (await request.get(view)).json();
  expectValid("sync:SyncCapabilities", caps, view);
  expect(caps.collections.map((c: { name: string }) => c.name)).toEqual(expect.arrayContaining(["demo", "recovery"]));
  const head = await (await request.get(`${view}/demo/head`)).json();
  expectValid("sync:FeedHead", head, `${view}/demo/head`);
  expect(head.releases.map((r: { sequence: number }) => r.sequence)).toEqual([1, 2]);
  expect(head.active_release.sequence).toBe(2);
  const manifest = await request.get(`${view}/demo/files/releases/2/release.json`);
  expect(manifest.status()).toBe(200);
  const ranged = await request.get(`${view}/demo/files/format.json`, { headers: { Range: "bytes=0-9" } });
  expect(ranged.status()).toBe(206);
  expect(ranged.headers()["content-range"]).toMatch(/^bytes 0-9\/\d+$/);
  for (const hidden of ["local/trust.json", "local/index", "README.txt", "releases/3/release.json", "objects/sha256/00/" + "0".repeat(64)]) {
    const r = await request.get(`${view}/demo/files/${hidden}`);
    expect(r.status(), hidden).toBe(404);
    expectValid("api:Problem", await r.json(), hidden);
  }
  const inventory = await request.get(`${view}/inventory`);
  expect(inventory.status(), "a node without an identity signs no inventory").toBe(404);
  expect((await inventory.json()).code).toBe("NODE_NOT_INITIALIZED");
});

test("errors are RFC 9457 problem documents with stable codes", async ({ request }) => {
  const api = `${base()}/api/v1`;
  const restricted = await request.post(`${api}/catalogs/demo/search`, { data: { query: "large print reading-room" } });
  const restrictedId = (await restricted.json()).groups[0].editions[0].edition_id as string;
  const detail = await (await request.get(`${api}/catalogs/demo/editions/${restrictedId}`)).json();
  const art = detail.artifacts[0];
  const cases: [string, () => Promise<import("@playwright/test").APIResponse>, number, string][] = [
    ["unknown catalog", () => request.get(`${api}/catalogs/nope`), 404, "COLLECTION_NOT_FOUND"],
    ["unknown edition", () => request.get(`${api}/catalogs/demo/editions/edn_aaaaaaaaaaaaaaaaaaaaaaaaaa`), 404, "NOT_FOUND"],
    ["unknown route", () => request.get(`${api}/nothing-here`), 404, "NOT_FOUND"],
    ["bad citation format", () => request.get(`${api}/catalogs/demo/editions/${restrictedId}/citation?format=apa`), 400, "USAGE"],
    ["raw object without authorizing artifact", () => request.get(`${api}/catalogs/demo/objects/sha256/${art.sha256}`), 400, ""],
    ["restricted content", () => request.get(`${api}/catalogs/demo/artifacts/${art.id}/content`), 403, ""],
    ["cross-origin write", () => request.post(`${api}/catalogs/demo/search`, { data: {}, headers: { Origin: "http://evil.example" } }), 403, "ORIGIN_NOT_ALLOWED"],
    ["malformed search", () => request.post(`${api}/catalogs/demo/search`, { data: { query: 5 } }), 400, "SEARCH_QUERY_INVALID"],
    ["graph node that is not an identifier", () => request.get(`${api}/catalogs/demo/graph?node=..%2Fkeys`), 400, "USAGE"],
    ["graph with an unknown parameter", () => request.get(`${api}/catalogs/demo/graph?depth=3`), 400, "USAGE"],
    ["graph limit out of range", () => request.get(`${api}/catalogs/demo/graph?limit=201`), 400, "USAGE"],
    ["graph node twice", () => request.get(`${api}/catalogs/demo/graph?node=per_aaaaaaaaaaaaaaaaaaaaaaaaaa&node=per_bbbbbbbbbbbbbbbbbbbbbbbbbb`), 400, "USAGE"],
    ["graph node not in the graph", () => request.get(`${api}/catalogs/demo/graph?node=per_aaaaaaaaaaaaaaaaaaaaaaaaaa`), 404, "NOT_FOUND"],
    ["graph of an unknown catalog", () => request.get(`${api}/catalogs/nope/graph`), 404, "COLLECTION_NOT_FOUND"],
  ];
  for (const [name, send, status, code] of cases) {
    const response = await send();
    expect(response.status(), name).toBe(status);
    expect(response.headers()["content-type"], name).toContain("application/problem+json");
    const body = await response.json();
    expectValid("api:Problem", body, name);
    if (code) expect(body.code, name).toBe(code);
  }
});

test("bundles written by the reference implementation match the interchange schemas", async () => {
  const library = process.env.E2E_LIBRARY!;
  const demo = path.dirname(library);
  const results: Record<string, { documents: number; records: number }> = {};
  for (const dir of [path.join(library, "collections", "demo"), path.join(library, "collections", "recovery"), path.join(demo, "restored"), path.join(demo, "salvage-partial"), path.join(demo, "media", "export")]) {
    const result = validateBundle(contract, dir);
    expect(result.problems, dir).toEqual([]);
    expect(result.documents, dir).toBeGreaterThan(2);
    results[path.relative(demo, dir)] = { documents: result.documents, records: result.records };
  }
  expect(results[path.join("library", "collections", "demo")]!.records).toBeGreaterThan(40);
  const { readFileSync } = await import("node:fs");
  expectValid("trust", JSON.parse(readFileSync(path.join(demo, "trusted-reference", "trust.json"), "utf8")), "trusted-reference/trust.json");
  expectValid("missing-list", JSON.parse(readFileSync(path.join(demo, "salvage-partial", "salvage", "missing.json"), "utf8")), "salvage/missing.json");
});
