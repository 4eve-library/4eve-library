#!/bin/sh
# Restore exercise (scenario A14): rebuild a collection from incomplete copies using only the
# documented tools (recovery/RECOVERY.txt), on whatever machine runs this script, and record
# the machine, elapsed times, verified counts, missing objects and deviations.
#
# Usage:
#   sh scripts/exercises/restore-exercise.sh COPIES-DIR TRUST.json FINGERPRINT WORK-DIR [TOOL.py]
#
# COPIES-DIR holds one folder per copy (for example copy-a, copy-b, copy-c-tampered).
# FINGERPRINT is the trust reference's published SHA-256, obtained separately.
# WORK-DIR must not exist; everything is written there and nothing else is changed.
# TOOL.py defaults to this repository's tools/recovery/four_eve_recovery.py, a copy obtained
# independently of the copies being restored (never run programs that arrive only on media).
# If a `4eve` binary is on PATH it is exercised too and compared with the independent tool.
set -eu

if [ "$#" -lt 4 ]; then
    sed -n '2,15p' "$0"
    exit 2
fi
COPIES=$1
TRUST=$2
FINGERPRINT=$3
WORK=$4
HERE=$(cd "$(dirname "$0")" && pwd)
TOOL=${5:-"$HERE/../../tools/recovery/four_eve_recovery.py"}
PY=${PYTHON:-python3}

if [ -e "$WORK" ]; then
    echo "WORK-DIR $WORK already exists; choose a new one" >&2
    exit 8
fi
mkdir -p "$WORK"
LOG="$WORK/exercise.log"
DEVIATIONS="$WORK/deviations.txt"
: > "$DEVIATIONS"
: > "$WORK/steps.tsv"

now_ms() { "$PY" -c 'import time; print(int(time.time() * 1000))'; }
say() { printf '%s\n' "$*" | tee -a "$LOG"; }
deviation() { printf '%s\n' "$*" >> "$DEVIATIONS"; say "DEVIATION: $*"; }
# run NAME COMMAND...: run, keep output, record exit code and elapsed milliseconds.
# (POSIX sh has no local variables: the step_ prefix keeps callers' variables intact.)
run() {
    step_name=$1
    shift
    step_start=$(now_ms)
    set +e
    "$@" > "$WORK/$step_name.out" 2> "$WORK/$step_name.err"
    step_code=$?
    set -e
    step_end=$(now_ms)
    printf '%s\t%s\t%s\n' "$step_name" "$step_code" "$((step_end - step_start))" >> "$WORK/steps.tsv"
    say "step $step_name: exit $step_code in $((step_end - step_start)) ms"
    return 0
}
code_of() { awk -F '\t' -v n="$1" '$1 == n { c = $2 } END { print c }' "$WORK/steps.tsv"; }

START=$(now_ms)
say "4Eve Library restore exercise (A14)"
say "started: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
say "machine: $(uname -srm)"
if [ -r /proc/cpuinfo ]; then
    say "cpu: $(awk -F': ' '/model name/ { print $2; exit }' /proc/cpuinfo) ($(getconf _NPROCESSORS_ONLN 2>/dev/null || echo '?') online)"
elif command -v sysctl >/dev/null 2>&1; then
    say "cpu: $(sysctl -n machdep.cpu.brand_string 2>/dev/null || echo unknown)"
fi
say "python: $("$PY" -c 'import sys; print(sys.version.split()[0])') cryptography: $("$PY" -c 'import cryptography; print(cryptography.__version__)' 2>/dev/null || echo 'MISSING (signatures cannot be checked)')"
say "tool: $TOOL sha256 $("$PY" -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$TOOL")"

# 1. Check the trusted reference against its separately published fingerprint.
run fingerprint "$PY" "$TOOL" fingerprint "$TRUST"
if [ "$(cat "$WORK/fingerprint.out")" != "$FINGERPRINT" ]; then
    say "STOP: the trust reference does not match the published fingerprint"
    exit 3
fi
say "trust reference fingerprint matches"

