# Value types: refined column types, static fit rules and stated semantics (proposal)

Status: proposal and evidence only. No code, tex or proof was changed by
this document. Worktree `/data/mini_linq-wt/certify`, branch
`certify/phase2`, HEAD `9483d2de`.

Citation convention. `file:line` refers to HEAD. Several files carry
uncommitted D8 edits (integer `sum` checked at run time). Those files are cited
at HEAD (`git show HEAD:<path>`), and the citation is marked "(HEAD)" where the
working tree differs. The uncommitted D8 files themselves
(`runtime/cq-storage/src/sum.rs`, `certify/theories/SumRun.v`, the D8 hunk of
`doc/formal/backend_ir.tex` after line 1497) are marked "(uncommitted)". The
D8 work will be withdrawn (§9, step 0). `certify/README.md` is cited at HEAD.
The uncommitted edit shifts its lines after `:1046` by about +10. Anything
marked [INFERENCE] was derived but not executed. Nothing was built or run for
this document, apart from `rg`/`git` searches and the arithmetic in §3.7.

User decisions this proposal implements (2026-12-03):

* **D8.** Absence of overflow is proved statically by typing (Sum-Fit). A
  runtime check that makes the error "not happen" is not acceptable.
* **Ranges.** A column type is a logical value refinement (range, order,
  equivalence) plus a representation (codec).
* **Planner.** The planner *proposes* ranges, keys and degree bounds and
  records them as IR facts. Whether they hold is an input contract.
* **Loader.** The loader/storage boundary establishes the refined input types
  ("parse, don't validate").
* **Tradeoffs.** Every tradeoff is a *stated* semantics with a known guarantee,
  selected by type or IR and never by a flag. Theorems are parameterized by
  the chosen semantics.

The user's answers to the open questions of §10 (2026-12-03) are recorded in
§12, together with the analyses they requested: guarantee levels, floats,
dictionary stability, and a survey of numeric typing and overflow.

---

## 0. Summary

* **Finding.** The compiler and runtime depend on value ranges, cardinality
  bounds and codec properties in at least 30 places (§1). None of them is a
  type. Each is established in one of four ways:
  * runtime measurement with a fallback, which affects performance only: Packed
    canon, dense membership, FOR blocks, sorted-run offsets;
  * a runtime error: GPU u32 domains, dictionary size;
  * the loader, without recording the result anywhere: Date, Decimal;
  * nothing at all: integer `sum`, `let` arithmetic, float sums.

  The correctness-relevant cases are all in the last two groups.
* **Mismatch.** One source program with an integer `sum` has four meanings
  today. The spec says "the declared additive commutative monoid"
  (`doc/formal/backend_ir.tex:1499-1500`), which is ambiguous. certify models
  the exact sum in ℤ (`certify/theories/Premises.v:27-36`,
  `RustFragment.v:196-203`). The CPU release build wraps
  (`passes/cq-physical-realization/src/operators.rs:101` (HEAD); `Cargo.toml`
  has no `overflow-checks` override, `:368-392`), and a debug build panics. The
  GPU raises a sticky flag on partial sums (`doc/formal/gpu.tex:547-550`).
  These differences are silent (§4.3).
* **Proposal.**
  * **Refined column types:** `T where lo..=hi`, order and equivalence
    refinements, and a codec with stated properties {E, O, A, S, I} (§2).
  * **Static rules:** Op-Fit, Sum-Fit and Count-Fit, interval propagation, and
    a cardinality bound N derived from keys, degrees and AGM (§3).
  * **Tradeoff catalog:** exact, modular, checked, float-reassociation and
    GPU-flag semantics, each selected by the aggregate's type in IR (§4).
* **Why no runtime check is needed.** Under Sum-Fit, every partial sum in every
  order, task partition and GPU block decomposition is the sum of a sub-bag of
  the same ≤ N values in `[lo, hi]`, so it lies in the same interval (§3.4).
  Plain addition in `T` is therefore exact on every target. A wrapping CPU
  `+=`, a GPU checked add and a task combine all compute ℤ. No flag is needed,
  and none can fire.
* **Performance.** Programs that satisfy the rules print the same tokens as
  today (the rules emit nothing). Programs the rules reject had admissible
  inputs that wrap. Ranges let the compiler choose narrower carriers
  statically, which is safe and faster (§8).

---

## 1. Inventory: where the compiler and runtime depend on ranges, cardinalities and codec properties

Legend for **established**:

* **Type:** a Rust type or trait bound checked by rustc, sometimes with a
  proved law.
* **Loader:** the loader rejects violating input.
* **Discovery:** measured at run time, with a fallback; affects performance
  only.
* **RT-error:** checked at run time; the run fails.
* **Unchecked:** assumed, never established.

### 1.1 Arithmetic results

| # | Site | Property relied on | Established | If false |
|---|---|---|---|---|
| A1 | CPU group fold: identity `T::default()`, update `state += arg` (`passes/cq-physical-realization/src/operators.rs:41-52, 100-101` (HEAD)) | the exact sum of the group's arguments, and every partial sum, fits the declared `T` | Unchecked. The spec says "declared additive commutative monoid" (`backend_ir.tex:1499-1500`) | release (`Cargo.toml:368-392`, no `overflow-checks`) **wraps silently**; debug panics, which is outside the totality premise (`denotation.tex:86-87, 101-104`) |
| A2 | Tasks keyed partials and host combine: `__cq_state.f += __cq_partial.f` (`features/sequence-tasks/src/keyed.rs:211-216, 226-229, 375-376` (HEAD)) | as A1, for partials and their combine | Unchecked | as A1. The tile grouping depends on the worker count (`features/sequence-tasks/src/combine.rs:76-85, 162-179`), so which partial sums exist does too [INFERENCE: not run] |
| A3 | Sequence pull `fold sum`: `fold(rows, 0, \|sum, p\| sum + v)` (`passes/cq-sequence-pull/src/lib.rs:960-971` (HEAD)) | as A1 | Unchecked | as A1 |
| A4 | `aggregate!` extension: `values.i += clone(col)` (`features/extensions/cq-ext-aggregate/src/expansion.rs:329-330` (HEAD)) | as A1. Its own doc says "overflow denotes bottom" (`.../cq-ext-aggregate/src/lib.rs:35`) and "other measures use the column's Rust arithmetic" (`:14-16`) | Unchecked | the doc promises ⊥ but release code wraps |
| A5 | GPU folds: "Every partial and combine addition uses checked addition … Overflow flagging is incomplete" (`gpu.tex:547-550`); "Every sum combine checks machine overflow; only final occupied cells are checked against the result carrier" (`gpu.tex:761-763`); accumulator `values: Buffer<i64>` (`experiments/gpu/sequence-runtime/src/group.rs:196-203` (HEAD)); `Err("Sequence grouped fold arithmetic failure")` (`:214-225` (HEAD)); `overflowing_add` / `checked_add` (`.../group/keyed.rs:54, 73`) | partial sums fit `i64` and the final sum fits the result carrier | RT-error (sticky flag) | the query fails. The failure can be spurious when the exact sum fits but a partial sum does not (cancellation, `gpu.tex:549-550`) |
| A6 | `count()`: identity `0usize`, `+= 1usize` (`operators.rs:45, 57-58` (HEAD)); `aggregate!` count is `usize` (`expansion.rs:329` (HEAD)) | count ≤ `usize::MAX` | Unchecked. The D8 text argues "2^64 valuations are not enumerable" (backend_ir.tex D8 hunk (uncommitted)), which is a time argument, not a typing argument | wraps or panics. Reachable only with a 32-bit `usize` [INFERENCE] |
| A7 | Float `sum` (`T = f64`), same emission as A1-A3 | BE-Collective requires `⊕` associative (`backend_ir.tex:565-567`); certify's host requires `v_sum_perm` (`Premises.v:60`) | Unchecked | the result depends on fold order: CPU tile grouping depends on `rayon::current_num_threads()` (`combine.rs:76-77`), and the GPU on block geometry [INFERENCE: not run]. BE-Collective's premise is false for IEEE `+` |
| A8 | `let` arithmetic in query bodies, e.g. `let revenue_units: i64 = price.scaled() * discount.scaled()` (`features/workloads/src/queries/retail/tpch/retail_h06.rs:58` (HEAD)); the same quantity hand-widened to `i128` in `tpch/tpch_q06.rs:178` (HEAD) and `tpch_q19.rs:116` (HEAD); `let sum: i32 = *x + *y` over `R(x: i32, y: i32)` (`extended/surface_let_chain.rs:15-18` (HEAD)) | the Rust expression does not overflow its declared type | Unchecked. "the compiler does not prove it by analyzing arithmetic, types or expressions" (`denotation.tex:137-139`); certify: "arithmetic is exact in Z. It matches Rust only when Rust does not overflow" (`certify/README.md:140-142`) | release wraps (e.g. `surface_let_chain` at `x = y = i32::MAX`); debug panics |

### 1.2 Value ranges used to choose a representation

| # | Site | Property relied on | Established | If false |
|---|---|---|---|---|
| R1 | Packed canon (`runtime/cq-storage/src/dedup.rs:122-135`): measures each column's ordinal span (`:219-250`), packs if spans plus position bits ≤ 64 or 128, otherwise falls back to the comparator (`:321-350`); positions must fit `u32` (`:336-339`) | spans fit 128 bits | Discovery. Selection only by authored advice: "that would need a recorded column representation fact" (`doc/formal/ir_structures.tex:830-835`) | never wrong; slower (extra measuring pass, or comparator fallback) |
| R2 | Dense membership `DenseMembership<K,B>`: span ≤ B, else hash (`runtime/cq-storage/src/adaptive.rs:389-430`; `AdaptiveKeySet` `:50-143`); budgets 2^24 (`ir_structures.tex:410-414`) and 2^26 for join filters (`doc/formal/passes.tex:1792-1794`) | key span ≤ B | Discovery | never wrong; memory or time |
| R3 | Scan FOR blocks: per-block span → W0/W8/W16, otherwise Plain (`runtime/cq-storage/src/scan.rs:294-313`); "Families are authored policies, never inferred from types" (`scan.rs:1-5`) | block span ≤ 2^16 | Discovery | never wrong; wider payload |
| R4 | Sorted-run offsets `u32` or `u64` (`runtime/cq-storage/src/sorted_run.rs:20-38`) | item count < 2^32 for the narrow form | Discovery (Verus-proved: "offset width never overflows", `certify/README.md:1494`) | never wrong |
| R5 | GPU `KeyDomain`: offset code `value − min` in `u32`, `Err` if the span ≥ `u32::MAX` (`experiments/gpu/device-columns/src/domain.rs:7-28`); bounds merged from member columns on the device (`.../native.rs:110-124`); rank vs offset choice by sparsity (`domain.rs:66-71`) | span of the union of member columns < 2^32 − 1 | Discovery + RT-error | the query fails at domain recording |
| R6 | GPU dense directories and range providers: "dense u32-addressed domain" (`gpu.tex:649-654`); GPU-DenseDirectory `n ≤ 2^32−1` (`gpu.tex:737-742`); keyed grid fold `D = ∏(1+max k−min k)` picks histogram vs radix (`gpu.tex:750-759`); "Computed values may exceed the u32 domain policy; loaded/domain fields may not" (`group.rs:187-194` (HEAD)); `rows ≤ u32::MAX` (`group.rs:334, 386` (HEAD)) | key spans and row counts within u32 | Discovery + RT-error | the query fails (`Err`), or the slower radix path runs |
| R7 | GPU publication FOR recipe: "Each packed field uses its minimum as base and its range bit width … Runtime bounds instantiate this recorded recipe … scalar folds record their monoid's fixed bounds" (`gpu.tex:663-670`); a key over packed runs records "one measured reduction with its readback" (`gpu.tex:706-711`); shared memory uses "four-byte certified narrow codes, otherwise eight bytes" (`gpu.tex:329-333`) | measured bounds enclose the values | Discovery (bounds are IR-recorded *sources*, values are measured) | never wrong if enclosing; costs a readback |
| R8 | Datalog device packing DL-DevicePacking: fields `w_i` bits from declared column widths (`doc/formal/datalog.tex:1442-1460`); `Field::encode` rejects "tuple value exceeds column domain" (`experiments/gpu/datalog-runtime/src/pack.rs:150-234`, check `:216-220`); native realization only over "unsigned 32-bit fields or symbol codes" (`datalog.tex:1641`) | value within the declared width | Type (declared `Column` width) + RT-error | load or encode error |
| R9 | `Date`: `i32` epoch days; the loader accepts only `YYYY-MM-DD` with 4-digit years (`io/cq-load/src/scalar.rs:315-349`), i.e. days ∈ [−719 528, 2 932 896], a 22-bit span (§3.7); `OrdinalDecode::WIDTH = W32` (`scalar.rs:302-309`); `Date::from_days(i32)` is public and unchecked (`scalar.rs:281-285`) | none today. A range exists but is unused and is **not a type invariant** (`from_days` bypasses it) | Loader (parse only), not recorded | nothing relies on it yet; it is a lost optimization (Packed and FOR could use 22 bits) |
| R10 | `Decimal<SCALE>`: `i64` coefficient, `SCALE ≤ 18` (`scalar.rs:71-89`); parse and Arrow rescale reject coefficients outside `i64` (`scalar.rs:93-113, 165-183`) | coefficient ∈ i64. No precision `p` is recorded (unlike SQL `DECIMAL(p,s)`) | Loader | no derived result range is possible: every Decimal sum looks like a full-`i64` sum |
| R11 | `StringCode(u32)`, sentinel `u32::MAX` never assigned (`io/cq-load/src/intern.rs:7-16, 34-39`); `assert!(next < u32::MAX)` (`intern.rs:250-253`) | distinct values < 2^32 − 1 | Loader (panic, not a typed error) | load panics |

### 1.3 Codec properties relied on

