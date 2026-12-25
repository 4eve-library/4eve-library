# ADR-0016: Archival adapters around the bundle, validated by independent tools

Status: accepted (2026-12-24)

**Context.** The specification asks for OCFL as a versioned repository profile, BagIt as an
interchange adapter and PREMIS concepts for preservation events, "with explicit mappings and
validation against independent tools before claiming compliance", while keeping the minimal
recovery path understandable without those tools (FMT-05). Repositories, transfer workflows
and digital preservation systems speak these standards; 4eve's own format is a directory of
signed releases and content-addressed objects that any verifier can check with only a trust
reference.

**Decision.**

1. The 4eve bundle stays canonical. Adapters wrap a bundle that verified in full; they never
   replace it, and nothing in recovery, restore or sync depends on them. Reading back an OCFL
   version or a bag payload yields a bundle that is verified the usual way.
2. **BagIt** (RFC 8493, version 1.0) is the transfer wrapper: the bundle is the payload, with
   SHA-256 and SHA-512 payload and tag manifests and a PREMIS record as a tag file. Importing
   a bag validates the whole bag before anything is staged and checks each file again as it
   is staged; only provenance fields that are not contact details are recorded.
3. **OCFL 1.1** is the custody repository profile: one object per collection, one version per
   deposited release, SHA-512 inventories with a SHA-256 fixity block, the community layout
   extension 0003 (supported by more independent tools than 0004 when this was written), and
   writes staged outside the storage root. Because OCFL keeps every version, an OCFL root is a
   custody copy and must not be published as is (withdrawn items remain in earlier versions).
4. **PREMIS 3.0** records only what a verified bundle proves (objects and fixity, the release,
   withdrawals, this verification), with event types from the Library of Congress vocabulary.
   Workspace history and anything private stay out.
5. Compliance is shown by others' validators: `tools/interop/check.py` runs bagit-python,
   ocfl-py and the official PREMIS 3.0 schema (pinned by SHA-256) against packages made from a
   demo library with two releases, reads an OCFL object back with ocfl-py, and imports a bag
   produced by bagit-python. `scripts/verify.mjs` runs it when the validators are installed and
   says so when they are not.

**Consequences.** Archival systems can ingest and audit 4eve collections without knowing the
4eve format, and 4eve accepts bags from them with fixity checked end to end. Two new error codes
(`BAG_INVALID`, `OCFL_INVALID`). Validator gaps are recorded rather than hidden: ocfl-py 2.1.0
does not run on Windows paths, so its checks run on Linux. Serialized bags, BagIt profiles, METS
and PREMIS rights entities are not produced; they can be added behind the same rule (verified
bundle in, independent validation out).
