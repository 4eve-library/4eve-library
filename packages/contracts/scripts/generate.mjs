// Generate TypeScript types from spec/v1/schemas and spec/openapi (node-v1.json, admin-v1.json, sync-v1.json).
//   node scripts/generate.mjs --write   regenerate generated/contracts.ts
//   node scripts/generate.mjs           fail if generated/contracts.ts is out of date (drift check)
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { ADMIN_OPENAPI_URL, BASE, OPENAPI_URL, SYNC_OPENAPI_URL, loadDocuments } from "../src/index.mjs";

const OUT = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "generated", "contracts.ts");
const docs = loadDocuments();

// Root documents emitted as named types (common.schema.json and record.schema.json have no root type).
const ROOTS = [
  ["common", null],
  ["work", "WorkRecord"],
  ["edition", "EditionRecord"],
  ["artifact", "ArtifactRecord"],
  ["rights", "RightsRecord"],
  ["format", "FormatDeclaration"],
  ["collection", "CollectionPointer"],
  ["release", "ReleaseManifest"],
  ["signature", "ReleaseSignature"],
  ["trust", "TrustReference"],
  ["delegation", "PublishingDelegation"],
  ["proposal", "SigningProposal"],
  ["public-identity", "PublicIdentity"],
  ["update-key", "UpdateKey"],
  ["update-target", "UpdateTargetInfo"],
  ["collection-policy", "CollectionPolicy"],
  ["missing-list", "MissingList"],
  ["personal-export", "PersonalExport"],
  ["node-card", "NodeCard"],
  ["contact-list", "ContactList"],
  ["ocr-layer", "OcrLayer"],
  ["graph", "KnowledgeGraph"],
];

const pascal = (s) => s.charAt(0).toUpperCase() + s.slice(1).replace(/[-_]([a-z0-9])/g, (_, c) => c.toUpperCase());
const names = new Map();
const order = [];

function register(url, pointer, name, node) {
  if (order.some((o) => o.name === name)) throw new Error(`type name collision: ${name}`);
  names.set(`${url}#${pointer}`, name);
  order.push({ name, url, node });
}

for (const [file, rootName] of ROOTS) {
  const url = `${BASE}v1/schemas/${file}.schema.json`;
  const doc = docs.get(url);
  if (!doc) throw new Error(`missing schema ${file}`);
  for (const [key, node] of Object.entries(doc.$defs ?? {})) register(url, `/$defs/${key}`, pascal(key), node);
  if (rootName) register(url, "", rootName, doc);
}
for (const [key, node] of Object.entries(docs.get(OPENAPI_URL).components.schemas)) register(OPENAPI_URL, `/components/schemas/${key}`, key, node);
// Curator workspace types are prefixed: they describe a separate, authenticated API.
for (const [key, node] of Object.entries(docs.get(ADMIN_OPENAPI_URL).components.schemas)) register(ADMIN_OPENAPI_URL, `/components/schemas/${key}`, `Admin${key}`, node);
// The bundle view between nodes is a third, separately versioned API.
for (const [key, node] of Object.entries(docs.get(SYNC_OPENAPI_URL).components.schemas)) register(SYNC_OPENAPI_URL, `/components/schemas/${key}`, `Sync${key}`, node);

function resolveRef(ref, base) {
  const abs = new URL(ref, base);
  const pointer = decodeURIComponent(abs.hash.slice(1));
  abs.hash = "";
  const doc = docs.get(abs.href);
  if (!doc) throw new Error(`unresolved $ref ${ref} (from ${base})`);
  let node = doc;
  for (const part of pointer.split("/").slice(1)) node = node?.[part.replace(/~1/g, "/").replace(/~0/g, "~")];
  if (node === undefined) throw new Error(`unresolved $ref ${ref} (from ${base})`);
  return { url: abs.href, pointer, node };
}

const comment = (text) => text.replace(/\*\//g, "*\\/").replace(/\s+/g, " ").trim();
const union = (types) => [...new Set(types)].join(" | ");
const arrayOf = (t) => (/[|&]/.test(t) ? `(${t})[]` : `${t}[]`);
const safeKey = (k) => (/^[A-Za-z_$][A-Za-z0-9_$]*$/.test(k) ? k : JSON.stringify(k));

function tsType(node, url, depth) {
  if (node === true) return "unknown";
  if (node.$ref) {
    const target = resolveRef(node.$ref, url);
    return names.get(`${target.url}#${target.pointer}`) ?? tsType(target.node, target.url, depth);
  }
  if ("const" in node) return JSON.stringify(node.const);
  if (node.enum) return union(node.enum.map((v) => JSON.stringify(v)));
  if (node.anyOf || node.oneOf) return union((node.anyOf ?? node.oneOf).map((n) => tsType(n, url, depth)));
  if (Array.isArray(node.type)) return union(node.type.map((t) => tsType({ ...node, type: t }, url, depth)));
  switch (node.type) {
    case "string":
      return "string";
    case "integer":
    case "number":
      return "number";
    case "boolean":
      return "boolean";
    case "null":
      return "null";
    case "array":
      return arrayOf(node.items ? tsType(node.items, url, depth) : "unknown");
    case "object":
      return objectType(node, url, depth);
    default:
      return node.properties ? objectType(node, url, depth) : "unknown";
  }
}

function objectType(node, url, depth) {
  const pad = "  ".repeat(depth + 1);
  const required = new Set(node.required ?? []);
  const lines = [];
  for (const [key, prop] of Object.entries(node.properties ?? {})) {
    if (prop.description) lines.push(`${pad}/** ${comment(prop.description)} */`);
    lines.push(`${pad}${safeKey(key)}${required.has(key) ? "" : "?"}: ${tsType(prop, url, depth + 1)};`);
  }
  const extension = node.patternProperties?.["^x-"];
  if (extension) lines.push(`${pad}[extension: \`x-\${string}\`]: ${tsType(extension, url, depth + 1)};`);
  if (!node.properties && !extension) {
    const values = node.additionalProperties && node.additionalProperties !== true ? tsType(node.additionalProperties, url, depth + 1) : "unknown";
    lines.push(`${pad}[key: string]: ${values};`);
  }
  return `{\n${lines.join("\n")}\n${"  ".repeat(depth)}}`;
}

const out = [
  "// Generated by packages/contracts/scripts/generate.mjs from spec/v1/schemas and spec/openapi (node-v1.json, admin-v1.json, sync-v1.json).",
  "// Do not edit: change the schemas and run `node packages/contracts/scripts/generate.mjs --write`.",
  "/* eslint-disable */",
  "",
];
for (const { name, url, node } of order) {
  const doc = node.description ?? node.title;
  if (doc) out.push(`/** ${comment(doc)} */`);
  const isInterface = (node.type === "object" || (!node.type && node.properties)) && node.properties && !node.anyOf && !node.oneOf;
  out.push(isInterface ? `export interface ${name} ${objectType(node, url, 0)}` : `export type ${name} = ${tsType(node, url, 0)};`);
  out.push("");
}
const text = out.join("\n");

if (process.argv.includes("--write")) {
  writeFileSync(OUT, text);
  console.log(`wrote ${path.relative(process.cwd(), OUT)} (${order.length} types)`);
} else {
  let current = "";
  try {
    current = readFileSync(OUT, "utf8");
  } catch {
    current = "";
  }
  if (current !== text) {
    console.error("generated/contracts.ts is out of date; run: node packages/contracts/scripts/generate.mjs --write");
    process.exit(1);
  }
  console.log(`generated types are current (${order.length} types)`);
}
