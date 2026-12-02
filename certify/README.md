# certify — Rocq semantics, extracted interpreters and the verified RA′ validator

This is Phase 1 of the trust path. It adds Rocq denotations for CQ_NF and RA′,
executable interpreters proved equal to those denotations, an OCaml `certify`
tool extracted from them, and a differential test against the testkit's Rust
oracles. Phase 2 adds the first verified validator: `certify ra-validate CQ_FILE
RA_FILE` accepts an RA′ plan only when it is a Rocq theorem that the plan
has the answers of the CQ_NF program (section "Phase 2" below).

```
certify/check.sh            # dune build + no Admitted/Axiom + every Print Assumptions closed
certify/diff.sh [SEEDS]     # export corpus + SEEDS fuzz cases (default 1000), run certify, compare
certify/validate.sh [SEEDS] # export every planner's RA′ (default 20 seeds), run ra-validate, report
cargo xtask certify --all [--planner PATH(ARGS)]...  # real compiles of the workload catalog
```

Toolchain: opam switch `mini-linq` (Rocq 9.0.0, dune 3.20, OCaml 5.3, zarith).
The scripts call `opam exec --switch=mini-linq`.

## Layout

| Path | Content |
|---|---|
| `theories/Premises.v` | `Host` record: the host premises as parameters, plus the premise predicates |
| `theories/Rows.v` | rows (valuations), the option monad, list combinators with specification lemmas |
| `theories/Relational.v` | shared `Term`, `Comparison`, `Constraint` (`where`), `Equality`, captures, output |
| `theories/CQ.v` | CQ_NF syntax, written-order denotation, interpreter, `answers_sound` |
| `theories/RA.v` | RA′ syntax, DAG denotation, interpreter, `answers_sound` |
| `theories/RustFragment.v` | the concrete host: int/bool values, a small Rust fragment, its premise proofs |
| `theories/Certify.v` | the instances `cq_answers` and `ra_answers` and their soundness theorems |
| `theories/NF.v` | normal forms: unions of conjunctive views with opaque Rust and negation; join/semijoin lemmas |
| `theories/Symbolic.v` | `sym_plan`: RA′ to normal form, `sym_plan_sound` |
| `theories/Written.v` | W = `written`: CQ_NF to written-order RA′, `written_sound` |
| `theories/Validate.v` | `validate` / `validate_reason` (normalisation, checked homomorphisms, mutual containment), `validate_sound` |
| `theories/Concrete.v` | payload equality and `ra_validate` for the concrete host, `ra_validate_sound` |
| `parser/Lexer.v` | lexer of observer token text (a `stringify!` payload) into tokens, in Rocq |
| `parser/Grammar.vy` | Menhir grammar (Rocq back end) of the `relational_plan` and `cq` token text; the generated parser is checked by MenhirLib |
| `parser/Raw.v` | the raw syntax the grammar builds, and its reading into RA′ (`lower_plan`) and the surface CQ (`lower_query`) |
| `parser/Text.v` | `read_ra` / `read_cq`, `ra_meaning` / `cq_meaning`, `read_*_sound`, `*_meaning_unique`, `ra_validate_text_sound` |
| `parser/Tokens.v` | `validate_tokens` (both payload texts → verdict), `validate_tokens_sound` |
| `extracted/Extract.v` | OCaml extraction of `cq_answers`, `ra_answers`, `ra_validate`, the diagnostic `debug_nfs` and the token-text readers and validators |
| `bin/` | `certify eval-cq FILE`, `certify eval-ra FILE`, `certify ra-validate CQ_FILE RA_FILE`, `certify nf CQ_FILE RA_FILE` (diagnostic: prints the two normal forms the validator compares), `certify ra-validate-tokens CQ_TOKENS RA_TOKENS`, `certify ra-validate-text CQ_FILE RA_TOKENS`, and the diagnostics `certify ra-text-check RA_TOKENS RA_FILE` and `certify read-text (cq\|ra) TOKENS`; S-expression reader (untrusted) |
| `check/Check.v` | `Print Assumptions` for every main definition and theorem |
| `FORMAT.md` | the input format and the encoder's Rust-to-fragment mapping |
| `../testkit/cq-testkit/src/certify.rs` | `cq_testkit::certify`: the one CQ_NF / RA′ → S-expression encoder, used by both exporters and `cargo xtask certify` |
| `../testkit/cq-testkit/examples/export_sexp.rs` | corpus exporter with oracle answers |
| `../features/planners/examples/certify_export.rs` | exporter of every planner's RA′ with the Rust `check` verdict (validate.sh) |
| `validate.sh` | runs the validator over the planner exports and reports |
| `../features/workloads/xtask/src/certify.rs` | `cargo xtask certify`: verdicts for the real compiles of the workload catalog (section "Real compiles") |

## What is modelled

**Values and premises** (`Premises.v`). Every definition and theorem is generic
over `Host V Rust`. There are no global axioms. The record fields and premise
predicates map to `doc/formal/denotation.tex` as follows:

| Rocq | Premise |
|---|---|
| `v_eqb`, `v_eqb_spec` | Leibniz admissibility, denotation.tex:96-98 |
| `v_leb` + `refl`/`trans`/`antisym`/`total` | Order, denotation.tex:99-100; ORD-Admissible, ir_cq.tex:137-138 |
| `rust_value`, `rust_test`, `rust_iter` | opaque `let` / `if` and closed operands / `for`, as functions of the lexical environment |
| `TotalValue`, `TotalTest` (predicates) | Total functional Rust, denotation.tex:101-104 |
| `TotalIter` (predicate; finiteness is structural, an iterator is a `list`) | Finite pure generators, denotation.tex:105-107 |
| `FreeVariablePreservation` (predicate) | Free-variable preservation, denotation.tex:108-111 |

