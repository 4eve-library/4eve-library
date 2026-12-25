#!/usr/bin/env node
// The documentation site (site/mkdocs.yml). Gathers the pages named in its navigation from the
// repository into target/site/docs and rewrites their links, writes the home and download pages for
// the latest release (English and Romanian), adds Mermaid, builds target/site/html with MkDocs, and
// refuses a site that would load anything from another host.
//
//   node site/build.mjs [--no-build] [--release-json <file> | --no-release]
//
// The latest release comes from the GitHub API (GITHUB_TOKEN raises its rate limit); --release-json
// reads one saved from it instead, and --no-release (scripts/verify.mjs) writes the download pages
// as before a first release. MkDocs runs as
// `<MKDOCS_PYTHON or python> -m mkdocs` with site/requirements.txt installed.
import { spawnSync } from "node:child_process";
import { copyFileSync, cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { GROUPS, KINDS, REPOSITORY, classify, formatSize, parseSums } from "../scripts/downloads.mjs";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const opt = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const win = process.platform === "win32";
const out = path.join(root, "target", "site");
const docs = path.join(out, "docs");
const html = path.join(out, "html");
const GITHUB = `https://github.com/${REPOSITORY}`;
const SITE = `https://${REPOSITORY.split("/")[0]}.github.io/${REPOSITORY.split("/")[1]}`;
const MERMAID = "11.17.2";

function run(cmd, cmdArgs, opts = {}) {
  const r = spawnSync(cmd, cmdArgs, { stdio: "inherit", shell: win && /\.(cmd|bat)$/i.test(cmd), cwd: root, ...opts });
  if (r.status !== 0) throw new Error(`${cmd} ${cmdArgs.join(" ")} exited ${r.status ?? r.error?.message}`);
}
const write = (sitePath, text) => {
  mkdirSync(path.dirname(path.join(docs, sitePath)), { recursive: true });
  writeFileSync(path.join(docs, sitePath), text);
};

// --- Pages from the repository ----------------------------------------------------------------
const config = readFileSync(path.join(root, "site", "mkdocs.yml"), "utf8").replace(/\r\n/g, "\n");
const nav = config.slice(config.indexOf("\nnav:\n"));
const listPages = (dir, prefix = "") =>
  readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? listPages(path.join(dir, e.name), `${prefix}${e.name}/`) : e.name.endsWith(".md") ? [`${prefix}${e.name}`] : []));
/** Pages written for the site itself (site/pages): the home pages and the apps' privacy policy. */
const ownPages = listPages(path.join(root, "site", "pages"));
const generated = new Set(["download.md", "ro/download.md", ...ownPages]);
const sitePaths = [...nav.matchAll(/^\s*-\s+(?:[^:\n]+:\s+)?([\w./-]+\.md)\s*$/gm)].map((m) => m[1]);
/** Repository path → site path of every page copied from the repository. */
const pages = new Map(sitePaths.filter((p) => !generated.has(p)).map((p) => [p === "get-started.md" ? "README.md" : p, p]));
for (const f of readdirSync(path.join(root, "docs", "DECISIONS"))) {
  if (f.endsWith(".md") && !pages.has(`docs/DECISIONS/${f}`)) throw new Error(`docs/DECISIONS/${f} is missing from the navigation in site/mkdocs.yml`);
}

const problems = [];
const relative = (fromSite, toSite) => path.posix.relative(path.posix.dirname(fromSite), toSite) || path.posix.basename(toSite);
const isImage = (p) => /\.(png|jpe?g|gif|svg|webp)$/i.test(p);

