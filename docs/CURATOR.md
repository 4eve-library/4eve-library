# Curator guide

Prerequisites: the `4eve` CLI (see the README), a workspace (`4eve init --root <dir>`), and
identities for the people involved. Commands below use PowerShell line continuation (`` ` ``);
in POSIX shells use `\`. Every command accepts `--json` for machine-readable output, writes
progress to stderr and exits with a stable code (`spec/v1/error-codes.json`).

> Production workspaces refuse test identities and test-only material. Demo workspaces
> (`4eve init --demo`) are clearly labeled and isolated.

## 1. Roles and what they may do

Identities hold **roles**; most capabilities are also **scoped to a collection** (its listed
curators, or its assigned rights reviewers). Print the live matrix with
`4eve identity capabilities`.

| Command | Roles | Scope | Notes |
| --- | --- | --- | --- |
| `import --stage` | curator | curators of the collection | Staging never publishes. |
| `review approve/reject/hold` | rights-reviewer | reviewers assigned to the collection (any rights reviewer when none are assigned) | With separation of duties the importer cannot approve. |
| `release create` | curator, publisher | curators of the collection, or a publisher with an active delegation | Only reviewed items are listed. With a threshold above 1 a proposal opens for the other custodians; a delegate signs routine releases alone. |
| `collection feature` | curator | curators of the collection | Published with the next release. |
| `withdraw` | curator, rights-reviewer | curators or assigned reviewers of the collection | Serving stops at once. |
| `correct` | curator | curators of the collection | The item returns to review. |
| `collection handoff` | curator (outgoing and incoming) | outgoing: current curator | A custodian change: the transition release is signed under the current and the next rule, including by the incoming key. |
| `collection custodians` | curator | curators of the collection | Adds or retires custodians or changes the threshold through a transition release. |
| `collection revoke` | curator | a *different* current curator of the collection | Revokes a lost or compromised key and proposes a fresh release under the remaining authority; at least one curator remains. |
| `proposal sign/attach`, `sign` | curator | current or incoming custodians of the proposal's collection | A proposal takes effect only when its threshold rule is met. |
| `proposal discard` | curator | the opener or a curator of the collection | A reason is recorded. |
| `collection delegate` | curator | curators of the collection | Proposes a bounded delegation of routine publishing; takes effect at the collection's threshold. |
| `collection undelegate` | curator | curators of the collection | Any one curator reduces authority at once. |
| `collection succeed` | curator | must curate the new successor | Every carried item returns to review. |
| `repair run` | curator, operator | curators of the collection, or any operator | Writes only bytes matching digests already trusted. |
| `case open` | curator, rights-reviewer | curators or assigned reviewers of the collection | May restrict the target at once (`--interim`). |
| `case decide` | rights-reviewer | assigned reviewers | Not the opener (separation of duties); a review needs a different reviewer than the first decision. |
| `case appeal/notify/ack/close/redact` | curator, rights-reviewer | curators or assigned reviewers | One review per case; redaction only after closure. |
| `collection reviewers` | curator | curators of the collection | Replaces the assigned reviewers. |
| `collection policy` | curator | curators of the collection | Saves a draft of the settings and preservation targets; it takes effect only when a release signed under the collection's rule publishes it, never by a delegate. |
| `review group/ungroup` | curator, rights-reviewer | curators or assigned reviewers | Lists an edition under the work of another edition, reversibly; both descriptions stay. |
| `ocr correct` | curator, rights-reviewer | curators or assigned reviewers | Adds a corrected transcription as a new file; earlier texts stay as history; needs an `ocr` or `transform` grant; the edition returns to review. |
| `graph review` | curator, rights-reviewer | curators or assigned reviewers | Confirms or rejects an inferred knowledge-graph edge, or reverses the decision; declared edges are corrected in the record. |

Reading, searching, verifying, auditing, restoring, scrubbing and exporting trust references
need no identity. `auditor` has no write capability by design. `publisher` grants nothing by
itself: it publishes only while the collection's custodians have delegated routine publishing
to it (section 7).

Denials exit with code 5 (`ROLE_REQUIRED`, `SEPARATION_OF_DUTIES_REQUIRED`, `POLICY_DENIED`).
Every decision is recorded in the audit log (`4eve events`), which never contains search
queries or reading activity.

## 2. Set up a collection

```powershell
4eve identity create ana --role curator --root .\library
4eve identity create radu --role rights-reviewer --root .\library
4eve collection create demo --title "Demo collection" --curator ana `
  --reviewer radu --separation-of-duties `
  --succession "If the curator is unavailable, keep the last verified release and start a separately identified successor." `
  --root .\library
```

Expected: JSON or text naming the new collection id (`col_…`). Failure modes: unknown or
role-less identities (`ROLE_REQUIRED`, `IDENTITY_NOT_FOUND`), invalid slug or language tag
(`USAGE`), existing slug (`COLLECTION_EXISTS`).

### Policy and preservation targets

Every collection has a versioned policy: separation of duties, its public description,
languages and succession rules, and preservation targets. A new collection starts with the
**standard** pilot targets (3 complete copies with 3 independent operators, at least 1 offline,
2 normally online; every online copy read in full within 90 days, offline copies within 180);
the **priority** class asks for 5 copies, at least 3 operators and 3 sites, at most 2 copies per
operator and 1 offline. They are configurable targets, not guarantees.

```powershell
4eve collection policy demo --root .\library                                   # what is in effect, and any draft
4eve collection policy demo --class priority --as ana --root .\library          # start from the priority pilot
4eve collection policy demo --verify-online-days 60 --sites 0 --as ana --root .\library
4eve release preview --collection demo --as ana --root .\library                # lists the policy changes
4eve release create --collection demo --as ana --root .\library                 # publishes and applies them
4eve collection policy demo --discard --as ana --root .\library                 # or drop the draft
```

* Changes are saved as a **draft**. Nothing changes until a release signed under the
  collection's rule publishes it, so in a k-of-n collection one custodian cannot change the
  rules alone. A delegate never publishes a draft (`DELEGATION_SCOPE_EXCEEDED`). Changing the
  draft after a release proposal opened makes that proposal stale (`PROPOSAL_STALE`).
* Each release carries `policies/public/collection-policy.json`, authenticated with it.
* Impossible targets are refused (`USAGE`), for example more operators than copies. Targets
  weaker than their class's pilot are accepted with a note.
* `custody status` and `custody scrub` default to the strictest online verification window
  among the workspace's published policies. Copies held by other operators, sites and offline
  media are counted once federation exists (milestone M4); until then the targets describe
  intent.

## 3. Import, review, release

```powershell
4eve import .\authorized-fixtures --collection demo --stage --as ana --root .\library
4eve review list --collection demo --root .\library
4eve review approve <item-id> --as radu --reason "Permission letter 2026-03 on file" --root .\library
4eve review compare <item-id> --root .\library                     # beside its likely matches, field by field
4eve review group <item-id> --with <edition-id> --as radu --root .\library   # list under that edition's work
4eve review ungroup <item-id> --as radu --root .\library
4eve release preview --collection demo --as ana --root .\library   # what release create would publish
4eve release create --collection demo --as ana --root .\library
4eve trust export --collection demo --output .\trusted-reference --root .\library
```

* An import needs a manifest (`4eve-import.json`) declaring source, terms and provenance.
  Unsafe or mismatched files are rejected with reasons; nothing is published.
* Material that arrives as a **BagIt bag** (a folder with `bagit.txt`, `data/` and manifests)
  is imported the same way, with the bag's folder as the path: the whole bag is checked first
  (every file listed, every SHA-256 or SHA-512 digest, `Payload-Oxum`, tag manifests), and each
  file must still match when it is staged. `data/` must hold the `4eve-import.json` manifest.
  The recorded provenance says how it arrived (bag identifier, source organization, bagging
  date); contact details in `bag-info.txt` are never copied. A bag that does not check out is
  refused (`BAG_INVALID`, or `OBJECT_DIGEST_MISMATCH` for altered bytes) and nothing is staged.
* **Library metadata** (a spreadsheet, MARC 21 records in MARCXML, Dublin Core, a saved
  OAI-PMH response, an OPDS catalog feed or a IIIF manifest) is converted into an import
  folder first, then read and staged as above:

  ```powershell
  4eve convert .\catalog.csv --from csv --rights .\rights.json --source-name "Municipal library" `
    --source-terms "Digitized under agreement 2026-04" --files .\scans --output .\converted
  4eve import .\converted --collection demo --stage --as ana --root .\library
  ```

  `convert` needs no workspace and stages nothing: it writes `4eve-import.json` and verified
  copies of the files it lists into a new folder. **Rights are never inferred from a record**:
  every edition receives `--rights`, a JSON object like an edition's `rights` in
  `4eve-import.json` (basis, statement, license, attribution, grants), for the reviewers to
  confirm. A record's own rights notes (MARC 506 and 540, `dc:rights`, an OPDS `rights`, a IIIF
  `rights`, `license`, `requiredStatement` or `attribution`) and `dc:source` are kept in its
  provenance. Languages may be codes (ISO 639-1 or 639-2, BCP 47 tags) or common names
  ("Latin", "Romanian", "Deutsch"). A record without a title or a recognizable language, with
  a duplicate key, or with a file reference outside `--files` or missing, is skipped with the
  reason; nothing else is guessed, and nothing is ever downloaded.
  * **CSV** (UTF-8, comma- or tab-separated, with a header row; names are case-insensitive):
    `title` and `language` are required. Optional: `key`, `work` (rows with the same work are
    editions of one work, titled in its original language when one row has it),
    `alternate_titles`, `original_language`, `author`, `editor`, `translator`, `illustrator`,
    `compiler`, `contributor`, `edition`, `publisher`, `place`, `date` (`1923`, `1923-05`,
    `1923-05-12`, or text with a year; `ca.`, `circa` or `?` mark it approximate), `subjects`,
    `isbn`, `issn`, `doi`, `description`, `notes`, `files` (paths relative to `--files`), and
    `rights_basis`, `rights_statement`, `license`, `attribution`, which replace the template's
    text for that row (never its grants). Separate several values with `;`. Other columns are
    ignored and listed.
  * **MARCXML**: 245 `$a $b` is the title (ISBD punctuation removed); 246, 240 and 130 are
    alternate titles; 100, 110 and 111 are authors and 700, 710 and 711 contributors, with
    their roles from `$e` or `$4` (aut, edt, trl, ill, com); "Surname, Forename" becomes
    "Forename Surname", keeping the inverted form for sorting. 041 `$a` (else 008/35-37) is the
    language and 041 `$h` the original language, mapped to BCP 47 (rum → ro, ger → de);
    264 with second indicator 1 (else 260) gives place, publisher and date (else 008/07-10);
    250 the edition, 520 the description; 020, 022, 010, 024 (first indicator 7) and 035
    (OCoLC) the identifiers; 600–655 subjects with their subdivisions, marked LCSH, MeSH or by
    `$2`; 856 `$u` is a file when it is a relative path and an identifier when it is an address.
  * **Dublin Core**: every element that holds DC elements is a record (an `oai_dc:dc`, or any
    record wrapper). The first `title` is the title and the others alternate titles; `creator`
    are authors and `contributor` contributors; `subject` (split at `;`), `description`,
    `publisher`, `date` and `language` map directly; ISBN, ISSN, DOI and addresses are
    recognized in `identifier`.
  * **OAI-PMH**: a saved `ListRecords` or `GetRecord` response with `oai_dc` or MARCXML
    metadata, or the folder of a harvest (below). Deleted records are listed as skipped. A
    resumption token in a single response means the source has more records: harvest them and
    convert them as well.

    `4eve harvest` asks a repository you are authorized to harvest for one `ListRecords` list
    and saves every page exactly as received in a new folder, with `harvest.json`
    (`4eve.harvest/1`) recording the repository, the request, when each page was fetched, its
    address and its SHA-256:

    ```powershell
    4eve harvest https://repository.example/oai --metadata-prefix oai_dc --set maps `
      --since 2026-01-01 --output .\harvest-maps
    4eve convert .\harvest-maps --from oai-pmh --rights .\rights.json --source-name "Map archive" `
      --source-terms "Metadata under the archive's open data terms" --output .\converted
    ```

    Only metadata is requested; nothing the records link to is downloaded. The base URL must be
    `https://` (plain `http://` only on this machine, or with `--allow-http` on a network you
    trust) and carry no query or credentials; redirects are not followed. Requests are spaced
    by `--pause` seconds (default 1), a busy repository (HTTP 503) is asked again after the wait
    it gives (up to five minutes, three times), and each page may be up to 64 MB. A harvest
    stops after `--max-pages` (default 100) and exits 4: the same command continues it from the
    saved resumption token, also after a failure (`HARVEST_UNAVAILABLE`, exit 10). A protocol
    error such as an unknown metadata format or an expired token is `HARVEST_REFUSED` (exit 12)
    and saves nothing; "no records match" completes an empty harvest. `convert` reads the folder
    without the network, refuses a page whose digest changed since it was harvested
    (`OBJECT_DIGEST_MISMATCH`), and records the harvest as the source's provenance unless
    `--provenance` is given. A finished harvest is never extended: harvest newer changes into a
    new folder with `--since`.
  * **OPDS**: a saved catalog feed, OPDS 1 (Atom XML) or OPDS 2 (JSON, including the feeds
    4Eve nodes publish at `/api/v1/catalogs/{catalog}/opds`). Every publication is a record:
    title (OPDS 2: in the publication's language, with its subtitle; other languages become
    alternate titles), authors and contributors (OPDS 2 roles such as translator, editor or
    illustrator, with `sortAs`), language, `dcterms:issued` or `published`, publisher,
    summary or description (HTML removed), categories or subjects with their scheme, and
    identifiers (an entry's `urn:uuid` identifies the feed entry, not the book, and is left
    out). Of the acquisition links, only `acquisition` and `acquisition/open-access` name the
    publication: a relative address is a file in `--files` (percent-escapes decoded), an
    absolute one is recorded as an address, and a path on the source's server is noted in the
    provenance; purchases, loans, subscriptions and samples are only noted. Navigation entries,
    which link to other feeds, are skipped: save and convert those feeds too.
  * **IIIF**: a saved Presentation 3 or 2 manifest is one record: its label (in the object's
    language when the label has several), summary or description, the `metadata` pairs named
    author or creator, contributor, date, language, publisher, place, subject, identifier or
    shelfmark, `navDate` when no date is given, the provider as the source institution, the
    homepage and the manifest's address as identifiers. The manifest's images are never
    fetched. To include the pages, give `--files` a folder of PNG or JPEG scans, one per
    canvas: they are taken in natural name order (`page-2` before `page-10`) and labeled like
    the canvases; other files there are listed and left out, and a count that differs from
    the canvases skips the record. Convert TIFF or JPEG 2000 masters to PNG or JPEG first. A
    IIIF collection only lists manifests: convert each manifest.
  * Inputs up to 64 MB and manifests up to 16 MB (roughly ten thousand records); convert larger
    exports in parts. XML that declares a DTD is refused.
* Exact duplicate bytes and likely bibliographic matches (a shared identifier or the same
  title) are reported separately. `review compare` shows an edition beside them, field by
  field, with each source. `review group` lists the edition under the matching edition's
  work from the next release on; both descriptions, files, rights and claims stay as recorded,
  and `review ungroup` undoes it.
* Approval copies the verified bytes into the custody vault and records the reviewer.
* A release lists only approved items whose rights permit public metadata; bytes are
  included only with a permanent, worldwide `offline_export` grant. Restricted items are
  metadata-only.
* Deliver `trusted-reference\trust.json` and its fingerprint (`4eve trust fingerprint`)
  through a channel independent of the bundle. The exported reference pins the latest
  release and refuses older ones (`RELEASE_ROLLBACK`).

## 4. Corrections, withdrawals and editorial selections

```powershell
4eve correct <edition-id> --field title --value "Corrected title" --summary "Typo in title page" --as ana --root .\library
4eve withdraw <edition-id> --reason-code RIGHTS_WITHDRAWN --as ana --root .\library
4eve collection feature demo --edition <edition-id> --as ana --root .\library
4eve release create --collection demo --as ana --root .\library
```

* A correction adds a public correction note and returns the item to review.
* A withdrawal stops serving immediately; the next release removes the record and its bytes
  from the public bundle (custody copies stay) and lists the identifier with the reason code.
  A withdrawn item cannot be approved again, and a rollback never restores it (see
  `docs/RECOVERY.md` §5). Copies exported earlier cannot be recalled.
* Reason codes are `UPPER_SNAKE_CASE`; never put personal data in them.

### Correcting a transcription or machine OCR

```powershell
4eve ocr history <edition-id> --root .\library                 # scan, OCR, layer, transcriptions, corrections
4eve ocr compare <edition-id> --root .\library                 # what the current text changed, page by page
4eve ocr correct <edition-id> --file .\fixed.txt --note "Restored the diacritics of line 3." --as radu --root .\library
4eve release create --collection demo --as ana --root .\library
```

* The correction is a new file derived from the text it corrects (by default the text readers
  open first); the scan and every earlier text stay, readable with `4eve read <edition>
  --artifact <id>` and in the reader's history. Search, the assistant and the knowledge graph use
  the newest correction only.
* The edition's rights must grant `ocr` or `transform`; the note is public. The edition returns to
  `approved` and the next signed release publishes the correction.
* Recognizing new scans happens before import: see `docs/INTELLIGENCE.md` (`4eve ocr prepare`).

### Reviewing the knowledge graph (optional)

```powershell
4eve graph pending --collection demo --root .\library        # inferred edges with evidence
4eve graph review <edge-id> --reject --reason "Two different millers named I. Voicu." --as radu --collection demo --root .\library
4eve graph review <edge-id> --clear --reason "Rejected in error." --as radu --collection demo --root .\library
4eve graph export --collection demo --output .\graph.json --root .\library
```

Inferred edges (same names, title mentions, agreeing or conflicting statements) are leads, never
facts. A decision applies to every later export while the edge exists; exports leave out
rejected edges. Edges stated by signed records are corrected in the record (`correct`), not here.
A node started with `--graph` shows readers the public graph (**Connections**); a decision applies
there with the next request.

## 5. Custody: verification age, scrubbing and repair

```powershell
4eve custody status --root .\library
4eve custody scrub --max-age-days 90 --max-bytes 50000000000 --root .\library
4eve repair plan --collection demo --root .\library
4eve repair run --collection demo --as ana --root .\library
4eve repair run --collection demo --as ana --source E:\offline-copy --root .\library
```

* `custody status` reads no bytes: it reports copies never read, copies due (not fully read
  within the age limit), copies **damaged** at their last read, evidence kept, and the last
  scrub and repair.
* `custody scrub` re-reads copies, least recently verified first, within an object or byte
  budget; schedule it so every copy is read within the policy window (pilot policy: 90 days
  online). It exits 3 when it finds damage and names the affected collections.
* `repair plan` reads every copy of the active release (signed manifest, segments,
  authenticated files, published objects) and the custody copies used by the collection's
  items, and ranks problems: `unrepairable` first, then **last verified copy**, structure
  before objects, oldest verification first. It writes nothing. Verified copies are taken
  from the vault, any published bundle in the workspace, or `--source` paths.
* `repair run` reserves space with headroom for all planned writes before writing anything
  (`INSUFFICIENT_SPACE`, exit 7, otherwise), copies each replacement to a temporary file,
  verifies it, **quarantines** the damaged file under `state/quarantine/` as evidence,
  renames the copy into place and re-reads it. A manifest is replaced only by a copy whose
  digest equals the one recorded when this workspace signed it. Exit 4
  (`CUSTODY_UNREPAIRABLE`) means some copy has no verified source here: supply another copy
  with `--source`, or rebuild with `4eve restore`.
* Copies held only for withdrawn or rejected items are skipped unless you pass
  `--include-withdrawn` (an explicit retention decision).
* Writers take an exclusive workspace lease. A concurrent release, import, review, repair or
  scrub fails fast with `WORKSPACE_BUSY` (exit 6) naming the holder; retry later.

### Offline copies on removable media

```powershell
4eve export --collection demo --output E:\4eve-demo --label "USB stick A" --root .\library
4eve custody media list --root .\library
4eve custody media verify "USB stick A" --root .\library
4eve custody media verify "USB stick A" --path F:\4eve-demo --root .\library
4eve custody media lost "USB stick A" --reason-code MEDIA_DESTROYED --as ana --root .\library
```

* Every complete, verified export is registered as an **offline copy** of that release under
  the label you give (by default the folder name; a repeated label gets a `-2` suffix). Write
  the same label on the medium. It is due for a full read within the collection policy's
  offline window (180 days in both pilot classes), counted from its last full read.
* `custody media list` shows each medium's state: **current**; **overdue** (its due date
  passed); **unknown** (not reachable at the last check, which never makes it lost);
  **damaged** (the last full read found missing or altered files, or an older release than
  the one written); **lost**. It also says when a newer release exists, so you can write a
  fresh copy.