Evaluation returns `option`. `None` means the input is outside the premises:
a panic, an ill-typed value or an unbound name. The meaning itself has no
bottom: T X = Set_fin X (denotation.tex:37). When the interpreter meets `None`
it reports "no answer" (exit 3) instead of an answer.

**CQ_NF** (`CQ.v`). The items mirror `cq::BodyItem` in normal form:

* `Positive` atoms, whose arguments are variables or literals;
* `Negation` atoms, whose arguments are variables, literals, closed operands
  or `_`;
* `Identity` for the normalisation `Equality`;
* `Where` for an explicit `Constraint`;
* `Filter` (`if`), `Let`, `For`;
* `Block` for `|` union and `else` fallback.

A query also carries its head and its `Let`/`Guard` captures.

The denotation follows ir_cq.tex:253-256 and denotation.tex:36-79, 141-162.
A set is a predicate on rows, and a clause is a Kleisli arrow. The body is
composed in written order from the unit row. An atom is
δ_m(π σ_C I(R)) ⋈ {ρ}. Negation follows guards.tex:87-96. Union and fallback
blocks project each branch to the incoming names plus I, the names bound in
every branch. Fallback takes the first nonempty branch. Captures are evaluated
once on the host from `params`. A false `if` capture empties the answer.

**RA′** (`RA.v`). The syntax mirrors `ra::Operator`: `Unit`, `Rename` (mapping
and constants), `NaturalJoin`, `Semijoin`, `Project`, `Select` (Theta: equalities
and constraints), `Guard`, `Bind` (scalar or `for`), `Union` (with its block
origin), `Anti`, and the plan's declarations, captures, definitions and output.

The denotation follows ir_ra.tex:166-169 together with denotation.tex:15-24
and RA-Union/RA-Anti (ir_ra.tex:61-67). Each name denotes a set, defined in
DAG order. `scope[..]` and block origins are kept as syntax only. A Rust
payload is evaluated against its row plus the host names.

**Theorems** (all closed; `check.sh` prints `15 of 15 results closed`):

* `CQ.answers_sound`, `RA.answers_sound`: if the interpreter returns `Some ts`,
  then for every tuple t, `In t ts <-> answers_den ... t`. This holds for
  every host. Supporting lemmas: `CQ.item_sound`, `CQ.interp_body_sound`,
  `RA.interp_op_sound`, `RA.interp_defs_sound`, `constraint_holds_sound`,
  `atom_match_spec`, `neg_match_sound`.
* `cq_answers_sound`, `ra_answers_sound`: the same two theorems for the
  extracted concrete host.
* `concrete_free_variable_preservation`: the Rust fragment satisfies the
  free-variable premise.
* `concrete_host`: the Leibniz and Order premises hold for `value`. They are
  record fields, so the record type-checks only with their proofs.

**Not proved:**

* That the interpreter returns `Some` on every well-formed input that
  satisfies the premises. No WF predicate is formalised yet: well-formedness
  is checked by the Rust contract (`cq::normal::check`) before export.
* Totality of the concrete fragment. It is false: `/` and `%` by zero panic.

**Concrete host** (`RustFragment.v`):

* values are `VInt Z | VBool bool`, with ints ordered before bools;
* Rust `/` and `%` are `Z.quot` and `Z.rem`;
* `&&` and `||` short-circuit, and `!` on an int is bitwise complement;
* generators are `lo..hi`, `lo..=hi`, `vec![..]` (also `[..]` and
  `std::iter::empty()`), `{ let x = e; g }` and `g.map(|x| e)`;
* arithmetic is exact in Z. It matches Rust only when Rust does not overflow.
  Overflow is a panic in debug builds (excluded by the totality premise) and
  wraps in release builds; the wrapping case is not modelled.

## Fragment and rejections

The following are rejected by the exporter and listed in `unsupported.tsv`;
the Rocq syntax has no form for them:

* aggregation: CQ `group` heads, `agg` clauses, RA′ `Group`;
* unexpanded `name!{..}` extension clauses;
* A-Domain code-domain captures (`domain k: T in [id] (D) = f(t)`) and
  string-typed values;
* destructuring patterns in `let`, `for` and `bind` (only one identifier or `_`);
* RA′ occurrence constants naming a variable (the Rust contract rejects them
  too: algebra.rs:329-352);
* non-integer literals (float, char, string);
* Rust syntax outside the fragment (`FORMAT.md`).

The Rocq syntax is slightly more permissive than WF: for example, the left
operand of a comparison may be any term. The Rust contract is what excludes
such programs, and the exporter runs it (`cq::normal::check`, and the parsers)
first.

## Phase 2: the verified RA′ validator

`certify ra-validate CQ_FILE RA_FILE` exits 0 (`accepted`), 1 (rejected, with
the reason on stderr) or 2 (usage or malformed input). It runs the extracted
`Concrete.ra_validate`.

### Theorems (all closed; `check.sh`: `33 of 33 results closed`)

