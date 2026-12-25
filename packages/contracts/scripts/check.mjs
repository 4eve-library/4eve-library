// Contract checks: schemas compile in strict mode, every $ref resolves, the public test vectors
// get the documented verdicts, error codes are well formed and generated types are current.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { OPENAPI_URLS, SPEC, createValidator, loadDocuments, validateBundle } from "../src/index.mjs";

const errors = [];
const docs = loadDocuments();

// 1. Every schema, definition and component compiles (open and closed) under Ajv strict mode.
let compiled = 0;
for (const closed of [false, true]) {
  const { ajv } = createValidator({ closed });
  for (const [url, doc] of docs) {
    const targets = OPENAPI_URLS.includes(url) ? Object.keys(doc.components.schemas).map((k) => `${url}#/components/schemas/${k}`) : [url, ...Object.keys(doc.$defs ?? {}).map((k) => `${url}#/$defs/${k}`)];
    for (const target of targets) {
      try {
        if (!ajv.getSchema(target)) errors.push(`cannot compile ${target}`);
        else compiled += 1;
      } catch (e) {
        errors.push(`cannot compile ${target}: ${e.message}`);
      }
    }
  }
}

// 2. Every $ref in every document (including OpenAPI parameters and responses) resolves.
let refs = 0;
const visit = (node, base) => {
  if (Array.isArray(node)) return node.forEach((n) => visit(n, base));
  if (!node || typeof node !== "object") return;
  if (typeof node.$ref === "string") {
    refs += 1;
    const abs = new URL(node.$ref, base);
    const pointer = decodeURIComponent(abs.hash.slice(1));
    abs.hash = "";
    let target = docs.get(abs.href);
    for (const part of pointer.split("/").slice(1)) target = target?.[part.replace(/~1/g, "/").replace(/~0/g, "~")];
    if (target === undefined) errors.push(`unresolved $ref ${node.$ref} in ${base}`);
  }
  for (const value of Object.values(node)) visit(value, base);
};
for (const [url, doc] of docs) visit(doc, url);
for (const url of OPENAPI_URLS) {
  const openapi = docs.get(url);
  const prefix = url.endsWith("admin-v1.json") ? "/api/v1/admin/" : url.endsWith("sync-v1.json") ? "/bundle/v1" : "/api/v1/";
  if (!/^3\.1\.\d+$/.test(openapi.openapi)) errors.push(`${url}: OpenAPI version must be 3.1.x, found ${openapi.openapi}`);
  for (const [route, item] of Object.entries(openapi.paths)) {
    if (!route.startsWith(prefix)) errors.push(`${url}: path outside ${prefix}: ${route}`);
    if (prefix === "/api/v1/" && route.startsWith("/api/v1/admin/")) errors.push(`${url}: administration belongs in admin-v1.json: ${route}`);
    for (const [method, op] of Object.entries(item)) if (method !== "parameters" && !op.operationId) errors.push(`${method.toUpperCase()} ${route} has no operationId`);
  }
}

// 3. Public test vectors. Schema-level defects must be rejected by the schemas; every other
// vector (valid or not) must be schema-valid, because its defect is cryptographic or semantic.
const SCHEMA_DEFECTS = new Set(["invalid-bom", "invalid-float", "invalid-path-traversal", "invalid-schema-major", "invalid-unsupported-version"]);
const vectorsDir = path.join(SPEC, "test-vectors", "v1");
const strict = createValidator({ closed: true });
const vectors = readdirSync(vectorsDir).filter((n) => existsSync(path.join(vectorsDir, n, "expected.json"))).sort();
for (const name of vectors) {
  const result = validateBundle(strict, path.join(vectorsDir, name, "bundle"));
  const trustProblems = strict.validate("trust", JSON.parse(readFileSync(path.join(vectorsDir, name, "trust.json"), "utf8")));
  const problems = [...result.problems, ...trustProblems.map((p) => `trust.json ${p}`)];
  if (SCHEMA_DEFECTS.has(name) && problems.length === 0) errors.push(`vector ${name}: schemas accepted a schema-level defect`);
  if (!SCHEMA_DEFECTS.has(name) && problems.length > 0) errors.push(`vector ${name}: ${problems.slice(0, 3).join("; ")}`);
}
for (const name of SCHEMA_DEFECTS) if (!vectors.includes(name)) errors.push(`expected vector ${name} is missing`);

// 4. Stable error codes are well formed and unique.
const codes = JSON.parse(readFileSync(path.join(SPEC, "v1", "error-codes.json"), "utf8"));
const list = Array.isArray(codes) ? codes : (codes.codes ?? []);
const seen = new Set();
for (const entry of list) {
  const code = entry.code ?? entry;
  if (!/^[A-Z][A-Z0-9_]*$/.test(code)) errors.push(`malformed error code ${code}`);
  if (seen.has(code)) errors.push(`duplicate error code ${code}`);
  seen.add(code);
}
if (seen.size === 0) errors.push("spec/v1/error-codes.json lists no codes");

// 5. The validator itself: closed mode rejects undocumented fields, open mode accepts them,
// x- extensions are allowed but must follow the strict JSON profile.
{
  const open = createValidator();
  const summary = { id: "edn_aaaaaaaaaaaaaaaaaaaaaaaaaa", work_id: "wrk_aaaaaaaaaaaaaaaaaaaaaaaaaa", title: "T", language: "en", date: { value: null, precision: "unknown" }, edition_statement: null, publisher: null, contributors: [], formats: [], readable: false, first_release: 1 };
  const work = { type: "work", id: "wrk_aaaaaaaaaaaaaaaaaaaaaaaaaa", titles: [{ value: "T" }] };
  const expectations = [
    ["closed accepts a documented API object", strict.validate("api:EditionSummary", summary).length === 0],
    ["closed rejects an undocumented API field", strict.validate("api:EditionSummary", { ...summary, surprise: 1 }).length > 0],
    ["open accepts an unknown API field", open.validate("api:EditionSummary", { ...summary, surprise: 1 }).length === 0],
    ["closed accepts an x- extension on a record", strict.validate("work", { ...work, "x-note": { depth: [1, "a", null] } }).length === 0],
    ["closed rejects an undocumented record field", strict.validate("work", { ...work, colour: "red" }).length > 0],
    ["fractional numbers are rejected in extensions", open.validate("work", { ...work, "x-ratio": 1.5 }).length > 0],
    ["integers beyond 2^53-1 are rejected", open.validate("api:FacetCount", { value: "x", count: 2 ** 53 }).length === 0 && open.validate("work", { ...work, "x-big": 2 ** 53 + 2 }).length > 0],
    ["unknown record types stay open", strict.validate("record", { type: "x-review", anything: true }).length === 0],
    ["records require their type tag", open.validate("work", { id: work.id, titles: work.titles }).length > 0],
  ];
  for (const [name, ok] of expectations) if (!ok) errors.push(`validator self-test failed: ${name}`);
}

// 6. Generated TypeScript types match the schemas.
const generator = spawnSync(process.execPath, [path.join(path.dirname(fileURLToPath(import.meta.url)), "generate.mjs")], { encoding: "utf8" });
if (generator.status !== 0) errors.push(generator.stderr.trim() || "type generation failed");

for (const e of errors) console.error(`error: ${e}`);
console.log(`contracts: ${docs.size} documents, ${compiled} schema targets compiled, ${refs} references, ${vectors.length} vectors, ${seen.size} error codes; ${errors.length} error(s)`);
process.exit(errors.length ? 1 : 0);
