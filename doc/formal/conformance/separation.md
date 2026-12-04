# Rule conformance: dialect separation

Scope: DIA-Zero (`doc/formal/composition.tex`, Dialect separation) at
`ee2b0c9f`. The rule forbids core and every dialect from naming a dialect
outside their transitive bases, in a Cargo edge or in any token: identifier,
keyword, string, emitted path, comment or specification text. Every row below
is `failing` unless marked otherwise. A row names one class of violation with representative anchors;
the complete lexical ledger, with the commands that produced it, was a
read-only census of every ordered pair of groups (session artifact
`survey2-DialectLeaks.md`), not a gate run.

## Current partition (recorded here, not in core text)

| Group | Packages | Declared bases |
|---|---|---|
| Core | `languages/`, `passes/`, `facade/`, `runtime/`, `io/` | none |
| Datalog | `features/datalog` except `doop/`, `ddisasm*/`, `polonius/` | core |
| Datalog-parallel | `features/datalog-parallel` | Datalog |
| GPU CQ | `experiments/gpu/{sequence, sequence-runtime, device-columns, printer-runtime, tiles, compress, compress-host}` | core |
| GPU Datalog | `experiments/gpu/{datalog, datalog/facade, datalog/macros, datalog-runtime}` | Datalog, GPU CQ |
| CQ features | each other `features/<name>` group (planners, rewrites, own-dialect, stacked-ir, diverged-ra, extensions, join-filters, composition, inspection, sequence-rewrites, sequence-tasks, sequence-conformance) | core |
| Compositions (not dialects) | `features/workloads`; `features/datalog/{doop, ddisasm*, polonius}`; `experiments/gpu/{doop, ddisasm*, polonius, srd-doop, tpch, h05-*, fuzz, join-lab}`; `testkit/`; `tools/fixtures/` | any |

## Failing sites