| # | Site | Property | Established | If false |
|---|---|---|---|---|
| C1 | `CodeDomain::exact`, used for equality, `!=`, joins and memberships on codes (`runtime/cq-storage/src/lib.rs:196-219`; A-Domain `doc/formal/passes.tex:80-105`) | **E**: injective on present values; an absent value gets a code no row has | Type (trait) + law proved for `StringDictionary` (`certify/README.md:1355`) | wrong join or filter results |
| C2 | `OrderedCodeDomain::lower/upper`, and A-DomainOrder for variable-to-variable `<` and `min`/`max` over codes (`lib.rs:221-265`; `languages/cq-lang-cq/src/domain.rs:241-265`; `passes.tex:86-88`; WF-Domain `doc/formal/ir_cq.tex:249-257`) | **O**: code order = value order on present values | Type (trait witness `domain::Ordered`, rustc) + law proved (`README.md:1356-1357`). README findings 1 and 2 (`:1437-1473`) are resolved at HEAD by A-DomainOrder | wrong `<`, `min`, `max` |
| C3 | `sum` over a coded variable is rejected: "a code domain has no decode" (`domain.rs:116-135`; `ir_cq.tex:254`) | **I** (decode) or **A** (affine) would be needed | Type (compile-time rejection) | — (conservative) |
| C4 | `OrderKey::ordinal`: one total, injective, order-preserving embedding (`runtime/cq-storage/src/key.rs:18-38`; IX-OrderKey `ir_structures.tex:418-427`) | E + O over the *whole* type domain, absent keys included | Type + Kani over whole domains (`README.md:1492`) | wrong dense, rank or radix reads |
| C5 | Scan blocks RT-ScanCodec: premise `fromOrdinal(ord(x)) = x` "is a premise on the host type, not compiler inspection" (`ir_structures.tex:429-447`); `OrdinalDecode` impls (`scan.rs:98-127`); S1 descriptor flags `equality`/`order` with runtime validation (`runtime/cq-storage/src/scan_format.rs:14-26, 202-211, 323-324`) | **I** (inverse ordinal), E, O | Type (trait, law unchecked: RT-ScanCodec is "trusted", `README.md:1501`) + RT-error for descriptors | wrong decoded values |
| C6 | BE-Code: "dec injective on K … enc monotone on c ⇒ equality, hashing and canon on K, and order reads on c, act on codes" (`backend_ir.tex:287-289`); `SequenceCodec`/`sequence::Dense` (`runtime/cq-storage/src/sequence.rs:12-13, 84-140`); `check_codec` samples it (`sequence.rs:141-160`) | E for equality/canon, O for order reads | Type + sampled check; Kani-bounded (`README.md:1499`) | wrong canon or order |
| C7 | Dictionary stability: "changing its contents panics rather than invalidating already encoded rows" (`intern.rs:109-113, 126-159`); "Never insert literals into a loaded dictionary" (`io/cq-load/src/lib.rs:85-86`); S1 `DomainId { namespace, version }` (`scan_format.rs:14-19`) | **S**: existing codes keep their meaning when the domain changes. Sorted codes are not stable under insertion, so the code avoids insertion | RT-error (panic or `Err` on change) | encoded rows silently denote other values |
| C8 | `STR-CarrierRead`: `valueWitness(r) ⇒ injectiveGlobalCode(r)` (`ir_structures.tex:477-483`); FOR translation "clipping to the code domain … never overflowing endpoint subtraction" (`gpu.tex:534-540`); "integers from different code domains are not comparable merely because their widths agree" (`ir_structures.tex:1094-1097`) | E per domain; domain identity | Checker records | wrong cross-domain comparison |
| C9 | GPU `KeyDomain` offset codes: `exact/lower/upper` clamp; `value(code)` asserts `code < bound` (`domain.rs:36-53`) | **A** (affine `v = c + min`), E, O and I on `[min,max]`; S only within those bounds | Discovery (bounds) + RT-error | assertion panic on an invalid code |
| C10 | DECODE sites: every reconstruction of a logical value from a code is tagged `DECODE R` (Rust read), `P` (publication), `V` (aggregate operand) or `?` (unclassified). `rg` over the repository counts 14 R, 283 P, 72 V and 130 `?` | **I at site**: a decode is available exactly where a value is demanded (`gpu.tex:542-546`) | Comment convention; `?` sites are unclassified | decode used where no inverse is lawful |
| C11 | `RadixSpline` f64 interpolation: "IEEE-754 interpolation has at most four epsilon times the rank span of absolute rounding error; `search_error` includes" it (`runtime/cq-storage/src/radix_spline.rs:85-91, 114-121`) | a stated float error bound | Analysis in the code comment; Kani "not established" (`README.md:1500`) | missed rank, i.e. a wrong lookup |
| C12 | Leibniz admissibility and total order of representation equality and order (`doc/formal/denotation.tex:96-100`; `cq-storage/src/lib.rs:65-81, 183-194`); `f64` "fails" Leibniz (`lib.rs:68-70`) | ≡ is identity; Ord is total and consistent with it | Unchecked premise (the `Eq`/`Ord` bounds are necessary, not sufficient) | wrong dedup or join |

### 1.4 Cardinalities, keys and degrees

| # | Site | Property | Established | If false |
|---|---|---|---|---|
| K1 | Input sets LD-RelationSet / LD-ColumnSet (`doc/formal/context.tex:140-165`; `io/cq-load/src/loader.rs:8-26`); proof-carrying `PrefixOrdered` (`io/cq-load/src/lib.rs:90-95`) | full-row uniqueness, prefix order | **Loader** ("parse, don't validate" already, for sets) | wrong multiplicities |
| K2 | Evidence documents: columns `min`/`max`/`distinct`/`max_degree`/`ranges` (`runtime/cq-evidence/src/lib.rs:252-290`); `Source ∈ {Exact, Hll, Bound, Declared, Calibrated}`, `Claim` (`:298-303`); keys need `Exact` or `Declared` provenance (`:356-361, 773-779`); interval tightening of rows/distinct/degree (`:688-709`); produced by the loader statistics (`io/cq-load/src/stats.rs:487-563, 577-619`) | facts about one dataset hash | Evidence (bound to a dataset hash, `features/planners/cost/src/cost/bounds.rs:36-56`) | slower plan only |
| K3 | Planner degree certificates: "Deterministic certificates, not cardinality estimates" (`bounds.rs:1-3`); `M_R(K) ≤ 1` from declared keys, `max_degree`, key sets (`:207-244`); HLL excluded from upper bounds (`:24-33`); min/max used to prove range disjointness (`:288-300`) | bounds valid for the bound dataset | Evidence | wrong *cost*; never a wrong answer |
| K4 | Default ordering: "Evidence chooses, it does not justify: the produced VO is checked by WF-VO and CK-Le" (`passes/cq-order/src/evidence.rs:30-34`) | — | Evidence for choice only | — |
| K5 | Keys are excluded from context facts: "assuming one would let a pass replace the query by a different one, so keys are out of scope until a provenance model exists" (`context.tex:198-203`) | — | — | — |
| K6 | Statistic guards BE-StatsRead and runtime choice BE-Choose with "checked equal support" (`backend_ir.tex:291-306`) | — | choice between equal-meaning arms | performance only |
| K7 | BE-Length "bounded with an overflow flag" (`backend_ir.tex:572-575`); GPU capacity: reservation retry, and "a failed count (including a wrapped reservation) rejects the whole attempt" (`gpu.tex:422-460`) | publication length ≤ capacity | Discovery + replay (a resource, not a value) | replay; never a truncated answer |
| K8 | Recursive Datalog with value-generating heads: "termination is the caller's responsibility: the ascending chain need not stabilize" (`doc/formal/incremental.tex:398-406`; `datalog.tex:22-27, 929-932`) | finite reachable domain | Unchecked | divergence |

### 1.5 The design finding

There are at least 30 dependencies, and none of them is a type. Each falls into
one of these groups:

1. **Representation choice by runtime measurement with fallback:** R1-R4, R7,
   K6, K7. These are semantically safe: a wrong guess is impossible, so only
   speed is at stake. Each pays a measuring pass or readback, and each
   forbids static selection ("Selection never chooses it itself",
   `ir_structures.tex:834-835`).
2. **Runtime errors:** R5, R6, R8, R11, A5. The program is well-formed but
   fails on legitimate data. With a declared range, the same check could move
   to load time, or become impossible.
3. **Loader-established but unrecorded:** R9, R10, K1. The information exists
   and is discarded. Date's range is not even an invariant, because
   `from_days` is public.
4. **Unchecked:** A1-A4, A6-A8, C5, C12, K8. These are the correctness gaps.
   A1-A4 and A8 give **silently wrong answers** in release builds.

The codec side is in better shape. E and O already exist as trait witnesses
with proved laws (C1, C2, C4), and BE-Code states the E/O split (C6). What is
missing is A, S and I as stated properties, and a vocabulary that connects
codec properties to value refinements.

---

## 2. Refined column types

### 2.1 Syntax sketch

This extends the CQ `ColumnDecl` (`ir_cq.tex:11`) and `Decl` (`:10`). As with
`[LogicalTypeId]` and `in [DomainId] (D)` (`ir_cq.tex:24-34`), refinements are
interned once, ride unchanged in every IR that carries declarations, and are
reprinted verbatim.

```
ColumnDecl ::= c ":" Type ["[" LogicalTypeId "]"] [Refine]
               ["in" ["[" DomainId "]"] "(" Expr ")" [CodecProps]]
Refine     ::= "where" ColPred ("," ColPred)*
ColPred    ::= Lit ".." ["="] Lit                 -- value range (const literals of Type)
             | "unordered"                         -- no semantic order (min/max/< rejected)
             | "eq" "(" Path ")"                   -- declared equivalence (default: Leibniz)
CodecProps ::= "{" Prop ("," Prop)* "}"           -- Prop ∈ {E, O, A, S, I}
Decl       ::= relation R(ColumnDecl, ...) ["where" RelPred ("," RelPred)*] [= (Expr)];
RelPred    ::= "key" "(" c, ... ")"                -- functional dependency K → all columns
             | "degree" "(" c, ... ")" "<=" Lit    -- max rows per K-value
             | "rows" "<=" Lit                     -- cardinality bound
```

Example (TPC-H lineitem, the ranges of the TPC-H specification, §3.7):

```rust
relation Lineitem(
    l_orderkey: i64 where 1..=6_000_000_000,
    l_linenumber: i64 where 1..=7,
    l_returnflag: StringCode in (dictionaries.domain("l_returnflag")) { E, O, I },
    l_quantity: Decimal where 100..=5_000,           // coefficient, scale 2: 1.00..=50.00
    l_extendedprice: Decimal where 0..=10_494_950,   // 0.00..=104_949.50
    l_discount: Decimal where 0..=10,                // 0.00..=0.10
    l_shipdate: Date)                                 // Date's own type range (§2.2)
  where key(l_orderkey, l_linenumber), degree(l_orderkey) <= 7, rows <= 10_500_000_000;
```

Range endpoints are compile-time literals of the column type (for `Decimal`,
literals of the coefficient). They are never host expressions: a host capture
is a run-time value (`ir_cq.tex:28-30`) and cannot discharge a static rule.
Refinements attach to the interned `LogicalTypeId`. Two columns with equal Rust
types and different refinements are distinct logical types, exactly as
explicitly different ids already are (`ir_cq.tex:24-27`).

### 2.2 Meaning

A column type is the pair **(logical refinement, representation)**:

* **Logical refinement** `{v : T | φ(v)}`. This is a set of logical values
  together with the equivalence and order the relational centre uses on them.
  * **Range** `lo..=hi`: the set `{v ∈ ⟦T⟧ | lo ≤ v ≤ hi}`, under T's
    semantic order. A type with no stated range has the range of its type:
    `i64` is `i64::MIN..=i64::MAX`, and `Date` is its loader range (below).
  * **Order**: the semantic total order (`denotation.tex:99-100`). Present by
    default for `Ord` types. `unordered` withdraws it, and then `<`, `min`,
    `max` and range predicates on the column are rejected.
  * **Equivalence**: the relational equality. The default is Leibniz
    (`denotation.tex:96-98`). `eq(P)` declares a coarser equivalence `≡_P`
    (for example a collation). That is admissible only with a codec that is E
    modulo `≡_P` and opaque Rust that reads the column only through `P`'s
    canonical representative. This is an extension point; nothing in the
    repository needs it today.
* **Relation refinement**: `key(K)` means `|σ_{K=k}R| ≤ 1`; `degree(K) ≤ d`
  means `|σ_{K=k}R| ≤ d`; `rows ≤ n` means `|R| ≤ n`. These are the
  statements `cq-evidence` already carries as facts (`KeyDeclaration`,
  `max_degree`, `rows`, `runtime/cq-evidence/src/lib.rs:252-275, 356-361`).
  The difference is that here they are **types established by the loader**,
  not observations.
* **Representation**: the stored carrier and the codec `c : ⟦refinement⟧ →
  Code` (identity when there is no `in (D)`), with the properties of §2.3.

The typing judgment for stored data: a database `I` *inhabits* a schema `Σ`
(`I ⊨ Σ`) iff every value of every column satisfies its refinement, every
relation refinement holds, and every stored code is `c(v)` of its logical
value (the existing `stored` premise, `certify/README.md:1358`). `I ⊨ Σ` is
established once by the loader (§6) and is a premise of every theorem (§7).

**Type invariants of scalar types.** For a range to be a type property and not
a convention, every constructor of the type must establish it. `Date` is the
counter-example today: `Date::load` restricts years to four digits
(`scalar.rs:315-329`), but `Date::from_days(i32)` is public and unchecked
(`scalar.rs:281-285`). The proposal makes `from_days` checked (`Result`) or
crate-private. `Decimal::from_scaled` already returns `Result`
(`scalar.rs:78-85`) and would check the declared precision as well (§6).

### 2.3 Codec properties

For a codec `c` on a column with refinement `V`, where `P ⊆ V` is the present
(stored) values:

| Prop | Statement | Existing counterpart |
|---|---|---|
| **E** injective | `∀x∈P, v∈V. c(x) = c(v) ⇔ x ≡ v`; absent values map to a code no stored value has | `exact_law` (`certify/README.md:1355`), BE-Code "dec injective" (`backend_ir.tex:287`) |
| **O** order-preserving | `∀x∈P, v∈V. x < v ⇔ c(x) < lower(v)` and `x ≤ v ⇔ c(x) < upper(v)`; on present values `x ≤ y ⇔ c(x) ≤ c(y)` | `lower_law`/`upper_law`, `OrderedCodeDomain` (`lib.rs:221-231`), BE-Code "enc monotone" |
| **A** affine | `∃ a≠0, b. ∀x∈V. x = a·c(x) + b`, computed in ℤ | GPU `KeyDomain` offset (`a=1, b=min`, `domain.rs:36-53`); FOR blocks per block (`scan.rs:309-310`); OrderKey's sign flip (`a=1, b=−2^63`, `key.rs:31-38`) |
| **S** stable | for every domain growth `D ⊆ D'` allowed by the type (the range), `c_D(x) = c_{D'}(x)` for every `x ∈ D` | none. Sorted dictionaries are not S, and the code forbids growth instead (C7) |
| **I** decodable at site | a decode `d` with `d(c(x)) = x` is available at every site that demands the logical value (DECODE R/P/V) | `SequenceCodec::decode` (`sequence.rs:84-91`), `Dictionaries::read/publish` (`intern.rs:174-186`), `OrdinalDecode` (`scan.rs:98-127`) |

The properties are **trait witnesses checked by rustc** (the pattern of
A-DomainOrder, which records a `domain::Ordered` capture so that an unordered
domain fails in rustc, `domain.rs:241-265`): `CodeDomain` (E),
`OrderedCodeDomain` (O), `AffineCodeDomain { fn scale(); fn offset(); }` (A),
`StableCodeDomain` (S, a marker whose law is relative to the declared range),
and `DecodeDomain { fn decode(); }` (I). The *laws* stay premises, discharged
per codec by proof (Verus/Kani), as the codec table of `certify/README.md:1355-1359`
does for E and O today.

**A range makes an affine codec stable.** An offset codec `c(v) = v − lo`,
where `lo` is the *declared* lower bound and not a measured one, is S for every
growth inside the declared range. It is O and A as well, with a code width of
`⌈log₂(hi−lo+1)⌉` bits. No dictionary is both O and S without gaps
(order-preserving dictionaries with gaps: Binnig, Hildenbrand, Färber, SIGMOD
2009). So for integer-like columns, the declared range is what turns the
measured GPU `KeyDomain` (R5) into a static, stable, 32-bit codec.

### 2.4 Internal order vs semantic order

There are two different orders, and the code already uses both without naming
them:

* **Semantic order** `≤_V`: the logical order the program means. It is used
  by `where x < t`, `x in a..b`, `min`/`max` and ordered output
  (`denotation.tex:42-57`). Reading it through codes requires **O**.
* **Internal order** `≤_c`: *any* total order on codes that is consistent with
  code equality. It is used by sort-dedup canon, merge co-iteration on equality
  keys, sorted-run and binary-search equality lookup, radix sets and Packed
  canon. These operations need only that `≤_c` is total and its equality is
  `≡` (via **E**). They never need `≤_c` to agree with `≤_V`.