* `custody media verify` reads every file of a mounted medium against the collection's
  trust. Use `--path` when it is mounted somewhere else now. A medium that is not found is
  recorded as unknown.
* `custody media lost` records a documented determination by a curator of the collection or
  an operator, with an UPPER_SNAKE_CASE reason code and no personal data (for example
  `MEDIA_DESTROYED`, `MEDIA_MISSING_AFTER_SEARCH`, `MEDIA_UNREADABLE`). A lost medium no
  longer counts as a copy; finding it and verifying it again reverses the determination.
* Readers see only counts and the next due date (the Preserve page and `/api/v1/health`),
  never labels or paths.

## 6. Rights cases

```powershell
4eve case open --collection demo --from-report .\4eve-report-edn_….json --as ana --root .\library
4eve case open --collection demo --target <edition-id> --kind rights --summary "Letter from the rights holder" `
  --reporter "letter ref. 2026-41" --evidence .\letter.pdf --interim --as ana --root .\library
4eve case list --collection demo --root .\library
4eve case show <case-id> --root .\library
4eve case decide <case-id> --outcome upheld --action withdraw --reason "The permission was revoked by the rights holder." --as radu --root .\library
4eve case appeal --from-report .\4eve-review-cas_….json --as ana --root .\library
4eve case decide <case-id> --outcome rejected --action reinstate --reason "A new permission covers this edition." --as maria --root .\library
4eve case notify <case-id> --partner national-library-mirror --channel "signed letter" --as ana --root .\library
4eve case ack <case-id> --partner national-library-mirror --as ana --root .\library
4eve case notify <case-id> --partner ed25519:<node id of a pinned peer> --channel "partners list" --as ana --root .\library
4eve case close <case-id> --as ana --root .\library
4eve case redact <case-id> --as ana --root .\library
4eve rights expiring --within-days 60 --root .\library
```

Write public reasons without personal data: the reporter reads them with their tracking
token. Kinds: `correction`, `rights`, `privacy`, `order`, `expiry`. A withdrawal or an
interim restriction applies to serving and search at once; run `4eve release create` to
publish it, because `4eve export` refuses while the latest release still contains restricted
material (`RESTRICTIONS_UNPUBLISHED`). A partner named by a pinned peer's node id needs no
`case ack`: `4eve placement check` enters its acknowledgment once the peer's signed inventory
shows the release that carries the outcome, and `case show` lists who has not acknowledged
yet. The full workflow and its privacy rules are in `docs/RIGHTS.md` §4.

## 7. Several custodians: thresholds, offline signing and delegation

A collection can require **k of n** curator signatures (`--threshold`). The proposed policy for
high-impact collections is 3 of 5 custodians held by different people, devices and
institutions (`docs/GOVERNANCE.md`). Several keys in one workspace exercise the mechanism but
are not independent signers.

```powershell
4eve collection create joint --title "Joint collection" --curator ana --curator bob `
  --curator cy --reviewer radu --threshold 2 --root .\library
4eve release create --collection joint --as ana --root .\library   # opens a proposal (1 of 2)
4eve proposal show <proposal-id> --root .\library                  # what would be published
4eve proposal sign <proposal-id> --as bob --root .\library         # 2 of 2: published
```

