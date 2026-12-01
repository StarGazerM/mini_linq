# Constants are pipelined: proof for the fix of BUG-inner-filter-materialization

Bug: `/data/design-notes/round10/BUG-inner-filter-materialization.md`. User rulings (2026-11-30):
- root and middle atoms are different cases, but both are pipelined;
- a constant never gets its own kernel;
- the fix must not produce a 1-SM kernel.

## Claims and status

| # | Claim | How established | Status |
|---|---|---|---|
| C1 | **Middle atom.** One lookup on the base run, keyed by constants ∪ join columns in layout order, returns the old plan's match group (stored constant select, re-indexed, probed by the join key). | `middle_lookup_correct`, from `interval_is_filter`, `match_ops_enc`, `match_ops_split`, `M_select` | proved |
| C2 | Same for semi and anti joins, and for any constant or predicate on a non-leading field, tested on each match of the longest leading prefix. | `semijoin_select`, `antijoin_select`, `M_select` (second conjunct) | proved |
| C3 | Multi-run layouts: per-run intervals concatenate to the relation's filter. | `runs_filter` | proved |
| C4 | A filter with two readers needs no retention; it can be evaluated once per reader. | `filter_shared` | proved |
| C5 | **Root atom.** An inline filter, or a per-run prefix interval, is exactly the selected rows. | `interval_is_filter`, `runs_filter` (inline = `filter` by definition) | proved |
| C6 | **No 1-SM kernel.** The root interval is split into G balanced slices, with G fixed by occupancy and not by the match count m. The slices cover it exactly and in order. Each block gets ⌊m/G⌋ or ⌊m/G⌋+1 rows, so for m ≥ G all G blocks have work. | `slices_cover`, `slice_len_lower`, `slice_len_upper` | proved |
| C7 | Inline-only roots are not enough. A sorted layout can put every match of a leading-prefix constant in one scan tile. | `scan_tiles_cluster`; model: 512 rows, 64 matches, 8 blocks → scan tiles `[64,0,0,0,0,0,0,0]`, slices `[8,…,8]` | proved (counterexample) |
| C8 | **No constant-filter kernel.** No Physical result introduced for a constant filter is `Let`/`Exists`, so no `store` and no dispatch is created for it. | Not a Rocq theorem, because a model of `modes()` would not bind the Rust code. Enforced instead by a new Physical contract check that rejects any retained constant filter on every compile, plus a per-rule-version kernel census on full ddisasm. Today kernels = `host.device` stores in 295/295 rule versions. | design; enforced by checker + census |

## Premises (not re-proved here)

- **P-Search.** `encode_prefix` + per-run `interval` return `[#rows before the key, + #matches)` on a sorted run. Every current lookup already relies on this primitive, and the fix adds no search code. The model checks it with a real binary search.
- **P-Code.** A constant or capture operand is in the same code domain as the stored column. GPU-Capture already checks this for selections; the fix must keep that check on the new lookup operand.
- **P-Bag.** Consumers observe bags. The old plan's rebuilt index enumerates the same rows in a different order.

## Limits, stated

- A constant on a field that is not in the leading bound prefix is tested on each match. That is correct (C2), but the match group searched is the shorter prefix's. For Datalog, `key_columns()` puts constants and bound variables first, so the common case is a full prefix. The census reports the exceptions.
- C6 balances root rows across blocks. Skew in per-row expansion after the root is handled by the existing GPU-DistributeExpansion / child slicing, not by this fix.

## Method

| Approach | File | Result |
|---|---|---|
| Rocq 9 proofs, bag/list semantics, lexicographic layouts, mixed operands | `ConstPipe.v` | 15 results, all `Closed under the global context` (`Check.v`): no axioms, no admits |
| Independent executable model: real binary search, multi-run layouts, constants on leading and non-leading fields, join/semi/anti, Counter bags; root slicing | `const_model.py` | 81,000 cases, 0 failures |
| Mutation test of the new plan in that model: residual treated as prefix, residual dropped, wrong field order, first run only | `const_model.py` | every mutation detected (379 / 578 / 325 / 118 of 2,400) |

Reproduce (from the repository root; `check.sh` compiles `ConstPipe.v`, `Access.v`, `Check.v` in order):
```
make -C doc/formal proofs
python3 doc/formal/proofs/const-pipe/const_model.py
```
