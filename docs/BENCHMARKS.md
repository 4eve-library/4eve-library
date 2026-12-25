# Pilot benchmarks (BENCH-01)

**SYNTHETIC.** Generated texts and metadata, one machine, simulated copies, one search client.
These numbers say how the software behaves on this workload; they are not a 500 GB physical
restoration, not real books, and not evidence for other hardware (no Raspberry Pi or other
ARM64 device was available). Measured 2026-12-24.

## Machine and method

* **Machine:** Intel Core i9-14900K; Linux (Ubuntu 24.04, kernel 6.18) in WSL2 with 16 logical
  CPUs and 62.8 GB memory exposed; workspace and copies on the VM's ext4 disk. The machine is
  shared with other workloads; the before/after search comparison was measured while it was quiet.
* **Build:** `cargo build --profile reproducible -p four_eve_cli` (fat LTO), Rust 1.100.1.
* **Harness:** `scripts/bench/run.py` drives the real CLI through the real workflow (import in
  batches of 5,000, explicit approval by a second identity in batches of 400, signed release,
  export, verification, catalog build) and the real node over HTTP. GNU time records CPU time
  and peak resident memory per command. Results are written as JSON (`4eve.benchmark/1`).
* **Search workload:** 18 queries (8 English title words, 4 Romanian words, names with and
  without diacritics, a two-word query), `POST /api/v1/catalogs/{c}/search` with `page_size` 20,
  from one client, sequentially: each query once after the node starts ("first answers"), then
  20 warm rounds (360 requests). Most queries match 2,800–5,000 editions at 100,000 records.
* **Datasets:**
  * 1,000 records, each with one generated text file (10.99 MB in total), 63% English and 37%
    Romanian, 30% with identifiers;
  * 100,000 metadata records without files (65% English, 35% Romanian, 29,793 with identifiers).

```sh
python scripts/bench/run.py --bin target/reproducible/4eve --records 1000 --with-files --work DIR
python scripts/bench/run.py --bin target/reproducible/4eve --records 100000 --work DIR
python scripts/bench/run.py --bin target/reproducible/4eve --search-only DIR/export --trust DIR/reference/trust.json --work OUT
```

## Results

| Step | 1,000 records with files | 100,000 metadata records |
| --- | --- | --- |
| Import (staging, all batches) | 7.3 s | 25.2 s (peak 221 MB per batch) |
| Explicit approval (all items) | 12.4 s | 313.6 s (one transaction per decision) |
| Release create (sign) | 5.5 s (0.5 s CPU), peak 36 MB | 13.2 s (9.5 s CPU), **peak 2,300 MB** (880 MB since the change under "Release memory") |
| Export | 9.3 s, peak 25 MB | 9.3 s, peak 589 MB |
| Verify the export (every object read) | 0.05 s | 3.0 s, peak 584 MB |
| Catalog build | 0.32 s | 4.0 s, peak 587 MB |
| Catalog rebuild after deleting the index | 0.33 s | 3.7 s |
| Node start to listening | 0.03 s, peak 35 MB | 4.3 s, peak 664 MB |
| Search, warm (360 requests) | p50 8.2 ms, p95 10.1 ms, p99 12.0 ms | p50 26.9 ms, p95 38.0 ms, p99 43.1 ms |
| Search, first answer per query (18) | p95 11.2 ms | p95 93.5 ms (max 383 ms) |
| Restore from two incomplete copies (each missing half the objects) | 8.1 s | not measured (no files) |
| Catalog on the restored copy, then read the first book | 0.44 s + 0.04 s | — |
| **Clean recovery to the first book read** | **8.6 s** | — |
| Storage: workspace / export / index | 38.3 MB / 17.4 MB / 4.0 MB | 950 MB / 180 MB / 49 MB |

Wall time well above CPU time (release, export and restore with files) is the cost of durable
writes: every object is written to a temporary file, synced and renamed, then re-read.

## Targets from the specification

| Target | Result |
| --- | --- |
| Warm local title/author search p95 below 200 ms | met: 10.1 ms (1,000) and 38.0 ms (100,000) under the workload above |
| First local book within 15 minutes of starting a clean recovery | met for the 1,000-record copy: 8.6 s (11 MB of objects; not a physical restoration) |
| Rebuilt metadata catalog within four hours for the 100,000 pilot | met: 3.7 s to rebuild the search index from a verified release (the 100,000 records had no files) |

## Fixes these runs found

| Problem | Before | After |
| --- | --- | --- |
| `release create` at 100,000 records: each edition's rights and files found by scanning the whole catalog; relations trimmed with a loop over editions inside a loop over records; two separate commits per item | without any fix: still running after more than 8 minutes (2.0 GB resident), stopped; with indexed lookups only: 623.8 s (274.6 s CPU) | all three fixed: 13.2 s (9.5 s CPU); 1,000 records with files: 13.2 s → 5.5 s |
| Search evaluated the display permission of every edition on each request to hide what is restricted now | warm p50 212 ms, p95 234 ms, p99 248 ms (100,000, quiet machine, same export) | p50 26 ms, p95 51 ms, p99 69 ms on the same export; 38 ms p95 in the full run |
| Search built hits and explanations for every candidate (up to 5,000), not only the page | included above | included above |

## Release memory

`release create` held every record of a release three times besides the segment bytes: the
items read from the workspace, the records built from them, and the catalog built from those.
Items are now read one at a time and their records moved, not copied, into the catalog from which
the segments are written. Measured on copies of one approved 100,000-record workspace (the
dataset above, the same machine, 2026-12-25) with
`python scripts/bench/release_memory.py prepare|measure`:

| Build | Peak memory | CPU | Release digest |
| --- | --- | --- | --- |
| before | 2,299 MB and 2,301 MB | 28.6 s and 18.2 s | `10e96b14…` |
| after | 878 MB, 877 MB and 878 MB | 27.9 s, 14.4 s and 24.0 s | `10e96b14…`: the same bytes |

The CPU times vary with the other work on the machine. A release still holds its catalog and its
segment bytes; writing segments as they are made would lower the peak further.

Earlier runs had already found a quadratic import (every new edition compared with every stored
one) and per-item lookups that parsed the whole collection; both were fixed before these runs
(CHANGELOG, "Scale fixes").

## What these numbers do not show

* **Memory at scale:** `release create` holds one copy of the release's records and its segments
  (880 MB peak at 100,000 metadata records, from 2.3 GB) and the node holds the catalog of each served release
  (664 MB at 100,000). Small devices need smaller collections until releases are written as a
  stream.
* **Files at scale:** 100,000 records were measured without files; transfer and verification of
  large objects were measured only at 11 MB. Restoring hundreds of gigabytes is bounded by the
  disks and links involved (`4eve capacity` estimates it), not by these numbers.
* **Concurrency:** one search client; no load from several readers or from federation.
* **Hardware:** one x86-64 machine through WSL2; no ARM64 hardware.
* **Bulk approval:** 3 ms per decision is dominated by one durable transaction per decision, by
  design (an item, its decision, its custody record and the audit event commit together).
