# Status

Updated: 2026-12-25. Environment: Windows 11 Pro 10.0.26300 x64, Intel Core i9-14900K
(24 cores / 32 threads), 192 GB RAM, NVMe. Rust 1.100.1 (MSVC), Node 26.12.1, pnpm 12.3.4,
Python 3.14.11 with `cryptography` 48.0.0, Microsoft Edge (Chromium) for browser tests.
Version control: Git, hosted at <https://github.com/4eve-library/4eve-library> (ADR-0022). Licenses:
Apache-2.0 for code, CC BY 4.0 for documentation, CC0 for test data (ADR-0021).
Release: 1.0.0 (2026-12-25), built by the maintainer because GitHub Actions started no job for the
account (a billing lock); see "Release 1.0.0" below. No workflow has run yet.

## Milestones

| Milestone | State | Exit evidence |
| --- | --- | --- |
| M0 Foundation | done | fresh build tests valid and invalid fixtures (40 vectors); JSON Schemas and OpenAPI 3.1 published and checked in closed mode against real output |
| M1 Recovery first | done | mandatory recovery fixture passes offline, including final-copy loss and tampered inventory |
| M2 Public library | done (manual screen-reader pass outstanding) | real Edge journeys with M1 and product fixtures, cold offline restart, axe evidence |
| M3 Stewardship | done (placement counting for copy targets arrives with federation, M4) | collection-scoped capability matrix, review, withdrawals, corrections, editorial selections, custody status and budgeted scrub, ranked repair with quarantine, workspace lease, k-of-n custodian approval (proposals signed locally or on custodians' own devices, byte-exact rebuild before publishing), custodian changes and handoffs signed under both the current and the next rule, delegated routine publishing with expiry and revocation, key revocation, successor collections, rollback protection, history authenticated through the predecessor chain, rights cases (reader report files, interim restrictions, reasoned decisions, reviews by a second reviewer, reinstatement, partner notifications, redaction), restrictions applied at once to search, serving and exports, health/readiness metrics, runbooks, signed application updates (TUF via `tough`: k-of-n root ceremony, staged rollout, trusted rollback and retraction, key rotation that installed clients follow, removable-media path), web curator workspace (`serve --admin`: loopback only, one-time codes from the CLI, short sessions, a fresh code for critical actions; review queue with batch staging and side-by-side comparison with reversible grouping, release preview and publication served at once, proposals, rights cases, policy editor, keys and custodians with handoff as key rotation, custody and repair, verified export, audit log), versioned collection policies with standard and priority pilot preservation classes, published in every release and applied only by a release signed under the collection's rule; Preserve, Catalogs and Restore views (trust settings per catalog, failure risks grouped by storage, removable media and administration, offline media with due dates from the collection policy and Unknown kept apart from Lost, a step-by-step restore wizard in the curator workspace) |
| M4 Federation | done (LAN discovery and a libp2p/QUIC peer transport remain open, SY-02) | followed collections kept as verified mirrors by pulling from other nodes' read-only bundle views (`serve --share`) or from media; the newest release authenticated first and its restrictions applied before anything new; incremental, resumable, budgeted transfers with quotas, pause and resume; conflicting releases freeze one feed with evidence until a person resolves them; node cards with declared failure domains pinned out of band; signed inventories (which also acknowledge partners' case notifications once they hold the release carrying the outcome), sampled and full reads, copy states, status against published copy targets and correlated-loss measurement; the curator workspace's Copies section (status, repair order with next steps, checks of pinned nodes); partition, conflict, correlated-loss and clean-successor drills with three or more isolated nodes and verification logs (`crates/cli/tests/federation.rs`, `target/drills/`) |
| M5 Portability | in progress | Linux build and full test suite (WSL2 Ubuntu 24.04), README shell exercises and the restore exercise (A14) on Linux; container image built and run as a non-root, read-only node behind an HTTPS proxy in a real browser; ARM64 image cross-compiled and run under emulation only; systemd unit verified; independent restore and extract in the Python tool (byte-identical to `4eve restore`); BagIt, OCFL and PREMIS adapters validated by independent tools; offline build kit checked on Windows and on Linux without network; desktop app (Tauri 2, ADR-0019) built and tested through its real window on Windows 11 (WebView2) and Ubuntu 24.04 in WSL2 (WebKitGTK 4.1 under Xvfb): libraries from folders and removable media checked against a separate reference, one window per library served by the shipped node, opt-in volunteer preservation within limits; NSIS installer for Windows; mobile app (Expo, React Native) built for Android and tested through the real app on an Android 15 emulator: collections, search, checksum-verified reading, a chosen subset kept on the device and read offline, withdrawn editions removed. Open: iOS and physical phones, the desktop app on macOS, real ARM64 hardware |
| M6 Intelligence | done (optional; no OCR engine bundled, no neural model) | OCR from a local Tesseract or any engine's hOCR into attributed text and OCR layers (page coordinates, per-word confidence, languages) validated at import, only where rights grant `ocr`/`transform`; corrected transcriptions as new files with history, superseded texts never searched or cited; page- and word-level comparison in the CLI and the web side-by-side review (word boxes over the scan, uncertain words, differences, history; axe clean); knowledge graph with declared, quoted and inferred edges, provenance, confidence, review and reversal, served by a node (`serve --graph`) and explored in the web Connections view with every node and edge checked again per answer; hybrid retrieval and an extractive assistant with permission-aware, verified citations; revocation (withdrawal) tests for the assistant and the graph; evaluator at 100% decision accuracy, recall and citation validity on the fixture; AI-free regression suite (the whole CLI suite without the feature) |
| M7 Operational readiness | in progress (owner decisions outstanding) | capacity calculator, SBOM and license inventory with drift check, licenses decided and REUSE 3.3 compliant (ADR-0021), public repository and documentation site with download pages (ADR-0022), release 1.0.0 with checksums and an Android package signed with the project's key, version, release-notes and release scripts with a checklist, workflows for verification on four platforms and for releases built from tags, reproducible builds (identical Linux builds), compatibility policy in force, governance and succession proposals, pilot benchmarks on a declared machine (docs/BENCHMARKS.md: 1,000 records with files and 100,000 metadata records, synthetic). Open: GitHub Actions for the account (billing lock: no workflow has run), so CI on four platforms, releases built by CI with attestations, and macOS builds; legal review and update root keys (owner); code-signing certificates; a physical-scale restoration; Raspberry Pi hardware |

M3 gate ("corruption, permission, rollback and handoff tests pass"): the four test families
exist and pass (`crates/cli/tests/stewardship.rs`), and every M3 view exists with browser
evidence. Copy targets across operators are measured since M4 (`4eve placement`, PR-01).

