# gpu-cert — per-run result certificates for GPU Sequence executions

The GPU runtime (`experiments/gpu`: the printers `cq-gpu-sequence`, the
runtime crates, CUDA and the device) is not verified. Until it is, each GPU
run can be **certified after the fact**: the run writes a certificate, and a
checker extracted from Rocq decides whether the answer the run printed is
exactly the meaning of the graded Sequence program on the database the run
read. A missing row, an extra row and a repeated row are all rejections.

```
certify/gpu-cert/check.sh                     # build + no Admitted/Axiom + 10 of 10 results closed
gpucert check DIR                             # check one certificate (exit 0 accepted, 1 rejected, 3 out of fragment)
gpucert validate GRADE                        # diagnostic: read + seq_validate a grade text
cargo oxide build ... -p cq-gpu-tpch --features certificates --bins
cq-gpu-tpch-certify OUT [--query NAME]...     # certified TPC-H runs, one directory per query
cargo oxide test ... -p cq-gpu-sequence --test certificates   # certified Sequence fixtures
```

`gpucert` is `_build/default/gpu-cert/bin/gpucert.exe` after
`opam exec --switch=mini-linq -- dune build gpu-cert` in `certify/`.

## Design

### What a certificate is

For each stage of a run (a TPC-H query has 1 to 5 stages):

| File | Content |
|---|---|
| `sN.grade` | the stage's graded stack as the `grade` observation prints it: `realization { physical { E } structures { S } sequence { Q } }` |
| `sN.db` | every relation the stage read, as stored: the tuples, in the stage's column order, as the run held them (key codes, dictionary codes, day counts, scaled decimals) |
| `sN.params` | the host names the stage's captures and closed operands read: authored operands (`cutoff`, …) and each A-Domain capture's code at its slot `domain k` (`RustFragment.dslot`) |
| `sN.answers` | the answer tuples the stage published |
| `certificate.txt` | the stages, and one `chain` line per stage input that is an earlier stage's answer |

Format: `bin/gpucert.ml`, header comment.

### Options considered

* **Witnesses** (each answer with the source rows that produced it) prove
  that every printed row is an answer, but not that none is missing.
  Completeness of a join answer needs, in general, as much work as
  evaluating it; a count or hash certificate must itself be recomputed from
  the join to be checked. So witnesses do not remove the evaluation; they
  only add a GPU-side emission that changes the generated code.
* **Recheck by `certify eval-ra`** is verified, but the interpreters of
  `RA.v` scan a whole relation per row and deduplicate pairwise, which is
  quadratic: hopeless at TPC-H SF1 (6 M lineitem rows).
* **Chosen: recheck by a fast verified evaluator.** `Fast.fast_answers` is
  `RA.answers` with every whole-relation scan replaced by one hash bucket and
  every pairwise deduplication by a bucketed one. `Fast.fast_answers_eq`
  proves that it computes *the same value* as `RA.answers`, list for list, for
  every host and every hash function, so `RA.answers_sound` carries over and
  correctness never depends on the hash. The GPU emits nothing new: the
  certificate is what the run already holds on the host (inputs, parameters,
  answers), so no generated code changes.

### The checker and its theorem

`RunCheck.check_run gr db params printed`:

1. reads `gr` with the verified reader `Text.read_grade` (lexer, MenhirLib-
   checked grammar, `Raw.v`) into `(P, F, Q)`;
2. validates the Sequence program against its Physical program,
   `SequenceValidate.seq_validate` (D1: BE-Output, BE-Bind, BE-Alpha,
   BE-CanonUnique, dead columns);
3. checks the set premise: no stored relation repeats a tuple (`db_sets`);
4. evaluates the Physical program on `db` and `params`
   (`Fast.fast_answers` on `Physical.erase P`; this also checks the declared
   widths `db_wf`);
5. compares the evaluation and `printed` as sets, both ways (bucketed
   membership, `answers_same`);
6. unless Physical records `consumer canonical`, checks that `printed` has
   no repeated tuple (D1).

