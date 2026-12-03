#!/usr/bin/env bash
# Run every proof about the runtime (runtime/cq-storage and the cq-load
# dictionary): the transcription check, the Verus proofs in
# runtime/verify/verus and the Kani harnesses in runtime/verify/kani.
#
#   runtime/verify.sh                 everything
#   runtime/verify.sh FILTER...       only Kani harnesses matching a filter
#
# Prints one row per check: tool, name, result, seconds. Exits nonzero when
# any check fails. Nothing here builds or runs code that ships: the Kani
# crate is its own workspace and the Verus files are standalone.
#
# Environment: VERUS (default ~/.local/bin/verus), KANI_JOBS (4),
# KANI_TIMEOUT (per harness, 100m: the membership harnesses need 290-440 s of
# CBMC alone and more under cpu-hold's nice 10 / hold freezes), KANI_MEMORY_KB (virtual memory per CBMC
# process, 8000000), VERIFY_OUT (logs; /data/tmp-targets/certify-verify),
# CARGO_TARGET_DIR (/data/tmp-targets/certify-kani). Heavy: run it under the
# CPU set you are allowed (taskset applies to every child).
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${VERIFY_OUT:-/data/tmp-targets/certify-verify}
VERUS=${VERUS:-$HOME/.local/bin/verus}
mkdir -p "$OUT"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-/data/tmp-targets/certify-kani}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4}
export CARGO_NET_OFFLINE=true
status=0
started=$(date +%s)
rows="$OUT/results.tsv"
: >"$rows"

python3 "$ROOT/runtime/verify/report.py" transcription "$ROOT" | tee -a "$rows" || status=1

if [ $# -eq 0 ]; then
    for proof in "$ROOT"/runtime/verify/verus/*.rs; do
        name=$(basename "$proof" .rs)
        log="$OUT/verus-$name.log"
        start=$(date +%s.%N)
        "$VERUS" --triggers-mode silent "$proof" >"$log" 2>&1
        code=$?
        seconds=$(echo "$(date +%s.%N) - $start" | bc)
        summary=$(grep -o "verification results:: [0-9]* verified, [0-9]* errors" "$log" | tail -1)
        if [ $code -eq 0 ] && echo "$summary" | grep -q ", 0 errors"; then
            result="VERIFIED (${summary#verification results:: })"
        else
            result="FAILED (${summary:-see $log})"
            status=1
        fi
        printf 'verus\t%s\t%s\t%.2f\n' "$name" "$result" "$seconds" | tee -a "$rows"
    done
fi

filters=()
for filter in "$@"; do
    filters+=(--harness "$filter")
done
log="$OUT/kani.log"
(
    ulimit -v "${KANI_MEMORY_KB:-8000000}"
    cd "$ROOT/runtime/verify/kani" &&
        cargo kani -j "${KANI_JOBS:-4}" --output-format terse \
            -Z unstable-options --harness-timeout "${KANI_TIMEOUT:-100m}" "${filters[@]}"
) >"$log" 2>&1
python3 "$ROOT/runtime/verify/report.py" kani "$log" | tee -a "$rows" || status=1
grep -q "Complete - .* 0 failures" "$log" || status=1

awk -F'\t' '$4 ~ /^[0-9.]+$/ { sum += $4; n++ } END { printf "total\t%d checks timed\t%.2f s summed\t", n, sum }' "$rows"
echo "$(($(date +%s) - started)) s wall"
echo "rows: $rows; logs: $OUT" >&2
exit $status