## How to verify

`node scripts/verify.mjs` runs every check below and prints a summary that also lists steps
it did not run and why; `--fast` runs the quick subset (about 20 s). Last full run (2026-12-25,
Windows 11): 25 of 29 steps passed in about 10 minutes; the desktop WebDriver journeys and the three
Android steps did not run because their tools were not on that session's PATH (the run before,
with them, passed every one of the 28 steps then present); the interoperability step ran 7 of its
9 checks (2 need Linux or macOS).

| Check | Command (inside `verify.mjs`) | Result |
| --- | --- | --- |
| i18n parity, placeholders, CLDR plurals, pseudo-locale drift | `node packages/i18n/scripts/check.mjs` | 1395 keys, 0 errors |
| Contracts | `node packages/contracts/scripts/check.mjs` | 26 documents (including the curator workspace and bundle view OpenAPI documents, the collection policy, node cards, contact lists, OCR layers and the knowledge graph), 420 schema targets, 928 references, 40 vectors, 139 error codes; 208 generated types, current |
| Dependencies | `node scripts/sbom.mjs --check` | inventory current: 275 crates and 536 JavaScript packages (main), 429 crates (desktop), 467 packages (mobile) |
| Rust formatting and lints | `cargo fmt --check`; `cargo clippy --all-targets -- -D warnings` | clean (also without the optional intelligence feature) |
| Rust tests (distinct) | `cargo test --workspace` | 166 passed: library units 85 (core 38, storage 22, intelligence 12, catalog 5, update 5, policy 3); CLI units 12 (including a check of every command definition); import adapters 3, admin API 4, archival 2, cases 4, conformance 4, curation 3, federation drills 5, intelligence 5, node API 7 (including a slow question that holds up no other reader and a node that keeps serving when nobody reads its output), policy 2, recovery fixture 8, search cases 4, signing 4, stewardship 8, transcriptions 2, updates 4 |
| AI-free installation | `node scripts/ai-free.mjs` | the CLI built, linted and tested without the intelligence feature; the features it lacks report `FEATURE_UNAVAILABLE` |
| Independent verifier on public vectors | `python tools/recovery/four_eve_recovery.py vectors spec/test-vectors/v1` | 40/40; Rust and Python agree on outcome and exit code |
| Documents emitted by the CLI | `node packages/contracts/scripts/emitted.mjs` | 31 documents (public identity, release and delegation proposals, offline signatures, a delegated bundle with its collection policies, public update keys, update target metadata, a node card, a contact list, a signed inventory, an OCR layer and knowledge graphs) valid against the closed schemas |
| Web types, lint, unit tests | `tsc`, `eslint`, `vitest` in `apps/web` | 43 passed |
| Web build | `pnpm --filter @4eve/web build` | 192 precached shell files, 12.16 MB |
| Browser journeys (Edge) | `playwright test` in `apps/web` | 45 passed in about a minute and a half |
| Desktop app | `cargo fmt`, `clippy`, `test` and `build` of `apps/desktop/src-tauri`; `apps/desktop/tests/desktop.e2e.mjs` | clean; 6 tests; 40 journey checks through the real window (axe, 360 px in English and Romanian, every node stopped) |
| Mobile app | `npm run typecheck`, `node --test tests/core.test.ts`, `expo prebuild`, `gradlew assembleRelease`, `tests/mobile.e2e.mjs` in `apps/mobile` | clean; 8 unit tests; release APK (x86_64); 20 journey checks on an Android 15 emulator |
| Interoperability | `tools/interop/check.py scenario` | 7 passed, 2 not run on Windows (ocfl-py cannot walk Windows paths; 9/9 on Linux) |
| Guarded demo | `4eve demo --workdir <new dir>` | about 3 s (debug build) |
| README exercises, run by hand in PowerShell | recovery and stewardship commands in README.md | audits exit 4 and 3; restore, verify, index, search, read exit 0; repair plan/run repaired a deleted published object and a damaged custody copy; handoff co-signed release 3 and refused the retired curator (exit 5); `collection custodians --add cy --threshold 2` opened a proposal that `proposal sign --as cy` published as release 4, after which `release create` opened a 1-of-2 proposal; the signed update exercise (`dist keygen`, `init`, `publish`, `update check`, `fetch`, `dist status`, `refresh`) exited 0 at every step; the federation exercise (`demo`, `trust export`, `serve --share`, `init --demo`, `identity create`, `follow add --sync`, `verify`, `serve`) exited 0 and node B served release 2 of its verified mirror with the reference's fingerprint |

### Stewardship (`crates/cli/tests/stewardship.rs`)

| Test | What it proves |
| --- | --- |
| `a08_corruption_is_detected_planned_repaired_and_recorded` | audit detects a damaged custody copy and a deleted published object; `repair plan` ranks them and writes nothing; an auditor is refused (5); too little space refuses before any write (7); `repair run` restores both, quarantines the damaged bytes as evidence, re-reads, records events; double damage is `CUSTODY_UNREPAIRABLE` (4) until exported media is given with `--source`; a damaged signed manifest is replaced only by the copy with the recorded digest; repair is idempotent; a concurrent writer gets `WORKSPACE_BUSY` (6) |
| `custody_scrub_reads_the_least_recently_verified_copies_within_a_budget` | verification age with a simulated clock; object and byte budgets; damage reported separately from age and cleared by repair |
| `permissions_follow_the_capability_matrix_and_collection_scope` | staging, review, release, correction, withdrawal, selections, repair and handoff refused outside the actor's role or collection; assigned reviewers; the collection's reviewer may withdraw |
| `handoff_cosigns_a_transition_and_retires_the_outgoing_key` | transition release signed by both keys verifies with old and new references (Rust and Python); old curator refused; later release fails with the old reference; the new reference refuses the older copy (`RELEASE_ROLLBACK`) |
| `a09_successor_continues_after_the_founder_disappears` | founder workspace deleted; last release readable; successor needs the independent reference; new id and keys; items back to review; withdrawals kept; old reference refuses the successor (`TRUST_NO_ANCHOR`); Python verifier accepts it |
| `rollback_never_restores_a_withdrawn_item` | withdrawn item cannot be re-approved; a pre-withdrawal copy is refused by both verifiers and by restore with the current reference; restoring from both copies keeps the withdrawal and does not redistribute its bytes |
| `repair_takes_verified_copies_from_other_local_bundles` | custody and published copies repaired from a sibling collection's bundle by digest |
| `revocation_needs_another_curator_and_stops_the_key_counting` | only a different curator of the collection can revoke; a fresh release is signed by the remaining curator; the revoked key is listed with `revoked_at`; old and new references verify; history signed by the revoked key verifies through the chain (Rust and Python) and survives a restore |
### Rights cases (`crates/cli/tests/cases.rs`)

