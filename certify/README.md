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
| `theories/RustFragment.v` | the concrete host: int/bool/option/string/char values, a small Rust fragment, its premise proofs |
| `theories/Certify.v` | the instances `cq_answers` and `ra_answers` and their soundness theorems |
| `theories/NF.v` | normal forms: unions of conjunctive views with opaque Rust and negation; join/semijoin lemmas |
| `theories/Symbolic.v` | `sym_plan`: RA′ to normal form, `sym_plan_sound` |
| `theories/Written.v` | W = `written`: CQ_NF to written-order RA′, `written_sound` |
| `theories/Validate.v` | `validate` / `validate_reason` (normalisation, checked homomorphisms, mutual containment), `validate_sound` |
| `theories/Concrete.v` | payload equality and `ra_validate` for the concrete host, `ra_validate_sound` |
| `theories/Domain.v` | code domains: the codec and its trusted laws (as premises), the A-Domain pass `adom` on CQ_NF, `adom_sound` (section "Strings and code domains") |
| `theories/Sequence.v` | the graded Sequence program: syntax, the stream meaning `run`, `seq_answers` (section "Structures and Sequence") |
| `theories/SequenceValidate.v` | `seq_validate` and `seq_validate_sound` (Sequence against its Physical program, D1) |
| `parser/SequenceTokens.v` | `validate_sequence_tokens` (five payload texts, `grade` included) and `validate_sequence_tokens_sound` |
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
| `../features/workloads/xtask/src/tpch/certify.rs` | `cargo xtask certify --tpch`: the same for the TPC-H-derived kernels (section "TPC-H kernels") |
| `gpu-cert/` | per-run result certificates for GPU executions: the fast verified evaluator (`Fast.fast_answers_eq`), the run checker `check_run` / `check_run_sound`, `gpucert check DIR` (gpu-cert/README.md) |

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
| `stored_coefficient_method` (`RustFragment.v`), read by `Raw.lower_expr` and the encoder `rexpr` | **StoredCoefficient** (trusted, about Rust host values): a `cq_load::Date` value is `VInt` of its epoch-day count and a `cq_load::Decimal<S>` value is `VInt` of its scaled coefficient value·10^S. Source: `pub struct Decimal<const SCALE: u32 = 2>(i64)`, io/cq-load/src/scalar.rs:71-76, with `scaled(self) -> i64 { self.0 }` at :87-89; `pub struct Date(i32)`, :277-279, with `days_since_epoch(self) -> i32 { self.0 }` at :287-289; both derive `Ord` on that integer (:74, :278). Under it `e.days_since_epoch()` and `e.scaled()` denote `e`; only these two method names, with no arguments, read so. Every theorem about a payload containing one of them describes the Rust run only under this premise. |
| `is_identity_call` (`Raw.v`), encoder `is_identity_call` | `i128::from(e)` and `i64::from(e)` denote `e`: Rust implements `From` only for lossless (widening) integer conversions, and values are exact integers (no new premise) |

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

* values are `VInt Z | VBool bool | VNone | VSome v | VStr s | VChar s`;
  values of different kinds order by kind (ints, bools, options, strings,
  chars), strings and chars by their UTF-8 bytes (Rust's `str` and `char`
  order; section "Code domains");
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

* aggregation `agg` body clauses (grouped heads and RA′/Physical `group` are
  in the fragment since section "Aggregation"); a `group` that is not the
  plan's output definition;
* unexpanded `name!{..}` extension clauses;
* A-Domain code-domain captures in an *authored* surface `capture { .. }`
  clause (the normaliser produces them, section "Code domains");
* destructuring patterns in `let`, `for` and `bind` (only one identifier or `_`);
* RA′ occurrence constants naming a variable (the Rust contract rejects them
  too: algebra.rs:329-352);
* float, raw-string and byte-string literals;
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
Nothing before the plan pass (surface expansion) is certified. Below it, the
index pass and the physical lowering are now validated as well (section
"Below RA′: IX and Physical"). Structures, Sequence, the Rust printer, and
the Rust that a surface extension emits around the compiled rows are not
certified.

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

**TPC-H-derived kernels:** `cargo xtask certify --tpch`, section "TPC-H
kernels" below. The positive cores of ten of them (`retail_h03`, `retail_h05`,
`retail_h07`, `retail_h08`, `retail_h09`, `retail_h21_positive`, `retail_d19`,
`retail_d27`, `retail_d72_inner`, `retail_d85`) are also catalog cases.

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

## TPC-H kernels: `cargo xtask certify --tpch`

```
cargo xtask certify --tpch                                       # every kernel, authored pipeline
cargo xtask certify --tpch retail_h09 --planner '::cq_planners::order(le)'
```

