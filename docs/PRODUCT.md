# Product

**4Eve Library** — *Read today. Preserve for tomorrow.*

A public digital library that independent librarians can verify, recover, rebuild and read
offline without its founding organization. The decisive result is an independent librarian
opening a verified book after the original service has disappeared.

## Who it serves

| Person | What they need | Where it is today |
| --- | --- | --- |
| Guest reader | Search, read, cite and save authorized works without an account | Web reader (M2) |
| Reader with a local profile | Shelves, notes, highlights and progress that never leave the device | My Library (M2) |
| Researcher | Compare editions, scans and transcriptions; exact citations | Compare view, citations (M2) |
| Author or donor | Contribute with provenance and explicit rights | Staged import + review (CLI, M1/M3) |
| Curator | Import, review, release, correct, withdraw, hand off | CLI (M1/M3); web curator workspace planned |
| Rights reviewer | Approve, hold or reject with reasons; separation of duties | CLI (M1/M3) |
| Operator / archivist | Host, audit, scrub, repair, restore, export to media | CLI + node (M1–M3) |
| Auditor | Verify any copy against an independent reference | `4eve verify`, Python verifier |
| Successor organization | Continue a collection when the founder is gone | `4eve collection succeed` (M3) |
| Volunteer host | Opt-in hosting with quotas | Planned (M4) |

## Principles (from the brief)

1. Reading never requires an account, payment, tracking or a network once a copy is local.
2. Independent catalogs; no universal administrator, global key or mandatory central service.
3. Custody, description, distribution and personal reading are separated.
4. Only authorized material is distributed; withdrawals are honored and never undone by rollback.
5. The protocol, format, test vectors and a minimal reader are independently implementable.
6. English is the default and canonical language; Romanian is a complete second locale.
7. Designed for a century of migration and succession — a planning horizon, not a guarantee.

## What is deliberately not in the core

Payment, advertising, analytics, hosted identity, blockchains, global ranking services and
proprietary AI APIs. Optional services (paid hosting, digitization, research compute) stay
outside the public core and are disabled in recovery tests.

## Where to go next

* Readers: `docs/READER.md`. Curators: `docs/CURATOR.md`. Operators: `docs/OPERATOR.md`.
* Recovery: `docs/RECOVERY.md`, `docs/SUCCESSION.md`. Rights: `docs/RIGHTS.md`.
* How it is built: `docs/ARCHITECTURE.md`, `spec/`. Progress: `docs/STATUS.md`,
  `docs/REQUIREMENTS.md`.