Consequences:

* A first-sight (E, S, not O) interner is enough for canon, joins, group keys
  and Packed canon over codes. Today it is rejected only where semantic order
  is read (C2), which is correct.
* A canonical store must record **which** order it is sorted in. A canon sorted
  by codes may feed an equality merge but must not feed an ordered consumer
  (BE-CanonOrdered, `backend_ir.tex:258, 343`) unless the codec is O. Packed
  canon (`dedup.rs:131-133`) is lexicographic on ordinals, i.e. semantic order
  for OrderKey types (C4). Over E-only codes it is internal order.
* GPU-RadixSet's low-first lanes are an internal order; the typed layout's
  most-significant-first lexicographic embedding is semantic
  (`gpu.tex:326-327` keeps them apart). This proposal names the distinction
  the tex already observes.

### 2.5 What each operation requires

| Operation | Value refinement | Codec property |
|---|---|---|
| `==`, `!=`, join, semi/anti, membership, group key, hash bucket | equivalence (Leibniz or declared ≡) | E |
| canon / dedup, equality merge, sorted-run or binary-search equality lookup, Packed canon, radix set | equivalence + internal order | E (internal order on codes is free for integer codes) |
| `<`, `<=`, `in a..b`, Window/Point pruning (RT-Translate), `min`/`max`, `lower`/`upper` captures, ordered return, prefix-ordered canon | semantic order | O |
| `sum` over a coded column | range of the logical value | A (sum in code space: `Σx = a·Σc + n·b`) or I at a DECODE V site |
| opaque Rust read, answer publication | — | I (DECODE R / DECODE P) |
| incremental insert, Datalog IDB growth, joining codes across loads | range (to bound growth) | S |
| narrow carrier choice: FOR width, Packed width, dense bitmap, u32 device codes | finite range span | code range `[0, span)` |
| Sum-Fit, Count-Fit, Op-Fit (§3) | range + N | A or I if over codes |
| dense membership (exact contains) | finite span | E (O only for interval membership `ExactIntervalMembership`) |

### 2.6 Existing codecs, classified

| Codec | E | O | A | S | I | Code range | Source |
|---|---|---|---|---|---|---|---|
| identity (no domain) | ✓ | ✓ | ✓ | ✓ | ✓ | type range | — |
| `OrderKey` ordinal | ✓ (whole domain) | ✓ | ✓ (exact in ℤ: `c = x + 2^63` for `i64`, identity for unsigned) | ✓ | for `OrdinalDecode` types | `u64`/`u128` | `key.rs:18-123`, `scan.rs:98-127` |
| `StringDictionary` (sorted) | ✓ (absent → `MAX`) | ✓ | ✗ | ✗ | with the dictionary | `[0, |D|)` ∪ {MAX} | `intern.rs:34-107` |
| GPU `DictionaryDomain` | ✓ | ✓ | ✗ | ✗ | via the table | `u32` | `experiments/gpu/tpch/src/manifest.rs:53-80` |
| GPU `KeyDomain` (offset) | ✓ on [min,max] | ✓ | ✓ | only inside [min,max] | ✓ | `[0, bound) ⊂ u32` | `domain.rs:7-64` |
| GPU `Domain` (rank) | ✓ | ✓ | ✗ | ✗ | via the directory | `u32` | `domain.rs:66-187` |
| FOR block (Bytes family) | ✓ | ✓ | ✓ (per block) | ✓ (immutable block) | ✓ | W0/W8/W16 | `scan.rs:294-313` |
| Packed word | ✓ | lexicographic | per column | ✗ (spans measured) | not exposed | ≤ 128 bits | `dedup.rs:122-350` |
| `sequence::Dense` | ✓ | ✓ | ✗ | ✗ | ✓ | `u32` | `sequence.rs:109-140` |
| `route_index` hash | ✗ | ✗ | ✗ | ✓ | ✗ | `[0, P)` | `sharded.rs:485-492` |
| user first-sight interner (allowed by the trait) | ✓ | ✗ | ✗ | ✓ | ✓ | — | `lib.rs:221-225` |

---

## 3. Static rules

### 3.1 Judgments

* `Γ ⊢ e : T⟨I⟩`: under environment `Γ` (query variables with their refined
  types), every evaluation of expression `e` yields a value of Rust type `T`
  in the integer interval `I = [l, h]`, and **no intermediate Rust operation
  of `e` overflows or panics**. This is the Op-Fit obligation of AoRTE.
* `Γ ⊢ B ⇓ N`: the distinct valuations of body `B` number at most `N`.
* `Γ ⊢ agg : T⟨I⟩ ! σ`: aggregate `agg` has result type `T`, result interval
  `I`, and semantics `σ` (§4).

`Γ` comes from the refined declarations (loader-established, §6) and is
narrowed by `where` predicates along the written order, as in occurrence
typing and the path-sensitive refinements of Liquid types.

### 3.2 Interval propagation through expressions

The arithmetic fragment is the part of Rust that certify already models
(`certify/theories/RustFragment.v`, exact ℤ). The fragment is extended with
fixed-width types, and each operation gets a transfer function:

```
                Γ(x) = T⟨I⟩                          lit : T, lit ∈ T
 (Var)  ─────────────────────       (Lit)  ─────────────────────────────
         Γ ⊢ x : T⟨I⟩                        Γ ⊢ lit : T⟨[lit, lit]⟩

         Γ ⊢ e1 : T⟨[a,b]⟩   Γ ⊢ e2 : T⟨[c,d]⟩   [a+c, b+d] ⊆ T
 (Add)  ──────────────────────────────────────────────────────────    (Op-Fit)
         Γ ⊢ e1 + e2 : T⟨[a+c, b+d]⟩

         J = [min P, max P],  P = {ac, ad, bc, bd},   J ⊆ T
 (Mul)  ──────────────────────────────────────────────  (same premises as Add)
         Γ ⊢ e1 * e2 : T⟨J⟩

         Γ ⊢ e : S⟨I⟩   S ⊆ T (lossless From/as)        Γ ⊢ e : S⟨I⟩   I ⊆ T
 (Widen) ─────────────────────────────    (Narrow) ─────────────────────────
         Γ ⊢ T::from(e) : T⟨I⟩                      Γ ⊢ e as T : T⟨I⟩

         Γ ⊢ e2 : T⟨[c,d]⟩   0 ∉ [c,d]   ¬(T::MIN ∈ I1 ∧ −1 ∈ [c,d])
 (Div)  ───────────────────────────────────────────────────────────  (AoRTE: no panic)
         Γ ⊢ e1 / e2 : T⟨…⟩

         Γ ⊢ c : bool   Γ ⊢ e1 : T⟨I1⟩   Γ ⊢ e2 : T⟨I2⟩
 (If)   ─────────────────────────────────────────────────
         Γ ⊢ if c {e1} else {e2} : T⟨I1 ⊔ I2⟩

 (Opaque)  e outside the fragment, declared `let x: T = e`  ⟹  Γ ⊢ x : T⟨range(T)⟩
```

* **Trusted transfer table.** Representation projections of loader scalar
  types are listed once, with their law: `Decimal::scaled` is the identity on
  the coefficient (`scalar.rs:87-89`), `Date::days_since_epoch` likewise
  (`:287-289`), and `i128::from` is a widening. Every other method or call is
  `Opaque`. These two are the largest causes of certify's out-of-fragment
  queues today: method `scaled` (40 queues) and `Expr::Call` (26)
  (`certify/README.md:1429-1431`).
* **Narrowing by `where`.** After `where x < t` with `Γ ⊢ t : T⟨[c,d]⟩`, the
  continuation sees `x : T⟨[l, min(h, d−1)]⟩`; similarly for `<=`, `>`, `>=`
  and `in a..b`. `if` guards narrow only when the guard is in the fragment:
  `retail_h06.rs:56-57` writes `if discount.scaled() >= 5`, which is in the
  fragment through the transfer table.
* **Captures.** A closed host operand is evaluated once at run time
  (`ir_cq.tex:28-30`). Its interval is the range of its declared type, unless
  it is a literal. A capture of a refined logical type (a `Date`) has that
  type's range.
* **Code-domain variables** range over codes `[0, |D|)` for the purposes of
  carrier choice. For arithmetic they need A or I (§2.5).

### 3.3 Fit rules

Write `range(T) = [T::MIN, T::MAX]`. For a bag of `n ≤ N` values, each in
`[lo, hi]`, define `Σ⁻ = N·min(lo, 0)` and `Σ⁺ = N·max(hi, 0)`.

```
         Γ ⊢ B ⇓ N    Γ, B ⊢ e : S⟨[lo,hi]⟩    S ⊆ T    [Σ⁻, Σ⁺] ⊆ range(T)
(Sum-Fit) ──────────────────────────────────────────────────────────────────
         Γ ⊢ sum_T(e) over B : T⟨[Σ⁻, Σ⁺]⟩ ! exact

         Γ ⊢ B ⇓ N     N ≤ T::MAX
(Count-Fit) ─────────────────────────────────────
         Γ ⊢ count_T() over B : T⟨[0, N]⟩ ! exact

         Γ, B ⊢ e : T⟨I⟩
(Min/Max) ──────────────────────────────────────
         Γ ⊢ min(e), max(e) : Option<T⟨I⟩>
```

The user's form `N·max|R| ≤ max(T)` is the symmetric special case: for signed
`T`, `|T::MIN| = T::MAX + 1`, so `N·max(|lo|,|hi|) ≤ T::MAX` implies
`[Σ⁻, Σ⁺] ⊆ range(T)`.

A grouped sum is bounded by the whole valuation set: `|D_k| ≤ |D| ≤ N`
(`backend_ir.tex:1486-1497`). A per-group degree bound gives a tighter `N_k`
when the body has one (`degree(K)` on the grouping key).

**What happens when a rule fails.** The program is ill-typed, and the
diagnostic names the aggregate, the interval, `N` and the smallest `T` that
would fit. The author then has three choices:

* declare a tighter, true fact (a range, a key, a degree or a row bound);
* widen the result type, following SQL `DECIMAL` and Postgres `sum(int) →
  bigint` (§11);
* choose a non-exact semantics by type: `Wrapping<T>`, `Checked<T>`, a float
  type (§4).

The compiler never inserts a check, a guard or a widening on its own.

### 3.4 The partial-sum lemma: why Sum-Fit needs no runtime check

> **Lemma (sub-bag).** Let `X` be a bag of `n ≤ N` integers in `[lo, hi]`.
> For every sub-bag `Y ⊆ X`, `ΣY ∈ [Σ⁻, Σ⁺]`.

Proof: `ΣY` sums `|Y| ≤ N` terms. Each term is ≥ `min(lo,0)` and
≤ `max(hi,0)`, and these bounds hold for 0 terms as well. ∎

Every value an implementation materializes while computing `ΣX` is `ΣY` for a
sub-bag `Y`:

* a prefix of the CPU fold, in any valuation order;
* a task partial, or a combine of partials (A2);
* a GPU block partial, or a grid combine (A5).

Each node of a binary addition tree over a partition of `X` computes the sum of
the leaves below it. Under Sum-Fit, every such value is in `range(T)`, so the
machine addition in `T` equals the addition in ℤ, *whatever the machine
addition is*. This covers wrapping `+=` (release), checked `+=` (debug, no
panic), `overflowing_add` (the GPU flag is never raised) and a wider
accumulator narrowed at the end. Consequences:

1. The answer is **schedule-independent**. Addition in ℤ is associative and
   commutative, so the BE-Collective premise (`backend_ir.tex:565-567`) holds
   for the restriction of `+` to the typed interval. This holds even though
   `checked_add` is not associative as a partial function on all of `T`.
2. The GPU's sticky fold flag (A5) is **dead under Sum-Fit**. It can still be
   printed: a `Checked` semantics (§4) or a defensive device check is free to
   remain, but it carries no meaning and needs no `Result` in the answer
   type.
3. The D8 runtime machinery (`sum.rs` (uncommitted): the `OverflowFlag`, the
   `Result<_, Overflow>` answer type, P-SumChecked) is **unnecessary for every
   well-typed exact sum**. It would only *report* the failure of a premise the
   types already discharge.

### 3.5 Cardinality bounds `N`

`Γ ⊢ B ⇓ N` is derived structurally. Every rule cites a declared, loader-established fact:

| Body form | Bound | Fact used |
|---|---|---|
| atom `R(..)` | `rows(R)` | `rows ≤ n`; or the physical bound `isize::MAX / size_of::<Row>()` of an in-memory `Vec` (always available, usually loose) |
| `B1, B2` sharing variables `X` | `N(B1) · deg(B2 \| X)` | `key(K)` with `K ⊆ X` gives `deg = 1`; `degree(K) ≤ d` gives `d`; otherwise `rows(B2)` |
| cyclic join | AGM: `∏ rows(R_i)^{x_i}` for any fractional edge cover `x` | rows only (Atserias–Grohe–Marx, FOCS 2008) |
| with degree constraints | polymatroid bound (PANDA) | keys, degrees |
| `where`, `if`, negation, semijoin | `N(input)` | — |
| `let` | `N(input)` | — (functional) |
| `for p in e` | `N(input) · len(e)` | `len(e)` from `e`'s type (`lo..hi` gives `hi−lo`); opaque generators give ⊤ |
| union block `{B1} \| … \| {Bn}` | `Σ N(B_j)` | — |
| fallback block | `Σ N(B_j)` (Block-Else ⊆ union, `denotation.tex:164`) | — |
| grouped `D = δ(π_V ⟦B⟧)` | `N(B)` | — |

The planner already computes exactly these degree-based certificates for cost
(`features/planners/cost/src/cost/bounds.rs:207-244`: `M_R(K) ≤ 1` from
declared keys, `M_R(K) ≤ M_R(subkey)`, rows-as-degree). The proposal reuses
them as *typing* derivations, with two changes:

* every cited fact must be a loader-established refinement (§6), not an
  observation;
* `Source::Hll` and `Calibrated` facts are inadmissible. `safe_upper` already
  excludes HLL (`bounds.rs:24-33`).

A `⊤` bound fails Sum-Fit and Count-Fit unless the type range alone suffices.
For example, a `sum` of `bool`-as-`u8` into `u128` over any in-memory input
fits by the physical bound.

**Tightness.** For an acyclic key/foreign-key body, the degree chain bound is
attained by some database that satisfies the declared refinements: take every
value at `hi` and every degree at its bound. In that case a Sum-Fit failure
exhibits a real overflowing input. For cyclic bodies, AGM is tight up to the
polymatroid gap. [INFERENCE: tightness argued, not mechanized.]

### 3.6 Recursion: interval fixpoint with widening

The `let`/head arithmetic of value-generating recursive rules (K8) needs
intervals for IDB columns that depend on themselves. Abstract interpretation
over the interval domain (Cousot & Cousot, POPL 1977; Astrée):

1. Initialize `I_c = ⊥` for every IDB column `c`, and seed it from
   lower-stratum and EDB intervals.
