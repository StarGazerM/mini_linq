#!/usr/bin/env bash
# Differential test of the extracted interpreters against the Rust oracles.
#
#   certify/diff.sh [FUZZ_SEEDS]        (default 1000)
#
# 1. builds certify (dune, opam switch mini-linq);
# 2. exports the testkit corpus with
#    `cargo run -p cq-testkit --example export_sexp -- OUT FUZZ_SEEDS`;
# 3. for every line `mode name input expected oracle` of OUT/manifest.tsv runs
#    `certify eval-<mode> input` and compares its answer set with `expected`.
# Exit status is nonzero on any mismatch or any certify failure.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(dirname "$here")"
seeds="${1:-1000}"
out="${CERTIFY_EXPORT:-$repo/target/certify-export}"
export PATH="$HOME/.opam/default/bin:$PATH"
# Builds hold the shared lock /tmp/mini_linq-cpu.lock, as in validate.sh.
lock=/tmp/mini_linq-cpu.lock

(cd "$here" && flock -s "$lock" opam exec --switch=mini-linq -- dune build -j 4 ./bin/certify.exe 2>&1 \
    | grep -v -e 'Closed under the global context' -e 'extraction' -e 'Extraction' \
              -e 'to set a different' -e '^"/' -e '^Use$' -e 'Warning: Setting' >&2 || true)
certify="$here/_build/default/bin/certify.exe"
[ -x "$certify" ] || { echo "certify was not built" >&2; exit 1; }

(cd "$repo" && flock -s "$lock" cargo run -q -p cq-testkit --example export_sexp -- "$out" "$seeds")

pass=0
fail=0
failures="$out/failures.txt"
: >"$failures"
while IFS=$'\t' read -r mode name input expected oracle; do
    actual="$out/cases/$name.$mode.$oracle.actual"
    if ! "$certify" "eval-$mode" "$out/$input" >"$actual" 2>"$actual.err"; then
        fail=$((fail + 1))
        printf '%s\t%s\t%s\tcertify failed: %s\n' "$mode" "$name" "$oracle" \
            "$(tr '\n' ' ' <"$actual.err")" >>"$failures"
        continue
    fi
    if cmp -s <(sort -u "$actual") <(sort -u "$out/$expected"); then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        printf '%s\t%s\t%s\tanswer sets differ (%s vs %s)\n' "$mode" "$name" "$oracle" \
            "$actual" "$out/$expected" >>"$failures"
    fi
done <"$out/manifest.tsv"

echo "certify diff: $pass agree, $fail disagree (export: $out)"
if [ "$fail" -ne 0 ]; then
    cat "$failures" >&2
    exit 1
fi
