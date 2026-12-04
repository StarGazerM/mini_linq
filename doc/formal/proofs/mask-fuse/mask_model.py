#!/usr/bin/env python3
"""Simulate the plans of MaskCost.v and count target-row reads by running them.

Independent of the Rocq definitions: plans are executed over a hash index
(dict of key -> rows), reads are counted as they happen, and answers are
compared as Counter bags.  It also checks that the false claims are refuted:
"fused never reads more than a prepass" and "a prepass never reads more
than fused".
"""
import random
import sys
from collections import Counter, defaultdict


def index(A):
    groups = defaultdict(list)
    for a in A:
        groups[a[0]].append(a)
    return groups


def prepass(D, A, B):
    reads = 0
    reduced = []
    for a in A:                      # reduction pass over the whole target
        reads += 1
        if B(a[1]):
            reduced.append(a)
    groups = index(reduced)
    out = Counter()
    for d in D:
        for a in groups.get(d[0], []):
            reads += 1
            out[(d, a)] += 1
    return out, reads


def fused(D, A, B):
    groups = index(A)
    reads = 0
    out = Counter()
    for d in D:
        for a in groups.get(d[0], []):
            reads += 1
            if B(a[1]):
                out[(d, a)] += 1
    return out, reads


def shared(D, A, B):
    groups = index(A)
    reads = 0
    memo = {}
    out = Counter()
    for d in D:
        k = d[0]
        if k not in memo:            # first root row with this key reads the group
            survivors = []
            for a in groups.get(k, []):
                reads += 1
                if B(a[1]):
                    survivors.append(a)
            memo[k] = survivors
        for a in memo[k]:
            reads += 1               # output written from the kept survivors
            out[(d, a)] += 1
    return out, reads


def main():
    rng = random.Random(7)
    cases = 0
    fused_worse = prepass_worse = 0
    for _ in range(20000):
        keys = rng.randrange(1, 6)
        D = list({(rng.randrange(keys), z) for z in range(rng.randrange(0, 12))})
        A = [(rng.randrange(keys), rng.randrange(8)) for _ in range(rng.randrange(0, 30))]
        live = {y for y in range(8) if rng.random() < rng.random()}
        B = live.__contains__
        o1, rp = prepass(D, A, B)
        o2, rf = fused(D, A, B)
        o3, rs = shared(D, A, B)
        mu = max(Counter(k for k, _ in D).values(), default=0)
        cases += 1
        assert o1 == o2 == o3, "answers differ"
        assert rs <= rp, "shared_le_prepass"
        assert rf <= max(mu, 1) * rp or not D, "fused_le_mult"
        fused_worse += rf > rp
        prepass_worse += rp > rf
    # The two unbounded families of MaskCost.v.
    n = 1000
    _, rp = prepass([(0, 0)], [(0, 0)] + [(1, 0)] * n, lambda y: True)
    _, rf = fused([(0, 0)], [(0, 0)] + [(1, 0)] * n, lambda y: True)
    _, rs = shared([(0, 0)], [(0, 0)] + [(1, 0)] * n, lambda y: True)
    print(f"semi-naive family n={n}: prepass {rp}, fused {rf}, shared {rs}")
    D2 = [(0, z) for z in range(n)]
    _, rp2 = prepass(D2, [(0, 0)] * n, lambda y: False)
    _, rf2 = fused(D2, [(0, 0)] * n, lambda y: False)
    _, rs2 = shared(D2, [(0, 0)] * n, lambda y: False)
    print(f"dangling family n={n}: prepass {rp2}, fused {rf2}, shared {rs2}")
    print(f"random: {cases} cases; fused > prepass in {fused_worse}, prepass > fused in {prepass_worse}")
    ok = (rp == n + 2 and rf == 1 and rs == 2 and rp2 == n and rf2 == n * n and rs2 == n
          and fused_worse > 0 and prepass_worse > 0)
    print("PASS" if ok else "FAIL")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