| Test | What it proves |
| --- | --- |
| `restrictions_apply_at_once_and_exports_wait_for_a_release` | a withdrawal leaves node and CLI search and listings at once (410 for the edition); an interim case restriction answers 403 `RIGHTS_DISPUTED` and hides content; exports are refused until a release publishes both; the released export has neither file; a rejected concern lifts the restriction and the next release lists the edition again |
| `reader_report_reasoned_decision_second_reviewer_and_erasure` | report file registered once and only for its collection; permissions; token status before and after the decision without private data; review request from the reader's file; same reviewer refused for the review; notifications and acknowledgments; closure; redaction keeps outcomes and public reasons; audit events carry no private text |
| `a_withdrawal_is_reinstated_only_by_a_second_reviewer_on_review` | an upheld complaint withdraws; review approval cannot undo it; only a review by a different reviewer reinstates; the next signed release lists it again |
| `expiring_grants_are_listed_before_and_after_their_deadline` | `rights expiring` with a simulated clock before and after the demo's time-limited grant |
### Multi-party authority (`crates/cli/tests/signing.rs`)

Several identities in one workspace exercise the mechanisms; they are not independent signers.

| Test | What it proves |
| --- | --- |
| `two_of_three_custodians_sign_before_anything_is_published` | a threshold above the number of curators is refused; `release create` opens a proposal and publishes nothing with 1 of 2 signatures; a custodian signs once, non-custodians are refused, one release proposal at a time; the second signature publishes; keys-only references verify by signatures in Rust and Python; a copy with one signature fails `SIGNATURE_THRESHOLD_NOT_MET`; a proposal goes stale after a withdrawal (`PROPOSAL_STALE`, exit 6), exports wait for the withdrawal, a fresh proposal publishes it; discard and audit events |
| `a_custodian_signs_on_their_own_device` | only the public key leaves the custodian's workspace; an external custodian cannot sign locally (exit 11); an exported proposal is signed in the custodian's own workspace after review of its records; a tampered document is never signed; the attached signature publishes; a key that is not registered is refused (`SIGNATURE_UNTRUSTED_KEY`); a single signature file can be attached |
| `custodian_changes_verify_under_both_the_old_and_the_new_reference` | an impossible threshold is refused; adding custodians needs every incoming signature; the transition release verifies with the old reference (by signature, not pin) and the new keys-only reference; afterwards one custodian alone only proposes; a handoff under a threshold of 2 needs the current and next rule and the incoming key; the outgoing key is valid only up to the transition |
| `a_delegate_publishes_routine_releases_within_its_period_only` | only publisher identities are delegated, for at most 366 days, and only after the custodians sign; the delegate publishes a withdrawal alone; a reader's reference from release 1 authenticates it **by delegation** (Rust and Python) and the exported copy carries the delegation; a deleted delegation is detected by the audit and restored by `repair run` from the workspace's authentication record; after the period the delegate is refused; revocation marks both delegations, proposes a fresh custodian release, lists the key as revoked and refuses a new delegation to it; the delegate's copy then fails with `DELEGATION_REVOKED` |
### Federation drills (`crates/cli/tests/federation.rs`, logs in `target/drills/*.jsonl`)

| Test | What it proves |
| --- | --- |
| `a05_a_ninety_day_partition_applies_restrictions_before_anything_new_is_distributed` | A shares demo; B mirrors it over HTTP and shares the mirror; C follows B. A is unreachable for 90 simulated days (B: unknown, not lost; release 1 stays served) while A withdraws River and adds Bridge. On reconnection with a one-byte budget, B authenticates release 3 first, removes River's bytes, hides it (410) and refuses to share it while release 1 is still active; the next run fetches release 3 with release 2 as history and verifies with both verifiers; C then receives release 3 from B and never River |
| `a06_conflicting_releases_freeze_only_that_feed_keep_evidence_and_wait_for_a_person` | a copied workspace with the same curator key signs a different release 2, carried by two directory sources against A's one: `SIGNATURE_CONFLICT` freezes demo with both versions as evidence while `other` updates; a frozen feed is skipped and cannot be paused; an auditor cannot resolve; the operator accepts A's version and the feed switches to it; pause and a per-feed quota keep a feed from being fetched |
| `a07_losing_a_provider_that_hosts_two_nodes_reports_correlated_loss_and_remaining_coverage` | A pins B and C (two archives on provider cloudco) from their cards; signed inventories and sampled reads make demo healthy with four verified copies; `placement loss` predicts that losing cloudco leaves two copies under one administration (critical) with every object recoverable; `placement plan` puts the collection held only at A first and finds nothing to do for the healthy one; a flipped byte at B is found by a full read (corrupt, below target), quarantined by B's audit and repaired by its sync; when B and C stop, both are inaccessible and demo is critical with its remaining coverage, and the plan asks to reach B and C and to add a copy outside Archive A; a copy at another provider brings it back to below target, with one more independent operator still wanted; public health holds counts only; reasons and steps also come as codes with their values, matching the English text |
| `a15_an_institution_disappears_and_the_others_keep_reading_verifying_and_publishing` | A's node, workspace and keys are deleted; B keeps verifying (Rust and Python) and serving; B publishes a successor collection from its mirror; C following the predecessor never accepts the successor's releases, and follows the successor only with its new reference |
| `readers_of_a_copy_held_back_by_new_keys_are_told_why_until_its_operator_trusts_them` | B follows A's collection; a handoff's co-signed transition release is accepted, the next release signed only by the new key is not (`needs_trust`); B keeps serving release 2 and its `/trust` answer tells readers so, without naming its source; after the operator installs the new reference B serves release 3 and reports `following` again |

### Application updates (`crates/cli/tests/updates.rs`)

Disposable test keys; several holders on one machine exercise the mechanism only.

