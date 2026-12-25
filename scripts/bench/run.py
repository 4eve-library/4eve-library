#!/usr/bin/env python3
"""Pilot benchmarks for 4Eve Library (BENCH-01) on a declared machine.

Builds a synthetic collection through the real workflow (import, explicit approval, signed
release, export), then measures catalog rebuild, search latency through the node (cold and
warm), a clean recovery from two incomplete copies to the first book read, CPU time, peak
memory and storage. Everything is synthetic and labeled so: generated texts and metadata, not
real books, one machine, simulated copies. Results go to WORK/bench-results.json.

  python scripts/bench/run.py --bin target/release/4eve --records 1000 --with-files --work DIR
  python scripts/bench/run.py --bin target/release/4eve --records 100000 --work DIR
  python scripts/bench/run.py --bin target/release/4eve --search-only DIR/export --trust DIR/reference/trust.json --work OUT

Peak memory and CPU per step need GNU time (/usr/bin/time, Linux); elsewhere only wall time.
"""

import argparse
import json
import os
import platform
import random
import shutil
import statistics
import subprocess
import sys
import time
import urllib.request

BATCH = 5000
WORDS_EN = ("river lamp shelf harbor winter garden letter archive bridge mountain lantern orchard meadow signal "
            "compass atlas journey island station theatre market chapel forest valley canal library mirror window "
            "season voyage ember thread quarry kettle saddle pocket ledger").split()
WORDS_RO = ("râu lampă raft port iarnă grădină scrisoare arhivă pod munte felinar livadă luncă semnal busolă "
            "călătorie insulă gară teatru piață capelă pădure vale bibliotecă oglindă fereastră anotimp "
            "țărm ștergar șură").split()
GIVEN = "Ana Mihai Elena Ioan Maria Radu Olga Petru Irina Victor Ilinca Șerban Ștefan Nora Paul Clara Tudor".split()
FAMILY = "Popescu Ionescu Munteanu Dumitrescu Stan Marin Florea Lungu Rusu Toma Constantin Mureșan Vlad Târgoveanu".split()
_rng = random.Random(7)
# Title words, Romanian words and names with and without diacritics, and a two-word query.
QUERIES = _rng.sample(WORDS_EN, 8) + _rng.sample(WORDS_RO, 4) + ["targu", "Târgoveanu", "stefan", "Ștefan", "river lamp", "gradina"]


def now_ms():
    return time.perf_counter() * 1000


def has_gnu_time():
    return sys.platform.startswith("linux") and os.path.exists("/usr/bin/time")


class Bench:
    def __init__(self, binary, work):
        self.bin = os.path.abspath(binary)
        self.work = work
        self.steps = []

    def run(self, name, args, check=True, quiet=True):
        cmd = [self.bin] + args
        measured = has_gnu_time()
        timing = os.path.join(self.work, ".time")
        if measured:
            cmd = ["/usr/bin/time", "-f", "%M %U %S", "-o", timing] + cmd
        t0 = now_ms()
        r = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
        wall = now_ms() - t0
        step = {"step": name, "wall_ms": round(wall, 1), "exit": r.returncode}
        if measured and os.path.exists(timing):
            with open(timing, encoding="utf-8") as f:
                parts = f.read().strip().split("\n")[-1].split()
            if len(parts) == 3:
                step.update(peak_rss_mb=round(int(parts[0]) / 1024, 1), cpu_s=round(float(parts[1]) + float(parts[2]), 2))
        self.steps.append(step)
        if not quiet:
            print("  %-40s %10.0f ms%s" % (name, wall, ("  peak %s MB" % step["peak_rss_mb"]) if "peak_rss_mb" in step else ""))
        if check and r.returncode != 0:
            raise SystemExit("%s failed (exit %d): %s" % (name, r.returncode, (r.stderr or r.stdout)[-600:]))
        return r


def title(rng, lang):
    words = WORDS_RO if lang == "ro" else WORDS_EN
    picked = rng.sample(words, rng.choice((1, 2, 2, 3, 3, 4)))
    return " ".join(w.capitalize() if i == 0 else w for i, w in enumerate(picked))


def text_body(rng, lang, size):
    words = WORDS_RO if lang == "ro" else WORDS_EN
    out, total = [], 0
    while total < size:
        line = " ".join(rng.choice(words) for _ in range(12)) + ".\n"
        out.append(line)
        total += len(line.encode("utf-8"))
    return "".join(out).encode("utf-8")