**`RunCheck.check_run_sound`** (closed, `check.sh`): if
`check_run gr db params printed = inl None` then there are `P F Q` with
`grade_meaning gr (P, F, Q)` (the unique meaning of the text), `db_sets db`,
`db_wf (ph_decls P) db`, and

* `∀ t, t ∈ printed ↔ Physical.answers_den db P params t`;
* `ph_consumer_canonical P = false → NoDup printed`;
* `∀ ts, seq_answers db P F Q params ts → ∀ t, t ∈ ts ↔ t ∈ printed`:
  every list the graded Sequence program may print on this database has
  exactly the printed answers.

The database premises of `seq_validate_sound` are checked, not assumed.
Chains between stages are checked with the same extracted `answers_same`:
the relation a consumer stage read equals, as a set, its producer stage's
published answers (a nullable column is read as a value lane plus a
presence flag and restored to `Option` first, `unpack` in `gpucert.ml`).

Supporting results (all closed): `Index.bucket_index` (a bucket is exactly
the filter of its hash, in order), `Index.fdedup_eq` (bucketed dedup is
`dedup`), `Fast.fast_op_eq`, `Fast.fast_group_eq`, `Fast.fast_answers_eq`,
`Fast.fast_answers_sound`, `RunCheck.answers_same_sound`,
`RunCheck.tuples_nodupb_sound`, `RunCheck.db_sets_b_sound`.

A join or semijoin buckets the build side on the columns every row of both
operands has (`Fast.common`; compatible rows agree on them), an anti-join on
its columns, a group on its key values. The hash (`Index.hkey`) takes 22 bits
of each component, rotate-and-xor, as a positive of fixed length; it is never
assumed to be injective.

### Emission is opt-in and costs production nothing

* **TPC-H** (`experiments/gpu/tpch`): the Cargo feature `certificates` adds,
  in `build.rs`/`build_stages.rs`, one `certificate` function per stage and
  one `certify` function per query, and the driver binary
  `cq-gpu-tpch-certify` (`required-features = ["certificates"]`). `certify`
  loads exactly as `run` does, calls each stage's **unchanged** generated
  `execute` once, then writes the stage's certificate: inputs by
  `DeviceColumns::to_host` of the very columns `execute` read, parameters by
  the stage's own setup bindings, answers from the value `execute` returned.
  Without the feature nothing is generated. It is a build choice recorded in
  the build command, not an environment switch of the production binary.
* **Sequence fixtures** (`experiments/gpu/sequence`): the test-only macro
  `certified_sequence!` expands to `(sequence!'s expression, grade text)`;
  `tests/certificates.rs` runs device fixtures of `group.rs`, `i64.rs` and
  `rows.rs` through it, keeps their assertions, and writes certificates under
  `$CARGO_TARGET_TMPDIR/gpu-certificates/`. `sequence!` and every library
  crate are untouched.

**Expansion evidence** (2026-12-02, `/data/tmp-targets/gpucert/`):

| Build of `cq-gpu-tpch` | `queries.rs` sha256 | `plans.json` (without `generation_seconds`) |
|---|---|---|
| before this change (`baseline/`) | `520a0752…03b4` | `0caea354…5065` |
| this change, feature off (`off/`) | `520a0752…03b4` — byte-identical | `0caea354…5065` — identical |
| this change, feature on (`on/`) | `e337872e…cde7` | `0caea354…5065` — identical |

With the feature on, `diff baseline/queries.rs on/queries.rs` adds 9928
lines (the `certificate`/`certify` functions) and changes 259: after
normalising kernel-module fingerprints and the build directory name, the
only removed lines are the 9 test-fixture paths that embed the build
directory. The 44 differing fingerprints `__cq_sequence_kernels_<hash>_N`
(the SF10 modules) are **not** caused by this change: two builds of the
unchanged tree from earlier today (`cq-gpu-tpch-65b16906…` and
`cq-gpu-tpch-f2713e88…`) differ in exactly 44 such fingerprints and in
nothing else (`emit.rs:3082-3089` hashes the refined stack text; finding 2).