* `Written.written_sound`: for every host satisfying free-variable
  preservation (`FreeVariablePreservation H`), if `written p = Some w`, then
  for every database with `db_wf (CQ.decls p) db = true`, every `params` and
  `t`: `RA.answers_den H db w params t <-> CQ.answers_den H db p params t`.
  W is the written-order translation: unit, then per item a rename plus
  join, an anti-join, a select, a guard or a bind. Blocks are correlated with
  the prefix, projected to the prefix names plus I, and unioned. Fallback
  branch j reads `anti[S] P_j, B_j`.
  A negated atom uses the lowering's encoding (`negation.rs` `layout` /
  `obligation`). The first occurrence of each variable names its column (the
  anti-join keys). Every other column gets a fresh name `#k`: a wildcard,
  a literal (`select #k = lit`), a closed operand
  (`select #k == closed`) or a repeated variable (`select #k = x`). The
  plan is `anti[keys] P, select (rename R m) eqs cs`.
  `Written.neg_rows` proves that this select's rows agree with ρ on the keys
  exactly when a tuple matches the negated atom.
* `Symbolic.sym_plan_sound`: if `sym_plan p = Some N`, the RA′ output
  relation and `nf_den N` contain the same rows up to `req` (same `lookup`),
  for every database and host environment, under free-variable preservation.
* `Validate.validate_sound`: under free-variable preservation and a sound
  payload equality (`reqb a b = true -> a = b`), if `validate q p = true`
  then for every database with `db_wf (CQ.decls q) db = true`, every
  `params` and `t`:
  `RA.answers_den H db p params t <-> CQ.answers_den H db q params t`.
* `Concrete.ra_validate_sound`: the same for the concrete host and the
  extracted `ra_validate q p = None`.

Supporting results: `NF.join_disj_sound/complete`,
`NF.semi_disj_sound/complete`, `Symbolic.sym_op_sound`,
`Written.item_den_req` (CQ meaning respects `req`), `Written.item_ok_all`,
`Written.neg_rows`, `Validate.check_hom_sound`,
`Validate.core_from_sound` / `Validate.prep_sound` (folding preserves the
meaning of a disjunct), `Validate.nf_equiv_sound`.

### The algorithm

1. Check that the declarations, captures and head are syntactically equal to
   the query's.
2. Build W(q). Compute the normal forms of W(q) and of p (`sym_plan`), and
   project both to the head names.
3. Normal form: a union of disjuncts. Each disjunct holds:
   * atoms `R {col -> var} {col = const}`;
   * conditions: `CEq`, `CLit`, `CDef`, `CCons` (a constraint over
     variables), `CTest`/`CLet`/`CFor` (an opaque payload with the source of
     each free variable: a variable or the host), and `CNeg` (a negated
     closed normal form agreeing on named columns);
   * a heading.

   Join and semijoin conjoin renamed-apart disjuncts. Anti adds `CNeg` of the
   right operand projected to the anti-join columns.
4. Mutual containment: every disjunct of each side must be contained in a
   disjunct of the other. A disjunct is normalised by substituting away
   variable identities and then folded to a core (below). Containment is a
   Chandra–Merlin homomorphism found by
   an untrusted, budgeted backtracking search, then re-checked by
   `check_hom`:
   * headings map exactly;
   * every atom maps to an atom with a superset of its bindings;
   * every condition is entailed: present; implied (an `or` whose disjuncts
     each contain one of the target's); a defined variable; or a literal
     forced by an atom constant.

   Variables of the source that occur only in definedness conditions are
   mapped to some atom variable of the target (`complete`).

   **Folding (cores).** For each atom A of a disjunct D in turn, let D' be D
   without A and without the conditions on variables that only A read
   (`drop_atom`). The search looks for a homomorphism D → D'. It starts from
   the identity on every variable outside A's component (variables linked to
   A through atoms, not crossing heading variables). If `check_hom` accepts
   the result, D is replaced by D'.

   Soundness (`core_from_sound`): D' ⊆ D by the checked homomorphism, and
   D ⊆ D' because D' has a subset of D's atoms and conditions.

   This folds the existential copies made by semijoin reductions: a full
   reducer over products of one relation copies it into dozens of atoms.
5. A negation is entailed in two ways:
   * directly, when the pairs are equal and the nested normal forms are
     equivalent;
   * in context, by comparing the rows of the disjunct's context that match
     each negation. This handles decorrelated versus correlated fallbacks and
     differing anti-join columns. In-context comparisons nest at most
     `nf_depth = 2` deep.

Fragment: everything RA′ has except `Group`. `sym_plan` refuses an unknown
operand name and a select over a name outside the heading. W refuses:
* an undeclared relation;
* an arity mismatch;
* repeated column names;
* a repeated variable inside one positive atom;
* a negated atom whose variable is literally named `#k`;
* a `let`/`for` that rebinds a name.
Aggregation is out of the fragment (exporter).

The recorded findings 1–4 below are kept as they are:
* no ⊥;
* RA-Union, with the per-prefix-row fallback realised by anti-joins (W);
* blocks keep the prefix names plus I;
* head names come from the row, then from the host.

### Trusted base after Phase 2

**Leave the trusted base** for every accepted plan:
* the planners (Plan-Prefix and the 11 `cq_planners` variants);
* cq-order, cq-reduce, cq-relational-lowering and the cq-ra-rewrites output
  (hypergraph, transfer, le);
* VO;
* the Rust `ra::check_rewrite` / `cq_planners::check`, which remain a
  diagnostic.

**Remain trusted:**
* the Phase 1 base: Rocq, extraction, OCaml, the S-expression reader and
  decoder, and the Rocq specification of CQ_NF, RA′ and the Rust fragment;
