# Archival adapters: BagIt, OCFL and PREMIS (version 1)

Status: implemented (`4eve package`, BagIt import). Normative for what 4eve writes and reads.

The 4eve bundle (INTERCHANGE.md) stays the canonical, independently verifiable form: it is
what restorers, verifiers and followers read, and the minimal recovery path needs none of the
standards below. These adapters let repositories and tools that speak the standards hold,
transfer and describe 4eve material. Every package is made only from a bundle that verified
in full against a separately supplied trust reference (`OUTCOME: VALID`); an incomplete,
partial or altered bundle is refused with its verification error.

Compliance is judged by independent software, not by this implementation:
`tools/interop/check.py` validates what 4eve writes with bagit-python (Library of Congress),
ocfl-py and the PREMIS 3.0 XML Schema published by the Library of Congress (pinned by
SHA-256), reads an OCFL object back with ocfl-py and verifies the result with 4eve, and imports
a bag made by bagit-python (results in docs/STATUS.md).

## 1. BagIt 1.0 (RFC 8493): transfer

```
4eve package bagit <bundle> --trust <reference> --output <new directory>
4eve import <bag> --collection <name> --stage --as <identity>      # a bag whose payload is an import folder
```

**Writing.** The payload (`data/`) is the bundle exactly as verified, without the node-local
`local/` directory. Tag files: `bagit.txt` (BagIt-Version 1.0, UTF-8), `manifest-sha256.txt`
and `manifest-sha512.txt` (every payload file), `bag-info.txt`, `metadata/premis.xml` (§3,
with a `packing` event), `tagmanifest-sha256.txt` and `tagmanifest-sha512.txt` (every tag file).
`bag-info.txt` carries `External-Identifier` (collection id), `External-Description`,
`4Eve-Collection`, `4Eve-Release` (`<sequence> sha256:<release.json digest>`), `Bagging-Date`,
`Bag-Software-Agent` and `Payload-Oxum`. Manifest paths percent-encode only CR, LF and `%`
(§2.1.3). Every payload file is copied, flushed and read back before it is listed; the bag is
built in a staging directory and renamed into place; an existing destination is refused.

**Reading a bag of 4eve material.** `data/` is a bundle: verify and restore it like any copy
(`4eve verify <bag>/data --trust ...`, `4eve restore --source <bag>/data ...`). The bundle's
own signatures, not the bag manifests, establish authenticity; the manifests protect the
transfer.

**Importing a bag.** When the import directory holds `bagit.txt`, `4eve import` first
validates the whole bag: version 1.0 or 0.97, UTF-8 tag files, no `fetch.txt`, at least one
SHA-256 or SHA-512 payload manifest (others are reported as not checked), every file under
`data/` listed in every such manifest and nothing else, every digest, `Payload-Oxum`, and
every tag manifest entry. Only then is `data/` imported as an ordinary import folder (its
`4eve-import.json` describes works, editions, files and claimed rights), and each file must
still have the validated SHA-256 when it is staged. Recorded provenance adds how the material
arrived: BagIt version, `External-Identifier`, `Source-Organization`, `Bagging-Date` and the
manifests checked. Contact fields (`Contact-Name`, `Contact-Email`, `Contact-Phone`,
`Organization-Address`) are never copied, because edition provenance is published. Errors:
`BAG_INVALID` (exit 12) for structure, `OBJECT_DIGEST_MISMATCH` (exit 3) for altered bytes;
nothing is staged in either case. Imported items wait for rights review like any import.

## 2. OCFL 1.1: versioned repository profile

```
4eve package ocfl <bundle> --trust <reference> --storage-root <dir> [--object-id <id>]
4eve package checkout --storage-root <dir> --object-id <id> [--object-version vN] --output <new directory>
```

* **Storage root.** Created when absent: `0=ocfl_1.1`, `ocfl_layout.json` and
  `extensions/0003-hash-and-id-n-tuple-storage-layout/config.json` (SHA-256 of the object id,
  three 3-character tuples, then the id with every character other than ASCII letters, digits,
  `-` and `_` percent-encoded). An existing root must declare OCFL 1.1 and that layout.
* **Object.** One per collection; default id `urn:4eve:collection:<collection id>`.
  `0=ocfl_object_1.1`, `inventory.json` with `digestAlgorithm: sha512`, content directory
  `content`, and a `fixity` block with the SHA-256 of every content file (the digests 4eve
  objects are named by). Each inventory has its `inventory.json.sha512` sidecar.
* **Versions follow releases.** Each deposit adds one version whose logical state is the
  verified bundle without `local/`; its message names the release and its manifest digest.
  Content already in the object is not stored again; depositing a bundle whose state equals the
  head version writes nothing (`unchanged`). A new version is staged outside the storage root,
  renamed into the object, and then the root inventory is replaced (atomically, file by file).
* **Reading.** `checkout` writes a version's logical state to a new directory, checking every
  file against the inventory's SHA-512; the result is a bundle to verify with a reference.
  Any OCFL reader can do the same (the interoperability check uses ocfl-py).
* **Custody, not distribution.** OCFL keeps every version. Content of an item withdrawn in a
  later release stays in earlier versions, so an OCFL storage root is a custody copy like the
  workspace vault: never publish it as is. Export or check out the head version to distribute.
  Purging content from an OCFL object is outside the OCFL specification and not offered.

## 3. PREMIS 3.0: preservation description

```
4eve package premis <bundle> --trust <reference> --output <new file.xml>
```

A `premis:premis` document (version 3.0, namespace `http://www.loc.gov/premis/v3`) describing
what the verified bundle establishes:

| PREMIS entity | From |
| --- | --- |
| `object` `intellectualEntity`, identifier type `4eve-collection` | the collection id and title |
| `object` `file`, identifier type `4eve-release-manifest` | `releases/<n>/release.json`: SHA-256, size, format `application/json` version `4eve.release/1` |
| `object` `file`, identifier type `sha256` | every included object: SHA-256 fixity, size, media type and format version, original name (artifact label) |
| `event` `information package creation` | the release: its creation time, counts, manifest digest; curators' keys as `authorizer` |
| `event` `deaccession` | each withdrawal in force: target, since which release, reason code |
| `event` `digital signature validation` | this verification against the trust reference (`validator`: the 4eve software) |
| `event` `fixity check` | the full read of every object in this verification |
| `event` `packing` | (bags only) the wrapping into a bag |
| `agent` | the 4eve software (`software`) and each curator key (`person`, with role) |

Event types use the Library of Congress preservation vocabulary
(`http://id.loc.gov/vocabulary/preservation/eventType`). Only facts the bundle proves are
recorded: no reader data, private evidence, custody locations or workspace history. A record
of the workspace's own event log (ingestion, review, repairs) is not exported; use
`4eve events` for that.

## 4. What is not claimed

* The OCFL storage root is validated by ocfl-py on Linux; ocfl-py 2.1.0 cannot walk Windows
  paths, so on Windows those checks are reported as not run (the 4eve side is tested on both).
* BagIt profiles (BagIt-Profile-Identifier) and serialized (zip/tar) bags are not produced.
* METS wrappers and PREMIS rights entities are not produced; rights are in the bundle's
  rights records, which PREMIS consumers should read from the payload.
