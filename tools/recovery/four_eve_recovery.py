#!/usr/bin/env python3
"""4Eve Library independent recovery tool (format version 1).

A separately written verifier and minimal offline reader. It does not use the
4eve Rust core or any database. Inventory and fixity checks use only the Python
standard library; Ed25519 signature checks use the documented `cryptography`
package when it is installed (otherwise authenticity is reported as NOT CHECKED
and verification fails closed).

Usage:
  python four_eve_recovery.py verify BUNDLE --trust TRUST.json [--json]
  python four_eve_recovery.py list BUNDLE [--trust TRUST.json]
  python four_eve_recovery.py read BUNDLE EDITION-ID-OR-TITLE [--trust TRUST.json]
  python four_eve_recovery.py html BUNDLE --output DIR [--trust TRUST.json]
  python four_eve_recovery.py fingerprint TRUST.json
  python four_eve_recovery.py vectors VECTORS-DIR
  python four_eve_recovery.py restore --source COPY-A [--source COPY-B ...] --trust TRUST.json --output NEW-DIR [--salvage] [--json]
  python four_eve_recovery.py extract BUNDLE --trust TRUST.json --output NEW-DIR [--json]

Exit codes: 0 valid, 2 usage, 3 verification failed, 4 incomplete or partial,
6 conflict, 7 insufficient space, 8 destination exists, 9 unsupported format or
feature, 11 not found.
"""

import argparse
import csv
import shutil
import time
import datetime
import hashlib
import html
import json
import os
import re
import sys
import unicodedata

VERSION = "4eve-recovery-py 1.0.0"
MAX_SAFE = 2 ** 53 - 1
DOC = {"bytes": 16 * 1024 * 1024, "depth": 32, "string": 1024 * 1024, "entries": 1000000}
REC = {"bytes": 1024 * 1024, "depth": 16, "string": 256 * 1024, "entries": 10000}
CONTEXT = b"4eve/release-signature/v1"
DELEGATION_CONTEXT = b"4eve/delegation-signature/v1"
FEATURES = {"sha256", "ed25519-detached-v1", "ndjson-records-v1"}
LAYOUT = {"README.txt", "format.json", "collection.json", "releases", "objects", "events", "policies",
          "licenses", "recovery", "local", "salvage"}
MISSING = {"OBJECT_MISSING", "SEGMENT_MISSING", "FILE_MISSING"}
UNSUPPORTED = {"FORMAT_UNSUPPORTED_VERSION", "FORMAT_UNSUPPORTED_FEATURE", "SCHEMA_UNSUPPORTED_VERSION",
               "RECORD_UNSUPPORTED_CRITICAL"}
