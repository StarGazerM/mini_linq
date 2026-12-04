#!/usr/bin/env python3
"""Executable model: old plan (materialize the constant filter, re-index it,
probe it) vs new plan (one lookup on the base multi-run layout with a mixed
constant/stream key, residual test on each match).  Root: inline filter vs
prefix interval sliced over a fixed grid.

Independent of ConstPipe.v: it uses a real binary search (discharging the
P-Search premise in the model), multi-run layouts, constants on leading and
non-leading layout fields, and join/semi/anti.  Outputs are compared as
Counter bags.  Mutations of the new plan must all be detected.
"""
import itertools
import random
import sys
from bisect import bisect_left, bisect_right
from collections import Counter

ARITY = 4          # layout fields f0..f3 (layout order)
DOM = 3            # small value domain -> many collisions


def runs_of(rows, nruns):
    """Split a bag of rows into sorted runs (a multi-run layout)."""
    runs = [[] for _ in range(nruns)]
    for i, r in enumerate(rows):
        runs[i % nruns].append(r)
    return [sorted(r) for r in runs]


def interval(run, prefix):
    """P-Search: [lo, hi) of rows whose leading len(prefix) fields == prefix."""
    k = len(prefix)
    keys = [r[:k] for r in run]
    return bisect_left(keys, prefix), bisect_right(keys, prefix)


# ----- operands: for each layout field, ('S', left_col) | ('C', value) | None
def split_spec(spec):
    """Longest leading prefix of bound fields; the rest is residual."""
    prefix = []
    for f in spec:
        if f is None:
            break
        prefix.append(f)
    residual = [(i, f) for i, f in enumerate(spec) if f is not None and i >= len(prefix)]
    return prefix, residual


def val(op, x):
    kind, a = op
    return x[a] if kind == 'S' else a


# ----- old plan: select on constants, store, re-index on join fields, probe
def old_match(spec, layout, x):
    consts = [(i, f[1]) for i, f in enumerate(spec) if f and f[0] == 'C']
    joins = [(i, f[1]) for i, f in enumerate(spec) if f and f[0] == 'S']
    stored = [r for run in layout for r in run if all(r[i] == v for i, v in consts)]
    index = sorted(stored, key=lambda r: tuple(r[i] for i, _ in joins))   # rebuilt
    return [r for r in index if all(r[i] == x[c] for i, c in joins)]


# ----- new plan: one lookup per run on the base layout, residual per match
def new_match(spec, layout, x, mut=None):
    prefix, residual = split_spec(spec)
    if mut == 'treat_residual_as_prefix':
        prefix = [f for f in spec if f is not None]
        residual = []
    if mut == 'drop_residual':
        residual = []
    out = []
    for run in layout:
        key = [val(op, x) for op in prefix]
        if mut == 'consts_first':
            key = sorted(key)  # wrong field order
        lo, hi = interval(run, key)
        for r in run[lo:hi]:
            if all(r[i] == val(op, x) for i, op in residual):
                out.append(r)
        if mut == 'first_run_only':
            break
    return out


def join(match, spec, layout, L, **kw):
    return Counter((tuple(x), tuple(r)) for x in L for r in match(spec, layout, x, **kw))


def semi(match, spec, layout, L, **kw):
    return Counter(tuple(x) for x in L if match(spec, layout, x, **kw))


def anti(match, spec, layout, L, **kw):
    return Counter(tuple(x) for x in L if not match(spec, layout, x, **kw))


def old_wrap(spec, layout, x, **_):
    return old_match(spec, layout, x)


# ----- root: inline filter vs prefix interval sliced over G blocks
def root_slices(layout, consts_prefix, G):
    """Per-run intervals concatenated, then balanced slices [b*m/G,(b+1)*m/G)."""
    matched = []
    for run in layout:
        lo, hi = interval(run, consts_prefix)
        matched.extend(run[lo:hi])
    m = len(matched)
    return [matched[b * m // G:(b + 1) * m // G] for b in range(G)]


def scan_tiles(layout, consts_prefix, tile):
    rows = [r for run in layout for r in run]
    k = len(consts_prefix)
    return [[r for r in rows[t:t + tile] if r[:k] == consts_prefix]
            for t in range(0, len(rows), tile)]


def specs():
    ops = [None] + [('S', c) for c in range(2)] + [('C', v) for v in range(DOM)]
    for spec in itertools.product(ops, repeat=ARITY):
        if any(spec):
            yield list(spec)


def rand_rows(rng, n):
    return [[rng.randrange(DOM) for _ in range(ARITY)] for _ in range(n)]


def check(rounds, seed, mut=None):
    rng = random.Random(seed)
    cases = fails = 0
    all_specs = list(specs())
    for _ in range(rounds):
        layout = runs_of(rand_rows(rng, rng.randrange(0, 14)), rng.randrange(1, 4))
        L = rand_rows(rng, rng.randrange(0, 6))
        for spec in rng.sample(all_specs, 40):
            for op in (join, semi, anti):
                cases += 1
                kw = {'mut': mut} if mut else {}
                if op(old_wrap, spec, layout, L) != op(new_match, spec, layout, L, **kw):
                    fails += 1
        # root: slices are an exact cover of the filter, balanced, grid fixed
        if mut is None:
            for k in range(0, 3):
                prefix = [rng.randrange(DOM) for _ in range(k)]
                for G in (1, 2, 3, 5, 8):
                    sl = root_slices(layout, prefix, G)
                    want = Counter(tuple(r) for run in layout for r in run if r[:k] == prefix)
                    got = Counter(tuple(r) for s in sl for r in s)
                    m = sum(want.values())
                    cases += 1
                    if (got != want or len(sl) != G
                            or any(not (m // G <= len(s) <= m // G + 1) for s in sl)):
                        fails += 1
    return cases, fails


def main():
    total = bad = 0
    for seed in range(10):
        c, f = check(60, seed)
        total += c
        bad += f
    print(f"differential: {total} cases, {bad} failures")
    # Clustered root under inline scan tiling vs interval slicing.
    layout = [sorted([[1, i, 0, 0] for i in range(64)] + [[2, i, 0, 0] for i in range(448)])]
    tiles = [len(t) for t in scan_tiles(layout, [1], 64)]
    slices = [len(s) for s in root_slices(layout, [1], 8)]
    print(f"clustered root, 512 rows, 64 matches, 8 blocks: scan tiles {tiles}; slices {slices}")
    ok = bad == 0 and max(tiles) == 64 and tiles.count(0) == 7 and slices == [8] * 8
    for mut in ('treat_residual_as_prefix', 'drop_residual', 'consts_first', 'first_run_only'):
        c, f = check(20, 99, mut)
        print(f"mutation {mut}: {f} of {c} cases detected")
        ok &= f > 0
    print("PASS" if ok else "FAIL")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