* the exporter's syntax mapping (`FORMAT.md`);
* `cq::normal::normalize`, because the validator starts from CQ_NF — except on
  the surface path (`certify ra-validate-surface`, section "Verified normaliser"),
  where the Rocq normaliser `Normalize.normalize` replaces it.

### Results (`validate.sh`, run 2026-12-02)

Each `ra-validate` call runs under `timeout 60`; a timeout would
count as incomplete, never as an accept.

| Export | Plans | Accepted | Rejected | Timeout | Out of fragment |
|---|---|---|---|---|---|
| corpus + cases + 200 seeds | 3660 | 3660 (100%) | 0 | 0 | 19 sources (aggregation); 20 planner refusals (VO-Order I3: 5 each for written_coarse, written_fine, hypergraph, le) |

Per planner, 200 seeds (no rejections, timeouts or malformed inputs):

| Planner | Accepted | Out of fragment |
|---|---|---|
| prefix | 246 | 19 |
| written_coarse | 241 | 24 |
| written_fine | 241 | 24 |
| hypergraph | 241 | 24 |
| hypergraph.lowered | 241 | 19 |
| transfer | 246 | 19 |
| transfer.lowered | 246 | 19 |
| le | 241 | 24 |
| le.lowered | 241 | 19 |
| prefix_connected_coarse | 246 | 19 |
| prefix_connected_fine | 246 | 19 |
| prefix_greedy_coarse | 246 | 19 |
| prefix_greedy_fine | 246 | 19 |
| elimination_coarse | 246 | 19 |
| elimination_fine | 246 | 19 |

The Rust checker also accepts all 3660 plans. There are:
* no cases where certify accepts and Rust rejects;
* no timeouts (the whole run, export included, takes about 2 min);
* no accepted plan whose `eval-ra` and `eval-cq` answers differ on the
  exported data.

Earlier versions, fixed:
* **Negation encodings (fuzz-7, 21, 97, 131, 139; 15 plans each).**
  * W used a rename constant for literal columns, left wildcard columns
    unread and refused a repeated variable (fuzz-7).
  * The lowering renames those columns to fresh `__cq_neg_k` names, selects
    on them and projects.
  * The normal forms differed by a read versus an unread column. Without the
    declared arity they could not be identified.
  * W now emits the lowering's encoding; see `written_sound` above.
* **Self-join products under the full reducer (fuzz-37, 47, 49, 141, 155;
  hypergraph and hypergraph.lowered).**
  * The semijoin cascade copied up to 5 product occurrences of one relation
    into dozens of existential atoms. The homomorphism search exceeded
    `search_budget = 20000` steps.
  * Folding now removes the copies. Each of these plans validates in at most
    0.1 s.
  * Folding first left conditions on removed variables behind. That made
    87 plans that were accepted before rejected, in hypergraph and the
    `*_fine` planners. `drop_atom` now removes those conditions, and
    `complete` maps variables that are only defined.
* An `or` constraint rewritten into a weaker copy (fuzz-16) was rejected
  before `cons_implies`.
* A three-branch fallback chain (case-test_fallback_chain) was rejected
  before in-context comparison of negations.
* The first in-context comparison was not depth-bounded. On
  case-test_fallback_chain it ran 37+ min (killed): contexts that include
  negations nest exponentially. It is now bounded by `nf_depth` and takes
  under 0.01 s.

Mutation spot-checks (re-run on the final binary):
* rejected:
  * a dropped identity select (fuzz-11);
  * swapped anti-join operands (block_fallback; fallback_per_free_row);
  * a weakened guard and a dropped guard (fuzz-16);
  * a negation literal changed from -1 to -2 (fuzz-131 prefix);
  * a dropped repeated-variable select in a negation (fuzz-7 prefix);
  * a dropped `!=` select under the full reducer (fuzz-47 hypergraph);
* accepted, correctly: a join turned into a semijoin whose right columns are
  all already bound (barbell). It is equivalent.

## Real compiles: `cargo xtask certify`

```
cargo xtask certify --all                                        # each case's authored pipeline
cargo xtask certify --all --planner '::cq_planners::order(le)'   # with `plan = ..;` replaced
cargo xtask certify triangle union_two --planner P1 --planner P2
```