2. Iterate `I ← I ∇ F♯(I)`. `F♯` evaluates every rule body with the
   transfer functions of §3.2 and joins head intervals. `∇` is interval
   widening with thresholds: an unstable bound jumps to the next threshold
   from `{declared range endpoints, program constants, range(T) endpoints}`
   (Astrée's thresholds).
3. Once stable, apply a bounded number of narrowing steps (`I ← I ∆ F♯(I)`).
   Narrowing recovers bounds imposed by `where` guards in the recursive rule,
   e.g. `where d < 100`.

Outcomes:

* **Converges inside the declared ranges, and every rule body is Op-Fit on
  `I*`.** By soundness of abstract interpretation, `lfp F ⊆ γ(I*)`. The IDB
  column refinements are proved, and they feed Sum-Fit downstream. Because
  every column of every IDB relation then ranges over a finite set, the
  reachable domain is finite (at most `∏_c |I*_c|` tuples per relation), and
  the ascending chain of `incremental.tex:395-399` stabilizes. **Termination
  is proved** for this class, which today is "the caller's responsibility"
  (`incremental.tex:402-404`).
* **Widens to a threshold outside the declared range, or a rule body fails
  Op-Fit on `I*`.** The program is ill-typed. Every fixed-width Rust integer
  is finite, so the analysis always terminates; it can only fail to prove the
  *declared* range. The author must do one of the following:
  * declare a wider range;
  * author a `where` guard in the rule, which is a change of meaning written by
    the author and never inserted by the compiler;
  * choose a modular or saturating semantics by type, with a stated meaning
    (§4).
* **Unbounded types** (`String`, `Vec`, big integers): no interval exists, and
  the program keeps the existing partial semantics ("may diverge",
  `datalog.tex:24-27`). This is the stated tradeoff "partial" in §4. Whether
  to require an explicit opt-in is open question Q7.

### 3.7 Worked example: TPC-H sums

The ranges come from the TPC-H specification as declared in §2.1. The bound
`N` comes from `orders` (`key(o_orderkey)`, `rows ≤ 1 500 000·SF`) and
`degree(l_orderkey) ≤ 7`, so `N ≤ 1.05·10⁷·SF`. The table gives the largest
scale factor for which Sum-Fit holds in `i64`, computed as
`⌊(2^63−1) / (N_per_SF · max)⌋`:

| Query site | Summand | `max` (coefficient) | bits | Sum-Fit in `i64` up to SF |
|---|---|---|---|---|
| `retail_h01.rs:71-72` (HEAD), `sum(price_units)` | `l_extendedprice` | 10 494 950 | 24 | 83 698 |
| `retail_h06.rs:58` (HEAD), `tpch_q06.rs:178` (HEAD) | `price·discount` | 104 949 500 | 27 | 8 369 |
| `retail_h10.rs:122`, `h14.rs:92`, `h15.rs:76` (HEAD) | `price·(100−discount)` | 1 049 495 000 | 30 | 836 |
| `retail_h01.rs:71` (HEAD), `sum(quantity_units)` | `l_quantity` | 5 000 | 13 | 1.7·10⁸ |

Also, every `Date` lies in [−719 528, 2 932 896] (years 0000-9999, the loader
format of `scalar.rs:317-329`). That span is 3 652 425 < 2^22.

The products themselves are Op-Fit in `i64` by a wide margin (≤ 2^30). The
`i128` widening in `tpch_q06.rs:178` and `tpch_q19.rs:116` (HEAD) is therefore
unnecessary for any SF ≤ 8 369 (q06) or ≤ 836 (q19). The same quantity is
already computed in `i64` in `retail_h06.rs:58`. Conversely,
`surface_let_chain.rs:15-18` (HEAD), `let sum: i32 = *x + *y` over
unrefined `i32` columns, fails Op-Fit. It is rejected until `R`'s columns
carry a range: at `x = y = i32::MAX`, release code wraps today.

---

## 4. Tradeoff catalog

### 4.1 Semantics, guarantees and selection

Each entry is a **stated semantics**. It is selected by the aggregate's (or
expression's) type, which is recorded in IR (`ir_ra.tex:14`:
`group r by [..] { a: Type = Agg(e); }`). It is never selected by a compiler
flag, a cargo profile or a target.

| Semantics `σ` | Selected by | Guarantee | Precondition | Precedent |
|---|---|---|---|---|
| **exact** | plain integer `T` (`i64`, `u32`, …), or `Decimal` | result = the sum in ℤ, on every target and schedule | Sum-Fit / Count-Fit / Op-Fit proved statically (§3) | SPARK range types + AoRTE; SQL exact numeric |
| **exact-widened** | result type wider than the argument (`sum: i128` over `i64`), or a `DECIMAL(p,s)`-style result precision | as exact | Sum-Fit in the result type | Postgres `sum(int4) → int8`, `sum(int8) → numeric`; SQL Server `decimal(38,s)` |
| **modular** | `std::num::Wrapping<T>` | result = Σ mod 2^w, schedule-independent (ℤ/2^w is a commutative group) | none | Rust `Wrapping<T>`, RFC 560 |
| **saturating** | `std::num::Saturating<T>` | **not schedule-independent**: saturation is not associative | none | Rust `Saturating<T>` |
| **checked** | an opt-in `Checked<T>` type | the answer is the exact sum or `Err(Overflow)`. It may fail when the exact sum fits but a partial sum does not; which inputs fail depends on the schedule | none | SQL "numeric value out of range"; Rust `checked_add`; the withdrawn D8 (`SumRun.run_correct`/`run_overflow`) |
| **GPU partial-sum flag** | today: the GPU target (A5). Proposed: the same `Checked<T>` | as checked, with `i64` lanes and a final carrier check | none | `gpu.tex:547-550, 761-763` |
| **float-reassoc** | `f32`/`f64` | the result is IEEE-754 addition over *some* order and bracketing of the bag. Different runs, worker counts and targets may differ within that set | none | IEEE-754 non-associativity; DuckDB documents multi-threaded floating-point aggregate non-determinism; Rust's unstable `algebraic_add` names this semantics |
| **float-deterministic** (optional) | a reproducible accumulator type | bitwise-identical across schedules | none | reproducible summation (Demmel–Nguyen, ReproBLAS); exact superaccumulators |
| **partial** (recursion) | unbounded column types in a recursive head | least fixpoint if reached; may diverge | none | `incremental.tex:402-404` today |

Notes:

* **The default is exact, and exact requires proof.** A plain integer `T`
  that fails Sum-Fit is a type error, not a silent fallback to modular. This
  is the core of D8 as the user restated it.
* **Checked is permitted only by name.** It is a legitimate semantics with a
  weaker theorem. It must never be the meaning of a plain `T`, because then
  the check would be "making the error not happen".
* **No emitter change for `Wrapping`.** `Wrapping<T>` already implements
  `Default` and `AddAssign`, so the existing CPU emission (`T::default()`,
  `+=`, A1-A4) realizes modular semantics as it stands [INFERENCE: not
  compiled]. GPU support for a `Wrapping` carrier needs a codec token (open
  question Q2).

### 4.2 How certify's theorems are parameterized

Today the certify host record already abstracts the sum:
`v_sum : list V -> option V` and
`v_sum_perm : Permutation l1 l2 -> v_sum l1 = v_sum l2`
(`certify/theories/Premises.v:46-62`). The concrete instance is exact ℤ
(`RustFragment.v:196-203`). The proposal replaces the function by a
**semantics record**:

```
Record SumSem (V : Type) := {
  sum_rel   : list V -> V -> Prop;                       (* allowed results *)
  sum_perm  : forall l1 l2 v, Permutation l1 l2 -> sum_rel l1 v -> sum_rel l2 v;
  sum_total : forall l, exists v, sum_rel l v \/ fails l (* checked only *) }.
```

Instances: `exact` (functional, ℤ, with the Sum-Fit premise linking it to the
machine), `modular w`, `checked lo hi` (result or `Overflow`, existential over
orders), and `float` (closure under reassociation). For functional instances,
every existing theorem keeps its statement: `validate_grouped_sound`'s
`RA.answers_den p t ↔ gate q ∧ ganswers …` is unchanged. For relational
instances it becomes `∃ choice` (the run's answer is *one* of the allowed
results). The certify verdict therefore always names its semantics: "accepted
under exact (Sum-Fit certificate …)", "accepted under float-reassoc". §7 lists
the lemmas.

### 4.3 Current mismatches (spec, model and code disagree silently)

1. **Integer `sum`: four meanings.**
   * Spec: "sum uses the declared additive commutative monoid"
     (`backend_ir.tex:1499-1500`). The monoid is unspecified: ℤ/2^w is one, and
     checked `+` is not a total monoid.
   * certify model: exact ℤ (`Premises.v:31-32`, `RustFragment.v:196-203`). It
     states that the wrapping case "is not modelled"
     (`certify/README.md:140-142, 1048-1055`).
   * CPU, Tasks, pull and `aggregate!`: `+=` in `T`, which panics in debug and
     **wraps in release** (A1-A4, `Cargo.toml:368-392`).
   * `aggregate!` documentation: "overflow denotes bottom"
     (`cq-ext-aggregate/src/lib.rs:35`), which its own code (A4) contradicts.
   * GPU: checked with a sticky flag, spuriously failing on cancellation (A5).

   The same query can therefore return a wrapped number on the CPU in release,
   panic on the CPU in debug, and fail on the GPU.
2. **Float `sum`.** No spec text exists. BE-Collective assumes associativity
   (`backend_ir.tex:565-567`), certify assumes `v_sum_perm` (`Premises.v:60`),
   and both are false for IEEE `+`. The Tasks result depends on
   `rayon::current_num_threads()` through the tile grouping
   (`combine.rs:76-77`) [INFERENCE: not run].
3. **`let` arithmetic.** certify evaluates in ℤ (`README.md:140-142`); Rust
   wraps or panics (A8).
4. **`count`.** The spec uses `(ℕ,+,0)` (`backend_ir.tex:1499`); the code
   uses `usize`. The D8 argument "not enumerable" is about time, not typing
   (A6).
5. **D8 (uncommitted).** It makes every integer sum `checked` and changes the
   answer type to `Result<_, Overflow>`:
   * runtime support: `runtime/cq-storage/src/sum.rs:1-15`;
   * spec: the RA-SumExact / P-SumChecked / SQ-SumResult hunk of
     `backend_ir.tex`;
   * answer types: e.g. `tpch_q06.rs` in the working tree;
   * proofs: `SumRun.v`.

   This is the *checked* entry of §4.1 imposed as the meaning of a plain
   `sum`, which the user rejects. Its proofs about `zsum` (`SumRun.v:30-43`)
   are reusable (§7).
6. **Date range.** It is enforced by `Date::load` but not by `Date::from_days`
   (R9), so it is not a type invariant.
7. **README code-domain findings 1-2** (`certify/README.md:1437-1473`) are
   resolved at HEAD by A-DomainOrder (`domain.rs:241-265`,
   `cq-storage/src/lib.rs:254-265`, `passes.tex:86-88`). The README text is
   stale on this point.

### 4.4 Principle: every sacrifice is stated

An intentional sacrifice of correctness is always named in a type or IR
marker, has a stated guarantee in §4.1, appears in the artifact's guarantee
header, parameterizes the theorem, and is never disguised by a runtime check.
An unmarked construct means the exact, total semantics and must be proved.
The full statement, with the `partial` recursion marker, `assume` annotations
and dataset-scoped facts, is §12.7. Guarantee levels are §12.3.

---

## 5. Planner contract

**What the planner proposes**, from evidence (`cq-evidence`, loader
statistics) and from declarations:

* **Ranges.** From `min`/`max` facts (`cq-evidence/src/lib.rs:263-268`),
  optionally with headroom: rounded out to a power of two, so that an
  incremental insert stays inside the range and the affine codec stays S
  (§2.3).
* **Keys and degree bounds.** From `keys`, `key_sets` and `max_degree`
  (`lib.rs:252-297, 356-361`), and the certificates of `bounds.rs:207-244`.
* **Representation choices that follow from the above:**
  * accumulator type (exact, or exact-widened when the result type is wider);
  * code width;
  * FOR family and width;
  * Packed canon with static spans;
  * dense vs hash membership;
  * GPU offset vs rank domain;
  * keyed grid fold histogram vs radix.

**How the facts are recorded in IR:**

* Declaration refinements are printed in declarations (§2.1). Like domain ids
  (`ir_cq.tex:33-34`), they are carried unchanged through RA′, IX, Physical,
  Structures and Sequence.
* Each aggregate records its semantics and, for exact, a **fit certificate**:
  the argument interval, the `N` derivation as a tree of rule applications
  whose leaves cite declaration refinements, and the resulting interval. This
  mirrors the citations `bounds.rs` already attaches to every bound
  (`Bound::annotate`, `:219-240`).
* Representation choices are recorded as Structures facts and codec tokens
  (`backend_ir.tex:750-759`). Each carries its static width and the refinement
  it relies on.

**Who checks what:**

| Fact | Proposed by | Established by | Checked by |
|---|---|---|---|
| column range, key, degree, rows | planner (from evidence) or author | **loader**, at load time (§6) | rustc sees the refined loader type; certify takes `I ⊨ Σ` as a premise |
| fit certificate (interval, `N`) | planner / type checker | — (derived) | compiler re-derives it structurally from the cited refinements (a WF-Fit rule, like WF-Domain `ir_cq.tex:249-257`), never by rerunning the planner (the CTX-Discharge discipline, `context.tex:58-63, 75-77`); certify re-checks it in Rocq |
| codec property E/O/A/S/I | catalog / author | codec implementation | rustc (trait witness); laws proved per codec (Verus/Kani) |
| representation choice (width, family) | planner | — | Structures checker: the width is admitted by the cited range |

**What the planner never does.** It does not assert that a fact holds, insert
a runtime check, change an answer type, or promote an observation to a type.
`Hll`, `Calibrated` and `Observation` claims cannot become refinements. An
`Exact` fact is a statement about *one dataset hash* (`bounds.rs:36-56`). It
becomes a type only when the loader that hands that dataset to the engine
checks it. The existing principle "Evidence chooses, it does not justify"
(`passes/cq-order/src/evidence.rs:30-34`) remains true for everything that
only affects choice. The new tier is evidence that *proposes* a type, which
the loader then *establishes*.

**On `context.tex:198-203`.** Keys are excluded from context facts because "assuming one
would let a pass replace the query by a different one". Under this proposal,
a key is not assumed: it is an input type established by the loader. It is
used only to bound `N` and to choose representations, which never changes
which query runs. Whether a loader-established key may also license
rewrites (e.g. dropping a canon boundary) is open question Q4.

---

## 6. Loader contract

**Rule LD-Refine** (the generalization of LD-RelationSet,
`context.tex:146-150`):

```
  B : Vec(Row_raw)   ∀ rows, columns: parse_c(cell) ∈ ⟦refine_c⟧   ∀ relation preds φ: φ(S)
  S = canon(parse(B))
 ──────────────────────────────────────────────────────────────────────────────────────
  loadRefined(B) = S : Refined<Vec<Row>, Σ>      supp(S) = supp(parse(B))     S ⊨ Σ
```

On a violation the load fails with a typed `cq_load::Error` (row, column,
value, refinement; `io/cq-load/src/lib.rs:143-185`). It never clamps,
truncates, panics or drops rows. This is "parse, don't validate" (King 2019):
the only way to obtain a `Refined<…, Σ>` is the loader, as the only way to
obtain a `PrefixOrdered` is `verify_prefix_order` (`io/cq-load/src/lib.rs:90-95`).
The `Refined` wrapper is what generated code accepts for a refined
declaration, so rustc enforces that refined inputs went through a loader.

Which current loader functions would establish which refinement:

| Refinement | Establishing function (current) | Change |
|---|---|---|
| range on integers | `Load::load` via `FromStr` (`scalar.rs:7-36, 45`), `load_arrow_into` (`:16-36`) | check `lo ≤ v ≤ hi` after parsing (vectorized on Arrow arrays) |
| range or precision on `Decimal` | `Decimal::load` (`scalar.rs:137-183`), `rescale` for Arrow `Decimal128(p,s)` (`:93-113, 188-239`) | check the coefficient range. Arrow/Parquet `Decimal128(p, s)` already carries precision `p`, so the range `±(10^p−1)` can be taken from the source schema and checked against the declaration. `from_scaled` (`:78-85`) checks the range |
| `Date` type range | `Date::load` (`scalar.rs:311-350`) | make `from_days` checked or private (§2.2); declared sub-ranges are checked after parsing |
| code domain E/O, code range `[0,|D|)` | `StringInterner::encode`/`finish` (`intern.rs:237-280`), `Dictionaries::commit` (`:137-159`) | the existing size `assert!` (`:250-253`) becomes a typed load error; the dictionary records `|D|` as the code range |
| code stability S | `Dictionaries::register`/`commit` reject changes (`intern.rs:126-159`) | unchanged for sorted dictionaries (S by freezing). An offset codec over a declared range is S by construction |
| full-row set | `canonicalize` (`loader.rs:8-17`), certified skip (`:19-26`), `ColumnarLoader` (`columnar.rs:22-23`) | unchanged (LD-RelationSet) |
| `key(K)`, `degree(K) ≤ d` | grouped loaders `Group<PREFIX>`, `csv_hash`/`csv_btree` (`loader.rs:28-88`) already split at a key prefix | after canonicalizing, check the adjacent run lengths per `K`-prefix (sorted) or bucket sizes (hashed): run length ≤ 1 (key) or ≤ d. `stats/degrees.rs` (`DegreeCollector`) computes the same quantity today as evidence |
| `rows ≤ n` | every loader (it knows `len()`) | compare after load |
| prefix order (existing) | `verify_prefix_order` → `PrefixOrdered` (`io/cq-load/src/lib.rs:90-95`) | the precedent; unchanged |
| scan block width / S1 domain flags | `ScanColumnBuilder::flush` (`scan.rs:294-313`), `bind_domains` (`tpch_q06.rs:141` (HEAD)), S1 `Domain { carrier, equality, order }` (`scan_format.rs:21-26`) | carrier, equality and order become *derived* from the refined type and codec properties, not authored by hand (`tpch_q06.rs:118-133` (HEAD)) |
| GPU key domain | `record_domain` (`native.rs:110-124`) → `KeyDomain::from_bounds` (`domain.rs:18-28`) | with a declared range, the domain is static (no device reduction and readback), and the `Err` for spans ≥ 2^32−1 becomes a compile-time check on the declared range |
| Datalog device fields | `Column::encode` (`pack.rs:178-222`) | the "exceeds column domain" check is implied by the input type and moves to the loader |
| evidence facts | `stats.rs:487-563` (`Source::Exact` for a dataset hash) | unchanged. A loader may *also* emit the established refinements as `Source::Declared` facts, so the planner and the type agree |

This hands each job to the component that can do it:

* the loader turns untrusted bytes into typed values;
* the type checker derives fit from types;
* the planner chooses among options that are equally correct;
* the runtime executes, with no checks.

The loader premise of certify (`stored`, `db_sets`: "trusted",
`certify/README.md:1358, 1501`) grows by one conjunct, `I ⊨ Σ`. The range
checks are simple enough for Kani to check over all values, which shrinks the
trusted base rather than growing it.

---

## 7. Rocq obligations

New lemmas. `SumRun.v` is uncommitted and contains `fits`, `zsum_app`,
`zsum_perm` and `zsum_concat` (`SumRun.v:30-43`). These general facts are
kept; the checked-run theorems move under the `checked` instance.

1. `fits_ity`: fixed-width integer types `ity := {lo; hi}`, `fits t z`, and the
   machine operations `add_wrap t`, `add_checked t` with their specs.
2. **`sum_fit_subbag`**: `length X ≤ N → Forall (in [lo,hi]) X → Subbag Y X →
   N·min lo 0 ≤ zsum Y ≤ N·max hi 0`.
3. **`tree_sum_machine`**: for any binary addition tree over any partition
   (lists of lists, as `SumRun.run` already models partials), if every node
   fits `t`, then machine evaluation with `add_wrap t` (or `add_checked t`)
   equals `zsum X`. Corollary with (2): **under Sum-Fit, every schedule's
   machine sum equals the exact sum.** This lemma replaces the D8 theorems
   `run_correct`/`run_overflow` (uncommitted) for the exact semantics.
4. `count_fit`: `length D ≤ N ≤ hi t → fits t (length D)`.
5. **`interval_sound`** for the arithmetic fragment of `RustFragment.v`. This
   requires typed integers in the value model (today `VInt (z : Z)` is
   untyped, `RustFragment.v:69-75`) and a typing judgment. Statement: if
   `Γ ⊢ e : t⟨I⟩` and `env ⊨ Γ`, then `rust_value e env = Some (VInt z)`,
   `z ∈ I`, and every intermediate Rust operation fits its type. The Rust
   evaluation therefore equals the ℤ evaluation. This discharges the
   `README.md:140-142` caveat instead of assuming it.
6. **`card_bound_sound`**: if `L ⊨ Σ` and `Γ ⊢ B ⇓ N`, then
   `length (ginterp …) ≤ N`, over the executable interpreter
   (`Group.ginterp`) with `NoDup` lists. Start with the degree-chain rules
   (atom, keyed or degree join, filter, `let`, union), which cover the TPC-H
   key/FK bodies. AGM needs Shearer's lemma and is a later, separate effort.
7. **`SumSem`** (§4.2) replaces `v_sum`/`v_sum_perm` in `Host`
   (`Premises.v:46-62`):
   * `group_den`, `ganswers` and `agg_row` are restated over `sum_rel`;
   * for functional instances, `group_bridge`, `ginterp_sound` and
     `validate_grouped_sound` keep their statements, with proofs adjusted
     mechanically;
   * new: `validate_grouped_machine_sound`. Given a recorded fit certificate
     that the validator re-checks, and `L ⊨ Σ`, the machine run in `T` (any
     order, any partition) has exactly `ganswers`. This is the theorem that
     makes "accepted" mean "the compiled code is right", not "it is right
     unless it overflows".
8. **Codec laws** in `Domain.v`. Add `affine_law` (A), `decode_law` (I) and
   `stable_law` (S, relative to the declared range) as separate premise
   records, next to `exact_law`/`lower_law`/`upper_law`
   (`certify/README.md:1355-1357`). `adom_sound` is unchanged. A new
   **A-DomainSum** (sum over an affine-coded column computed in code space,
   `Σx = a·Σc + n·b`) is proved from `affine_law` and Sum-Fit on the code
   interval.
9. **Internal vs semantic order.** Canon and merge over codes need only
   `exact_law` and a total order on codes. This should be stated separately,
   so that canon over E-only domains enters the fragment without any order
   law.
10. **`satisfies L Σ`** is a new conjunct of the `stored` premise (trusted,
    like `stored` itself; its loader halves are Kani-checked, §6).
11. **Widening soundness** (§3.6) is needed only when Datalog enters certify.
    The standard result is: a post-fixpoint of `F♯` under `∇` is above
    `α(lfp F)`.

Changes to existing results:

* The withdrawn D8 theorems are `ganswers_run_sound`/`ganswers_run_exact` and
  `validate_grouped_run_sound` (working-tree `Group.v`/`GroupValidate.v`),
  plus the checked theorems of `SumRun.v`. They are removed, or re-homed as
  the `checked` instance.
* The theorem counts of `check.sh` change accordingly.
* `validate_grouped_sound` and `validate_nform_sound` keep their statements
  for the exact semantics.
* The README overflow finding (`:1048-1055`) is replaced by a reference to (3)
  and (7).

---

## 8. Performance argument

1. **No slowdown for programs that already satisfy the rules.** The fit rules
   are compile-time judgments and print nothing:
   * no flag, no `Result` answer type, no checked addition;
   * the D8 hunk's per-addition overflow record and the end-of-group flag
     publication (`sum.rs:5-9` (uncommitted)) disappear;
   * declaration refinements are carried like domain ids, and printers ignore
     them until a representation step (item 3) uses them.

   So for any program whose declared and derived types pass Sum-Fit, Count-Fit
   and Op-Fit, the emitted tokens equal HEAD's.
   *Verification method* (to run in §9 step 5): print every workload and
   TPC-H kernel with and without the refinements, diff the printed token
   streams (the observer payloads `cargo xtask certify --tpch` already
   collects), and require byte equality. [Not run for this document.]
2. **Programs that change were not correct before.** A program changes only if
   it fails a fit rule even with all true refinements declared. For
   acyclic key/FK bodies, the bound is attained (§3.5), so some admissible
   input overflows, and HEAD's release build returns a **wrapped** answer for
   it (A1-A4, A8): `surface_let_chain` at `i32::MAX` is a concrete example
   (§3.7). For cyclic bodies with a loose bound, the change is a declaration
   (a tighter true fact), not a code change, and the program again prints
   identically. Either way, no correct program gets slower.
3. **Narrower types enabled by ranges are faster** [INFERENCE: not measured.
   Each site below is a measurement point for §9 step 8]:
   * **Accumulators and products.** `tpch_q06.rs:116, 178` and
     `tpch_q19.rs:116` (HEAD) use `i128` where `i64` provably suffices up to
     SF 8 369 / 836 (§3.7): two-word multiply and add become one-word, on the
     CPU and on the GPU.
   * **Packed canon.** Static spans remove the measuring pass
     (`dedup.rs:219-266`) and the fallback, and allow *automatic* selection,
     which the tex now forbids for lack of "a recorded column representation
     fact" (`ir_structures.tex:834-835`). H01's seven-column row
     (`retail_h01.rs:25`) has a static 98-bit key:
     * `l_linenumber`: 3 bits;
     * two codes over 3- and 2-value dictionaries (TPC-H `R/A/N`, `O/F`):
       2 + 1 bits;
     * quantity: 13 bits;
     * price: 24 bits;
     * `Date`: 22 bits;
     * `l_orderkey` (6·10⁹): 33 bits.

     With up to 30 position bits, the row and its position fit the
     single-`u128` `Wide` form (`dedup.rs:340-345`). Today the width depends
     on the measured data.
   * **FOR blocks.** A column with span ≤ 255 (e.g. `l_discount` 0..=10,
     `l_quantity` 100..=5 000 is ≤ 2^13) gets a *static* W8 or W16 family
     choice instead of per-block measurement (`scan.rs:298-313`). The S1
     descriptors' carrier is derived, not hand-written
     (`tpch_q06.rs:118-133` (HEAD)).
   * **Dense membership.** The span is known statically, so the compiler picks
     dense or hash at compile time. This avoids staging all keys before
     deciding (`adaptive.rs:50-104, 389-430`).
   * **GPU domains.** A declared range gives a static `KeyDomain`, which
     avoids the device reduction and host readback (`gpu.tex:706-711`;
     `native.rs:110-124`). It also removes the `u32` overflow error path
     (`domain.rs:22-25`), and 4-byte narrow carriers instead of 8-byte ones
     double the shared-memory capacity per member (`gpu.tex:329-333`). For the
     keyed grid fold, `D` is known statically (`gpu.tex:750-759`), so the
     histogram-vs-radix choice is compile-time.
   * **The GPU fold flag** is dead under Sum-Fit (§3.4). It can be omitted from
     the printed kernel for exact sums [INFERENCE: small gain; the flag is
     branch-free].

---

## 9. Migration steps (each step stays green)

"Green" means: the tests of the affected crates, `certify/check.sh` (all
results closed), `cargo xtask certify --tpch` and `--all` with no new
rejection, and, where stated, a byte-equal token diff of the printed
programs.

0. **Withdraw D8.** Revert the uncommitted D8 changes:
   * `runtime/cq-storage/src/sum.rs` and its `lib.rs` module line;
   * the `Result<_, Overflow>` answer types in workloads and macros;
   * `SumRun.v` checked theorems and the D8 hunks of `Group.v`,
     `GroupValidate.v`, `Check.v`, `backend_ir.tex`, `rules.tsv`, `README.md`
     and the CHANGELOG;
   * the new overflow tests.

   Keep `zsum_*` (`SumRun.v:30-43`) for step 6. Green = HEAD, which is green.
1. **Spec only.** In `backend_ir.tex` §Grouped folds:
   * replace "declared additive commutative monoid" with the semantics family
     of §4, with exact requiring Fit;
   * state BE-Collective's restriction to the typed interval;
   * record §4.3's mismatches as findings.

   No code changes.
2. **Syntax, carried and ignored.** Parse and print `where` refinements and
   relation predicates (§2.1). Intern them with `LogicalTypeId` and carry them
   through every IR. Printers ignore them. Green: a token diff shows every
   existing program prints identically, and a refined declaration prints the
   same as its unrefined counterpart.
3. **Loader.** Add `Refined<…, Σ>`, the range, key, degree and rows checks
   (§6), checked `Date::from_days` and the precision check on `Decimal`, and
   turn the dictionary size `assert!` into a typed error. Existing loader entry
   points are unchanged; refined declarations require the refined entry point.
   Kani harnesses cover the range checks.
4. **Fit checker as a report.** Implement interval propagation, `N`
   derivation and the fit rules (§3) as a checker pass (the structure of
   WF-Domain). Its output is a list of failing aggregates and expressions per
   program. It changes no output and is not a semantics flag: its result is
   not consumed by any printer. Green: unchanged expansion. Deliverable: the
   list of programs that fail.
5. **Annotate.** Add true refinements to the TPC-H and workload declarations
   (TPC-H spec ranges; the keys `o_orderkey`, `(l_orderkey, l_linenumber)`;
   degree 7; rows per SF), loaded through refined loaders. Re-run the report.
   Green: the step-1 token diff (§8.1) is byte-equal for every program, and
   the report lists only programs that are genuinely unproved (e.g.
   `surface_let_chain`).
6. **Make it law.**
   * The aggregate's semantics is recorded in IR and certify (`SumSem`,
     §4.2/§7).
   * A plain integer `T` that fails a fit rule becomes a compile error.
   * In the same commit, each program from the step-5 report is fixed: by a
     refinement, by a wider result type, or by an explicit semantics type
     (`Wrapping`, `Checked`, a float). Which one is used is the author's
     choice, recorded per program.
   * certify gets lemmas 1-7 of §7 and `validate_grouped_machine_sound`.

   Green: certify accepts every previously accepted queue, now under a named
   semantics; the token diff is byte-equal for all programs not in the
   step-5 list.
7. **Codec properties.** Add the A, S and I traits and laws (§2.3) and
   A-DomainSum. Rename and classify the `DECODE ?` sites (130 today) into
   R/P/V or remove them. Green: unchanged expansion, except programs that use
   newly admitted forms.
8. **Exploit ranges** for representation, one optimization per commit, each
   with its own measurement (repository policy: evidence before defaults):
   * static Packed spans and automatic Packed selection;
   * static FOR family and width;
   * static dense membership;
   * static GPU key domains and carriers;
   * `i128 → i64` accumulators where Fit holds.

   Green: answers equal, and the performance change is measured per target.
9. **Recursion.** The interval fixpoint for Datalog strata (§3.6). For
   converging programs, a proved range and finite domain, i.e. termination
   instead of a caller premise.
10. **Keys license rewrites** (decision Q4, §12.4). Rewrite
    `context.tex:198-203`: loader-established keys and inclusion dependencies
    are input refinements, not context facts. Add each licensed rewrite
    together with its certify lemma, which is relative to `satisfies L Σ`.
    Green: unchanged expansion for programs without key refinements, and
    certify accepts the rewritten queues under `Σ`.