The 29 kernels of `cq_workloads::tpch::CASES` (27 retail-derived kernels plus
the full `tpch_q06` and `tpch_q19`, the inventory `cargo xtask compile-tpch`
builds) hold no literal `compile!`. Each configuration (`default`, `par`,
`transfer`, `le`, `advised`, ...) is a module generated by the macros of
`features/workloads/src/tpch_runtime.rs` (`configuration!`,
`standalone_configs!`, kernel-local `runner!` / `h16_configuration!`), and
every query of every configuration reaches the facade through one of the
three `::mini_linq::compile!` sites of `tpch_runtime.rs` (`evidence_query!`
twice, `standalone_query!` once). Several kernels compile several queries per
configuration (staged aggregates, `retail_h16`'s `BadSuppliers`).

**How the payloads are obtained** (`features/workloads/xtask/src/tpch/certify.rs`).
The observer crate is the measured worker crate: the same manifest
(`tpch::compile::manifest`) and the same root (`tpch::compile::main_source`:
the kernel file, `comparison.rs`, `worker.rs`) with one difference, its
`tpch_runtime` module. That module is a generated copy of `tpch_runtime.rs`
in which each `::mini_linq::compile!` path is replaced by
`crate::tpch_runtime::certify_compile!` (the xtask requires the textual count
to equal the token-level count of `compile!` invocations and the kernel file
to have none), `#[path]` is made absolute, and two macros are appended:

* `certify_compile!` passes its tokens to `::mini_linq::compile! { observe {
  boundary = cq | relational_plan; stage = crate::tpch_runtime::certify_payload;
  } <tokens> }`. For the authored pipeline the tokens are the worker's, unchanged.
  For `--planner PATH(ARGS)` a `macro_rules!` muncher drops the `plan = ..;`
  entry, if any, and appends `plan = PATH(ARGS);`; every other entry is
  forwarded token by token.
* `certify_payload!` reports `module_path!()` and `stringify!` of the payload
  as a compile-time error, so every payload is attributed to its
  configuration module. Payloads of one module are paired in expansion
  order, as in the catalog.

Every kernel macro therefore expands as in the worker, and the facade resolves
the observed queue with `resolve_observed` (section "Real compiles"). The
authored pipeline reports every configuration module; a `--planner` pipeline
reports the `default` module (the authored `default` configuration, including
its `tpch_evidence` surface, R-TpchEvidence) with its plan replaced. The
`index_requirements`, `physical` and `grade` boundaries are observed the same
way. Together with the `cq` and `relational_plan` payloads, they are validated
by `certify physical-validate-tokens` and `certify sequence-validate-tokens`
(`certify::certify_stages`; see the sections "Below RA′: IX and Physical" and
"Structures and Sequence"). Output goes to
`features/workloads/target/mini-linq-certify/tpch/<pipeline>/<kernel>/<module>/`
(payloads, documents, and per-queue `queues.tsv` and `stages.tsv`) and to
`summary.tsv` (`kernel module pipeline queues verdict reason token_verdict
token_reason physical_verdict physical_reason sequence_verdict
sequence_reason`).

**The production build is unchanged.** Nothing in the kernels, in
`tpch_runtime.rs` or in the worker build reads a flag, cfg or environment
variable for this; `git diff` of this change touches no file under
`features/workloads/src`. `tpch/compile.rs` only moved its manifest and root
text into `manifest` / `main_source`. A temporary test (run 2026-12-02,
then removed) compared both texts with HEAD's `build_in` code for all 29
kernels: byte-identical, so `compile-tpch` writes the same `Cargo.toml` and
`src/main.rs` and Cargo sees nothing new to build. The unit test
`tpch::certify::tests::the_runtime_copy_replaces_every_compile_site_and_nothing_else`
checks that the copy is `tpch_runtime.rs` up to the three replaced paths
and the absolute `#[path]`.

**Checks of the observation** (run 2026-12-02):
* the muncher with `--planner ::mini_linq::passes::plan`, the facade's
  default plan (`facade/mini-linq-macros/src/lib.rs:50`), reproduces all 86
  payloads of the authored pipeline's `default` modules byte for byte;
* for each of the 29 kernels the `cq` payloads of all 13 pipelines are
  identical, while the RA′ payloads of the accepted queues differ across
  planners: 1 to 10 distinct plans per queue.

**Trusted, in addition to the catalog path's observation:** the textual
replacement of the three compile paths, the muncher (planner variants only)
and the `module_path!` attribution. A misattribution or mispairing cannot
give an accept, because the validator requires equal declarations and heads.

### Results (run 2026-12-02)

Each pipeline is the `default` module, one verdict per kernel. A warm run with
all four boundaries takes about 20 s (authored) and 4–9 min (12 planners).
Token-text and encoder verdicts agree on every kernel configuration of every
pipeline, and the physical verdict (RA′, IX, Physical) is the same as the
token-text verdict on every kernel and every queue.

| Pipeline | Accept | Reject | Out of fragment | Observation failure | Timeout | Malformed |
|---|---|---|---|---|---|---|
| default | 6 (before aggregation: 5) | 0 | 23 (24) | 0 | 0 | 0 |
| each of the 11 `order(..)` variants | 6 (5) | 0 | 23 (24) | 0 | 0 | 0 |
| `passes::plan(no_reduce)` | 6 (5) | 0 | 23 (24) | 0 | 0 | 0 |

Queue level, `default` module, 13 pipelines: 559 queue verdicts, 195 accepted
(before aggregation: 117) on the token-text path, the encoder path and by
`physical-validate-tokens` (15 queues × 13 pipelines), 364 out of fragment
(442), the latter on the `cq` payload. The authored pipeline over every
configuration module: 320 kernel-configuration verdicts (449 queues), 69
accept (60), 251 out of fragment (260), 0 reject, on all three paths; 153 of
the 449 queues are accepted (run 2026-12-02, section "Aggregation" for the
grouped queues).

A first planner sweep with four boundaries reported 17 observation failures
(`couldn't read src/bin/…`): a second `certify --tpch` run, started
concurrently, recreated the shared observer crate's `src/bin`. Run alone, the
sweep has none. Concurrent runs of the same xtask command are not supported.

(This table is the state before code domains and strings entered the
fragment; the D and S features are no longer out of fragment. The current
counts and the kernels newly accepted are in section "Strings and code
domains".)

Per kernel. The verdict of every queue is the same in all 13 pipelines. The
features are those of the observed `cq` payload that lie outside the fragment:
G aggregation head (`sum`/`count`/`min`/`max`: CQ `group`, RA′ `Group`);
D code-domain declaration `in [k] (dictionaries.domain(..))` (A-Domain);
S string literal against a `StringCode` column; C Rust call (`i128::from`,
`Some(..)`); M method call (`.scaled()`, `.contains(..)`); I Rust `if`
expression. The reasons named are the first each path meets: encoder
(`CQ_NF: ..`) / token text.

| Kernel | Queues | Verdict (13 pipelines) | Out-of-fragment features per queue | First reason: encoder / token text |
|---|---|---|---|---|
| retail_h01 | 1 | out of fragment | G M | `Expr::MethodCall` / method `scaled` |
| retail_h02 | 2 | out of fragment | 1: G D S M; 2: D S C M | literal, `Expr::Call` / syntax error at `in` |
| retail_h03 | 1 | out of fragment | D S | literal `"BUILDING"` / syntax error at `in` |
| retail_h04 | 1 | **accept** | — | |
| retail_h04_not_exists | 1 | **accept** | — | |
| retail_h05 | 1 | out of fragment | D S | literal `"ASIA"` / syntax error at `in` |
| retail_h06 | 1 | out of fragment | G M | `Expr::MethodCall` / method `scaled` |
| retail_h07 | 1 | out of fragment | D S | code-domain capture / syntax error at `in` |
| retail_h07_block | 1 | out of fragment | D S | literal `"FRANCE"` / syntax error at `in` |
| retail_h08 | 1 | out of fragment | D S | literal / syntax error at `in` |
| retail_h09 | 1 | **accept** | — | |
| retail_h10 | 1 | out of fragment | G D S M | literal / syntax error at `in` |
| retail_h11 | 4 | out of fragment; queues 2, 3 (G) accept | 1: D S M; 4: C | literal, `Expr::Call` / `in`, `Expr::Call` |
| retail_h12 | 5 | out of fragment; queues 2, 3 (G), 4, 5 accept | 1: D S | code-domain capture / `in` |
| retail_h13 | 2 | **accept** (queue 1: G) | — | |
| retail_h14 | 1 | out of fragment | G M I | `Expr::MethodCall` / syntax error at `if` |
| retail_h15 | 3 | out of fragment; queue 2 (G, `max`) accepts | 1: G M; 3: C | `Expr::MethodCall`, `Expr::Call` / method `scaled`, `Expr::Call` |
| retail_h16 | 2 | out of fragment; queue 1 accepts | 2: D S M | `Expr::MethodCall` / syntax error at `in` |
| retail_h18 | 2 | out of fragment | 1: G M; 2: M | `Expr::MethodCall` / method `scaled` (both queues) |
| retail_h19 | 1 | out of fragment | G D S M | `Expr::MethodCall` / syntax error at `in` |
| retail_h20 | 2 | out of fragment | 1: G M; 2: D S C | `Expr::MethodCall`, `Expr::Call` / method `scaled`, `in` |
| retail_h21_positive | 1 | out of fragment | D S | literal / syntax error at `in` |
| retail_h22 | 1 | **accept** | — | |
| retail_d19 | 1 | out of fragment | D S | literal / syntax error at `in` |
| retail_d27 | 1 | out of fragment | D S | literal / syntax error at `in` |
| retail_d72_inner | 1 | **accept** | — | |
| retail_d85 | 1 | out of fragment | D S | literal / syntax error at `in` |
| tpch_q06 | 1 | out of fragment | C M | `Expr::Call` / `Expr::Call` |
| tpch_q19 | 1 | out of fragment | D S C M | `Expr::Call` / syntax error at `in` |

Findings:
* **Rejections, timeouts, observation failures: none**, in any pipeline or
  configuration module. No validator incompleteness showed on these compiles.
* **Every out-of-fragment queue is out of the documented fragment**
  (section "Fragment and rejections"): code domains and string values (D, S)
  and Rust outside `RustFragment.v` (C, M, I). The token path stops at the
  code-domain declaration (`in [k] (..)`, FORMAT.md "Token text") or the first
  call; the encoder at the literal or the call. Since the aggregation work
  (section "Aggregation"), no queue is out of fragment because of G: every
  remaining G queue also has M, D/S or I.
* **Aggregation reaches the plan pass in these kernels**, unlike the
  catalog's aggregate cases: the staged kernels compile CQs with `sum(..)` /
  `count()` / `max(..)` heads, which the plan pass plans to RA′ `group`. The
  six grouped queues inside the rest of the fragment (`retail_h11` 2, 3,
  `retail_h12` 2, 3, `retail_h13` 1, `retail_h15` 2) are certified down to
  Physical in all 13 pipelines; `retail_h13` is now accepted as a kernel.
* **Kernels versus their catalog cores.** The ten catalog cores are accepted
  in the catalog. As kernels, eight of them read dictionary-coded columns
  (`StringCode in (dictionaries.domain(..))`) compared with string literals
  and are out of fragment; `retail_h09` and `retail_d72_inner` are accepted
  in both.
* **`declared_evidence` on the token path (resolved during this run).** The
  `tpch_evidence` surface attaches `declared_evidence "<json>" { R = "r" full
  [..]; .. }` to the `default` and `par` CQs. The encoder ignored it, and the
  token grammar refused its string literal: the verdicts disagreed (encoder
  accept, token text out of fragment) on 10 kernel configurations of the
  authored pipeline (`default` and `par` of the five accepted kernels) and 60
  of the 12 planner pipelines. Evidence
  is planner input with no meaning: ir_vo.tex:250-253, "they never change the
  meaning of a schedule", and `languages/cq-syntax/src/declared_evidence.rs:1`.
  `cq_text` now reads an optional `declared_evidence` attachment and discards
  it (`parser/Grammar.vy`).

## Aggregation: grouped heads, RA′ and Physical `group` (`theories/Group.v`, `GroupValidate.v`)

### What the spec says is aggregated

There is no tex rule. ir_cq.tex:228-229 says the CQ contract rejects
aggregation, but the core accepts aggregate heads (`count()`, `sum(e)`,
`min(e)`, `max(e)`, cq-lang-cq/src/lib.rs:13-19, group.rs:116-147) and rejects
only `agg` body clauses (lib.rs:733-736); ir_ra.tex's grammar (:6-12) has no
`group`, though :79 names "aggregate names"; RA-Group exists only in
rules.tsv:435 and cq-lang-ra/src/lib.rs:275. The written meaning used here is
the crate docs': "The valuation retains every named body binder, not anonymous
witnesses. All folds consume that same DISTINCT valuation set"
(cq-lang-cq/src/lib.rs:17-19); "aggregate arguments retain multiplicity across
distinct valuations. An empty global group has one row" (cq-syntax
algebra.rs:31-32); a capture key or argument "is one value shared by every
valuation" (algebra.rs:126-129). So `count`/`sum` count/sum over the SET of
distinct valuations of the named body binders, not over a bag of rows and not
over head rows (a wildcard witness is not a column:
cq-lang-cq/tests/grouped_heads.rs:4-25). The fuzz reference agrees (`SELECT
DISTINCT valuation`, testkit fuzz/model.rs:702).

### Model

* `Group.ganswers T kp gh`: the groups of a set `T` of tuples (the distinct
  valuations; keys and arguments by column position), one answer per group
  with the head columns `gh`; with no key, exactly one group, also on empty
  input (realisation: `once(row)` iff the written key list is empty,
  passes/cq-physical-realization/src/operators.rs:137-144).
* `Group.group_den`: RA′/Physical `group r by [K] {aggs}` over the rows of `r`
  modulo `row_same` (equal `lookup`), keys/arguments read in `env h` (row,
  then host). `group_interp` computes it (`group_interp_sound`); `ginterp`
  computes `ganswers` (`ginterp_sound`).
* Host fields `v_count`, `v_sum` (+ `v_sum_perm`), `v_option`; concrete:
  count `VInt n`, sum exact in `Z` from `0`, min/max `VNone | VSome v`
  (new value constructors, printed `none` / `(some v)`).
* Surface (`Surface.sanswers_den`): a head with an `SHAgg` means `ganswers`
  over the tuples (body binders, then keys/capture arguments outside them, then
  one column per computed or parameter argument) of the body, gated by the
  authored `if` captures. Extra columns are functions of the valuation and the
  host, so the distinct tuples are the distinct valuations.
* CQ_NF with a `group` record (encoder path): `SurfaceConcrete.grouped_nf`.

### Validator

`Normalize.normalize_g` normalises the inner query (head = tuple columns; the
aggregate results' fresh names drawn first, as normal.rs:200-215, so computed
and parameter arguments get Rust's names). `GroupValidate.validate_grouped_reason`
requires the plan's output definition to be the `group`, keys/arguments/output
to be exactly the CQ's columns by position, distinct aggregate names, the
derived heading of the group input to be the valuation minus capture
columns, and then validates the plan without the `group` (output = group
input, head = tuple columns) with the existing `validate_reason`.
IX and Physical use the existing exact path (`op_eqb` compares `group`;
`PhysicalKeys.heading_op` derives its heading; Physical `group` erases to RA′
`group`, as the Rust `erase`, cq-physical-lowering/src/lib.rs:431).

Theorems (closed): `Group.group_bridge` (groups of rows = groups of their
tuples when the heading lies in the columns), `NormalizeSound.normalize_g_sound`,
`GroupValidate.validate_grouped_sound`
(`RA.answers_den p t <-> gate q /\ ganswers (CQ.answers_den q) kp gh t`),
`SurfaceConcrete.validate_nform_sound`, `normalize_any_sound`; the statements
of `Tokens.validate_tokens_sound` and `PhysicalTokens.validate_physical_tokens_sound`
are unchanged and now cover grouped surface programs.

### Results (run 2026-12-02)

* `cargo xtask certify --tpch`: see "TPC-H kernels": default module 6/0/23
  kernels (5/0/24 before), 15 accepted queues per pipeline (9 before) in all 13
  pipelines, encoder and token paths agree, physical verdicts equal. Newly
  accepted grouped queues: `retail_h11` 2 (`sum`, computed body `let`), 3
  (global `sum`), `retail_h12` 2, 3 (`sum(one)` over a hoisted capture),
  `retail_h13` 1 (`count()`), `retail_h15` 2 (global `max`, `Option`).
* `cargo xtask certify --all`, default and the 12 planner variants: 56 / 0 / 2
  on every pipeline and all three paths, as before (the catalog's aggregate
  cases use the `aggregate!` extension, rows CQ only); paths agree.
* `certify/validate.sh 20`: 1275 of 1275 plans accepted (85 sources × 15
  planners; before: 1230, the 3 aggregation sources × 15 out of fragment); no
  rejection, timeout or malformed input; every accepted plan's `eval-ra`
  (now executing `group`) equals `eval-cq` (grouped interpreter); every token
  text reads as its document.
* Mutation spot-checks on grouped RA′ payloads, all rejected: `count()` ->
  `sum(order_key)`; key list dropped; `sum(value)` -> `sum(quantity)`; a
  valuation column projected away; `max` -> `min`; `sum(one)` -> `count()`; an
  extra key; output columns swapped; the `one` capture dropped. Accepted,
  correctly: grouping the unprojected bind (same heading as the valuation).

### Findings

1. **No tex rule for grouped heads or RA′/Physical `group`** (above;
   ir_physical.tex:8-13 also omits `group`, used at :25, :196, :220).
2. **Overflow.** The core spec is silent on `sum` overflow; the extension says
   "overflow denotes bottom" (cq-ext-aggregate lib.rs:35), the GPU fold checks
   overflow (GPU-GroupGridFold), the CPU realisation uses `+=`
   (operators.rs:101): a panic in debug builds, wrapping in release builds.
   Model: exact `Z` sum (a debug panic is outside the totality premise;
   wrapping addition is associative and commutative, so release equals the
   exact sum whenever it fits the type). An overflowing release sum is not
   modelled.
3. **Capture-only keys on empty input.** The realisation emits no row (the
   key list is not empty, operators.rs:137-160); the testkit Physical oracle
   drops capture keys first and then inserts the empty global group, one row
   (testkit/cq-testkit/src/physical_semantics.rs:259-277). The model follows
   the realisation. The same oracle cannot encode an empty extremum (`None`).
4. **IF-Capture versus a global group.** A-Capture hoists a top-level closed
   `if` into a capture gate even for grouped heads (normal.rs hoists before the
   grouped branch); the gate removes the whole answer (cq-print lib.rs:207-212),
   whereas written order gives the one global row (`count() = 0`). A keyless
   group with a hoisted `if` capture is refused by `normalize_g` (out of
   fragment); with keys the two agree.
5. Capture keys are not RA′ heading columns (lib.rs:277-286); the model also
   binds them in the group's row, which no output can observe.

## Below RA′: IX and Physical (`theories/IX.v`, `Physical.v`, `PhysicalValidate.v`, `PhysicalKeys.v`, `parser/PhysicalTokens.v`)

The validation now continues below the plan pass: the index pass
(`passes/cq-index-policy`, IX) and the physical lowering
(`passes/cq-physical-lowering`, plus any authored `physical = [..]` rewrites).
`certify physical-validate-tokens CQ RA IX PHYSICAL` reads the four observer
payloads of one queue: the `cq`, `relational_plan`, `index_requirements` and
`physical` boundaries of `resolve_prefix` (facade/cq-stage/src/lib.rs:845-854).
`physical` is observed after the lowering and the authored Physical rewrites.
Exit codes are as for `ra-validate-tokens`. The validation is done stage by stage:

1. RA′ against the surface CQ (`Concrete.ra_validate`, as `validate_tokens`).
2. IX against RA′: `PhysicalValidate.ix_validate`.
3. Physical against IX's RA′ program, the lowering's input
   (passes/cq-physical-lowering/src/lib.rs:52-163):
   `PhysicalValidate.physical_validate`.

A rejection names its stage. On acceptance, stdout reports for each stage
below RA′ whether its RA′ program was accepted as syntactically equal to its
input (`exact`) or by equivalent normal forms (`normal forms`). This is a
diagnostic (`exact_plan`), not part of any theorem.

### Semantics, from the spec

* **IX** (`IX.v`): `ir_ix.tex:32` says $\llbracket A,D\rrbracket_{IX}=\llbracket A\rrbracket_{RA}$: demands
  add no meaning. `IX.answers_den` is `RA.answers_den` of the IX program's
  RA′ program. The demands are read and kept as syntax.
* **Physical** (`Physical.v`): `ir_physical.tex:335-341` says the meaning is the
  erasure to RA′. Probe and merge are natural joins, semi is a semijoin,
  point and range are selections. Modes and canon flags are dropped, and union
  and anti keep their origins; anti also keeps its explicit columns.
  `Physical.erase` is that map, and it is the same as the Rust
  `cq_physical_lowering::erase` (lib.rs:396-458). `Physical.answers_den p` is
  `RA.answers_den (erase p)`. The `return canon`/`return dedup` obligation is
  answer dedup (PH-HeadDedup, ir_physical.tex:130-132), which adds no meaning
  for sets (denotation.tex:37).
* **Keyed reading** (`PhysicalKeys.v`): erasure ignores the key list `K` of
  `probe`/`merge`/`semi [K] l, r`, but execution probes an index of `r` on
  `K` (finding 1 below). `keyed_answers_den` is the reading in which
  `probe`/`merge` pairs the rows that agree on `K` and merges them, and
  `semi` keeps the left rows that agree on `K` with some right row. Every
  other operator keeps its erasure.

### Validators

* `plan_equiv_reason ref cand` (generic host) first checks that declarations,
  captures and head are equal. It then accepts the candidate if it is
  syntactically `ref` (`plan_eqb`, which is the exact-erasure equality the
  Rust correspondence check requires, correspondence.rs:12-27), or if the
  head-projected normal forms of the two plans (`Symbolic.sym_plan`) are
  equivalent by `Validate.nf_equiv`. The second path covers rewrites that
  reorder or add definitions.
* `ix_validate ra x` is `plan_equiv_reason ra (ix_plan x)`.
* `physical_validate ra ph` is `plan_equiv_reason ra (erase ph)`, and then
  `PhysicalKeys.keys_check`. `keys_check` derives every result's heading from
  the erased program (`heading_op`: rename targets, join union, project
  filter, bind cons, equal union arm headings). It then checks PH-H-Keys
  (ir_physical.tex:59-65): every probe/merge/semi key is, as a set, exactly
  the common heading of its two operands.

### Theorems (closed; `check.sh` now: `84 of 84 results closed`, with section "Aggregation")

* `PhysicalValidate.plan_equiv_sound`: for any host with free-variable
  preservation and a sound payload equality, if
  `plan_equiv_reason p q = None` then for every `db params t`,
  `RA.answers_den q t <-> RA.answers_den p t`.
* `PhysicalValidate.ix_validate_sound`: if `ix_validate ra x = None` then
  `IX.answers_den x t <-> RA.answers_den ra t`, for all `db params t`.
* `PhysicalValidate.physical_validate_sound`: if `physical_validate ra ph = None`
  then `Physical.answers_den ph t <-> RA.answers_den ra t`, for all `db params t`.
* `PhysicalValidate.physical_validate_keyed_sound`: the same for
  `PhysicalKeys.keyed_answers_den ph`.
* `PhysicalKeys.heading_sound_op` / `heading_sound`: every row of every
  result has exactly the derived heading as its domain.
  `PhysicalKeys.keyed_erasure`: if `keys_check [] (ph_defs p) = None` then
  `keyed_answers_den p t <-> Physical.answers_den p t`.
* `Text.read_ix_sound`, `Text.ix_meaning_unique`, `Text.read_physical_sound`,
  `Text.physical_meaning_unique`, and `Grammar.ix_text_correct/complete`,
  `Grammar.physical_text_correct/complete`. These are as for RA′ and CQ:
  an accepted reading is the text's unique meaning in the grammar.
* `PhysicalTokens.validate_physical_tokens_sound`: suppose
  `validate_physical_tokens cq ra ix ph = inl None`. Then the four texts have
  meanings `s`, `p`, `x` and `e`. For every database with
  `db_wf (sinputs s) db = true`, every parameter row on which the host-once
  captures evaluate, and every tuple `t`, each of `RA.answers_den p t`,
  `IX.answers_den x t`, `Physical.answers_den e t` and
  `PhysicalKeys.keyed_answers_den e t` is equivalent to
  `sanswers_den s t`: **surface CQ text, Physical text accepted ⇒ Physical
  answers = surface CQ answers**, both in the spec's erasure meaning and in
  the keyed reading.
* `Physical.answers_sound`: the RA′ interpreter on the erasure computes the
  Physical meaning.

### Token text

`parser/Grammar.vy` has two new start symbols, `ix_text` and
`physical_text`. They follow the syn `Parse` impls of
cq-lang-ix (`Program`, `IndexDefinition`, `Supply`; lib.rs:40-96, 282-296)
and cq-lang-physical (`Program`, `Body`, `Definition`, `Mode`, `Operator`,
`Union`, `Keyed`, `Choice`; lib.rs:72-377). The shared operators (unit,
rename, select, guard, bind, project) use the RA′ productions
(`shared_op`). No decoder is needed: the text is read directly. `Raw.v`
(`lower_ix`, `lower_pop`, `lower_physical`) reuses the RA′ readings. The
grammar is still LR(1) with no conflicts, and MenhirLib checks it as before.

Lexer additions:
* The Physical/IX keywords `physical indexes stream pipe canon exists probe
  merge semi point range first smallest eager lazy any all fused consumer
  canonical dedup` have their own tokens and are still names everywhere.
  The exception is where syn peeks the keyword before an identifier: the
  first definition cannot be named `consumer`, the returned result cannot be
  `canon`/`dedup`, a union's first operand cannot be `any`/`all`/`fused`,
  and after a witness it cannot be `fused`. syn reads all of these as the
  keyword.
* `return` and `const` (Rust keywords, previously `KEYWORD`) have their own
  tokens.
* The CQ grammar now accepts an optional `declared_evidence "<json>" { .. }`
  after `struct X;` (cq_syntax::declared_evidence; lib.rs:111 of
  cq-lang-cq) and discards it. Dataset evidence has no meaning
  (ir_vo.tex:250-253). `declared_evidence` is no longer a name.

### Results (`cargo xtask certify --all`, run 2026-12-02)

The 58 catalog cases, with the default pipeline and the 12 planner variants
of "Real compiles". `physical` is the new column of `summary.tsv`
(`physical_verdict physical_reason`). Per queue, `stages.tsv` records the
acceptance path.

| Pipeline | Physical accept | reject | out of fragment | observation failure |
|---|---|---|---|---|
| default | 56 | 0 | 2 | 0 |
| each of the 11 `cq_planners::order(..)` variants | 56 | 0 | 2 | 0 |
| `passes::plan(no_reduce)` | 56 | 0 | 2 | 0 |

* Totals: 754 case verdicts, 728 accept, 0 reject, 26 out of fragment. The
  26 are `correlated_exists`/`correlated_scalar`, which fail at the `cq`
  payload as before. This is 767 accepted queues; recursion cases have two.
* All 767 accepted queues take the `exact` path in both stages. IX's RA′
  program is syntactically the `relational_plan` payload, and the Physical
  erasure is syntactically IX's RA′ program.
* The RA′ token-text and encoder columns are unchanged (56/0/2 on every
  pipeline, no disagreement).
* `validate.sh 20` after the lexer and grammar changes: 1230 of 1230 plans
  accepted, and every token text reads as its document (1230 of 1230), as
  before.

**Rejections: none**, so there is nothing to classify on the catalog.

**Authored Physical rewrites** (a scratch observer with the catalog's
`compile!` invocations, run 2026-12-02, not part of the xtask). This
exercises the normal-form path and the keyed operators the default lowering
does not emit:

| `pipeline { .. }` | accept (exact / normal forms) | reject | out of fragment | observation failure |
|---|---|---|---|---|
| `plan = order(written, fine); physical = [canon_prefixes, smallest_intersections]` | 59 (51 / 8) | 0 | 2 | 0 |
| `physical = [canon_prefixes, lazy_semijoins, merge_joins]` | 59 (59 / 0) | 0 | 2 | 0 |
| `physical = [build_host_reads]` | 59 (59 / 0) | 0 | 2 | 0 |

* `smallest_intersections` moves independent definitions ahead of a
  smallest chain (ir_physical.tex:265; `check_rewrite` lets definitions
  commute in dependency order, lib.rs:1573). The erasure is then not
  syntactically IX's RA′ program. The eight such queues (`barbell`, `cycle-4`,
  `loomis-whitney-4`, `retail_d72_inner`, `retail_h05`, `retail_h09`, `spade`,
  `triangle`) are accepted by normal forms.
* `retain_streams` and `hoist` need explicit result names and fail to compile
  without them, so they are not covered.
* Operators covered by these runs: `probe first|smallest`, `merge`,
  `anti eager|lazy`, `range select`, `union [fused]`, `let canon`,
  `let rename`.

**Mutation spot-checks** on observed Physical payloads, all rejected:
* swapped anti operands (`stacked_antijoin`);
* a probe reading the wrong right operand (`triangle`);
* swapped rename targets (`triangle`);
* a changed project list (`correlated_parameter`);
* `>` turned into `>=` in a range select (`correlated_parameter`);
* the probe key `[y]` turned into `[]`, `[x, z]` into `[x]`, and `[y]` into
  `[y, x]` (`triangle`; keys_check: "key is not the common heading of its
  operands").

Accepted, correctly: `probe first [y]` turned into `merge [y]`, and a mode
changed from `pipe` to `let canon`. Neither changes the meaning.

### Trusted base delta

**Leave the trusted base** for every accepted queue:
* the index pass (`cq-index-policy`);
* the physical lowering (`cq-physical-lowering`), together with its
  correspondence check and the Rust `erase`;
* the authored Physical rewrites (`cq_rewrites` physical registry) and
  `cq_lang_physical::check_rewrite`;
* the PH-H-Keys part of the Physical contract.

**Added to the trusted base:**
* the observation of the two extra boundaries (`resolve_prefix`, the
  determinism of the index pass, the lowering and the rewrites);
* the Rocq specification of the two new texts (`Lexer.v` keywords, the
  `ix_text`/`physical_text` rules of `Grammar.vy`, `Raw.v`'s `lower_ix`
  and `lower_physical`);
* the meanings `IX.v` and `Physical.v` (erasure, from the spec) and the
  keyed reading of `PhysicalKeys.v`.

**Still not certified:** what the erasure drops: modes, `canon`/`dedup`
placement, `any`/`all` witnesses, `fused` prefixes, `lazy`/`eager` and
`first`/`smallest` choices. These are execution obligations that Structures,
Sequence and the printer realise; they are not certified.

### Findings

1. **The Physical meaning ignores the join keys.** ir_physical.tex:335-341
   erases `probe [K] l, r` to `natural_join l with r` for every `K`, and the
   Rust `erase` does the same. Execution probes on `K`. An erasure-only
   validator accepted `probe first [] r0, r1` in `triangle`, a cross product
   at run time. PH-H-Keys (ir_physical.tex:59-65,
   `cq_lang_physical::contract::check`) is what makes keyed reads natural
   joins. certify now checks it (`keys_check`) and proves the keyed reading
   equal to the erasure (`keyed_erasure`). No observed compile violates it.
2. **The tex Physical grammar omits captures.** ir_physical.tex:6 is
   `physical { Decl* Fact* Def* return .. }`, but `Body` carries the
   host-once captures between the declarations and the facts (lib.rs:85-86,
   125). The reader follows syn.
3. **Choices are not tied to operators in syn.** The tex grammar writes
   `probe [first|smallest]`, `merge [K]` and `semi [eager|lazy]`.
   `Keyed::parse` (lib.rs:342-377) accepts any of the four choices on any
   keyed operator, anti included. The crate doc grammar (lib.rs:9-18) still
   lists `Mode ::= "pipe" | "let"`, without `exists`, and omits `anti`,
   `union` and `group`. The reader accepts what syn accepts, and the meaning
   drops the choice.
4. **IX keeps the RA′ program unchanged** (ir_ix.tex:4), as stated. On every
   observed queue, IX's RA′ program is syntactically the `relational_plan`
   payload.
5. **Concurrent catalog runs are not isolated.** `cargo xtask certify --all`
   regenerates `target/mini-linq-certify/observer/src/bin` and names binaries
   `<case>--p<index>--<boundary>`. Two concurrent runs with different
   pipeline lists therefore share and delete each other's sources. One run
   here got 600+ observation failures this way. It also got one mixed queue:
   `surface_self_join`'s `relational_plan` came from the default pipeline
   and its IX from `order(written, coarse)`. That queue was still accepted,
   correctly, by normal forms, since both plans are valid for the CQ. A
   mixed pair can never be accepted wrongly, but the reported verdicts are
   then not about one compile. Do not run two catalog certifications at once.

## Strings and code domains (`theories/Domain.v`)

String and character values and dictionary-coded columns
(`c : T in [id] (D)`, ir_cq.tex:11, 29-32) are in the fragment. The surface
CQ and its meaning stay over **logical** values; the compiled plans run over
**stored** values, which are codes at code-domain columns. One verified pass,
A-Domain (`Domain.adom`, the Rocq counterpart of
`languages/cq-lang-cq/src/domain.rs`, run after the normaliser as
normal.rs:169-174 runs it), is the only step that crosses from logical to
stored values, and it is the only step that uses any codec law.

### Values and syntax

* `VStr s` and `VChar s` hold the value's UTF-8 bytes and compare
  byte-lexicographically (`RustFragment.str_leb`): Rust's `Ord` for `str`
  is byte order, and UTF-8 byte order is code-point order for `char`.
* The lexer reads string and character literals with their escapes
  (`Lexer.lex_string`, `lex_quote`); raw and byte strings stay out.
* A column's domain is keyed by the text of `D` printed canonically
  (`Raw.rx_key`; the encoder's `domain_key` prints the same text). The
  compiler identifies a domain by its interned id, which
  `cq_syntax::intern_domains` assigns by the same spelling
  (languages/cq-syntax/src/lib.rs:250-297).
* An A-Domain capture `domain k : T in [id] (D) = f(e)` is the payload
  `PDomain k D f e`. The concrete host reads its value from the reserved
  host name `domain k` (`RustFragment.dslot`): the code is the host's,
  computed by `::cq_storage::domain::f(&(D), &(e))`
  (languages/cq-syntax/src/capture.rs:123-136).
* An A-DomainLiteral (a literal at a code-domain column of a positive atom,
  passes.tex:86-88) is the closed atom argument `AClosed e` of CQ_NF
  (`CQ.atom_arg`), the reference to its exact code capture: RL-Occurrence
  writes it as the rename constant `@(k)` (passes.tex:897-899).

### Trusted laws

The codec is a record `codec V := { c_present : string -> V -> Prop;
c_code : string -> dfun -> V -> option V }` (per domain key: which logical
values the dictionary holds, and `exact`/`lower`/`upper`). It is not an
axiom: every theorem below takes it as an argument, with these premises.

| Premise (`Domain.v`, `SurfaceConcrete.v`) | Statement | Realised by | Status (`runtime/verify.sh`) |
|---|---|---|---|
| `exact_law` | for a present `x`: `exact(x) = exact(v) ⇔ x = v` | an absent `v` gets a code no stored value has (`StringCode::MAX`, io/cq-load/src/intern.rs:34-107) | proved for `StringDictionary`'s algorithm at every size (Verus `codec_laws.rs`), assuming std's `binary_search_by`/`partition_point` contracts and at most `u32::MAX` values (the interner asserts it); real code checked by Kani for one value, any seed (`string_dictionary_laws_len1`, `string_dictionary_empty`) |
| `lower_law` | for a present `x`: `x < v ⇔ exact(x) < lower(v)` | runtime/cq-storage/src/lib.rs:202-205 | proved, as `exact_law` |
| `upper_law` | for a present `x`: `x ≤ v ⇔ exact(x) < upper(v)` | runtime/cq-storage/src/lib.rs:202-205 | proved, as `exact_law` |
| `stored C (sdoms s) decls L S` | each declared relation of the stored database `S` holds exactly the column-wise encodings of the tuples of the logical database `L` (codes at domain columns, the value elsewhere) | the loader's dictionaries, one per key | trusted; only the dictionary half (`StringDictionary::encode` returns `exact` of each row) is checked, by Kani for one row (`string_dictionary_encode_is_exact_len1`) |
| `host_codec C caps params` | in the run, the host's value at `domain k` is `C`'s `f`-code of the operand's value | `::cq_storage::domain::{exact,lower,upper}` | trusted (the captures call these forwarders; the Kani codec harnesses call the same functions) |

The order law of finding 1 below (`OrderedCodeDomain`: code order is value
order on present values) is proved with them for `StringDictionary`. The GPU
code domains (`DictionaryDomain`, `KeyDomain`, `Domain` in `experiments/gpu`)
are not covered: they build only with the CUDA crates. `DictionaryDomain` and
the `Sorted` test domain run the algorithm of the Verus proof.

The order laws are needed only for `lower`/`upper` captures (the compiler
emits them for ordered comparisons with a closed operand); `exact_law` alone
covers equality, `!=` and memberships.

### Theorems (closed; `check.sh`: `91 of 91 results closed`)

* `Domain.adom_sound`: if A-Domain turns `q0` into `q1` with answer domains
  `od`, then for every lawful codec, every `S` that stores `L`, and every run
  whose generated captures evaluate to the codec's codes,
  `CQ.answers_den S q1 t ⇔ ∃ t', CQ.answers_den L q0 t' ∧ enct C od t' t`.
  `adom_captures` (same gate) and `adom_dcaps` (the generated captures)
  connect it to the concrete host.
* `SurfaceConcrete.ra_validate_surface_sound`, and with it
  `Tokens.validate_tokens_sound` and
  `PhysicalTokens.validate_physical_tokens_sound`, now read: for every lawful
  codec `C`, every logical database `L` of the declared widths stored as `S`,
  and every parameter row on which the captures evaluate with `C`'s codes,
  the RA′ (IX, Physical) program run over `S` has exactly the encodings, by
  `surface_out_doms s`, of the surface answers over `L`. Without code
  domains `enct` is equality and `stored` says that `S` holds the tuples of
  `L`, which is the former statement.

### What A-Domain accepts, and what it leaves out

Accepted (as the Rust pass translates them, domain.rs:137-446): variables at
code-domain columns, which then range over codes; literals at such columns
in atoms and negations (exact code captures); `where` comparisons and
memberships of a coded variable with a literal or closed operand (`==`/`!=`
with `exact`, `<`/`>=` with `lower`, `<=`/`>` with `upper`, a membership as
a disjunction of `exact` equalities); equalities and `!=` between variables
of the same domain. Head variables of a code domain are answered as codes
(`surface_out_doms`).

Out of the fragment (`NErr`, a verdict "out of fragment", never an accept):
* an **ordered comparison between two variables of one code domain**
  (finding 1 below);
* a comparison of variables of different domains, or of a coded variable
  with an uncoded one;
* opaque Rust (`if`, `let`, `for`, computed arguments) reading a coded
  variable, and a `let`/`for` binding one;
* a grouped head over coded variables (any coded variable among the
  valuation's columns; finding 2);
* an authored `domain` capture in the surface program.

### Results (run 2026-12-02)

Before = the previous certify (`certify-baseline.exe`) on the same payloads.

| Run | Before | After |
|---|---|---|
| `cargo xtask certify --all`, default + 12 planner variants (754 case verdicts) | 728 accept / 0 reject / 26 out | 728 / 0 / 26 (the catalog has no code domain) |
| `cargo xtask certify --tpch`, authored pipeline, kernel configurations (summary.tsv) | 69 accept / 251 out | 191 accept / 129 out |
| same, module `default` only (29 kernels) | 6 accept / 23 out | 16 accept / 13 out |
| same, distinct queues (`physical-validate-tokens`, both certify builds on the identical payloads) | 72 accept / 149 out | 145 accept / 76 out; no queue changed from accept, none rejected |
| `cargo xtask certify --tpch`, 12 planner variants, kernels (module `default`) | each variant 6 accept / 22 out (28 kernels; earlier tree) | each variant 16 accept / 13 out (29 kernels) |
| same, distinct queues of the 12 variants (both certify builds on the identical payloads) | 124 accept / 245 out | 221 accept / 148 out; no queue changed from accept, none rejected |
| `validate.sh 20` | 1275 / 1275 | 1275 / 1275 accepted; token text = document 1275 / 1275 |
| `diff.sh 100` (1000) | 1093 / 1093 at 1000 seeds (earlier tree) | 294 / 294 (1194 / 1194 at 1000 seeds) |
| `certify ra-text-check` on the TPC-H `default` plans with a `domain` capture | — | 122 / 122 token readings equal the encoder's document (same domain keys) |

Newly accepted kernels (module `default`): `retail_h03`, `h05`, `h07`,
`h07_block`, `h08`, `h12`, `h21_positive`, `d19`, `d27`, `d85`. The 76
distinct queues still out of fragment all stop at Rust outside
`RustFragment.v`: method `scaled` (40), `Expr::Call` (26),
`Expr::MethodCall` (6), an `if` expression (4). None stops at a code domain
or a string. **Rejections: none**, so there is no validator incompleteness
or compile bug to classify on these runs.

### Findings

1. **Ordered comparisons of two coded variables rely on an unstated law.**
   `where m < n` with `m`, `n` at columns of one code domain normalises with
   no capture and no `OrderedCodeDomain` bound (domain.rs:224-233 keeps the
   comparison; `check`, domain.rs:478-488, only asks for equal domains), so
   the compiled code compares codes with `<`. That equals the value order
   only if the domain's codes are order-preserving. The contract says an
   ordered comparison on an unordered domain "is rejected by rustc"
   (passes.tex:99-101; runtime/cq-storage/src/lib.rs:213-215): true for a
   closed operand (it needs `lower`/`upper`), false here. Reachability:
   every `CodeDomain` in the repository is order-preserving and implements
   `OrderedCodeDomain`: `StringDictionary` (io/cq-load/src/intern.rs:92-107,
   sorted, `partition_point`), `DictionaryDomain`
   (experiments/gpu/tpch/src/manifest.rs:57-80, sorted), `KeyDomain` and
   `Domain` (experiments/gpu/device-columns/src/domain.rs:56-64, 179-187,
   offset and rank codes), the test `Sorted`
   (runtime/cq-storage/tests/access_laws.rs:224-241), and the `&T`
   forwarding impls (lib.rs:223-237). So no in-repository compile returns a
   wrong answer; a user-defined first-sight interner implementing only
   `CodeDomain` would. The law is relied on and not documented: the
   `CodeDomain` contract (lib.rs:196-211) and A-Domain's text
   (passes.tex:94-101) should state that a variable-to-variable ordered
   comparison on a code domain requires an order-preserving domain, or
   A-Domain should require an `OrderedCodeDomain` witness there. certify
   leaves it out of the fragment.
2. **`min`/`max` over coded variables rely on the same law.**
   `answer(a, max(m)) :- R(a, m)` with `m` coded is accepted by the Rust
   normaliser with no check: the fold runs over codes, and its result is the
   code of the logical maximum only for an order-preserving domain. The same
   reachability holds. certify leaves grouped heads over coded variables out.
3. **Validator incompleteness of the Rust A-Domain (no miscompile).**
   `answer(a) :- R(a, x), { R(a, y), !T(y) } | { R(a, z) };` with `m`
   columns coded fails to normalise: "a capture reads no query variable and
   is written Rust". domain.rs:377-393 checks a negated variable against
   `self.logical` (top-level binders and interfaces), not the branch's
   binders. The same program without domains normalises. The program never
   reaches certify (no payload), so this is a completeness gap of the
   compiler, not of certify.
4. **Storage premise.** certify cannot see the loader: that a column
   declared `in (D)` is stored with the dictionary that `D` evaluates to in
   the captures is the `stored` premise, and that the same spelling of `D`
   names one dictionary within a program is part of it.

### Runtime laws proved (`runtime/verify.sh`)

`runtime/verify.sh` runs the Verus proofs in `runtime/verify/verus`, a
transcription check (the Verus `merge_path` is the production text), and the
Kani harnesses in `runtime/verify/kani` (a separate crate over the public
API). Kani stubs that add to the trusted base: std's slice sorts (replaced by
insertion sort), aHash's seed source and its `folded_multiply` mixing step
(every seed; any deterministic hash satisfies the laws checked). Bounds are
the input lengths CBMC finishes within the per-harness limit.

| Law | Tool | Status |
|---|---|---|
| codec laws and code order (above) | Verus, Kani (1 value) | proved (std search contracts trusted) |
| IX-OrderKey for every in-repo `OrderKey` (15 key types, `StringCode`), `KeyCodec` policies | Kani, whole domains | proved |
| BE-CanonSort / PL-Distinct: `dedup::sort`/`par_sort` return a strictly increasing stream with the input's support (used by `Sequence.v` `canon`) | Verus `canon_sort.rs` | proved (std `sort_unstable_by`/`dedup_by` contracts trusted) |
| `SortedRun` provider law: run invariant and `range(slot(k))` = exactly k's positions in input order; offset width never overflows | Verus `sorted_run.rs`; Kani 1 pair | proved (std `binary_search`, stable sort trusted) |
| `RunRows::merge` (radix maintenance merge): `merge_path` co-rank unique, tiles stitch into one stable merge | Verus `merge_path.rs` | proved |
| RT-Translate and block pruning (point, window, membership; all widths, bases) | Kani, all 64-bit values | proved |
| routing range `route_index(k, P) < P`; disjoint key count overflow | Kani, all values | proved |
| membership law of `DenseMembership`/`AdaptiveMembership` (budget 2^24) and `HashSet` | Kani, 1 key | bounded |
| BE-Code for `sequence::Dense` | Kani, up to 4 values | bounded |
| `Packed` canon (PL-PackedCanon), prefix-ordered canon (BE-CanonOrdered), `merge` co-iteration, `HashIndex` lookup and batched probe, `BTreeMap` provider, rank directory, `RadixRun` lookup/merge (f64 spline), `AdaptiveKeySet`, `AttachedDenseMembership`, sharded routed lookup | Kani | **not established**: at 1-2 input rows CBMC (Kani 0.68) exceeded 9 GB or 20-30 min, so these harnesses are not in the default set |
| RT-ScanCodec, Rayon task joins, hashbrown for arbitrary hashes, the loader (`db_sets`, `stored`) | – | trusted |

No law checked turned out false.

## Structures and Sequence (`theories/Sequence.v`, `SequenceValidate.v`, `parser/SequenceTokens.v`)

The validation now reaches the `grade` boundary (D5): the graded Sequence
program, the last stage before the printers. `certify sequence-validate-tokens
CQ RA IX PHYSICAL GRADE` reads five observer payloads of one queue and exits as
`ra-validate-tokens` (0 accepted, 1 rejected, 3 out of fragment). A rejection
names its stage (`structures:` or `sequence:`).

### The `grade` envelope

The `grade` payload is the Sequence carrier's whole stack,
`realization { physical { E } structures { S } sequence { Q } }`
(`cq_stage::Sequence::program_tokens`, facade/cq-stage/src/realization.rs).
Before this change it was only `sequence { Q }`, which names Physical results
without carrying them. The envelope:
* adds no dialect vocabulary (DIA-Zero). It is the carrier's
  `to_token_stream`, which already prints every stage it holds;
* is used only on observe paths. Passes still receive
  `start_with_context(target.to_token_stream(), ..)`.
  `tools/expanded_gate.py --baseline HEAD --targets all` reported 46 of 46
  catalog expansions identical (0 hunks).

The xtask observes `grade` alongside `index_requirements` and `physical`
(`STAGE_BOUNDARIES`). `summary.tsv` gains `sequence_verdict sequence_reason`.
A failure to observe `grade` affects only the sequence column.

### Meaning, from the spec

* **Structures** (`base_check`). The meaning of a Structures program is that
  of its Physical program (ir_structures.tex:736-740; Rust lib.rs:1814-1822).
  So Structures is validated by checking that the stack's Physical `E` is the
  observed `physical` payload. They must have the same erasure (`plan_eqb`),
  the same names, canon flags and return flags, and the same modes. The one
  exception is that `pipe` may become `let` on a host rename, which is
  catalog retention (cq-lang-structures lib.rs:1859-1956).
  `base_check_sound`: the two programs have the same answers and the same
  `consumer canonical`. Only one part of Structures is read, the canonical
  references `r canon = rows | host | [K]` that BE-CanonUnique needs. Provider
  declarations, reads, `stage` and `output_consumer` carry no meaning here.
* **Sequence** (`Sequence.v`). A term denotes the streams a realization may
  produce: lists of rows, as the relation `run t l`. Its support is the
  front-end set, and its multiplicity is what duplicate-freeness (D1) is
  about. The equations, one per constructor:
  * `rows r`: the rows of Physical result `r`. A host rename's scan enumerates
    the stored tuples once each, renamed (PH-UniqueInput,
    ir_physical.tex:334-342). `unit` has at most one row.
  * `map r t` / `compact r t`: the Kleisli composite of the row path from
    `t`'s result to `r` (backend_ir.tex "Map and compact", :141-218).
    `compact r (lookup b [K] t)` is the membership filter of the Physical
    semi/probe/anti `r`: the rows of `t` with (without, for anti) a partner.
    For a probe these rows lack `b`'s columns outside `K`, which `r` has
    (section "Dead columns of a membership compact").
  * `flatten (lookup b [K] t)` (BE-Bind): each row merged with every row of
    `b`'s build stream that agrees with it on `K`. The build stream
    (`build_run`) is the stream of the earlier definition named `b` when there
    is one (the record a `let` result's definition stores), otherwise
    `rows b`.
  * `group r t`: one row per distinct key of the stream, aggregated over the
    stream. It equals RA′ `group` when the stream is distinct (`Group.v`).
  * `canon t`: BE-CanonUnique (backend_ir.tex:267-272). A distinct-row build
    happens where the canonical reference executes one: a `host` reference,
    or `rows` of a `let` result, on a flat stream. It also happens on a
    `partition_k` of such a stream with a `rows` reference: each part is
    deduplicated, and equal rows have equal keys, so they share a part
    (BE-KeyPartCanon, contract.rs:1389-1415). Elsewhere `canon` may pass the
    stream through or deduplicate it.
  * `store t`: the same stream. `store canon t` may publish a distinct record
    (BE-CanonPublished, :274-278).
  * `tile` and `partition_k`: a permutation of the stream. `flatten` of such
    a level, possibly under `canon`, is the same stream (BE-Offsets). Row
    operators and `group` read the rows whatever the level: a `group` over
    tiles folds per part and merges once (BE-GroupPartial). `choose`: any
    arm. `union`: concatenation.
  * `fold` (D2) and an unflattened `lookup` have no meaning, so they are out
    of the fragment.

  `seq_answers`: the printed list is the head projection of a run of the
  final definition (deduplicated under a recorded head dedup, PH-HeadDedup),
  or empty when an `if` capture is false. `graded`, `evidence`,
  `representation` and `output count|rows` are not meaning
  (backend_ir.tex:420-423).

### Validator (`SequenceValidate.seq_validate`)

`stands D t` computes the Physical result a term stands for (the erasure of
sequence-meaning.md §3.4) and whether it is flat. `chk` checks every
definition in order. It returns whether its stream is proved distinct, and
the stream's dead columns: the columns of its result that the stream lacks.
* `map`/`compact` must be a row path of single-input operators, none of which
  reads a dead column. A semi or anti step may be on the path (section "Semi
  and anti steps on a row path").
* `compact (lookup ..)` must be the Physical membership read of `r`: the same
  input, provider and key set, with the key equal to the common heading. For
  a `probe`, the provider's columns outside the key become dead.
* `flatten (lookup b [K] t)` must be a Physical probe or merge of `t`'s result
  and `b` on `K`, with `K` the common heading (PH-H-Keys).
* `group` must read a distinct stream of its Physical input, with no dead
  column.
* `choose` arms must all stand for one result.
* `union` arms must be the operands, in order, of a Physical union.

Every reader of a stream must avoid its dead columns (section "Dead columns
of a membership compact").

`seq_check` requires the final definition to stand for Physical's returned
result (BE-Output). It then requires one of three things: a head dedup is
recorded, the program is `consumer canonical`, or the final stream is
distinct and its heading, without the dead columns, lies in the head. The
head must read no dead column.

Distinctness is derived from the following:
* full host renames over set relations (`db_sets`);
* `unit`;
* an executed `canon`;
* `group`;
* injective path operators: select, point, range, guard, semi, anti, a scalar
  bind of a new column, and a project that keeps every live column of its
  input;
* membership filters;
* `flatten` of a distinct input with a distinct build stream.

### Theorems (closed; `check.sh`: `117 of 117 results closed`)

* `SequenceValidate.chk_sound`, `build_sound`, `seq_check_sound`: under the
  invariant that every earlier definition stands for its result, every run
  of an accepted term has the support of the Physical result it stands for,
  without the term's dead columns, and it is distinct when `chk` says so.
* `SequenceValidate.seq_validate_sound`: suppose the host `H` has
  free-variable preservation and `seq_validate H P F Q = None`. Then for
  every database of sets (`db_sets`) with the declared widths (`db_wf`),
  every parameter row and every printed list `ts` with
  `seq_answers P F Q params ts`: `t ∈ ts ↔ Physical.answers_den P params t`,
  and `ph_consumer_canonical P = false → NoDup ts`. The statement is the
  same as before dead columns.
* `Text.read_grade_sound`, `Text.grade_meaning_unique`, and
  `Grammar.grade_text_correct/complete`: an accepted reading is the unique
  meaning of the `grade` text.
* `SequenceTokens.base_check_sound`, as above.
* `SequenceTokens.validate_sequence_tokens_sound`: suppose
  `validate_sequence_tokens cq ra ix ph grade = inl None`. The five texts
  have meanings `s p x e (pe, F, Q)`. Take any lawful codec, any logical
  database `L` stored as `S`, with `S` a database of sets of the declared
  widths, any parameter row on which the captures evaluate with the codec's
  codes, and any answer list `ts` the graded program prints. Then `ts`'s
  elements are exactly the encodings of the surface CQ's answers, and `ts`
  has no duplicates unless Physical records `consumer canonical`:
  **surface CQ text, graded Sequence text accepted ⇒ printed answers =
  surface CQ answers, duplicate-free (D1)**.

### Semi and anti steps on a row path

backend_ir.tex "Map and compact" lets a `map`/`compact` row path cross every
Physical operator that reads one row stream. A semi or anti step is one of
them, because its right operand `b` "is closed over through the provider
read the checker records, not streamed". Its row function keeps the row
when `⟦b⟧` has a partner (semi) or lacks one (anti). GPU Sequence runs
such paths as membership lookups (commit 7612878d), for example
`map checked flatten tile 1024 items 4 Edges` with
`checked = semi [a, c] l, s`. Before this, `seq_validate` rejected them:
"`checked` is not a row path of single-input operators".

* **Meaning** (`Sequence.v`, trusted). `path_input` admits `semi` and
  `anti`, with the left operand as the input. `rowfn` keeps the row:
  * `semi`: when some row of the Physical result `b` is compatible with it,
    RA-Semijoin's test;
  * `anti`: when no row of `b` agrees with it on the anti's columns,
    RA-Anti's test.

  The realization tests the semi's Physical key. That is the same test when
  the key is the common heading (PH-H-Keys), so the validator requires this
  for every semi step on a path (`path_keys`). An anti's columns are its key,
  so the two tests are the same by definition.
* **Validator.** A semi or anti step keeps its row, so it is injective
  (`inj_op`). It reads a dead column when a semi's input has dropped a
  column of `b`'s heading, or an anti's columns include a dropped column
  (`avoids`).
* **Proofs.** `rowfn_den` (each step's row function is the RA meaning of its
  Physical result), `rowfn_same`, `rowfn_inj`, and `rowfn_drop` through
  `compat_drop`/`agree_drop`. The statement of `seq_validate_sound` is
  unchanged.

**Results (run 2026-12-02).**
* The four GPU fixtures (`membership_semi_map`, `membership_anti_map`,
  `membership_semi_select`, `membership_anti_select`) are now accepted by
  `gpucert check`. They were rejected before.
* `membership_lowered`, `two_key_membership_3` and `group_counts` are still
  accepted.
* Mutations of each of the four fixtures' grade text
  (`/data/tmp-targets/deadcols/gpu-mut`), all rejected, with the unmutated
  control accepted:
  * semi key `[a, c]` → `[a]`: "a semi step whose key is not the common
    heading";
  * anti key `[a, c]` → `[a]`, provider `s` → `l`, and semi ↔ anti: "the
    printed answers differ from the Sequence meaning".
* `cargo xtask certify --all` (default): 56 / 0 / 2. `--tpch` (authored
  pipeline, 320 configurations): 272 accept, 0 reject, 48 out of fragment,
  with the Sequence verdict equal to the Physical verdict on every
  configuration (module `default`: 24 / 0 / 5). The fragment grew through
  other work in the tree since the dead-column runs. No new rejection.

### Dead columns of a membership compact

A membership `compact r (lookup b [K] t)` over a Physical `probe` streams the
rows of `t` that have a partner in `b`. The probe `r` has those rows merged
with `b`'s: its heading also has `D`, the columns of `b` outside `K`. The
stream is `r` without `D` (backend_ir.tex, section "Membership compact over a
probe"). The Rust contract still gives the term the meaning `r`
(contract.rs:823-882). That is right only when no later operator reads a
column of `D`. Rust establishes this in Structures with a backward liveness
analysis (`filtered::required_columns`, filtered.rs:8-94, and the coverage
check of STR-E-Filtered, filtered.rs:258-305). certify does not trust that
analysis. It proves the condition again, forward over the Sequence program.

**Invariant.** `chk` returns `(u, X)`: `X` are the dead columns of the
term's stream. The proved invariant for a term that stands for `s` is
`sup_eq l (view s X)`, where `view s X` is the set of rows of `s` with the
columns `X` removed (`drop`), up to `row_same`. `X = []` is the previous
invariant up to `row_same`.

**Where columns die.** A membership compact over a probe adds `D` to its
input's dead columns (`membership_dead`). Semi and anti add none. After every
step, `X` is cut down to the heading of the step's result (`trim`, sound by
`view_trim`). So a dead column that a projection drops is no longer
tracked.

**What a reader must avoid.** Each check below corresponds to one item of
`required_columns`:
* a row-path step (`avoids`): the columns of a select's equalities and
  constraints, the `rust_fv` free variables of a guard or bind payload, and
  a bind's target. A projection reads nothing. `rowfn_drop` proves that an
  operator that avoids `X` commutes with `drop X`, in both directions, from
  the host's free-variable preservation, which is already a premise.
  `path_view` extends this to a whole row path.
* a membership compact: its key, in both streams (`exists_agree_view`).
* `flatten (lookup b [K] t)` (`apart`): a column one side has dropped is not
  a column of the other side. The result's dead columns are the union, by
  `merge_drop`.
* `group`: no dead column, because multiplicity is over complete
  valuations. This is the same as Rust, which requires the group's whole
  input heading. `group_den_sim` moves the group between the stream's
  support and Physical's result up to `row_same`.
* `union` and `choose`: every arm has the same dead columns
  (`conj_res_sound`).
* the answer (`seq_check`): the head reads no dead column. Distinctness
  needs the stream's live heading, not the whole heading, to lie in the
  head.

**Theorems** (all in `check.sh`): `rowfn_drop`, `path_view`, `probe_drop`
(a probe row without `D` is its left row), `memb_char`, `merge_drop`,
`view_trim`, `group_den_sim`, `conj_res_sound`, and the restated
`map_sound`, `membership_sound`, `flatten_sound`, `union_sound`,
`chk_sound`, `seq_check_sound`. `seq_validate_sound` keeps its statement.
`seq_validate` now takes the host, because `avoids` reads `rust_fv`.

**Difference from Rust.** STR-E-Filtered also admits a downstream read of a
constant of `b`'s selection outside `K`, which the printer reconstructs
(`C_b`). certify counts such a column as dead, so a program that reads one
is rejected. No run below needed it.

**Trusted base.** Unchanged. The Sequence meaning of a membership compact
over a probe (`Sequence.run`: the filter of `t`'s rows) was already
trusted, and no Structures fact is read for liveness.

### Token text

`Grammar.vy` has a new start symbol, `grade_text`. Its Physical part reuses
`physical_body` (the `physical_text` rule without `EOF`). The Structures and
Sequence bodies are read as token trees (`vtt`: names, integers, punctuation,
delimited groups, other tokens). `Raw.read_structures` and
`Raw.read_sequence` read them as syn's `Parse` impls do
(cq-lang-sequence lib.rs:681-856):
* constructor spellings are contextual, and a name at a term boundary is a
  reference;
* `choose` guards are dropped;
* tile/store sizes are not read;
* a term deeper than `term_fuel` (1000) is out of the fragment.

The grammar is still LR(1) with no conflicts and checked by MenhirLib.
Lifetimes (`'_`) in Structures read as `OTHERLIT` tokens of a token tree.

### Trusted base delta

**Leave the trusted base** for every accepted queue:
* the Structures passes and Structures planning, together with the Rust
  `cq_lang_structures` contract for meaning;
* Sequence lowering (`cq-sequence-pull`) and the `cq_lang_sequence`
  contract's BE-Output, BE-Bind, BE-Alpha (row paths) and BE-CanonUnique
  obligations, as far as answers are concerned.

**Added to the trusted base:**
* the `grade` observation (`Sequence::program_tokens`, and the round-trip
  test in facade/cq-stage/tests/realization.rs);
* the specification of the new text: the `grade_text`/`vtt` rules of
  `Grammar.vy`, and `Raw.v`'s `read_structures`, `read_sequence` and
  `lower_grade`;
* the meaning `Sequence.v`. This is the printers' realization, made per
  constructor: the T-Pull obligation `supp α(run_M t) = ⟦s⟧`
  (backend_ir.tex:975-991). It includes:
  * the provider law that lookups enumerate exactly the matching build items
    (ir_structures.tex:736-740);
  * the rule that a provider over result `b` is built from the definition
    named `b` when one exists;
  * the printers' canon placement (backend_ir.tex:357-374).

  These are definitions, not axioms.
* the premises `db_sets` (the stored relations are sets: the IO set contract,
  PH-UniqueInput) and `db_wf (ph_decls P)`. They are theorem premises.

**Still not certified:** `fold` (D2), the printers themselves (code
generation), layouts, `graded`/`evidence`/`representation`, the GPU
refinement (`cq_stage::Refinement`), and the order of answers.

### Results (run 2026-12-02, with dead columns)

`cargo xtask certify --all` and `--tpch`, with the default pipeline and the
12 planner variants of "Real compiles". Each was run once, one run at a time.
`sequence` is the `summary.tsv` column. "Before" is the run of this section
before dead columns, with the same payloads.

| Run | Physical accept / reject / out | Sequence before | Sequence after | observation failure, timeout, malformed |
|---|---|---|---|---|
| `--all`, default | 56 / 0 / 2 | 56 / 0 / 2 | 56 / 0 / 2 | 0 |
| `--all`, each of the 12 planner variants | 56 / 0 / 2 | 56 / 0 / 2 | 56 / 0 / 2 | 0 |
| `--tpch`, authored pipeline, all kernel configurations (320) | 191 / 0 / 129 | 166 / 25 / 129 | 191 / 0 / 129 | 0 |
| `--tpch`, module `default` | 16 / 0 / 13 | 14 / 2 / 13 | 16 / 0 / 13 | 0 |
| `--tpch` (module `default`), `order(written, coarse)` | 16 / 0 / 13 | 14 / 2 / 13 | 16 / 0 / 13 | 0 |
| `order(written, fine)` | 16 / 0 / 13 | 15 / 1 / 13 | 16 / 0 / 13 | 0 |
| `order(hypergraph)` | 16 / 0 / 13 | 14 / 2 / 13 | 16 / 0 / 13 | 0 |
| `order(transfer)` | 16 / 0 / 13 | 14 / 2 / 13 | 16 / 0 / 13 | 0 |
| `order(le)` | 16 / 0 / 13 | 16 / 0 / 13 | 16 / 0 / 13 | 0 |
| `order(prefix connected, coarse)` | 16 / 0 / 13 | 14 / 2 / 13 | 16 / 0 / 13 | 0 |
| `order(prefix connected, fine)` | 16 / 0 / 13 | 15 / 1 / 13 | 16 / 0 / 13 | 0 |
| `order(prefix greedy, coarse)` | 16 / 0 / 13 | 13 / 3 / 13 | 16 / 0 / 13 | 0 |
| `order(prefix greedy, fine)` | 16 / 0 / 13 | 14 / 2 / 13 | 16 / 0 / 13 | 0 |
| `order(elimination, coarse)` | 16 / 0 / 13 | 13 / 3 / 13 | 16 / 0 / 13 | 0 |
| `order(elimination, fine)` | 16 / 0 / 13 | 13 / 3 / 13 | 16 / 0 / 13 | 0 |
| `passes::plan(no_reduce)` | 16 / 0 / 13 | 14 / 2 / 13 | 16 / 0 / 13 | 0 |

Authored TPC-H modules, sequence column (accept / reject / out), after:

| Module(s) | Sequence accept / reject / out (before) |
|---|---|
| `advised` | 16 / 0 / 11 (13 / 3 / 11) |
| `built_hash`, `built_radix` | 14 / 0 / 3 each (10 / 4 / 3) |
| `default`, `no_reduce`, `par`, `radix`, `radix_retained`, `transfer` | 16 / 0 / 13 each (14 / 2 / 13) |
| `le`, `le_runs` | 16 / 0 / 13 each (unchanged) |
| `tuned` | 14 / 0 / 1 (12 / 2 / 1) |
| `hypergraph_extra`, `hypergraph_zone`, `step_r`, `step_r_lookups`, `step_r_retained` | 1 / 0 / 0 each (unchanged) |
| `blocks_*` (4), `staged`, `generic_smallest` | 0 / 0 / 1 (`generic_smallest`: 0 / 0 / 2) (unchanged) |

Totals:
* `--all`: 754 case verdicts, 728 accept, 0 reject, 26 out of fragment,
  unchanged and equal to the Physical column. The out-of-fragment verdicts
  are `correlated_exists`/`correlated_scalar`, which fail at the `cq`
  payload.
* `--tpch` authored: 191 accept, 0 reject, 129 out of fragment (before: 166
  / 25 / 129). The Sequence column now equals the Physical column.
* `--tpch` planners: 192 accept, 0 reject, 156 out of fragment (before: 169
  / 23 / 156), again equal to the Physical column.

In every run, a queue that is out of fragment for Sequence is already out of
fragment at the `cq` payload. No queue failed at Structures (`base_check`).

**Rejections: none.** The 48 rejections before dead columns (25 authored, 23
planner configurations of `retail_h04`, `retail_d27`, `retail_h03`,
`retail_h08` and `retail_d85`) all read a membership
`compact r (lookup b [K] l)` of a Physical `probe first [K] l, b` whose
provider has a column outside `K`: `order_date` of `range select ..` (h04,
d27, h03) or `_supplier_region` (h08, d85). They are now all accepted. In
each, the dead column is dropped by the final `canon map` projection and
read by nothing before it. They were validator incompleteness, not compile
bugs: certify had no liveness argument, and its membership read for a
`probe` required the provider's heading to lie in `K`.

**Mutation spot-checks** (`/data/tmp-targets/seqmut`, on observed payloads,
before dead columns):
* Rejected:
  * `store r5` → `store r4` (BE-Output: the final definition stands for
    `r4`);
  * the flatten key `[y]` → `[x]` (no Physical probe reads it);
  * `map r5 r4` → `map r5 r2` (no row path);
  * `flatten lookup` → `lookup` (an unflattened lookup);
  * dropping `canon` from `canon map r4 r3`, or dropping `r4 canon = rows`
    from Structures (`surface_computed_head`: the answer is not proved
    duplicate-free);
  * in the stack's Physical program, `pipe rename` → `exists rename` and a
    changed project list (structures: not the observed Physical program).
* Accepted, correctly:
  * `pipe rename` → `let rename` on a host rename (catalog retention);
  * an extra canonical entry for a result Sequence does not canonicalise;
  * a `tile` or `partition_k` level added under a row path;
  * `canon partition_k [x] (4) ..` in place of `canon ..`
    (BE-KeyPartCanon).

**Dead-column mutations** (`/data/tmp-targets/deadcols`, run 2026-12-02).
Each makes a column that a membership compact drops one that a consumer
reads:
* `retail_h04` (`default` module), with all five payloads edited
  consistently (`live/`):
  * the head also returns `order_date`. Rejected: "the head reads a column
    the final stream has dropped". The same program with
    `r4 = flatten lookup r3 [order_key] r1` in place of the compact is
    accepted.
  * a select `order_date < receipt_date` between the probe `r4` and the
    projection. Rejected: "the row path from `r4` to `r5` reads a column the
    stream has dropped". The flatten control is accepted.
* every `rN = flatten lookup b [K] t` over a Physical probe in the authored
  TPC-H payloads (all modules), rewritten as `rN = compact rN lookup b [K] t`
  so that `b`'s columns outside `K` die (`mutate.py`, `mut-tpch.tsv`). There
  were 518 mutants. In 70 the unmutated queue is already out of fragment.
  Of the other 448:
  * 389 are rejected, every one for a dead-column read: a flatten whose
    other side has the column (183), a membership key (145), a row-path
    predicate or payload (35), `choose`/`union` arms that drop different
    columns (20), the head (6);
  * 59 are accepted. In these, `b`'s non-key columns are read by nothing
    later, for example `_supplier_region` in `retail_h08` `r18` (the shape
    `built_hash` already prints), `order_date` in `retail_h05` `tuned`
    `r7`, and `available` in `retail_d72_inner` `r10`.

### Findings

1. **The Sequence meaning of a membership compact depends on dead columns.**
   `compact r (lookup b [K] t)` over a Physical `probe` stands for `r` in
   the Rust contract (contract.rs:879), although its rows lack `b`'s non-key
   columns. This is sound only together with Structures' liveness analysis.
   backend_ir.tex "Map and compact" stated the membership reading for
   semi/anti only. It now has the section "Membership compact over a
   probe", which gives the probe's stream, its dead columns, and the
   condition that no later consumer reads them. certify proves that
   condition itself (section "Dead columns of a membership compact"). The
   48 rejections it caused are now accepted.
2. **The provider stream of a retained result.** The Rust contract keys a
   result by any definition that stands for it, taking the lexically
   smallest name (contract.rs:399-416). It uses that key for every provider
   over the result (contract.rs:1149-1153). It does not tie the key to the
   stream the provider is built from. certify makes this explicit and
   trusted: a provider over `b` is built from the definition named `b` when
   one exists (`build_run`). That definition must stand for `b`
   (`build_check`). `claw` under `order(hypergraph)` needs it: the provider
   `r5` is the stored `compact` of a set, and before this rule `claw` was
   rejected as not proved duplicate-free.
3. **The `grade` payload did not carry its bases.** Observed alone,
   `sequence { .. }` names Physical results and Structures facts without
   carrying them, so it has no meaning by itself. The envelope fixes this
   (above) without changing any expansion.
4. **Flatness is about the realization, not the meaning.** Row operators,
   lookups and `group` are checked in Rust at given depths (BE-Offsets,
   BE-GroupPartial, BE-KeyPartGroup, contract.rs:998-1300). The stream
   meaning forgets levels, so certify needs flatness only where it changes
   the meaning: whether `canon` executes a distinct build. Before this,
   requiring flat inputs rejected every `par` configuration.