CONFLICT = {"SIGNATURE_CONFLICT", "RELEASE_CONFLICT"}
RESERVED = {"con", "prn", "aux", "nul"} | {"com%d" % i for i in range(1, 10)} | {"lpt%d" % i for i in range(1, 10)}
ID_RE = re.compile(r"^[a-z]{2,8}_[a-z2-7]{26}$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
TS_RE = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")
LANG_RE = re.compile(r"^[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*$")

try:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
    from cryptography.exceptions import InvalidSignature
    HAVE_CRYPTO = True
except Exception:  # pragma: no cover - depends on the environment
    HAVE_CRYPTO = False


class Fail(Exception):
    def __init__(self, code, message=""):
        super().__init__("%s: %s" % (code, message))
        self.code = code
        self.message = message


def strict_json(data, limits):
    if len(data) > limits["bytes"]:
        raise Fail("JSON_TOO_LARGE", "document too large")
    if data.startswith(b"\xef\xbb\xbf"):
        raise Fail("JSON_BOM", "byte order mark")
    try:
        text = data.decode("utf-8", errors="strict")
    except UnicodeDecodeError:
        raise Fail("JSON_INVALID_UTF8", "invalid UTF-8")

    def pairs(items):
        obj = {}
        if len(items) > limits["entries"]:
            raise Fail("JSON_TOO_LARGE", "too many entries")
        for key, value in items:
            if not key or any(not (0x20 <= ord(c) <= 0x7E) for c in key):
                raise Fail("JSON_KEY_INVALID", "key must be printable ASCII")
            if key in obj:
                raise Fail("JSON_DUPLICATE_KEY", "duplicate key %r" % key)
            obj[key] = value
        return obj

    def no_float(_):
        raise Fail("JSON_FLOAT_NOT_ALLOWED", "fractional number")

    def no_const(_):
        raise Fail("JSON_INVALID", "NaN or Infinity")

    def as_int(s):
        v = int(s)
        if abs(v) > MAX_SAFE:
            raise Fail("JSON_INTEGER_OUT_OF_RANGE", s)
        return v

    try:
        value = json.loads(text, object_pairs_hook=pairs, parse_float=no_float, parse_constant=no_const, parse_int=as_int)
    except Fail:
        raise
    except RecursionError:
        raise Fail("JSON_TOO_DEEP", "nesting too deep")
    except ValueError as exc:
        raise Fail("JSON_INVALID", str(exc))

    def walk(v, depth):
        if isinstance(v, (dict, list)):
            depth += 1
            if depth > limits["depth"]:
                raise Fail("JSON_TOO_DEEP", "nesting too deep")
            if isinstance(v, list) and len(v) > limits["entries"]:
                raise Fail("JSON_TOO_LARGE", "too many entries")
            for child in (v.values() if isinstance(v, dict) else v):
                walk(child, depth)
        elif isinstance(v, str):
            if len(v.encode("utf-8", errors="surrogatepass")) > limits["string"]:
                raise Fail("JSON_TOO_LARGE", "string too long")
            if "\x00" in v:
                raise Fail("JSON_STRING_INVALID", "U+0000")
            if any(0xD800 <= ord(c) <= 0xDFFF for c in v):
                raise Fail("JSON_INVALID", "lone surrogate")

    walk(value, 0)
    return value


def ndjson(data):
    if not data:
        return []
    if not data.endswith(b"\n"):
        raise Fail("SCHEMA_INVALID", "NDJSON must end with a line feed")
    out = []
    for i, line in enumerate(data[:-1].split(b"\n")):
        if not line or line.endswith(b"\r"):
            raise Fail("SCHEMA_INVALID", "line %d is empty or uses CRLF" % (i + 1))
        v = strict_json(line, REC)
        if not isinstance(v, dict):
            raise Fail("SCHEMA_INVALID", "line %d is not an object" % (i + 1))
        out.append(v)
    return out


def sha256_file(path):
    h = hashlib.sha256()
    n = 0
    with open(path, "rb") as f:
        while True:
            chunk = f.read(1 << 20)
            if not chunk:
                break
            h.update(chunk)
            n += len(chunk)
    return h.hexdigest(), n


def check_file(path, digest, size):
    """Return 'valid', 'missing', 'size_mismatch', 'digest_mismatch' or 'unreadable'."""
    try:
        if os.path.islink(path) or not os.path.exists(path):
            return "missing" if not os.path.lexists(path) else "unreadable"
        if not os.path.isfile(path):
            return "unreadable"
        if os.path.getsize(path) != size:
            return "size_mismatch"
        d, n = sha256_file(path)
    except OSError:
        return "unreadable"
    if n != size:
        return "size_mismatch"
    return "valid" if d == digest else "digest_mismatch"


def rel_path(text):
    """Validate a portable relative path; return a failure code or None."""
    if not isinstance(text, str) or not text or len(text.encode("utf-8")) > 512:
        return "PATH_INVALID"
    if text.startswith("/") or "\\" in text or ":" in text:
        return "PATH_TRAVERSAL"
    for c in text.split("/"):
        if c == "..":
            return "PATH_TRAVERSAL"
        if c in ("", "."):
            return "PATH_INVALID"
        if len(c.encode("utf-8")) > 200 or any(unicodedata.category(ch) == "Cc" or ch in '<>"|?*' for ch in c):
            return "PATH_INVALID"
        if c.endswith(".") or c.endswith(" ") or c.startswith(" ") or c.split(".")[0].lower() in RESERVED:
            return "PATH_INVALID"
    if unicodedata.normalize("NFC", text) != text:
        return "PATH_NONCANONICAL"
    return None


def collision_key(text):
    return unicodedata.normalize("NFC", unicodedata.normalize("NFC", text).casefold())


def schema_check(actual, expected):
    if actual == expected:
        return None
    fam = lambda s: s.split("/")[0] if isinstance(s, str) and "/" in s else None
    if fam(actual) is not None and fam(actual) == fam(expected):
        return "SCHEMA_UNSUPPORTED_VERSION"
    return "SCHEMA_INVALID"


def ts(value):
    """A UTC timestamp YYYY-MM-DDTHH:MM:SSZ naming a real instant (as the reference parser)."""
    if not isinstance(value, str) or not TS_RE.match(value):
        raise Fail("SCHEMA_INVALID", "bad timestamp %r" % (value,))
    try:
        datetime.datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ")
    except ValueError:
        raise Fail("SCHEMA_INVALID", "bad timestamp %r" % (value,))
    if int(value[17:19]) > 59:
        raise Fail("SCHEMA_INVALID", "bad timestamp %r" % (value,))
    return value


def require(obj, key, kind, optional=False):
    if key not in obj or obj[key] is None:
        if optional:
            return None
        raise Fail("SCHEMA_INVALID", "missing field %s" % key)
    v = obj[key]
    ok = {"str": isinstance(v, str), "int": isinstance(v, int) and not isinstance(v, bool) and v >= 0,
          "bool": isinstance(v, bool), "list": isinstance(v, list), "dict": isinstance(v, dict)}[kind]
    if not ok:
        raise Fail("SCHEMA_INVALID", "field %s has the wrong type" % key)
    return v


def check_id(v):
    if not isinstance(v, str) or not ID_RE.match(v):
        raise Fail("SCHEMA_INVALID", "invalid identifier %r" % (v,))


def check_lang(v):
    if v is not None and (not isinstance(v, str) or not LANG_RE.match(v) or len(v) > 35):
        raise Fail("SCHEMA_INVALID", "invalid language tag %r" % (v,))


def check_record(rec):
    t = rec.get("type")
    if not isinstance(t, str):
        raise Fail("SCHEMA_INVALID", "record without type")
    if t == "work":
        check_id(rec.get("id"))
        titles = require(rec, "titles", "list")
        if not titles:
            raise Fail("SCHEMA_INVALID", "work without title")
        for title in titles:
            require(title, "value", "str")
            check_lang(title.get("lang"))
        check_lang(rec.get("original_language"))
    elif t == "edition":
        check_id(rec.get("id"))
        check_id(rec.get("work_id"))
        if not require(rec, "title", "str").strip():
            raise Fail("SCHEMA_INVALID", "empty title")
        check_lang(require(rec, "language", "str"))
        date = require(rec, "date", "dict")
        prec, val = date.get("precision"), date.get("value")
        pattern = {"year": r"^\d{4}$", "month": r"^\d{4}-\d{2}$", "day": r"^\d{4}-\d{2}-\d{2}$"}
        if prec == "unknown":
            if val is not None:
                raise Fail("SCHEMA_INVALID", "unknown date with a value")
        elif prec not in pattern or not isinstance(val, str) or not re.match(pattern[prec], val):
            raise Fail("SCHEMA_INVALID", "invalid date")
    elif t == "artifact":
        check_id(rec.get("id"))
        check_id(rec.get("edition_id"))
        if not HEX64.match(require(rec, "sha256", "str")):
            raise Fail("SCHEMA_INVALID", "invalid digest")
        require(rec, "bytes", "int")
        require(rec, "role", "str")
        require(rec, "included", "bool")
        if "/" not in require(rec, "media_type", "str"):
            raise Fail("SCHEMA_INVALID", "invalid media type")
    elif t == "rights":
        check_id(rec.get("id"))
        check_id(rec.get("target"))
        require(rec, "basis", "str")
        require(rec, "statement", "str")
        require(rec, "policy_version", "str")
        require(require(rec, "review", "dict"), "status", "str")
        for g in rec.get("grants", []):
            require(g, "actions", "list")
            require(g, "audience", "str")
            for k in ("valid_from", "valid_until"):
                if g.get(k) is not None:
                    ts(g[k])
    elif rec.get("critical") is True:
        raise Fail("RECORD_UNSUPPORTED_CRITICAL", "critical record type %r" % t)
    return t


class Report:
    def __init__(self, bundle):
        self.bundle = bundle
        self.findings = []
        self.missing = []
        self.corrupt = []
        self.collection_id = None
        self.collection_title = None
        self.active = None
        self.auth_method = None
        self.delegation = None
        self.counts = dict(objects_expected=0, objects_valid=0, objects_missing=0, objects_corrupt=0, bytes_verified=0)
        self.catalog = None
        self.outcome = "invalid"

    def add(self, severity, code, subject, message=""):
        self.findings.append({"severity": severity, "code": code, "subject": subject, "message": message})

    def errors(self):
        return [f for f in self.findings if f["severity"] == "error"]

    def decide(self, authenticated):
        errs = self.errors()
        if not authenticated or any(f["code"] not in MISSING for f in errs):
            self.outcome = "invalid"
        elif any(f["code"] == "BUNDLE_PARTIAL" for f in self.findings):
            self.outcome = "partial"
        else:
            self.outcome = "incomplete" if errs else "valid"

    def exit_code(self):
        if self.outcome == "valid":
            return 0
        if self.outcome in ("incomplete", "partial"):
            return 4
        codes = {f["code"] for f in self.errors()}
        if codes & UNSUPPORTED:
            return 9
        if codes & CONFLICT:
            return 6
        return 3

    def to_json(self):
        return {"schema": "4eve.verification-report/1", "outcome": self.outcome, "bundle": self.bundle,
                "collection_id": self.collection_id, "collection_title": self.collection_title,
                "active_release": self.active, "authentication": self.auth_method, "delegation": self.delegation, "counts": self.counts,
                "missing": self.missing, "corrupt": self.corrupt, "findings": self.findings, "verifier": VERSION}


def load_trust(path):
    if os.path.isdir(path):
        path = os.path.join(path, "trust.json")
    with open(path, "rb") as f:
        doc = strict_json(f.read(), DOC)
    if schema_check(doc.get("schema"), "4eve.trust/1"):
        raise Fail("TRUST_INVALID", "not a 4eve.trust/1 document")
    for anchor in require(doc, "anchors", "list"):
        if not isinstance(anchor.get("threshold"), int) or anchor["threshold"] < 1:
            raise Fail("TRUST_INVALID", "threshold must be at least 1")
        for key in anchor.get("keys", []):
            pk = key.get("public_key", "")
            if not HEX64.match(pk) or key.get("key_id") != "ed25519:" + hashlib.sha256(bytes.fromhex(pk)).hexdigest()[:32]:
                raise Fail("TRUST_INVALID", "key_id does not match public key")
    return doc


def counts_toward_threshold(key):
    """Custodian keys count; an empty role list means 'release'. A key listed only as a
    delegate never counts (it is present so that it can be revoked)."""
    roles = key.get("roles") or []
    return not roles or "release" in roles


def ed25519_ok(public_hex, signature_hex, context, data):
    try:
        Ed25519PublicKey.from_public_bytes(bytes.fromhex(public_hex)).verify(
            bytes.fromhex(signature_hex), context + b"\n" + data)
        return True
    except (InvalidSignature, ValueError, TypeError):
        return False


def eval_signatures(anchor, context, signed_path, data, at, files, mismatch_is_error):
    """Evaluate detached signatures over data (TRUST.md section 4). Returns counted custodian
    keys, digests seen per key, parsed signatures, untrusted files and findings."""
    digest = hashlib.sha256(data).hexdigest()
    keys = {k["public_key"]: k for k in anchor.get("keys", [])}
    out = {"signers": set(), "digests": {}, "parsed": [], "untrusted": [], "findings": []}
    for name, raw in files:
        try:
            sig = strict_json(raw, DOC)
            if schema_check(sig.get("schema"), "4eve.signature/1"):
                raise Fail("SCHEMA_INVALID", "not a signature")
            if sig.get("algorithm") != "ed25519" or sig.get("context") != context.decode():
                raise Fail("SIGNATURE_INVALID", "algorithm or context")
        except Fail as exc:
            out["findings"].append(("warning", exc.code, name, "unreadable signature file"))
            continue
        pk = sig.get("public_key")
        key = keys.get(pk)
        out["digests"].setdefault(pk, set()).add(sig.get("signed_sha256"))
        out["parsed"].append((name, sig))
        if sig.get("signed_path") != signed_path or sig.get("signed_sha256") != digest:
            sev = "error" if key and mismatch_is_error else "warning"
            out["findings"].append((sev, "SIGNATURE_DIGEST_MISMATCH", name, "signature covers a different document"))
            continue
        if not key:
            out["untrusted"].append(name)
            continue
        if not HAVE_CRYPTO:
            out["findings"].append(("error", "SIGNATURE_INVALID", name, "NOT CHECKED: install the 'cryptography' package"))
            continue
        if not ed25519_ok(key["public_key"], sig.get("signature", ""), context, data):
            out["findings"].append(("error", "SIGNATURE_INVALID", name, "signature does not verify"))
            continue
        if not counts_toward_threshold(key):
            out["untrusted"].append(name)
            continue
        if key.get("revoked_at"):
            out["findings"].append(("warning", "SIGNATURE_KEY_REVOKED", name, "key revoked"))
            continue
        if (key.get("valid_from") and at < key["valid_from"]) or (key.get("valid_until") and at > key["valid_until"]):
            out["findings"].append(("warning", "SIGNATURE_KEY_EXPIRED", name, "outside key validity"))
            continue
        out["signers"].add(key["public_key"])
    return out


def succession_key(link):
    if not isinstance(link, dict):
        return None
    rel = link.get("release") if isinstance(link.get("release"), dict) else {}
    return (link.get("collection_id"), rel.get("sequence"), rel.get("sha256"), link.get("statement"))


def check_delegation(anchor, path, document, sigs, release):
    """Check a delegation (TRUST.md section 6.4). Returns (doc or None, findings); the document
    is returned only when it authenticates and the release lies within its period and scope."""
    findings = []
    try:
        doc = strict_json(document, DOC)
        code = schema_check(doc.get("schema"), "4eve.delegation/1")
        if code:
            raise Fail(code, "delegation schema")
        for field in ("collection_id", "scope", "valid_from", "valid_until", "created"):
            require(doc, field, "str")
        for field in ("valid_from", "valid_until", "created"):
            ts(doc[field])
        require(doc, "after_sequence", "int")
        audiences = require(doc, "audiences", "list")
        if not all(isinstance(a, str) for a in audiences):
            raise Fail("DELEGATION_INVALID", "audiences must be strings")
        delegate = require(doc, "delegate", "dict")
        dpk = require(delegate, "public_key", "str")
        require(delegate, "key_id", "str")
        require(delegate, "name", "str", optional=True)
        link = doc.get("successor_of")
        if link is not None:
            rel_ref = require(link, "release", "dict") if isinstance(link, dict) else None
            if rel_ref is None or not isinstance(link.get("collection_id"), str) or not isinstance(link.get("statement"), str):
                raise Fail("DELEGATION_INVALID", "malformed successor_of")
            require(rel_ref, "sequence", "int")
            if not HEX64.match(require(rel_ref, "sha256", "str")):
                raise Fail("DELEGATION_INVALID", "malformed successor_of digest")
    except Fail as exc:
        code = exc.code if exc.code == "SCHEMA_UNSUPPORTED_VERSION" else "DELEGATION_INVALID"
        return None, [("error", code, path, "unreadable delegation: " + exc.message)], 0
    if doc["collection_id"] != anchor["collection_id"]:
        findings.append(("error", "DELEGATION_INVALID", path, "delegation is for another collection"))
    if doc["scope"] != "routine-release":
        findings.append(("error", "DELEGATION_INVALID", path, "unknown delegation scope %r" % doc["scope"]))
    key_ok = bool(HEX64.match(dpk)) and delegate["key_id"] == "ed25519:" + hashlib.sha256(bytes.fromhex(dpk)).hexdigest()[:32]
    if key_ok and HAVE_CRYPTO:
        try:
            Ed25519PublicKey.from_public_bytes(bytes.fromhex(dpk))
        except ValueError:
            key_ok = False
    if not key_ok:
        findings.append(("error", "DELEGATION_INVALID", path, "delegate key_id does not match its public key"))
    if doc["valid_until"] < doc["valid_from"] or not audiences:
        findings.append(("error", "DELEGATION_INVALID", path, "empty validity period or no audience"))
    ev = eval_signatures(anchor, DELEGATION_CONTEXT, "delegation.json", document, doc["created"], sigs, False)
    findings.extend(ev["findings"])
    for name in ev["untrusted"]:
        findings.append(("warning", "SIGNATURE_UNTRUSTED_KEY", name, "not a custodian key of the trust reference"))
    if len(ev["signers"]) < anchor["threshold"]:
        findings.append(("error", "DELEGATION_INVALID", path, "%d of %d required custodian signatures over the delegation"
                         % (len(ev["signers"]), anchor["threshold"])))
    if any(k.get("public_key") == dpk and k.get("revoked_at") for k in anchor.get("keys", [])):
        findings.append(("error", "DELEGATION_REVOKED", path, "delegate key revoked in the trust reference"))
    if release is not None:
        if release["audience"] not in audiences:
            findings.append(("error", "DELEGATION_SCOPE_EXCEEDED", path, "audience outside the delegation"))
        if release["sequence"] <= doc["after_sequence"]:
            findings.append(("error", "DELEGATION_SCOPE_EXCEEDED", path, "release is not after the delegation's first sequence"))
        if succession_key(release.get("successor_of")) != succession_key(doc.get("successor_of")):
            findings.append(("error", "DELEGATION_SCOPE_EXCEEDED", path, "succession link differs from the delegation's"))
        if release["created"] < doc["valid_from"] or release["created"] > doc["valid_until"]:
            findings.append(("error", "DELEGATION_EXPIRED", path, "release created outside the delegation period"))
    blocking = any(f[0] == "error" for f in findings)
    return (None if blocking else doc), findings, len(ev["signers"])


def authenticate(anchor, manifest_path, manifest, release, signatures, report, active=True, delegations=()):
    """Return True if the manifest is authenticated. Adds findings to report.

    The rollback floor (min_sequence) applies to the active release only; earlier releases
    kept as history must still authenticate by signature. A delegate's signature counts only
    through a delegation that the anchor's custodians signed (TRUST.md section 6.4)."""
    digest = hashlib.sha256(manifest).hexdigest()
    blocking = False
    if release["collection"]["id"] != anchor["collection_id"]:
        report.add("error", "TRUST_NO_ANCHOR", manifest_path, "different collection")
        blocking = True
    if active and anchor.get("min_sequence") is not None and release["sequence"] < anchor["min_sequence"]:
        report.add("error", "RELEASE_ROLLBACK", manifest_path, "below trusted minimum")
        blocking = True
    pin_ok = False
    pin = anchor.get("pinned_release")
    if pin and pin.get("sequence") == release["sequence"]:
        if pin.get("sha256") == digest:
            pin_ok = True
        else:
            report.add("error", "TRUST_PINNED_DIGEST_MISMATCH", manifest_path, "manifest differs from the trusted reference")
            blocking = True
    ev = eval_signatures(anchor, CONTEXT, manifest_path, manifest, release["created"], signatures, True)
    findings = list(ev["findings"])
    untrusted = list(ev["untrusted"])
    conflicted = {k["public_key"] for k in anchor.get("keys", []) if len(ev["digests"].get(k["public_key"], ())) > 1}
    sig_ok = len(ev["signers"]) >= anchor["threshold"]
    delegated = False
    if not sig_ok:
        rejected = []
        for dpath, document, dsigs in delegations:
            doc, dfind, dcount = check_delegation(anchor, dpath, document, dsigs, release)
            if doc is not None:
                dpk = doc["delegate"]["public_key"]
                signed = next((name for name, sig in ev["parsed"]
                               if sig.get("public_key") == dpk and sig.get("signed_path") == manifest_path
                               and sig.get("signed_sha256") == digest and HAVE_CRYPTO
                               and ed25519_ok(dpk, sig.get("signature", ""), CONTEXT, manifest)), None)
                if signed is not None:
                    untrusted = [n for n in untrusted if n != signed]
                    if len(ev["digests"].get(dpk, ())) > 1:
                        conflicted.add(dpk)
                    findings.extend(dfind)
                    delegated = True
                    if active:
                        report.delegation = {"delegate": doc["delegate"].get("name"), "key_id": doc["delegate"]["key_id"],
                                             "valid_from": doc["valid_from"], "valid_until": doc["valid_until"],
                                             "custodian_signers": dcount, "threshold": anchor["threshold"]}
                    break
                dfind.append(("error", "DELEGATION_INVALID", dpath, "the delegate did not sign this release"))
            rejected.extend(dfind)
        if not delegated:
            findings.extend(rejected)
    for name in untrusted:
        findings.append(("warning", "SIGNATURE_UNTRUSTED_KEY", name, "not a custodian key of the trust reference"))
    for _ in sorted(conflicted):
        findings.append(("error", "SIGNATURE_CONFLICT", manifest_path, "a key signed different manifests for this release"))
    for severity, code, subject, message in findings:
        report.add(severity, code, subject, message)
        blocking = blocking or severity == "error"
    if not sig_ok and not delegated and not pin_ok:
        report.add("error", "SIGNATURE_MISSING" if not signatures else "SIGNATURE_THRESHOLD_NOT_MET", manifest_path,
                   "%d of %d trusted signatures" % (len(ev["signers"]), anchor["threshold"]))
        blocking = True
    if active:
        report.auth_method = "+".join(n for on, n in ((sig_ok, "signatures"), (delegated, "delegation"), (pin_ok, "pinned_digest")) if on)
    return (sig_ok or delegated or pin_ok) and not blocking


def read_delegation(root, seq):
    """The delegation carried by a release, as (path, bytes, [(signature path, bytes)])."""
    path = "releases/%d/delegation/delegation.json" % seq
    full = os.path.join(root, "releases", str(seq), "delegation", "delegation.json")
    if not os.path.isfile(full):
        return []
    try:
        document = read_bytes(full, DOC["bytes"])
    except Fail:
        return []
    sdir = os.path.join(root, "releases", str(seq), "delegation", "signatures")
    sigs = []
    for name in (sorted(os.listdir(sdir)) if os.path.isdir(sdir) else []):
        p = os.path.join(sdir, name)
        if name.endswith(".json") and os.path.isfile(p):
            try:
                sigs.append(("releases/%d/delegation/signatures/%s" % (seq, name), read_bytes(p, 65536)))
            except Fail:
                continue
    return [(path, document, sigs)]

def validate_release(rel, seq):
    if rel.get("sequence") != seq:
        raise Fail("SCHEMA_INVALID", "sequence mismatch")
    require(rel, "created", "str")
    ts(rel["created"])
    coll = require(rel, "collection", "dict")
    check_id(coll.get("id"))
    require(coll, "title", "str")
    require(rel, "audience", "str")
    if rel.get("kind") not in ("complete", "metadata-only"):
        raise Fail("SCHEMA_INVALID", "unknown release kind")
    pred = rel.get("predecessor")
    if pred is not None and (not isinstance(pred, dict) or pred.get("sequence", seq) >= seq):
        raise Fail("SCHEMA_INVALID", "bad predecessor")
    seen = set()
    for s in require(rel, "segments", "list"):
        code = schema_check(s.get("schema"), "4eve.records/1")
        if code:
            raise Fail(code, "segment schema")
        expected = "releases/%d/segments/%s.ndjson" % (seq, s.get("sha256"))
        code = rel_path(s.get("path"))
        if code:
            raise Fail(code, "segment path")
        if s["path"] != expected or not HEX64.match(s.get("sha256", "")):
            raise Fail("PATH_INVALID", "segment path must be " + expected)
        if s["path"] in seen:
            raise Fail("PATH_COLLISION", "segment listed twice")
        seen.add(s["path"])
    keys = {}
    for f in require(rel, "files", "list"):
        code = rel_path(f.get("path"))
        if code:
            raise Fail(code, "file path %r" % f.get("path"))
        p = f["path"]
        if not (p == "README.txt" or p.startswith(("policies/", "licenses/", "recovery/"))):
            raise Fail("PATH_INVALID", "support file outside allowed areas")
        code = rel_path("releases/%d/files/%s" % (seq, p))
        if code:
            raise Fail(code, "authenticated copy path %r" % p)
        k = collision_key(p)
        if k in keys:
            raise Fail("PATH_COLLISION", "%s collides with %s" % (keys[k], p))
        keys[k] = p
    allk = sorted(keys)
    for i, k in enumerate(allk):
        for other in allk[i + 1:]:
            if other.startswith(k + "/"):
                raise Fail("PATH_COLLISION", "%s is both a file and a directory" % keys[k])


def read_bytes(path, limit):
    with open(path, "rb") as f:
        data = f.read(limit + 1)
    if len(data) > limit:
        raise Fail("JSON_TOO_LARGE", "file too large")
    return data


def list_files(root):
    out = []
    for base, dirs, files in os.walk(root):
        for name in files:
            out.append(os.path.relpath(os.path.join(base, name), root).replace(os.sep, "/"))
    return sorted(out)


def offline_ok(rights, audience, created):
    for r in rights:
        if r.get("review", {}).get("status") != "approved" or r.get("basis") == "unknown":
            continue
        for g in r.get("grants", []):
            if ("offline_export" in g.get("actions", []) and g.get("audience") == audience
                    and g.get("valid_until") is None and (g.get("valid_from") is None or g["valid_from"] <= created)
                    and "*" in g.get("territories", ["*"])):
                return True
    return False


def verify(root, trust):
    rep = Report(root)
    authenticated = run(root, trust, rep)
    rep.decide(authenticated)
    return rep


def run(root, trust, rep):
    try:
        fmt = strict_json(read_bytes(os.path.join(root, "format.json"), DOC["bytes"]), DOC)
        code = schema_check(fmt.get("schema"), "4eve.format/1")
        if code:
            raise Fail(code, "format schema")
        if fmt.get("format") != "4eve-bundle":
            raise Fail("SCHEMA_INVALID", "not a 4eve bundle")
        if fmt.get("version") != 1:
            raise Fail("FORMAT_UNSUPPORTED_VERSION", "version %r" % fmt.get("version"))
        for feature in require(fmt, "required_features", "list"):
            if feature not in FEATURES:
                raise Fail("FORMAT_UNSUPPORTED_FEATURE", feature)
    except FileNotFoundError:
        rep.add("error", "FORMAT_MISSING", "format.json", "no format.json")
        return False
    except Fail as exc:
        rep.add("error", exc.code, "format.json", exc.message)
        return False
    if fmt.get("completeness") == "partial":
        rep.add("info", "BUNDLE_PARTIAL", "format.json", "labeled partial salvage")
    for name in sorted(os.listdir(root)):
        if name not in LAYOUT:
            rep.add("warning", "BUNDLE_UNKNOWN_FILE", name, "outside layout")
    for base, dirs, files in os.walk(root):
        for name in dirs + files:
            if os.path.islink(os.path.join(base, name)):
                rep.add("error", "PATH_INVALID", name, "symbolic link")
    seqs = []
    rdir = os.path.join(root, "releases")
    for name in (sorted(os.listdir(rdir)) if os.path.isdir(rdir) else []):
        if name.isdigit() and not (len(name) > 1 and name.startswith("0")) and int(name) > 0 and os.path.isdir(os.path.join(rdir, name)):
            seqs.append(int(name))
        else:
            rep.add("warning", "PATH_NONCANONICAL", "releases/" + name, "ignored")
    seqs.sort()
    if not seqs:
        rep.add("error", "RELEASE_MISSING", "releases", "no releases")
        return False
    good = {}
    # History is authenticated through the predecessor chain from the active release, so it
    # stays verifiable after its signing key is retired or revoked (TRUST.md section 4).
    vouched = {}
    for seq in reversed(seqs):
        mpath = "releases/%d/release.json" % seq
        try:
            data = read_bytes(os.path.join(root, mpath), DOC["bytes"])
            rel = strict_json(data, DOC)
            code = schema_check(rel.get("schema"), "4eve.release/1")
            if code:
                raise Fail(code, "release schema")
            validate_release(rel, seq)
        except FileNotFoundError:
            rep.add("error", "RELEASE_MISSING", mpath, "manifest missing")
            continue
        except Fail as exc:
            rep.add("error", exc.code, mpath, exc.message)
            continue
        anchor = next((a for a in trust["anchors"] if a.get("collection_id") == rel["collection"]["id"]), None)
        if anchor is None:
            rep.add("error", "TRUST_NO_ANCHOR", mpath, "no anchor for collection")
            continue
        sdir = os.path.join(root, "releases", str(seq), "signatures")
        sigs = []
        for name in (sorted(os.listdir(sdir)) if os.path.isdir(sdir) else []):
            p = os.path.join(sdir, name)
            if name.endswith(".json") and os.path.isfile(p):
                sigs.append(("releases/%d/signatures/%s" % (seq, name), read_bytes(p, 65536)))
        digest = hashlib.sha256(data).hexdigest()
        chained = seq != seqs[-1] and vouched.get(seq) == digest
        if chained or authenticate(anchor, mpath, data, rel, sigs, rep, active=(seq == seqs[-1]), delegations=read_delegation(root, seq)):
            good[seq] = (rel, digest)
            pred = rel.get("predecessor")
            if pred:
                vouched[pred["sequence"]] = pred.get("sha256")
    for seq, (rel, _) in good.items():
        pred = rel.get("predecessor")
        if pred:
            if pred["sequence"] in good:
                if good[pred["sequence"]][1] != pred.get("sha256"):
                    rep.add("error", "RELEASE_PREDECESSOR_MISMATCH", "releases/%d" % seq, "predecessor mismatch")
            else:
                rep.add("warning", "RELEASE_HISTORY_GAP", "releases/%d" % seq, "predecessor absent")
    last = seqs[-1]
    if last not in good:
        return False
    rel, digest = good[last]
    rep.collection_id = rel["collection"]["id"]
    rep.collection_title = rel["collection"]["title"]
    rep.active = {"sequence": last, "sha256": digest}
    cat = {"work": {}, "edition": {}, "artifact": {}, "rights": {}}
    for s in rel["segments"]:
        result = check_file(os.path.join(root, s["path"]), s["sha256"], s["bytes"])
        item = {"kind": "segment", "path": s["path"], "sha256": s["sha256"], "bytes": s["bytes"], "problem": result}
        if result != "valid":
            if result == "missing":
                rep.add("error", "SEGMENT_MISSING", s["path"], "missing")
                rep.missing.append(item)
            else:
                rep.add("error", "SEGMENT_DIGEST_MISMATCH", s["path"], result)
                rep.corrupt.append(item)
            continue
        try:
            add_segment(cat, read_bytes(os.path.join(root, s["path"]), s["bytes"]))
        except Fail as exc:
            rep.add("error", exc.code, s["path"], exc.message)
    rep.catalog = cat
    for f in rel["files"]:
        copy = "releases/%d/files/%s" % (last, f["path"])
        result = check_file(os.path.join(root, copy), f["sha256"], f["bytes"])
        if result == "missing":
            rep.add("error", "FILE_MISSING", copy, "missing")
            rep.missing.append({"kind": "file", "path": copy, "problem": result})
        elif result != "valid":
            rep.add("error", "FILE_DIGEST_MISMATCH", copy, result)
            rep.corrupt.append({"kind": "file", "path": copy, "problem": result})
        top = check_file(os.path.join(root, *f["path"].split("/")), f["sha256"], f["bytes"])
        if top == "missing":
            rep.add("warning", "SUPPORT_COPY_MISSING", f["path"], "absent")
        elif top != "valid":
            rep.add("error", "SUPPORT_COPY_MISMATCH", f["path"], "differs from authenticated copy")
    for e in cat["edition"].values():
        if e["work_id"] not in cat["work"]:
            rep.add("error", "RECORD_DANGLING_REFERENCE", e["id"], e["work_id"])
        for r in e.get("relations", []):
            if r.get("target") not in cat["edition"] and r.get("target") not in cat["work"]:
                rep.add("error", "RECORD_DANGLING_REFERENCE", e["id"], str(r.get("target")))
    for a in cat["artifact"].values():
        if a["edition_id"] not in cat["edition"]:
            rep.add("error", "RECORD_DANGLING_REFERENCE", a["id"], a["edition_id"])
        if a.get("derived_from") and a["derived_from"] not in cat["artifact"]:
            rep.add("error", "RECORD_DANGLING_REFERENCE", a["id"], a["derived_from"])
    for r in cat["rights"].values():
        if r["target"] not in cat["artifact"] and r["target"] not in cat["edition"] and r["target"] not in cat["work"]:
            rep.add("error", "RECORD_DANGLING_REFERENCE", r["id"], r["target"])
    for w in rel.get("withdrawn", []):
        if w.get("target") in cat["edition"] or w.get("target") in cat["artifact"]:
            rep.add("error", "WITHDRAWN", w["target"], "withdrawn item still present")
    required = required_objects(cat, rel, rep)
    expected = set()
    for digest, info in sorted(required.items()):
        p = "objects/sha256/%s/%s" % (digest[:2], digest)
        expected.add(p)
        rep.counts["objects_expected"] += 1
        result = check_file(os.path.join(root, "objects", "sha256", digest[:2], digest), digest, info["bytes"])
        item = {"kind": "object", "path": p, "sha256": digest, "bytes": info["bytes"], "described_as": info["described"], "problem": result}
        if result == "valid":
            rep.counts["objects_valid"] += 1
            rep.counts["bytes_verified"] += info["bytes"]
        elif result == "missing":
            rep.counts["objects_missing"] += 1
            rep.add("error", "OBJECT_MISSING", p, "; ".join(info["described"]))
            rep.missing.append(item)
        else:
            rep.counts["objects_corrupt"] += 1
            rep.add("error", "OBJECT_SIZE_MISMATCH" if result == "size_mismatch" else "OBJECT_DIGEST_MISMATCH", p, "; ".join(info["described"]))
            rep.corrupt.append(item)
    if os.path.isdir(os.path.join(root, "objects")):
        for f in list_files(os.path.join(root, "objects")):
            if "objects/" + f not in expected:
                rep.add("error", "OBJECT_UNREFERENCED", "objects/" + f, "not in authenticated closure")
    return True


def add_segment(cat, data):
    """Parse one authenticated NDJSON segment into the catalog (records keyed by type and id)."""
    for rec in ndjson(data):
        t = check_record(rec)
        if t in cat:
            if rec["id"] in cat[t]:
                raise Fail("RECORD_DUPLICATE_ID", rec["id"])
            cat[t][rec["id"]] = rec


def required_objects(cat, rel, rep):
    """The objects a release requires: every included artifact, which must carry a permanent
    offline_export grant for the release's audience. Returns {sha256: {bytes, described}}."""
    required = {}
    for a in cat["artifact"].values():
        if not a["included"]:
            continue
        ed = cat["edition"].get(a["edition_id"], {})
        targets = {a["id"], a["edition_id"], ed.get("work_id")}
        if not offline_ok([r for r in cat["rights"].values() if r["target"] in targets], rel["audience"], rel["created"]):
            rep.add("error", "OBJECT_NOT_AUTHORIZED", a["id"], "included without permanent offline_export grant")
        entry = required.setdefault(a["sha256"], {"bytes": a["bytes"], "described": []})
        if entry["bytes"] != a["bytes"]:
            rep.add("error", "SCHEMA_INVALID", a["id"], "artifacts disagree on size")
        entry["described"].append("%s — %s" % (a.get("label") or a["id"], ed.get("title", "?")))
    return required


# ---------------------------------------------------------------------------------------------
# Restore from several incomplete copies (INTERCHANGE section 9), written independently of the
# Rust implementation from the specification. Sources are only read; the destination must be new.

EXIT = {"USAGE": 2, "RELEASE_MISSING": 3, "RELEASE_ROLLBACK": 3, "TRUST_INVALID": 3, "TRUST_NO_ANCHOR": 3,
        "RESTORE_INCOMPLETE": 4, "RELEASE_CONFLICT": 6, "INSUFFICIENT_SPACE": 7, "DESTINATION_EXISTS": 8,
        "RESTORE_STAGING_EXISTS": 8, "VERIFY": 3, "INTERNAL": 1, "WITHDRAWN": 5, "OBJECT_NOT_AUTHORIZED": 5, **{code: 9 for code in UNSUPPORTED}}
RESTORE_NOTE = ("Convenience pointer only. Authenticity comes from signed release manifests and a separately "
                "supplied trust reference.")


def document_bytes(doc):
    """Generated documents: UTF-8, sorted keys, two-space indentation, final newline."""
    return (json.dumps(doc, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode("utf-8")


def occupied(path):
    return os.path.lexists(path) and (not os.path.isdir(path) or bool(os.listdir(path)))


def source_label(index):
    return "ABCDEFGHIJKLMNOPQRSTUVWXYZ"[index] if index < 26 else "S%d" % (index + 1)


def anchor_for(trust, collection_id):
    return next((a for a in trust["anchors"] if a.get("collection_id") == collection_id), None)


def signature_files(root, seq):
    sdir = os.path.join(root, "releases", str(seq), "signatures")
    out = []
    for name in (sorted(os.listdir(sdir)) if os.path.isdir(sdir) else []):
        p = os.path.join(sdir, name)
        if name.endswith(".json") and os.path.isfile(p):
            try:
                out.append(("releases/%d/signatures/%s" % (seq, name), read_bytes(p, 65536)))
            except (OSError, Fail):
                continue
    return out


def signed_by(raw):
    try:
        sig = strict_json(raw, DOC)
    except Fail:
        return {}
    return sig if isinstance(sig, dict) else {}


def counted_signatures(anchor, context, signed_path, data, at, files, extra_key=None):
    """The signature files that count: valid signatures by custodian keys of the anchor (and by
    extra_key, an accepted delegate). One file per key, named after its key id."""
    digest = hashlib.sha256(data).hexdigest()
    ev = eval_signatures(anchor, context, signed_path, data, at, files, False)
    keys = {k["public_key"]: k["key_id"] for k in anchor.get("keys", [])}
    if extra_key:
        keys[extra_key[0]] = extra_key[1]
    allowed = set(ev["signers"]) | ({extra_key[0]} if extra_key else set())
    out = {}
    for _name, raw in files:
        sig = signed_by(raw)
        pk = sig.get("public_key")
        if pk in allowed and pk not in out and sig.get("signed_sha256") == digest and sig.get("signed_path") == signed_path \
                and HAVE_CRYPTO and ed25519_ok(pk, sig.get("signature", ""), context, data):
            out[pk] = (keys[pk].replace(":", "-") + ".json", raw)
    return list(out.values())


class Restore:
    def __init__(self, sources, output):
        self.sources = sources
        self.output = output
        self.infos = []
        self.findings = []
        self.provenance = []
        self.missing = []
        self.release = None
        self.collection_id = None
        self.collection_title = None
        self.outcome = "failed"
        self.final = None
        self.objects = 0
        self.bytes = 0
        self.started = time.monotonic()

    def to_json(self):
        return {"schema": "4eve.restore-report/1", "outcome": self.outcome, "collection_id": self.collection_id,
                "collection_title": self.collection_title, "release": self.release, "output": self.output,
                "sources": self.infos, "provenance": self.provenance, "missing": self.missing, "findings": self.findings,
                "objects_restored": self.objects, "bytes_restored": self.bytes, "final_verification": self.final,
                "elapsed_ms": int((time.monotonic() - self.started) * 1000), "tool": VERSION}

    def to_text(self):
        lines = ["4Eve Library restore report (independent Python tool)", "Outcome: %s" % self.outcome.upper()]
        if self.collection_title:
            lines.append("Collection: %s (%s)" % (self.collection_title, self.collection_id))
        if self.release:
            lines.append("Release: %d sha256:%s" % (self.release["sequence"], self.release["sha256"]))
        lines.append("Destination: %s" % self.output)
        lines.append("Objects restored: %d (%d bytes)" % (self.objects, self.bytes))
        lines.append("")
        lines.append("Sources:")
        for s in self.infos:
            lines.append("  [%s] %s - format %s, releases %s, inventory %s" % (s["label"], s["path"], s["format"], s["releases"], s["inventory"]))
        lines.append("")
        lines.append("Per-item provenance:")
        for p in self.provenance:
            tried = ", ".join("%s=%s" % (a["source"], a["result"]) for a in p["attempts"])
            lines.append("  %s %s <- %s [%s]%s" % (p["kind"], p["path"], p["source"] or "NO VALID COPY", tried,
                                                  " verified-after-write" if p["verified_after_write"] else ""))
            if p["described_as"]:
                lines.append("      " + "; ".join(p["described_as"]))
        if self.missing:
            lines.append("")
            lines.append("GAPS (no valid copy in any source):")
            for m in self.missing:
                lines.append("  %s %s %s" % (m["kind"], m["path"], "; ".join(m["described_as"])))
        notable = [f for f in self.findings if f["severity"] != "info"]
        if notable:
            lines.append("")
            lines.append("Findings:")
            for f in notable:
                lines.append("  %s %s %s: %s" % (f["severity"], f["code"], f["subject"], f["message"]))
        return "\n".join(lines) + "\n"


def read_sources(job):
    """Read every source: format, release manifests, detached signatures and delegations."""
    manifests, signatures, delegations, usable = [], {}, {}, []
    for i, root in enumerate(job.sources):
        label = source_label(i)
        info = {"label": label, "path": root, "format": "ok", "releases": [], "inventory": "not examined", "findings": []}
        job.infos.append(info)
        try:
            fmt = strict_json(read_bytes(os.path.join(root, "format.json"), DOC["bytes"]), DOC)
            if schema_check(fmt.get("schema"), "4eve.format/1") or fmt.get("format") != "4eve-bundle":
                raise Fail("SCHEMA_INVALID", "not a 4eve bundle")
            if fmt.get("version") != 1:
                raise Fail("FORMAT_UNSUPPORTED_VERSION", "version %r" % fmt.get("version"))
            for feature in fmt.get("required_features", []):
                if feature not in FEATURES:
                    raise Fail("FORMAT_UNSUPPORTED_FEATURE", feature)
        except (FileNotFoundError, NotADirectoryError):
            info["format"] = "missing (objects still usable)"
            info["findings"].append({"severity": "warning", "code": "FORMAT_MISSING", "subject": "format.json", "message": "no format.json"})
        except (Fail, OSError) as exc:
            code = getattr(exc, "code", "IO_ERROR")
            info["format"] = "refused: %s" % code
            info["inventory"] = "refused: source format not supported"
            info["findings"].append({"severity": "error", "code": code, "subject": "format.json", "message": str(exc)})
            continue
        rdir = os.path.join(root, "releases")
        for name in (sorted(os.listdir(rdir)) if os.path.isdir(rdir) else []):
            if not (name.isdigit() and not (len(name) > 1 and name.startswith("0")) and int(name) > 0):
                continue
            seq = int(name)
            try:
                data = read_bytes(os.path.join(rdir, name, "release.json"), DOC["bytes"])
            except (OSError, Fail):
                continue
            info["releases"].append(seq)
            manifests.append((label, seq, data))
            for path, raw in signature_files(root, seq):
                pool = signatures.setdefault(seq, [])
                if all(raw != r for _, r in pool):
                    pool.append((path, raw))
            for evidence in read_delegation(root, seq):
                pool = delegations.setdefault(seq, [])
                if all(evidence[1] != d[1] for d in pool):
                    pool.append(evidence)
        info["releases"].sort()
        usable.append((label, root))
    return manifests, signatures, delegations, usable


def select_release(job, trust, manifests, signatures, delegations, collection):
    """Authenticate every distinct manifest with the pooled signatures and pick the target."""
    proven, unproven, refused = {}, {}, {}
    for label, seq, data in manifests:
        key = (seq, hashlib.sha256(data).hexdigest())
        known = proven.get(key) or unproven.get(key)
        if known:
            known["labels"].append(label)
            continue
        mpath = "releases/%d/release.json" % seq
        try:
            rel = strict_json(data, DOC)
            code = schema_check(rel.get("schema"), "4eve.release/1")
            if code:
                raise Fail(code, "release schema")
            validate_release(rel, seq)
        except Fail as exc:
            refused.setdefault(label, []).append({"severity": "error", "code": exc.code, "subject": mpath, "message": exc.message})
            continue
        if collection and rel["collection"]["id"] != collection:
            continue
        anchor = anchor_for(trust, rel["collection"]["id"])
        if anchor is None:
            refused.setdefault(label, []).append({"severity": "error", "code": "TRUST_NO_ANCHOR", "subject": mpath, "message": "no trust anchor for this collection"})
            continue
        # The rollback floor applies to the release being activated (checked below), not history.
        history = {k: v for k, v in anchor.items() if k != "min_sequence"}
        # All pooled signatures count as evidence: a trusted key that signed another manifest for
        # this sequence (equivocation) makes both unacceptable.
        scratch = Report("")
        entry = {"rel": rel, "data": data, "labels": [label]}
        if authenticate(history, mpath, data, rel, signatures.get(seq, []), scratch, active=False, delegations=delegations.get(seq, [])):
            proven[key] = entry
        else:
            entry["errors"] = scratch.errors()
            unproven[key] = entry
    # Earlier releases named by an authenticated successor are authenticated through the chain.
    while True:
        linked = {(c["rel"]["predecessor"]["sequence"], c["rel"]["predecessor"]["sha256"])
                  for c in proven.values() if c["rel"].get("predecessor")}
        key = next((k for k in sorted(unproven) if k in linked), None)
        if key is None:
            break
        proven[key] = unproven.pop(key)
    for entry in unproven.values():
        for label in entry["labels"]:
            refused.setdefault(label, []).extend(entry["errors"])
    for info in job.infos:
        if info["label"] in refused:
            info["inventory"] = "refused: " + ", ".join(sorted({f["code"] for f in refused[info["label"]]}))
            info["findings"].extend(refused[info["label"]])
        elif info["inventory"] == "not examined" and info["releases"]:
            info["inventory"] = "authenticated"
        elif not info["releases"] and not info["format"].startswith("refused"):
            info["inventory"] = "absent (no release manifests)"
    collections = sorted({c["rel"]["collection"]["id"] for c in proven.values()})
    if not collections:
        raise Fail("RELEASE_MISSING", "no source holds a release that authenticates against the trust reference")
    if len(collections) > 1:
        raise Fail("USAGE", "sources hold several collections %s; choose one with --collection" % collections)
    anchor = anchor_for(trust, collections[0])
    by_seq = {}
    for (seq, digest), entry in sorted(proven.items()):
        by_seq.setdefault(seq, []).append((digest, entry))
    pin = anchor.get("pinned_release") or {}
    for seq, found in sorted(by_seq.items()):
        if len(found) > 1:
            versions = " vs ".join("%s from %s" % (d, e["labels"]) for d, e in found)
            if pin.get("sequence") != seq:
                raise Fail("RELEASE_CONFLICT", "release %d has %d different validly signed manifests: %s. Preserve the evidence "
                           "and resolve it explicitly." % (seq, len(found), versions))
            job.findings.append({"severity": "warning", "code": "RELEASE_CONFLICT", "subject": "releases/%d" % seq,
                                 "message": "conflicting manifests resolved by the pinned digest: " + versions})
    target = max(by_seq)
    if anchor.get("min_sequence") is not None and target < anchor["min_sequence"]:
        raise Fail("RELEASE_ROLLBACK", "the newest authenticated release in the sources is %d, older than the trusted minimum %d; "
                   "refusing to restore a rolled-back copy" % (target, anchor["min_sequence"]))
    choice = by_seq[target][0]
    if pin.get("sequence") == target:
        choice = next(((d, e) for d, e in by_seq[target] if d == pin.get("sha256")), None)
        if choice is None:
            raise Fail("RELEASE_MISSING", "the pinned release is not in any source")
    return anchor, target, choice, by_seq


def documents_to_write(anchor, target, choice, by_seq, signatures, delegations):
    """Manifests and the signatures (and delegations) that authenticate them, as {path: bytes}."""
    out = {}
    history = {k: v for k, v in anchor.items() if k != "min_sequence"}
    for seq, found in sorted(by_seq.items()):
        if seq > target:
            continue
        digest, entry = choice if seq == target else found[0]
        rel, data = entry["rel"], entry["data"]
        mpath = "releases/%d/release.json" % seq
        out[mpath] = data
        own = [(p, raw) for p, raw in signatures.get(seq, []) if signed_by(raw).get("signed_sha256") == digest]
        use = anchor if seq == target else history
        delegate = None
        scratch = Report("")
        if seq == target and authenticate(anchor, mpath, data, rel, own, scratch, active=True, delegations=delegations.get(seq, [])) \
                and scratch.delegation:
            for dpath, document, dsigs in delegations.get(seq, []):
                doc, _findings, _count = check_delegation(anchor, dpath, document, dsigs, rel)
                if doc is not None and doc["delegate"]["key_id"] == scratch.delegation["key_id"]:
                    delegate = (doc["delegate"]["public_key"], doc["delegate"]["key_id"])
                    out["releases/%d/delegation/delegation.json" % seq] = document
                    for name, raw in counted_signatures(anchor, DELEGATION_CONTEXT, "delegation.json", document, doc["created"], dsigs):
                        out["releases/%d/delegation/signatures/%s" % (seq, name)] = raw
                    break
        for name, raw in counted_signatures(use, CONTEXT, mpath, data, rel["created"], own, delegate):
            out["releases/%d/signatures/%s" % (seq, name)] = raw
    return out


def locate(usable, alternates, digest, size):
    attempts = []
    for label, root in usable:
        tried = False
        for alt in alternates:
            result = check_file(os.path.join(root, *alt.split("/")), digest, size)
            if result == "missing" and len(alternates) > 1:
                continue
            tried = True
            attempts.append({"source": label, "result": result})
            if result == "valid":
                return os.path.join(root, *alt.split("/")), attempts
        if not tried:
            attempts.append({"source": label, "result": "missing"})
    return None, attempts


def write_file(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "xb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())


def copy_checked(src, dest, digest, size):
    """Copy, flush to disk, then re-read: the copy counts only if it verifies after writing."""
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    with open(src, "rb") as fin, open(dest, "xb") as fout:
        shutil.copyfileobj(fin, fout, 1024 * 1024)
        fout.flush()
        os.fsync(fout.fileno())
    return check_file(dest, digest, size) == "valid"


def replace_retrying(src, dest):
    """Rename, retrying briefly: on Windows a scanner may hold a just-written file open."""
    for attempt in range(50):
        try:
            os.replace(src, dest)
            return
        except PermissionError:
            if attempt == 49:
                raise
            time.sleep(0.1)


def restore(sources, trust, output, salvage=False, collection=None):
    job = Restore(sources, output)
    try:
        return job, run_restore(job, trust, salvage, collection)
    except Fail as exc:
        job.findings.append({"severity": "error", "code": exc.code, "subject": output, "message": exc.message})
        return job, EXIT.get(exc.code, 3)


def run_restore(job, trust, salvage, collection):
    output = os.path.abspath(job.output)
    if occupied(output):
        raise Fail("DESTINATION_EXISTS", "%s already exists; choose a fresh destination" % output)
    staging = os.path.join(os.path.dirname(output), "." + os.path.basename(output) + ".4eve-py-restore-staging")
    if os.path.lexists(staging):
        raise Fail("RESTORE_STAGING_EXISTS", "an interrupted restore left %s; inspect it, then delete it" % staging)
    if not job.sources:
        raise Fail("USAGE", "at least one --source is required")
    manifests, signatures, delegations, usable = read_sources(job)
    anchor, target, choice, by_seq = select_release(job, trust, manifests, signatures, delegations, collection)
    digest, entry = choice
    rel = entry["rel"]
    job.collection_id, job.collection_title = rel["collection"]["id"], rel["collection"]["title"]
    job.release = {"sequence": target, "sha256": digest}
    documents = documents_to_write(anchor, target, choice, by_seq, signatures, delegations)

    plan, cat, complete_catalog = [], {"work": {}, "edition": {}, "artifact": {}, "rights": {}}, True
    for s in rel["segments"]:
        found, attempts = locate(usable, [s["path"]], s["sha256"], s["bytes"])
        plan.append(("segment", s["path"], s["sha256"], s["bytes"], [s["kind"]], found, attempts))
        if found:
            add_segment(cat, read_bytes(found, s["bytes"]))
        else:
            complete_catalog = False
    for f in rel["files"]:
        copy = "releases/%d/files/%s" % (target, f["path"])
        found, attempts = locate(usable, [copy, f["path"]], f["sha256"], f["bytes"])
        plan.append(("file", copy, f["sha256"], f["bytes"], [f["role"], f["path"]], found, attempts))
    if not complete_catalog:
        job.findings.append({"severity": "error", "code": "SEGMENT_MISSING", "subject": "releases",
                             "message": "a catalog segment has no valid copy; the object list cannot be fully determined"})
    # An authenticated release that distributes what it may not is refused before anything is
    # written, so restricted bytes never reach the destination or its staging directory. (With a
    # catalog segment missing, rights cannot be judged here; the final verification decides.)
    for w in rel.get("withdrawn", []) if complete_catalog else []:
        if w.get("target") in cat["edition"] or w.get("target") in cat["artifact"]:
            raise Fail("WITHDRAWN", "release %d still contains withdrawn %s; nothing was restored" % (target, w["target"]))
    scratch = Report("")
    required = required_objects(cat, rel, scratch)
    for f in scratch.errors() if complete_catalog else []:
        raise Fail(f["code"], "%s: %s; nothing was restored" % (f["subject"], f["message"]))
    for sha, info in sorted(required.items()):
        p = "objects/sha256/%s/%s" % (sha[:2], sha)
        found, attempts = locate(usable, [p], sha, info["bytes"])
        plan.append(("object", p, sha, info["bytes"], info["described"], found, attempts))
    for kind, p, sha, size, described, found, attempts in plan:
        job.provenance.append({"kind": kind, "path": p, "sha256": sha, "bytes": size, "described_as": described,
                               "source": next((a["source"] for a in attempts if a["result"] == "valid"), None) if found else None,
                               "attempts": attempts, "verified_after_write": False})
        if not found:
            job.missing.append({"kind": kind, "path": p, "sha256": sha, "bytes": size, "described_as": described, "problem": "missing"})
    if job.missing and not salvage:
        names = ", ".join("%s (%s)" % (m["path"], "; ".join(m["described_as"])) for m in job.missing)
        raise Fail("RESTORE_INCOMPLETE", "no valid copy of %d item(s): %s. Nothing was published." % (len(job.missing), names))

    need = sum(p[3] for p in plan if p[5]) + sum(len(b) for b in documents.values())
    free = shutil.disk_usage(os.path.dirname(output)).free
    if free < need + need // 20 + 16 * 1024 * 1024:
        raise Fail("INSUFFICIENT_SPACE", "need %d bytes plus headroom, %d available" % (need, free))
    os.makedirs(staging)
    for p, data in sorted(documents.items()):
        write_file(os.path.join(staging, *p.split("/")), data)
    for index, (kind, p, sha, size, _described, found, _attempts) in enumerate(plan):
        if not found:
            continue
        if not copy_checked(found, os.path.join(staging, *p.split("/")), sha, size):
            raise Fail("VERIFY", "%s did not verify after writing; staging kept at %s" % (p, staging))
        job.provenance[index]["verified_after_write"] = True
        if kind == "object":
            job.objects += 1
            job.bytes += size
    partial = bool(job.missing)
    fmt = {"completeness": "partial" if partial else "complete", "format": "4eve-bundle", "generator": VERSION,
           "optional_features": [], "required_features": ["sha256", "ed25519-detached-v1", "ndjson-records-v1"],
           "schema": "4eve.format/1", "version": 1}
    write_file(os.path.join(staging, "format.json"), document_bytes(fmt))
    pointer = {"active_release": job.release, "collection_id": job.collection_id, "note": RESTORE_NOTE,
               "schema": "4eve.collection/1", "title": job.collection_title}
    write_file(os.path.join(staging, "collection.json"), document_bytes(pointer))
    for f in rel["files"]:
        copy = os.path.join(staging, "releases", str(target), "files", *f["path"].split("/"))
        if os.path.isfile(copy):
            with open(copy, "rb") as fin:
                write_file(os.path.join(staging, *f["path"].split("/")), fin.read())
    if partial:
        missing = {"collection_id": job.collection_id, "missing": job.missing, "release": job.release, "schema": "4eve.missing-list/1"}
        write_file(os.path.join(staging, "salvage", "missing.json"), document_bytes(missing))
        write_file(os.path.join(staging, "salvage", "README.txt"), (
            "PARTIAL SALVAGE - NOT A COMPLETE SNAPSHOT\n\nThis directory holds only the items of release %d of %s that verified.\n"
            "%d required item(s) had no valid copy in any source and are listed in salvage/missing.json.\n"
            "Do not present this copy as complete.\n" % (target, job.collection_title, len(job.missing))).encode("utf-8"))
    check = verify(staging, {**trust, "anchors": [anchor]})
    job.final = check.outcome
    if check.outcome != ("partial" if partial else "valid"):
        job.findings.extend(check.errors())
        raise Fail("INTERNAL", "the restored copy did not verify (%s); staging kept at %s for inspection" % (check.outcome, staging))
    job.outcome = "partial" if partial else "complete"
    write_file(os.path.join(staging, "local", "restore-report.json"), document_bytes(job.to_json()))
    write_file(os.path.join(staging, "local", "restore-report.txt"), job.to_text().encode("utf-8"))
    if os.path.isdir(output):
        os.rmdir(output)
    replace_retrying(staging, output)
    return 4 if partial else 0


# ---------------------------------------------------------------------------------------------
# Extract: a verified bundle as plain files and a catalog that other systems can import.

EXTENSIONS = {"text/plain": "txt", "application/epub+zip": "epub", "application/pdf": "pdf", "image/png": "png",
              "image/jpeg": "jpg", "image/tiff": "tif", "text/html": "html", "application/xml": "xml"}


def extract(bundle, trust, output):
    """Copy every included, verified file of the active release into output/files/ with a
    catalog (JSON and CSV). Nothing unverified, excluded or withdrawn is written."""
    if occupied(output):
        raise Fail("DESTINATION_EXISTS", "%s already exists; choose a fresh destination" % output)
    rep = verify(bundle, trust)
    if rep.outcome not in ("valid", "incomplete", "partial") or rep.catalog is None:
        raise Fail("VERIFY", "bundle did not verify (%s); nothing extracted" % rep.outcome)
    cat = rep.catalog
    os.makedirs(output, exist_ok=True)
    items, rows, skipped = [], [], []
    for e in sorted(cat["edition"].values(), key=lambda e: (fold(e["title"]), e["id"])):
        work = cat["work"].get(e["work_id"], {})
        targets = {e["id"], e["work_id"]}
        files = []
        for a in sorted((a for a in cat["artifact"].values() if a["edition_id"] == e["id"]), key=lambda a: a["id"]):
            if not a["included"]:
                continue
            src = os.path.join(bundle, "objects", "sha256", a["sha256"][:2], a["sha256"])
            if check_file(src, a["sha256"], a["bytes"]) != "valid":
                skipped.append({"artifact": a["id"], "edition": e["id"], "reason": "no verified copy in this bundle"})
                continue
            name = "%s.%s" % (a["id"], EXTENSIONS.get(a["media_type"].split(";")[0].strip(), "bin"))
            rel = "files/%s/%s" % (e["id"], name)
            if not copy_checked(src, os.path.join(output, "files", e["id"], name), a["sha256"], a["bytes"]):
                raise Fail("VERIFY", "%s did not verify after writing" % rel)
            files.append({"path": rel, "artifact_id": a["id"], "label": a.get("label"), "media_type": a["media_type"],
                          "role": a["role"], "bytes": a["bytes"], "sha256": a["sha256"], "text_access": a.get("text_access")})
            targets.add(a["id"])
        rights = [{"statement": r["statement"], "attribution": r.get("attribution"), "license": r.get("license"), "basis": r["basis"]}
                  for r in sorted(cat["rights"].values(), key=lambda r: r["id"]) if r["target"] in targets]
        item = {"edition_id": e["id"], "work_id": e["work_id"], "title": e["title"], "language": e["language"],
                "date": e.get("date", {}).get("value"), "contributors": e.get("contributors") or work.get("contributors") or [],
                "identifiers": e.get("identifiers", []), "publisher": e.get("publisher"), "rights": rights, "files": files}
        items.append(item)
        for f in files or [None]:
            rows.append([e["id"], e["title"], e["language"], item["date"] or "",
                         "; ".join("%s (%s)" % (c["name"], c["role"]) for c in item["contributors"]),
                         " | ".join(r["statement"] for r in rights), " | ".join(r["attribution"] or "" for r in rights).strip(" |"),
                         f["path"] if f else "", f["media_type"] if f else "", f["bytes"] if f else "", f["sha256"] if f else ""])
    catalog = {"schema": "4eve.extract/1", "tool": VERSION, "collection_id": rep.collection_id, "collection_title": rep.collection_title,
               "release": rep.active, "verification": rep.outcome, "items": items, "not_extracted": skipped,
               "note": "Plain copies of verified files for import into other systems. Not a 4eve bundle: keep the "
                       "bundle and its trust reference as the authenticated source."}
    write_file(os.path.join(output, "catalog.json"), document_bytes(catalog))
    with open(os.path.join(output, "catalog.csv"), "x", encoding="utf-8", newline="") as f:
        w = csv.writer(f)
        w.writerow(["edition_id", "title", "language", "date", "contributors", "rights", "attribution", "file", "media_type", "bytes", "sha256"])
        w.writerows(rows)
    with open(os.path.join(output, "README.txt"), "x", encoding="utf-8", newline="\n") as f:
        f.write("Extracted from %s, release %d (sha256 %s), verified (%s) against a separately supplied trust reference.\n"
                "catalog.json and catalog.csv describe every edition; files/ holds only included files whose SHA-256 "
                "matched.\nThese are working copies: authenticity stays with the signed bundle.\n"
                % (rep.collection_title, rep.active["sequence"], rep.active["sha256"], rep.outcome))
    return rep, items, skipped


def fold(text):
    t = unicodedata.normalize("NFKD", text.casefold())
    return " ".join("".join(c if c.isalnum() else " " for c in t if not unicodedata.combining(c)).split())


def open_catalog(bundle, trust_path):
    trust = None
    if trust_path:
        trust = load_trust(trust_path)
        rep = verify(bundle, trust)
        if rep.outcome in ("valid", "incomplete", "partial") and rep.catalog is not None:
            return rep.catalog, rep, True
        raise Fail("VERIFY", "bundle did not verify (%s); refusing to read" % rep.outcome)
    rep = Report(bundle)
    seqs = sorted(int(n) for n in os.listdir(os.path.join(bundle, "releases")) if n.isdigit())
    rel = strict_json(read_bytes(os.path.join(bundle, "releases", str(seqs[-1]), "release.json"), DOC["bytes"]), DOC)
    cat = {"work": {}, "edition": {}, "artifact": {}, "rights": {}}
    for s in rel["segments"]:
        if check_file(os.path.join(bundle, s["path"]), s["sha256"], s["bytes"]) == "valid":
            for rec in ndjson(read_bytes(os.path.join(bundle, s["path"]), s["bytes"])):
                if rec.get("type") in cat:
                    cat[rec["type"]][rec["id"]] = rec
    rep.collection_title = rel["collection"]["title"]
    return cat, rep, False


def pick_edition(cat, query):
    if query in cat["edition"]:
        return cat["edition"][query]
    q = fold(query)
    hits = [e for e in cat["edition"].values() if q and q in fold(e["title"])]
    hits.sort(key=lambda e: (fold(e["title"]) != q, e["title"], e["id"]))
    return hits[0] if hits else None


def text_of(bundle, artifact):
    p = os.path.join(bundle, "objects", "sha256", artifact["sha256"][:2], artifact["sha256"])
    if check_file(p, artifact["sha256"], artifact["bytes"]) != "valid":
        return None
    with open(p, "rb") as f:
        data = f.read()
    if artifact["media_type"].startswith("text/plain"):
        return data.decode("utf-8")
    if artifact["media_type"] == "application/epub+zip":
        import io
        import zipfile
        parts = []
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            for name in sorted(z.namelist()):
                if name.lower().endswith((".xhtml", ".html")) and "nav." not in name.lower():
                    raw = z.read(name).decode("utf-8", errors="replace")
                    raw = re.sub(r"(?is)<(script|style)\b.*?</\1>", " ", raw)
                    parts.append(html.unescape(re.sub(r"<[^>]+>", " ", raw)))
        return "\n".join(" ".join(p.split()) for p in parts)
    return None


def main(argv=None):
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError):
            pass
    ap = argparse.ArgumentParser(description="4Eve Library independent recovery tool")
    sub = ap.add_subparsers(dest="cmd", required=True)
    v = sub.add_parser("verify")
    v.add_argument("bundle")
    v.add_argument("--trust", required=True)
    v.add_argument("--json", action="store_true")
    for name in ("list", "read", "html"):
        p = sub.add_parser(name)
        p.add_argument("bundle")
        p.add_argument("--trust")
        if name == "read":
            p.add_argument("edition")
        if name == "html":
            p.add_argument("--output", required=True)
    sub.add_parser("fingerprint").add_argument("trust")
    sub.add_parser("vectors").add_argument("directory")
    r = sub.add_parser("restore", help="rebuild a verified bundle from one or more incomplete copies")
    r.add_argument("--source", action="append", required=True)
    r.add_argument("--trust", required=True)
    r.add_argument("--output", required=True)
    r.add_argument("--collection")
    r.add_argument("--salvage", action="store_true", help="publish a labeled partial copy when items are missing")
    r.add_argument("--json", action="store_true")
    x = sub.add_parser("extract", help="copy verified files and a catalog (JSON, CSV) for other systems")
    x.add_argument("bundle")
    x.add_argument("--trust", required=True)
    x.add_argument("--output", required=True)
    x.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)
    try:
        if args.cmd == "fingerprint":
            print(sha256_file(args.trust)[0])
            return 0
        if args.cmd == "verify":
            rep = verify(args.bundle, load_trust(args.trust))
            if args.json:
                print(json.dumps(rep.to_json(), indent=2, ensure_ascii=False))
            else:
                print_report(rep)
            return rep.exit_code()
        if args.cmd == "vectors":
            return run_vectors(args.directory)
        if args.cmd == "restore":
            job, code = restore(args.source, load_trust(args.trust), args.output, args.salvage, args.collection)
            if args.json:
                print(json.dumps(job.to_json(), indent=2, ensure_ascii=False))
            else:
                print(job.to_text(), end="")
                for f in job.findings:
                    if f["severity"] == "error":
                        print("error %s: %s" % (f["code"], f["message"]), file=sys.stderr)
            return code
        if args.cmd == "extract":
            rep, items, skipped = extract(args.bundle, load_trust(args.trust), args.output)
            summary = {"output": args.output, "verification": rep.outcome, "editions": len(items),
                       "files": sum(len(i["files"]) for i in items), "not_extracted": skipped}
            if args.json:
                print(json.dumps(summary, indent=2, ensure_ascii=False))
            else:
                print("Extracted %d file(s) of %d edition(s) to %s (bundle %s)." % (summary["files"], summary["editions"], args.output, rep.outcome))
                for s in skipped:
                    print("  not extracted: %s (%s)" % (s["artifact"], s["reason"]))
            return 0 if rep.outcome == "valid" else 4
        cat, rep, verified = open_catalog(args.bundle, args.trust)
        if not verified:
            print("UNVERIFIED: no trusted reference given; contents are shown but not authenticated.", file=sys.stderr)
        if args.cmd == "list":
            for e in sorted(cat["edition"].values(), key=lambda e: (fold(e["title"]), e["id"])):
                arts = [a for a in cat["artifact"].values() if a["edition_id"] == e["id"]]
                avail = "bytes included" if any(a["included"] for a in arts) else "metadata only"
                print("%s  [%s]  %s  (%s)" % (e["id"], e["language"], e["title"], avail))
            return 0
        if args.cmd == "read":
            e = pick_edition(cat, args.edition)
            if e is None:
                print("No edition matches %r" % args.edition, file=sys.stderr)
                return 11
            arts = sorted((a for a in cat["artifact"].values() if a["edition_id"] == e["id"] and a["included"]),
                          key=lambda a: (not a["media_type"].startswith("text/"), a["role"] != "original", a["id"]))
            for a in arts:
                text = text_of(args.bundle, a)
                if text is not None:
                    rights = [r for r in cat["rights"].values() if r["target"] in (e["id"], e["work_id"], a["id"])]
                    print("# %s" % e["title"])
                    print("# %s | sha256 verified: %s" % (a.get("label") or a["id"], a["sha256"]))
                    for r in rights:
                        print("# Rights: %s%s" % (r["statement"], (" | Attribution: " + r["attribution"]) if r.get("attribution") else ""))
                    if a.get("text_access") in ("image-only", "ocr-uncertain"):
                        print("# NOTE: machine OCR of a scanned image; the text may contain errors.")
                    print()
                    print(text)
                    return 0
            print("No readable, verified text is available for %s (formats: %s)." % (
                e["title"], ", ".join(sorted({a["media_type"] for a in cat["artifact"].values() if a["edition_id"] == e["id"]})) or "none"), file=sys.stderr)
            return 4
        if args.cmd == "html":
            return write_html(args.bundle, cat, rep, args.output)
    except Fail as exc:
        print("error %s: %s" % (exc.code, exc.message), file=sys.stderr)
        return EXIT.get(exc.code, 3)
    except OSError as exc:
        print("error IO_ERROR: %s" % exc, file=sys.stderr)
        return 1
    return 2


def print_report(rep):
    print("4Eve Library independent verification (%s)" % VERSION)
    print("Bundle: %s" % rep.bundle)
    print("Outcome: %s" % rep.outcome.upper())
    if rep.collection_title:
        print("Collection: %s (%s)" % (rep.collection_title, rep.collection_id))
    if rep.active:
        print("Active release: %d sha256:%s (%s)" % (rep.active["sequence"], rep.active["sha256"], rep.auth_method))
    if rep.delegation:
        d = rep.delegation
        print("Signed by delegate %s (%s) under a delegation signed by %d of %d custodians, valid %s to %s"
              % (d["delegate"] or "unnamed", d["key_id"], d["custodian_signers"], d["threshold"], d["valid_from"], d["valid_until"]))
    c = rep.counts
    print("Objects: %d expected, %d valid, %d missing, %d corrupt" % (c["objects_expected"], c["objects_valid"], c["objects_missing"], c["objects_corrupt"]))
    if not HAVE_CRYPTO:
        print("WARNING: 'cryptography' is not installed; signatures were NOT checked.")
    for f in rep.findings:
        if f["severity"] != "info":
            print("  %-7s %s %s %s" % (f["severity"], f["code"], f["subject"], f["message"]))


def run_vectors(directory):
    failures = 0
    cases = sorted(d for d in os.listdir(directory) if os.path.isdir(os.path.join(directory, d)))
    for case in cases:
        base = os.path.join(directory, case)
        with open(os.path.join(base, "expected.json"), "rb") as f:
            expected = json.loads(f.read().decode("utf-8"))
        try:
            rep = verify(os.path.join(base, "bundle"), load_trust(os.path.join(base, "trust.json")))
            outcome, codes = rep.outcome, {x["code"] for x in rep.findings if x["severity"] == "error"}
        except Fail as exc:
            outcome, codes = "invalid", {exc.code}
        ok = outcome == expected["outcome"] and (not expected.get("code") or expected["code"] in codes)
        failures += 0 if ok else 1
        print("%s %-40s expected %s %s, got %s %s" % ("PASS" if ok else "FAIL", case, expected["outcome"], expected.get("code") or "", outcome, ",".join(sorted(codes))))
    print("%d/%d vectors passed" % (len(cases) - failures, len(cases)))
    return 0 if failures == 0 else 3


def write_html(bundle, cat, rep, output):
    if os.path.exists(output) and os.listdir(output):
        print("error DESTINATION_EXISTS: %s is not empty" % output, file=sys.stderr)
        return 8
    os.makedirs(output, exist_ok=True)
    style = "body{font:18px/1.6 Georgia,serif;max-width:42rem;margin:2rem auto;padding:0 1rem;color:#1d1b16;background:#fbf8f1}a{color:#0b5560}pre{white-space:pre-wrap;font:inherit}"
    rows = []
    for e in sorted(cat["edition"].values(), key=lambda e: (fold(e["title"]), e["id"])):
        arts = [a for a in cat["artifact"].values() if a["edition_id"] == e["id"] and a["included"]]
        text = next((t for t in (text_of(bundle, a) for a in arts) if t is not None), None)
        page = "%s.html" % e["id"]
        body = "<pre>%s</pre>" % html.escape(text) if text is not None else "<p>No verified text is available offline for this edition.</p>"
        with open(os.path.join(output, page), "w", encoding="utf-8") as f:
            f.write("<!doctype html><html lang=\"%s\"><meta charset=\"utf-8\"><title>%s</title><style>%s</style><p><a href=\"index.html\">Index</a></p><h1>%s</h1>%s</html>\n" % (
                html.escape(e["language"]), html.escape(e["title"]), style, html.escape(e["title"]), body))
        rows.append("<li lang=\"%s\"><a href=\"%s\">%s</a> (%s)</li>" % (html.escape(e["language"]), page, html.escape(e["title"]), html.escape(e["language"])))
    with open(os.path.join(output, "index.html"), "w", encoding="utf-8") as f:
        f.write("<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>%s</title><style>%s</style><h1>%s</h1><p>Offline reading copy generated by %s. %s</p><ul>%s</ul></html>\n" % (
            html.escape(rep.collection_title or "4Eve Library"), style, html.escape(rep.collection_title or "4Eve Library"), VERSION,
            "Verified against a trusted reference." if rep.active else "NOT VERIFIED.", "".join(rows)))
    print("Wrote %d pages to %s" % (len(rows) + 1, output))
    return 0


if __name__ == "__main__":
    sys.exit(main())
