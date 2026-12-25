// Interchange documents emitted by the reference CLI must match the closed schemas: an exported
// public identity, exported release and delegation proposals, detached signatures made on a
// custodian's own device, a bundle whose active release a delegate signed, public update keys,
// the 4Eve metadata of published update targets, node cards, contact lists, signed inventories and\n// OCR layers. Run after `cargo build -p four_eve_cli` (the OCR layer needs the default features).
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { SPEC, createValidator, validateBundle } from "../src/index.mjs";

const root = path.resolve(SPEC, "..");
const exe = path.join(root, "target", "debug", process.platform === "win32" ? "4eve.exe" : "4eve");
const tmp = mkdtempSync(path.join(os.tmpdir(), "4eve-contracts-"));
const env = { ...process.env, FOUR_EVE_SIMULATED_TIME: "2026-03-01T10:00:00Z" };
delete env.FOUR_EVE_ROOT;
const strict = createValidator({ closed: true });
const errors = [];
let checked = 0;

const run = (ws, ...args) => {
  const r = spawnSync(exe, ["--json", ...args, "--root", ws], { encoding: "utf8", env });
  if (r.status !== 0) throw new Error(`4eve ${args.join(" ")} exited ${r.status}: ${r.stderr || r.error?.message}`);
  return JSON.parse(r.stdout || "null");
};
const check = (schema, file) => {
  checked += 1;
  for (const e of strict.validate(schema, JSON.parse(readFileSync(file, "utf8")))) errors.push(`${path.relative(tmp, file)} [${schema}] ${e}`);
};
const checkSignatures = (dir) => {
  const files = readdirSync(path.join(dir, "signatures"));
  if (files.length === 0) errors.push(`${path.relative(tmp, dir)}: no signature was written`);
  for (const f of files) check("signature", path.join(dir, "signatures", f));
};