11. **Guarantee levels** (decisions Q3, Q11, Q12, §12.3). Add fact scopes
    (`contract`, `spec(g)`, `dataset(h)`), specialization facts with their
    fallbacks, and the artifact guarantee header. Add the TPC-H spec
    document, parameterized by SF and checked against each generated dataset.
    Green: every existing artifact prints `level contract` with no
    sacrifices, except those explicitly specialized.
12. **Dictionary codecs** (decision Q8, §12.8). Add the S_m property and the
    epoch-extended, hybrid and gapped codecs, each selected by type. Adopt
    each one only after its measurement (`doc/STORAGE.md:804-810` plus
    §12.8).

---

## 10. Open questions for the user

All twelve questions were answered on 2026-12-03. The decisions and the
follow-up analyses are in §12. The questions are kept below as asked.

* **Q1. Programs without a provable `N`.** Opaque generators and unbounded
  inputs give `N = ⊤`. Is the rule "reject unless a semantics type is
  chosen", with no default? Or should a plain `T` with `N = ⊤` default to some
  named semantics? The proposal assumes rejection.
* **Q2. GPU's current semantics.** Should the GPU's sticky partial-sum flag
  survive as the `Checked<T>` semantics on every target? Or should it be
  removed, with checked sums offered only where a target implements them? And
  should `Wrapping<T>` get a GPU carrier?
* **Q3. Row bounds.** Are `rows ≤ n` facts declared in the schema
  (e.g. per-SF TPC-H bounds) or derived from the allocation limit
  `isize::MAX / size_of::<Row>()`? The latter is free but too loose for most
  `i64` sums.
* **Q4. Keys beyond widths.** `context.tex:198-203` excludes keys "until a
  provenance model exists". May a loader-established `key(K)` also license
  query rewrites, such as eliding a canon boundary or a semijoin? Or is it
  restricted to bounds and representation choice?
* **Q5. Floats.** Is float-reassoc the default meaning of `f64` sums, as in
  DuckDB? Should a reproducible accumulator type be offered? And is a totally
  ordered float type (`total_cmp`, E and O by bit pattern) wanted for keys and
  `min`/`max`?
* **Q6. The Rust fragment.** Method calls and functions outside the fragment
  give `Opaque`, i.e. the full type range. Is a small trusted transfer table
  (`Decimal::scaled`, `Date::days_since_epoch`, `From` widenings) acceptable?
  Or must every transfer be proved in `RustFragment.v` first? And should users
  be able to annotate `let x: i64 where lo..=hi = e`? That annotation is a
  claim about opaque code that only rustc's totality premise backs.
* **Q7. Non-converging recursion.** For unbounded column types, keep the
  existing "may diverge" premise silently, or require an explicit opt-in that
  names the `partial` semantics?
* **Q8. Stability.** For incremental workloads, should dictionaries become
  stable (first-sight E+S, with a separate rank structure for O)? Or stay
  sorted and frozen, as today (C7)?
* **Q9. Count width.** Is a 32-bit `usize` a supported target? If not,
  Count-Fit is trivially discharged by `rows` bounds, and `count` can stay
  `usize`.