| Rule | TeX | Code anchor | Premises as written | What the code does | Status | Invariant |
|---|---|---|---|---|---|---|
| DIA-Zero (core → Datalog) | `doc/formal/composition.tex` | `languages/cq-lang-vo/src/ordering.rs:20-27`; `facade/cq-planning/src/lib.rs:22` | Core names no dialect | VO grammar parses and checks Datalog seed/delta occurrences, `DriverPolicy::{WrittenOrder,DeltaFirst}` and an upstream permutation; facade comments cite Datalog Fork | **failing** | Core VO carries only core planning vocabulary |
| DIA-Zero (core → Datalog) | `doc/formal/composition.tex` | `runtime/cq-evidence/src/lib.rs:20-21,96,930`; `languages/cq-syntax/src/declared_evidence.rs:22-40` | Core names no dialect | Evidence schema checks recursive-round conventions and the closed target strings `cpu`, `cpu-par`, `gpu`; declared evidence has a `delta` view | **failing** | Core evidence describes datasets, keys and degrees only |
| DIA-Zero (core → Datalog, GPU Datalog) | `doc/formal/composition.tex` | `runtime/cq-word/src/lib.rs:1-3,28` | Core names no dialect | Core runtime crate is the Datalog W31B word codec and its docs name `gpu_datalog_runtime::word::DeviceWords` | **failing** | Core runtime is the ABI core passes emit |
| DIA-Zero (core → GPU CQ) | `doc/formal/composition.tex` | `languages/cq-lang-sequence/src/lib.rs` (`Machine`, `Dispatch`, `Analysis`, `Refining`); `experiments/gpu/sequence/ir/src/lib.rs` | Core names no dialect | Resolved by ST-Refine: core `Machine` carries only the neutral target hooks `refine` and `root_partition`; launch, binding, publication and realization records, `reserve_previous` and `roots spread` live in the GPU refinement IR `cq-lang-gpu`, carried by `cq_stage::Refinement`. `rg -i 'gpu\|cuda\|datalog\|reserve_previous\|spread'` over `languages/cq-lang-sequence`, `passes/cq-sequence-{plan,pull,lowering}` is empty | **exact** | Sequence names no machine (`backend_ir.tex`, level definition) |
| DIA-Zero (core → GPU Datalog) | `doc/formal/composition.tex` | `experiments/gpu/sequence/ir/src/launch.rs` (`request_caller_owned`, `request_frontier`); `experiments/gpu/sequence/core/src/arena.rs` (`translate_arena_mode`) | Core names no dialect | Resolved: caller-owned completion (ex-`HeadCursor`) and frontier resume are checked GPU-IR rewrites; `factor_roots` is a recorded GPU terminal argument. Core Sequence has no fixpoint vocabulary | **exact** | Core Sequence knows no fixpoint protocol |
| DIA-Zero (core → GPU CQ) | `doc/formal/composition.tex` | `languages/cq-lang-structures/src/provider.rs:12-15,170` | Core names no dialect | Structures grammar has `RadixAdvice` and GPU native ABI records. (The planner's root-tile and retain policy moved to `experiments/gpu/sequence/core/src/plan.rs`; core planning keeps only PL-RootParts and PL-Reserve.) | **failing** | Core planning and Structures name no target |
| DIA-Zero (core spec → dialects) | `doc/formal/composition.tex` | `doc/formal/compiler.tex`; `doc/formal/gpu.tex`; `doc/formal/rules.tsv` | Core specification names no dialect | The core paper includes the Datalog, incremental and GPU refinement documents (GPU rules moved out of `backend_ir.tex` into `gpu.tex`, still input by `compiler.tex`), GPU driver rules and a feature list in `composition.tex`; `rules.tsv` anchors rules in `features/` or `experiments/gpu` paths | **failing** | Each dialect document stands outside the core paper |
| DIA-Zero (Datalog → Datalog-parallel) | `doc/formal/composition.tex` | `features/datalog/languages/dl-storage/src/provider.rs:81-89,130-133`; `features/datalog/languages/dl-round/src/lib.rs:647,785-787`; `features/datalog/facade/cq-datalog/Cargo.toml:42-44` | A base names no extension | Base Storage grammar has `ShardedHash`, `SortedSubtract`, `TaskHasher` and emits `::cq_datalog_parallel_runtime::{ShardedLayout,RunLayout}`; base Round accepts `self_dedup` only as `per_task` with `rayon_sharded`; the base facade dev-depends on three parallel crates | **failing** | The parallel extension is invisible to base Datalog |
| DIA-Zero (Datalog → GPU Datalog) | `doc/formal/composition.tex` | `features/datalog/languages/dl-storage/src/lib.rs:44-50,157`; `features/datalog/passes/fork/src/lib.rs:215-232` | A base names no extension | Base Storage embeds `DeviceStorage` records; base Fork rejects in-plan admission when device storage is present | **failing** | Device storage is a GPU Datalog record |
| DIA-Zero (Datalog → CQ features) | `doc/formal/composition.tex` | `features/datalog/facade/cq-datalog/Cargo.toml:15,26,28`; `features/datalog/facade/macros/Cargo.toml:32` | Siblings name each other only as declared bases | Datalog facade depends on `own-push` and optionally on `cq-cost`; the Datalog macro depends on `cq-rewrite-passes` | **failing** | Datalog declares only core as base |
| DIA-Zero (planners → Datalog, Datalog-parallel, GPU) | `doc/formal/composition.tex` | `features/planners/cost/Cargo.toml:18-22,36`; `features/planners/cost/src/export.rs:529-541` | Siblings name each other only as declared bases | `cq-cost` depends on five Datalog crates and the parallel partition crate, and checks device storage and `rayon_sharded` execution tags | **failing** | The planner emits choices through language grammars only |
| DIA-Zero (rewrites → GPU CQ) | `doc/formal/composition.tex` | `features/rewrites/passes/src/structures.rs:306` | Siblings name each other only as declared bases | A core-feature rewrite declares `::cq_gpu_runtime::HashedRun` | **failing** | CQ features name no target dialect |
| DIA-Zero (extensions → Datalog) | `doc/formal/composition.tex` | `features/extensions/cq-ext-recursion/src/expansion.rs:4,51` | Siblings name each other only as declared bases | Comments cite `datalog.tex` and DL-AnswerOwnership | **failing** | Extensions cite core rules only |
| DIA-Zero (CQ feature ↔ CQ feature) | `doc/formal/composition.tex` | `features/own-dialect/printer/src/lib.rs:458`; `features/sequence-conformance/Cargo.toml:14` | Siblings name each other only as declared bases | The push printer's error names the Tasks translation; sequence-conformance depends on sequence-tasks without a declared base | **failing** | Every feature-to-feature edge is a declared base |
| DIA-Zero (GPU CQ → GPU Datalog) | `doc/formal/composition.tex` | `experiments/gpu/sequence/core/src/arena.rs:62,128-138`; `experiments/gpu/sequence/core/src/datalog.rs:7`; `experiments/gpu/device-columns/src/memory.rs:71,219,521` | A base names no extension | GPU Sequence carries `DatalogRule` and emits `::gpu_datalog_runtime::Packing`; the device-column runtime reads `GPU_DATALOG_*` environment keys | **failing** | GPU CQ is usable without GPU Datalog |
