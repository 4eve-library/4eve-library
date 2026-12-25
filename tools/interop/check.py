#!/usr/bin/env python3
"""Validate 4eve archival packages with independent, third-party tools.

The 4eve CLI writes BagIt bags, OCFL objects and PREMIS records (`4eve package`). This script
checks them with software written by others, so that compliance is not judged by the code that
produced it:

  BagIt 1.0 (RFC 8493)  bagit-python, the Library of Congress implementation
  OCFL 1.1              ocfl-py (storage root, objects, inventories and digests)
  PREMIS 3.0            xmlschema against the PREMIS 3.0 XML Schema published by the Library of
                        Congress (github.com/LibraryOfCongress/premis-v3-0), pinned by SHA-256

Setup (once, needs network): python -m venv .venv-interop
                             .venv-interop/bin/pip install -r tools/interop/requirements.txt
Usage:
  python tools/interop/check.py bag DIR
  python tools/interop/check.py ocfl STORAGE-ROOT [--extract DIR]
  python tools/interop/check.py premis FILE
  python tools/interop/check.py scenario --bin target/debug/4eve [--work DIR]
The scenario builds a demo library, packages two releases, validates everything, reads the OCFL
object back with ocfl-py and verifies it with 4eve, and imports a bag made by bagit-python.
Exit codes: 0 all valid, 1 a package is invalid or a step failed, 2 usage, 3 a validator or the
schema is not available (setup has not been done).
"""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import urllib.request

PREMIS_XSD_URL = "https://raw.githubusercontent.com/LibraryOfCongress/premis-v3-0/master/xsd"
PREMIS_XSD_SHA256 = "03b8a77a20b32b882ad799e12262671d07ad18210c60233f4e613a1289491cba"
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
CACHE = os.path.join(REPO, "target", "interop")


class Unavailable(Exception):
    pass


def need(module):
    try:
        return __import__(module)
    except ImportError as exc:
        raise Unavailable("%s is not installed: pip install -r tools/interop/requirements.txt" % module) from exc


def versions():
    out = {}
    for dist in ("bagit", "ocfl-py", "xmlschema"):
        try:
            from importlib.metadata import version
            out[dist] = version(dist)
        except Exception:  # noqa: BLE001 - reporting only
            out[dist] = "not installed"
    return out


def premis_schema(path=None):
    """The PREMIS 3.0 schema: a given file, the cached copy, or a download checked by SHA-256."""
    target = path or os.path.join(CACHE, "premis-v3-0.xsd")
    if not os.path.isfile(target):
        if path:
            raise Unavailable("no schema at %s" % path)
        os.makedirs(CACHE, exist_ok=True)
        try:
            with urllib.request.urlopen(PREMIS_XSD_URL, timeout=60) as r:
                data = r.read()
        except OSError as exc:
            raise Unavailable("cannot download the PREMIS schema (%s); pass --premis-xsd" % exc) from exc
        with open(target, "wb") as f:
            f.write(data)
    with open(target, "rb") as f:
        digest = hashlib.sha256(f.read()).hexdigest()
    if not path and digest != PREMIS_XSD_SHA256:
        raise Unavailable("the cached PREMIS schema has sha256 %s, expected %s; delete it and retry" % (digest, PREMIS_XSD_SHA256))
    return target


def check_bag(path):
    bagit = need("bagit")
    try:
        bag = bagit.Bag(path)
        bag.validate(completeness_only=False)
    except bagit.BagError as exc:
        return False, "bagit-python: %s" % exc
    return True, "bagit-python: valid (%s, %s)" % (bag.info.get("Payload-Oxum"), ", ".join(sorted(bag.algorithms)))


# ocfl-py 2.1.0 mixes "/" and "\" when it walks a storage root on Windows and stops with
# "_fsw_relpath: path ... does not have prefix start"; its checks run on Linux and macOS only.
OCFL_PY_PLATFORM_GAP = "not run on Windows: ocfl-py 2.1.0 cannot walk Windows paths; run this check on Linux or macOS"


def check_ocfl(root):
    if sys.platform == "win32":
        return None, OCFL_PY_PLATFORM_GAP
    ocfl = need("ocfl")
    store = ocfl.StorageRoot(root=root)
    valid = store.validate(validate_objects=True, check_digests=True, log_warnings=True)
    ok = bool(valid) and store.num_objects > 0 and store.good_objects == store.num_objects
    detail = "ocfl-py: %s (%d object(s), %d valid)" % ("valid" if ok else "INVALID", store.num_objects, store.good_objects)
    if not ok:
        detail += "; " + "; ".join(str(e) for e in (store.errors or [])[:3])
    return ok, detail


