# Lookup & Expand vs semijoin: mechanized proof

Paper: Birler, Kemper, Neumann, *Robust Join Processing with Diamond Hardened
Joins*, PVLDB 17(11):3215–3228, 2024 (`/data/design-notes/engine-refs/diamond.pdf`).

## Verdict

**Semantics.** For inner joins, L&E is semijoin + join:
- Lookup = `⋉`, keeping its probe result.
- Expand = `⋈`, reading that kept result.
- The iterator is the probe key memoized; it carries nothing else.

This holds through pipelines, Lookup reordering (Eq. 8), Eq. 5, Fig. 3 and
Fig. 4. For a nested build of **any join tree** (Fig. 4 generalized):
- `e*` equals the join over the tree's edge predicates;
- the visible roots equal the bottom-up (Yannakakis) semijoin reduction;
- no record is dangling.

Qualifiers, all still classical RA:
1. **Key projected away before Expand.** The iterator is then the only
   carrier of the match group, so a lowering must keep the key columns until
   the rejoin.
2. **Null-producing operator between Lookup and Expand.** The lowering must
   use an *exact* semijoin and a rejoin that keeps NULL-extended rows (T16).
   An inner rejoin is wrong, and a Bloom prefilter is wrong with any rejoin.
3. **Expand3** is a join, not a semijoin. The Lookups before it do not reduce
   a cycle.
4. **Outer modes.**
   - A produce-all Lookup is a mark / left-outer probe.
   - Produce-null completion is an antijoin. The paper's marker shortcut is
     correct only for key-equality groups.

Outside RA without `γ`: eager aggregation in builds (§3.6). SIP Bloom filters
are a nondeterministic over-approximation. They are result-neutral only
directly before an exact Lookup into the same build.

**Cost.** "Just a pipelined semijoin" is right only if the pipelined semijoin
carries its probe result to the expansion. Lowered as semijoin + separate
rejoin:
- one Lookup pays `|L ⋉ B|` extra probes (≤ 2×; zero iff nothing survives);
- whole plans are unbounded: Fig. 4 needs 2n vs n²+3n probes;
- Expand3 differs asymptotically: O(N^1.5) vs Θ(N²) on the paper's instance.

## Method

| Approach | File | Result |
|---|---|---|
| Rocq 9.0 proofs, bag/list semantics, arbitrary boolean predicates | `LE.v` | 66 results, all `Closed under the global context` (no axioms, no admits) |
| Rocq proofs, arbitrary join tree with per-child stored iterators | `LETree.v` | `estar_build`, `heads_build`, `no_dangling` closed; specification checked against brute force by `vm_compute` |
| Independent executable model of the paper's pseudocode: chained hash table with collisions, pointer iterators (`find`/`done`/`step`), literal produce-null marker shortcut; compared with a separately written Counter-bag RA | `le_model.py` | 16,750 cases (exhaustive small domains + 3,000 random rounds), 0 failures |
| Mutation test of that model: iterator ignores key, Lookup keeps misses, markers ignored, stale iterator | throwaway | every mutation detected |
| Adversarial review against the paper | 2 rounds | all findings integrated (see the changes below) |

Reproduce (from the repository root):
```
make -C doc/formal proofs
python3 doc/formal/proofs/le-semijoin/le_model.py
```

## Assumptions

- **A1:** an iterator enumerates exactly the build entries matching its probe
  (`M th B x = filter (th x) B`), as a re-iterable value. This is the paper's
  prose ("memory span"). `le_model.py` checks it against a real chained table
  with collisions.
- **A2:** the fields that `th` reads and that `M` enumerates are immutable
  between Lookup and Expand. Produce-null markers are not part of `M`.
- List equality holds relative to `M`'s enumeration order. Only the bag
  carries over to a hash table, and that is what SQL needs.

## Theorems