* Nothing is published until the rule is met. A release proposal is rebuilt before it is
  published and must match the signed bytes exactly; if the workspace changed meanwhile (an
  approval, a withdrawal, an expired grant) it is **stale** (`PROPOSAL_STALE`): discard it
  (`4eve proposal discard <id> --as ana --reason "..."`) and propose again. Only one release
  proposal per collection is open at a time.
* **A custodian on their own device.** Register their public key once
  (`4eve identity export dan --output dan.json` on their device, then
  `4eve identity import dan --from dan.json --role curator` here, after comparing the key id
  through an independent channel). For each proposal:

  ```powershell
  4eve proposal export <proposal-id> --output E:\to-dan --root .\library
  # on dan's device, with dan's own workspace:
  4eve sign E:\to-dan --as dan --root C:\dan-workspace
  # back here:
  4eve proposal attach <proposal-id> --from E:\to-dan --root .\library
  ```

  `4eve sign` refuses a document that does not match `proposal.json` and shows the catalog
  records it is approving. A signature by a key that is not registered here, by someone who is
  not a custodian, or over other bytes is refused.
* **Changing custodians or the threshold.**
  `4eve collection custodians joint --add dan --remove cy --threshold 2 --as ana` opens a
  transition release that needs k of the current set, k' of the next set and every incoming
  custodian, so it verifies under both the previous and the next trust reference.
  `collection handoff` is the one-for-one case.