def extract_version(root, object_id, version, dest):
    """Read one version of an object with ocfl-py, independently of 4eve."""
    ocfl = need("ocfl")
    store = ocfl.StorageRoot(root=root)
    path = os.path.join(root, store.object_path(object_id))
    ocfl.Object(path=path).extract(objdir=path, version=version, dstdir=dest)
    return dest


def check_premis(path, schema=None):
    xmlschema = need("xmlschema")
    xsd = xmlschema.XMLSchema(premis_schema(schema))
    errors = list(xsd.iter_errors(path))
    if errors:
        return False, "xmlschema (PREMIS 3.0): %d error(s): %s" % (len(errors), errors[0].reason)
    return True, "xmlschema (PREMIS 3.0): valid"


def included_edition(bundle):
    """An edition whose bytes the (already verified) bundle includes, read from its catalog."""
    with open(os.path.join(bundle, "collection.json"), encoding="utf-8") as f:
        seq = json.load(f)["active_release"]["sequence"]
    with open(os.path.join(bundle, "releases", str(seq), "release.json"), encoding="utf-8") as f:
        release = json.load(f)
    for segment in release["segments"]:
        if segment["kind"] == "artifacts":
            with open(os.path.join(bundle, *segment["path"].split("/")), encoding="utf-8") as f:
                for line in f:
                    record = json.loads(line)
                    if record.get("included"):
                        return record["edition_id"]
    raise RuntimeError("no included artifact in %s" % bundle)


def run(cmd, expect=0, **kw):
    r = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", **kw)
    if r.returncode != expect:
        raise RuntimeError("%s exited %s (expected %s): %s" % (" ".join(cmd[:4]), r.returncode, expect, (r.stderr or r.stdout).strip()[:400]))
    return r