| Name | Statement | Paper |
|---|---|---|
| `head_lookup` | visible part of Lookup = `L ⋉ B` | §3.2 |
| `expand_lookup` | Expand ∘ Lookup = `L ⋈ B` | Fig. 2 |
| `lookup_is_memo_semijoin` | Lookup = `map (x ↦ (x, M x)) (L ⋉ B)` | §3.2 |
| `iterator_is_key`, `projection_iterator_not_reprobe` | the iterator depends only on the probe key; once the key is projected away, no re-probe recovers the expansion | qualifier 1 |
| `join_after_semijoin` | `(L ⋉ B) ⋈ B = L ⋈ B` | |
| `expand_Inv`, `deferred_expand`, `deferred_expand_nat`, `filter_between` | Lookup; f; Expand = semijoin; g; join | Fig. 3, §4 |
| `sip_neutral` | a prefilter directly before the exact Lookup is invisible | §4.1 |
| `eq8_sibling_reorder`, `semijoin_commute` | Eq. (8) = semijoin commutation | Eq. 8 |
| `fig3_estar` | sibling Lookups then Expands = 3-way join | Fig. 3 |
| `eq5` | Eq. (5), as list equality | Eq. 5 |
| `fig4_estar`, `fig4_head`, `fig4_no_dangling`, `fig4_inner_nonempty` | build storing iterators: `e*` = join; head = `R1 ⋉ (R2 ⋉ R3)`; no dangling at any depth | Fig. 4, §3.4 |
| `estar_build`, `heads_build`, `no_dangling` (LETree.v) | the same for any tree | §3.4, Fig. 5 |
| `expand3_correct` | Expand3 (primary + secondary tables, smaller side) = triangle join (bag) | §3.5.3 |
| `cycle_lookups_survive_but_answer_empty` | on a cycle the Lookup phase is not a full reducer | §3.5 |
| `headA`, `expandA_left_outer` | produce-all: head = input; Expand = `(L ⋈ B) ⊎ pad(L ▷ B)` | §3.7 |
| `null_rows_sc_antijoin`, `shortcut_unsound_with_residual` | the paper's produce-null with marker shortcut = right antijoin under key equality; wrong with a residual predicate | §3.7 |
| `exact_semijoin_outer_rejoin` (T16), `inner_rejoin_drops_nulls`, `bloom_breaks_every_rejoin` | exact semijoin + NULL-preserving rejoin = `(R ⋈ S) ⟖ T` for all inputs; an inner rejoin breaks it, and so does a Bloom prefilter | §3.7 |
| `semijoin_absorbed_through_join` | the repo's lowering shape: `((L ⋉ B) ⋈ C) ⋈ B = (L ⋈ C) ⋈ B` when the key stays in the row | RL-Check / RL-Join |
| `eq4_not_result_equivalence` | Eq. (4) is false as a result equivalence | Eq. 4 |
| `probes_single`, `fig4_probe_blowup` | cost: ≤ 2× for one Lookup; unbounded for the semijoin + rejoin lowering of plans | §3.4 |

## Paper imprecisions found

1. **Eq. (4).** `head(R→S) ≡ R` appears among the "result equivalences" but
   is false as one. It holds only for headings.
2. **Fig. 3 pushdown pseudocode** (code lines 16–27) never resets
   `iterator3` inside the outer do-while. Read literally, it is wrong when
   the R2 group has more than one entry.
3. **Produce-null pseudocode** marks a group only "if not
   iterator->matchMarker". That is sound only when match groups are equal or
   disjoint (hash-key equality). The paper does not state this.
4. **§3.7 display** `((R ⋉~ S) ⟖ T) ⋈ S` fails for two independent reasons:
   - the inner rejoin drops NULL-padded rows, even with an exact semijoin;
   - a Bloom false positive suppresses the NULL row, whatever the rejoin.

   The paper names only the second.
5. **"Factor of two" (§3.4)** compares against Yannakakis semijoin passes, not
   against a semijoin + rejoin lowering.
6. From `le-formal-model.md`:
   - §4.2 prose names `R.a=T.a` where `S.c=T.c` is meant;
   - the `earlyExpand` pseudocode has `e(p1, req2)` where `p2` is meant.

## Limits

- **Not modelled:** the cost model and `earlyExpand` heuristics (§4);
  redundant equivalence-class predicates (§4); Expand3 on an inherited nested
  iterator (the quadrangle, §3.5.3); eager / non-strict aggregation (§3.6).
- **SIP placement.** `sip_neutral` covers only a filter placed directly before
  the Lookup. Moving an earlier filter up to that Lookup needs commutation: it
  holds through selections and inner Lookups (`filter_lookup`), not through
  outer joins or aggregation.
- **Join trees.** `LETree.v` uses one tuple type for all nodes. Its
  specification `answers` is the join over the tree's **edge predicates**,
  and it does not check that the tree is a GYO tree of the query. Equality
  with the query's full join also needs two premises, which are the paper's
  and are not mechanized:
  - running intersection;
  - every edge predicate is equality on *all* attributes the parent and child
    share, after equivalence-class closure.
- **NULL keys.** The produce-null theorem assumes non-NULL keys (`Hkey`).
  NULL-key entries are never marked, so the argument extends to them.