* **Delegated routine publishing.** Custodians may let a publisher identity sign routine
  releases alone for a bounded period (at most 366 days), for example so that withdrawals reach
  a signed release without convening every custodian:

  ```powershell
  4eve identity create pub-bot --role publisher --root .\library
  4eve collection delegate joint --to pub-bot --until 2026-12-31T23:59:59Z --as ana --root .\library
  4eve proposal sign <proposal-id> --as bob --root .\library        # delegation active
  4eve release create --collection joint --as pub-bot --root .\library
  4eve collection delegations joint --root .\library
  4eve collection undelegate joint --publisher pub-bot --reason-code KEY_COMPROMISED --as ana --root .\library
  ```

  The delegation travels with each release the delegate signs and verifies only through the
  custodians' signatures (`spec/v1/TRUST.md` §6.4). Trust changes are never delegated.
  Revoking a delegate lists its key as revoked in the next trust reference; when the active
  release is the delegate's, a fresh custodian release is proposed. Deliver the new trust
  reference: readers who keep an older one still accept the delegate until its period ends.

## 8. Handoff and succession

Planned handoff (`4eve collection handoff`), key revocation (`4eve collection revoke`) and
continuation after the signing authority is lost (`4eve collection succeed`) are described
step by step in `docs/SUCCESSION.md`.