| Test | What it proves |
| --- | --- |
| `a_threshold_root_signs_before_publication_and_clients_verify_every_artifact` | a 2-of-2 root with one holder known only by a public key refuses publication (`UPDATE_ROOT_INCOMPLETE`) until the second holder signs; only root keys, as secret files, sign root metadata, and a second signature by one holder does not count twice; versions are immutable; an installation shipped with root 1 sees the update, fetches bytes equal to the build and keeps a private rollout identifier; `file://` media work; a mirror with an altered artifact or altered metadata, and a root from another repository, are refused (`UPDATE_VERIFICATION_FAILED`) and nothing is written |
| `rollback_freeze_downgrade_and_staged_rollout_are_enforced` | an older mirror is refused once newer metadata were seen (`UPDATE_ROLLBACK`); an unsanctioned downgrade is refused unless explicitly allowed; promoting the older version is a sanctioned rollback; the recommended version cannot be retracted (`INVALID_STATE`) and a retracted one can no longer be fetched; expired metadata are refused (`UPDATE_EXPIRED`) unless the operator accepts them, and a timestamp-only renewal restores service; a 0% rollout reaches no installation unless chosen explicitly, 100% reaches it |
| `keys_rotate_through_new_root_versions_that_installed_clients_follow` | a rotation (new root holder, new timestamp key) is drafted outside `metadata/` and leaves clients unaffected; one draft at a time; it needs a threshold of the current and of the next root keys, a retiring holder's signature counting for the current root; until the timestamp is re-signed with the new key installations fail closed and the lost key renews nothing; afterwards an installation shipped with root 1 follows root 2, and a mirror frozen before the rotation is refused (the client starts from the newest root it verified; without this the frozen mirror was accepted); rotating the targets key requires re-signing every role, after which publication resumes and installations follow root 3, also when a new installation reads the repository over HTTP |
| `repositories_served_over_http_are_verified_like_local_copies` | a repository served by a plain web server on this machine is checked and fetched like a local copy (the same bytes); a server with an altered artifact is refused (`UPDATE_VERIFICATION_FAILED`) and nothing is written; a server that redirects is not followed and one that does not answer is unavailable (`UPDATE_UNAVAILABLE`); plain HTTP to another machine is refused before any contact (`HTTP_NOT_ALLOWED`) |

Unit tests in `crates/update`: deterministic and bounded staged rollout, label and version
validation, repository addresses (`https://` anywhere, plain HTTP only on this machine or when
allowed, no credentials or queries), HTTP answers for missing files reported as missing, and an
interrupted artifact copy that is replaced while a file changed after hashing never reaches the
repository.

### Import adapters (`crates/cli/tests/adapters.rs`)

| Test | What it proves |
| --- | --- |
| `library_exports_become_import_folders_that_stage_review_and_publish` | `4eve convert` turns a CSV catalog (a translation listed before its original, a record without files), two MARC 21 records and an OAI-PMH response with Dublin Core into import folders: works titled in their original language, contributors with roles and sort names, ISBD punctuation removed, MARC language codes as BCP 47, dates with their precision (and `[1911?]` approximate), subjects with subdivisions, identifiers, a relative 856 link as a file, the source's rights note kept in provenance, every edition with the curator's rights template; a deleted OAI record is skipped and the resumption token reported; the seven editions stage, pass review by another person and publish with their three files; an occupied output, a reference outside the files folder, a missing file, a CSV without a language column, XML with a DTD and a rights template without a statement are refused |
| `opds_feeds_and_iiif_manifests_become_import_folders_without_downloading_anything` | an OPDS 1 feed: a navigation entry skipped, an open-access relative link (also percent-encoded) as a file, a remote copy as an address, a purchase and a sample only noted, a feed entry's `urn:uuid` left out of the identifiers, a language name read as its code, HTML-free summaries; an OPDS 2 feed: the title in the publication's language with its subtitle and the other language as an alternate title, roles with sort names, subjects with a scheme; a IIIF 3 manifest with two local scans out of lexical order and a text file: the scans become the pages in natural order with the canvas labels, the text file is listed and left out, the Romanian label is the title because the language is named "Romanian", provider, homepage and manifest address recorded, the template's rights and not the manifest's; a IIIF 2 manifest without scans as a catalog record with its Latin label as title and an unknown date for "[12th century?]"; the six editions stage, pass review and publish with five files; scans that do not match the canvases, a IIIF collection, a navigation-only OPDS feed and a feed read as a manifest are refused and nothing is written; the OPDS 2 feed of a running node converts into catalog records whose download links stay on that node |
| `oai_pmh_repositories_are_harvested_page_by_page_and_converted_offline` | `4eve harvest` against an OAI-PMH repository on this machine: `--max-pages 1` saves the first page with its digest and the resumption token and exits 4; the same command continues with the token as the only argument, waits once as the busy repository's `Retry-After` asks and completes (2 records, 1 deleted); every request names 4eve as its user agent; a finished harvest is not extended; `convert` reads the folder offline with the harvest as the source's provenance, skips the deleted record, refuses a folder read as another format and a page changed after the harvest; "no records match" completes an empty harvest that converts to nothing; an unoffered format (with advice), an answer that is not OAI-PMH, plain HTTP to another machine, a base URL with a query and an unreachable repository are refused and nothing is written |

