# ADR-0022: Hosting, continuous verification and distribution on GitHub

Status: accepted (2026-12-25)

**Context.** The project had no version control, hosting, continuous integration or published
builds; the application identifier `invalid.foureve.library` was a placeholder; installers were
unsigned and the Android package was signed with a debug key. The owner chose to publish the
repository on GitHub under their account and to cut a first stable release that people can
download. Preservation must not come to depend on GitHub: bundles, their verification and the
recovery tools work without it.

**Decision.**

1. **Repository and history.** Git, hosted at `github.com/4eve-library/4eve-library` (public; the
   project's organization since 2026-12-25, first under the maintainer's account at
   `github.com/dragoscv/4eve-library`, whose addresses redirect), default branch `main`. Releases
   are annotated tags `vX.Y.Z` following Semantic Versioning; `1.0.0` is the first stable release
   (`docs/COMPATIBILITY.md`).
2. **Continuous verification.** `.github/workflows/verify.yml` runs `node scripts/verify.mjs` on
   Linux x86-64, Linux ARM64, Windows and macOS for every push and pull request; what a runner
   cannot run is reported as not run, never as passed.
3. **Builds made by CI from the tag.** `.github/workflows/release.yml` builds, on each platform's
   own runner: the CLI archives (`scripts/release.mjs`: binary, web app, recovery tools, guides,
   bill of materials, licenses), the desktop installers (Tauri) and the Android package, then
   publishes them as a GitHub release with `SHA256SUMS` and build-provenance attestations
   (Sigstore, verifiable with `gh attestation verify`). A dry run builds everything without
   publishing (`workflow_dispatch`).
4. **Identifier.** The desktop and mobile apps use `io.github.dragoscv.foureve`, derived from the
   project's first GitHub Pages domain `dragoscv.github.io`. It is a name, not an address: it stays the
   same if the project moves, and it did not change when the repository moved to the organization
   (`4eve-library.github.io` gives no valid identifier: a segment may not start with a digit). App
   stores make it permanent from the first upload.
5. **Signing.** The Android package is signed with a release key held by the owner (a copy is a
   repository secret used only by the release workflow); losing it means users must reinstall.
   Windows and macOS installers are not code-signed (no certificates; macOS builds are ad-hoc
   signed), which the download page explains. The update repository of ADR-0013 is not
   provisioned until its root key holders are chosen; releases are verified by checksum and
   provenance meanwhile.
6. **Documentation site.** `.github/workflows/pages.yml` publishes the guides, the specification and
   a download page (English and Romanian) at `https://4eve-library.github.io/4eve-library/`, built
   from the repository's Markdown, with no third-party requests (fonts and scripts are served by
   the site itself).
7. **Contacts.** Security reports go through GitHub's private vulnerability reporting; conduct
   reports go to the maintainer privately (`CODE_OF_CONDUCT.md`); questions and bugs to issues.

**Consequences.** Anyone can check out, verify, build and download the software, and see each
change verified on four platforms. The project now depends on GitHub for development and
distribution, not for preservation: a bundle, its trusted reference and the recovery tools remain
sufficient without the repository, the site or the releases. Unsigned installers trigger operating
system warnings until certificates exist; iOS needs an Apple developer account and is not
distributed.

**Update (2026-12-25, 1.0.0).** GitHub Actions started no job for the account when 1.0.0 was
published (a billing lock). The maintainer built 1.0.0's files from the tag with the release
checklist's procedure for that case (Windows 11; a Debian 12 container for the Linux command-line
archives; Ubuntu 24.04 under WSL2 for the Linux desktop packages); they are listed in `SHA256SUMS`,
without attestations or macOS builds, and the site is published from the `gh-pages` branch, whose
Pages builds still ran. Once Actions runs, the workflows apply unchanged: Pages returns to the
`pages` workflow (`build_type=workflow`) and the next release is built by CI.

**Update (2026-12-25, organization).** The repository moved to the `4eve-library` organization,
where GitHub Actions runs (the billing lock was on the maintainer's personal account). Repository
and release addresses redirect from the old location; the site moved to
`https://4eve-library.github.io/4eve-library/` (GitHub does not redirect Pages addresses, so the
old site address no longer answers). Secrets, private vulnerability reporting and topics moved
with the repository.
