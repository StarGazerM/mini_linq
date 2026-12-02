#!/usr/bin/env bash
# Run the verified RA′ validator over real planner outputs.
#
#   certify/validate.sh [FUZZ_SEEDS]        (default 20)
#
# 1. builds certify (dune, opam switch mini-linq);
# 2. exports CQ_NF and the RA′ of every planner with
#    `cargo run -p cq-planners --example certify_export -- OUT FUZZ_SEEDS`
#    (OUT/manifest.tsv: name planner cq ra rust_verdict rust_detail);
# 3. runs `certify ra-validate cq ra` on every exported plan and reports, per
#    planner, accepted / rejected / out-of-fragment, every plan the Rust
#    checker accepts and certify rejects (incompleteness), and every plan
#    certify accepts and the Rust checker rejects;
# 4. for every accepted plan, compares `certify eval-ra` with `certify eval-cq`
#    on the exported data (a consistency check of the export and decoder);
# 5. reads every plan's token text back with `certify ra-text-check` and
#    reports any plan whose token-text reading differs from its document.
# Each certify call is bounded by CERTIFY_TIMEOUT (default 60 s).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(dirname "$here")"
seeds="${1:-20}"
out="${CERTIFY_VALIDATE:-$repo/target/certify-validate}"
limit="${CERTIFY_TIMEOUT:-60}"
export PATH="$HOME/.opam/default/bin:$PATH"
export CARGO_BUILD_JOBS=4

(cd "$here" && opam exec --switch=mini-linq -- dune build -j 4 ./bin/certify.exe 2>&1 \
    | grep -v -e 'Closed under the global context' -e 'xtraction' -e 'to set a different' \
              -e '^"/' -e '^Use$' -e 'Warning: Setting' -e 'large numbers' -e 'Init.Nat.of_num_uint' \
              -e 'Validate.v", line' >&2 || true)
certify="$here/_build/default/bin/certify.exe"
[ -x "$certify" ] || { echo "certify was not built" >&2; exit 1; }

(cd "$repo" && cargo run -q -p cq-planners --example certify_export -- "$out" "$seeds")

results="$out/results.tsv"
: >"$results"
while IFS=$'\t' read -r name planner cq ra rust detail; do
    # Each run is bounded: a timeout is incomplete, never an accept.
    if reason=$(timeout "$limit" "$certify" ra-validate "$out/$cq" "$out/$ra" 2>&1 >/dev/null); then
        verdict=accept; reason=""
        a=$(timeout "$limit" "$certify" eval-ra "$out/$ra" 2>&1 | sort -u || true)
        b=$(timeout "$limit" "$certify" eval-cq "$out/$cq" 2>&1 | sort -u || true)
        [ "$a" = "$b" ] && answers=same || answers=DIFFER
    else
        status=$?
        case "$status" in
            1) verdict=reject ;;
            124) verdict=timeout; reason="timeout after ${limit}s" ;;
            *) verdict=malformed ;;
        esac
        reason="${reason#certify: }"; reason="${reason#rejected: }"; answers=-
    fi
    if text=$(timeout "$limit" "$certify" ra-text-check "$out/${ra%.sexp}.tokens" "$out/$ra" 2>&1); then
        text=equal
    else
        text="text-$?: ${text#certify: }"
    fi
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$planner" "$rust" "$verdict" "$answers" "$reason" "$text" >>"$results"
done <"$out/manifest.tsv"

echo "== per planner: accepted / rejected / timeout / malformed / out-of-fragment"
planners=$(cut -f2 "$out/manifest.tsv" | sort -u)
printf '%-26s %8s %8s %8s %9s %15s\n' planner accepted rejected timeout malformed out-of-fragment
for p in $planners; do
    acc=$(awk -F'\t' -v p="$p" '$2==p && $4=="accept"' "$results" | wc -l)
    rej=$(awk -F'\t' -v p="$p" '$2==p && $4=="reject"' "$results" | wc -l)
    tmo=$(awk -F'\t' -v p="$p" '$2==p && $4=="timeout"' "$results" | wc -l)
    mal=$(awk -F'\t' -v p="$p" '$2==p && $4=="malformed"' "$results" | wc -l)
    oof=$(awk -F'\t' -v p="$p" '$2==p || $2=="*"' "$out/unsupported.tsv" | wc -l)
    printf '%-26s %8d %8d %8d %9d %15d\n' "$p" "$acc" "$rej" "$tmo" "$mal" "$oof"
done
echo "== totals"
awk -F'\t' '{n[$4]++} END {for (k in n) print k, n[k]}' "$results"
echo "== out-of-fragment reasons"
cut -f3 "$out/unsupported.tsv" | sort | uniq -c
echo "== Rust accepts, certify rejects (incompleteness), by reason"
awk -F'\t' '$3=="accept" && $4!="accept" {print $6}' "$results" | sort | uniq -c
echo "== certify accepts, Rust rejects"
awk -F'\t' '$3=="reject" && $4=="accept"' "$results"
echo "== accepted plans whose eval-ra and eval-cq answers differ"
awk -F'\t' '$5=="DIFFER"' "$results"
echo "== token text: plans whose reading differs from the document"
awk -F'\t' '$7!="equal"' "$results"
echo "token text read as the document: $(awk -F'\t' '$7=="equal"' "$results" | wc -l) of $(wc -l <"$results")"
echo "results: $results"
