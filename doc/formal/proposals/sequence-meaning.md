# Structures and Sequence: what the constructs mean (evidence base and proposal)

Status: proposal and evidence only. No code, tex or proof was changed. Worktree
`/data/mini_linq-wt/certify` at `395aba9a`. Citations are `file:line` at that
revision. A tex line may shift if its owner edits the file. Anything marked
[INFERENCE] was not executed. The probes in §6 were run against this tree from
a scratch crate outside the repository.

The question is what Structures and Sequence programs *mean*, so that a certify
validator can extend the proved chain (surface CQ ⇒ RA′ ⇒ IX ⇒ Physical,
`certify/README.md:920-1011`) down to the program the default CPU printer
consumes.

## 0. Summary

* **Structures.** The tex gives a Meaning: "that of the embedded Physical"
  (`doc/formal/ir_structures.tex:736-740`). The code enforces it structurally.
  A Structures rewrite must leave the Physical AST and its tokens exactly
  equal (`languages/cq-lang-structures/src/lib.rs:1814-1822`). Catalog
  retention may change only `pipe`→`let` on host renames
  (`lib.rs:1883-1907`), and Physical erasure drops modes anyway
  (`doc/formal/ir_physical.tex:346-351`). **Relational erasure is valid: the
  meaning of `(P,S)` is the meaning of `P`.** It holds only under
  representation premises (provider, codec and order laws) that the
  Structures checker does not discharge (`ir_structures.tex:286-306,
  738-740`), plus a few semantic-bearing records whose rederivation the
  checker does perform (§2.5).
* **Sequence.** It is true that there is no `\paragraph{Meaning}`. The tex
  does give an intended meaning:
  * the Seq→Bag→Set morphisms and "the morphism of the result must equal the
    front-end value" (`doc/formal/backend_ir.tex:40-55`);
  * a refinement definition, `supp α (run_M t) = ⟦s⟧`
    (`backend_ir.tex:975-982`);
  * per-constructor α-equations for only part of the grammar
    (`backend_ir.tex:137-168`).

  The code implements a **relational erasure**. The checker assigns every
  Sequence term a `Meaning ∈ {Result(r), Host(R), Lookup(b,K,m), Fold(o,m)}`
  (`languages/cq-lang-sequence/src/contract.rs:16-22`) by matching it against
  the Physical operators. Rewrites are accepted iff the *final* definition's
  Result is CQ-equivalent (`contract.rs:1781-1807`).
* **Proposed meaning.** Sequence denotes `head(⟦P⟧(E(final)))`, where `E` is
  the checker's erasure made explicit (§3.4). Three conditions are needed that
  the code does not currently check:
  1. `E(final)` is Physical's `return` result.
  2. `fold` is excluded, because it is bag-sensitive.
  3. Every `group` input carries a checked duplicate-freeness judgement. This
     is the one bag fact the realization needs.
* **Disagreements found (§3.3):**
  * `map` and `compact` in the code are not the tex's total per-position
    map/filter.
  * The tex grammar omits `union`, `group` and references, and its general
    `fold (o,e)` is really only `count`/`or`/`sum` in the code.
  * The Sequence contract does not tie the output to `return`. Probe P2 shows
    a checked program printing a different relation.
  * Rewrites may drop the output `canon`, and the printed CPU code then
    returns duplicate answers. This was executed through `mini_linq::compile!`
    with an external `decompose` pass (§6.2, E3).
  * A checked rewrite that removes a `store` makes `count()` wrong: 2 instead
    of 1. The checker still marks the pass-through `canon` unique (§6.2, E5).
  * An authored complete Sequence program can print a relation other than
    `return` (§6.2, E2). A rewrite pass cannot (E6).
  * `fold` over non-canonical streams is accepted (probe P3).
  * Sum overflow behaves differently on pull and GPU.
  * The observer payloads of Structures and Sequence omit their base
    programs.

## 1. Where Structures and Sequence sit in the default pipeline

* Default order: `plan, ix, lower, select, represent, stage, sequence, grade,
  print`. Sequence lowering is followed by `decompose = [plan_sequential]`,
  `grade = sequential` and `print = translate_pull` (`facade/mini-linq/src/lib.rs:19-26`;
  `facade/mini-linq-macros/src/lib.rs:56-58`). On the default CPU path, the
  printer consumes Sequence, not Structures.
* Structures-terminal printers exist only where a pipeline declares
  `print_input = structures` (`facade/cq-stage/src/lib.rs:738-747,803-809`).
  Users found: the own-dialect push printer and Datalog
  (`features/own-dialect/printer/src/lib.rs`, `features/datalog/facade/cq-datalog/src/lib.rs`).
* Observable boundaries: `physical, structures, represent, stage, sequence,
  decompose, grade, final_rust` (`facade/cq-stage/src/lib.rs:851-878`).
* What an observer receives is `program_tokens()` only (`facade/cq-stage/src/lib.rs:624-626`):
  * At Structures, the payload is the Structures tokens without Physical
    (`facade/cq-stage/src/realization.rs:206`).
  * At Sequence, it is the Sequence tokens without Physical or Structures
    (`realization.rs:320`).
  * The checked envelope `realization { physical {..} structures {..} sequence {..} }`
    (`realization.rs:290-297`) is not observed.
* The base programs can differ from earlier boundaries:
  * `select` applies context facts to Physical (`passes/cq-structure-selection/src/lib.rs:826-839`).
  * Catalog retention rewrites Physical modes (`languages/cq-lang-structures/src/lib.rs:1859-1956`;
    `passes/cq-sequence-plan/src/rewrites/catalog.rs:440`).
  * `represent` and `stage` add Structures entries after the `structures`
    boundary (`passes/cq-represent/src/lib.rs:1-8`; `passes/cq-staging/src/lib.rs:1-3`).

## 2. Structures

### 2.1 Constructs according to the code

Grammar: the crate doc is at `languages/cq-lang-structures/src/lib.rs:25-45`
and the AST at `lib.rs:137-148,187-192,298-408`. A program is
`Structures { providers, publications, entries }` plus `consumer` and an
`encoded` contract (`lib.rs:713-721`). It is checked against a separately
supplied Physical program (`lib.rs:723-734,757-765`). Analysis records:
`lib.rs:783-840`.

