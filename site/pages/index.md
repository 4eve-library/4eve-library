---
title: 4Eve Library
hide:
  - navigation
  - toc
---

<div class="fe-hero" markdown>

![](assets/logo.svg){ width="96" height="96" }

# 4Eve Library

<p class="fe-tagline">Read today. Preserve for tomorrow.</p>

<p class="fe-lead">A public digital library that people other than its founders can verify, recover,
rebuild and read offline. Every catalog is a signed release that anyone may copy; a trusted
reference obtained separately is enough to check a copy and recover what it holds.</p>

[:material-download: Download {{version}}](download.md){ .md-button .md-button--primary }
[:material-rocket-launch-outline: Get started](get-started.md){ .md-button }
[:material-file-document-outline: Specification](spec/README.md){ .md-button }

<p class="fe-note">Free software for Windows, macOS, Linux and Android · English and Romanian ·
<a href="ro/">Română</a></p>

</div>

## What it does

<div class="grid cards" markdown>

-   :material-book-open-page-variant-outline:{ .lg .middle } **Read anywhere, offline**

    ---

    In the browser, the desktop app or the Android app, in English or Romanian. Every file is
    checked against the signed release before it is shown, also when it was saved for later.

    [:octicons-arrow-right-24: Reader guide](docs/READER.md)

-   :material-shield-check-outline:{ .lg .middle } **Verify any copy**

    ---

    With a trusted reference obtained separately, anyone can audit a copy, find what is missing or
    altered, and restore exact originals from damaged copies.

    [:octicons-arrow-right-24: Recovery guide](docs/RECOVERY.md)

-   :material-lifebuoy:{ .lg .middle } **Recover without the founders**

    ---

    An independently written Python verifier and an offline reader travel with every bundle; a
    successor can rebuild search and continue a collection under its own name.

    [:octicons-arrow-right-24: Succession](docs/SUCCESSION.md)

-   :material-account-group-outline:{ .lg .middle } **Steward collections together**

    ---

    Staged import and review, approval by several custodians, withdrawals, corrections and rights
    cases that apply at once to search, serving and exports.

    [:octicons-arrow-right-24: Curator guide](docs/CURATOR.md)

-   :material-lan:{ .lg .middle } **Keep copies in many places**

    ---

    Library nodes keep each other's collections as verified mirrors, measure where the copies are,
    and stop on conflicting releases until a person decides.

    [:octicons-arrow-right-24: Operator guide](docs/OPERATOR.md)

-   :material-file-tree-outline:{ .lg .middle } **Open formats**

    ---

    A documented interchange format with public test vectors; BagIt, OCFL and PREMIS packages;
    imports from MARCXML, Dublin Core, CSV, OAI-PMH, OPDS and IIIF.

    [:octicons-arrow-right-24: Specification](spec/README.md)

</div>

## See it

<div class="fe-shots" markdown>

![The home page of the demo library](docs/screenshots/1280-home.png)

![Search results](docs/screenshots/1280-search.png)

![Reading an edition](docs/screenshots/1280-reader.png)

![The home page in Romanian](docs/screenshots/1280-home-ro.png)

</div>

<p class="fe-note">Captured by the browser tests against the demo library, whose works and
metadata are fictional samples.</p>

## Try it in two minutes

[Download](download.md#cli) the command-line archive for your
computer, unpack it and, in its folder:

```sh
./4eve demo --workdir demo                   # .\4eve.exe on Windows
./4eve serve --root demo/library --web web   # then open http://127.0.0.1:8080/
```

`demo` builds a sample library, damages copies on purpose, audits and restores them, and leaves a
[recovery exercise](get-started.md#first-recovery-exercise) to repeat by hand.

## Status

This is version {{version}}. What was verified, on which platforms and how, and what is still
missing, is in [Status and evidence](docs/STATUS.md); what each version may change is in
[Compatibility](docs/COMPATIBILITY.md). Questions and bug reports go to
[GitHub issues](https://github.com/4eve-library/4eve-library/issues); security problems to
[a private report](SECURITY.md).