* **Q10. Decimal results.** Adopt SQL `DECIMAL(p,s)` result-type rules
  (precision grows on `+`, `*` and `sum`, as in SQL Server's table and
  Postgres' widening), with the carrier (`i64`/`i128`) chosen by `p`?
* **Q11. Source of TPC-H ranges.** Declared from the TPC-H specification
  (independent of the data), or proposed by the planner from observed
  `min`/`max` with headroom? They differ in stability under regeneration.
* **Q12. `Exact` evidence as types.** May an `Exact` statistics fact bound to
  the loaded dataset's hash (`bounds.rs:36-56`) serve directly as a
  refinement when the loader verifies that hash? Or must the loader always
  re-check the refinement value by value?

---

## 11. Precedents

* **SPARK / Ada range subtypes and AoRTE.** `subtype T is Integer range lo ..
  hi` is a refinement whose run-time check GNATprove *proves* never fails
  (absence of run-time errors). The GNAT overflow modes (STRICT, MINIMIZED,
  ELIMINATED) state explicitly how intermediate expressions are computed. This
  informs Op-Fit and the rule that the meaning of a type never depends on a
  check that might fire. SPARK User's Guide §5.7, "Overflow Modes",
  <https://docs.adacore.com/spark2014-docs/html/ug/en/source/overflow_modes.html>.
* **Astrée interval domain.** Interval abstract interpretation with widening
  thresholds, which proved absence of run-time errors in flight software:
  * Cousot & Cousot, "Abstract interpretation", POPL 1977;
  * Blanchet et al., "A Static Analyzer for Large Safety-Critical Software",
    PLDI 2003.

  This informs §3.6 (thresholds = declared ranges, type bounds and constants)
  and the treatment of floats as sound enclosures (C11).
* **Liquid types.** Rondon, Kawaguchi, Jhala, PLDI 2008; LiquidHaskell. Base
  types refined by decidable predicates, with path-sensitive refinement from
  guards. This informs the `T where lo..=hi` syntax, narrowing by `where`, and
  keeping predicates to a decidable fragment (intervals, keys, degrees).
* **SQL `DECIMAL` result types.**
  * The standard gives `SUM` over exact numeric an exact numeric result of
    implementation-defined precision.
  * SQL Server: `e1+e2` has precision `max(s1,s2)+max(p1−s1,p2−s2)+1`; `e1*e2`
    has `p1+p2+1`; `SUM(decimal(p,s))` is `decimal(38,s)`.
    <https://learn.microsoft.com/en-us/sql/t-sql/data-types/precision-scale-and-length-transact-sql>
  * Postgres: `sum(int4) → int8`, `sum(int8) → numeric`.
    <https://www.postgresql.org/docs/current/functions-aggregate.html>

  This informs exact-widened (§4.1) and Q10.
* **Rust `Wrapping` / `checked_*` / `Saturating`.** RFC 560 makes overflow a
  program error that panics with debug assertions and wraps otherwise; opting
  in to modular arithmetic is done by type (`std::num::Wrapping<T>`). The
  cargo-profile dependence of RFC 560 is exactly what this proposal removes
  from query meaning; the by-type opt-in is what it keeps. <https://rust-lang.github.io/rfcs/0560-integer-overflow.html>
* **IEEE float reassociation in databases.** IEEE-754 addition is not
  associative. DuckDB documents that "floating-point aggregate operations with
  multi-threading" may give different results
  (<https://duckdb.org/docs/current/operations_manual/non-deterministic_behavior>).
  Reproducible summation is the known alternative (Demmel & Nguyen, ARITH
  2013; ReproBLAS). This informs float-reassoc and float-deterministic.
* **Worst-case join size.**
  * Atserias, Grohe, Marx, "Size bounds and query plans for relational
    joins", FOCS 2008 (the AGM bound);
  * Abo Khamis, Ngo, Suciu, "What do Shannon-type inequalities, submodular
    width, and disjunctive Datalog have to do with one another?", PODS 2017
    (degree constraints, PANDA).

  These inform §3.5. The planner's certificates (`bounds.rs`) are the
  degree-chain instance.
* **Parse, don't validate.** A. King, 2019. Refined values are produced only
  by the loader that checks them; the repository already does this for sets
  (LD-RelationSet) and prefix order (`PrefixOrdered`).
* **Order-preserving dictionaries.** Binnig, Hildenbrand, Färber, SIGMOD 2009.
  This is the known way to get O and (amortized) S together, and it informs Q8.
* **Size types.** Futhark, already cited by the tex (`backend_ir.tex`
  §related work at HEAD `:1591-1592`). Lengths in types are the cardinality
  analogue of value ranges.

---

## 12. Decisions (2026-12-03) and follow-up analyses

The user answered §10 on 2026-12-03. This section records the decisions and
the analyses they asked for. Where a decision changes an earlier section, the
section points here. Citations follow the convention at the top of the
document. Claims not executed are marked [INFERENCE].

| Q | Decision | Specified in |
|---|---|---|
| Q1 | A sum without a provable `N` is rejected unless its type names a semantics | §12.1 |
| Q2 | `Checked<T>` is an opt-in semantics whose false positives are stated; `Wrapping<T>` gets a GPU carrier | §12.2 |
| Q3 | Row-count bounds are declared in the schema. The planner may tighten one, as a specialization fact tied to a dataset identity | §12.3 |
| Q4 | Loader-established keys may enable rewrites; `context.tex:198-203` changes in a step of its own | §12.4, §9 step 10 |
| Q5 | Where floats occur today, and which uses matter for correctness. Float sums in queries get reassociation semantics | §12.5 |
| Q6 | Both: a cited table of trusted methods and range annotations on `let` | §12.6 |
| Q7 | Recursion over unbounded types requires an explicit, stated opt-in. This generalizes to the *stated-sacrifice* principle | §12.7, §4.4 |
| Q8 | Deeper analysis of dictionary stability under insertion | §12.8 |
| Q9 | 32-bit `usize` is not supported | §12.9 |
| Q10 | Adopt SQL `DECIMAL(p,s)` result rules, plus a survey of numeric typing and overflow in PL and DB research | §12.10 |
| Q11 | TPC-H ranges: generator specification vs observed data | §12.3 |
| Q12 | Exact statistics tied to a dataset hash may serve as types. The *guarantee level* of a compiled artifact is formalized | §12.3 |

### 12.1 Q1: no provable `N` means rejection

If an aggregate's `N` derivation (§3.5) ends at ⊤, or Sum-Fit or Count-Fit
fails, the program is ill-typed unless the aggregate's declared type names a
non-exact semantics from the §4.1 catalog. There is no default semantics. The
error message names:

* the failing aggregate;
* the interval and `N` derivation that were obtained;
* the facts that would close the gap: a range, a key or degree on the join
  path, or a `rows` bound;
* the semantics types that would make the program well-typed (`Wrapping<T>`,
  `Checked<T>`, a wider `T`).

### 12.2 Q2: `Checked<T>` with stated false positives; a GPU carrier for `Wrapping<T>`

**`Checked<T>`.** The type selects the *checked* semantics of §4.1. Its stated
guarantee, for one run with evaluation order and partition π:

* If the run answers `Ok(v)`, then `v` is the exact sum. This is never a
  wrapped value.
* If the exact sum does not fit `T`, the run answers `Err(Overflow)`.
* **False positives.** The run may also answer `Err(Overflow)` when the exact
  sum fits `T` but some partial sum *of π* does not. Example: summing
  `T::MAX, 1, −1` in that order. The set of inputs that produce false
  positives depends on π:
  * CPU: valuation order, the tile grouping by worker count
    (`features/sequence-tasks/src/combine.rs:76-85`), and the combine order;
  * GPU: block and grid geometry (`gpu.tex:547-550`).

  It is therefore not a property of the query alone. It is empty whenever
  Sum-Fit holds for `T` (§3.4). With Sum-Fit, `Checked<T>` and `T` give the
  same answers, and the check is dead.
* The answer type is `Result<_, Overflow>`, determined by the IR. The D8
  machinery (uncommitted: `runtime/cq-storage/src/sum.rs`, the
  SQ-SumResult/P-SumResult rules) is the *implementation* of this semantics.
  It is kept only behind the type. Its theorems `SumRun.run_correct` and
  `run_overflow` (uncommitted) are the `checked` instance of `SumSem` (§4.2).
* The GPU's current sticky flag (A5) *is* this semantics, with `i64` lanes and
  a final carrier check (`gpu.tex:761-763`). Wider lanes shrink the set of
  false positives without emptying it.

**`Wrapping<T>` on the GPU.** The carrier is `T`'s two's-complement lanes; the
partial and combine additions are plain wrapping adds, with no flag. This is
recorded as a codec/carrier token: the catalog codec tokens of
`backend_ir.tex:750-759`, and the Scalar carrier records of
`gpu.tex:663-670`, where a scalar fold "record[s] its monoid's fixed bounds";
for ℤ/2^w the monoid has no bounds. Lanes may also be wider than `T` (the
existing `i64` lanes, `group.rs:196-203` (HEAD)): for `w ≤ w'`, reducing the
`w'`-wrapped sum mod 2^w equals the exact sum mod 2^w, because 2^w divides
2^{w'}. The result is schedule-independent, since ℤ/2^w is a commutative
group, so BE-Collective holds (`backend_ir.tex:565-567`).

### 12.3 Q3, Q11, Q12: fact scopes, specialization and the guarantee level of an artifact

**Three scopes.** Every recorded fact φ carries the scope at which it is
established.

| Scope | What it states | Established by | Example (TPC-H `lineitem`) |
|---|---|---|---|
| `contract` | the declared schema: holds for *every* admissible input | the loader, per load (LD-Refine, §6) | `l_shipdate: Date` (type range, 22 bits); `rows ≤ 10_500_000_000` |
| `spec(g)` | a generator or specification contract for the family of datasets produced by generator identity `g` with parameters (e.g. SF) | the loader, per load, for datasets tagged `g`. The spec says what values are *possible*; the loader confirms that this dataset conforms | `l_shipdate ∈ 1992-01-02..=1998-12-01` (TPC-H `O_ORDERDATE + [1,121]`: about 2 525 days, 12 bits); `rows(lineitem) ≤ 7·1 500 000·SF` |
| `dataset(h)` | an exact observation on the dataset whose identity is `h` | exact statistics (`Source::Exact`) for the typed-row-stream hash `h` (`io/cq-load/src/stats.rs:401`; `runtime/cq-evidence/src/lib.rs:17-19, 160-167`) | `rows(lineitem) = 6 001 215` at SF 1; observed `max(l_extendedprice)` |

The scopes nest. For each fact kind,
`⟦φ@dataset(h)⟧ ⊆ ⟦φ@spec(g)⟧ ⊆ ⟦φ@contract⟧`: observed ⊆ spec ⊆ contract.
Upper bounds can only decrease towards the dataset, and lower bounds only
increase. Two checks enforce this:

* the IR checker rejects a specialization that is looser than its fallback;
* the statistics pass rejects a dataset whose observations leave the spec. It
  is then a non-conforming dataset, reported as a data error, and it does not
  carry the tag `g`.

**Existing hooks:**

* the planner input already distinguishes `DatasetIdentity::Unbound` and
  `Bound { dataset_hash, schema_hash, evidence_hash }`
  (`features/planners/cost/src/export.rs:60-64`);
* `validate_dataset` refuses evidence for another dataset
  (`features/planners/cost/src/cost/bounds.rs:36-56`);
* Parquet key certificates bind verified keys to the whole-file SHA-256
  (`features/workloads/xtask/src/tpch/data.rs:1-6`; IO-CpuLoadKey,
  `io/cq-load/src/loader.rs:19-26`);
* the TPC-H data already carries a generator identity: the marker
  `TPC-H-derived / DuckDB {version} / CALL dbgen(sf={sf})`
  (`features/workloads/xtask/src/tpch/data.rs:23-56`, marker at `:31-32`).

**Q3: declared bounds and planner tightening.** `rows ≤ n` (and every other
refinement) is declared in the schema at `contract` scope. This is the
*generalized fallback*. When the planner sees a tighter bound, it may record
it as a **specialization fact** in IR. Sources of a tighter bound:

* a `spec(g)` bound;
* an exact `dataset(h)` observation, e.g. `rows = 6 001 215`;
* a tighter interval derived for an IDB column by §3.6.

The record names the fact, its value, its scope, the dataset or generator
identity, and the fallback it specializes:

```
fact rows(Lineitem) <= 6_001_215 @dataset(sha256:…)  fallback <= 10_500_000_000 @contract;
fact range(Lineitem.l_shipdate) 1992-01-02..=1998-12-01 @spec(tpch-dbgen duckdb=1.x, sf=1)
     fallback Date::MIN..=Date::MAX @contract;
```

**Guarantee level.** For an artifact P (a printed program with its IR records):

* `facts(P)` is the set of facts cited by P's typing derivations (fit
  certificates), representation choices (widths, codecs, dense vs hash) and
  rewrites (§12.4);
* `level(P)` is the most specialized scope among `facts(P)`: `contract` <
  `spec(g)` < `dataset(h)`;
* `sacrifices(P)` lists P's named non-exact semantics and assumptions:
  `Wrapping`, `Checked`, float reassociation, `partial`, and `assume` (§12.6,
  §12.7).

The artifact's theorem is:

> For every input `I` that binds to `level(P)`
> * `contract`: any `I` the loader accepts;
> * `spec(g)`: `I` tagged `g` and conforming;
> * `dataset(h)`: `id(I) = h`, or `I` re-validated against every dataset fact
>   of P,
>
> the run of P on `I` returns an answer that `sacrifices(P)` allow for
> `⟦q⟧_I`. With no sacrifices, the answer is exactly `⟦q⟧_I`.

The three values are printed in the artifact header and in the certify
verdict:

```
guarantee {
  level dataset(sha256:…);
  facts [ rows(Lineitem) <= 6001215 @dataset(sha256:…), … ];
  semantics [ sum revenue: exact ];
  assumptions [ ];
}
```

The header is an explicit, inspectable property. Two artifacts can be
compared by diffing their headers.

**What a tightened bound changes in the guarantee.**

1. *Scope narrows.* A fit certificate or representation choice that uses
   `rows ≤ 6 001 215 @dataset(h)` is valid only on inputs that bind to `h`.
   The artifact's level becomes `dataset(h)`.
2. *Running on other data never yields a wrong answer.* An input with a
   different identity is refused at bind time with a typed error. The refusal
   is avoided only if the loader re-validates P's dataset facts value by
   value on the new input, which makes the facts hold for it. The runtime
   never runs a specialized artifact on input for which its facts are
   unestablished.
3. *Generalization is computable at compile time.* Replace every
   specialization fact by its fallback and re-run the fit checker and
   representation selection:
   * the same choices pass: the artifact generalizes unchanged, and only
     its level rises;
   * only wider choices pass, e.g. an `i64` accumulator becomes `i128`, or a
     98-bit Packed key needs the 128-bit form: the compiler reports this
     difference;
   * no exact choice passes: the generalized artifact needs a declaration or
     a named semantics, and the compiler reports which.

   This answers "plans may be generalized beyond the history data they were
   derived from". The declaration states how much is guaranteed, and the
   difference between the specialized and generalized artifacts is known
   before anything runs.
4. *Growth invalidates dataset facts.* An incremental insert or a Datalog
   round produces a new identity, so `dataset(h)` facts stop applying.
   Growing relations must therefore use `contract`/`spec` facts, or facts
   derived statically by §3.6, never observations.
5. *Optional pair of artifacts.* The compiler may emit the specialized and the
   generalized artifact and select between them at bind time by identity. This
   is BE-Choose (`backend_ir.tex:291-293`) with a guard on an established input
   fact, not a per-value check. Both arms are correct on their own domains, so
   the guard selects; it does not mask an error.

**Q11: TPC-H.** The data is generated by DuckDB's `dbgen`
(`features/workloads/xtask/src/tpch/data.rs:23-56`). The facts form three
layers:

* **Spec layer.** The planner receives the generator's specification as a
  *spec document*. It uses the format of the evidence documents (`Source::Declared`
  facts), parameterized by SF and scoped `spec(g)`. It contains the TPC-H
  column value rules (ranges of `L_QUANTITY`, `L_DISCOUNT`, `L_TAX`, the
  derived `L_EXTENDEDPRICE`, the date windows) and cardinalities (orders =
  1 500 000·SF; 1-7 lineitems per order, hence `degree(l_orderkey) ≤ 7`).
* **Observed layer.** Exact statistics of the generated data (`stats.rs`) are
  the base observations, at `dataset(h)` scope.
* **Contract layer.** The schema's types are the general fallback.

DuckDB's generator is "TPC-H-derived" (the marker text, `data.rs:31`), not an
audited implementation. The spec layer is therefore *checked* against every
generated dataset: observed ⊆ spec, enforced by the loader and statistics. A
violation is a generator bug, reported, never trusted. The same SF-1 data
illustrates the gaps between layers:

* `l_shipdate`: contract 22 bits; spec about 2 525 days, i.e. 12 bits;
  observed per-block FOR mean 12 bits (`doc/STORAGE.md:879`);
* `l_extendedprice`: spec max 104 949.50, i.e. 24 bits; observed FOR mean
  24 bits (`STORAGE.md:882`);
* h10/h14/h15 revenue sums: Sum-Fit holds in `i64` up to SF 836 from the spec
  alone (§3.7). At SF 1 the dataset bound gives 6 001 215 · 1 049 495 000 ≈
  6.3·10^15, far below 2^63.

**Q12.** Accepted, with the binding rule above. An exact statistics fact is
`Source::Exact` and has `Claim::Equal`/`Interval`; it is not `Hll` and not
`Calibrated` (`bounds.rs:24-33`). When it is tied to the typed-row-stream
hash of the loaded dataset, it serves as a `dataset(h)` refinement without a
value-by-value re-check. The loader computes the identity of every dataset it
binds, and that computation is the check.

### 12.4 Q4: loader-established keys license rewrites

`context.tex:198-203` excludes keys from context facts: "assuming one would
let a pass replace the query by a different one". Under this proposal a key is
not assumed. It is an *input type* that the loader establishes (§6). The
change is its own migration step (§9, step 10):

* **Rewrite `context.tex:198-203`.** Declared keys are input refinements
  (LD-Refine), not context facts. A pass may use a key, or an inclusion
  dependency (also loader-established), to replace the query by one that is
  equivalent on every `I ⊨ Σ`. The refinement relation of `denotation.tex:81-85`
  ("for every input I satisfying the premises") already has this form; `Σ`
  becomes part of the premises.
* **Licensed rewrites (first set).** Each is a known identity under the stated
  dependency:
  * eliding a canon/dedup boundary whose heading contains a key (the
    uniqueness already holds, CK-Return `context.tex:47-49`);
  * eliding a semijoin into a relation keyed on the join columns, when an
    inclusion dependency makes it total;
  * shrinking group keys by functional dependencies (K→A lets A leave the
    key and be carried as a value);
  * `N` bounds (§3.5), which only bound, never rewrite.
* **Guarantee.** A rewritten artifact cites the key in `facts(P)`. If the key
  is `dataset(h)`-scoped (an observed key), the artifact's level becomes
  `dataset(h)` (§12.3). The certify obligation is refinement relative to `Σ`:
  `∀I. I ⊨ Σ → ⟦P⟧_I = ⟦q⟧_I`. This needs one new lemma per rewrite, each
  using `satisfies L Σ` (§7, item 10).

### 12.5 Q5: where floats occur today

The search ran `rg '\bf64\b|\bf32\b'` over the whole tree, excluding `target`
and vendored code, and checked each hit. Main's grep is confirmed: **no
workload query uses float arithmetic.** The only `f64` under
`features/workloads/src` is a timing metric (`tpch_runtime.rs:422-424`).

| Where | Use | Correctness-relevant? | Notes |
|---|---|---|---|
| CQ language: `f64` columns, `let` types, answer types (`languages/cq-lang-cq/tests/normal.rs:247-255`: "relational type obligations are left to rustc") | allowed as payload and computed values | **yes, when used** | Comparing, joining or keying on `f64` is rejected by rustc through the `Eq` bound (`runtime/cq-storage/src/lib.rs:65-70, 183-188`). A float `sum` would get float-reassoc semantics (§4.1). No query in the repository does this today |
| Loader: `Load for f64` (`io/cq-load/src/scalar.rs:48`), "preserves Rust's IEEE-754 values, including NaN and infinities" (`io/cq-load/src/lib.rs:54`); raw batch decoders for unordered types (`loader.rs:32-33`); intern test (`intern.rs:589`) | value-preserving parse | yes (identity on values) | no arithmetic |
| Zone summaries: `MinMax<f64>` is a compile error, "Floats cannot acquire exact total-order summaries" (`io/cq-load/src/zone_docs.rs:54-59`); `NoBounds<f64>` never prunes (`zone.rs:157-161`) | — | yes, and already handled by type | a precedent: the type refuses an unsound summary |
| **RadixSpline** (`runtime/cq-storage/src/radix_spline.rs:84-112, 114-121, 214, 247-282`), used by `RadixRun` lookups (`radix_run.rs:191-195, 292-296`) | float interpolation of a rank, searched in a window of `search_error` ranks | **yes** | STR-RadixRun has the premise `k ∈ D ⇒ rank_D(k) ∈ window(k)` (`ir_structures.tex:626-630`). If float error exceeded the guard, `binary_search` inside the window would miss an existing key: a lost match, i.e. a wrong answer. Protection: integer differences before conversion (`:62-63`); an exact integer fallback for near-zero determinants in corridor construction (`:84-112`); a stated error bound of 4·ε·rank span plus a rounding guard `⌈n·4ε⌉` (`:118-121, 214`). Status: Kani "not established" (`certify/README.md:1500`). Selected only by the `radix_runs` retype (EXT-RadixRuns, `ir_structures.tex:632-635`) and by Datalog radix index runs (`incremental.tex:301-309`). Tradeoff class: *float model with a stated error bound* (§4.1), which needs a proof (Flocq-style error analysis, or Verus over `f64` with a stated rounding model) before it is "proved". It is not a checked or sacrificed semantics: if the bound holds, the answer is exact |
| HyperLogLog sketches: `runtime/cq-storage/src/statistics.rs:20-119`; loader statistics `io/cq-load/src/stats.rs:309-322`, emitted as `Source::Hll`/`Claim::Observation` (`stats.rs:610-619`) | distinct-count estimates | no | `safe_upper` and `safe_lower` ignore HLL (`bounds.rs:24-33`), so estimates never become bounds or types |
| `cq-evidence`: JSON floats are rejected, "not evidence integers" (`runtime/cq-evidence/src/lib.rs:478`); exact rationals instead (`lib.rs:327-333`) | — | supports correctness | evidence is exact by construction |
| Planner cost: selectivities (`features/planners/cost/src/cost/rank.rs:139-147` and others) | cost model | no | choice only (K4) |
| Timing and metrics: `features/workloads/src/tpch_runtime.rs:422-424`; `features/datalog/oracle/shared/src/harness.rs:75`; the xtask; GPU experiments (`experiments/gpu/tpch/src/certificate.rs:121, 154`, `loader.rs:87-90`, `sequence/core/src/emit.rs:5677-5680`, `printer-runtime/src/lib.rs:144-147`, `device-columns/src/rank.rs:35-40`, `datalog-runtime/src/packed_run/{leaf,merge}.rs`, `stats.rs:86`) | measurements | no | — |

Rule adopted: in queries, a float `sum` (or any float fold) has float-reassoc
semantics: IEEE addition over *some* order and bracketing of the bag, which
the type selects. certify uses the relational `float` instance of `SumSem`
(§4.2). In the runtime, every float use that affects answers must carry a
stated error bound and a proof obligation. At present only RadixSpline does.

### 12.6 Q6: trusted method table and range annotations on `let`

**Trusted transfer table** (§3.2). Each entry has a law and a citation and is
part of the trusted base, listed in certify's trusted-base section:

| Method | Transfer | Law and source |
|---|---|---|
| `Decimal::<S>::scaled(self) -> i64` | identity on the coefficient interval | `self.0` (`io/cq-load/src/scalar.rs:87-89`) |
| `Decimal::<S>::from_scaled(i64)` | checked: `Ok` iff in the declared range (after §6) | `scalar.rs:78-85` |
| `Date::days_since_epoch(self) -> i32` | identity on the day interval | `scalar.rs:287-289` |
| `<wider>::from(x)` for lossless integer `From` impls | identity | std |
| `i64::min/max`, `abs` (when `T::MIN ∉ I`), `clamp` | standard interval transfers | std |

Every other method or call is `Opaque` (full type range). The table grows
only together with the certify transfer lemma for each new entry.

**Range annotations on `let`.** `let x: T where lo..=hi = e` has two
meanings, which the compiler selects from the expression:

* **Checked ascription.** If `e` is in the fragment and its inferred interval
  is contained in `lo..=hi`, the annotation is a checked ascription (like a
  type ascription) and adds no premise. If the inferred interval is not
  contained, the program is ill-typed. The annotation cannot *narrow* an
  in-fragment expression.
* **Stated assumption.** If `e` is opaque, the annotation is a premise of the
  same kind as totality (`denotation.tex:101-104`), the analogue of SPARK
  `pragma Assume`. It is recorded in IR as `assume range(x) lo..=hi` and
  listed under `assumptions` in the artifact's guarantee header (§12.3). It is
  a *stated sacrifice* (§12.7). No runtime check is inserted.

### 12.7 Q7: recursion over unbounded types and the stated-sacrifice principle

**Recursion.** When §3.6 cannot bound a recursive relation's columns (their
types are unbounded, e.g. `String`, `Vec`, big integers), the relation needs
an explicit opt-in:

```
relation Reach(node: u32, path: Vec<u32>) partial;
```

The marker `partial` is recorded in Datalog Round IR and in the artifact's
`sacrifices`. Its stated semantics is the existing one: the least fixpoint if
reached; divergence otherwise is outside the meaning
(`incremental.tex:402-404`; `datalog.tex:24-27`). Without the marker, such a
program is ill-typed. With bounded types and a converging fixpoint, no marker
is needed, because termination is proved (§3.6).

**The principle (added to the tradeoff catalog as §4.4).** *Every intentional
sacrifice of correctness, made for performance or expressiveness, is stated,
named and visible.* Concretely:

1. **Named.** A sacrifice is selected by a type or an IR marker:
   `Wrapping<T>`, `Saturating<T>`, `Checked<T>`, float types, `partial`,
   `assume`, or a `dataset(h)`-scoped fact. Never by a flag, a profile, a
   target or a default. An unmarked construct always means the exact, total
   semantics, and it must be proved (§3).
2. **Stated guarantee.** Each sacrifice has a written guarantee in §4.1:
   what still holds and what may differ.
3. **Visible in the artifact.** `sacrifices(P)` and `level(P)` appear in the
   artifact's guarantee header (§12.3) and in the certify verdict. A reader
   can list every place where the program accepts "incorrect" for
   performance, without reading code.
4. **Parameterizes the theorem.** The proof statement is instantiated by the
   sacrifice (§4.2). It is never silently weakened.
5. **Not repaired by checks.** A sacrifice is never turned into an apparent
   guarantee by a runtime check. `Checked<T>` states its false positives
   instead.

### 12.8 Q8: dictionary stability under insertion

**What the code does today.** There are two worlds, with opposite choices:

| | Static analytics (TPC-H) | Growing relations (Datalog/DOOP, GPU Datalog) |
|---|---|---|
| Codec | sorted, dense, frozen `StringDictionary` (`io/cq-load/src/intern.rs:34-107`) | process-global first-sight `IStr`, whose `Ord` "is code order, not string order" (`features/datalog/doop/shared/src/interner.rs:1-7, 18-20`); GPU symbol codecs "fixed for the process" (`doc/formal/datalog.tex:1529-1531`, DL-DeviceSymbols `:1584-1589`) |
| Properties (§2.3) | E, O, I; not S: growth is refused (`intern.rs:109-113, 126-159`) | E, S, I; not O: ordered comparisons are rejected by rustc (`doc/STORAGE.md:1929-1931`) |
| Growth | none (a load error) | per round: DL-InsertNew (`incremental.tex:154-160`); runs merge by IX-RunMerge / GPU-RadixPublish (`incremental.tex:301-326`) |

`doc/STORAGE.md` §10 (`:738-810`) already lists policies A-E, marks the
choice as an open decision, and proposes "C for static, B (assign at
publication points) for growing". It rejects gapped codes, saying "E rejected
(breaks density)" (`:799`).

