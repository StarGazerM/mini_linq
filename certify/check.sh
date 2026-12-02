#!/usr/bin/env bash
# Build the certify development and assert that it is closed: no admitted
# proof, no axiom, and every `Print Assumptions` in check/Check.v reports
# "Closed under the global context" (the same criterion as
# doc/formal/proofs/check.sh).
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.opam/default/bin:$PATH"
# Local machines use the dedicated `mini-linq` switch; CI uses its only switch.
if opam switch list -s 2>/dev/null | grep -qx mini-linq; then
    run() { opam exec --switch=mini-linq -- "$@"; }
else
    run() { opam exec -- "$@"; }
fi

run dune build -j 4

if grep -nE '^\s*(Axiom|Axioms|Parameter|Parameters|Conjecture)\b|\bAdmitted\.|\badmit\b' \
        theories/*.v extracted/*.v parser/*.v parser/*.vy; then
    echo "certify: forbidden vernacular above" >&2
    exit 1
fi

out=$(run coqc -q -Q _build/default/theories MiniLinq -Q _build/default/parser MiniLinqParser -o "$(mktemp -d)/Check.vo" check/Check.v)
expected=$(grep -c '^Print Assumptions' check/Check.v)
closed=$(grep -c 'Closed under the global context' <<<"$out" || true)
if [ "$closed" -ne "$expected" ]; then
    printf 'check/Check.v: %s of %s results closed\n%s\n' "$closed" "$expected" "$out" >&2
    exit 1
fi
echo "check/Check.v: $closed of $expected results closed"
