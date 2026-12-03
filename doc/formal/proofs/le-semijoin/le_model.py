"""Independent executable check of Lookup & Expand against relational algebra.

The L&E side transcribes the paper's pseudocode literally (Birler, Kemper,
Neumann, PVLDB 17(11) 2024, Sec. 3.2 lookup_consume / expand_consume, Fig. 3,
Fig. 4, Sec. 3.5.3 expand3, Sec. 3.7 produce-all / produce-null) on top of a
chained hash table whose iterators are positions in a collision chain
(find / done / step).  Few buckets force collisions, so the iterator really
has to skip non-matching keys.

The RA side is written independently with Counter bags: semijoin, antijoin,
join, outer joins.  Nothing is shared between the two sides except the input
relations.  Comparisons are bag equalities (multiset of output rows).

Run:  python3 le_model.py          (exhaustive small domains + random)
"""

from collections import Counter
from itertools import combinations_with_replacement, product
import random
import sys

# --------------------------------------------------------------------------
# Chained hash table with pointer iterators (the paper's runtime object)


class HashTable:
    def __init__(self, records, key, nbuckets=2):
        self.key = key
        self.entries = []          # (record, next_index, marker)
        self.heads = [-1] * nbuckets
        self.n = nbuckets
        for rec in records:
            b = hash(key(rec)) % self.n
            self.entries.append([rec, self.heads[b], False])
            self.heads[b] = len(self.entries) - 1
        self.finds = 0

    def find(self, k):
        self.finds += 1
        i = self.heads[hash(k) % self.n]
        while i != -1 and self.key(self.entries[i][0]) != k:
            i = self.entries[i][1]
        return Iterator(self, k, i)


class Iterator:
    """Position in a collision chain; enumerates entries whose key == k."""

    def __init__(self, ht, k, i):
        self.ht, self.k, self.i = ht, k, i

    def done(self):
        return self.i == -1

    def current(self):
        return self.ht.entries[self.i][0]

    def mark(self):
        self.ht.entries[self.i][2] = True

    def step(self):
        i = self.ht.entries[self.i][1]
        while i != -1 and self.ht.key(self.ht.entries[i][0]) != self.k:
            i = self.ht.entries[i][1]
        self.i = i

    def copy(self):
        return Iterator(self.ht, self.k, self.i)

    def length(self):
        c, it = 0, self.copy()
        while not it.done():
            c += 1
            it.step()
        return c


# --------------------------------------------------------------------------
# Paper operators (produce/consume).  A stream element is (visible, iters)
# where iters is a dict name -> Iterator.


def lookup(stream, ht, probe_key, name):
    out = []
    for vis, its in stream:
        it = ht.find(probe_key(vis))
        if it.done():
            continue
        out.append((vis, {**its, name: it}))
    return out


def expand(stream, name, merge):
    out = []
    for vis, its in stream:
        cur = its[name].copy()
        rest = {k: v for k, v in its.items() if k != name}
        while True:                      # do ... while not done
            out.append((merge(vis, cur.current()), rest))
            cur.step()
            if cur.done():
                break
    return out


def lookup_all(stream, ht, probe_key, name):
    """produce-all Lookup: unmatched left tuples carry a NULL iterator."""
    out = []
    for vis, its in stream:
        it = ht.find(probe_key(vis))
        out.append((vis, {**its, name: None if it.done() else it}))
    return out


def lookup_null(stream, ht, probe_key, name, produce_all):
    """produce-null (and optionally produce-all) Lookup, Sec. 3.7 pseudocode:
    mark the whole group only if the first match is still unmarked."""
    out = []
    for vis, its in stream:
        it = ht.find(probe_key(vis))
        if it.done():
            if produce_all:
                out.append((vis, {**its, name: None}))
            continue
        out.append((vis, {**its, name: it}))
        if not ht.entries[it.i][2]:        # "not iterator->matchMarker"
            m = it.copy()
            while not m.done():
                m.mark()
                m.step()
    for rec, _, marked in ht.entries:     # completion after left exhausted
        if not marked:
            out.append((None, {**{}, name: ("ROW", rec)}))
    return out


def expand_outer(stream, name):
    out = []
    for vis, its in stream:
        it = its[name]
        if it is None:
            out.append((vis, None))
        elif isinstance(it, tuple):       # unmatched right row
            out.append((None, it[1]))
        else:
            cur = it.copy()
            while not cur.done():
                out.append((vis, cur.current()))
                cur.step()
    return out


def rows(stream):
    return Counter(vis for vis, _ in stream)


# --------------------------------------------------------------------------
# Relational algebra, independent of the above


def ra_semijoin(L, B, th):
    return Counter(x for x in L if any(th(x, y) for y in B))


def ra_antijoin(L, B, th):
    return Counter(x for x in L if not any(th(x, y) for y in B))


def ra_join(L, B, th, merge):
    return Counter(merge(x, y) for x in L for y in B if th(x, y))