## Trusted base of a certified run

**Leave the trusted base** for an accepted stage, as far as its printed answer
set is concerned: the printers (`cq-gpu-sequence`, `translate`, emit, the
GPU refinement), the GPU runtime crates (`cq-gpu-sequence-runtime`,
`cq-gpu-runtime`, `gpu-datalog-runtime`, `gpu-device-columns`, RCCL), cuda-
oxide, CUDA and the device; Sequence lowering and planning; and the Rust
contracts' D1 obligations, which `seq_validate` re-proves.

**Remain trusted:**

* Rocq, MenhirLib, extraction (`ExtrOcamlBasic`, `ExtrOcamlNativeString`),
  the OCaml compiler and runtime (as for `certify`; `Z` keeps its Rocq
  representation);
* the specification: `Sequence.v` (the per-constructor stream meaning),
  `Physical.v`, `RA.v`, `Group.v`, `Relational.v`, `RustFragment.v` with its
  premise **StoredCoefficient** (a `Date` is its day count and a `Decimal<S>`
  its scaled coefficient; certify/README.md "What is modelled"), and the
  `grade` text reading (`Lexer.v`, `Grammar.vy`, `Raw.v`);
* `bin/gpucert.ml` as a reader: integers through `Int64` (or digit by digit)
  to Rocq `Z`, `T`/`F`/`N`/`S` to values, the file layout, the chain
  `unpack`, and the exit codes;
* the **emission**: that `sN.db`, `sN.params` and `sN.answers` are what the
  stage read and published. Concretely `experiments/gpu/tpch/src/
  certificate.rs` (value printing, including `Date` → day count, `Decimal` →
  scaled coefficient, `StringCode` → code, `Option` → `N`/`S`), the generated
  `certificate` functions (download of the stage's own inputs by
  `DeviceColumns::to_host`, its own setup bindings for operands, its prepared
  domain codes), the result download of a resident answer, and `tests/
  certificates.rs`' writer for the fixtures; and the grade text taken from
  the build's `physical_planned`/`structures_planned`/`sequence_planned`,
  which are the programs `translate` was given;
* the stage glue outside the stack: host preprocessing (`host uses [..]
  rust {..}` inputs), the terminal projection and the decoding of codes to
  strings, and the loader (that the stored codes encode the logical data:
  certify's `stored` and codec premises link the run to the surface CQ, not
  to the Sequence meaning certified here).

The per-run theorem is about the stored database: it needs no codec law and
no premise on the loader. Together with `certify sequence-validate-tokens`
on the same queue (an accepted queue: printed = encodings of the surface CQ
answers), a certified run would extend to the surface CQ; the GPU path's
`cq`/`relational_plan`/`index_requirements` payloads are not observed by the
TPC-H build, so that composition is not run here.

## Results (run 2026-12-02, RTX 6000 Ada, SF1, `advised`)

Artifacts: `/data/tmp-targets/gpucert/` (`tpch-sf1/` certificates and
`timings.tsv`, `checks/` checker logs, `runs/` gpu-hold logs, `mutants*/`).

**TPC-H** (`cq-gpu-tpch-certify` under `gpu-hold check`, all 26 accepted
advised queries, 40 stages; then `gpucert check` per query):

| Verdict | Stages | Queries |
|---|---|---|
| accepted | 34 | 21 queries fully certified: h01 h03 h04 h04_not_exists h05 h06 h07 h07_block h08 h09 h10 h12 (5 stages) h13 (2) h18 (2) h19 h21_positive h22 d19 d27 d72_inner d85 |
| out of fragment | 6 | h02 s1, h11 s1 and s2, h15 s2, h16 s1, h20 s1: a guard `{ let x = &<Option<i64> as Nullable>::from_lanes(..); .. }` over a nullable publication (`syntax error at &`); their other stages are accepted (h02 s0, h11 s0 s3, h15 s0 s1, h16 s0, h20 s0) |
| rejected | 0 | |