/** Where a link in `repoPath` (shown at `sitePath`) should point on the site. */
function mapTarget(target, repoPath, sitePath) {
  if (/^[a-z][a-z0-9+.-]*:/i.test(target) || target.startsWith("#") || target.startsWith("//")) return target;
  const hash = target.indexOf("#");
  const anchor = hash >= 0 ? target.slice(hash) : "";
  const file = decodeURI(hash >= 0 ? target.slice(0, hash) : target);
  const resolved = path.posix.normalize(path.posix.join(path.posix.dirname(repoPath), file)).replace(/\/$/, "");
  if (resolved.startsWith("..")) {
    problems.push(`${repoPath}: link outside the repository: ${target}`);
    return target;
  }
  const onDisk = path.join(root, resolved);
  if (!existsSync(onDisk)) {
    problems.push(`${repoPath}: link to a missing file: ${target}`);
    return `${GITHUB}/blob/main/${resolved}${anchor}`;
  }
  const directory = statSync(onDisk).isDirectory();
  const page = pages.get(directory ? `${resolved}/README.md` : resolved);
  if (page) return `${relative(sitePath, page)}${anchor}`;
  if (!directory && isImage(resolved)) {
    mkdirSync(path.dirname(path.join(docs, resolved)), { recursive: true });
    copyFileSync(onDisk, path.join(docs, resolved));
    return relative(sitePath, resolved);
  }
  return `${GITHUB}/${directory ? "tree" : "blob"}/main/${resolved}${anchor}`;
}