**What insertion costs, by codec.** Sorted runs, merge-path and RadixRun sort
by code, and partition routing hashes codes (`STORAGE.md:756-762`;
`runtime/cq-storage/src/sharded.rs:485-492`).

* **Sorted and dense (C).** Inserting `v` shifts the codes of every larger
  value. Everything that stores codes must be rewritten:
  * columns and index runs;
  * Packed words;
  * dense bitmaps, whose offsets shift;
  * radix directories;
  * hash partitions, because routing hashes the code;
  * GPU-resident runs;
  * already computed A-Domain captures, which are recomputed per invocation
    anyway.

  **A correction to `STORAGE.md:758-759`** ("re-coding means re-sorting every
  run"): for an order-preserving domain, the old→new remap
  `c ↦ c + |{new values < value(c)}|` is *strictly increasing*. Applying a
  strictly monotone map to one column preserves the lexicographic order of
  tuples. Sorted runs therefore stay sorted, and a remap is one streaming
  pass (a gather on the GPU), not a re-sort. Directories, bitmaps and hash
  partitions still need rebuilding. Re-sorting is needed only when moving
  *from* a non-order-preserving codec (first-sight) *to* a sorted one.
  [INFERENCE: argued, not measured.]
* **First-sight (A/B).** No rewrite ever. Deltas append codes that stay valid
  forever. Order reads must decode (I at site) or use a separate rank map.
  Determinism under parallel interning is lost unless assignment happens at
  publication points (`STORAGE.md:775-778, 787`).
* **Gapped order-preserving (E).** Insertion picks a code in the gap between
  its neighbours. When the gap is exhausted, a *local* relabel is needed. The
  known techniques:
  * gaps in order-preserving string dictionaries (Binnig, Hildenbrand,
    Färber, SIGMOD 2009);
  * the order-maintenance problem: Dietz & Sleator, STOC 1987; Bender, Cole,
    Demaine, Farach-Colton, Zito, ESA 2002. These achieve O(log n) amortized
    relabels per insert with polynomial label space;
  * ORDPATH (O'Neil et al., SIGMOD 2004): variable-length labels that never
    relabel ("careting in"), at the cost of a variable-width carrier.

  A local relabel is again strictly monotone, so runs stay sorted and only
  rows whose codes lie in the relabeled range are rewritten.

**A new codec property: S_m, stable up to monotone remap.** Growth may remap
codes by a strictly increasing map, published at an epoch boundary: the
round or load publication that `STORAGE.md:792-794` already identifies as the
place for code assignment. S_m preserves every *ordered* structure: sorted
runs, merge-path directories, Packed word order, RadixRun key order. It
invalidates *cached code values*: hash partitions, dense bitmap offsets,
captures and GPU-resident payloads, which are refreshed at the epoch. Sorted
dense dictionaries extended at epochs are S_m. Gapped codes are S between
relabels and S_m across them. First-sight codes are S. The §2.5 table gains
one row: operations that cache code values across an epoch (routing, bitmaps,
captures, resident GPU payloads) require S; ordered structures require only
S_m.

**Opportunities, i.e. ways to be faster.** Each is [INFERENCE] until measured.

1. **Code-space range scans (needs O).** Prefix and range predicates become
   code intervals: `LIKE 'abc%'` is `[lower("abc"), lower("abd"))`, and
   RT-Translate windows work on codes (`ir_structures.tex:443-446`). The tex
   notes that "sorted order permits intervals but does not itself establish
   that an interval optimization is implemented" (`STORAGE.md:1939-1941`);
   today prefix predicates prepare code sets at load (`dictionary_where`,
   `io/cq-load/src/intern.rs:208-216`). Ordered output, `min`/`max` and
   ordered merges also stay in code space; grouping on codes measured 0.061×
   the time of `String` (`STORAGE.md:940`).
2. **No-rewrite deltas (needs S).** Datalog rounds merge plain code words
   (IX-RunMerge, GPU-RadixPublish). Decode→merge→re-encode measured
   4.24-4.27× slower on CPU t1, 2.30-2.73× on t24 and 1.58-1.89× on CUDA
   (`STORAGE.md:938`). Stable codes also keep partitions and GPU-resident runs
   valid across rounds (`STORAGE.md:760-762`).
3. **Hybrid: sorted base plus appended overflow.** Codes `[0, n)` are a sorted
   base (E, O within the base, S); new values append codes `[n, n+m)`
   first-sight (E, S). Order reads compare codes directly when both are in
   the base. Otherwise they go through a rank map `rank: Code → u32`, rebuilt
   at each epoch: "order at site", the order counterpart of I at site.
   Equality, joins, canon and routing never need the rank, so Datalog-style
   workloads, which rarely read string order, pay nothing.
4. **Epoch re-sort amortization.** When the overflow exceeds a fraction θ of
   the base, fold it into a new sorted base at a round barrier. This is not
   monotone in the old codes, so the affected runs re-sort. With geometric θ
   (as RadixRun's ratio k, `incremental.tex:306-307`), each value is re-sorted
   O(log n) times amortized. The fold can be fused with the round's existing
   merge and dedup (`STORAGE.md:787`).
5. **Gapped codes under a declared growth bound.** A domain refinement
   `distinct ≤ n_max` (a range on the *code* domain, §2.1) fixes the code
   width statically: for gap factor `g`, the codes fit
   `⌈log₂(g·n_max)⌉` bits. Packed widths, GPU `u32` carriers and the dense
   vs rank choice then become static. Density is lost only for dense bitmaps
   and dense directories. `STORAGE.md:763-770` already notes that gapped codes
   "do not invalidate `OrderKey` or RadixRun", and sparse domains keep exact
   spline search (`ir_structures.tex:585-588`). So gapped codes are a
   *selectable* codec for growing, order-read domains, rather than rejected
   outright.
6. **Monotone remap on the GPU.** For S_m domains, an epoch remap is one
   gather kernel per column plus directory rebuilds. It replaces the device
   sort that a non-monotone re-encode would need.

**Recommendation.** Codec properties are chosen by type (§2.3), each a stated
tradeoff:

| Choice | Props | Insertion | Order reads | Fits |
|---|---|---|---|---|
| sorted, frozen (today, TPC-H) | E O I | load error (S by refusal) | code space | static analytics |
| sorted, epoch-extended | E O I S_m | monotone remap per epoch: one pass, no re-sort | code space | slowly growing analytics with order reads |
| first-sight (today, DOOP) | E S I | free | decode or rank map | Datalog symbols |
| hybrid base + overflow | E S I, O via rank | free; amortized epoch fold | base: code space; else rank map | growing domains with occasional order reads |
| gapped, bounded `n_max` | E O I S_m | local monotone relabel when a gap is exhausted | code space | growing domains with frequent order reads |

The type rules of §2.5 then accept or reject each operation per codec; no
operation silently decodes. The measurements needed are those listed in
`STORAGE.md:804-810`, plus:

* remap-pass cost vs run merge, per target;
* the new-symbol rate per Datalog round;
* prefix and range predicate speedup in code space;
* rank-map indirection cost for order reads on overflow codes.

### 12.9 Q9: 32-bit `usize` is not supported

`usize` is 64-bit on every supported target. Count-Fit for `count(): usize`
reduces to `N ≤ 2^64 − 1`. Any `N` derivation whose bound stays below that
discharges it: keyed joins over relations of fewer than 2^64 rows, or
unkeyed products whose declared row bounds multiply to less than 2^64.
A body whose `N` bound exceeds 2^64 − 1 (a large cross product) still fails
Count-Fit. Its count must then be declared `u128` or given a named semantics.
"Not enumerable in practice" is a time argument, and time is outside the
meaning (`denotation.tex:88-90`). The 64-bit assumption is a compile-time
assertion in the runtime (`usize::BITS == 64`), not a premise.

### 12.10 Q10: SQL `DECIMAL(p,s)` result rules, and a survey of numeric typing and overflow

**Adopted rules.** `Decimal<P, S>` replaces `Decimal<SCALE>`
(`io/cq-load/src/scalar.rs:71-89`). The value has `P` decimal digits, `S` of
them after the point, so the coefficient interval is `±(10^P − 1)`. Arrow and
Parquet `Decimal128(p, s)` already carry `P` (§6). Result types follow
SQL-style rules (SQL Server's table, see the precedents):

| Operation | Result precision | Result scale | Carrier |
|---|---|---|---|
| `e1 + e2`, `e1 − e2` | `max(s1,s2) + max(p1−s1, p2−s2) + 1` | `max(s1,s2)` | `i64` if P ≤ 18, `i128` if P ≤ 38, otherwise ill-typed |
| `e1 * e2` | `p1 + p2` (SQL Server adds 1) | `s1 + s2` | as above |
| `sum` over ≤ N values | `p + ⌈log₁₀ N⌉` (exact Sum-Fit in digits) | `s` | as above. SQL Server fixes 38 |
| rescale to align scales | `p + k` | `s + k` | Op-Fit on ×10^k |

These precision rules are the *contract-level* typing: they need no data.
When a tighter interval is known (a declared range or a `spec`/`dataset`
fact, §12.3), the interval decides the carrier, and the precision rule is the
generalized fallback. Example: in the TPC-H schema, `l_extendedprice` and
`l_discount` are `DECIMAL(15,2)`. For h10's `price·(100−discount)`, the
precision rule gives `100 − discount` 16 digits and the product 15 + 16 = 31
digits, so the contract requires `i128`. That is exactly what `tpch_q19.rs:116`
(HEAD) hand-codes. The `spec`-scoped intervals give at most 1.05·10^9, about
2^30, so the specialized artifact uses `i64` (§3.7).

**Survey: numeric typing and overflow in query and programming languages.**

| Work | What it does | What we take |
|---|---|---|
| SQL standard (ISO/IEC 9075-2, numeric value expressions and `<aggregate function>`) | exact numeric result types with scale rules for `+` and `*`; `SUM` keeps the scale with implementation-defined precision; overflow raises *data exception — numeric value out of range* (SQLSTATE 22003) | the scale and precision result rules (above). Not the runtime exception as the default meaning: it is the `Checked` entry of §4.1 |
| SQL Server and Postgres (precedents §11) | explicit precision tables; Postgres widens `sum(int4) → int8` and `sum(int8) → numeric`; both raise errors on overflow | widening as exact-widened |
| **DuckDB** | `sum(BIGINT)` returns `HUGEINT` (int128). Its statistics callback `SumPropagateStats` multiplies the input's min/max by `max_cardinality` and, if the product fits `int64`, switches to `sum_no_overflow` with an `int64` accumulator ([`sum.cpp`](https://github.com/duckdb/duckdb/blob/main/extension/core_functions/aggregate/distributive/sum.cpp)). Arithmetic statistics propagation removes overflow checks when ranges prove them unnecessary (`arithmetic.cpp`, `potential_overflow`). Issue [#24081](https://github.com/duckdb/duckdb/issues/24081): `SUM`/`AVG` over `HUGEINT` "silently overflows instead of erroring (on Combine step)" | the closest existing precedent for Sum-Fit: `N·[min,max]` decides the accumulator. DuckDB's stats are bounds of the *current* stored data, i.e. our `dataset(h)` scope, valid because plans are rebuilt per query. The issue shows that runtime checks are easy to miss in the partial-combine path; the sub-bag lemma (§3.4) covers combine by construction |
| **HyPer / Umbra / CedarDB** (compiling engines) | generate checked arithmetic and raise a "numeric overflow" error, as SQL requires ([CedarDB, "overflow handling"](https://cedardb.com/blog/overflow_handling/)). CedarDB measures scalar checked summation at 4.0-4.4× the time of unchecked, and a hand-vectorized check (AVX-512 `vpternlogd` on sign bits) at about 1.06× ([CedarDB, "vectorized overflow checking"](https://cedardb.com/blog/vectorized_overflows/)) | **They do use runtime checks.** Their inputs carry only SQL column types, and the standard mandates an error. We take the measured cost of the check, and the vectorized flag technique, for `Checked<T>` (the GPU's branch-free flag is the same idea). We do not take runtime checking as the meaning of a plain type |
| Typed or language-integrated query languages: Ur/Web (Chlipala, PLDI 2010 / POPL 2015), Links (Cooper, Lindley, Wadler, Yallop, 2006), language-integrated query (Cheney, Lindley, Wadler, ICFP 2013) | types guarantee well-formed queries and agreement between host and database types; numeric semantics is the database's | nothing on overflow. This confirms the gap this proposal fills |
| Refinement types for databases: STORM (Lehmann et al., OSDI 2021, LiquidHaskell over database schemas, for access policies); LiquidHaskell | refinements on schema columns and queries, checked by SMT. To our knowledge, LiquidHaskell's default models `Int` as mathematical integers, so machine overflow is not checked [INFERENCE: from documentation knowledge, not re-verified here] | refinements on columns, discharged at a trusted boundary. We add machine-width Op-Fit, which an unbounded-`Int` model leaves out |
| F\* / Low\* machine integers (Protzenko et al., ICFP 2017) | `UInt64.add` has a static precondition that the result fits; modular arithmetic is a separate operation (`add_mod`) | exactly Op-Fit with modular arithmetic by name. It confirms that "by type, never by check" is workable in a verified low-level language |
| SPARK / Ada, Astrée (§11) | proved absence of run-time errors; interval domain with thresholds | Op-Fit and §3.6 |
| Compiler range analysis: LLVM `nsw`/`nuw` flags (poison on overflow) and `!range` metadata; LazyValueInfo / CorrelatedValuePropagation infer `nsw`/`nuw` from ranges; GCC VRP; Rodrigues, Campos, Pereira, "A Fast and Efficient Range Analysis", CGO 2013 | the inference direction (ranges ⇒ no wrap ⇒ narrower or faster code) and the assumption direction (`nsw` as an unchecked promise) | the inference direction only. Once Sum-Fit or Op-Fit is proved, the printer *may* emit `unchecked_add` or `nsw` (Rust `unchecked_*`) as an optimization justified by the proof. It may never emit them without one |
| Datalog with arithmetic: Soufflé ("Turing-equivalent through arithmetic functors … programs that may never terminate", e.g. `A(i+1) :- A(i)`; `number` is 32-bit by default) ([tutorial](https://souffle-lang.github.io/tutorial), [types](https://souffle-lang.github.io/types)); lattice Datalogs (Flix, Datafun) that rely on lattice and monotonicity conditions for termination | no static termination or overflow check for arithmetic | §3.6: an interval fixpoint proves termination for bounded types. Soufflé's `A(i+1) :- A(i)` fails Op-Fit at `T::MAX` and is rejected unless the author writes a guard, a modular type or `partial` (§12.7) |

**Summary of what we take.**

* From SQL and DuckDB: result-type rules and the `N·range` test.
* From SPARK, Astrée and Low\*: static discharge.
* From LLVM: proof-justified fast arithmetic.
* From the compiling engines: the honest cost of runtime checks, which is why
  checks stay opt-in (`Checked<T>`).
* From Soufflé: the problem statement for recursion.