Nodes that follow your collection (`docs/OPERATOR.md`, federation) apply each release's
withdrawals before anything new, also after long disconnections. After a handoff or a
revocation they stop at the last release their reference authenticates and wait for the new
reference: send it to their operators through the same independent channel as to readers. A
successor collection (`collection succeed`, also from a verified mirror) is never followed
implicitly.

## 9. The curator workspace in a browser

The same work, under the same rules, is available in a browser on the computer that holds
the workspace (`docs/DECISIONS/0014-curator-workspace-authentication.md`). The operator
starts the node with the workspace enabled (`docs/OPERATOR.md`):

```powershell
4eve serve --root .\library --web apps\web\out --admin
```

Open `http://127.0.0.1:8080/en/curate/` (*Curator workspace* in the page footer) and sign in
with a one-time code issued in a terminal on the same computer:

```powershell
4eve admin code --as ana --root .\library    # e.g. 7KQ2-M9XD-4TRA-PW3E, valid 10 minutes, works once
```

| Section | What you can do | Who |
| --- | --- | --- |
| Overview | Your collections, latest releases, items waiting, open proposals and cases, custody alerts | any role |
| Review queue | Stage a folder from this computer; approve, hold or reject with a recorded reason; withdraw; compare an edition with its likely matches side by side and group or ungroup it | staging: curators; decisions: assigned reviewers; withdrawal and grouping: curators and reviewers |
| Release | Preview what the next release adds, changes and removes, and whether it publishes, opens a proposal or is delegated; publish | curators, active delegates |
| Proposals | Read what a proposal would publish, sign it with your key here, or discard it | current and incoming custodians of the collection |
| Cases | Read rights cases awaiting a decision, decided but not closed, closed, or all: each case file with its history (publication, partner notifications and acknowledgments, the automatic ones marked) and the partners still to acknowledge; decide cases | read: curators and assigned reviewers; decide: an assigned reviewer other than the opener |
| Policy | Edit the draft of the settings and preservation targets (starting from a pilot class), see what the next release changes, discard the draft; assign rights reviewers | read: curators and reviewers; edit: curators |
| Keys | Custodians and key ids, retired and revoked keys, delegations; rotate your key by handing off, change custodians or the threshold, revoke a lost key, delegate routine publishing or end a delegation | read: curators and reviewers; change: curators |
| Custody | Verification age, damaged copies, repair plan, repair; offline copies with their state and next due date, verify one, record one as lost | curators, rights reviewers, operators, auditors (repair and recording a loss: curators of the collection, operators) |
| Copies | Where the verified copies of every collection this node holds are (this node, offline media, pinned partner nodes) and in what state; each collection's status against its copy targets and why, in the order of repairs, with the next steps; check the partner nodes now (four files of each collection, or every file) | curators, rights reviewers, operators, auditors |
| Export | Write a verified copy of the published release to a new folder on this computer, registered as an offline copy under a label, and the trusted reference with its fingerprint | curators, rights reviewers, operators, auditors |
| Restore | Rebuild a verified bundle on this computer step by step: read a trusted reference and compare its fingerprint, read each copy in full, restore into a new folder (optionally as a labeled partial salvage), then check it with the verifier it contains | curators, rights reviewers, operators, auditors |
| Audit log | Every recorded event, including each request made through this workspace | curators, rights reviewers, operators, auditors |