/** Rewrites Markdown and HTML links outside code blocks and code spans. */
function rewriteLinks(text, repoPath, sitePath) {
  let fence = null;
  return text
    .split("\n")
    .map((line) => {
      const marker = /^\s*(`{3,}|~{3,})/.exec(line)?.[1];
      if (fence) {
        if (marker && marker[0] === fence[0] && marker.length >= fence.length && line.trim() === marker) fence = null;
        return line;
      }
      if (marker) {
        fence = marker;
        return line;
      }
      const map = (target) => mapTarget(target, repoPath, sitePath);
      // Left to right, a code span is kept as it is; a link's text may itself hold code spans.
      const token = /(`+)[^`][\s\S]*?\1|(!?\[(?:[^\]`]|`[^`]*`)*\]\()(<[^>]+>|[^)\s]+)((?:\s+"[^"]*")?\))|\b((?:href|src)=")([^"]+)(")/g;
      return line
        .replace(token, (all, ticks, head, target, tail, attr, value, quote) => {
          if (ticks) return all;
          if (head) return head + (target.startsWith("<") ? `<${map(target.slice(1, -1))}>` : map(target)) + tail;
          return attr + map(value) + quote;
        })
        .replace(/^(\s*\[[^\]]+\]:\s*)(\S+)/, (_, head, target) => head + map(target));
    })
    .join("\n");
}

rmSync(docs, { recursive: true, force: true });
mkdirSync(docs, { recursive: true });
for (const [repoPath, sitePath] of pages) {
  const source = path.join(root, repoPath);
  if (!existsSync(source)) throw new Error(`site/mkdocs.yml names ${sitePath}, but ${repoPath} does not exist`);
  const text = readFileSync(source, "utf8")
    .replace(/\r\n/g, "\n")
    .replace(/<!-- site:skip -->[\s\S]*?<!-- \/site:skip -->\n*/g, "");
  write(sitePath, rewriteLinks(text, repoPath, sitePath));
}
mkdirSync(path.join(docs, "assets"), { recursive: true });
cpSync(path.join(root, "site", "assets"), path.join(docs, "assets"), { recursive: true });
copyFileSync(path.join(root, "docs", "assets", "logo.svg"), path.join(docs, "assets", "logo.svg"));
for (const shot of readdirSync(path.join(root, "docs", "screenshots"))) {
  mkdirSync(path.join(docs, "docs", "screenshots"), { recursive: true });
  copyFileSync(path.join(root, "docs", "screenshots", shot), path.join(docs, "docs", "screenshots", shot));
}

// --- Mermaid, served by the site itself --------------------------------------------------------
const cache = path.join(out, "cache");
const mermaidJs = path.join(cache, `mermaid-${MERMAID}`, "package", "dist", "mermaid.min.js");
if (!existsSync(mermaidJs)) {
  mkdirSync(path.join(cache, `mermaid-${MERMAID}`), { recursive: true });
  // npm checks the archive against the registry's integrity hash.
  run(win ? "npm.cmd" : "npm", ["pack", `mermaid@${MERMAID}`, "--pack-destination", cache, "--silent"]);
  const tar = win ? path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar";
  run(tar, ["-xzf", path.join(cache, `mermaid-${MERMAID}.tgz`), "-C", path.join(cache, `mermaid-${MERMAID}`), "package/dist/mermaid.min.js", "package/LICENSE"]);
}
copyFileSync(mermaidJs, path.join(docs, "assets", "mermaid.min.js"));
copyFileSync(path.join(cache, `mermaid-${MERMAID}`, "package", "LICENSE"), path.join(docs, "assets", "mermaid-LICENSE.txt"));

// --- The latest release -----------------------------------------------------------------------
async function latestRelease() {
  if (args.includes("--no-release")) return null;
  if (opt("--release-json")) return JSON.parse(readFileSync(opt("--release-json"), "utf8"));
  const headers = { Accept: "application/vnd.github+json", "User-Agent": "4eve-library-site" };
  if (process.env.GITHUB_TOKEN) headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
  const res = await fetch(`https://api.github.com/repos/${REPOSITORY}/releases/latest`, { headers });
  if (res.status === 404) return null;
  if (!res.ok) throw new Error(`GitHub API: ${res.status} ${await res.text()}`);
  return res.json();
}
const release = await latestRelease();
let assets = [];
if (release) {
  assets = release.assets.map((a) => ({ name: a.name, size: a.size, url: a.browser_download_url, sha256: /^sha256:([0-9a-f]{64})$/.exec(a.digest ?? "")?.[1] }));
  const sums = assets.find((a) => a.name === "SHA256SUMS");
  if (sums) {
    const listed = parseSums(await (await fetch(sums.url)).text());
    for (const a of assets) {
      if (listed.has(a.name) && a.sha256 && a.sha256 !== listed.get(a.name)) throw new Error(`${a.name}: SHA256SUMS and GitHub disagree`);
      a.sha256 ??= listed.get(a.name);
    }
  }
}
const version = release ? release.tag_name.replace(/^v/, "") : null;
// Set by scripts/release-notes.mjs --built-locally: files built without GitHub Actions, no attestations.
const builtLocally = Boolean(release?.body?.includes("<!-- 4eve:built-locally -->"));
const certificate = /^(?:[0-9A-F]{2}:){31}[0-9A-F]{2}$/m.exec(readFileSync(path.join(root, "apps", "mobile", "release-certificate.txt"), "utf8"))?.[0];

// --- Download pages (English, Romanian) ------------------------------------------------------
const T = {
  en: {
    title: "Download",
    heading: "Download 4Eve Library",
    none: `No version has been published yet. Until the first release, build 4Eve Library from source: [Get started](${"get-started.md"}) and [building from source](docs/BUILD.md).`,
    published: (v, date) => `**Version ${v}**, published ${date}`,
    notes: "release notes",
    all: "all releases",
    builtBy: "Every file below was built by GitHub Actions from this version's published source, is listed in `SHA256SUMS` and has a build-provenance attestation:",
    builtByLocal: "The files below were built by the maintainer from this version's published source, because GitHub Actions was not available to the project at the time. They are listed in `SHA256SUMS` but have no build-provenance attestations:",
    noMac: "**Mac:** this version has no macOS builds; on a Mac, [build from source](docs/BUILD.md).",
    howToCheck: "how to check a file",
    file: "File",
    for: "For",
    size: "Size",
    sha: "SHA-256",
    downloadFor: (label) => `Download: ${label}`,
    windowsFirst: "**First start.** The installer is not code-signed yet, so Windows SmartScreen may say that it protected your PC: choose **More info**, then **Run anyway**. Check the file first (see below) to be sure it is the one published here.",
    macFirst: "**First start.** The app is not notarized by Apple yet. Open the disk image and drag *4Eve Library* to *Applications*; the first time, open it with Control-click (or right-click) → **Open**, or allow it in **System Settings → Privacy & Security → Open Anyway**.",
    linuxFirst: "**AppImage:** make it executable (`chmod +x 4eve-desktop-*.AppImage`) and run it. **Debian and Ubuntu:** `sudo apt install ./4eve-desktop-*.deb` installs it with the web view it needs (WebKitGTK 4.1).",
    androidInstall: "**Installing.** Open the downloaded file on the phone or tablet and, when Android asks, allow your browser or file manager to install unknown apps. The app is signed with the project's key; its certificate's SHA-256 fingerprint is:",
    androidCheck: "`apksigner verify --print-certs` shows the same fingerprint, without colons. An update is only accepted over an installation signed with the same key.",
    cliStart: "Unpack the archive and, in its folder:",
    cliMac: "On macOS, a command-line tool downloaded with a browser may be refused the first time; `xattr -d com.apple.quarantine 4eve` allows it after you have checked the file.",
    cliMore: "The [operator guide](docs/OPERATOR.md) and the [deployment guide](deploy/README.md) cover running a node for other people (systemd, containers, HTTPS).",
    check: "Check a download",
    checkIntro: "Compare the SHA-256 of the file you downloaded with the one listed here and in `SHA256SUMS`:",
    attest: "With the [GitHub CLI](https://cli.github.com/), an attestation shows that a file was built by this repository's release workflow from the tagged source:",
    allSums: "SHA-256 of every file",
    other: "Other ways to get it",
    source: "**From source:** [get started](get-started.md) and [reproducible builds](docs/BUILD.md).",
    older: (url) => `**Older versions** and their notes: [all releases](${url}).`,
    ios: "**iPhone and iPad:** there is no iOS app yet; the web app served by a library node works in Safari.",
    date: (d) => new Intl.DateTimeFormat("en-GB", { dateStyle: "long", timeZone: "UTC" }).format(d),
  },
  ro: {
    title: "Descărcare",
    heading: "Descarcă 4Eve Library",
    none: "Nicio versiune nu a fost publicată încă. Până la prima versiune, 4Eve Library se construiește din sursă: [primii pași](../get-started.md) și [construirea din sursă](../docs/BUILD.md) (în engleză).",
    published: (v, date) => `**Versiunea ${v}**, publicată pe ${date}`,
    notes: "note de versiune",
    all: "toate versiunile",
    builtBy: "Fiecare fișier de mai jos a fost construit de GitHub Actions din sursa publicată a acestei versiuni, apare în `SHA256SUMS` și are o atestare a provenienței:",
    builtByLocal: "Fișierele de mai jos au fost construite de autorul proiectului din sursa publicată a acestei versiuni, pentru că GitHub Actions nu era disponibil atunci. Apar în `SHA256SUMS`, dar nu au atestări ale provenienței:",
    noMac: "**Mac:** această versiune nu are build-uri pentru macOS; pe un Mac, [construiește din sursă](../docs/BUILD.md) (în engleză).",
    howToCheck: "cum verifici un fișier",
    file: "Fișier",
    for: "Pentru",
    size: "Mărime",
    sha: "SHA-256",
    downloadFor: (label) => `Descarcă: ${label}`,
    windowsFirst: "**Prima pornire.** Programul de instalare nu este încă semnat digital, așa că Windows SmartScreen poate spune că ți-a protejat calculatorul: alege **Mai multe informații**, apoi **Executare oricum**. Verifică întâi fișierul (mai jos) ca să fii sigur că este cel publicat aici.",
    macFirst: "**Prima pornire.** Aplicația nu este încă notarizată de Apple. Deschide imaginea de disc și trage *4Eve Library* în *Aplicații*; prima dată, deschide-o cu Control-clic (sau clic dreapta) → **Deschide**, ori permite-o din **Setări sistem → Confidențialitate și securitate → Deschide oricum**.",
    linuxFirst: "**AppImage:** fă fișierul executabil (`chmod +x 4eve-desktop-*.AppImage`) și pornește-l. **Debian și Ubuntu:** `sudo apt install ./4eve-desktop-*.deb` îl instalează împreună cu componenta web de care are nevoie (WebKitGTK 4.1).",
    androidInstall: "**Instalare.** Deschide fișierul descărcat pe telefon sau tabletă și, când Android întreabă, permite browserului sau managerului de fișiere să instaleze aplicații necunoscute. Aplicația este semnată cu cheia proiectului; amprenta SHA-256 a certificatului ei este:",
    androidCheck: "`apksigner verify --print-certs` arată aceeași amprentă, fără două puncte. O actualizare este acceptată doar peste o instalare semnată cu aceeași cheie.",
    cliStart: "Dezarhivează arhiva și, în folderul ei:",
    cliMac: "Pe macOS, o unealtă din linia de comandă descărcată cu un browser poate fi refuzată prima dată; `xattr -d com.apple.quarantine 4eve` o permite după ce ai verificat fișierul.",
    cliMore: "[Ghidul operatorului](../docs/OPERATOR.md) și [ghidul de instalare](../deploy/README.md) (în engleză) descriu rularea unui nod pentru alți oameni (systemd, containere, HTTPS).",
    check: "Verifică un fișier descărcat",
    checkIntro: "Compară SHA-256 al fișierului descărcat cu cel de aici și din `SHA256SUMS`:",
    attest: "Cu [GitHub CLI](https://cli.github.com/), o atestare arată că fișierul a fost construit de fluxul de lansare al acestui depozit, din sursa versiunii:",
    allSums: "SHA-256 pentru fiecare fișier",
    other: "Alte variante",
    source: "**Din sursă:** [primii pași](../get-started.md) și [construcții reproductibile](../docs/BUILD.md) (în engleză).",
    older: (url) => `**Versiunile anterioare** și notele lor: [toate versiunile](${url}).`,
    ios: "**iPhone și iPad:** nu există încă o aplicație iOS; aplicația web servită de un nod de bibliotecă funcționează în Safari.",
    date: (d) => new Intl.DateTimeFormat("ro-RO", { dateStyle: "long", timeZone: "UTC" }).format(d),
  },
};

function downloadPage(lang) {
  const t = T[lang];
  const lines = ["---", `title: ${t.title}`, "---", "", `# ${t.heading}`, ""];
  if (!release) return `${[...lines, t.none, ""].join("\n")}`;
  const { groups } = classify(assets);
  const by = (id) => assets.find((a) => KINDS.find((k) => k.id === id).re.test(a.name));
  const link = (a, primary = true, icon = "material-download") => `[:${icon}: ${a.name}](${a.url}){ .md-button${primary ? " .md-button--primary" : ""} }`;
  const meta = (a) => `<span class="fe-file">${KINDS.find((k) => k.re.test(a.name)).label[lang]} · ${formatSize(a.size)}${a.sha256 ? ` · SHA-256 <code>${a.sha256}</code>` : ""}</span>`;
  const indent = (block) => block.split("\n").map((l) => (l ? `    ${l}` : l)).join("\n");
  const releaseUrl = release.html_url;
  lines.push(
    `${t.published(version, t.date(new Date(release.published_at)))} · [${t.notes}](${releaseUrl}) · [${t.all}](${GITHUB}/releases)`,
    "",
    `${builtLocally ? t.builtByLocal : t.builtBy} [${t.howToCheck}](#check).`,
    "",
  );
  const group = (id) => GROUPS.find((g) => g.id === id);
  if (groups.some((g) => g.id === "desktop")) {
    lines.push(`## ${group("desktop").title[lang]} { #desktop }`, "", group("desktop").intro[lang], "");
    const tabs = [
      ["Windows", [by("desktop-windows")], t.windowsFirst],
      ["macOS", [by("desktop-macos")], t.macFirst],
      ["Linux", [by("desktop-appimage"), by("desktop-deb")], t.linuxFirst],
    ];
    for (const [name, files, note] of tabs) {
      const present = files.filter(Boolean);
      if (!present.length) continue;
      lines.push(`=== "${name}"`, "", indent([present.map((a, i) => link(a, i === 0)).join("\n"), "", ...present.map((a) => `${meta(a)}<br>`), "", note].join("\n")), "");
    }
  }
  const apk = by("android");
  if (apk) {
    lines.push(`## ${group("android").title[lang]} { #android }`, "", group("android").intro[lang], "", link(apk, true, "material-android"), "", meta(apk), "", t.androidInstall, "");
    if (certificate) lines.push(`<p class="fe-sha"><code>${certificate}</code></p>`, "");
    lines.push(t.androidCheck, "");
  }
  const cli = groups.find((g) => g.id === "cli");
  if (cli) {
    lines.push(`## ${cli.title[lang]} { #cli }`, "", cli.intro[lang], "", `| ${t.for} | ${t.file} | ${t.size} |`, "| --- | --- | --- |");
    for (const a of cli.files) lines.push(`| ${a.kind.label[lang]} | [\`${a.name}\`](${a.url}) | ${formatSize(a.size)} |`);
    lines.push(
      "",
      t.cliStart,
      "",
      "```sh",
      lang === "ro" ? "./4eve demo --workdir demo                   # .\\4eve.exe pe Windows" : "./4eve demo --workdir demo                   # .\\4eve.exe on Windows",
      lang === "ro" ? "./4eve serve --root demo/library --web web   # apoi deschide http://127.0.0.1:8080/" : "./4eve serve --root demo/library --web web   # then open http://127.0.0.1:8080/",
      "```",
      "",
      ...(cli.files.some((a) => a.kind.os === "macos") ? [t.cliMac, ""] : []),
      t.cliMore,
      "",
    );
  }
  const example = by("desktop-windows")?.name ?? assets[0]?.name ?? "file";
  lines.push(
    `## ${t.check} { #check }`,
    "",
    t.checkIntro,
    "",
    '=== "Windows"',
    "",
    indent(["```powershell", `Get-FileHash .\\${example} -Algorithm SHA256`, "```"].join("\n")),
    "",
    '=== "macOS"',
    "",
    indent(["```sh", `shasum -a 256 ${by("desktop-macos")?.name ?? example}`, "```"].join("\n")),
    "",
    '=== "Linux"',
    "",
    indent(["```sh", "sha256sum --check --ignore-missing SHA256SUMS", "```"].join("\n")),
    "",
    ...(builtLocally ? [] : [t.attest, "", "```sh", `gh attestation verify ${example} --repo ${REPOSITORY}`, "```", ""]),
    `??? note "${t.allSums}"`,
    "",
    indent([`| ${t.file} | ${t.sha} |`, "| --- | --- |", ...assets.filter((a) => a.sha256).map((a) => `| [\`${a.name}\`](${a.url}) | <code>${a.sha256}</code> |`)].join("\n")),
    "",
    `## ${t.other}`,
    "",
    ...(assets.some((a) => KINDS.some((k) => k.os === "macos" && k.re.test(a.name))) ? [] : [`* ${t.noMac}`]),
    `* ${t.source}`,
    `* ${t.older(`${GITHUB}/releases`)}`,
    `* ${t.ios}`,
    "",
  );
  return lines.join("\n");
}

for (const [lang, sitePath] of [
  ["en", "download.md"],
  ["ro", "ro/download.md"],
]) {
  write(sitePath, downloadPage(lang));
}
for (const sitePath of ownPages) {
  write(sitePath, readFileSync(path.join(root, "site", "pages", sitePath), "utf8").replace(/\r\n/g, "\n").replaceAll("{{version}}", version ?? ""));
}

for (const p of problems) console.error(`site: ${p}`);
if (problems.length) {
  console.error(`site: ${problems.length} broken link(s)`);
  process.exit(1);
}
console.log(`site: ${pages.size} pages from the repository; ${release ? `release ${version}, ${assets.length} files` : "no release yet"}`);

// --- Build, then make sure nothing loads from another host --------------------------------------
if (!args.includes("--no-build")) {
  run(process.env.MKDOCS_PYTHON ?? "python", ["-m", "mkdocs", "build", "--strict", "--clean", "--config-file", path.join(root, "site", "mkdocs.yml")], { env: { ...process.env, NO_MKDOCS_2_WARNING: "1" } });
  const external = [];
  const own = new URL(SITE).host;
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (/\.(html|css)$/.test(entry.name)) {
        const text = readFileSync(full, "utf8");
        const loads = [
          ...text.matchAll(/<(?:script|img|iframe|source|video|audio|embed)\b[^>]*\bsrc="(https?:)?\/\/([^/"]+)/g),
          ...text.matchAll(/<link\b(?=[^>]*\brel="(?:stylesheet|preconnect|preload|prefetch|dns-prefetch|icon|modulepreload)")[^>]*\bhref="(https?:)?\/\/([^/"]+)/g),
          ...text.matchAll(/url\(\s*["']?(https?:)?\/\/([^/"')]+)/g),
        ];
        for (const m of loads) if (m[2] !== own) external.push(`${path.relative(html, full)}: ${m[2]}`);
      }
    }
  };
  walk(html);
  if (external.length) {
    console.error(`site: content loaded from other hosts:\n  ${[...new Set(external)].join("\n  ")}`);
    process.exit(1);
  }
  console.log(`site: built ${path.relative(root, html)}; nothing loads from another host`);
}
