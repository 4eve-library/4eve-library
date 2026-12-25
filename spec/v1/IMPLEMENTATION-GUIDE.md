# Writing an independent implementation

This guide is for someone who has only the specification, the test vectors and a bundle.
The repository's own independent implementation, `tools/recovery/four_eve_recovery.py`
(about 1,600 lines of Python, standard library plus PyCA `cryptography` for Ed25519), was
written against these documents and is a worked example: it verifies, reads, restores from
several copies (INTERCHANGE §9) and extracts verified files with a plain catalog.

## Minimal verifier in seven steps

1. **Strict JSON.** Wrap your JSON parser so duplicate keys, fractional numbers, integers
   beyond ±(2^53−1), NaN/Infinity, a BOM, U+0000, unpaired surrogates, non-ASCII keys and
   excessive depth are rejected (INTERCHANGE §3). Python: `json.loads` with
   `object_pairs_hook`, `parse_float`, `parse_int` and `parse_constant`, then a walk.
2. **Format negotiation.** Read `format.json`; refuse versions or required features you do
   not implement.
3. **Find releases.** List `releases/<n>` with canonical decimal names.
4. **Authenticate.** For each manifest compute SHA-256 of the exact bytes. Accept it if a
   pinned digest in the trust reference matches, or if enough trusted keys signed
   `"4eve/release-signature/v1\n" + bytes` (TRUST §4). Never trust keys from the bundle.
5. **Load the closure.** For the highest sequence, check each segment's size and digest,
   then parse its NDJSON lines into records.
6. **Check objects.** For every artifact with `included: true`, check
   `objects/sha256/<aa>/<sha256>` by size, then by full SHA-256. Report anything else found
   under `objects/` as unreferenced.
7. **Decide the outcome** exactly as INTERCHANGE §7 says, so that exit codes agree.

## Conformance

Run your verifier over each directory in `spec/test-vectors/v1`: `bundle/` with
`trust.json` must produce `expected.json.outcome`, and when `expected.json.code` is not
empty that code must be among your error codes. The reference implementations are checked
against each other by `cargo test -p four_eve_cli --test conformance`, which also proves the
vectors are byte-for-byte reproducible.

## Reading

A minimal reader lists `edition` records, picks an included `artifact` (prefer
`text/plain`), checks its digest, and shows it with the rights `statement` and
`attribution`. Mark OCR text (`text_access: ocr-uncertain`) as uncertain and never present a
scan (`image-only`) as accessible text.

## Restore agreement

`cargo test -p four_eve_cli --test conformance` also restores every vector with both
implementations (`--salvage`, the vector's bundle as the only source) and requires the same
exit code and, when a copy is published, the same bytes apart from `format.json`'s
`generator`. A third implementation can join the comparison the same way.