def ra_left_outer(L, B, th):
    return ra_join(L, B, th, lambda x, y: (x, y)) + Counter(
        (x, None) for x in L if not any(th(x, y) for y in B))


def ra_right_outer(L, B, th):
    return ra_join(L, B, th, lambda x, y: (x, y)) + Counter(
        (None, y) for y in B if not any(th(x, y) for x in L))


def ra_full_outer(L, B, th):
    return ra_left_outer(L, B, th) + Counter(
        (None, y) for y in B if not any(th(x, y) for x in L))


# --------------------------------------------------------------------------
# Checks


FAIL = []


def check(name, got, want, ctx):
    if got != want:
        FAIL.append((name, ctx, got, want))


def chk_binary(R1, R2):
    """R1(a,b) join R2(a,c) on a.  Fig. 2 / T1-T4, T14."""
    th = lambda x, y: x[0] == y[0]
    ht = HashTable(R2, key=lambda y: y[0])
    P = lookup([(x, {}) for x in R1], ht, lambda x: x[0], "R2")
    check("T1 head = semijoin", rows(P), ra_semijoin(R1, R2, th), (R1, R2))
    E = expand(P, "R2", lambda x, y: x + y)
    check("T2 expand = join", rows(E),
          ra_join(R1, R2, th, lambda x, y: x + y), (R1, R2))
    # T3/T5: carried iterator enumerates exactly a fresh re-probe.
    for vis, its in P:
        a, b = [], its["R2"].copy()
        while not b.done():
            a.append(b.current())
            b.step()
        fresh = ht.find(vis[0])
        c = []
        while not fresh.done():
            c.append(fresh.current())
            fresh.step()
        check("T3 iterator = re-probe", Counter(a), Counter(c), (vis, R2))
        check("A1 iterator = match group", Counter(a),
              Counter(y for y in R2 if th(vis, y)), (vis, R2))
    # T14: probe counts.
    ht1 = HashTable(R2, key=lambda y: y[0])
    lookup([(x, {}) for x in R1], ht1, lambda x: x[0], "R2")
    le = ht1.finds
    ht2 = HashTable(R2, key=lambda y: y[0])
    sj = [x for x in R1 if not ht2.find(x[0]).done()]
    for x in sj:
        ht2.find(x[0])
    check("T14 probes", (le, ht2.finds),
          (len(R1), len(R1) + sum(ra_semijoin(R1, R2, th).values())), (R1, R2))
    # T5': a filter between Lookup and Expand.
    q = lambda x: x[1] % 2 == 0
    F = [p for p in P if q(p[0])]
    check("T5' filter between", rows(expand(F, "R2", lambda x, y: x + y)),
          ra_join([x for x in R1 if q(x)], R2, th, lambda x, y: x + y),
          (R1, R2))
    # Outer modes (Sec. 3.7), T11/T12.
    PA = lookup_all([(x, {}) for x in R1], ht, lambda x: x[0], "R2")
    check("T11a produce-all head = input", rows(PA), Counter(R1), (R1, R2))
    check("T11b produce-all = left outer",
          Counter(expand_outer(PA, "R2")), ra_left_outer(R1, R2, th), (R1, R2))
    for pa, want in ((False, ra_right_outer), (True, ra_full_outer)):
        htn = HashTable(R2, key=lambda y: y[0])
        PN = lookup_null([(x, {}) for x in R1], htn, lambda x: x[0], "R2", pa)
        check(f"T12 produce-null all={pa}", Counter(expand_outer(PN, "R2")),
              want(R1, R2, th), (R1, R2))


def chk_three(R1, R2, R3):
    """Fig. 3: R1(a,b) -> R2(a), R1 -> R3(b); Fig. 4: R1(a) -> (R2(a,b) -> R3(b))."""
    # Fig. 3 / Eq. (8): sibling lookups, both orders, then expand.
    t2 = lambda x, y: x[0] == y[0]
    t3 = lambda x, z: x[1] == z[0]
    h2 = HashTable(R2, key=lambda y: y[0])
    h3 = HashTable(R3, key=lambda z: z[0])
    S = [(x, {}) for x in R1]
    want = Counter(x + y + z for x in R1 for y in R2 for z in R3
                   if t2(x, y) and t3(x, z))
    for order in (("R2", "R3"), ("R3", "R2")):
        P = S
        for n in order:
            P = (lookup(P, h2, lambda x: x[0], "R2") if n == "R2"
                 else lookup(P, h3, lambda x: x[1], "R3"))
        check("Eq8 head = semijoins", rows(P),
              ra_semijoin(list(ra_semijoin(R1, R2, t2).elements()), R3, t3),
              (R1, R2, R3, order))
        E = expand(expand(P, order[0], lambda v, r: v + r),
                   order[1], lambda v, r: v + r)
        # reorder concatenated columns to (x, y, z) for comparison
        if order == ("R3", "R2"):          # x(2) + z(1) + y(2) -> x + y + z
            E = [(v[0:2] + v[3:5] + v[2:3], i) for v, i in E]
        check("Fig3 lookups-then-expands = join", rows(E), want,
              (R1, R2, R3, order))

    # Fig. 4: build on R2 whose records carry an iterator into R3.
    s12 = lambda x, y: x[0] == y[0]
    s23 = lambda y, z: y[1] == z[0]
    h3 = HashTable(R3, key=lambda z: z[0])
    built = lookup([(y, {}) for y in R2], h3, lambda y: y[1], "R3")
    h23 = HashTable(built, key=lambda rec: rec[0][0])     # stores iterators
    P = lookup([(x, {}) for x in R1], h23, lambda x: x[0], "B23")
    check("T7 Fig4 head = R1 semi (R2 semi R3)", rows(P),
          ra_semijoin(R1, list(ra_semijoin(R2, R3, s23).elements()), s12),
          (R1, R2, R3))
    out = Counter()
    for x, its in P:
        it = its["B23"].copy()
        got_any = False
        while not it.done():
            (y, yits) = it.current()
            z_it = yits["R3"].copy()
            while not z_it.done():
                out[x + y + z_it.current()] += 1
                got_any = True
                z_it.step()
            it.step()
        check("T8 Fig4 no dangling", got_any, True, (x, R2, R3))
    check("T6 Fig4 e* = R1 join R2 join R3", out,
          Counter(x + y + z for x in R1 for y in R2 for z in R3
                  if s12(x, y) and s23(y, z)), (R1, R2, R3))