Unit tests in `crates/storage/src/adapters.rs`: ISBD punctuation and inverted names, ISO 639-2
(bibliographic and terminology) codes to BCP 47 with no code listed twice, language names (in
English and in a few languages' own words) to codes while other long words are refused, dates
with precision and approximation (`c1911` is a copyright year, `c. 1900` approximate),
identifiers in free text, HTML and character references removed only from HTML, language maps
and IIIF 2 values, natural page order, OPDS acquisition links as files, addresses or notes,
record keys, and XML that declares a DTD refused.

### Optional intelligence (`crates/cli/tests/intelligence.rs`, `transcriptions.rs`, `ai_free.rs`)

| Test | What it proves |
| --- | --- |
| `answers_are_grounded_permitted_and_withdrawn_passages_disappear_at_once` | only texts the audience may index, read and machine-process are indexed; contradictory sources both quoted and flagged; source selection; restricted, non-machine-processable and unknown subjects abstain identically; instructions in a book only quoted; a reading-room audience; a withdrawal applies to the next question; a stale index is refused; the evaluator scores 100% on decision accuracy, recall and citation validity |
| `quotations_that_do_not_match_the_verified_files_are_withheld` | a tampered index's quotations are withheld and counted; with none left the answer is `CITATIONS_UNVERIFIED` |
| `recognized_text_is_added_as_uncertain_ocr_with_its_word_layer_only_where_rights_permit` | hOCR from another engine becomes OCR text and an OCR layer (coordinates, confidence, engine) derived from the scan, only where rights grant `ocr`; the source directory is unchanged; a second run skips recognized scans; the result is staged, approved, released and read as uncertain OCR |
| `malformed_ocr_layers_are_refused_at_import` | a word box outside its page rejects the edition with `IMPORT_INVALID` naming the layer |
| `corrections_are_released_opened_first_and_searched_instead_of_the_text_they_replace` | who may correct (auditor refused), a public note, no terminal escapes, rights (`POLICY_DENIED` with reading permission only); a correction derived from the text opened first, history in derivation order, identical text refused; page comparison; after the release the correction is read first and searched, the replaced text is no longer searched but still readable by `--artifact`; the bundle audits valid |
| `the_knowledge_graph_keeps_provenance_respects_permissions_and_reviewers_can_reverse_inferences` | declared edges with their records; inferred same-name, mention, agreement and disagreement edges with method, confidence and verbatim evidence; nothing from unlisted or non-machine-processable texts; auditors refused, declared edges not reviewable; rejection removes an edge (and claims left alone), `--with-rejected` shows it, `--clear` restores it; a withdrawal removes its edges at once and orphans a decision; GraphML and DOT exports |
| `the_node_serves_the_public_graph_and_applies_reviews_and_withdrawals_at_once` | `serve --graph` is required (`501 FEATURE_UNAVAILABLE` and `graph: false` otherwise); the overview for the public audience with counts and the most connected names and subjects; a neighborhood with declared edges first, a title mention pointing at the mentioned work with its quotation, the other end of every edge, `limit` and `omitted`; a name recorded in another order linked once, never merged; malformed, unknown, repeated and out-of-range parameters refused (`USAGE`), unknown and sealed nodes answered alike (`404`), nothing the public may not list in any answer; a reviewer's rejection and a withdrawal take effect with the next request: the withdrawn edition, its claims, the claim it disagreed with and a name known only from it all disappear |
| `ai_free.rs` (built without `intelligence`) | `ask`, `semantic`, `ocr prepare` and `graph` report `FEATURE_UNAVAILABLE`; corrections, history, comparison and every other test pass in that build |

### Browser journeys (`apps/web/e2e`, Microsoft Edge, fresh demo library per run)

| Spec | What it proves |
| --- | --- |
| `journeys.spec.ts` | A01 language (ro-RO browser → English; Romanian choice persists; explicit URL wins; book language unchanged); private search (terms not in URL, explanations, typo correction, opt-in share link); A03 action-level permissions incl. raw objects; metadata-only/hold/withdrawal states; A02 guest journey (search, compare editions, cite, save offline once the app can start offline, read, highlight, bookmark, find, offline reload, My Library); Preserve page publishes custody verification age, offline copies and failure risks grouped by node storage, removable media and copy targets, without storage details, in English and Romanian; the Catalogs and trust page shows each catalog's authentication, keys, threshold and published policy without paths, and whether a followed copy is current or why newer releases are held back (English and Romanian) |
| `formats.spec.ts` | EPUB in script-less sandbox with TOC and chapter navigation; PDF with text layer and untagged notice; scan beside the current corrected transcription (differences from the machine OCR marked) and the OCR, word boxes from the OCR layer, uncertain words listed, correction history, a replaced text labeled with a link to the current one, axe clean; translation compare; hostile EPUB (no script, no handler, no remote request); tampered bytes refused |
| `library.spec.ts` | shelves, favorites, saved searches, export, delete everything, import; no personal data in any request; UX-10: a save interrupted by a dropped connection keeps nothing and says so; without the node a saved copy shows when it was saved and which release's permissions it carries; once the library no longer allows keeping it the copy is removed and the reader told why; an export from a newer version of the app is explained and changes nothing |
| `a11y.spec.ts` | axe WCAG 2.2 AA: 0 violations on 13 pages in 4 language/theme combinations and with panels/dialogs open; keyboard path |
| `layout.spec.ts` | 360, 390, 768, 1280, 1920, 3440 px without overflow or clipped controls; pseudo-locale fits; screenshots |
| `cases.spec.ts` | J-APPEAL: report file saved from the edition page, registered and decided with the real CLI, status and public reason in My Library, review request file, review recorded; contact never shown or returned |
| `contracts.spec.ts` | the live bundle view (capabilities, head, ranged files, refused workspace files, no inventory without a node identity) against `sync-v1.json`; live API responses (health with custody, offline media and placement metrics, ready, catalogs, trust settings without paths, search, editions, works, the knowledge graph's overview and every hub, edition and work neighborhood, problems, case status) and bundles written by the reference implementation validate against the published schemas in closed mode |
| `connections.spec.ts` | on a node started with `--graph`: an edition's Connections section (its work, its author with role, its publisher, each from the catalog record), the author's connections with the inferred link to the other spelling ("Inferred by folded-name/1, confidence 70% · not yet reviewed"), the other spelling's work, **Back** twice with focus on each heading and none on first load, axe clean; the Connections page starts from the most connected names (the press with three editions), in English and Romanian; a node without `--graph`: no navigation entry, no section, an explanation, `501` |
| `offline.spec.ts` | A11: browser restarted with the node stopped; app and a saved PDF open with zero network responses |
| `curate.spec.ts` | J-CURATE on a node started with `--admin`: a wrong code is explained; a reviewer meets the rights-review rule; the curator stages `fixtures/recovery` from this machine; the reviewer approves each item with a reason; the release preview lists the three new editions; a code for another identity is refused and a fresh own code publishes release 3, which readers search at once; the audit log shows each workspace request; every admin response validates against the closed contract; axe clean on sign-in, overview, queue, dialogs, preview, audit and empty states; Romanian at 360 px without overflow and with keyboard-reachable table regions; a node without `--admin` explains how to enable it; J-STEWARD: a policy draft (priority class from the pilot targets, separation of duties off) appears in the release preview and is in effect only after the confirmed release; a second source's River is compared side by side (same bytes, publisher differs), grouped under the first River's work and ungrouped; a handoff to a new curator, confirmed with a fresh code, is served at once and leaves the outgoing curator without authority; a verified export and the trusted reference written from the browser verify with the CLI; the export appears under its label among the offline copies and verifies again on demand; the restore wizard reads the reference (same fingerprint), reads the copy in full and restores a verified bundle into a new folder; every admin answer validates against the closed contract; Romanian at 360 px covers the Cases, Policy, Keys, Custody, Export and Restore sections; J-ACK: a second operator's node mirrors the collection over the bundle view and is pinned by its card; a rights case is decided, that node and a named partner are notified, the named partner's acknowledgment is recorded by hand and a release withdraws the edition; the decided case is listed apart from those awaiting a decision and its case file names the node as still to acknowledge; `placement check` acknowledges nothing until the node holds that release, then enters its acknowledgment once; the case file shows all seven steps in words, the publication and the inventory's acknowledgment marked automatic; the Copies section shows the node's copy as sampled, reads it in full from the browser (witnessed) and, once the node stops, shows it as unreachable (unknown, not lost) with the step to reach its operator; Romanian at 360 px also covers the Copies section; axe clean |

### Mandatory recovery fixture (river.txt, lamp.txt, shelf.txt)

| Step | Evidence (`crates/cli/tests/recovery_fixture.rs`) | Result |
| --- | --- | --- |
| Setup: staging, approval by a second identity, signing, separate trust reference | release refused before approval (exit 12); self-approval refused (exit 5) | pass |
| 1. Audit A and B | A: `incomplete`, OBJECT_MISSING river.txt (exit 4); B: `invalid`, OBJECT_DIGEST_MISMATCH lamp.txt (exit 3) | pass |
| 2. Restore exact originals with provenance, verify after write, rebuild search, read offline | river from B, lamp/shelf from A; bytes equal originals; search finds River; `read --purpose test` prints it | pass |
| 3. Altered inventory and other refusals | tampered manifest refused while the other copy is used; untrusted key, conflicting signatures, path traversal, duplicate normalized paths, unsupported features, unauthorized objects via vectors | pass |
| 4. Overwrite, interrupted transfer and catalog commit, insufficient space, read-only source | exit 8 / 10 / resume / discard / 7 / sources unchanged; previous index survives an interrupted rebuild | pass |
| 5. Final copy lost | RESTORE_INCOMPLETE (exit 4) naming river.txt, nothing published; `--salvage` gives a labeled partial with `salvage/missing.json` | pass |
| 6. Independent verifier | the Python verifier inside the restored bundle validates it (exit 0) | pass |

### Platform test matrix

Real hardware: one x86-64 machine (above). Linux runs in WSL2 on that machine; containers run in Docker Desktop's Linux VM on it. ARM64 is emulated (QEMU), never real hardware; Android runs in the Android emulator on the same machine.

| Platform | What ran | Result |
| --- | --- | --- |
| Windows 11 x64 (native) | everything in "How to verify" | as listed above |
| Ubuntu 24.04 x64 (WSL2, kernel 6.18, same CPU; Rust 1.100.1, Python 3.12.3, cryptography 41.0.7) | `cargo build --workspace --all-targets` (2 min 51 s); `cargo test --workspace`; Python vectors; `scripts/exercises/readme-posix.sh` (every shell exercise of the README, documented exit codes checked); `scripts/exercises/restore-exercise.sh` (A14) | 104 tests passed with the Python checks executed (no skips); 40/40 vectors; 37/37 README steps; restore exercise without deviations |
| Linux container, x86-64 (`deploy/docker/Dockerfile`, Debian 12 slim, 114 MB) | demo inside the container; node run read-only, without capabilities, as uid 10001; `HEALTHCHECK` with `4eve probe`; `scripts/exercises/https-proxy.mjs`: the node behind Caddy with an internal CA on a private network, driven by Microsoft Edge | healthy; 10/10 browser checks over HTTPS: secure context, service worker active, search (POST) through the proxy, offline save after checksum, WebCrypto-verified reading, offline reopen, foreign origins refused |
| Linux container, ARM64 (cross-compiled, QEMU emulation) | `uname -m` aarch64; full `4eve demo` (damage, audit, restore, salvage); `verify`; node with `probe --ready` | passed under emulation (demo 11 s); **not** evidence for a Raspberry Pi 4B |
| systemd (Ubuntu 24.04, systemd 255) | `systemd-analyze verify` and `security --offline` of `deploy/systemd/4eve-node.service`; the node run as a transient user unit with the same sandbox settings, serving catalogs, search and the bundle view | verify clean; exposure 1.4 ("OK"); no restarts or filtered system calls |
| Offline build kit (`scripts/offline-kit.mjs`) | kit made on Windows; checked on Windows with fresh caches and on Linux inside a network namespace with only loopback | both: every checksum matched, CLI and web app built without network |
| Reproducible build (`docs/BUILD.md`) | two clean `reproducible`-profile builds in the same paths on Linux | identical binaries (thin-LTO `release` builds differ in symbol names only) |
| Independent archival validators (`tools/interop/check.py`) | bagit-python 1.9.0, ocfl-py 2.1.0, xmlschema 4.3.2 with the Library of Congress PREMIS 3.0 schema | Linux 9/9; Windows 7/9 with 2 not run (ocfl-py 2.1.0 cannot walk Windows paths) |
| Desktop app, Windows 11 (WebView2 159, native) | `cargo clippy` and `cargo test` of `apps/desktop`; the journeys through the real window (`tests/desktop.e2e.mjs`: tauri-driver 2.2.0 with Microsoft Edge WebDriver 159); NSIS installer from `@tauri-apps/cli` 2.13.1 (release CLI), unpacked and driven by the same journeys (`FOUR_EVE_DESKTOP_APP`) | clean; 6/6 tests; 40/40 checks for the development build and for the installer's app (axe clean, 360 px in English and Romanian, every node stopped) |
| Desktop app, Ubuntu 24.04 (WSL2; WebKitGTK 4.1 2.52.6 under Xvfb) | the same build, lints and tests; the journeys with WebKitWebDriver from the distribution's `webkit2gtk-driver` package (unpacked, not installed) | clean; 6/6 tests; 40/40 checks |
| Desktop app, macOS | not built or tested (no machine) | — |
| Mobile app, Android 15 (API 35, x86_64 image with 16 KB pages; emulator 37.2 with WHPX on the same machine) | `npm run typecheck` and `npm test` of `apps/mobile`; `expo prebuild` and a release APK for x86_64 (Gradle 9.4.1, Android Gradle plugin 9.2.1, NDK 27.1, CMake 3.31.6); the journeys through the real app (`tests/mobile.e2e.mjs`, adb and UI Automator) | clean; 8/8 tests; 20/20 checks |
| Mobile app, iOS; physical phones and tablets | not built or tested (no Mac; no device was used) | — |

### Release 1.0.0 (2026-12-25)

Built by the maintainer from the tagged source, because GitHub Actions started no job for the
account (a billing lock): every file is listed in `SHA256SUMS`, none has a build-provenance
attestation, and there are no macOS builds. Each file below was checked as published.

| File | Built | Checked | Result |
| --- | --- | --- | --- |
| `4eve-1.0.0-windows-x86_64.zip` | Windows 11, `scripts/release.mjs` (reproducible profile, SBOM check) | unpacked; `--version`; `demo`; `restore` from the damaged copies; the independent Python verifier on the result; `serve` with `probe --ready` and the home page | 1.0.0; restore complete; verifier VALID (3/3 objects); node ready; home page served |
| `4eve-1.0.0-linux-x86_64.tar.gz` | binary in a `rust:1.100.1-bookworm` container (Debian 12), archive by `release.mjs` on Ubuntu 24.04 (WSL2) | newest glibc symbol `GLIBC_2.34`; the same checks in a clean `python:3.12-slim` container (Debian 12); `demo` also in `debian:12-slim` and `ubuntu:22.04` | all passed |
| `4eve-1.0.0-linux-aarch64.tar.gz` | cross-compiled in the same container (`gcc-aarch64-linux-gnu`) | newest glibc symbol `GLIBC_2.34`; the same checks in `python:3.12-slim` for arm64 under QEMU emulation (`uname -m` aarch64) | all passed (emulated, not real hardware) |
| `4eve-desktop-1.0.0-windows-x86_64-setup.exe` | Windows 11, Tauri CLI 2.13.1 (NSIS) | contents (app, `4eve.exe` 1.0.0 sidecar, web interface, recovery tools); publisher "4Eve Library", version 1.0.0; the 40 launcher journeys against the app unpacked from it (tauri-driver 2.2.0, Edge WebDriver 159.0.4402.78 for WebView2 159) | 40/40; not installed on the build machine |
| `4eve-desktop-1.0.0-linux-x86_64.deb`, `.AppImage` | Ubuntu 24.04 (WSL2), Tauri CLI 2.13.1, the Linux x86-64 CLI as sidecar | `dpkg-deb --info` (package `4eve-library` 1.0.0, depends on `libwebkit2gtk-4.1-0` and `libgtk-3-0`); newest glibc symbol `GLIBC_2.39`; the 40 launcher journeys against the app extracted from the `.deb` (WebKitGTK 2.52.6 under Xvfb); the AppImage started and kept running under Xvfb | 40/40; AppImage started (its window was not driven) |
| `4eve-android-1.0.0.apk` | Windows 11, Gradle with the release key (`plugins/release-signing.js`), arm64-v8a, armeabi-v7a, x86_64 | `apksigner verify`: APK Signature Scheme v2, certificate SHA-256 as in `apps/mobile/release-certificate.txt`; `aapt2`: `io.github.dragoscv.foureve`, versionCode 10000, minSdk 24, targetSdk 36; the 20 journeys with this file on the Android 15 emulator | 20/20 |
| `4eve-library.cdx.json`, `4eve-desktop.cdx.json`, `4eve-mobile.cdx.json`, `SHA256SUMS` | `sbom/` at the tag; `SHA256SUMS` over every file | `sha256sum --check SHA256SUMS` | all OK |

The release text says the same (`scripts/release-notes.mjs --built-locally`); the documentation site
is published from the `gh-pages` branch until the `pages` workflow can run. Reproducibility: the
Linux x86-64 binary, rebuilt from a fresh clone of the tagged source in a new container, is
bit-for-bit identical to the published one (SHA-256
`69efaa8d5978f308a0de807c233f6621bdee2ed822a453e5810e0cf8b24d5508`).

## Required scenarios

| ID | State | Evidence or gap |
| --- | --- | --- |
| A01 | done | `journeys.spec.ts` A01 tests |
| A02 | done | no AI, payment, analytics or identity code exists; `journeys.spec.ts` A02 guest journey |
| A03 | done | `node_api.rs`, `journeys.spec.ts` A03 (restricted copy 403 on content and raw object, open copy 200) |
| A04 | done | `a04_rebuilding_only_the_index_gives_equivalent_results` |
| A05 | done | `a05_a_ninety_day_partition_applies_restrictions_before_anything_new_is_distributed`: the reconnecting node authenticates the newest release, applies its withdrawal before any new byte (node hides the item, bundle view refuses it), then switches; the node downstream never receives the withdrawn item |
| A06 | done | `a06_conflicting_releases_freeze_only_that_feed_keep_evidence_and_wait_for_a_person`: `SIGNATURE_CONFLICT` freezes one feed with both versions kept, the unrelated feed continues, two sources carrying one version decide nothing, an operator resolves after review; vectors cover the single-source case |
| A07 | done | `a07_losing_a_provider_that_hosts_two_nodes_reports_correlated_loss_and_remaining_coverage`: predicted loss of provider cloudco (2 copies, all objects still recoverable at one administration: critical), actual loss reported as inaccessible (unknown, not lost) with the remaining verified coverage, and recovery to below target with a copy at another provider |
| A15 | done | `a15_an_institution_disappears_and_the_others_keep_reading_verifying_and_publishing`: the founding node, workspace and keys deleted; the mirror keeps serving and verifies with both verifiers; a successor collection is published from the mirror; another node follows it only under its new reference. Update infrastructure: nodes run without contacting any update service (ADR-0013) |
| A08 | done (single node) | `a08_corruption_is_detected_planned_repaired_and_recorded`: detect, refuse unsafe writes without space, repair, re-read, record; multi-replica placement in M4 |
| A09 | done | `a09_successor_continues_after_the_founder_disappears` and `valid-pinned-digest`; prearranged succession uses the handoff transition signed under both rules (`signing.rs`) |
| A10 | partial | restricted and withdrawn items absent from bundles, indexes, search, API, feeds and web, including between a withdrawal or dispute and the next release (`restrictions_apply_at_once_and_exports_wait_for_a_release`); saved web copies of withdrawn editions removed; hostile EPUB contained; logs exclude queries; API responses never cached by the service worker; the assistant and the knowledge graph use only what the audience may list, index, read and machine-process and drop a withdrawal at once, and the node's graph checks every node and edge again per answer (`intelligence.rs`, `connections.spec.ts`); no external AI processor exists |
| A11 | done | `offline.spec.ts` (web), recovery fixture (CLI and Python, no network code) |
| A12 | partial | reader, library, Preserve and Catalogs flows across 6 widths, 2 languages, pseudo-locale and 4 themes; curator workspace, including the restore wizard, in English (full journeys) and Romanian at 360 px (`curate.spec.ts`); manual screen-reader pass outstanding |
| A13 | done (format) | `invalid-schema-major`, `invalid-unsupported-feature`, `invalid-critical-unknown-record`, `valid-optional-extension`; unknown fields preserved |
| A14 | done (second platform; not separate hardware) | `scripts/exercises/restore-exercise.sh` on Linux (WSL2 Ubuntu 24.04, same machine) with copies made on Windows, only documented tools: fingerprint checked, copies A incomplete, B invalid, C tampered and refused; the independent Python tool restored 3 objects (1,620 bytes) from A and B, verified valid, first book read 3.6 s after the start, 4.5 s in total; `4eve restore` on Linux produced identical files; no deviations (RECOVERY.md §10). A separate physical machine has not been used |

## Unresolved risks and gaps

* Application updates: the project's update root keys and their holders are not provisioned
  (owner decision); TUF expiry follows the device clock. Automated tests read repositories over
  plain HTTP on this machine; TLS was checked by hand against public servers (a valid
  certificate connected, a self-signed one was refused). Update checks do not retry on their
  own. Until project keys exist, build from source and verify (`docs/BUILD.md`).
* The web curator workspace works only on the computer that holds the workspace (ADR-0014);
  the wrong-code limit resets when the node restarts. Creating identities, successor
  collections, corrections, editorial selections, registering cases from report files,
  appeals, partner notifications, redaction, offline signing, converting and harvesting library
  metadata (`4eve convert`, `4eve harvest`; the converted folder is then staged from the web or
  the CLI), declaring this node, pinning peers and correlated-loss scenarios (`placement loss`)
  are CLI-only; the *Copies* section shows placement status and repair priorities and runs
  checks.
* Placement counts what operators declare: failure domains are self-declared in node cards and
  cannot be verified; undeclared ones are reported as unknown. A peer's signed inventory
  acknowledges a case notification by showing the release that carries the outcome; it proves
  what the peer holds, not that its operator read the notification.
* The bundle view buffers each file in memory and has no rate limiting; restrict and cache it
  at the reverse proxy for large collections. Opt-in LAN discovery and a libp2p/QUIC peer
  transport are not built; peers are configured explicitly (cards, contact lists).
* Followers need the collection's new reference after a handoff or revocation
  (`needs_trust`), by design; there is no in-band key rotation for followers.
* Offline media checks need a person to mount each medium, so they cannot be scheduled
  unattended; their storage locations are deliberately not recorded, so media kept beside
  the node share its fate without the software noticing.
* Readers must replace their trust reference to learn of a revocation (of a custodian key or a
  delegate); until then a revoked delegate can still sign releases dated within its period.
  Keep delegation periods short. Institutional independence of custodians is a governance
  fact the software cannot verify.
* Restricted (custody-only) items have no second local copy: protect `vault/` with offline
  backups; `repair --source <backup>/vault` can use them.
* The workspace lease is an operating-system file lock; network filesystems with weak
  locking are not supported for concurrent writers.
* Manual assistive-technology testing (NVDA, JAWS, VoiceOver, TalkBack) not done; automated
  checks cannot prove full WCAG conformance.
* Imported EPUB/PDF parsing on the curator side runs in-process (memory-safe Rust, structural
  checks only); OS-level sandboxing and CPU/memory/time limits for imports are not enforced.
* Signing keys are local files for local and test identities; no platform keystore (SEC-02).
* Over plain HTTP on a LAN address the web reader refuses to show files (no WebCrypto); use
  HTTPS through a reverse proxy (tested with Caddy and Edge, `scripts/exercises/https-proxy.mjs`).
* Next.js 16.5.3 static-export segment file names need a post-build copy
  (`apps/web/scripts/export-fixes.mjs`, ADR-0010).
* POSIX shell examples ran on Linux (WSL2) only; macOS was not exercised. ARM64 ran only under
  emulation; no Raspberry Pi or other ARM64 hardware was available.
* An OCFL storage root keeps every version, including content withdrawn in later releases: it
  is a custody copy, never a distribution copy (spec/v1/ARCHIVAL.md).
* Benchmarks (docs/BENCHMARKS.md) are synthetic, on one shared machine, with one search client;
  100,000 records were measured without files. At that size `release create` holds one copy of
  the release's records and its segments (880 MB peak, from 2.3 GB) and the node 664 MB, which
  matters on small devices. No 500 GB physical restoration was attempted.
* The desktop app was tested on Windows 11 and on Linux in WSL2 under Xvfb only (not on a Linux
  desktop session or macOS). Its installers are not code-signed, so Windows SmartScreen and macOS
  Gatekeeper warn before the first start (ADR-0022), and it does not update itself. Volunteer mode does not detect mains power or
  metered connections, and the app serves kept copies to no other computer.
* The mobile app ran only on an Android emulator; no phone or tablet was used, and iOS was not built.
  It reads plain text inside the app (EPUB and PDF open in the web or desktop readers), downloads only
  while open, and its Android build needs a CMake newer than the SDK's default on Windows (long paths).
* No OCR engine is bundled and none was run here: the demo's OCR layer is simulated and labeled
  so; recognition quality depends on the engine an operator installs. The knowledge graph's
  inferences are heuristics (folded names, exact title matches, word overlap with numbers); a node
  serves it for the public audience only (other audiences use `graph export`).

## Next executable steps

1. Once GitHub Actions runs for the account: let `verify` run on its four platforms and record the
   results here, and add its status badge back to the README; switch Pages back to the `pages`
   workflow (`build_type=workflow`); publish 1.0.1 through the `release` workflow (macOS builds,
   attestations, desktop packages built on Ubuntu 22.04).
2. M5: iOS and the desktop app on macOS need a Mac (or the CI runners above); physical phones and
   real ARM64 hardware need devices. The same journeys apply (`apps/mobile/tests/mobile.e2e.mjs`
   drives emulators only by design).
3. M7: the open owner decisions below; then signed application updates (ADR-0013) and code-signed
   installers.
4. Scale: write release segments as they are made (a release now holds one copy of its records:
   880 MB at 100,000 metadata records, from 2.3 GB); measure 100,000
   records with files and a physical restoration.
5. M6 follow-ups: richer, versioned inference methods for the knowledge graph (authority files,
   citation parsing).
6. M4 follow-ups: opt-in LAN discovery.

## Decisions for the owner

Decided on 2026-12-25: licenses (ADR-0021); Git hosting, continuous verification, releases built by
CI, the apps' identifier `io.github.dragoscv.foureve`, the Android release key and the contacts
(ADR-0022). Still open:

1. The GitHub account's billing lock: until it is resolved (GitHub → Settings → Billing), GitHub
   starts no workflow job, so nothing is verified or built by CI.
2. Legal review before any real (non-demo) collection is published, per jurisdiction.
3. Who may declare succession for collections the project curates (`docs/GOVERNANCE.md`).
4. Who holds the project's update root keys (k of n, offline, different people) and which host
   renews update timestamps (`docs/OPERATOR.md`, application updates).
5. Code-signing certificates for the Windows and macOS installers, an Apple developer account for
   iOS, and whether the apps are published in app stores.