It builds `certify` with dune (opam switch `mini-linq`) unless `CERTIFY` names the
binary. Each payload pair is validated on two paths: the token-text path
`certify ra-validate-tokens cq.tokens relational_plan.tokens` (section "Token
text") and, for comparison, the encoder path (syn re-parse, `cq::normal`,
`cq_testkit::certify`, `certify ra-validate`). The run lists every case whose
two verdicts differ and fails if there is one. Output:
`features/workloads/target/mini-linq-certify/summary.tsv`
(`case suite pipeline queues verdict reason token_verdict token_reason`,
`verdict` being the encoder path's) for the run, and
`<pipeline>/summary.tsv` plus `<pipeline>/<case>/` (payloads `*.tokens`,
documents `cq.sexp` / `ra.sexp`, observer diagnostics) per pipeline.

**What is certified.** For each case of the workload catalog (`cargo xtask
list`: 10 classic, 10 retail, 33 extended, 5 typed = 58 cases) and each
pipeline: the CQ → RA′ planning step of that case's real compile. An `accept`
means `Concrete.ra_validate_sound` applies to the RA′ plan that the facade's
plan pass hands to index demands, against the CQ_NF of the CQ that the plan
pass received: for every database satisfying the declarations, every
parameter valuation and every tuple, the plan's answers are the query's.
Nothing before the plan pass (surface expansion) and nothing after it (index
demands, physical lowering, structures, Sequence, the Rust printer, and Rust
that a surface extension emits around the compiled rows) is certified.

**How the plan is obtained.** Each case's source holds one literal
`mini_linq::compile!` invocation. The xtask generates one consumer binary per
case, pipeline and boundary with the same invocation plus `observe { boundary =
cq | relational_plan; stage = certify_payload; }` (the facade's diagnostic
observation, `doc/formal/composition.tex` "Diagnostic stage observation", as
`cargo xtask explain` does; DR-Explain). The receiver reports `stringify!` of
the payload as a compile-time error, read from `cargo check`'s JSON output:
surface extensions wrap the compiled rows in Rust (aggregation, recursion),
where a `&str` payload would not type-check. Authored pipeline entries are
kept (`surface = [..]`, `select = ..`); entries with `$` are parameters of the
executable corpus's macro (classic and retail sources) and are dropped, which
observes the default queue, as `explain` does. `--planner PATH(ARGS)` replaces
or adds `plan = PATH(ARGS);`. A compile that runs several queues (a recursion
surface: base rule and delta step) yields several payload pairs; they are
paired in expansion order and each is validated. A mispairing cannot give an
accept: the validator requires equal declarations and heads.

**Observing does not change the compile.** `Configuration::resolve_observed`
and `resolve` share `resolve_prefix` (`facade/cq-stage/src/lib.rs`): the
observed queue is the same vector of passes, truncated after the boundary.
Every pass up to the boundary is the same macro with the same arguments and
the same input tokens. The receiver gets `program_tokens()` of the checked
target that `start_with_context` would hand to the next pass. The observation
is a separate expansion, so this relies on the passes being deterministic
functions of their input. Two runs of the default pipeline gave byte-identical
payloads, documents and verdicts.

**Trusted for the encoder-path verdicts** (the token-text path's trusted base
is in section "Token text"):
* the observation: `resolve_prefix` and the observer emission in the facade,
  the `certify_payload!` receiver and the reading of cargo's JSON, the xtask's
  extraction of the case's `compile!` invocation and of its pipeline entries,
  and the determinism of the passes up to the plan pass;
* the `syn` parsers of CQ and RA′ that read the payloads back;
* the Rust encoder `cq_testkit::certify` and its syntax mapping (`FORMAT.md`);
* `cq::normal::normalize` and `cq::normal::check`: the xtask normalises the
  observed CQ, and the validator starts from that CQ_NF;
* the Phase 1 base: Rocq, extraction, OCaml, certify's S-expression reader
  and decoder, and the Rocq specification of CQ_NF, RA′ and the Rust fragment.

**Leave the trusted base** for every accepted case: the plan pass (Plan-Prefix
and its `no_reduce` variant, the 11 `cq_planners::order` variants), cq-order,
cq-reduce, cq-relational-lowering, cq-ra-rewrites, and the Rust checkers.

### Results (run 2026-12-01)

13 pipelines: the authored ones (`default`), the 11 `cq_planners::order`
variants and `mini_linq::passes::plan(no_reduce)`, the planners the workloads
configure (per-query `advised` plan advice in the TPC-H kernels is not among
them). A warm run takes 2–10 s per pipeline.

| Pipeline | Accept | Reject | Out of fragment | Observation failure | Timeout | Malformed |
|---|---|---|---|---|---|---|
| default | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(written, coarse)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(written, fine)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(hypergraph)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(transfer)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(le)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(prefix connected, coarse)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(prefix connected, fine)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(prefix greedy, coarse)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(prefix greedy, fine)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(elimination, coarse)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `order(elimination, fine)` | 56 | 0 | 2 | 0 | 0 | 0 |
| `passes::plan(no_reduce)` | 56 | 0 | 2 | 0 | 0 | 0 |

Totals: 754 case verdicts, 728 accepted, 0 rejected, 26 out of fragment, 0
observation failures; token-text and encoder verdicts agree on every case.
Before commit 93f41ad7, `union_project` failed to compile under the three
`fine` planners (below); the first run had 725 accepted (275 distinct
(case, RA′) pairs) and 3 observation failures.

* **Out of fragment (every pipeline):** `correlated_exists` (an `if` guard
  whose Rust block holds the nested subquery compile: `Expr::Macro`) and
  `correlated_scalar` (a `let` block with method calls: `Expr::MethodCall`).
  Their subqueries are separate compiles inside opaque Rust and are not
  observed.
* **Aggregation** does not reach the plan pass in this catalog. The aggregate
  surface (`aggregate_stats`, `aggregate_two_keys`, `aggregate_join`) sends
  the rows CQ through the queue and groups in Rust it emits around the compiled
  rows; the observed CQ has no `group` head, so these plans are certified and
  the grouping is not. A CQ `group` head or an RA′ `Group` stays out of the
  fragment.
* **Recursion** (`recursion_closure`, `recursion_reach`, `recursion_reverse`):
  both queues are certified; the fixpoint loop is surface Rust, not certified.
  Their head arguments `::core::clone::Clone::clone(x)` use the encoder's
  identity reading (`FORMAT.md`).
* **Observation failures, fixed by 93f41ad7:** `union_project` under `order(prefix connected,
  fine)`, `order(prefix greedy, fine)` and `order(elimination, fine)`. The real
  compile failed in the plan pass: `result r16: union block #2 branch 0:
  projection correlations differ from source`, raised by
  `cq_planners_plan::check` (`cq-lang-ra/src/structural.rs:1267`, the
  split-view comparison of the written-order reference check). The lowering
  check accepted the same plans. Root cause: the branch-as-subprogram rebuild in
  `structural/blocks.rs` `View::node` cloned Rust nodes with the original row
  views instead of their rebuilt input's (`Structure::rust`), so a correct
  split read looked like a sibling-view read. The plans of `compile_valuation` +
  `cq_relational_lowering::compile` for these three planners are accepted by
  `certify ra-validate` against the CQ_NF; on A = {(1,1),(2,0),(3,5)},
  B = {(3,1),(4,-1),(5,2)} `eval-ra` and `eval-cq` both give {1, 3, 5}.
  Reproduction: `union_project` (`answer(*x) :- A(x, y), where y > 0;
  answer(*x) :- B(x, y), where y > 0;`) with `pipeline { plan =
  ::cq_planners::order(elimination, fine); }`. The rejected shape is a fine
  split inside a union branch: `project r9 keep {x}`, `bind`, then
  `natural_join` with `r9` again.
* **Rejections:** none, so no validator incompleteness on real compiles.

**Not covered:** the TPC-H-derived kernels (`cq_workloads::tpch::CASES`, built
by `cargo xtask compile-tpch`). Their queues are assembled by kernel-local
`macro_rules!` (`runner!`, `configuration!`, `evidence_query!`), with several
configurations and compiles per file. The xtask reads only a single literal
`compile!` per source. Observing them faithfully needs an observe hook in
those macros. The positive cores of ten of them (`retail_h03`, `retail_h05`,
`retail_h07`, `retail_h08`, `retail_h09`, `retail_h21_positive`, `retail_d19`,
`retail_d27`, `retail_d72_inner`, `retail_d85`) are catalog cases.

## Token text: reading the observer payloads (`parser/`)

`certify ra-validate-tokens CQ_TOKENS RA_TOKENS` validates a real compile from
the two observer payloads as `stringify!` printed them, with no Rust in
between. Everything from the text to the verdict is Rocq code, extracted with
the validator:

1. `parser/Lexer.v`: text → tokens (FORMAT.md "Token text").
2. `parser/Grammar.vy`: tokens → raw syntax. Menhir's Rocq back end
   (`menhir --coq`, opam `menhir` / `coq-menhirlib` 20250912 in the
   `mini-linq` switch) generates `Grammar.v`. The grammar is LR(1) with no
   conflict; the generated automaton is checked at build time by
   MenhirLib's safety and completeness validators (`Grammar.safe`,
   `Grammar.complete`, by `eq_refl`), so Menhir itself is not trusted.
