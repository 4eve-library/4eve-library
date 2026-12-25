# Architecture decision records

| ADR | Decision |
| --- | --- |
| [0001](0001-repository-layout-and-toolchain.md) | Cargo + pnpm workspaces; pinned toolchains; TypeScript 6.0.3 for lint compatibility |
| [0002](0002-directory-bundle-format.md) | Plain directory bundle, content-addressed objects, signed manifests |
| [0003](0003-strict-json.md) | Strict JSON, deterministic generation, verification over exact bytes |
| [0004](0004-signatures-and-trust.md) | Ed25519 detached signatures with context prefix; separate trust references |
| [0005](0005-custody-publication-search-personal.md) | Custody, publication, search and personal data are separate stores |
| [0006](0006-restore-staging.md) | Journaled staging restore with verify-after-write and explicit salvage |
| [0007](0007-rights-evaluation.md) | Conservative, scoped, clock-aware permission evaluation |
| [0008](0008-search.md) | SQLite FTS5 with an explicit, versioned folding normalizer |
| [0009](0009-independent-verifier.md) | Independent Python verifier shipped in every release |
| [0010](0010-web-delivery.md) | Static-exported Next.js app served by the local node; privacy defaults |
| [0011](0011-contracts.md) | Open published schemas, closed validation of real output, generated TypeScript types |
| [0012](0012-multi-party-approval-and-delegation.md) | k-of-n custodian proposals signed on custodians' devices; in-band delegations authenticated by custodians |
| [0013](0013-application-updates-tuf.md) | Application updates as a standard TUF repository via `tough`; offline media path; sanctioned rollback |
| [0014](0014-curator-workspace-authentication.md) | Loopback-only web curator workspace; one-time codes from the CLI, no passwords; codes again for critical actions |
| [0015](0015-federation-by-pull.md) | Federation by pull: feeds over a read-only bundle view or media, restrictions first, freeze on conflict, signed node inventories |
| [0016](0016-archival-adapters.md) | BagIt, OCFL and PREMIS adapters around verified bundles, validated by independent tools |
| [0017](0017-optional-intelligence.md) | Optional intelligence: extractive, permission-checked research assistant; removable by a cargo feature |
| [0018](0018-ocr-corrections-and-graph.md) | OCR as attributed derivatives, corrections as new files with history, an advisory permission-scoped knowledge graph with reviewable inferences |
| [0019](0019-desktop-app.md) | Desktop app around the shipped node: separate workspace, one window per library, launcher-only capabilities, nodes that never outlive the app, opt-in bounded preservation |
| [0020](0020-mobile-app.md) | Mobile app as a client of a node's public API, with its own dependency tree and a verified shelf of saved editions |
| [0021](0021-licenses.md) | Apache-2.0 for code, CC BY 4.0 for documentation and specification prose, CC0 for test data; declared per path in `REUSE.toml` |
| [0022](0022-hosting-and-distribution.md) | Git on GitHub; verification on four platforms; releases built by CI from tags with checksums and provenance; identifier `io.github.dragoscv.foureve`; documentation site on GitHub Pages |