All 18 chains (a consumer's input = its producer's published answers) are
equal. The first run reported two chains as different (h02 `MinimumCost`,
h15 `Maximum`): the consumer reads a nullable column as value + presence
lanes; the chain line now records those columns and the checker restores
`Option` before comparing (second run, reported here).

**Sequence fixtures** (`tests/certificates.rs`, 5 tests passed on the
device, 19 certified runs): 14 accepted (grouped counts/sums/extrema, keyed
group with filter, whole-input fold at 0/5/100 003 rows, two-key membership
through capacity growth 1/1/2/5/1, lowered membership compact); 1 rejected
for the set premise (`group_counts_repeated`, finding 3); 4 rejected at
`sequence:` (`membership_semi_map`, `membership_anti_map`,
`membership_semi_select`, `membership_anti_select`): a `map`/`compact` row
path through a semi/anti step is not a row path for `seq_validate`
("`checked` is not a row path of single-input operators") — validator
incompleteness of certify's Sequence check, not a wrong answer (the fixture
assertions pass).

**Mutations** (each rejected; unmutated controls accepted):

| Certificate | Mutation | Verdict |
|---|---|---|
| two_key_membership_3 | drop one answer | differ from the Sequence meaning |
| two_key_membership_3 | add answer `5 5` | differ |
| two_key_membership_3 | repeat an answer | repeat a tuple (D1) |
| two_key_membership_3 | stored `S` row `0 8` → `0 9` | differ |
| group_counts | sum 10 → 11 | differ |
| h11 s3 (SF1) | drop one of 1048 answers | differ |
| h13 s1 (SF1) | one value of 50 004 changed | differ |
| h12 s4 (SF1) | one answer added to an empty answer | differ |

**Overhead when enabled** (production: none, the production expansion is
byte-identical). Certified run, all 26 queries, one GPU hold: 26.7 s wall;
per stage `execute` 352.5 ms in total, certificate writing (download of
the stage's inputs and answers, text output) 22.0 s in total, at most
1.80 s for one stage (h19); 3.2 GB of certificates. Checking (CPU, single
thread per query, 6 queries at a time): 4753 s summed wall, from 2.4 s (h16)
to 451 s (h01), at most 16.2 GB resident (h01); h03 alone, unloaded:
88 s. The reading of the text certificates (up to 115 s for h09 under load)
is part of these times. The time is dominated by OCaml allocation over
Rocq's binary `Z` and association-list rows; the extracted list functions
are not tail-recursive, so `gpucert` sets a 2 GiB minor heap (without it,
h03 did not finish in 12 min: every minor collection scanned the deep
stack).

## Findings

1. **Representation of `Date` and `Decimal` in closed operands.** 33 of the
   40 GPU stage programs used `@((cutoff).days_since_epoch())` or
   `x.scaled()`, outside `RustFragment.v`. Main approved reading them as the
   identity under the named premise StoredCoefficient (certify/README.md),
   with `i128::from`/`i64::from` as the identity. This also raised the CPU
   `cargo xtask certify --tpch` coverage from 191 to 272 accepted kernel
   configurations (module `default`: 16 → 24), with no rejection; the encoder
   had to refuse a grouped query over code-domain variables, as the token
   path does (`retail_h19`), to keep both paths agreeing.
2. **Kernel-module fingerprints are not reproducible.** Repeated builds of
   one tree give different `__cq_sequence_kernels_<hash>` names for 44 SF10
   modules (`core/src/emit.rs:3082-3089`). Byte-identity checks of the GPU
   expansion have to normalise them or build twice; this report shows the
   feature-off build byte-identical anyway.
3. **The set premise is real.** `group.rs`'s fixture with a repeated stored
   tuple `(1, 1, 5)` is outside `db_sets`; its certificate is rejected
   ("a stored relation repeats a tuple") although the GPU answer is the
   set answer. A certificate cannot vouch for a run outside the premise.
