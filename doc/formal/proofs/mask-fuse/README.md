# Masks reductions vs fused probes on a persistent index: mechanized cost model

Context: `/data/design-notes/round10/BUG-inner-filter-materialization.md` (second cause, Masks).
Masks is the bottom-up Yannakakis pass restricted to filter-carrying subtrees
(`doc/formal/passes.tex:732-751`, R-Masks). On CPU it reduces a hash build that
exists anyway. The Datalog GPU path inherits it (`dl-round/src/planning.rs`:
`no_reduce` only with step or smallest advice), and there every reduction becomes
`let semi` + a store + a re-index per invocation.

## Model

The model covers one Masks edge, with:
- root rows `D`, each carrying its join key;
- a target `A` grouped by key, with `grp x A` the match group of key `x` (any index: hash, sorted run or trie);
- the support subtree as a predicate `B` on target rows (a constant, existence in another relation, or an already reduced subtree).

Cost is the number of target rows read; each read also pays one support probe.

| Plan | Meaning | Reads |
|---|---|---|
| prepass | Reduce `A` before the stream, then expand the reduced groups. Covers materialized Masks, a bitmap over `A`, and an exact RPT transfer filter. Their writes (store, re-index, filter build) are not counted, which favours the prepass. | `‖A‖ + OUT` |
| fused | Each root row expands its group and probes the support per row, inside the stream kernel (L&E). | `Σ_d ‖A(d.key)‖` |
| shared | Like fused, but each distinct root key's group is read once per invocation (grouped roots or a per-key memo). Outputs are written per root row. | `Σ_{distinct x} ‖A(x)‖ + OUT` |

## Results (`MaskCost.v`, Rocq 9; all 7 `Closed under the global context`)

| Theorem | Statement |
|---|---|
| `prepass_same_answer` | The prepass and fused plans return the same bag. Shared returns the same values, read once. |
| `shared_le_prepass` | shared ≤ prepass on **every** instance: distinct keys read disjoint groups. |
| `shared_reads_le_fused` | Shared's group reads ≤ fused on every instance. |
| `fused_le_mult` | fused ≤ μ · prepass, where μ is the largest number of root rows sharing a key. |
| `fused_le_prepass_unique` | With unique root keys (μ = 1), fused ≤ prepass with no sharing at all. |
| `prepass_unbounded` | One delta row against a target of n+1 rows: fused reads 1, shared 2, every prepass n+2. This holds on every invocation, so the prepass's per-iteration cost follows ‖A‖, not the delta. |
| `fused_unbounded` | n root rows on one key whose n target rows all lack support (no answer): fused reads n², prepass n, shared ≤ n. The μ in `fused_le_mult` is tight. |

Reading:
- **What Masks protects against.** `fused_unbounded` is the dangling-expansion case R-Masks was built to avoid (`passes.tex:744-751`).
- **What Masks costs.** `prepass_unbounded` is the semi-naive case Masks makes worse. An RPT transfer is a prepass in reads, so the same bound applies to it unless the transfer is maintained incrementally (see Not modelled).
- **What dominates both.** The shared plan is never worse than any prepass, and its group reads are never worse than fused. It does this without materializing anything. What it needs is per-key sharing of the support check within one invocation.

## What the theorems require from the runtime

The shared plan needs one of two things:
- roots grouped by the lookup key, so a group is processed once; or
- an auxiliary per-invocation memo for each key (or each target row) recording whether the support check passed.

GPU-FactorRoot provides the grouped form only at the root, only for a sorted-run source whose leading fields are exactly the read root columns, and only for the gathered terminal (`emit.rs:1935-1986`). Deeper levels have no per-key sharing and no memo bits. This is a gap in the runtime's auxiliary structures, not a limit of the approach: the theorems do not depend on the index type.

## Not modelled

- **Deeper levels.** Each Masks edge is modelled on its own. For an edge below the root, "distinct keys" means distinct keys reaching that level. The bound is per edge, under that sharing premise.
- **Incremental maintenance.** A reduction (Masks or an RPT filter) kept up to date across semi-naive iterations would cost in proportion to deltas of `A` and of the support, not ‖A‖. That would need a delta cost model.
- **Device execution.** GPU balance, memory-traffic constants, the extra cost of the prepass's store and re-index, and Bloom-filter false positives (`../le-semijoin`: a Bloom filter is result-neutral only directly before an exact lookup).

