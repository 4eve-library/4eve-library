#!/bin/sh
# Runs the README's shell exercises on a POSIX system and checks each documented exit code.
# Adaptations a script needs, and nothing else: servers are started in the background and
# stopped at the end instead of "leave running / second terminal"; the proposal id that the
# README writes as <proposal-id> is read from `proposal list --json`; ports are free ones.
#
# Usage: sh scripts/exercises/readme-posix.sh [WORK-DIR]
#   FOUR_EVE=path/to/4eve (default ./target/debug/4eve), PYTHON=python3, WEB=apps/web/out (optional)
set -eu

FOUR_EVE=${FOUR_EVE:-./target/debug/4eve}
PY=${PYTHON:-python3}
WORK=${1:-.demo/posix-$$}
if [ -e "$WORK" ]; then
    echo "$WORK already exists; choose a new directory" >&2
    exit 8
fi
mkdir -p "$WORK"
PASSED=0
FAILED=0
PIDS=""
cleanup() {
    for pid in $PIDS; do kill "$pid" 2>/dev/null || true; done
}
trap cleanup EXIT INT TERM

# expect CODE COMMAND...: run a documented command and compare its exit code.
expect() {
    want=$1
    shift
    set +e
    "$@" > "$WORK/last.out" 2> "$WORK/last.err"
    got=$?
    set -e
    if [ "$got" = "$want" ]; then
        PASSED=$((PASSED + 1))
        echo "ok   (exit $got) $*"
    else
        FAILED=$((FAILED + 1))
        echo "FAIL (exit $got, expected $want) $*"
        sed -n '1,15p' "$WORK/last.err"
    fi
}
free_port() { "$PY" -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()'; }
# wait_http URL: wait up to 20 s for a node to answer.
wait_http() {
    i=0
    until "$PY" -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=2)' "$1" 2>/dev/null; do
        i=$((i + 1))
        if [ "$i" -gt 40 ]; then
            echo "FAIL no answer from $1"
            FAILED=$((FAILED + 1))
            return 1
        fi
        sleep 0.5
    done
}

echo "== Five-minute local path"
W=$WORK/run
expect 0 "$FOUR_EVE" demo --workdir "$W"
expect 8 "$FOUR_EVE" demo --workdir "$W"
PORT=$(free_port)
if [ -n "${WEB:-}" ]; then
    "$FOUR_EVE" serve --root "$W/library" --web "$WEB" --listen "127.0.0.1:$PORT" > "$WORK/serve.log" 2>&1 &
else
    "$FOUR_EVE" serve --root "$W/library" --listen "127.0.0.1:$PORT" > "$WORK/serve.log" 2>&1 &
fi
PIDS="$PIDS $!"
wait_http "http://127.0.0.1:$PORT/api/v1/health" && expect 0 "$PY" -c 'import json, sys, urllib.request; h = json.load(urllib.request.urlopen(sys.argv[1])); sys.exit(0 if h["status"] in ("ok", "degraded") else 1)' "http://127.0.0.1:$PORT/api/v1/health"

echo "== First recovery exercise"
expect 4 "$FOUR_EVE" audit "$W/media/copy-a" --trust "$W/trusted-reference/trust.json"
expect 3 "$FOUR_EVE" audit "$W/media/copy-b" --trust "$W/trusted-reference/trust.json"
expect 0 "$FOUR_EVE" restore --source "$W/media/copy-a" --source "$W/media/copy-b" \
    --trust "$W/trusted-reference/trust.json" --output "$W/restored-again"
expect 0 "$PY" "$W/restored-again/recovery/four_eve_recovery.py" verify "$W/restored-again" \
    --trust "$W/trusted-reference/trust.json"
expect 0 "$FOUR_EVE" catalog build --root "$W/restored-again"
expect 0 "$FOUR_EVE" search river --root "$W/restored-again"
expect 0 "$FOUR_EVE" read River --purpose test --root "$W/restored-again"
grep -q "river" "$WORK/last.out" || { echo "FAIL River's text was not printed"; FAILED=$((FAILED + 1)); }

