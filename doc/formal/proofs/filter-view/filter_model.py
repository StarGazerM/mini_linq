#!/usr/bin/env python3
"""Independent executable model of DL-Specialize / DL-FilterView / DL-SubtreeView.

Checks on random inputs, and that each mutation of the lowering is caught:
  view      same-round view from admitted fresh rows == sigma_P R every round,
            and its delta == fresh rows of sigma_P R
  project   R_P == atom reads, for constants and atom-local repeats
  subtree   rows with a fixed leading prefix == one bisect interval of the
            sorted run, ordered by the remaining columns
Mutations: lagged rule variant, delta from candidates, projection dropping a
free column, prefix on a non-leading column, subtree bounds off by one.
"""
import bisect
import random
import sys

ARITY = 4


def rand_rows(rng, n, dom):
    return {tuple(rng.randrange(dom) for _ in range(ARITY)) for _ in range(n)}


def sel(rows, fixed):
    return {r for r in rows if all(r[i] == v for i, v in fixed)}


def view_rounds(rng, fixed, mode):
    """Return True iff the view lowering matches sigma_P R in every round."""
    R = rand_rows(rng, rng.randrange(0, 6), 3)
    V = sel(R, fixed)
    lag_fresh = set()
    for _ in range(rng.randrange(1, 6)):
        D = rand_rows(rng, rng.randrange(0, 8), 3)
        fresh = D - R
        if mode == "same_round":
            dV = sel(fresh, fixed)
        elif mode == "lagged":            # rule variant: sees last round's delta
            dV, lag_fresh = sel(lag_fresh, fixed), fresh
        elif mode == "from_candidates":   # delta not admitted against R
            dV = sel(D, fixed)
        R = R | fresh
        if dV != sel(D, fixed) - V:       # the view's delta must be its own admission
            return False
        V = V | dV
        if V != sel(R, fixed):
            return False
    return True


def project_ok(rng, fixed, mutate):
    R = rand_rows(rng, rng.randrange(0, 20), 3)
    keep = [i for i in range(ARITY) if i not in dict(fixed)]
    if mutate:
        keep = keep[:-1]
    RP = {tuple(r[i] for i in keep) for r in sel(R, fixed)}
    reads = {tuple(r[i] for i in keep) for r in R if all(r[i] == v for i, v in fixed)}
    # the atom's rows are the full rows; R_P must be in bijection with them
    return len(RP) == len(sel(R, fixed)) and RP == reads


def repeat_ok(rng, mutate):
    R = rand_rows(rng, rng.randrange(0, 20), 3)
    atom = {(r[0], r[2], r[3]) for r in R if r[0] == r[1]}
    filt = [r for r in R if r[0] == r[1]]
    req = {(r[0], r[2], r[3]) if not mutate else (r[0], r[2]) for r in filt}
    return len(req) == len(filt) and (mutate or req == atom)


def subtree_ok(rng, mode):
    R = sorted(rand_rows(rng, rng.randrange(0, 30), 3))
    plen = rng.randrange(1, ARITY)
    pv = tuple(rng.randrange(3) for _ in range(plen))
    if mode == "nonleading":
        expect = [r for r in R if r[1:1 + plen] == pv]
        if len(pv) + 1 > ARITY:
            return True
    else:
        expect = [r for r in R if r[:plen] == pv]
    lo = bisect.bisect_left(R, pv)
    hi = bisect.bisect_right(R, pv + (sys.maxsize,) * (ARITY - plen))
    if mode == "off_by_one":
        hi = min(len(R), hi + 1)
    got = R[lo:hi]
    rest = [r[plen:] for r in got]
    return got == expect and rest == sorted(rest)


def main():
    rng = random.Random(20261130)
    N = 4000
    fixed_choices = [[(0, 1)], [(0, 1), (2, 0)], [(3, 2)], [(1, 0), (3, 1)]]
    checks = {
        "view": lambda: view_rounds(rng, rng.choice(fixed_choices), "same_round"),
        "project": lambda: project_ok(rng, rng.choice(fixed_choices), False),
        "repeat": lambda: repeat_ok(rng, False),
        "subtree": lambda: subtree_ok(rng, "leading"),
    }
    mutations = {
        "lagged rule variant": lambda: view_rounds(rng, rng.choice(fixed_choices), "lagged"),
        "delta from candidates": lambda: view_rounds(rng, rng.choice(fixed_choices), "from_candidates"),
        "projection drops a free column": lambda: project_ok(rng, rng.choice(fixed_choices), True),
        "repeat drops a free column": lambda: repeat_ok(rng, True),
        "prefix on non-leading column": lambda: subtree_ok(rng, "nonleading"),
        "subtree bound off by one": lambda: subtree_ok(rng, "off_by_one"),
    }
    failed = False
    for name, check in checks.items():
        bad = sum(not check() for _ in range(N))
        print(f"check    {name:32s} {N - bad}/{N} pass")
        failed |= bad > 0
    for name, check in mutations.items():
        caught = sum(not check() for _ in range(N))
        print(f"mutation {name:32s} caught in {caught}/{N}")
        failed |= caught == 0
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