| Entry (`Structure::`) | Records | Consumed by | Effect on answers if wrong |
|---|---|---|---|
| `Built` (`r = @t as T [K]..`) | provider over a result, levels, support, items, `membership`, `filtered` payload and constants | pull lookups (`passes/cq-sequence-pull/src/lib.rs:783-810`) | Wrong rows if the filtered constants or payload are wrong. Constants are rederived by `filtered::reconstructible_constants` (`filtered.rs:140`), checked by STR-E-Filtered (`filtered.rs:150`; `ir_structures.tex:170-191`) |
| `Host` (`r host ρ = ..`) | lazily built fallback provider per reader | lookup/scan adapters | provider law only (premise) |
| `Native` | declared native host read | `contract.rs:231-255` (BE-NativeBind) | wrong reads if the key is not a declared leading prefix; checked by STR-NativeHost (`native.rs:90`; `ir_structures.tex:544-571`) |
| `Rows`, `Dedup` (`canon = rows\|[K]\|host`), `HeadDedup` | canonical reference / answer identity index | pull `canon` (`sequence-pull/src/lib.rs:961-1038`); answer head dedup (`passes/cq-physical-realization/src/lib.rs:619-627`) | Duplicate answers. PL-Distinct and BE-CanonOrdered are premises |
| `Group` | keyed accumulator table | pull `group` → Physical adapter (`sequence-pull/src/lib.rs:897-931`) | finite-map laws (premise, `ir_structures.tex:301-306`) |
| `Selection`, `KeySet`, `Read` | positional base, lineage, keyset ownership, summary | positional adapters (`sequence-pull/src/lib.rs:445-465`) | Wrong column if lineage is wrong. Lineage is rederived and checked to be total and injective (STR-E-Lineage, `positional.rs:134`; `ir_structures.tex:197-213`) |
| `JoinFilter` | conservative scan filter covered by an exact probe/semi | scan adapters | Lost rows if the filter is not covered. Coverage checked by STR-JoinFilter (`join_filter.rs:377`; `ir_structures.tex:913-985`); no-false-negative law is a premise |
| `Share`, `Stage`, `Repr` | by-need lookup, batch lookahead, carriers | printers | Meaning-neutral by design (`ir_structures.tex:892-900`); `Repr` positions carry codes (`ir_structures.tex:1137-1147`) |
| `encoded` contract, `blocks` | codecs, S1 blocks, predicate translation, consumer read packets | blocked scans (`ir_structures.tex:1030-1181`) | codec injectivity and monotonicity are premises (STR-PreservedOp, RT-Translate) |

The rewrite check requires both contracts and an exactly equal Physical AST
and tokens. It also requires the consumer and encoded obligations to be
preserved (`lib.rs:1802-1824`). Retention is the only Physical-changing
boundary, and it is limited to `pipe`→`let` of host renames with added built
indexes (`lib.rs:1859-1956`).

### 2.2 What the tex says

* Grammar and the "separately supplied Physical, neither embeds nor prints
  it" statement: `ir_structures.tex:4-43`.
* Contract STR-E-* / STR-Entries / WF-Structures: `ir_structures.tex:98-272,390-393`.
* The laws that are *not* checker predicates and remain semantic premises:
  `ir_structures.tex:286-306,324-327,738-740`.
* Meaning: "That of the embedded Physical. Each Rust type is a representation
  whose abstraction function α satisfies the cq-storage laws: α(build(I)) =
  bag(I), lookups enumerate exactly the matching items, membership is exact.
  Rust checks the trait bounds at generated uses; the laws are tested, not
  derived." (`ir_structures.tex:736-740`).
* Rewrite check: `ir_structures.tex:905-911`.

### 2.3 Disagreements (Structures)