3. `parser/Raw.v`: raw syntax → `RA.plan` (`lower_plan`) and
   `Surface.sprogram` (`lower_query`), with the encoder's identity readings
   as Rocq definitions. What the grammar does not derive or `Raw.v` does not
   read is an out-of-fragment error (exit 3) naming the token or the reason.
4. `parser/Tokens.v`: `validate_tokens` = `read_cq`, the verified normaliser
   `SurfaceConcrete.normalize_surface` (an `NErr` is out of fragment),
   `read_ra`, `Concrete.ra_validate`.

**Theorems** (closed; `check.sh` lists them):
* `Grammar.ra_text_correct` / `cq_text_correct`, `ra_text_complete` /
  `cq_text_complete`: MenhirLib's soundness and completeness of the generated
  parser with respect to the grammar.
* `Text.read_ra_sound`, `Text.read_cq_sound`: an accepted reading is a
  meaning of the text (`ra_meaning` / `cq_meaning`): the lexer's tokens
  followed by end-of-input have a parse tree in the grammar whose raw syntax
  reads as the plan / surface program. The proof that the parse consumed the
  whole token list (`whole_word`) uses that end-of-input occurs only at the
  end of the two start rules, checked over every production
  (`all_prod_ok`).
* `Text.ra_meaning_unique`, `Text.cq_meaning_unique`: a text has at most one
  meaning.
* `Text.ra_validate_text_sound`: RA′ token text against a CQ_NF document
  (`certify ra-validate-text CQ_FILE RA_TOKENS`).
* `Tokens.validate_tokens_sound`: if `validate_tokens cq ra` accepts, the
  texts have meanings `s` and `p`, and for every database with
  `db_wf (sinputs s) db = true`, every parameter row on which the plan's
  host-once captures evaluate, and every tuple,
  `RA.answers_den … p … t <-> sanswers_den … s … t`
  (via `SurfaceConcrete.ra_validate_surface_sound`, section "Verified
  normaliser").

**Agreement with the encoder path.**
* `cargo xtask certify --all`, default plus the 12 planner variants of
  "Results" (run 2026-12-02): 754 case verdicts on each path, token text
  728 accept / 0 reject / 26 out of fragment, encoder the same, 0 cases
  where they differ (767 accepted payload pairs; recursion cases have two).
  The 26 are `correlated_exists` and `correlated_scalar`: syntax errors at
  the `{` of the nested `observe_cq!` / `plan!` invocation on the token-text
  path, `Expr::Macro` / `Expr::MethodCall` on the encoder path.
* Each of the 767 RA′ payloads of those runs that the encoder encodes reads
  as exactly the plan the encoder produced (`certify ra-text-check`,
  structural equality of the extracted values).
* `validate.sh 20`: every exported plan's `ToTokens` text (printed by
  proc-macro2, with different spacing than rustc) reads as its document: 1230
  of 1230. 82 of the 85 exported source CQs read; the other 3 are the
  aggregation sources (out of fragment on both paths).

