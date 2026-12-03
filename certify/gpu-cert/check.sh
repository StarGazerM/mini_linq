#!/usr/bin/env bash
# Build the run certificate checker and assert that it is closed: no admitted
# proof, no axiom, and every `Print Assumptions` in check/Check.v reports
# "Closed under the global context" (certify/check.sh's criterion).
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.opam/default/bin:$PATH"
if opam switch list -s 2>/dev/null | grep -qx mini-linq; then
    run() { opam exec --switch=mini-linq -- "$@"; }
else
    run() { opam exec -- "$@"; }
fi

run dune build -j 4 gpu-cert

if grep -nE '^\s*(Axiom|Axioms|Parameter|Parameters|Conjecture)\b|\bAdmitted\.|\badmit\b' \
        gpu-cert/theories/*.v gpu-cert/extracted/*.v; then
    echo "gpu-cert: forbidden vernacular above" >&2
    exit 1
fi

out=$(run coqc -q -Q _build/default/theories MiniLinq -Q _build/default/parser MiniLinqParser \
    -Q _build/default/gpu-cert/theories MiniLinqGpuCert -o "$(mktemp -d)/Check.vo" gpu-cert/check/Check.v)
expected=$(grep -c '^Print Assumptions' gpu-cert/check/Check.v)
closed=$(grep -c 'Closed under the global context' <<<"$out" || true)
if [ "$closed" -ne "$expected" ]; then
    printf 'gpu-cert/check/Check.v: %s of %s results closed\n%s\n' "$closed" "$expected" "$out" >&2
    exit 1
fi
echo "gpu-cert: $closed of $expected results closed"