def chk_triangle(R, S, T):
    """R(a,b), S(b,c), T(c,a); Sec. 3.5.3 expand3 with primary/secondary tables."""
    pS = HashTable(S, key=lambda s: s[0])                 # S[b]
    pT = HashTable(T, key=lambda t: t[1])                 # T[a]
    sS = HashTable(S, key=lambda s: (s[0], s[1]))         # S[b,c]
    sT = HashTable(T, key=lambda t: (t[1], t[0]))         # T[a,c]
    P = lookup([(r, {}) for r in R], pS, lambda r: r[1], "S")
    P = lookup(P, pT, lambda r: r[0], "T")
    check("T10 lookups = semijoins", rows(P),
          Counter(r for r in R if any(s[0] == r[1] for s in S)
                  and any(t[1] == r[0] for t in T)), (R, S, T))
    out = Counter()
    for r, its in P:
        iS, iT = its["S"], its["T"]
        if iS.length() < iT.length():
            small, sec, prim = iS.copy(), sT, r[0]
            while not small.done():
                s = small.current()
                f = sec.find((prim, s[1]))
                while not f.done():
                    out[(r, s, f.current())] += 1
                    f.step()
                small.step()
        else:
            small, sec, prim = iT.copy(), sS, r[1]
            while not small.done():
                t = small.current()
                f = sec.find((prim, t[0]))
                while not f.done():
                    out[(r, f.current(), t)] += 1
                    f.step()
                small.step()
    check("T9 expand3 = triangle", out,
          Counter((r, s, t) for r in R for s in S for t in T
                  if r[1] == s[0] and s[1] == t[0] and t[1] == r[0]),
          (R, S, T))


def bags(dom, maxlen):
    tuples = list(product(dom, repeat=2))
    for n in range(maxlen + 1):
        yield from combinations_with_replacement(tuples, n)


def main():
    n = 0
    dom = (0, 1, 2)
    B2 = [list(b) for b in bags(dom, 2)]
    for R1, R2 in product(B2, B2):
        chk_binary(R1, R2)
        n += 1
    unary = [[(v,) for v in b] for n_ in range(3)
             for b in combinations_with_replacement((0, 1), n_)]
    small = [list(b) for b in bags((0, 1), 2)]
    for R1, R2, R3 in product(small, small, unary):
        chk_three(R1, R2, [z for z in R3])
        n += 1
    # Fig. 4 with unary R1 needs R1(a): reuse pairs (first column is a).
    for R, S, T in product(small, small, small):
        chk_triangle(R, S, T)
        n += 1
    rnd = random.Random(20261129)
    for _ in range(3000):
        mk = lambda k, w: [tuple(rnd.randrange(4) for _ in range(w))
                           for _ in range(rnd.randrange(k))]
        chk_binary(mk(7, 2), mk(7, 2))
        chk_three(mk(6, 2), mk(6, 2), mk(5, 1))
        chk_triangle(mk(6, 2), mk(6, 2), mk(6, 2))
        n += 3
    # T10: the paper-shaped cycle counterexample.
    R, S, T = [(1, 2)], [(2, 3)], [(3 + 1, 1)]
    pS = HashTable(S, key=lambda s: s[0])
    pT = HashTable(T, key=lambda t: t[1])
    P = lookup(lookup([(r, {}) for r in R], pS, lambda r: r[1], "S"),
               pT, lambda r: r[0], "T")
    check("T10 cycle: lookups survive", len(P), 1, None)
    print(f"cases: {n}, failures: {len(FAIL)}")
    for f in FAIL[:10]:
        print("FAIL", f)
    sys.exit(1 if FAIL else 0)


if __name__ == "__main__":
    main()