**Trusted base of a token-text verdict:**
* the observation, as for the encoder path (the facade's observer emission,
  `certify_payload!` and rustc's `stringify!` printing, the reading of
  cargo's JSON, the xtask's extraction of the invocation, the determinism of
  the passes up to the plan pass);
* the Rocq specification: `Lexer.v`, the grammar and its actions
  (`Grammar.vy`), `Raw.v`, and the semantics `Surface.v`, `RA.v`,
  `RustFragment.v` (with `Relational.v`);
* Rocq, MenhirLib (a Rocq library, checked by Rocq), extraction (including
  `ExtrOcamlNativeString` and the lazy extraction of MenhirLib's token
  stream), OCaml, and `bin/certify.ml`'s file reading and exit codes.

**Leave the trusted base** for these verdicts: the syn parsers that re-read
the payloads, the encoder `cq_testkit::certify`, `cq::normal::normalize` and
`cq::normal::check`, and certify's S-expression reader and decoder.

## Trusted base (Phase 1)

* The Rocq kernel and Rocq's OCaml extraction. The realisations from
  `ExtrOcamlBasic` (bool, option, list, pairs) and `ExtrOcamlNativeString`
  (`string` as an OCaml string, `String.eqb` as `(=)`). `Z` keeps its Rocq
  binary representation, with no realisation.
* The OCaml compiler and runtime.
* The S-expression reader and decoder (`bin/sexp.ml`, `bin/decode.ml`) and the
  printer in `bin/certify.ml`. They are hand-written and unverified, and they
  use zarith only to read and print decimals.
* The specification itself: `CQ.v`, `RA.v`, `Relational.v` and the Rust
  fragment of `RustFragment.v`. The diff below validates it against the oracles.
* The exporters are **not** in the trusted base for any future certificate.
  They are test plumbing for this differential run. For the verdicts on real
  compiles, the shared encoder is trusted (section "Real compiles").

## Coverage and differential results

`certify/diff.sh` (1000 fuzz seeds, `Profile::quick()`), run on 2026-12-01:

| Source | Exported | Out of fragment |
|---|---|---|
| corpus scenarios, CQ_NF (`SCENARIOS` + `blocks::SCENARIOS`) | 32 | 0 |
| corpus scenarios, RA′ plans | 32 | 0 |
| authored cases, CQ_NF (`CASES` + `blocks::CASES`) | 33 | 0 |
| fuzz seeds 0..999, CQ_NF | 899 | 101: aggregation (group) |

| Comparison (`mode` / oracle) | Count | Agree |
|---|---|---|
| CQ_NF vs authored answers | 65 | 65 |
| CQ_NF vs `cq_semantics::evaluate_cq` on the written CQ | 65 | 65 |
| CQ_NF vs fuzz G3 reference `Case::reference` | 899 | 899 |
| RA′ vs authored answers | 32 | 32 |
| RA′ vs `semantics::evaluate_ra` | 32 | 32 |
| **Total** | **1093** | **1093** |

* No oracle disagreed with an authored answer.
* No oracle panicked.
* No `certify` run returned "no answer".

The CQ side checks the Rocq semantics *and* `cq::normal::normalize`: the
oracles evaluate the written CQ, while certify evaluates its normal form.

Features in the 899 fuzz CQ_NF files (files containing each form):

| Form | Files |
|---|---|
| `if` | 714 |
| `where` | 666 |
| `let` | 598 |
| `lit` | 518 |
| `closed` operands | 378 |
| `or` | 266 |
| `between` | 259 |
| `identity` | 234 |
| `in` | 228 |
| negation | 165 |
| captures | 156 |
| union | 128 |
| `for` | 112 |
| fallback | 100 |
| `vec`/empty | 67 |
| `map` | 18 |

779 of the 899 expected answer sets are nonempty.

**RA′ coverage gap.** The corpus RA′ plans use only `rename`, `join`,
`semijoin`, `project`, `union` with a block origin, and `anti`. The operators
`unit`, `select`, `guard`, `bind`, `bind-for` and rename constants are
modelled, proved and decoded, but **no oracle comparison exercises them**.
`cq-testkit` reaches no compiler pass that could produce RA′ for the fuzz
cases, and `semantics.rs` panics on `Bind`.

**The harness detects faults.** As a manual check, mapping `fallback` to
union and `range=` to `range` in the decoder produced 39 disagreements. The
decoder was then restored.

## Design findings: tex ambiguities and tex-vs-Rust disagreements

Each entry records both sides and the reading this model takes. Resolved by
the user's ruling of 2026-12-01: the specification now states each reading
this model takes (the four entries are kept as the record of the change).

* 1: core crate docs, `README.md` and the `mini-linq` facade now say "finite
  sets; a panic violates the totality premise and aborts". Feature crates
  (`features/own-dialect`, `features/extensions`, `features/planners/plan`)
  still say `bottom + Set`; they own their documentation.
* 2: `ir_ra.tex` Meaning: a fallback-origin union is the plain union of its
  arms; the per-row choice is carried by antijoins in the arms.
* 3: `denotation.tex` Block-Union/Block-Else: the block result is
  $\{\rho\}\bowtie L_j(\rho)=\pi_{\mathrm{dom}\,\rho\cup I}$.
* 4: `ir_cq.tex` Normal form: head arguments are bound variables or capture
  names, as WF-NF already said.