## Method

| Approach | File | Result |
|---|---|---|
| Rocq 9 proofs over lists and bags | `MaskCost.v`, `Check.v` | 7 theorems, no axioms, no admits |
| Independent simulation: plans run over a hash index, reads counted as they happen, answers compared as Counter bags | `mask_model.py` | 20,000 random cases; both families reproduced at n = 1000 (prepass 1002 / fused 1 / shared 2; prepass 1000 / fused 1,000,000 / shared 1000). Both "one-sided" claims are refuted on random instances: fused > prepass in 7,731 cases, prepass > fused in 10,855. |

Reproduce (from the repository root; `check.sh` compiles `MaskCost.v`, `MaskSearch.v`, `Check.v` in order):
```
make -C doc/formal proofs
python3 doc/formal/proofs/mask-fuse/mask_model.py
```

## Search cost (`MaskSearch.v`; with `MaskCost.v`, 14 results, all `Closed under the global context`)

`MaskCost.v` treats a group lookup as unit cost in both plans. The generated code does not: the prepass's join phase probes a small published index (`publication_range`), while the fused plan probes the base layout (`encode_prefix` + one interval search per run). `MaskSearch.v` adds unit costs: s (scan a row), p (probe the support), b (publish a row), c1 (lookup in a published index), c2 (lookup in the base), e (read an expanded row).

| Theorem | Statement |
|---|---|
| `fused_le_prepass_search` | Unique root keys and e ≤ s: fused ≤ prepass when \|D\|·c2 ≤ \|A\|·(s−e) + \|D\|·c1 |
| `fused_le_prepass_search_mu` | Any μ: fused ≤ prepass when \|D\|·c2 + μ\|A\|(e+p) ≤ \|A\|(s+p) + \|D\|·c1 |
| `fused_le_prepass_measured` | With a measured bound F ≤ K on fused reads: fused ≤ prepass when \|D\|·c2 + K(e+p) ≤ \|A\|(s+p) + \|D\|·c1 |
| `fixpoint_fused_le_prepass` | The same summed over a fixpoint's invocations (costs add) |
| `seed_prefers_prepass` | A seed-sized delta with a dear base search: prepass 9 < fused 36. Neither plan dominates once search cost counts |
| `small_delta_prefers_fused` | One delta row: fused < prepass for every target size n ≥ 10 |

### 00285 on full cvc5 (measured, 1,059 rounds)

Sources: `/data/design-notes/round10/R10Ddisasm-data/full-memory.err` (per-round owner sizes) and `/data/design-notes/ddisasm-port/scratch/DdisasmData/dump/cvc5` (final relations).

| Term | Value |
|---|---|
| ΣA: Σ_r \|layout_74\| (the `r4` prepass scan) | 1,019,365,121 |
| ΣA: \|layout_72\| + \|layout_73\| scans (`r3`, `r8`) | 79,505,484 (37,538 each per round) |
| Σd: root delta rows (Δ `r_reg_def_use_def_used`) | 45,319 (65,950 with the seed); per round p50 23, p99 221, max 6,550 |
| K₁: fused level-1 reads (`r12` on `layout_74`), final-relation join bound | ≤ 3,519,922 (6-column dump) + 494,832 projection slack |
| μ by `EAStore` | max 1,352, mean 1.28: μ bounds are useless here, while the measured K is ~254× below ΣA |
| Measured hole time today (`sync-profile.err`, `L1420_value_reg_edge@3#281`) | 1.133 s over 1,058 calls |

Unit-cost ratio: the engine's radix measurements (`ddisasm-port/bottleneck/instrumented/experiments/gpu/datalog-runtime/measurements/READ-PATH.md`) give lookups at 141.6M–7,342.8M/s and range scans at 45–276M rows/s (998M/s packed). The most adverse pairing is c2/s ≈ 1.95 (plain) or ≈ 43 (packed). `fixpoint_fused_le_prepass` for 00285 needs c2/s ≲ 250, so it holds under every measured pairing. Caveat: those are microbenchmark kernels, not the emitted block-collective ones. The golden-plus-timing gate after implementation checks the emitted ones.
