// Translation checks for CI: key parity, placeholders, CLDR plural categories,
// empty values and pseudo-locale drift. `--write` regenerates the pseudo-locale.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "messages");
const load = (name) => JSON.parse(readFileSync(join(root, name), "utf8"));
const en = load("en.json");
const locales = { ro: load("ro.json") };
const errors = [];
const warnings = [];
const SAME_OK = new Set(["app.name", "lang.en", "lang.ro", "theme.sepia", "format.text", "format.epub", "format.pdf", "cite.format.bibtex", "cite.format.ris", "cite.format.csl-json", "file.format", "fileRole.original", "textAccess.text", "search.filter.format", "role.editor", "curate.role.curator", "curate.role.operator", "curate.role.auditor", "curate.relation.curator", "curate.decision.title", "curate.case.decide", "curate.placement.node.operator", "curate.placement.rank", "curate.placement.kind.online", "curate.placement.kind.offline"]);

const placeholders = (value) => {
  const forms = typeof value === "string" ? [value] : Object.values(value);
  return new Set(forms.flatMap((f) => [...f.matchAll(/\{(\w+)\}/g)].map((m) => m[1])));
};
const eq = (a, b) => a.size === b.size && [...a].every((x) => b.has(x));

function pseudoize(text) {
  const map = { a: "á", e: "é", i: "í", o: "ó", u: "ú", c: "ç", n: "ñ", A: "Å", E: "É", I: "Î", O: "Ø", U: "Ü", s: "š", z: "ž", y: "ý" };
  const out = text.split(/(\{\w+\})/).map((part) => (part.startsWith("{") ? part : [...part].map((c) => map[c] ?? c).join(""))).join("");
  const pad = "·".repeat(Math.ceil(text.length * 0.35));
  return `⟦${out}${pad}⟧`;
}

function buildPseudo() {
  const out = {};
  for (const [key, value] of Object.entries(en)) {
    out[key] = typeof value === "string" ? pseudoize(value) : Object.fromEntries(Object.entries(value).map(([k, v]) => [k, pseudoize(v)]));
  }
  return out;
}

for (const [key, value] of Object.entries(en)) {
  if (typeof value === "string" ? value.trim() !== value || value === "" : !value.other) errors.push(`en: ${key} is empty, padded or lacks "other"`);
  if (typeof value !== "string") {
    for (const cat of new Intl.PluralRules("en").resolvedOptions().pluralCategories) {
      if (!(cat in value)) errors.push(`en: ${key} lacks plural category ${cat}`);
    }
  }
}

for (const [locale, table] of Object.entries(locales)) {
  const categories = new Intl.PluralRules(locale).resolvedOptions().pluralCategories;
  for (const key of Object.keys(en)) {
    if (!(key in table)) {
      errors.push(`${locale}: missing key ${key}`);
      continue;
    }
    const source = en[key];
    const target = table[key];
    if (typeof source !== typeof target) errors.push(`${locale}: ${key} must be ${typeof source === "string" ? "a string" : "a plural object"}`);
    if (typeof target === "string" && (target.trim() === "" || target.trim() !== target)) errors.push(`${locale}: ${key} is empty or padded`);
    if (typeof target === "object") {
      for (const cat of categories) if (!(cat in target)) errors.push(`${locale}: ${key} lacks plural category ${cat}`);
      for (const cat of Object.keys(target)) if (!categories.includes(cat)) errors.push(`${locale}: ${key} has unused plural category ${cat}`);
    }
    const a = placeholders(source);
    const b = placeholders(target);
    const pluralMayOmitCount = typeof target === "object" && eq(new Set([...a].filter((x) => x !== "count")), new Set([...b].filter((x) => x !== "count")));
    if (!eq(a, b) && !pluralMayOmitCount) errors.push(`${locale}: ${key} placeholders {${[...b].join(",")}} differ from English {${[...a].join(",")}}`);
    if (JSON.stringify(source) === JSON.stringify(target) && !SAME_OK.has(key)) warnings.push(`${locale}: ${key} is identical to English`);
  }
  for (const key of Object.keys(table)) if (!(key in en)) errors.push(`${locale}: unknown key ${key}`);
}

const pseudo = buildPseudo();
const pseudoPath = join(root, "pseudo.json");
const serialized = JSON.stringify(pseudo, null, 2) + "\n";
if (process.argv.includes("--write")) {
  writeFileSync(pseudoPath, serialized);
  console.log("wrote messages/pseudo.json");
} else {
  let current = "";
  try {
    current = readFileSync(pseudoPath, "utf8");
  } catch {
    errors.push("pseudo.json is missing; run node scripts/check.mjs --write");
  }
  if (current && current !== serialized) errors.push("pseudo.json is stale; run node scripts/check.mjs --write");
}

for (const w of warnings) console.warn(`warning: ${w}`);
for (const e of errors) console.error(`error: ${e}`);
console.log(`i18n: ${Object.keys(en).length} keys, locales en + ${Object.keys(locales).join(", ")} + pseudo; ${errors.length} error(s), ${warnings.length} warning(s)`);
process.exit(errors.length ? 1 : 0);