* **S1. "Embedded" is stale.** The Meaning says "embedded Physical"
  (`ir_structures.tex:736`). The grammar says Structures neither embeds nor
  prints it (`ir_structures.tex:4-6`). The code agrees with the grammar:
  commit `e49455f8` (2026-11-07, "M4b: Structures drops its embedded
  Physical"), `lib.rs:723-734`. This is wording only; the meaning is
  unaffected.
* **S2. The tex grammar omits program parts.** It leaves out `publications`
  (`lib.rs:144`; `stats::Publications`), the program-level `consumer` and the
  `encoded` contract (`lib.rs:713-721`). The tex describes them in prose
  (`ir_structures.tex:1030-1043,1124-1135`) but not in the grammar at
  `ir_structures.tex:8-43`.
* **S3. The Meaning is relative to premises the checker leaves open.** These
  are provider/finite-map laws, codec injectivity and order, `OrderKey`,
  `ColumnSlot` markers and PL-Distinct (`ir_structures.tex:286-306,
  324-327,1006-1007`). This is not a disagreement, but a validator must list
  them as trusted parameters, exactly as the Rocq `Host` record does
  (`certify/README.md:52-71`).

### 2.4 Proposed Meaning (Structures)

$$\llbracket (P,S)\rrbracket_{\mathrm{Str}} = \llbracket P\rrbracket_{\mathrm{Phys}}
\quad\text{under } \mathcal R(S),$$

where $\mathcal R(S)$ is the set of representation premises for the providers
and codecs that `S` records. This is relational erasure by identity, and it is
valid:

* The only Physical change allowed across any Structures rewrite or retention
  is a mode change on a host rename (`lib.rs:1883-1907`).
* Physical meaning drops modes (`ir_physical.tex:346-351`).
* `certify`'s `Physical.erase` already ignores them (`certify/README.md:947-955`).

### 2.5 Facts a Structures validator needs

1. **Base identity.** The `P` that `S` annotates is erasure-equal to the
   certified Physical. Concretely, it is syntactically equal modulo host-rename
   modes and context facts. Both differences are dropped by erasure
   (`ir_physical.tex:346-351`).
2. **Semantic-bearing records, rederived independently.** All of these are
   decidable from `P` alone:
   * filtered constants and payload coverage (STR-E-Filtered);
   * existence-only membership builds (STR-Existential / STR-FullKey,
     `ir_structures.tex:370-381`);
   * lineage totality and injectivity (STR-E-Lineage);
   * canonical references (STR-Canon, `ir_structures.tex:775-783`);
   * join-filter covering spines (STR-JoinFilter);
   * native read keys (STR-NativeHost).

   A wrong record here changes answers.
3. **Premises (trusted).** `α(build I) = bag I`, exact lookup/membership,
   PL-Distinct, ConservativeMembership/ExactMembership
   (`ir_structures.tex:943-963`), IX-OrderKey (`ir_structures.tex:418-427`),
   codec injectivity/monotonicity (BE-Code, `backend_ir.tex:185-187`), and
   finite-map laws for Group accumulators.

## 3. Sequence

### 3.1 Constructs according to the code

The AST is `Term` (`languages/cq-lang-sequence/src/lib.rs:181-214`). The
program also carries `roots`, `output`, `graded`, `evidence` and
`representation` (`lib.rs:85-90,157-173`). Monoids are `Count | Or | Sum(col)`
(`lib.rs:254-259`). Guards are `Lt/Ge(Len,n) | WorkersLt | Statistic | Else`
(`lib.rs:273-282`).

The checker's meaning is the `Meaning` enum (`contract.rs:16-22`), assigned by
`Checked::term` (`contract.rs:609-1392`). The pull interpretation is the fold
in `passes/cq-sequence-pull/src/lib.rs:1368-1530`. Producers:

* `L-Sequence` default lowering: `passes/cq-sequence-lowering/src/lib.rs:32-130`,
  checked by `lib.rs:134-247`. It is a 1:1 mirror of the Physical definitions.
* Planner rewrites: `passes/cq-sequence-plan`.
* "authored": test or authored input only.

| Term | Checker: meaning and side conditions | Pull interpretation | Produced by |
|---|---|---|---|
| `rows r` | `Result(r)` if `r` is a host, `let`, retained or `Unit`, with `r` stored or a host. Otherwise `Host(R)` for a host relation (`contract.rs:659-718`) | stored value, host scan or `Rows::rows` (`pull:351-384`) | lowering (host renames, Unit) |
| `x` (Ref) | the fact of earlier definition `x` (`contract.rs:719-736`) | alias of the earlier value (`pull:386-396`) | lowering (every operand) |
| `map r t` | Walks the Physical chain from `r` back to `E(t)` through single-input operators. Rejects Union and Group in the segment. A Probe or Merge in the segment adds a nesting level. Result is `Result(r)` (`contract.rs:798-910`) | Re-evaluates each Physical operator of the segment through the realization adapters, recursively (`pull:419-527`) | lowering (every operator except Union, Group, Select and keyed ones, `lowering:78-83`) |
| `compact r t` | `r` must be a Physical Select (`contract.rs:799-803`). Over `lookup b [K] t'`: `r` is Semi/Anti, or a Probe whose `(b,K)` is in `membership`, with `E(t') ≡ left`, `b = right`, `K = keys` (`contract.rs:740-797`) | same as `map` (`pull:529-531`); polarity comes from the named operator | lowering (Select; Semi/Anti/membership Probe) |
| `lookup b [K] t` | `Lookup(b,K,E(t))`. Records the reader and capability `Membership/Ordered/Exact` and a provider obligation (`contract.rs:968-1084,1395-1586`) | per-row bucket of the recorded provider, nested one level (`pull:685-855`) | lowering |
| `flatten t` | Requires nesting. `Lookup(b,K,Result l)` becomes `Result(j)` for a Physical Probe/Merge `j` reading `b` on `K` with left ≡ `l` (`contract.rs:1085-1128`) | `flat_map` (`pull:533-543`) | lowering (Probe/Merge) |
| `union [t..]` | Flat arms that match, in order, some Physical Union's operands (≡). The result is that union (`contract.rs:611-658`) | chain of re-headed arms. A fused union ignores the arms and calls the Physical adapter (`pull:631-674,1452-1467`) | lowering |
| `group r t` | `r` must be a Physical Group with `E(t) = Result(group.input)`, and `t` must carry a proved unique key. Records the partial mode (`contract.rs:1129-1214`) | Physical group adapter over the input stream, or partial accumulation (`pull:857-931`) | lowering |
| `fold o t` | `Fold(o,E(t))`. Sum needs the column in the heading and a non-blocked operand. **No uniqueness required** (`contract.rs:1215-1269`) | `count`/`or`/`0 + …` iterator fold; the result has no row provenance (`pull:933-955`) | authored/tests only (`grep`: no producer in `passes/`, `features/`, `facade/`) |
| `canon t` | Meaning unchanged. Records `Obligation::Canon` with the Structures canonical reference. Sets `unique = heading` (`contract.rs:1270-1321`) | Builds the canonical rows provider only for a `let` result with a `rows` reference. Index/exists/pipe references pass rows through (`pull:961-1038`) | lowering (canon flag) |
| `store [capacity n] t` | Meaning unchanged; marks it materialized (`contract.rs:1322-1346`) | collects only nested non-Physical stores (`pull:1040-1055`) | lowering (non-pipe modes) |
| `tile n [items m] t` | adds a partition level; meaning unchanged (`contract.rs:950-967`) | chunks of `n` (`pull:545-560`) | planner |
| `partition_k[K](P) x` | `x` must name a stored definition, `K` ⊆ heading; meaning unchanged (`contract.rs:912-949`) | `route_index` into `P` vectors (`pull:562-598`) | planner |
| `choose [g ⇒ t]*` | Guards exhaustive and arms of the same meaning (`same_meaning`, CQ ≡) (`contract.rs:1347-1390,1676-1719`) | Else arm, or first-match runtime guards (`pull:675-683,1468-1530`) | planner |
| output | Final definition must be a `store` iff `output` is given. `bounded` needs a capacity (`contract.rs:423-452`) | `finish`: head projection of the final value's result (`pull:1157-1180`) | lowering adds `__sequence_output = store [canon] returned` (`lowering:100-114`) |

Support equality (`same_meaning` / `same_result`, `contract.rs:506-517`;
`lookup_semantics.rs:1-3,52-135`) works as follows. Probe, Merge and Semi are
conjunctive queries; a Union records its operands; a full-heading Project is
an alias; every other operator is an opaque named atom. The equivalence is
mutual CQ containment, which is sound for sets.

### 3.2 What the tex says

* **Annotation over `(P,S,Q)`.** "names no data structure, no algorithm and
  no machine" (`backend_ir.tex:1-14`).
* **Why one level.** Positions and sizes change the objects. Placement is a
  grading that changes no value (`backend_ir.tex:16-29,420-423`).
* **Objects.** `Seq →α Bag →supp Set` monad morphisms. Sequence computes in
  Seq and "the morphism of the result must equal the front-end value"
  (`backend_ir.tex:40-55`). Codes are refined by codecs, with α decoding per
  column (`backend_ir.tex:57-65`).
* **Grammar.** `rows, map f, flatten, compact p, tile n, partition_k,
  lookup b [K], fold (o,e), canon, store, choose` (`backend_ir.tex:71-83`).
* **Laws.**
  * BE-Alpha: `α(map f t)=Bag(f)(α t)`, `α(flatten t)=α t`,
    `α(tile t)=α t`, `α(compact p t)=α t|_p`, `α(store t)=α t`.
  * BE-Bind (probe = supp α flatten (map lookup)).
  * BE-Canon / BE-CanonSort / BE-CanonOrdered and BE-Choose: `backend_ir.tex:137-191`.
  * BE-KeyPart*: `backend_ir.tex:255-361`.
  * RA-Group / BE-Group / BE-GroupKey: `backend_ir.tex:2095-2159`.
* **Refinement.** "`supp α(run_M t) = ⟦s⟧` whenever ⟦s⟧≠⊥", per construct
  via BE-Alpha, storage laws, BE-Partition and BE-Collective
  (`backend_ir.tex:975-991`).
* **T-Pull.** `backend_ir.tex:993-1031`.
* **L-Sequence.** `return ↦ store with output count` (`backend_ir.tex:1035-1045`).
* **BE-PhysicalPreserved and final-support equality.** `backend_ir.tex:918-925`.
* **Conformance testing.** The harness compares multisets unless the output
  has a global canonical boundary, in which case it compares sets
  (`features/sequence-conformance/src/lib.rs:58-145`;
  `testkit/cq-testkit/src/conformance.rs:11-36`). So the *tested* meaning is
  bag-level whenever no canon boundary exists.

### 3.3 Disagreements and findings (Sequence)

* **Q1. `map` is not a per-position map.**
  * The code's `map r t` evaluates a whole chain of Physical operators from
    `E(t)` to `r`. That chain may include Select, Guard, Point/Range, Semi/Anti
    (filtering), `for`-binds and Probe/Merge (expanding)
    (`contract.rs:811-882,901-909`; `pull:466-526`).
  * Lowering also uses `map` for Guard, Point and Range (`lowering:75-83`).
  * BE-Alpha's `α(map f t)=Bag(f)(α t)` and the grammar comment "per-position
    total map" (`backend_ir.tex:73,139`) hold only for single-operator,
    non-filtering segments.
  * Probe P4 (§6): `out = store canon map p rows l`, a segment containing a
    probe, is accepted. So is the rewrite from the lowered program to it.
  * The conformance row marks BE-Alpha "exact, structural"
    (`doc/formal/conformance/sequence.md:51`). That is inaccurate for `map`.
* **Q2. `compact` is not a predicate filter.** It must name a Physical Select
  or a membership operator (`contract.rs:740-803`). The tex `compact p t` has
  an arbitrary total predicate `p` (`backend_ir.tex:75,141`). Membership
  polarity is specified only for the GPU (`backend_ir.tex:1616-1623`).
* **Q3. Grammar omissions in the tex.**
  * `union` (`lib.rs:213`) is used by L-Sequence (`backend_ir.tex:1040`) but
    is absent from the grammar.
  * `group r t` (`lib.rs:205`) is absent. The tex uses `segfold` in prose
    (`backend_ir.tex:2121-2136`).
  * References (`lib.rs:212`), `store capacity n`, `tile n items m`,
    `roots spread` and `output` (`lib.rs:12-21`) are partly covered only by
    EXT rules (`backend_ir.tex:1068-1078`).
  * The tex's general `fold (o,e)` is `Count | Or | Sum(col)` in the code
    (`lib.rs:254-259`).
* **Q4. The output is not tied to `return`.**
  * The Sequence contract checks only that the last definition is a store
    when `output` is present (`contract.rs:423-452`). No code in
    `cq-lang-sequence` compares the final meaning with
    `physical.program.returned` (grep: the only `returned` uses are
    `blocks.rs`, `grading.rs:215` and `resources.rs:210`).
  * Pull's `finish` projects the head over *whatever* result the last value
    carries (`pull:1157-1180`).
  * Probe P2: `r = store rows r; out = store r;` over a Physical program
    returning `p = canon project (L ⋈ R) keep {b}` is accepted by
    `contract::check`. Pull prints `R`'s rows projected to `(b,)` (§6).
  * In the default pipeline, the L-Sequence check (`lowering:240-245`) plus
    final-meaning preservation by every rewrite (`contract.rs:1781-1807`)
    keeps the output correct. An external `decompose` pass that retargets the
    output is rejected with `BE-Choose: rewrite changes final support` (§6.2,
    E6). For a *complete Sequence program as input*
    (`facade/mini-linq/src/lib.rs:34-41`) nothing does. Executed: E2 in §6.2
    returns `[5, 5, 6, 7]` where the query answer is `[5, 6]`.
* **Q5. Rewrite equality is support-only, so the answer `canon` is
  unprotected.**
  * Canon does not change `Meaning` (`contract.rs:1270-1321`), and the rewrite
    check compares final meanings (`contract.rs:1781-1807`).
  * Probe P1: removing the `canon` from `p = store canon map p j`, where `p` is
    `let canon project … keep {b}` and is returned, passes
    `check_rewrite`. Pull then emits no `dedup::Sort` (§6).
  * Executed (§6.2), on the same query `answer(b) :- L(a), R(a,b)`. E1 is the
    authored stack without `canon`, which returns `[5, 5, 6]`. E3 is plain CQ
    input with an external checked `decompose` pass that drops `canon`, which
    also returns `[5, 5, 6]`. The default returns `[5, 6]`.
  * This follows BE-Choose's "equal support" (`backend_ir.tex:189-191`) and
    BE-PhysicalPreserved (`backend_ir.tex:921-924`). It conflicts with
    PH-HeadDedup / return canon placement as an answer obligation
    (`ir_physical.tex:141-143`) and with the harness's multiset comparison
    when no canon exists.
* **Q6. `fold` is bag-sensitive and unconstrained.**
  * `fold count` and `fold sum` do not require a unique input
    (`contract.rs:1215-1269`). Probe P3: `fold count map p flatten lookup r
    [a] rows l` (no canon) is accepted.
  * Its value depends on multiplicity, so it is *not* a function of the
    erased relation. `Meaning::Fold` has no Physical counterpart.
  * The tex states BE-Partition on bags (`backend_ir.tex:159-161,219-221`).
  * No compiler pass produces `fold` (grep over `passes/`, `features/`,
    `facade/`: constructors only in tests and `experiments/gpu`).
* **Q7. Sum overflow differs per target.**
  * Pull folds with Rust `+` starting at `0` (`pull:938-946`). The workspace
    sets no `overflow-checks` (grep over every `Cargo.toml`), so release
    builds wrap.
  * The GPU uses checked additions with a sticky failure flag
    (`backend_ir.tex:1567-1569,1824-1827,2038-2040`).
  * Certify's concrete host models exact Z and excludes overflow by totality
    (`certify/README.md:130-132`).
* **Q8. `canon` in pull is not always a dedup.**
  * Pull deduplicates only `Rows(provider)` on `let` results. `Index`/`exists`
    references pass the stream through (`pull:997-1017`). The tex BE-Canon
    says `α(canon t)=ι(supp α t)` unconditionally (`backend_ir.tex:166-168`).
  * This is sound for set meaning *if* every reader of such a result is
    existence-only. STR-Canon requires that for `[K]` references
    (`ir_structures.tex:777-779`).
  * However, the checker sets `unique = heading` after any `canon`
    (`contract.rs:1316-1318`), and `group` trusts `unique`
    (`contract.rs:1183-1189`). The dedup actually happens only where the
    result is published by a `store` (exists/rows record build). A `canon`
    without a `store` on an `exists` result passes duplicates into the group.
  * Executed (§6.2), on the query `answer(count()) :- R(_)` with `R = {7, 8}`;
    the correct answer is 1. E4 is the authored stack `s = canon map s r`
    with no store, which returns 2. E5 is plain CQ input with an external
    checked `decompose` pass that removes the inner stores of the default
    lowering, which also returns 2. **This is a wrong aggregate value, not
    only duplicates.** A validator must require the publication (or an
    executed dedup) before trusting `canon`'s uniqueness for `group` or
    `fold`.
* **Q9. DIA-Zero is violated inside core Sequence.**
  * `Machine.gpu`, `Dispatch.gpu`, `Analysis.gpu_bindings`,
    `gpu_publications`, `factor_roots` and the `gpu` module (`lib.rs:36,298-313,463-477,558-574`;
    `gpu.rs`, `gpu/*.rs`) belong to GPU CQ.
  * The `HeadCursor` / `request_factor_roots` / `request_frontier` Datalog-hole
    protocols belong to GPU Datalog.
  * `task_execution` (`task_execution.rs:1-34`) is consumed by Tasks.
  * Already recorded as failing in `doc/formal/conformance/separation.md:31-33`
    against `doc/formal/composition.tex:332-336`.
* **Q10. Observation gap.** See §1: Sequence and Structures payloads omit
  their bases, and the bases can differ from the `physical` boundary payload.

### 3.4 Proposed Meaning (Sequence)

**Layer 1: relational erasure (proposed as *the* Meaning).** Make the
checker's `Meaning` a total partial function `E : Term ⇀ Name`, relative to
`(P,S)`. `≡` is support equality of Physical results.

```
E(rows r)            = r                (r host/let/retained/Unit; or host relation R)
E(x)                 = E(def x)
E(map r t)           = r                if the Physical chain r ← … ← s has single-input
                                        operators, no Union/Group, and s ≡ E(t)
E(compact r t)       = r                if op(r) = Select with input ≡ E(t)
E(compact r (lookup b K t))
                     = r                if op(r) ∈ {Semi, Anti} or (op(r) = Probe ∧ (b,K) membership),
                                        right(r) = b, keys(r) = K, left(r) ≡ E(t)
E(flatten (lookup b K t))
                     = j                for a Physical Probe/Merge j with right b, keys K, left ≡ E(t)
E(union [t1..tn])    = u                op(u) = Union(o1..on) with E(ti) ≡ oi
E(group r t)         = r                op(r) = Group with input = E(t)
E(canon t) = E(store t) = E(tile t) = E(partition_k t) = E(t)
E(choose [gi ⇒ ti])  = E(t1)            if E(ti) ≡ E(t1) for all i
E(lookup …) unflattened, E(fold …)      undefined (not a relation)
```

Then the meaning is:

$$\llbracket (P,S,Q)\rrbracket_{\mathrm{Seq}} =
\mathrm{head}_P\big(\llbracket P\rrbracket_{\mathrm{Phys}}(E(\mathit{final}_Q))\big)
\quad\text{provided } E(\mathit{final}_Q) \equiv \mathit{returned}(P).$$

Why erasure is valid:

* **Erasure is what the code certifies.** Every term is accepted only with
  `E` defined as above (§3.1), and rewrites preserve exactly
  `E(final)` up to ≡ (`contract.rs:1781-1807`).
* **The lowering is the identity on names.** L-Sequence maps each Physical
  definition `d` to a Sequence definition `d` with `E(d) = d`
  (`lowering:38-99`). So for the lowered program the proposition reduces to
  Physical's meaning, which certify already proves
  (`PhysicalTokens.validate_physical_tokens_sound`).
* **Everything else is erasure-transparent.** Tiles, partitions, stores,
  grades, outputs, evidence and representation leave `E` unchanged. That
  matches `backend_ir.tex:420-423` ("changes no value") and
  `backend_ir.tex:1136-1139` (PL-Evidence).
* **Choose is safe under set semantics.** Choose arms are CQ-equivalent with
  opaque atoms named by result, which is sound under set semantics.

What erasure does *not* cover (execution obligations, as Physical's own
erasure leaves modes and choices to later stages, `certify/README.md:1123-1126`):

* that pull realizes each constructor with the support its `E` names
  (T-Pull and the provider laws);
* `canon` placement;
* `fold`.

**Layer 2: one bag fact, required for `group`.**
* RA-Group folds over `δ(π_V⟦B⟧)` (`backend_ir.tex:2108-2111`). Pull folds
  the *stream* (`pull:897-931`). The two agree only if the stream is
  duplicate-free.
* The code proves this with `unique` facts:
  * IO inputs are sets (PH-UniqueInput, `ir_physical.tex:334-342`);
  * keys transfer through operators (`physical::inherited_key`,
    `languages/cq-lang-physical/src/lib.rs:1508`);
  * lookups combine keys (`contract.rs:1063-1077`);
  * `canon` gives the full heading (`contract.rs:1316-1318`).
* Proposal: define a judgement `Uniq(t, K)` with those rules. Prove it sound
  against a *minimal* bag reading of pull streams: each constructor's
  multiplicity is the product or sum of its inputs, `canon` (with a rows
  reference) gives multiplicity 1, and IO inputs have multiplicity 1.
* Require `Uniq` at every `group`.
* This is the smallest bag semantics that makes aggregates end-to-end. It
  does not need a full bag meaning for Physical, which nobody has written:
  Physical's meaning is set erasure (`ir_physical.tex:346`).

**Direct (Seq) semantics: not proposed now.** A full Seq denotation would
cover order and positions (tiles, partitions, output protocols, GPU
reservations). The tex gives the needed equations only as α-laws, and the
meaning claim (`backend_ir.tex:975-982`) is `supp∘α`. Positions are
"recorded", not meaningful (`backend_ir.tex:2206`). A direct semantics is
needed only if decision D2 or D1 below chooses to certify `fold` or duplicate
freedom.

### 3.5 Facts a Sequence validator needs

1. Bases `(P,S)` equal to the certified Physical, as in §2.5.1. This needs the
   envelope (D4).
2. `E` defined for every definition, with the side conditions in §3.4. The
   validator recomputes them; it does not trust `Analysis.results`.
3. `E(final) ≡ returned(P)`. **Not checked by the Rust contract** (Q4).
4. `≡` decided by the existing verified mutual-containment machinery
   (`certify/README.md:154-262`, `Validate.v`), with operators other than
   Probe, Merge, Semi, Union and full Project as opaque atoms, mirroring
   `lookup_semantics.rs:52-96`.
5. For each `compact` over a membership Probe: STR-FullKey's premise,
   `K = heading(right)` (`ir_structures.tex:374-381`). With that premise the
   natural join equals the semijoin.
6. `Uniq` at every `group` input (Layer 2). `fold` is rejected.
7. Choose: exhaustiveness is not needed for set meaning, as long as every arm
   has the same `E`.
8. Ignored for meaning: `graded`, `roots`, `output`, `evidence`,
   `representation`, tile/item sizes, partition counts and all `Analysis`
   execution records. They must still be *checked* by the Rust contract,
   because a printer consumes them.
9. Trusted: Structures premises (§2.5.3), the T-Pull translation, and the
   printers' realization adapters (`cq-physical-realization`) that `map` and
   `group` call.

## 4. Target-specific parts and owning dialect (DIA-Zero)

Core may name no dialect (`doc/formal/composition.tex:332-336`;
`doc/formal/rules.tsv:549`). The proposed meaning in §2.4 and §3.4 is
target-free: it reads only `Term`, `(P,S)` and the head.

| Part | Where now | Target | Owning dialect (proposed) | In meaning? |
|---|---|---|---|---|
| `Term` constructors, contract `term`/`provider`, `lookup_semantics`, L-Sequence | core `cq-lang-sequence`, `cq-sequence-lowering` | none | core | yes |
| Grading (BE-Scope … BE-Abort), `Machine`/`LevelNode`, dispatch derivation | `grading.rs`, `lib.rs:296-328,461-477` | parameterized by the machine | core (machine is data) | no |
| `Machine.gpu`, `Dispatch.gpu`, `gpu.rs`, `gpu/{bindings,publication,realization}.rs`, GPU-* rules (`backend_ir.tex:1377-2093,2161-2175`) | core crate | GPU | GPU CQ (`experiments/gpu/sequence`) | no |
| `HeadCursor`, `request_factor_roots`, `request_frontier`, `factor_roots`, arena `reserve_previous` | `gpu.rs:705-751`, `lib.rs:449-450,571-574` | GPU | GPU Datalog | no (`reserve_previous` ≡ count, GPU-ReservePrevious) |
| `task_execution` (BE-TaskProducer, BE-CarrierPublication), worker guards | `task_execution.rs`, `lib.rs:276-277` | Tasks | `features/sequence-tasks` | no (Choose arms are erasure-equal) |
| `representation.blocks`, BE-Blocks; Structures `encoded`/`blocks` | `blocks.rs`; `cq-lang-structures/src/encoded.rs`, `blocks.rs` | CPU blocked scans | core today (`backend_ir.tex:1301-1376`); question D9 | no, but codec premises yes |
| Structures native ABI (`range`, `radix_relation`, `columns`, `radix`), `RadixAdvice`, `DeviceRadixRun` laws | `cq-lang-structures/src/provider.rs:170-190`; `ir_structures.tex:677-734` | GPU | GPU CQ | no (premises only) |
| Fold `Sum` overflow behavior | pull `+` vs GPU checked add | both | per target | must be fixed by D8 |

## 5. Decisions required from the user

* **D1. Is duplicate-freeness of the returned answer part of the certified
  claim?** If yes, the validator must check the return canon or head dedup at
  the final definition. Today a checked rewrite can drop it (Q5, probe P1).
  If no, certified equality is set equality, as for Physical.
* **D2. `fold`: exclude or give it a semantics?** Excluding it means
  rejecting it in the certified fragment; no compiler pass produces it (Q6).
  Giving it a semantics requires a bag meaning, which does not exist for
  Physical. Recommended: exclude.
* **D3. Who enforces `E(final) ≡ returned`, the return canon, and executed
  uniqueness before `group`?** Options: add these to the Rust Sequence
  contract (owner of `languages/cq-lang-sequence`), or enforce them only in
  certify. The contract alone admits wrong answers:
  * through authored complete-Sequence input (E1, E2, E4);
  * through a checked external `decompose` pass on plain CQ (E3: duplicate
    answers; E5: `count()` = 2 instead of 1). See §6.2.

  Because E5 changes a value, I recommend fixing it in the Rust contract,
  not only in certify. The fix is to derive `unique` after `canon` only when
  the dedup actually executes, i.e. a stored or rows-record canon.

  **Status (resolved in the Rust contract):** the fix adds BE-CanonUnique,
  BE-CanonPublished and BE-Output (`backend_ir.tex`, `rules.tsv`). The
  regression tests are `languages/cq-lang-sequence/tests/answer_boundary.rs`;
  the E1–E5 shapes are rejected there. Under `consumer canonical`
  (CTX-Consumer), duplicate-freeness is the consumer's obligation, but the
  output must still be the returned result.
* **D4. Observation.** Should the facade emit the `realization { physical
  structures sequence }` envelope at Structures and Sequence boundaries
  (`facade/cq-stage/src/lib.rs:624-626`)? The facade is outside the
  certify/xtask ownership. The alternative is to reconstruct bases from the
  `physical` and `stage` payloads, which is valid only when `select` records
  no facts and no retention ran.
* **D5. Which Sequence boundary to certify.** The options are `sequence`
  (L-Sequence output, a 1:1 mirror) and `grade` (after the planner; what
  `translate_pull` consumes). Recommended: `grade`.
* **D6. `map`/`compact` versus BE-Alpha.** Should the tex adopt the code
  (a segment of Physical operators, erased to its last result) or should the
  code restrict `map` to one non-filtering operator? Either way, the
  BE-Alpha conformance row must change.
* **D7. Trusted representation premises.** Accept provider, codec, OrderKey,
  PL-Distinct and finite-map laws as Rocq parameters (like `Host`)? And should
  code-domain or encoded values (BE-Code) enter the fragment now or later?
* **D8. Overflow meaning for sums and counts.** Choose between: totality
  premise (overflow is ⊥, current certify), wrapping (pull release), or
  checked failure (GPU). Q7.
* **D9. Dialect placement before certification.** Should the GPU, Tasks and
  Datalog records leave `cq-lang-sequence` (and the native ABI leave
  Structures) first, or should certification proceed on the core `Term`
  meaning while declaring those records outside meaning? Also: is the CPU
  `blocks` contract core or a CPU dialect?
* **D10. Tex fixes.** Who owns `ir_structures.tex` and `backend_ir.tex`
  edits? The needed fixes are S1, S2, Q2 and Q3; they are wording and grammar
  only.

## 6. Evidence log (probes)

Scratch crate `/tmp/seqprobe` (outside the repository). It has path
dependencies on `languages/cq-lang-sequence` and `passes/cq-sequence-pull`,
and uses the worktree's `Cargo.lock` and `rust-toolchain.toml` (1.97.1). Run:

`CARGO_TARGET_DIR=/data/tmp-targets/sequence-meaning CARGO_BUILD_JOBS=4 taskset -c 1,3,…,23 cargo run --offline -q`

Fixture (Physical + Structures):

```
physical { relation L(a:i32); relation R(a:i32,b:i32);
  l = pipe rename L {a -> a}; r = let rename R {a -> a,b -> b};
  j = pipe probe first [a] l,r; p = let canon project j keep {b};
  return p as answer(b); }
structures { … l host scan; r host scan; r = @provider as Provider [a];
  p rows = @sort as ::cq_storage::dedup::Sort; p canon = rows; }
```

Observed output:

| Probe | Sequence | Result |
|---|---|---|
| P0 | `l = rows l; r = store rows r; j = flatten lookup r [a] l; p = store canon map p j; __out = store p;` (lowered shape) | `contract::check` Ok |
| P1 | P0 vs the same with `p = store map p j` | both checks Ok. `check_rewrite(P0 → no canon)` **Ok**. Pull output contains `dedup :: Sort`: with canon **true**, without **false** |
| P2 | `r = store rows r; out = store r;` (returned is `p`) | `check` **Ok**, `results = {out: r, r: r}`. Pull ends in `Iterator::map(<scan of R>, move \|(_, b,)\| (b,))`: R's rows projected to the head |
| P3 | `n = fold count map p flatten lookup r [a] rows l;` (no canon) | `check` **Ok** (also Ok with `canon`) |
| P4 | `out = store canon map p rows l;` (map segment p←j←l contains the probe) | `check` Ok, `results = {out: p}`. `check_rewrite(P0 → P4)` **Ok** |

### 6.2 Executed: printed CPU code run through `mini_linq::compile!`

Two scratch crates sit outside the repository:

* `/tmp/seqrun` is a binary crate with path dependencies on
  `facade/mini-linq` and `runtime/cq-storage`, plus the worktree's
  `Cargo.lock` and `rust-toolchain.toml`.
* `/tmp/droppass` is a proc-macro crate with path dependencies on
  `facade/cq-stage` and `languages/cq-lang-{physical,structures,sequence}`.
  It defines three ordinary external Sequence passes through
  `cq_stage::Sequence::rewrite`:
  * `drop_canon` removes every `canon`;
  * `drop_inner_stores` removes `store` from every non-final definition;
  * `retarget_output` makes the final store read the first definition.

  The facade checks every rewrite pass with `Language::check_rewrite`
  (`facade/cq-stage/src/lib.rs:493-498`, `realization.rs:310-317`), so the
  passes are not trusted.

Every run used:

`CARGO_TARGET_DIR=/data/tmp-targets/sequence-meaning CARGO_BUILD_JOBS=4 taskset -c 1,3,5,7,9,11,13,15,17,19,21,23 cargo run --offline -q --bin <bin>`

The answers are produced by the printed CPU iterator (`translate_pull`),
sorted. The `src/bin` names below are relative to `/tmp/seqrun`.

**Query 1:** `answer(b) :- L(a), R(a,b)` with `L = {(1), (2)}` and
`R = {(1,5), (2,5), (2,6), (3,7)}`. The correct answer is `{5, 6}`.

For the authored-stack rows, the stack is the default compile's graded stack.
It was captured with `pipeline { print = capture_plan; }`, where
`capture_plan` stringifies the `realization { physical … structures …
sequence … }` envelope. It was then given back to `compile! { pipeline {}
physical {…} structures {…} sequence {…} }` with only the Sequence body
edited (`src/main.rs`).

| Id | Entry | Sequence body / pipeline | Printed answer |
|---|---|---|---|
| E0 | authored stack, unchanged | `r0 = rows r0; r1 = rows r1; r2 = flatten lookup r1 [a] r0; r3 = canon map r3 r2; __sequence_output = store r3;` | `[5, 6]` |
| E1 | authored stack | same as E0 but `r3 = map r3 r2` (no `canon`) | **`[5, 5, 6]`** |
| E2 | authored stack | `r1 = rows r1; __sequence_output = store r1;` (returned is `r3`) | **`[5, 5, 6, 7]`** |
| E3 | CQ input, `pipeline { decompose = [droppass::drop_canon, mini_linq::passes::plan_sequential]; }` (`src/bin/passes.rs`) | compiler lowering, then the external pass | **`[5, 5, 6]`** |
| — | CQ input, default `pipeline {}` and `mini_linq::mini_linq!` | — | `[5, 6]` |
| E6 | CQ input, `decompose = [droppass::retarget_output, …]` (`src/bin/retarget.rs`) | final store reads `r0` | rejected at compile time: `error: BE-Choose: rewrite changes final support rather than a construction view` |

**Query 2:** `relation answer(n:usize); answer(count()) :- R(_)` with
`R = {(7), (8)}`. The correct answer is `{(1)}`. The default lowering is
`r0 = rows r0; r1 = store canon map r1 r0; r2 = group r2 r1;
__sequence_output = store r2`, where `r1 = exists canon project r0 keep {}`
and `r1 rows = @exists as ::cq_storage::Exists`. The graded stack after E5
was captured as `r0 = rows r0; r1 = canon map r1 r0; r2 = group r2 r1;
__sequence_output = store r2; output count;` (`src/bin/passes2.rs`).

| Id | Entry | Sequence body / pipeline | Printed answer |
|---|---|---|---|
| — | `select!` from authored Physical, default passes (`src/bin/exists.rs`) | lowered (with `store`) | `[1]` |
| E4a | authored stack (`src/bin/exists2.rs`) | `r = rows r; s = store canon map s r; g = group g s; __sequence_output = store g;` | `[1]` |
| E4 | authored stack | `r = rows r; s = canon map s r; g = group g s; __sequence_output = store g;` | **`[2]`** |
| E5 | CQ input, `pipeline { decompose = [droppass::drop_inner_stores, mini_linq::passes::plan_sequential]; }` | compiler lowering, then the external pass | **`[(2,)]`** |
| — | CQ input, default `pipeline {}` | — | `[(1,)]` |

All of E1–E5 passed every facade check: the language contracts,
`check_rewrite` and `sequential` grading. They compiled, and they printed
the answers shown.

**Reachability.**

* **E3 and E5:** an ordinary `compile!` on plain CQ text. The only addition
  is an external Sequence rewrite pass in `decompose`. These are
  user-reachable miscompiles: the trusted part is the facade check, and it
  accepts them.
* **E1, E2 and E4:** authored complete-IR input, a documented `compile!`
  entry (`facade/mini-linq/src/lib.rs:34-41`).
* **E6:** the output retarget is *not* reachable through a rewrite; the
  rewrite check rejects it.
* **Built-in passes:** none of the built-in advice entry points in
  `passes/cq-sequence-plan/src/rewrites/mod.rs` (`store`, `tile`, `choose`,
  `output`, `roots`, …) removes a `canon` or a `store`. `choose` needs two
  earlier definitions of equal meaning (`mod.rs:208-223`), and the default
  lowering contains no canon-free twin of a canon definition. I found no
  built-in-only reproduction; this is a search of the visible entry points,
  not a proof.

## 7. Design history consulted

* `3b4bde6a` (2026-10-21): Sequence level introduced (grammar, contract,
  grading).
* `37f7fc9a`: L-Sequence, EXT-Seq*, T-Pull.
* `358012d9` (2026-10-22): default pipeline cut over to Sequence → sequential
  → `translate_pull`.
* `9cbddcac`: conformance harness with a "supp∘α comparator". It is now
  set-or-multiset (`features/sequence-conformance/src/lib.rs:88-145`).
* `e49455f8` (2026-11-07): Structures dropped its embedded Physical (cause of
  S1).
* `/data/design-notes/round10/{BOARD,NEXT,PLAN,SYNTHESIS}.md` concern GPU
  performance, Datalog holes and correctness gates. They contain no Sequence
  or Structures meaning statement. Relevant correctness items: R10Correct's
  host-only grading unification (`BOARD.md:24`), the u32 output cursor limit
  as an explicit error rather than truncation (`NEXT.md:39`), and the 11-30
  root-constant ruling (`BOARD.md:600`). They support BE-Abort / no-truncation
  as intended meaning and are execution obligations, not part of `E`.
* `doc/formal/conformance/sequence.md` (BE-Alpha row :51 is inaccurate per
  Q1) and `separation.md:31-33` (Q9).