try {
  const lib = path.join(tmp, "library");
  const device = path.join(tmp, "custodian-device");
  run(lib, "init", "--demo");
  run(device, "init", "--demo");
  run(device, "identity", "create", "dan", "--role", "curator");
  const identity = path.join(tmp, "dan.public.json");
  run(device, "identity", "export", "dan", "--output", identity);
  check("public-identity", identity);

  run(lib, "identity", "create", "ana", "--role", "curator");
  run(lib, "identity", "create", "rev", "--role", "rights-reviewer");
  run(lib, "identity", "create", "pub-bot", "--role", "publisher");
  run(lib, "identity", "import", "dan", "--from", identity, "--role", "curator");
  run(lib, "collection", "create", "joint", "--title", "Joint stewardship", "--curator", "ana", "--curator", "dan", "--reviewer", "rev", "--threshold", "2");
  run(lib, "import", path.join(root, "fixtures", "recovery"), "--collection", "joint", "--stage", "--as", "ana");
  for (const item of run(lib, "review", "list", "--collection", "joint")) {
    run(lib, "review", "approve", item.item_id, "--as", "rev", "--reason", "Test-only permission confirmed");
  }

  const release = run(lib, "release", "create", "--collection", "joint", "--as", "ana");
  const releaseDir = path.join(tmp, "release-proposal");
  run(lib, "proposal", "export", release.proposal.proposal_id, "--output", releaseDir);
  check("proposal", path.join(releaseDir, "proposal.json"));
  check("release", path.join(releaseDir, "release.json"));
  run(device, "sign", releaseDir, "--as", "dan");
  checkSignatures(releaseDir);
  run(lib, "proposal", "attach", release.proposal.proposal_id, "--from", releaseDir);

  const delegation = run(lib, "collection", "delegate", "joint", "--to", "pub-bot", "--until", "2026-04-30T00:00:00Z", "--as", "ana");
  const delegationDir = path.join(tmp, "delegation-proposal");
  run(lib, "proposal", "export", delegation.proposal.proposal_id, "--output", delegationDir);
  check("proposal", path.join(delegationDir, "proposal.json"));
  check("delegation", path.join(delegationDir, "delegation.json"));
  run(device, "sign", delegationDir, "--as", "dan");
  checkSignatures(delegationDir);
  run(lib, "proposal", "attach", delegation.proposal.proposal_id, "--from", delegationDir);

  const delegated = run(lib, "release", "create", "--collection", "joint", "--as", "pub-bot");
  if (delegated.sequence !== 2) errors.push(`expected the delegate to publish release 2, got ${JSON.stringify(delegated)}`);
  const bundle = validateBundle(strict, path.join(lib, "collections", "joint"));
  // The knowledge graph (AI-03) of the active release, as exported for the public.
  const graphFile = path.join(tmp, "graph.json");
  run(lib, "graph", "export", "--collection", "joint", "--output", graphFile);
  check("graph", graphFile);
  // ... and one with quotations, every kind of inference and a reviewer's decision.
  const texts = path.join(tmp, "graph-texts");
  mkdirSync(texts);
  const books = [
    ["chronicle", "River Chronicle", "Ion Voicu", "River Chronicle\n\nThe stone bridge over the Jiu was finished in 1891, after two floods.\n\nThe mill opened in 1850 on the left bank of the Jiu.\n"],
    ["register", "Town Register", "Voicu, Ion", "Town Register\n\nThe stone bridge over the Jiu was finished in 1893.\n\nAs the River Chronicle tells it, the mill opened in 1850 on the left bank of the Jiu.\n"],
  ];
  const open = [{ actions: ["hold", "preserve", "index", "display_metadata", "read", "machine_process"], audience: "public" }];
  for (const [key, , , body] of books) writeFileSync(path.join(texts, `${key}.txt`), body);
  writeFileSync(
    path.join(texts, "4eve-import.json"),
    JSON.stringify({
      schema: "4eve.import/1",
      source: { name: "Contract test", terms: "Test-only permission.", provenance: "Written by emitted.mjs." },
      works: books.map(([key, title, author]) => ({ key, titles: [{ value: title, lang: "en" }], contributors: [{ name: author, role: "author" }], subjects: [{ value: "Bridges" }] })),
      editions: books.map(([key, title]) => ({
        key, work: key, title, language: "en", publisher: "River Press",
        files: [{ path: `${key}.txt`, media_type: "text/plain; charset=utf-8", role: "original", text_access: "text" }],
        rights: { basis: "test-only", statement: "Test-only permission.", grants: open },
      })),
    }),
  );
  run(lib, "collection", "create", "graphs", "--title", "Graph contract", "--curator", "ana", "--reviewer", "rev");
  run(lib, "import", texts, "--collection", "graphs", "--stage", "--as", "ana");
  for (const item of run(lib, "review", "list", "--collection", "graphs")) run(lib, "review", "approve", item.item_id, "--as", "rev", "--reason", "Test-only permission confirmed");
  run(lib, "release", "create", "--collection", "graphs", "--as", "ana");
  const inferred = run(lib, "graph", "pending", "--collection", "graphs");
  const kinds = new Set(inferred.map((p) => p.edge.kind));
  for (const kind of ["same-name", "mentions", "supports", "conflicts"]) if (!kinds.has(kind)) errors.push(`graph contract fixture: no ${kind} edge was inferred`);
  run(lib, "graph", "review", inferred[0].edge.id, "--reject", "--reason", "Contract test", "--as", "rev", "--collection", "graphs");
  const reviewed = path.join(tmp, "graph-reviewed.json");
  run(lib, "graph", "export", "--collection", "graphs", "--with-rejected", "--output", reviewed);
  check("graph", reviewed);
  if (!readFileSync(reviewed, "utf8").includes('"decision": "rejected"')) errors.push("graph contract fixture: the decision is missing from the export");
  checked += bundle.documents;
  errors.push(...bundle.problems);

  // Federation (M4): the node card and contact list operators exchange, and the signed inventory.
  run(lib, "identity", "create", "op", "--role", "operator");
  run(lib, "node", "init", "--operator", "Contract test archive", "--domain", "provider=selfhosted", "--domain", "site=room-1", "--as", "op");
  const card = path.join(tmp, "node-card.json");
  run(lib, "node", "card", "--output", card);
  check("node-card", card);
  const contacts = path.join(tmp, "contacts.json");
  run(lib, "node", "card", "--contacts", "--output", contacts);
  check("contact-list", contacts);
  const inventory = run(lib, "node", "inventory");
  checked += 1;
  for (const e of strict.validate("sync:SignedInventory", inventory)) errors.push(`node inventory [sync:SignedInventory] ${e}`);

  // Application updates (ADR-0013): public key files and each target's "x-4eve" metadata.
  const keys = path.join(tmp, "update-keys");
  const tool = (...args) => {
    const r = spawnSync(exe, ["--json", ...args], { encoding: "utf8", env });
    if (r.status !== 0) throw new Error(`4eve ${args.join(" ")} exited ${r.status}: ${r.stderr || r.error?.message}`);
    return JSON.parse(r.stdout || "null");
  };
  for (const name of ["root", "targets", "snapshot", "timestamp"]) {
    tool("dist", "keygen", "--output", path.join(keys, `${name}.pk8`));
    check("update-key", path.join(keys, `${name}.pub.json`));
  }
  const updates = path.join(tmp, "update-repo");
  const pub = (name) => path.join(keys, `${name}.pub.json`);
  tool("dist", "init", updates, "--root-key", path.join(keys, "root.pk8"), "--targets-key", pub("targets"), "--snapshot-key", pub("snapshot"), "--timestamp-key", pub("timestamp"));
  const signing = ["targets", "snapshot", "timestamp"].flatMap((name) => ["--key", path.join(keys, `${name}.pk8`)]);
  const build = path.join(root, "fixtures", "recovery", "lamp.txt");
  tool("dist", "publish", updates, "--artifact", build, "--version", "1.0.0", "--platform", "test-os", "--recommend", ...signing);
  tool("dist", "publish", updates, "--artifact", build, "--version", "1.1.0-rc.1", "--channel", "beta", "--platform", "test-os", "--rollout-percent", "10", "--recommend", ...signing);
  const meta = path.join(updates, "metadata");
  const newest = readdirSync(meta).filter((f) => /^[0-9]+\.targets\.json$/.test(f)).sort((a, b) => parseInt(b, 10) - parseInt(a, 10))[0];
  const targets = Object.values(JSON.parse(readFileSync(path.join(meta, newest), "utf8")).signed.targets);
  if (targets.length !== 2) errors.push(`expected 2 update targets, found ${targets.length}`);
  for (const target of targets) {
    checked += 1;
    for (const e of strict.validate("update-target", target.custom?.["x-4eve"])) errors.push(`${newest} [update-target] ${e}`);
  }

  // OCR (AI-01): the word layer written from another engine's hOCR. Recognition reads only the
  // hOCR here, so the scan file needs no real image.
  const scans = path.join(tmp, "scans");
  mkdirSync(path.join(scans, "scans"), { recursive: true });
  writeFileSync(path.join(scans, "scans", "page.png"), "not decoded by ocr prepare --hocr");
  const grants = [{ actions: ["hold", "preserve", "display_metadata"], audience: "public" }, { actions: ["ocr"], audience: "public" }];
  writeFileSync(
    path.join(scans, "4eve-import.json"),
    JSON.stringify({
      schema: "4eve.import/1",
      source: { name: "Contract test", terms: "Test-only permission.", provenance: "Written by emitted.mjs." },
      works: [{ key: "w", titles: [{ value: "Ledger", lang: "en" }] }],
      editions: [{ key: "e", work: "w", title: "Ledger", language: "en", files: [{ key: "scan", path: "scans/page.png", media_type: "image/png", role: "original" }], rights: { basis: "test-only", statement: "Test-only permission.", grants } }],
    }),
  );
  const hocr = path.join(tmp, "hocr");
  mkdirSync(hocr);
  writeFileSync(
    path.join(hocr, "page.png.hocr"),
    `<html><head><meta name='ocr-system' content='tesseract 5.3.0' /></head><body><div class='ocr_page' title='bbox 0 0 100 40'><p class='ocr_par'><span class='ocr_line' title='bbox 2 2 90 20'><span class='ocrx_word' title='bbox 2 2 40 20; x_wconf 93'>Mill</span><span class='ocrx_word' title='bbox 44 2 90 20'>1887</span></span></p></div></body></html>`,
  );
  const recognized = path.join(tmp, "recognized");
  tool("ocr", "prepare", scans, "--output", recognized, "--hocr", hocr);
  check("ocr-layer", path.join(recognized, "ocr", "page.ocr.json"));
} catch (e) {
  errors.push(e.message);
} finally {
  rmSync(tmp, { recursive: true, force: true });
}

for (const e of errors) console.error(`error: ${e}`);
console.log(`emitted documents: ${checked} checked against closed schemas; ${errors.length} error(s)`);
process.exit(errors.length ? 1 : 0);
