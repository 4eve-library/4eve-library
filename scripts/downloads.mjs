// The files a release publishes: what each one is for, in English and Romanian. Used by
// scripts/release-notes.mjs (the GitHub release text) and site/build.mjs (the download pages), so
// both describe the same files the same way.
//
// Names are made by .github/workflows/release.yml (desktop and Android) and scripts/release.mjs
// (command-line archives, named after the update client's platforms).

export const REPOSITORY = "4eve-library/4eve-library";

/** Groups in the order they are shown. */
export const GROUPS = [
  {
    id: "desktop",
    title: { en: "Desktop app", ro: "Aplicația pentru calculator" },
    intro: {
      en: "Open libraries kept in folders or on removable media, check them against a trusted reference, read offline, and optionally keep copies as a volunteer.",
      ro: "Deschide biblioteci păstrate în foldere sau pe suporturi externe, le verifică față de o referință de încredere, le citește offline și, opțional, păstrează copii ca voluntar.",
    },
  },
  {
    id: "android",
    title: { en: "Android app", ro: "Aplicația Android" },
    intro: {
      en: "Browse a library node's collections, search and read, and keep a chosen few editions on the phone, each checked against its published checksum.",
      ro: "Răsfoiește colecțiile unui nod de bibliotecă, caută și citește, și păstrează pe telefon câteva ediții alese, fiecare verificată după suma de control publicată.",
    },
  },
  {
    id: "cli",
    title: { en: "Command-line tool and library node (4eve)", ro: "Unealta din linia de comandă și nodul de bibliotecă (4eve)" },
    intro: {
      en: "Run a library node with its web app, curate and publish collections, verify, audit and restore copies. Each archive also holds the web app, the independent recovery tools and the guides.",
      ro: "Rulează un nod de bibliotecă cu aplicația web, curatoriază și publică colecții, verifică, auditează și restaurează copii. Fiecare arhivă conține și aplicația web, uneltele independente de recuperare și ghidurile.",
    },
  },
  {
    id: "verify",
    title: { en: "Checksums and bills of materials", ro: "Sume de control și liste de componente" },
    intro: {
      en: "SHA256SUMS lists the SHA-256 of every file; the CycloneDX bills of materials list every dependency with its license.",
      ro: "SHA256SUMS conține SHA-256 pentru fiecare fișier; listele CycloneDX enumeră fiecare dependență și licența ei.",
    },
  },
];

const V = String.raw`\d+\.\d+\.\d+`;
/** Every kind of file, in display order within its group. */
export const KINDS = [
  { id: "desktop-windows", group: "desktop", os: "windows", re: new RegExp(`^4eve-desktop-${V}-windows-x86_64-setup\\.exe$`), label: { en: "Windows 10 and 11 (x64): installer", ro: "Windows 10 și 11 (x64): program de instalare" } },
  { id: "desktop-macos", group: "desktop", os: "macos", re: new RegExp(`^4eve-desktop-${V}-macos-aarch64\\.dmg$`), label: { en: "macOS 11 or later, Apple silicon: disk image", ro: "macOS 11 sau mai nou, Apple silicon: imagine de disc" } },
  { id: "desktop-appimage", group: "desktop", os: "linux", re: new RegExp(`^4eve-desktop-${V}-linux-x86_64\\.AppImage$`), label: { en: "Linux x86-64 with glibc 2.35 or later (such as Ubuntu 22.04, Debian 12 or Fedora 36): AppImage", ro: "Linux x86-64 cu glibc 2.35 sau mai nou (de exemplu Ubuntu 22.04, Debian 12 sau Fedora 36): AppImage" } },
  { id: "desktop-deb", group: "desktop", os: "linux", re: new RegExp(`^4eve-desktop-${V}-linux-x86_64\\.deb$`), label: { en: "Ubuntu 22.04, Debian 12 or later (x86-64): package", ro: "Ubuntu 22.04, Debian 12 sau mai nou (x86-64): pachet" } },
  { id: "android", group: "android", os: "android", re: new RegExp(`^4eve-android-${V}\\.apk$`), label: { en: "Android 7.0 or later: APK", ro: "Android 7.0 sau mai nou: APK" } },
  { id: "android-bundle", group: "android", os: "android", re: new RegExp(`^4eve-android-${V}\\.aab$`), label: { en: "Android App Bundle: for app stores, not installed directly", ro: "Android App Bundle: pentru magazinele de aplicații, nu se instalează direct" } },
  { id: "cli-windows", group: "cli", os: "windows", re: new RegExp(`^4eve-${V}-windows-x86_64\\.zip$`), label: { en: "Windows x64", ro: "Windows x64" } },
  { id: "cli-macos-arm", group: "cli", os: "macos", re: new RegExp(`^4eve-${V}-macos-aarch64\\.tar\\.gz$`), label: { en: "macOS, Apple silicon", ro: "macOS, Apple silicon" } },
  { id: "cli-macos-intel", group: "cli", os: "macos", re: new RegExp(`^4eve-${V}-macos-x86_64\\.tar\\.gz$`), label: { en: "macOS, Intel", ro: "macOS, Intel" } },
  { id: "cli-linux-x64", group: "cli", os: "linux", re: new RegExp(`^4eve-${V}-linux-x86_64\\.tar\\.gz$`), label: { en: "Linux x86-64 (glibc 2.35 or later, such as Ubuntu 22.04 or Debian 12)", ro: "Linux x86-64 (glibc 2.35 sau mai nou, de exemplu Ubuntu 22.04 sau Debian 12)" } },
  { id: "cli-linux-arm", group: "cli", os: "linux", re: new RegExp(`^4eve-${V}-linux-aarch64\\.tar\\.gz$`), label: { en: "Linux ARM64 (glibc 2.35 or later, such as a 64-bit Raspberry Pi OS 12)", ro: "Linux ARM64 (glibc 2.35 sau mai nou, de exemplu Raspberry Pi OS 12 pe 64 de biți)" } },
  { id: "sums", group: "verify", re: /^SHA256SUMS$/, label: { en: "SHA-256 of every file", ro: "SHA-256 pentru fiecare fișier" } },
  { id: "sbom", group: "verify", re: /^4eve-[a-z]+\.cdx\.json$/, label: { en: "bill of materials (CycloneDX)", ro: "listă de componente (CycloneDX)" } },
];

/**
 * Sorts release assets ({ name, size?, url?, sha256? }) into the groups above, in display order.
 * Files no kind describes are returned in `other`, so that nothing published goes unmentioned.
 */
export function classify(assets) {
  const groups = GROUPS.map((g) => ({ ...g, files: [] }));
  const other = [];
  for (const kind of KINDS) {
    for (const asset of assets.filter((a) => kind.re.test(a.name))) groups.find((g) => g.id === kind.group).files.push({ ...asset, kind });
  }
  for (const asset of assets) if (!KINDS.some((k) => k.re.test(asset.name))) other.push(asset);
  return { groups: groups.filter((g) => g.files.length), other };
}

/** SHA256SUMS text → Map(file name → hex digest). */
export function parseSums(text) {
  const sums = new Map();
  for (const line of text.split(/\r?\n/)) {
    const m = /^([0-9a-f]{64}) [ *](.+)$/.exec(line.trim());
    if (m) sums.set(m[2], m[1]);
  }
  return sums;
}

export const formatSize = (bytes) => (bytes >= 1 << 20 ? `${(bytes / (1 << 20)).toFixed(1)} MB` : `${Math.max(1, Math.round(bytes / 1024))} KB`);