* **The rules are the CLI's rules.** Each action calls the same code as the matching command
  in sections 3–7, so roles, collection scope, separation of duties, thresholds and the
  workspace lease apply unchanged, with the same error codes and explanations.
* **Critical actions ask for a new code.** Publishing a release, signing or discarding a
  proposal, deciding a case, withdrawing an edition, changing custodians, handing off, revoking
  a key, delegating and recording an offline copy as lost show their consequences and then ask
  for a fresh code for *your* identity (`4eve admin code --as ana`), unless you entered one in
  the last five minutes. A code issued for someone else is refused and spent. Saving a policy
  draft is not critical: it takes effect only through a release, which is.
* **A release is served at once.** After publication the node authenticates the new release
  and serves it to readers without a restart; deliver the trust reference as in section 3.
* **Readers see the same trust settings.** The public *Catalogs and trust* page
  (`/en/catalogs/`, linked from the Preserve page) lists for each catalog how its release was
  authenticated, the trusted keys and threshold, the fingerprint of a reference file, the
  succession rules and the published policy. It never shows paths, labels of media or
  secrets; readers compare key ids or the fingerprint with what you publish elsewhere.
* **Sessions.** A session ends after 30 minutes without activity, 8 hours after signing in,
  when you sign out, or when your identity loses its roles. `4eve admin sessions` lists open
  sessions; `4eve admin end --session <id>`, `--identity ana` or `--all` ends them (for
  example when a computer was left unattended); ending by identity or all also withdraws
  unused codes, for example one read over your shoulder.
* Still CLI-only: creating and importing identities, successor collections, corrections,
  editorial selections, registering cases from report files, appeals, partner notifications
  and redaction, offline signing of proposals (sections 2–8), and declaring this node and
  pinning partner nodes (`4eve node`, `4eve peer`; `docs/OPERATOR.md`).
