#!/usr/bin/env python3
"""Peak memory of `4eve release create` on one prepared workspace, to compare two builds.

    python scripts/bench/release_memory.py prepare --bin BIN --records 100000 --work DIR
    python scripts/bench/release_memory.py measure --bin BIN --work DIR --label before
    python scripts/bench/release_memory.py measure --bin OTHER --work DIR --label after

`prepare` generates the synthetic dataset of run.py, imports it, approves every item and keeps a
snapshot of the workspace. `measure` signs the first release on a fresh copy of that snapshot
under GNU time, with a fixed clock, so that two builds can be compared on the same workspace:
the release digests are equal when both builds write the same bytes. Linux only (GNU time).
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import run as bench  # noqa: E402  (the dataset generator of the pilot benchmarks)

SIMULATED = "2027-06-01T00:00:00Z"


def cli(binary, args):
    r = subprocess.run([binary] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if r.returncode != 0:
        raise SystemExit("%s failed (%d): %s" % (" ".join(args[:3]), r.returncode, r.stderr[-2000:]))
    return r.stdout


def prepare(binary, records, work):
    os.makedirs(work, exist_ok=False)
    start = time.time()
    batches, composition = bench.make_dataset(os.path.join(work, "dataset"), records, False)
    ws = os.path.join(work, "ws")
    cli(binary, ["init", "--root", ws, "--demo"])
    cli(binary, ["identity", "create", "cur", "--role", "curator", "--root", ws])
    cli(binary, ["identity", "create", "rev", "--role", "rights-reviewer", "--root", ws])
    cli(binary, ["collection", "create", "bench", "--title", "Synthetic benchmark", "--curator", "cur", "--root", ws])
    items = []
    for folder in batches:
        staged = json.loads(cli(binary, ["--json", "import", folder, "--collection", "bench", "--stage", "--as", "cur", "--root", ws]))["staged"]
        items += [s["item_id"] for s in staged]
    for i in range(0, len(items), 400):
        cli(binary, ["review", "approve"] + items[i:i + 400] + ["--as", "rev", "--reason", "Synthetic benchmark data", "--root", ws])
    shutil.copytree(ws, os.path.join(work, "snapshot"), symlinks=True)
    print(json.dumps(dict(composition, items=len(items), prepare_s=round(time.time() - start))))


def measure(binary, work, label):
    if not os.path.exists("/usr/bin/time"):
        raise SystemExit("GNU time (/usr/bin/time) is needed to measure peak memory")
    ws = os.path.join(work, "ws-" + label)
    if os.path.exists(ws):
        shutil.rmtree(ws)
    shutil.copytree(os.path.join(work, "snapshot"), ws, symlinks=True)
    timing = os.path.join(work, "timing-" + label)
    env = dict(os.environ, FOUR_EVE_SIMULATED_TIME=SIMULATED)
    start = time.time()
    out = subprocess.run(["/usr/bin/time", "-f", "%M %U %S", "-o", timing, binary, "--json", "release", "create", "--collection", "bench", "--as", "cur", "--root", ws],
                         capture_output=True, text=True, encoding="utf-8", errors="replace", env=env)
    wall = time.time() - start
    if out.returncode != 0:
        raise SystemExit("release create failed: " + out.stderr[-2000:])
    peak_kb, user, system = open(timing, encoding="utf-8").read().split()[-3:]
    summary = json.loads(out.stdout)
    release = summary.get("release", summary)
    result = {"schema": "4eve.benchmark-release-memory/1", "label": label, "software": cli(binary, ["--version"]).strip(), "peak_mb": round(int(peak_kb) / 1024),
              "wall_s": round(wall, 1), "cpu_s": round(float(user) + float(system), 1), "sha256": release.get("sha256"), "editions": release.get("editions")}
    print(json.dumps(result))
    with open(os.path.join(work, "result-" + label + ".json"), "w", encoding="utf-8") as f:
        json.dump(result, f, indent=2)


def main():
    ap = argparse.ArgumentParser(description="Peak memory of release create on one prepared workspace (synthetic data)")
    ap.add_argument("step", choices=["prepare", "measure"])
    ap.add_argument("--bin", required=True)
    ap.add_argument("--work", required=True, help="prepare: a new directory; measure: the prepared one")
    ap.add_argument("--records", type=int, default=100000)
    ap.add_argument("--label", default="run")
    args = ap.parse_args()
    if args.step == "prepare":
        prepare(args.bin, args.records, args.work)
    else:
        measure(args.bin, args.work, args.label)


if __name__ == "__main__":
    main()