echo "== Stewardship exercise"
expect 0 "$FOUR_EVE" custody status --root "$W/library"
expect 0 "$FOUR_EVE" custody scrub --all --root "$W/library"
expect 0 "$FOUR_EVE" repair plan --collection demo --root "$W/library"
expect 0 "$FOUR_EVE" repair run --collection demo --as ana-curator --root "$W/library"
expect 0 "$FOUR_EVE" identity capabilities --root "$W/library"
expect 0 "$FOUR_EVE" identity create bea --role curator --root "$W/library"
expect 0 "$FOUR_EVE" collection handoff demo --to bea --as ana-curator --root "$W/library"
expect 0 "$FOUR_EVE" identity create cy --role curator --root "$W/library"
expect 0 "$FOUR_EVE" collection custodians demo --add cy --threshold 2 --as bea --root "$W/library"
expect 0 "$FOUR_EVE" --json proposal list --state open --root "$W/library"
PROPOSAL=$("$PY" -c 'import json, sys; d = json.load(open(sys.argv[1])); items = d if isinstance(d, list) else d.get("proposals", []); print(items[0]["proposal_id"])' "$WORK/last.out")
expect 0 "$FOUR_EVE" proposal sign "$PROPOSAL" --as cy --root "$W/library"

echo "== Federation exercise"
F=$WORK/federation
expect 0 "$FOUR_EVE" demo --workdir "$F/a"
expect 0 "$FOUR_EVE" trust export --collection demo --output "$F/reference" --root "$F/a/library"
PA=$(free_port)
"$FOUR_EVE" serve --root "$F/a/library" --share --listen "127.0.0.1:$PA" > "$WORK/serve-a.log" 2>&1 &
PIDS="$PIDS $!"
wait_http "http://127.0.0.1:$PA/bundle/v1"
expect 0 "$FOUR_EVE" init --demo --root "$F/b"
expect 0 "$FOUR_EVE" identity create olga --role operator --root "$F/b"
expect 0 "$FOUR_EVE" follow add --trust "$F/reference" --source "http://127.0.0.1:$PA/bundle/v1/demo" --name demo --as olga --sync --root "$F/b"
expect 0 "$FOUR_EVE" verify "$F/b/mirrors/demo" --trust "$F/reference"
expect 0 "$FOUR_EVE" sync --collection demo --dry-run --root "$F/b"
PB=$(free_port)
"$FOUR_EVE" serve --root "$F/b" --listen "127.0.0.1:$PB" > "$WORK/serve-b.log" 2>&1 &
PIDS="$PIDS $!"
wait_http "http://127.0.0.1:$PB/api/v1/health" && expect 0 "$PY" -c 'import json, sys, urllib.request; c = json.load(urllib.request.urlopen(sys.argv[1])); sys.exit(0 if c["catalogs"] or c.get("items") else 1)' "http://127.0.0.1:$PB/api/v1/catalogs"

echo "== Signed update exercise"
U=$WORK/updates
expect 0 "$FOUR_EVE" dist keygen --output "$U/keys/root.pk8"
expect 0 "$FOUR_EVE" dist keygen --output "$U/keys/release.pk8"
expect 0 "$FOUR_EVE" dist init "$U/repo" --root-key "$U/keys/root.pk8" --targets-key "$U/keys/release.pub.json" \
    --snapshot-key "$U/keys/release.pub.json" --timestamp-key "$U/keys/release.pub.json"
expect 0 "$FOUR_EVE" dist publish "$U/repo" --artifact "$FOUR_EVE" --version 0.1.1 --platform demo --recommend --key "$U/keys/release.pk8"
expect 0 "$FOUR_EVE" update check --repo "$U/repo" --trusted-root "$U/repo/metadata/1.root.json" --state "$U/client" --platform demo --installed 0.1.0
expect 0 "$FOUR_EVE" update fetch --repo "$U/repo" --trusted-root "$U/repo/metadata/1.root.json" --state "$U/client" --platform demo --installed 0.1.0 --output "$U/incoming/4eve"
expect 0 "$FOUR_EVE" dist status "$U/repo"
expect 0 cmp "$FOUR_EVE" "$U/incoming/4eve"

echo "== $(uname -srm): $PASSED passed, $FAILED failed"
[ "$FAILED" -eq 0 ]