def scenario(bin_path, work, schema=None):
    """End to end: package two releases, validate them independently, read them back."""
    results = []

    def record(name, ok, detail):
        results.append({"check": name, "ok": ok, "detail": detail})
        print("%s %s: %s" % ({True: "ok  ", False: "FAIL", None: "SKIP"}[ok], name, detail))

    eve = os.path.abspath(bin_path)
    lib = os.path.join(work, "demo", "library")
    run([eve, "demo", "--workdir", os.path.join(work, "demo")])
    ref = os.path.join(work, "reference")
    run([eve, "trust", "export", "--collection", "demo", "--output", ref, "--root", lib])
    trust = os.path.join(ref, "trust.json")
    first = os.path.join(work, "export-1")
    run([eve, "export", "--collection", "demo", "--output", first, "--root", lib])

    bag = os.path.join(work, "bag")
    run([eve, "package", "bagit", first, "--trust", trust, "--output", bag])
    record("BagIt bag of a verified bundle", *check_bag(bag))
    record("PREMIS record inside the bag", *check_premis(os.path.join(bag, "metadata", "premis.xml"), schema))
    premis = os.path.join(work, "premis.xml")
    run([eve, "package", "premis", first, "--trust", trust, "--output", premis])
    record("PREMIS record of a verified bundle", *check_premis(premis, schema))

    store = os.path.join(work, "ocfl")
    one = json.loads(run([eve, "--json", "package", "ocfl", first, "--trust", trust, "--storage-root", store]).stdout)
    # A second release: withdraw one edition, publish, export and deposit again.
    edition = included_edition(first)
    run([eve, "withdraw", edition, "--reason-code", "RIGHTS_WITHDRAWN", "--as", "ana-curator", "--root", lib])
    run([eve, "release", "create", "--collection", "demo", "--as", "ana-curator", "--root", lib])
    second = os.path.join(work, "export-2")
    run([eve, "export", "--collection", "demo", "--output", second, "--root", lib])
    two = json.loads(run([eve, "--json", "package", "ocfl", second, "--trust", trust, "--storage-root", store]).stdout)
    same = json.loads(run([eve, "--json", "package", "ocfl", second, "--trust", trust, "--storage-root", store]).stdout)
    record("OCFL versions follow releases", (one["head"], two["head"], same["outcome"]) == ("v1", "v2", "unchanged"),
           "v1 %s, v2 %s (%d new content files), repeat %s" % (one["outcome"], two["outcome"], two["new_content_files"], same["outcome"]))
    record("OCFL storage root and objects", *check_ocfl(store))
    extracted = os.path.join(work, "ocfl-head-by-ocfl-py")
    if sys.platform == "win32":
        record("head version read by ocfl-py verifies with 4eve", None, OCFL_PY_PLATFORM_GAP)
    else:
        try:
            extract_version(store, one["object_id"], two["head"], extracted)
            r = subprocess.run([eve, "verify", extracted, "--trust", trust], capture_output=True, text=True)
            record("head version read by ocfl-py verifies with 4eve", r.returncode == 0, "4eve verify exit %d" % r.returncode)
        except Exception as exc:  # noqa: BLE001 - recorded as a failed check
            record("head version read by ocfl-py verifies with 4eve", False, str(exc).split("\n")[0])
    v1 = os.path.join(work, "ocfl-v1")
    run([eve, "package", "checkout", "--storage-root", store, "--object-id", one["object_id"], "--object-version", "v1", "--output", v1])
    r = subprocess.run([eve, "verify", v1, "--trust", trust], capture_output=True, text=True)
    record("version v1 checked out by 4eve still verifies (the withdrawal applies only from v2)", r.returncode == 0, "4eve verify exit %d" % r.returncode)

    # The other direction: a bag made by bagit-python is imported, and a damaged one is refused.
    bagit = need("bagit")
    incoming = os.path.join(work, "incoming")
    shutil.copytree(os.path.join(REPO, "fixtures", "recovery"), incoming)
    bagit.make_bag(incoming, {"Source-Organization": "Example Archive (test)", "External-Identifier": "example-bag-1",
                              "Contact-Email": "someone@example.invalid"}, checksums=["sha256", "sha512"])
    damaged = os.path.join(work, "incoming-damaged")
    shutil.copytree(incoming, damaged)
    ws = os.path.join(work, "ws")
    run([eve, "init", "--root", ws, "--demo"])
    run([eve, "identity", "create", "cur", "--role", "curator", "--root", ws])
    run([eve, "collection", "create", "bags", "--title", "From bags", "--curator", "cur", "--root", ws])
    staged = json.loads(run([eve, "--json", "import", incoming, "--collection", "bags", "--stage", "--as", "cur", "--root", ws]).stdout)
    provenance = staged.get("provenance") or ""
    record("bag made by bagit-python imported after its manifests were checked", len(staged["staged"]) == 3 and "BagIt" in provenance
           and "example.invalid" not in provenance, "%d staged; provenance: %s" % (len(staged["staged"]), provenance))
    with open(os.path.join(damaged, "data", "lamp.txt"), "ab") as f:
        f.write(b"!")
    r = subprocess.run([eve, "import", damaged, "--collection", "bags", "--stage", "--as", "cur", "--root", ws], capture_output=True, text=True)
    record("a bag whose payload changed is refused", r.returncode != 0, "exit %d: %s" % (r.returncode, r.stderr.strip()[:160]))
    return results


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--premis-xsd", help="a local copy of the PREMIS 3.0 schema")
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("bag").add_argument("path")
    sub.add_parser("ocfl").add_argument("path")
    sub.add_parser("premis").add_argument("path")
    s = sub.add_parser("scenario")
    s.add_argument("--bin", required=True)
    s.add_argument("--work")
    s.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)
    try:
        print("validators: %s" % json.dumps(versions()))
        if args.cmd == "bag":
            ok, detail = check_bag(args.path)
        elif args.cmd == "ocfl":
            ok, detail = check_ocfl(args.path)
        elif args.cmd == "premis":
            ok, detail = check_premis(args.path, args.premis_xsd)
        else:
            work = args.work or tempfile.mkdtemp(prefix="4eve-interop-")
            try:
                results = scenario(args.bin, work, args.premis_xsd)
            finally:
                if not args.work:
                    shutil.rmtree(work, ignore_errors=True)
            failed = [r for r in results if r["ok"] is False]
            skipped = [r for r in results if r["ok"] is None]
            print("%d passed, %d failed, %d not run on this platform" % (len(results) - len(failed) - len(skipped), len(failed), len(skipped)))
            return 1 if failed else 0
        print({True: "ok   ", False: "FAIL ", None: "SKIP "}[ok] + detail)
        return 1 if ok is False else 0
    except Unavailable as exc:
        print("NOT RUN: %s" % exc, file=sys.stderr)
        return 3
    except RuntimeError as exc:
        print("FAIL %s" % exc, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