# 2. Verify each copy (read-only).
SOURCES=""
for copy in "$COPIES"/*/; do
    copy=${copy%/}
    name=$(basename "$copy")
    run "verify-$name" "$PY" "$TOOL" verify "$copy" --trust "$TRUST" --json
    outcome=$("$PY" -c 'import json,sys; print(json.load(open(sys.argv[1]))["outcome"])' "$WORK/verify-$name.out" 2>/dev/null || echo unreadable)
    say "  $name: $outcome"
    SOURCES="$SOURCES --source $copy"
done

# 3. Restore from all copies with the independent tool; 4. verify; 5. read the first book.
# shellcheck disable=SC2086
run restore "$PY" "$TOOL" restore $SOURCES --trust "$TRUST" --output "$WORK/restored" --json
if [ "$(code_of restore)" != "0" ]; then
    deviation "the independent restore exited $(code_of restore); see restore.err"
fi
run verify-restored "$PY" "$TOOL" verify "$WORK/restored" --trust "$TRUST" --json
run list "$PY" "$TOOL" list "$WORK/restored" --trust "$TRUST"
FIRST=$(awk 'NR == 1 { print $1 }' "$WORK/list.out")
run read-first "$PY" "$TOOL" read "$WORK/restored" "$FIRST" --trust "$TRUST"
FIRST_BOOK_MS=$(($(now_ms) - START))
if [ "$(code_of read-first)" != "0" ]; then
    deviation "the first book ($FIRST) could not be read"
fi
say "first book: $(head -n 1 "$WORK/read-first.out") after $FIRST_BOOK_MS ms"

# 6. The 4eve tool, when installed: the same restore, verification and a rebuilt search index.
if command -v 4eve >/dev/null 2>&1; then
    say "4eve: $(4eve --version 2>/dev/null || echo present)"
    # shellcheck disable=SC2086
    run cli-restore 4eve --json restore $SOURCES --trust "$TRUST" --output "$WORK/restored-cli"
    run cli-verify 4eve --json verify "$WORK/restored-cli" --trust "$TRUST"
    run cli-catalog 4eve catalog build --root "$WORK/restored-cli" --trust "$TRUST"
    run cli-search 4eve --json search river --root "$WORK/restored-cli"
    "$PY" - "$WORK/restored" "$WORK/restored-cli" > "$WORK/compare.out" <<'EOF'
import hashlib, os, sys
def digests(root):
    out = {}
    for base, _dirs, names in os.walk(root):
        for n in names:
            rel = os.path.relpath(os.path.join(base, n), root).replace(os.sep, "/")
            if rel != "format.json" and not rel.startswith("local/"):
                out[rel] = hashlib.sha256(open(os.path.join(base, n), "rb").read()).hexdigest()
    return out
a, b = digests(sys.argv[1]), digests(sys.argv[2])
print("identical" if a == b else "differ: %s" % sorted(k for k in set(a) | set(b) if a.get(k) != b.get(k)))
EOF
    say "independent and 4eve restores: $(cat "$WORK/compare.out")"
    [ "$(cat "$WORK/compare.out")" = "identical" ] || deviation "the two restores differ"
else
    say "4eve: not on PATH (only the independent tool was exercised)"
fi

TOTAL_MS=$(($(now_ms) - START))
"$PY" - "$WORK" "$TOTAL_MS" "$FIRST_BOOK_MS" > "$WORK/exercise.json" <<'EOF'
import json, os, sys
work, total, first = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
steps = []
for line in open(os.path.join(work, "steps.tsv"), encoding="utf-8"):
    name, code, ms = line.rstrip("\n").split("\t")
    steps.append({"step": name, "exit": int(code), "elapsed_ms": int(ms)})
def load(name):
    try:
        return json.load(open(os.path.join(work, name + ".out"), encoding="utf-8"))
    except (OSError, ValueError):
        return None
restore, check = load("restore"), load("verify-restored")
copies = {s["step"][len("verify-"):]: (load(s["step"]) or {}).get("outcome") for s in steps
          if s["step"].startswith("verify-") and s["step"] != "verify-restored"}
print(json.dumps({
    "schema": "4eve.restore-exercise/1",
    "environment": open(os.path.join(work, "exercise.log"), encoding="utf-8").read().splitlines()[1:6],
    "copies": copies,
    "restore_outcome": restore and restore.get("outcome"),
    "sources": restore and [{"label": s["label"], "path": s["path"], "inventory": s["inventory"]} for s in restore["sources"]],
    "objects_restored": restore and restore.get("objects_restored"),
    "bytes_restored": restore and restore.get("bytes_restored"),
    "missing": restore and restore.get("missing"),
    "final_verification": check and check.get("outcome"),
    "counts": check and check.get("counts"),
    "first_book_ms": first,
    "total_ms": total,
    "steps": steps,
    "deviations": open(os.path.join(work, "deviations.txt"), encoding="utf-8").read().splitlines(),
}, indent=2))
EOF
say "total: $TOTAL_MS ms; summary in $WORK/exercise.json"
if [ -s "$DEVIATIONS" ]; then
    exit 4
fi