def make_dataset(root, records, with_files, seed=2026):
    """Deterministic synthetic import folders of at most BATCH editions each."""
    rng = random.Random(seed)
    batches = []
    composition = {"records": records, "languages": {"en": 0, "ro": 0}, "files": 0, "file_bytes": 0, "with_identifiers": 0}
    grants = [{"actions": ["hold", "copy", "preserve", "index", "display_metadata", "offline_export"], "audience": "public", "territories": ["*"]},
              {"actions": ["read", "download"], "audience": "public", "territories": ["*"], "purposes": ["test", "demo"]}]
    for start in range(0, records, BATCH):
        folder = os.path.join(root, "batch-%03d" % (start // BATCH))
        os.makedirs(folder, exist_ok=True)
        works, editions = [], []
        for i in range(start, min(records, start + BATCH)):
            lang = "ro" if rng.random() < 0.35 else "en"
            composition["languages"][lang] += 1
            name = "%s %s" % (rng.choice(GIVEN), rng.choice(FAMILY))
            t = title(rng, lang)
            works.append({"key": "w%06d" % i, "titles": [{"value": t, "lang": lang}], "contributors": [{"name": name, "role": "author"}], "original_language": lang})
            edition = {
                "key": "e%06d" % i, "work": "w%06d" % i, "title": t, "language": lang,
                "date": {"value": str(rng.randint(1800, 2025)), "precision": "year"}, "contributors": [{"name": name, "role": "author"}],
                "publisher": "Synthetic Benchmark Press", "files": [],
                "rights": {"basis": "test-only", "statement": "Synthetic benchmark record; test-only permission.", "license": "LicenseRef-4eve-test-only", "grants": grants},
            }
            if rng.random() < 0.3:
                composition["with_identifiers"] += 1
                edition["identifiers"] = [{"scheme": "isbn", "value": "978%010d" % rng.randrange(10 ** 10)}]
            if with_files:
                body = text_body(rng, lang, rng.randint(2_000, 20_000))
                fname = "e%06d.txt" % i
                with open(os.path.join(folder, fname), "wb") as f:
                    f.write(body)
                composition["files"] += 1
                composition["file_bytes"] += len(body)
                edition["files"] = [{"path": fname, "media_type": "text/plain; charset=utf-8", "role": "original", "label": fname, "text_access": "text"}]
            editions.append(edition)
        manifest = {"schema": "4eve.import/1",
                    "source": {"name": "4Eve synthetic benchmark", "terms": "Generated for benchmarking; test-only.", "provenance": "scripts/bench/run.py seed %d" % seed},
                    "works": works, "editions": editions}
        with open(os.path.join(folder, "4eve-import.json"), "w", encoding="utf-8") as f:
            json.dump(manifest, f, ensure_ascii=False)
        batches.append(folder)
    return batches, composition


def tree_bytes(path):
    total = 0
    for base, _dirs, files in os.walk(path):
        for name in files:
            total += os.path.getsize(os.path.join(base, name))
    return total


def percentile(values, p):
    ordered = sorted(values)
    k = (len(ordered) - 1) * p / 100
    lo, hi = int(k), min(int(k) + 1, len(ordered) - 1)
    return ordered[lo] + (ordered[hi] - ordered[lo]) * (k - lo)


def distribution(values):
    return {"n": len(values), "p50_ms": round(percentile(values, 50), 2), "p95_ms": round(percentile(values, 95), 2),
            "p99_ms": round(percentile(values, 99), 2), "max_ms": round(max(values), 2), "mean_ms": round(statistics.mean(values), 2)}


def search_latencies(bench, bundle, trust, queries, rounds):
    """Search through the node's API: the first answer to each query after a cold start, then
    warm rounds over the same queries (one client, sequential requests)."""
    proc = subprocess.Popen([bench.bin, "--json", "serve", "--root", bundle, "--trust", trust, "--listen", "127.0.0.1:0"],
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    try:
        return measure_node(proc, queries, rounds)
    finally:
        # Never leave the node running, also when a request fails.
        proc.terminate()
        try:
            proc.wait(timeout=30)
        except subprocess.TimeoutExpired:
            proc.kill()


def measure_node(proc, queries, rounds):
    t0 = now_ms()
    text = ""
    info = None
    for line in proc.stdout:
        text += line
        try:
            info = json.loads(text)
            break
        except ValueError:
            continue
    startup = now_ms() - t0
    url = "%s/api/v1/catalogs/%s/search" % (info["listening"], info["catalogs"][0])

    def ask(q):
        body = json.dumps({"query": q, "page_size": 20}).encode("utf-8")
        req = urllib.request.Request(url, data=body, headers={"content-type": "application/json"}, method="POST")
        t = now_ms()
        with urllib.request.urlopen(req) as r:
            data = json.loads(r.read())
        return now_ms() - t, data.get("total_editions", 0)

    cold, warm, hits, per_query = [], [], {}, {q: [] for q in queries}
    for q in queries:
        ms, n = ask(q)
        cold.append(ms)
        hits[q] = n
    for _ in range(rounds):
        for q in queries:
            ms = ask(q)[0]
            warm.append(ms)
            per_query[q].append(ms)
    peak = None
    if sys.platform.startswith("linux"):
        with open("/proc/%d/status" % proc.pid, encoding="utf-8") as f:
            for line in f:
                if line.startswith("VmHWM:"):
                    peak = round(int(line.split()[1]) / 1024, 1)
    return {"node_start_to_listening_ms": round(startup, 1), "cold_first_query": distribution(cold), "warm": distribution(warm),
            "queries": queries, "warm_rounds": rounds, "node_peak_rss_mb": peak, "hits": hits,
            "warm_p50_ms_by_query": {q: round(percentile(v, 50), 2) for q, v in per_query.items()}}


def machine():
    info = {"os": platform.platform(), "python": platform.python_version(), "cpu": platform.processor() or platform.machine(), "logical_cpus": os.cpu_count()}
    if os.path.exists("/proc/cpuinfo"):
        with open("/proc/cpuinfo", encoding="utf-8") as f:
            for line in f:
                if line.startswith("model name"):
                    info["cpu"] = line.split(":", 1)[1].strip()
                    break
    if os.path.exists("/proc/meminfo"):
        with open("/proc/meminfo", encoding="utf-8") as f:
            info["memory_gb"] = round(int(f.readline().split()[1]) / 1024 / 1024, 1)
    return info


def main():
    ap = argparse.ArgumentParser(description="4Eve Library pilot benchmarks (synthetic data)")
    ap.add_argument("--bin", required=True)
    ap.add_argument("--records", type=int, default=1000)
    ap.add_argument("--with-files", action="store_true", help="one generated text file per record")
    ap.add_argument("--work", required=True, help="a new directory")
    ap.add_argument("--rounds", type=int, default=20, help="warm rounds over the query set")
    ap.add_argument("--search-only", metavar="EXPORT", help="only measure search on an existing export (with --trust)")
    ap.add_argument("--trust", help="trust reference of the export, for --search-only")
    args = ap.parse_args()
    if args.search_only:
        if not args.trust:
            raise SystemExit("--search-only needs --trust")
        os.makedirs(args.work, exist_ok=True)
        b = Bench(args.bin, args.work)
        version = subprocess.run([b.bin, "--version"], capture_output=True, text=True).stdout.strip()
        search = search_latencies(b, args.search_only, args.trust, QUERIES, args.rounds)
        print("search only (%s): warm p50 %.1f ms, p95 %.1f ms, p99 %.1f ms (%d requests); first answers p95 %.1f ms" % (
            version, search["warm"]["p50_ms"], search["warm"]["p95_ms"], search["warm"]["p99_ms"], search["warm"]["n"], search["cold_first_query"]["p95_ms"]))
        for q, ms in search["warm_p50_ms_by_query"].items():
            print("  %-14s %8.1f ms  (%d hits)" % (q, ms, search["hits"][q]))
        out = {"schema": "4eve.benchmark-search/1", "label": "SYNTHETIC", "software": version, "machine": machine(), "export": args.search_only, "search": search}
        with open(os.path.join(args.work, "search-results.json"), "w", encoding="utf-8") as f:
            json.dump(out, f, indent=2, ensure_ascii=False)
        return
    if os.path.exists(args.work) and os.listdir(args.work):
        raise SystemExit("%s is not empty" % args.work)
    os.makedirs(args.work, exist_ok=True)
    b = Bench(args.bin, args.work)
    version = subprocess.run([b.bin, "--version"], capture_output=True, text=True).stdout.strip()
    print("4Eve pilot benchmark: %d records%s, %s" % (args.records, " with files" if args.with_files else " (metadata only)", version))
    t0 = now_ms()
    batches, composition = make_dataset(os.path.join(args.work, "dataset"), args.records, args.with_files)
    generate_ms = now_ms() - t0
    ws = os.path.join(args.work, "ws")
    b.run("init", ["init", "--root", ws, "--demo"])
    b.run("identity (curator)", ["identity", "create", "cur", "--role", "curator", "--root", ws])
    b.run("identity (reviewer)", ["identity", "create", "rev", "--role", "rights-reviewer", "--root", ws])
    b.run("collection", ["collection", "create", "bench", "--title", "Synthetic benchmark", "--curator", "cur", "--root", ws])
    item_ids = []
    import_ms = 0.0
    for i, folder in enumerate(batches):
        r = b.run("import batch %d" % i, ["--json", "import", folder, "--collection", "bench", "--stage", "--as", "cur", "--root", ws])
        import_ms += b.steps[-1]["wall_ms"]
        item_ids += [s["item_id"] for s in json.loads(r.stdout)["staged"]]
    print("  %-40s %10.0f ms (%d items)" % ("import (all batches)", import_ms, len(item_ids)))
    approve_ms = 0.0
    for i in range(0, len(item_ids), 400):
        b.run("approve %d" % i, ["review", "approve"] + item_ids[i:i + 400] + ["--as", "rev", "--reason", "Synthetic benchmark data", "--root", ws])
        approve_ms += b.steps[-1]["wall_ms"]
    print("  %-40s %10.0f ms" % ("explicit approval (all items)", approve_ms))
    b.run("release create (sign)", ["release", "create", "--collection", "bench", "--as", "cur", "--root", ws], quiet=False)
    ref = os.path.join(args.work, "reference")
    b.run("trust export", ["trust", "export", "--collection", "bench", "--output", ref, "--root", ws])
    trust = os.path.join(ref, "trust.json")
    export = os.path.join(args.work, "export")
    b.run("export", ["export", "--collection", "bench", "--output", export, "--root", ws], quiet=False)
    b.run("verify export (full read)", ["verify", export, "--trust", trust], quiet=False)
    b.run("catalog build", ["catalog", "build", "--root", export, "--trust", trust], quiet=False)
    shutil.rmtree(os.path.join(export, "local", "index"), ignore_errors=True)
    b.run("catalog rebuild after deleting the index", ["catalog", "build", "--root", export, "--trust", trust], quiet=False)

    search = search_latencies(b, export, trust, QUERIES, args.rounds)
    print("  search warm p50 %.1f ms, p95 %.1f ms, p99 %.1f ms (%d requests); first answers p95 %.1f ms" % (
        search["warm"]["p50_ms"], search["warm"]["p95_ms"], search["warm"]["p99_ms"], search["warm"]["n"], search["cold_first_query"]["p95_ms"]))

    recovery = None
    if args.with_files:
        a, c = os.path.join(args.work, "copy-a"), os.path.join(args.work, "copy-b")
        shutil.copytree(export, a, ignore=shutil.ignore_patterns("local"))
        shutil.copytree(export, c, ignore=shutil.ignore_patterns("local"))
        objects = sorted(os.path.relpath(os.path.join(d, f), a) for d, _, fs in os.walk(os.path.join(a, "objects")) for f in fs)
        for i, rel in enumerate(objects):
            os.remove(os.path.join(a if i % 2 == 0 else c, rel))
        restored = os.path.join(args.work, "restored")
        start = now_ms()
        b.run("restore from two incomplete copies", ["restore", "--source", a, "--source", c, "--trust", trust, "--output", restored], quiet=False)
        b.run("catalog build on the restored copy", ["catalog", "build", "--root", restored], quiet=False)
        hit = json.loads(b.run("search the restored copy", ["--json", "search", WORDS_EN[0], "--root", restored]).stdout)
        edition = hit["groups"][0]["editions"][0]["edition_id"]
        b.run("read the first book", ["read", edition, "--purpose", "test", "--root", restored], quiet=False)
        recovery = {"objects": len(objects), "missing_from_each_copy": "half (alternating)", "first_book_ms": round(now_ms() - start, 1)}
        print("  clean recovery to the first book read: %.1f s" % (recovery["first_book_ms"] / 1000))

    results = {
        "schema": "4eve.benchmark/1",
        "label": "SYNTHETIC: generated texts and metadata on one machine; not a physical restoration and not real books",
        "software": version,
        "machine": machine(),
        "dataset": dict(composition, batches=len(batches), generate_ms=round(generate_ms, 1)),
        "totals_ms": {"import": round(import_ms, 1), "approval": round(approve_ms, 1)},
        "steps": b.steps,
        "search": search,
        "recovery": recovery,
        "storage_bytes": {"workspace": tree_bytes(ws), "export": tree_bytes(export), "index": tree_bytes(os.path.join(export, "local", "index"))},
        "measured_with": "GNU time (peak RSS, CPU per command) and wall clock" if has_gnu_time() else "wall clock only",
    }
    with open(os.path.join(args.work, "bench-results.json"), "w", encoding="utf-8") as f:
        json.dump(results, f, indent=2, ensure_ascii=False)
    print("results: %s" % os.path.join(args.work, "bench-results.json"))


if __name__ == "__main__":
    main()