1. **Bottom or no bottom.**
   * The tex: T X = Set_fin X (denotation.tex:37). A panic violates the
     totality premise (:86-88), so the meaning has no ⊥.
   * The crate docs: "Core blocks denote `bottom + Set`"
     (languages/cq-lang-ra/src/lib.rs:37; the same sentence is at
     cq-lang-vo/src/lib.rs:21, cq-lang-ix/src/lib.rs:19 and
     cq-lang-physical/src/lib.rs:35). The Phase 1 brief also says
     "bottom+Set".
   * This model: Set without ⊥. The interpreter's `None` is a reported
     premise violation, not a value of the meaning.
2. **What a fallback-origin union means in RA′.**
   * ir_ra.tex:168 says "Ordered fallback chooses its first nonempty arm".
   * RA-Union (ir_ra.tex:61-63) says ⟦union⟧ = ⋃ⱼ⟦rⱼ⟧. The RA oracle
     (testkit/cq-testkit/src/semantics.rs:35-45) takes the plain union and
     ignores `fallback`. The authored plan `block_fallback.ra` encodes the
     fallback with `anti[x] s1, r1` before the union.
   * Reading :168 as the meaning of the union node gives a different answer
     on `block_fallback` [by hand: {(1,10),(1,11)} instead of the authored
     {(1,10),(1,11),(2,20)}]. The fallback is per prefix row, which the
     antijoin realises.
   * This model: RA-Union. The diff confirms it on that scenario.
3. **Block result heading.**
   * denotation.tex:143-148 defines Lⱼ(ρ) = π_{F∪I}⟦Bⱼ⟧(ρ) and
     ⟦block⟧(ρ) = ⋃ⱼ Lⱼ(ρ). That is a relation over F∪I only, which drops the
     prefix names not used in the block, while the written-order composition
     (:60) continues with the whole row.
   * The Rust oracles keep every prefix name: `cq_semantics.rs:113,121`
     projects to the prefix heading ∪ common; `fuzz/reference.rs:156-159` uses
     `keep = bound ∪ interface`.
   * This model: π_{dom ρ ∪ I}. That equals ρ ⋈ π_{F∪I}, the tex's Lⱼ joined
     back with ρ. The tex leaves this join implicit.
4. **NF head arguments.**
   * ir_cq.tex:177 says "every head argument a variable".
   * WF-NF (ir_cq.tex:240) and `normal.rs:91-113` also allow capture names.
     Those are Rust variables but not query variables.
   * This model reads a head name from the row, then from the host names.

Checked and found consistent (the Rust lowering is equivalent under the
premises):

* `x in a..b` becomes `Or[[x >= a, x < b]]` (constraint.rs:129-141);
* `x >= a && x <= b` becomes `Between` (:217-247);
* `x in []` becomes `x != x` (:78-83), which is false only by reflexivity of
  `=_R`, that is, under Leibniz;
* a fallback's emptiness test on the projected rather than the full branch
  result (cq_semantics.rs:122-125);
* `Environment` (`scope[..]`) as metadata (ir_ra.tex:157-159).

## Verified normaliser (`theories/Surface.v`, `Normalize.v`, `NormalizeSound.v`, `SurfaceConcrete.v`)

`Surface.v` defines the surface CQ observed at the `cq` boundary and its
written-order denotation (`sanswers_den`, citing ir_cq.tex / denotation.tex per
construct). `Normalize.normalize` realises `cq::normal::normalize` for the
non-aggregate fragment (A-Capture, A-Variable/Repeat/Wildcard/Closed/Local,
A-Prefix realised as A-Local, `where` parsing and resolution, A-CaptureRef,
the head, A-Domain's comparison orientation); A-Alias is not realised (the
validator compares meanings). Theorems (closed, in `check/Check.v`):

* `NormalizeSound.normalize_sound`: `normalize s = NOk q` implies, for every
  database and every parameter row under which the captures of `q` evaluate,
  `CQ.answers_den q <-> Surface.sanswers_den s`.
* `SurfaceConcrete.ra_validate_surface_sound`: `ra_validate_surface s p = None`
  implies, for every `db_wf` database and parameter row under which the plan's
  captures evaluate, `RA.answers_den p <-> Surface.sanswers_den s`.

The capture premise is the totality premise (denotation.tex:101-104) for the
host-once captures: A-CaptureRef evaluates a branch `let`/`if` once on the host,
so a panic there would empty every answer rather than one branch.

Findings while realising the normaliser:

* **A-Capture hoisted a `let` that a branch atom rebinds (fixed in this
  branch).** `capturable` (`cq-lang-cq/src/normal.rs`) and `check_query`'s
  capture check (`cq-lang-cq/src/lib.rs`) used `blocks::bound`, which omits
  branch-local atom variables; WF-Capture and A-Capture quantify over every
  query binder. `answer(x, k) :- let k:i32 = 5, { R(x, k) } | { S(x) };` was
  hoisted to `capture { let k = 5; }` with `R(x, k)` binding `k` freely; both
  CQ checks accepted it and only the RA′ contract rejected the compile, with a
  misleading error at the `let`. `blocks::binders` now collects every binder;
  the union, fallback and nested forms compile to the oracle answers
  (`facade/mini-linq/tests/blocks.rs`).
* `domain::translate` orients comparisons (`capture <= x` becomes `x >=
  capture`) even without code domains (domain.rs:220-250); ir_cq.tex gives
  A-Domain only the code-domain role. Meaning-preserving; `Normalize.canon`
  mirrors it.
