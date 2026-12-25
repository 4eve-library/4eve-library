// Contract validation for 4Eve Library. The schemas in spec/ are the source of truth; this module
// loads them for Ajv (JSON Schema 2020-12) and checks documents, bundles and API responses.
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import AjvModule from "ajv/dist/2020.js";

const Ajv2020 = AjvModule.default ?? AjvModule;

export const SPEC = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "..", "spec");
// Internal base URI for resolving the schemas' relative references. The .invalid TLD never
// resolves (RFC 6761); it is not published as a schema identifier.
export const BASE = "https://contracts.4eve.invalid/";
export const OPENAPI_URL = `${BASE}openapi/node-v1.json`;
// The curator workspace API is a separate document: administration is isolated from public reads.
export const ADMIN_OPENAPI_URL = `${BASE}openapi/admin-v1.json`;
// The bundle view between nodes (`serve --share`) is versioned separately under /bundle/v1.
export const SYNC_OPENAPI_URL = `${BASE}openapi/sync-v1.json`;
export const OPENAPI_URLS = [OPENAPI_URL, ADMIN_OPENAPI_URL, SYNC_OPENAPI_URL];
export const schemaUrl = (name) => `${BASE}v1/schemas/${name}.schema.json`;

/** All contract documents keyed by their internal URL. */
export function loadDocuments() {
  const docs = new Map();
  const dir = path.join(SPEC, "v1", "schemas");
  for (const file of readdirSync(dir).filter((n) => n.endsWith(".schema.json")).sort()) {
    docs.set(`${BASE}v1/schemas/${file}`, JSON.parse(readFileSync(path.join(dir, file), "utf8")));
  }
  docs.set(OPENAPI_URL, JSON.parse(readFileSync(path.join(SPEC, "openapi", "node-v1.json"), "utf8")));
  docs.set(ADMIN_OPENAPI_URL, JSON.parse(readFileSync(path.join(SPEC, "openapi", "admin-v1.json"), "utf8")));
  docs.set(SYNC_OPENAPI_URL, JSON.parse(readFileSync(path.join(SPEC, "openapi", "sync-v1.json"), "utf8")));
  return docs;
}

const LITERAL_KEYS = new Set(["const", "enum", "default", "examples", "required"]);

/**
 * Copy of a schema in which every object schema that declares properties rejects undeclared
 * ones. The published schemas stay open (readers must accept unknown fields); the closed copy
 * checks that everything the reference implementation emits is documented.
 */
export function closeSchema(node) {
  if (Array.isArray(node)) return node.map(closeSchema);
  if (!node || typeof node !== "object") return node;
  const out = {};
  for (const [key, value] of Object.entries(node)) out[key] = LITERAL_KEYS.has(key) ? value : closeSchema(value);
  if (out.type === "object" && out.properties && out.additionalProperties === undefined) out.additionalProperties = false;
  return out;
}

export function createValidator({ closed = false } = {}) {
  const ajv = new Ajv2020({ strict: true, allErrors: true, allowUnionTypes: true });
  // Document-level OpenAPI keywords; component schemas inside them are compiled normally.
  ajv.addVocabulary(["openapi", "info", "servers", "tags", "paths", "components", "jsonSchemaDialect", "webhooks", "security", "externalDocs"]);
  // Unknown record types are open by definition, so the record envelope is never closed.
  for (const [url, doc] of loadDocuments()) ajv.addSchema(closed && !url.endsWith("/record.schema.json") ? closeSchema(doc) : doc, url);
  const resolve = (name) =>
    name.startsWith("api:")
      ? `${OPENAPI_URL}#/components/schemas/${name.slice(4)}`
      : name.startsWith("admin:")
        ? `${ADMIN_OPENAPI_URL}#/components/schemas/${name.slice(6)}`
        : name.startsWith("sync:")
          ? `${SYNC_OPENAPI_URL}#/components/schemas/${name.slice(5)}`
          : schemaUrl(name);
  return {
    ajv,
    /** Validate `data` against a schema name ("release", "edition", ...), "api:<Component>", "admin:<Component>" or "sync:<Component>"; returns error strings. */
    validate(name, data) {
      let check;
      try {
        check = ajv.getSchema(resolve(name));
      } catch (e) {
        return [`schema ${name} does not compile: ${e.message}`];
      }
      if (!check) return [`no schema named ${name}`];
      return check(data) ? [] : (check.errors ?? []).map((e) => `${e.instancePath || "/"} ${e.message}${e.params && Object.keys(e.params).length ? ` ${JSON.stringify(e.params)}` : ""}`);
    },
  };
}

const RECORD_TYPES = new Set(["work", "edition", "artifact", "rights"]);

function walk(dir) {
  const out = [];
  for (const name of readdirSync(dir).sort()) {
    const full = path.join(dir, name);
    if (statSync(full).isDirectory()) out.push(...walk(full));
    else out.push(full);
  }
  return out;
}

/** Schema name for a bundle file, or null for files without a JSON contract. */
export function bundleSchemaFor(rel) {
  const p = rel.split(path.sep).join("/");
  if (p === "format.json") return "format";
  if (p === "collection.json") return "collection";
  if (p === "salvage/missing.json") return "missing-list";
  if (p === "local/trust.json") return "trust";
  if (/^releases\/[0-9]+\/release\.json$/.test(p)) return "release";
  if (/^releases\/[0-9]+\/signatures\/[^/]+\.json$/.test(p)) return "signature";
  if (/^releases\/[0-9]+\/delegation\/delegation\.json$/.test(p)) return "delegation";
  if (/^releases\/[0-9]+\/delegation\/signatures\/[^/]+\.json$/.test(p)) return "signature";
  if (/^releases\/[0-9]+\/segments\/[0-9a-f]{64}\.ndjson$/.test(p)) return "records";
  if (/^releases\/[0-9]+\/files\/policies\/public\/collection-policy\.json$/.test(p)) return "collection-policy";
  return null;
}

/**
 * Validate every contract document of a bundle directory. NDJSON records are checked against the
 * schema of their type; unknown record types against the open record envelope.
 */
export function validateBundle(validator, dir) {
  const problems = [];
  let documents = 0;
  let records = 0;
  for (const file of walk(dir)) {
    const rel = path.relative(dir, file);
    const kind = bundleSchemaFor(rel);
    if (!kind) continue;
    const text = readFileSync(file, "utf8");
    const lines = kind === "records" ? text.split("\n").filter((l) => l !== "") : [text];
    for (const [i, line] of lines.entries()) {
      const where = kind === "records" ? `${rel}:${i + 1}` : rel;
      let value;
      try {
        value = JSON.parse(line);
      } catch (e) {
        problems.push(`${where}: not JSON (${e.message})`);
        continue;
      }
      const schema = kind !== "records" ? kind : RECORD_TYPES.has(value?.type) ? value.type : "record";
      for (const error of validator.validate(schema, value)) problems.push(`${where} [${schema}] ${error}`);
      if (kind === "records") records += 1;
      else documents += 1;
    }
  }
  return { documents, records, problems };
}
