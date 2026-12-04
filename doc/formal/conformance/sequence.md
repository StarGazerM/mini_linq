# Rule conformance: sequence

Scope: Structures→Sequence lowering, cq-sequence-plan rewrites/placement/cost, cq-lang-sequence contract/grading/resources.

Generator binds are host maps regardless of item annotation: the device Bind
ABI returns one scalar per input. A concrete carrier for an unannotated
host binding can be supplied by another occurrence of the same column; this
does not grant the opaque Rust expression device placement.

Produced 2026-10-28 by a read-only audit pairing each `\Rule` in `doc/formal/*.tex`
(and its `doc/formal/rules.tsv` row) with the code anchor that implements it.
Status legend: `exact` (code checks the written premises), `weaker` (checks
less), `stronger` (checks more), `unimplemented` (abstract or no checker),
`no-rule` (a code decision with no governing rule; the invariant column states
the rule that is missing). "Exact" is structural conformance under the rule's
stated runtime premises, not a proof. Items marked [INFERENCE] were not
executed. `doc/formal/check.py` verifies that every rule named here exists in
`rules.tsv` and every cited file exists.

## Rule conformance

Read-only inspection; no builds or tests were executed. Scope excludes target translators; current GPU realization boundaries are documented in `doc/formal/conformance/printers.md`.

The relevant inventory entries are `doc/formal/rules.tsv:221-229,237-247,249-259,268-270,272-274`. They are marked `implementation`, except **BE-Code**, which is explicitly `abstract`. “Exact” below means the inspected **static implementation** matches the rule’s structural obligation; it does not establish runtime trait laws or emitter correctness.

### Deviations and decisions without a corresponding rule

| Rule | TeX file:line | Code anchor | Premises as written | What the code checks/does | Status | INVARIANT |
|---|---|---|---|---|---|---|
| GPU-TilePredicate | `doc/formal/gpu.tex` (`GPU-TilePredicate`) | `experiments/gpu/sequence/core/src/realize.rs` (`Formal rule GPU-TilePredicate`); `experiments/gpu/sequence/ir/src/realization.rs` (`SourceAccess::Tiles`); `experiments/gpu/sequence/core/src/tiles.rs` | Resident positional spine, closed predicate captures, order-insensitive keyless grid fold. | Independent check covers source/lineage, predicates, first `rust_reads` consumers and terminal without selector replay; every partial/combine addition remains checked. No overflow envelope/rejection. | **exact**, structural | Unflagged sums are exact without wrapping; incomplete overflow flagging may change with physical order, as with existing occupancy partitioning. Unsupported shapes retain ordinary expansion. |
| GPU-NarrowCarrier | `doc/formal/gpu.tex` (`GPU-NarrowCarrier`) | `experiments/gpu/device-columns/src/tile.rs` (`Formal rule GPU-NarrowCarrier`) | Existing 1024-row vector headers, 256 threads, four physical positions per thread; no S1 premise. | FOR clips translated bounds and compares packed codes; Plain compares directly; Delta/native decode. Survivor opaque reads require `rust_reads`; residual predicates and direct aggregates retain demand-only V loads. | **exact**, runtime contract | Predicate truth agrees with logical comparisons for empty/full intervals, strict extrema, widths zero/64 and partial vectors. |
| PH-Smallest, T-Gpu | `doc/formal/gpu.tex` (GPU-Smallest, T-Gpu); `doc/formal/ir_physical.tex` (PH-Smallest) | `experiments/gpu/sequence/core/src/realize.rs` (`smallest`, `check_smallest`); `experiments/gpu/sequence/core/src/emit.rs` (`smallest_lookup`, `smallest_payload`) | A recorded smallest probe enumerates a minimum-size candidate set per bound tuple. | Records exact-union counts and first-in-order ties for two-level radix layouts with Candidates reads on every side; unsupported shapes are rejected rather than lowered as First. | **exact** for this supported subset; not a general GPU implementation of every PH-Smallest carrier | Accepted probes consume checked minimum-set realization records. |
| BE-Length | `doc/formal/backend_ir.tex:298-300` | `languages/cq-lang-sequence/src/contract.rs:26`; `languages/cq-lang-sequence/src/grading.rs:412-418` | Separated writes consume checked pre-write lengths or bounds. | Grading reads `Analysis.stores`; structural checking propagates Map/Choose lengths and turns completed unknown publications into runtime length inputs. | **exact**, structural | Every separated write has a pre-write size or bound |
| PL-Catalog | `doc/formal/backend_ir.tex` (`PL-Catalog`) | `passes/cq-sequence-plan/src/catalog.rs` (`check`, `provider_admitted`, `canon_available`); `languages/cq-lang-sequence/src/lib.rs` (`Catalog`, `CatalogEntry`) | A program declaration of a catalog-declared token equals it; entries are keyed by token (and inner token). | Rejects a differing program declaration; admission finds entries by `Provider::same_token` and reads declared facts and entry levels. No Rust spelling or row element type is read (the former `elements` filter is removed). | **exact**, structural | A provider's capabilities come only from its token declaration |
| PL-Select | `doc/formal/backend_ir.tex` (`PL-Select`) | `passes/cq-sequence-plan/src/rewrites/catalog.rs` (`select`, `retain_host_index`) | First eligible entry in catalog order stable-partitioned by the recorded token. | Constructs that order explicitly and uses `find` over declared facts; a recorded token keeps its instance spelling, a new token takes the entry's default spelling and declaration. | **exact** | Explicit catalog policy determines representation selection |
| PL-Resident | `doc/formal/backend_ir.tex` (`PL-Resident`) | `passes/cq-sequence-plan/src/catalog.rs` (`provider_admitted`, `provider_available`, `resident_host_reads_require_explicit_complete_catalog_facts`); `passes/cq-sequence-plan/src/placement.rs` (`reads_at`); `passes/cq-sequence-plan/tests/catalog_host_reads.rs` (`resident_host_membership_before_opaque_host_rust_is_read_below_host`); `experiments/gpu/sequence/core/src/lib.rs` (`catalog`) | A pipe-host handle is read below host. | Requires an entry of the same token declaring Resident, plus the declared read capability and read levels; residency comes from the catalog token's declared capability, including the GPU radix_relation and radix_set tokens. Placement predicts read levels with the same `provider_admitted` predicate as the final catalog check. A resident anti-join membership feeding opaque host Rust is placed below host and rejected without the token. | **exact**, structural | Residency is target-authored evidence, not Rust type-name inference |
| PL-Distinct | `doc/formal/backend_ir.tex` (`PL-Distinct`) | `languages/cq-lang-structures/src/provider.rs` (`Capability::Distinct`); `passes/cq-sequence-plan/src/catalog.rs`; `passes/cq-sequence-plan/src/rewrites/catalog.rs`; `passes/cq-sequence-pull/src/lib.rs`; `experiments/gpu/sequence/core/src/lib.rs` | A provider's build yields exactly the distinct complete rows of any input stream and its scan reads each row once. | Only tokens declaring `distinct` may type a canonical rows record; catalog retyping and placement keep that capability; Exists is the existence-only rows provider. | exact structurally; migrated focused coverage reported passing by the cutover, unverified by this record | Canonical rows records are identity indexes (sorted array by default) |
| PL-Cost | `doc/formal/backend_ir.tex:473-478` | `passes/cq-sequence-plan/src/cost.rs:166,800-829` | Admissible candidates preserving authored decisions; compare `(W,I,S,B,stores,dispatches)` using checked Group mode. | Group evaluation consumes constructor-preorder `Analysis.partial_groups`; layer facts supply geometry only. | **exact**, structural | Cost describes the checked candidate |
| BE-KeyPartProvider | `doc/formal/backend_ir.tex` (`BE-KeyPartProvider`) | `languages/cq-lang-sequence/src/contract.rs`; `passes/cq-sequence-plan/src/key_partition.rs`; `passes/cq-sequence-plan/src/rewrites/key_partition.rs` | A key partition; lookup key determines routing key, with routing projection `h`; each part builds its provider. | Language checking accepts routing-key containment. The provider rewrite additionally requires the complete outer key in order. Selection and explicit rewriting exclude fused-arm providers whose real prefix-local constructor does not consume the rewritten Store. | **stronger** in the rewrite | Build and lookup use identical routing; a provider type cannot claim routing absent from its actual constructor |
| EXT-SeqChoose | `doc/formal/backend_ir.tex:763` | `passes/cq-sequence-plan/src/rewrites/mod.rs:234-275` | Equal-support alternatives; exhaustive guards. | Public advice parser only accepts a single `len x < k` or worker guard plus `else`, naming earlier definitions. General `Term::Choose` is broader. | **stronger** | Choice arms preserve support |
| EXT-SeqOutput | `doc/formal/backend_ir.tex:797` | `passes/cq-sequence-plan/src/rewrites/mod.rs:281-294` | Protocol belongs to `{count,reserve,reserve_previous,bounded}`; bounded requires declared capacity. | Accepts the explicit protocol enum; arena obligations remain target-owned. | Original **weaker** finding was specification drift; rule corrected, runtime behavior unchanged | Output strategy is explicit |
| BE-Code | `doc/formal/backend_ir.tex` (BE-Code, PL-Catalog) | `languages/cq-lang-sequence/src/contract.rs` (`codec_obligations`); `passes/cq-sequence-plan/src/catalog.rs` (`codec_available`) | Injective codec on equality keys; monotone encoding on ordered columns. | Records `Obligation::Codec { columns, ordered, codec_id, codec }`; `codec_id: Option<CodecId>` is the declared identity looked up by each column's recorded `LogicalTypeId` (`None`: identity). Source/provider logical-id mismatches and conflicting codec ids reject even for equal codec spellings. A single catalog token must jointly match the recorded id, required ordering and every graded level; logical and codec types are only printing payloads. No builtin syntactic Dense token authorizes local ids. | **weaker** locally: runtime laws remain abstract premises | Encoded operations …
| BE-Abort | `doc/formal/backend_ir.tex:310-311` | `languages/cq-lang-sequence/src/grading.rs:216-220,1015-1018` | Failure below host. | Records a failure-channel obligation. This layer does not establish once-set flag behavior or prohibit runtime truncated success. | **weaker** locally, intentionally delegated to translations/runtime | Failure never becomes truncated success |
| No formal rule: placement candidate topology | —; governing prose at `doc/formal/backend_ir.tex:665-667` | `passes/cq-sequence-plan/src/placement.rs:181-204,345-360` | Prose promises deepest admissible placement. | Considers the first root child, its first child and host, rather than all admissible machine levels. | **no-rule** | Machine data determines legal placement alternatives |
| BE-RustRepresentation | `doc/formal/backend_ir.tex` (`BE-RustRepresentation`) | `passes/cq-sequence-plan/src/placement.rs`; `languages/cq-lang-sequence/src/grading.rs` | Machine host_rust capability; recorded identity read columns and closed captures. | Representation facts replace type-spelling policy. | **unverified** | Target eligibility is not a Rust semantic classification. |

### Remaining relevant rules

| Rule | TeX file:line | Code anchor | Premises as written | What the code checks/does | Status | INVARIANT |
|---|---|---|---|---|---|---|
| BE-Alpha | `doc/formal/backend_ir.tex` (`BE-Alpha`; paragraph "Map and compact"; section "Membership compact over a probe") | `languages/cq-lang-sequence/src/contract.rs` (`Checked::term`, Map/Compact case) | `map r t` and `compact r t` name the row path from the input's result to `r`: its start is the nearest ancestor support-equal to the input's meaning (or the host relation of a first rename); no union or group step; compact ends in a select. A membership `compact r lookup b [K] t` names a semi, an anti or a membership-build probe whose left, right and key match the lookup. For a probe, the stream is the left rows: the provider's columns outside `K` are dead (the stream lacks them, `r` has them), and the term stands for `r` only when no later consumer reads a dead column (row-path predicates, Rust free variables and bind targets, membership and flatten keys, the other side of a flatten, a group's input heading, the head; section "Membership compact over a probe"). The conclusion is the Kleisli composite of the steps' row functions; one-step project/scalar-bind maps and select compacts give the former per-position equations. | Walks back from `r` to that start, rejecting union and group steps; records a provider read per keyed step; assigns meaning `r`, a nesting level for a path with a probe or merge, and the input length only for Rename/Project paths. Every Rename counts as length-preserving, so `m = map r rows R` with `r = rename R {a -> a} constants {b = 5}` records `Input("R")`, the unfiltered host length. The membership case (contract.rs:823-882) checks the operator, left, right and key, and assigns meaning `r` without checking dead columns. The dead-column condition is checked in Structures: a membership build is a full key (no dead column; cq-lang-structures lib.rs:1161-1187, 1335-1366) or a filtered build whose payload lies in `K` (STR-Existential) and covers `filtered::required_columns` up to proven constants (STR-E-Filtered, filtered.rs:8-94, 258-305). | **exact** for meaning and premises, the probe's dead-column premise checked by Structures rather than by `Checked::term`; **weaker** for the length of a path starting at a constants rename | `map`/`compact` erase to the result their path ends in; a membership compact over a probe, to that result without the provider's non-key columns |
| BE-Alpha (realization of row paths) | `doc/formal/backend_ir.tex` (`BE-Alpha`, `T-Pull`, `T-Gpu`) | `passes/cq-sequence-pull/src/lib.rs` (`Emitter::map`, `Emitter::path`, `Emitter::path_expands`, `Emitter::compact`); `experiments/gpu/sequence/core/src/rows.rs` (`Rows::map_steps`, `expanding_path_step`, `map`, `map_live_columns`); `experiments/gpu/sequence/core/src/emit.rs` (`Compiler::fold`); `experiments/gpu/sequence/core/src/realize.rs` (`Steps::shapes`) | Each step is evaluated by its adapter; a multi-step term is the same per-row pipeline as its one-step decomposition. | Pull: `Emitter::path` runs every step's adapter on the previous step's flat rows; `Emitter::map` then adds the one partition level the checker records when any step of the path is a probe or merge (Shape), for `map` and for a non-membership `compact` alike; a membership `compact r lookup b [K] t` keeps its unnested test. GPU: `Compiler::fold` splits the path with `Rows::map_steps`: runs of row functions stay one lane map, and each semi/anti step runs its recorded provider's membership test, the same `Operation::Lookup` as `compact s lookup b [K] t`. A probe or merge in a path is rejected with `T-Gpu: map/compact row path step … is a probe or merge` (recorded as a realization rejection by `Steps::shapes` and raised before printing): GPU bucket expansion needs payload parents, strips and offsets, which BE-Resource and the launch analysis record only for a Sequence `lookup` term. `Rows::map`/`map_live_columns` raise an error on a keyed step instead of skipping it. Evidence: `passes/cq-sequence-pull/tests/translation.rs` `multi_step_row_paths_run_inner_probes_once_nested` (the F1 `flatten map out r0` over project∘probe and a tiled variant, the F2 `flatten compact r3 r0` and `compact r3 r0` over select∘probe, and a map over project∘select∘probe return the oracle answers; with HEAD's emitter the same test fails with rustc E0308/E0277); `experiments/gpu/sequence/tests/rows.rs` `row_paths_through_membership_steps_test_the_provider` on the device (F3: `map checked` over a semi returns `[(0,7)]`; with HEAD's GPU core it returned all four rows; anti, and `compact` over select∘semi/anti, also return the oracle answers); `experiments/gpu/sequence/tests/rejections.rs` `map_path_through_a_probe_is_rejected`. Compiler-produced programs are unchanged: the expanded CPU catalog (`tools/expanded_gate.py`, 47 targets) has 0 hunks, and the 32 GPU workload/test expansions equal the post-D9 expansions except for the added tests. | **exact** (pull realizes every checked path; the GPU realizes semi/anti steps and rejects probe/merge steps of a path; was failing) | A checked `map`/`compact` computes its path's rows on every target that accepts it |
| BE-PhysicalPreserved | `doc/formal/backend_ir.tex` (`BE-PhysicalPreserved`) | `languages/cq-lang-sequence/src/contract.rs` (`check_rewrite_in`); `languages/cq-lang-sequence/tests/sequence_language.rs` (`rewrite_rejects_equivalent_physical_join_reordering`) | Identical Structures prefix or checked catalog retention. | Rejects every other prefix change with BE-PhysicalPreserved before final-support equality; equivalent joins cannot authorize a Physical change. | exact | Sequence preserves the recorded relational plan |
| BE-Bind | `doc/formal/backend_ir.tex:106-107` | `passes/cq-sequence-lowering/src/lib.rs:47-70`; `languages/cq-lang-sequence/src/contract.rs:1170-1269` | No additional premise in the displayed probe equation. | Records Lookup plus expansion or membership Compact; derives provider capability obligations. | exact, structural | Probe expansion preserves join support |
| BE-OrderedFallback | `doc/formal/backend_ir.tex` (BE-OrderedFallback) | `languages/cq-lang-sequence/src/contract.rs` (`provider_capability`) | Host result; merge reader with a recorded fallback. | Prefers the fallback recorded for a merge reader when the required capability is `Ordered`; otherwise the first fallback. | exact, structural | Ordered host reads use an ordered provider |
| BE-MergeInput | `doc/formal/backend_ir.tex` (BE-MergeInput) | `languages/cq-lang-sequence/src/grading.rs` (`check_merge_inputs`); `passes/cq-sequence-plan/src/rewrites/decomposition.rs` (`boundary`); `features/sequence-tasks/tests/grading.rs` | An ordered merge consumes a complete input boundary, not a partition whose iteration order is unproved. | Rejects Tile/PartitionK ancestry through Flatten and aliases until a named flat host publication; partition advice stops after the completed ordered expansion. Refusal, expected-Sequence and exact-multiplicity fixtures are authored but not run. | exact, structural; execution unverified | Neither provider order nor input setness authorizes reopening a whole merge source per tile. |
| BE-Partition | `doc/formal/backend_ir.tex:109-111` | `languages/cq-lang-sequence/src/contract.rs:804-820,1053-1071` | Disjoint, covering parts; commutative monoid. | Requires positive tile/items sizes; derives covering tile shape; uses the closed built-in monoid syntax. | exact, structural | Every input position belongs to one part |
| BE-Offsets | `doc/formal/backend_ir.tex:113-114` | `languages/cq-lang-sequence/src/contract.rs:922-944` | Offsets equal the exclusive scan of inner lengths. | Requires nested positions and records symbolic scan length; actual scan realization is a translation obligation. | exact, structural | Flatten indexes the concatenated nested domain |
| BE-Canon | `doc/formal/backend_ir.tex` (BE-Canon) | `languages/cq-lang-sequence/src/contract.rs`; `languages/cq-lang-sequence/src/grading.rs`; `passes/cq-sequence-plan/src/catalog.rs` (`canon_available`, `canon_admission_reads_the_recorded_token_and_graded_level`) | `αt=B`; complete boundary or checked key-disjoint cover. | Carries the Structures canonical reference (`Obligation::Canon { canonical, answer_index, level }`: the answer boundary's recorded identity index, and the level grading records) and codec obligations; catalog admission reads only those records, rejecting a missing token or level. A local canonicalizer alone does not establish cross-part uniqueness. | exact structurally; focused integration exercised | Canon produces support of complete valuations |
| BE-CanonSort | `doc/formal/backend_ir.tex` (BE-CanonSort) | `runtime/cq-storage/src/dedup.rs` (`sort`, `par_sort`); `passes/cq-physical-realization/src/lib.rs` | Rust field order is total and consistent with complete-row identity. | The default canonical rows provider `dedup::Sort` collects a whole boundary stream, comparison-sorts and removes adjacent equal complete rows; Tasks parallelizes sorting. | exact under order laws; focused runtime/Pull/Tasks coverage passed | Nonadjacent duplicates and duplicates crossing task boundaries are removed without Hash or Clone bounds |
| BE-CanonOrdered; STR-Canon | `doc/formal/backend_ir.tex` (BE-CanonOrdered); `doc/formal/ir_structures.tex` (STR-Canon) | `languages/cq-lang-structures/src/lib.rs`; `runtime/cq-storage/src/dedup.rs` (`PrefixOrdered`, `ordered`, `ordered_ref`) | `canon = host`: direct complete host scan of immutable load-verified prefix carrier; full-row equality implies equal prefixes. | Checks direct source shape (other references: STR-Canon in `doc/formal/conformance/front.md`); the carrier retains checked rows and comparator; each equal-prefix run is sorted and uniqued. No downstream order propagation or uniqueness assumption. | exact under order laws; focused load/runtime/direct-source coverage passed | Prefix evidence justifies run boundaries, never duplicate suppression by itself |
| BE-Choose | `doc/formal/backend_ir.tex:124-126` | `languages/cq-lang-sequence/src/contract.rs:1124-1165,1297-1331` | Equal support; exhaustive length/worker guards. | Checks meaning equivalence, guard availability/exhaustiveness and positive worker bounds; joins shape and size facts. | exact, structural | Every selected alternative has equal support |
| BE-KeyPart | `doc/formal/backend_ir.tex:163-168` | `languages/cq-lang-sequence/src/contract.rs:774-802`; `languages/cq-lang-sequence/src/grading.rs:473-517` | Positive parts; routing columns available; strict ancestor store; count is one or pool width. | Checks all those structural premises, flat input, distinct routing columns and a suitable separated pool. | exact, structural | Key-disjoint parts cover every occurrence |
| BE-KeyPartCanon | `doc/formal/backend_ir.tex:170-173` | `languages/cq-lang-sequence/src/contract.rs:1089-1105` | A key partition; complete valuation determines routing key. | Requires routing columns in the complete heading before certifying global uniqueness. | exact, structural | Equal valuations cannot survive in different parts |
| BE-KeyPartGroup | `doc/formal/backend_ir.tex:175-179` | `languages/cq-lang-sequence/src/contract.rs:989-1000` | A key partition; nonempty group keys determine routing key. | Requires every routing column to belong to group keys. | exact, structural | A keyed group never crosses parts |
| BE-GroupPartial | `doc/formal/backend_ir.tex:181-185` | `languages/cq-lang-sequence/src/contract.rs:1002-1049` | Globally distinct valuations; covering parts; commutative aggregate monoids. | Requires global uniqueness and admissible one-level parts, then records partial mode and flat merged shape. | exact, structural | Partial aggregation merges each valuation once |
| BE-Scope | `doc/formal/backend_ir.tex:288-289` | `languages/cq-lang-sequence/src/grading.rs:315-360` | Read occurs within the store’s lexical extent at an admissible descendant level. | Rejects forward references, upward escapes and unstored cross-grade references. | exact, structural | Reads remain inside stored extents |
| BE-Collective | `doc/formal/backend_ir.tex:291-293` | `languages/cq-lang-sequence/src/grading.rs:759-789` | Level has members, is collaborative and participates wholly; operation associative. | Leaf execution is sequential; otherwise checks collaboration and participation/uniformity, using built-in monoids. | exact for the inspected static checks | Collective participation is uniform |
| BE-Separate | `doc/formal/backend_ir.tex:295-296` | `languages/cq-lang-sequence/src/grading.rs:333-360` | Separated sibling levels. | Rejects sibling-local exchange without ancestor publication. | exact, structural | Siblings exchange only through ancestor storage |
| BE-Publication | `doc/formal/backend_ir.tex:301-302` | `languages/cq-lang-sequence/src/publication.rs:27-189,193-245` | Store with checked provenance and consumers. | Derives borrow/alias/owned/parts ownership and constrained deferred fusion; validates native routed-provider ABI. | exact, structural | Publication ownership has checked provenance |
| BE-Boundary | `doc/formal/backend_ir.tex` BE-Boundary | `languages/cq-lang-sequence/src/grading.rs`; `passes/cq-sequence-plan/src/placement.rs` | Maximal total segment between separated stores. | Forms components separated by store barriers; checks one outer domain; records producer level, parts and failure channel. Placement publishes independent union arms even beneath unary consumers such as canon; tasks macro regressions check grading and executed set answers. | exact, structural | Each dispatch has one explicit stored domain; identical-valued occurrences are not conflated |
| BE-RustRepresentation | `doc/formal/backend_ir.tex` (`BE-RustRepresentation`) | `languages/cq-lang-sequence/src/grading.rs` (`BE-RustRepresentation`) | Every read column has identity device representation; other inputs are closed captures. | Unknown/encoded reads require host Rust support; host and CPU task levels support it. | **unverified** | Device expressions remain verbatim. |
| BE-Resource | `doc/formal/backend_ir.tex:313-315` | `languages/cq-lang-sequence/src/grading.rs:222-273`; `languages/cq-lang-sequence/src/resources.rs:70-184` | Checked dispatch; target layout fits level capacity. | Requires layout model for bounded levels, derives demands, invokes layout and rejects excess bytes. | exact, structural | Dispatch resource demand fits its machine |
| PL-Closure | `doc/formal/backend_ir.tex:446-449` | `passes/cq-sequence-plan/src/lib.rs:572-575,623-648`; `passes/cq-sequence-plan/src/rewrites/mod.rs:46-53` | Planner returns program and rewrite trace. | Applies checked rewrite entry points and checks completed machine grading/catalog obligations. | exact, structural | Trace reconstructs a checked final program |
| PL-Precedence | `doc/formal/backend_ir.tex:451-452` | `passes/cq-sequence-plan/src/lib.rs:263-272,551-571`; `passes/cq-sequence-plan/src/decomposition.rs:64-65` | Planner invocation with authored choices. | Rejects machine replacement, skips existing tiles and preserves recorded output protocol. | exact in inspected scheduling paths | Authored scheduling decisions survive planning |
| PL-Det | `doc/formal/backend_ir.tex` (resource recovery, PL-Det) | `passes/cq-sequence-plan/src/lib.rs` (`decompose_in`) | Fixed program, machine, catalog and enumeration order. | Enumerates fixed geometry/staging alternatives; replaces a winner only on strict cost improvement. On machines without a resource-layout model, only when every geometric candidate is inadmissible does it try an untiled host candidate with authored grades/tiles preserved and normal grading/catalog checks. Resource-layout refusals are not bypassed. | exact structurally | A legal parallel candidate is never displaced by host execution. |
| PL-SinkCut | `doc/formal/backend_ir.tex` (resource recovery, PL-SinkCut) | `passes/cq-sequence-plan/src/lib.rs` (`resource_stages`, `sink_cut`) | A resource split after an unauthored flatten. | Follows the flatten's only consumer through unauthored Map/Compact steps streaming it (a Compact may test a lookup); stores the last Compact reached with `store`, else the flatten with `store_level`. Candidates remain checked rewrites and pass BE-Resource/PL-Cost. | exact | Stored rows never exceed the expansion's; filters bound at the expansion precede the store. |
| BE-PrefixBound | `doc/formal/backend_ir.tex` (`BE-PrefixBound`) | `languages/cq-lang-sequence/src/bounds.rs` (`record`, `check`) | Count estimates, full-heading input sets and Physical operators. | Records local bound/key transfers, including Unit and Group (global group has one row); projection keeps row bounds but only surviving keys. Checker admits weaker bounds and either justified keyed-join side. Missing key coverage yields unknown bounds, never a partial-key assumption. | exact, conditional on counts for numeric estimates | Estimates never certify allocation or truncation |
| BE-WitnessSchedule | `doc/formal/backend_ir.tex` (`BE-WitnessSchedule`) | `languages/cq-lang-sequence/src/witness_schedule.rs`; `languages/cq-lang-sequence/src/contract.rs`; `languages/cq-lang-sequence/src/resources.rs` | PH-Witness compact, right relation's checked row bound or a key covered by the probe, recorded positive serial window if present. | Rejects missing extent, insufficient serial window, unknown or duplicate witness names. Otherwise records a cooperative schedule with Stored parents, Direct root-row positions, Dynamic per-parent per-attempt ordinals on fused chains, or no certified positions. An upstream flattened lookup preserves a Direct root position only if its key covers a provider key across all runs. | exact, conditional on numeric evidence | Serial stopping is certified; cooperative parent identities are independent of candidate tiles. GPU launch admissibility is checked in the dialect. |
| EXT-SeqWitness | `doc/formal/backend_ir.tex` (`EXT-SeqWitness`) | `passes/cq-sequence-plan/src/rewrites/witness.rs` (`witness_serial_in`, `witness_cut_in`) | One compact of the named witness; a fresh producer name. | Appends a serial statement, or replaces the witness's parent stream below its tiles and flattens of tiles (never a lookup's flatten) by `Ref(p)` and inserts `p = store` of it (never Canon) before the definition; both pass the construction rewrite checker. | exact, structural | Construction and support unchanged |
| PL-WitnessSchedule | `doc/formal/backend_ir.tex` (`PL-WitnessSchedule`) | `passes/cq-sequence-plan/src/lib.rs` (`witness_advice`) | Cooperative read and checked right-candidate extent. | Plans `witness_serial(w, max(1, extent))` when the extent is at most 32; otherwise leaves the schedule cooperative. | exact, structural | No extent certificate means no serial advice. |
| GPU-Refine (cooperative witnesses) | `doc/formal/gpu.tex` (planning advice and GPU-Refine) | `experiments/gpu/sequence/core/src/plan.rs`; `experiments/gpu/sequence/ir/src/lib.rs` (`refine`); `languages/cq-lang-sequence/src/witness_schedule.rs` (`require_witness_parents`) | Cooperative witness, no stable parent positions, no PL-WitnessSchedule serial window. | After optional retention the GPU adapter advises EXT-SeqWitness to store the parent stream; grading and GPU refinement reject a cooperative witness still lacking a parent-position certificate. | exact, structural | The GPU cut is dialect policy; generic Sequence allows cooperative reads without certified positions. |
| GPU-ElectionSlice | `doc/formal/gpu.tex` (`GPU-ElectionSlice`) | `experiments/gpu/sequence/ir/src/launch.rs` (`first_election`, `derive`, `check`) | Root-loop chain steps, cooperative witness flag, recorded `split_child`. | Caps the split at the first cooperative election, rejecting deeper splits; a Dynamic witness's chain additionally cannot split below its root. | exact, structural | Each parent is elected by one block, never split after competing elections. |
| BE-WitnessCut | `doc/formal/backend_ir.tex` (`BE-WitnessCut`) | `languages/cq-lang-sequence/src/witness_schedule.rs`; `languages/cq-lang-sequence/src/grading.rs`; `passes/cq-sequence-plan/src/placement.rs` | Cooperative witness with one flat noncanonical store as its parent, read only through the witness's parent slot and minted outside a Dynamic witness's dispatch. | Records `RootBound` for a filter-only root path, `Capacity` for an explicit hint, or `Device`. Shared stores and host rows are not dedicated cuts. A dedicated cut does not require a host readback of its count. | exact, structural | A reservation hint is not a proven root bound. |
| GR-RetainPrefix | `doc/formal/gpu.tex` (`GR-RetainPrefix`) | `experiments/gpu/sequence/core/src/plan.rs` (`advise`, `retain`) | GPU producer; root below one tile; first threshold-reaching expansion before unknown bounds; another expansion follows. | Records `retain(e, n, width, threshold)`. Replay reads checked Analysis bounds and validates every chain/policy premise, then applies `store_level`; no advice producer replay. | exact | Only execution shape changes |
| GR-SegmentFanout | `doc/formal/gpu.tex` (`GR-SegmentFanout`) | `experiments/gpu/sequence/core/src/plan.rs` (`advise`) | Recorded retention; later expansion whose lookup covers no provider key. | Records the checked `segment(e, width*items, items)` rewrite. | exact | Only execution shape changes |
| L-Sequence | `doc/formal/backend_ir.tex:727-734` | `passes/cq-sequence-lowering/src/lib.rs:30-128,134-271` | Checked Structures program. | Lowers modes/operators to one-part Sequence, final Count Store, no tiles/grade; a canon let whose rows record moves by value (`Analysis::rows_by_value`) lowers without a Store, like a canon pipe; independent checker validates construction. | exact, with documented membership-projection specialization | Default lowering preserves Physical retention |
| EXT-SeqStore | `doc/formal/backend_ir.tex:759` | `passes/cq-sequence-plan/src/rewrites/mod.rs:93-117` | Selected definition is Flatten. | `store_level` checks selected flatten definitions and preserves support. General `store`/`publish` APIs extend beyond this displayed rule. | exact for `store_level` | Stored flatten preserves support and offsets |
| EXT-SeqTile | `doc/formal/backend_ir.tex:761` | `passes/cq-sequence-plan/src/rewrites/mod.rs:187-220` | Positive tile; selected definition is not an unbounded unknown-length Store. | Rejects that Store shape, then uses structural checking to reject nonpositive geometry. | exact | Tiling preserves the covered domain |
| EXT-SeqGrade | `doc/formal/backend_ir.tex:767` | `passes/cq-sequence-plan/src/rewrites/mod.rs:325-381` | Named machine and placement assignments. | Checks names/duplicates/machine consistency; changes grading only and defers machine validation. | exact | Placement advice does not change construction |
| EXT-MergeRetained | `doc/formal/ir_physical.tex` (EXT-MergeRetained) | `features/rewrites/passes/src/physical.rs` (`merge_joins`) | `let` side not a single-unkeyed-reader canon result. | Treats such canon results as canonical streams; never changes modes. | exact, structural | Merges only on sides that already supply order |
| PL-Evidence | `doc/formal/backend_ir.tex` (`PL-Evidence`) | `passes/cq-sequence-plan/src/rewrites/evidence.rs`; `languages/cq-lang-sequence/src/evidence.rs` | Well-formed sourced planning estimates; planner invocation. | Records source-preserving estimates separately from structural uniqueness, with no key annotation grammar. | exact | Estimates cannot become semantic proof premises |
| BE-Group | `doc/formal/backend_ir.tex:1114-1118` | `languages/cq-lang-sequence/src/contract.rs:966-1049` | Complete distinct valuation store; each group enumerated exactly once. | Checks Physical Group provenance, uniqueness and valid flat/key-disjoint/partial shape. | exact, structural | Aggregates consume complete distinct valuations |
| BE-GroupKey | `doc/formal/backend_ir.tex` (`BE-GroupKey`) | `languages/cq-lang-sequence/src/contract.rs` (`inferred_key`) | IO supplies full-heading input sets. | Shared Physical transfer checks input uniqueness for BE-Group and BE-GroupPartial without evidence keys or a second canon-removal decision. | exact, conditional on IO set contract | Group inputs count each valuation once |
| Sum-Fit; Count-Fit; Fit-Collective | `doc/formal/backend_ir.tex` (Fold semantics) | `languages/cq-lang-cq/src/fit.rs` (report); `passes/cq-physical-realization/src/operators.rs`; `features/sequence-tasks/src/keyed.rs`; `passes/cq-sequence-pull/src/lib.rs` | A plain integer sum or count is exact and requires a static fit derivation. | The fit report derives N and the intervals and lists failing folds, but nothing rejects them; CPU folds add with `+=` in the declared type (release wraps, debug panics); the GPU checks partials with a sticky flag (the checked semantics on a plain type). | **failing** (backend_ir.tex findings 1, 4) | Exact folds equal the Z fold on every target and schedule |
| Op-Fit | `doc/formal/backend_ir.tex` (Fold semantics) | `languages/cq-lang-cq/src/fit.rs` (report) | Arithmetic in `let` and aggregate arguments fits its Rust type. | Reported by the fit report, not enforced; certify evaluates in Z, Rust wraps or panics. | **weaker** (backend_ir.tex finding 3) | Rust evaluation equals Z evaluation |
| BE-NativeBind | `doc/formal/backend_ir.tex` (`BE-NativeBind`) | `languages/cq-lang-sequence/src/contract.rs` (`provider_capability`, `check_native_grading`); `languages/cq-lang-sequence/src/grading.rs` (`require_ranges`) | Each actually checked lookup uses its own provider, result reader and keys. | Records requirements per checked reader and the chosen reader of each Lookup constructor; grading promotes only affected lookup requirements before rechecking native records. An Exact probe and an ordered merge fallback on the same provider/key remain independent; unchecked Physical readers add no requirement. | exact, structural | A reader's native capability is not inferred from another reader's aggregate requirement |

## Findings
Historical findings 1--4 are retained below with their prior resolutions.
Finding 5 concerns machine topology. Contract 7 replaces Finding 6's scalar
name policy with explicit representation and host-Rust capability facts.
Updated rows marked `unverified` have no new verification-run claim.


### 1. Capacity admissibility is re-derived from syntax, not the checked length facts [D] [severity high]

- **Evidence — governing doc:** `doc/formal/backend_ir.tex:298-299`:
  > “`\mathsf{store}\,t` at a separated level (host stores need no bound)”  
  > “`|t|` is in its type before the write (a scan), or a capacity with an overflow flag”

  Inventory: `doc/formal/rules.tsv:242` identifies this as BE-Length.

  **Code:** Structural checking joins actual arm lengths at `languages/cq-lang-sequence/src/contract.rs:1148-1150`:
  ```rust
  if previous.len != next.len {
      previous.len = Len::Unknown(None);
  }
  ```

  Grading instead uses term inequality at `languages/cq-lang-sequence/src/grading.rs:751-755`:
  ```rust
  arms.iter().any(|(_, arm)| self.unknown_length(arm))
      || arms.windows(2).any(|pair| pair[0].1 != pair[1].1)
  ```

  The same function’s unmatched constructors return `false` (`grading.rs:755`); `Map` is absent from its recursive cases (`grading.rs:733-755`). This result controls rejection of an unbounded separated Store at `grading.rs:413-423`.
- **Violation:** The language already computes symbolic lengths, but grading runs a second, less compositional size analysis. Syntactically different equal-length arms can require a spurious capacity. Conversely, a length-preserving Map can carry an unknown length structurally (`contract.rs:663-774`) while grading stops at Map. **[INFERENCE]** Wrapping an unknown-size choice in such a Map can therefore bypass BE-Length. No executable reproducer was run.
- **Belongs in:** Per-node checked size/allocation facts shared by structural checking, grading and placement; distinguish branch-local fixed-cover allocation explicitly rather than recognizing it syntactically.

### 2. Costing reconstructs Group’s execution strategy despite an explicit checked mode [D] [severity med]

- **Evidence — governing doc:** `doc/formal/backend_ir.tex:220-224`:
  > “The checker records each Group’s proven partial mode in `Analysis.partial_groups`…”  
  > “Grading and target interpretations consume these checked modes, rather than rediscovering routing provenance through nested Lookup, Flatten or Choose terms.”

  **Code:** The checker records the mode at `languages/cq-lang-sequence/src/contract.rs:1046-1049`; grading consumes it at `languages/cq-lang-sequence/src/grading.rs:535-537`.

  Costing independently classifies it at `passes/cq-sequence-plan/src/cost.rs:814-819`:
  ```rust
  let contiguous = !fact.layers.is_empty()
      && fact.layers.iter().all(|layer| !matches!(layer, Layer::KeyPart { .. }));
  let partial = !fact.layers.is_empty() && (global || contiguous);
  ```
- **Violation:** Group has several execution interpretations—ordinary grouping, independent keyed parts, and partial aggregation plus host merge. Cost maintains a separate reconstructed layer stack instead of reading the checker’s recorded interpretation. Its `Choose` handler retains the first arm’s `layers` while merging other facts (`cost.rs:932-958`), making this especially sensitive to mixed-shape alternatives. **[INFERENCE]** Mode or merge-cost disagreements can select a materially worse plan without violating support checks.
- **Belongs in:** The existing `Analysis.partial_groups`, consumed with constructor ownership/preorder; checked per-node execution facts for any additional cost geometry.

### 3. Catalog selection silently prefers the existing provider over catalog order [B/F] [severity med]

- **Evidence — governing doc:** `passes/cq-sequence-plan/src/rewrites/catalog.rs:6-7`:
  > “Replace built provider types with the first catalog token satisfying all of their read obligations. Entry order and catalog order are significant.”

  Formal PL-Select says `k = first { k ∈ K | … }` at `doc/formal/backend_ir.tex:458-464`; inventory anchor is `doc/formal/rules.tsv:257`.

  **Code:** `passes/cq-sequence-plan/src/rewrites/catalog.rs:207-209`:
  ```rust
  .min_by_key(|token| match &entry.structure {
      Structure::Built { keyed, .. } => {
          !crate::catalog::matches_type(&token.ty, &keyed.ty)
  ```
  Analogous preference applies to Selection, KeySet and JoinFilter types at `catalog.rs:211-214`.
- **Violation:** A later eligible token matching the existing representation wins over an earlier eligible token. Thus authored provider spelling supplies an undocumented preference in addition to catalog order. The selected representation is recorded afterward, but the selection policy contradicts both the rule and API documentation.
- **Belongs in:** Explicit catalog-selection advice/policy, or the documented first-admissible-token implementation.

### 4. Adaptive planning recognizes generated names instead of recorded optional-filter provenance [C] [severity med]

- **Evidence — governing doc:** `doc/formal/backend_ir.tex:865-869`:
  > “The RPT+ selective-filter heuristic … uses static selectivity evidence when present; otherwise a `choose` reads an already-published count.”

  **Doc: silent on generated-name eligibility**—checked `doc/formal/backend_ir.tex` and `doc/SEQUENCE-PLAN.md`.

  **Code:** `passes/cq-sequence-plan/src/rewrites/adaptive_candidates.rs:94-96`:
  ```rust
  if !symbol_name(&filter.name).starts_with("__lookup_lookup")
      || ModeKind::from(&filter.mode) != ModeKind::Pipe
      || !has_filter(source, &symbol_name(&keyed.right))
  ```

  Eligibility also depends on fresh default lowering at `adaptive_candidates.rs:170-172`:
  ```rust
  let mut lowered = cq_sequence_lowering::compile(&source.structures)?;
  lowered.sequence.output = source.sequence.output.clone();
  Ok(lowered.sequence == source.sequence)
  ```
- **Violation:** Generated spelling is functioning as a semantic/provenance tag. **[INFERENCE]** Alpha-renaming the same checked semijoin construction, or making an otherwise compatible authored scheduling change, can remove adaptive candidates. The public replay transformation has actual support/publication checks; automatic discovery adds an unrelated naming convention and whole-program syntactic gate.
- **Belongs in:** Recorded optional-filter/covering-join provenance from the semantic planning layer, carried into Sequence and checked by adaptive preparation.

### 5. Shared placement assumes a first-child machine spine [E/F] [severity med]

- **Evidence — governing doc:** `doc/formal/backend_ir.tex:665-667`:
  > “Host rows remain at host; publication and stores consumed by lookup or canon use the deepest admissible level, while intervening terms inherit producer placement.”

  **Code:** `passes/cq-sequence-plan/src/placement.rs:192-195`:
  ```rust
  let producer = if publication.len() > 1 {
      machine.root.children[0]
          .children
          .first()
  ```
  Publication is itself selected from `machine.root.children.first()` at `placement.rs:182-190`; alternatives are restricted at `placement.rs:345-346`:
  ```rust
  let selected = [&preferred, &publication, &producer, &host]
      .into_iter()
  ```
- **Violation:** The machine is represented and checked as a tree, but planning substitutes a fixed host→first-child→first-grandchild template. It does not enumerate other branches or deeper admissible levels. **[INFERENCE]** A catalog-supported sibling/deeper execution level can be ignored, producing host fallback or rejection despite a legal placement.
- **Belongs in:** Machine-driven placement candidate enumeration, with the chosen execution/publication levels recorded as existing Grade/Publish advice.

### 6. Contract 7: representation facts replace type-spelling policy

Sequence records `representation { identity [...]; encoded [...]; }` after
evidence. Machine levels record `host_rust`; CPU tasks support host Rust,
whereas device levels require identity representations for every read column.
Unknown and codec-encoded reads cannot justify device Rust. Closed operands
are evaluated at host and encoded for relational `where` comparisons.
There is no `String`, integer, decimal or optional-type classification.
This obligation supersedes the prior spelling-based policy; verification is
left to integration.

### 7. Provider partition advice rejects routing projections that the language and docs support [F] [severity med]

- **Evidence — governing doc:** `doc/formal/backend_ir.tex:242-245`:
  > “The routed provider retains the routing projection `h` and applies it in the written routing-column order to every lookup key. This includes proper subsets and reordered routing tuples; the planner’s default candidate uses the whole canonical lookup key.”

  Formal BE-KeyPartProvider has `L → K` and `K = h ∘ L`, not `K = L`, at `backend_ir.tex:187-190`; inventory is `doc/formal/rules.tsv:227`.

  **Code:** Public provider rewrite, `passes/cq-sequence-plan/src/rewrites/key_partition.rs:822-825`:
  ```rust
  if keyed.level_names().first() != Some(&keys) {
      return Err(syn::Error::new_spanned(
          &advice.name,
          "BE-KeyPartProvider: routing keys must equal the complete outer provider key",
  ```
  Language checking only requires routing-key containment at `languages/cq-lang-sequence/src/contract.rs:1178-1193`. The authored test `languages/cq-lang-sequence/tests/sequence_language.rs:2056-2078` explicitly supplies `[b]` and `[b,a]` routing for an `[a,b]` provider and calls `contract::check`.
- **Violation:** “The default planner chooses the complete key” has become a restriction in the explicit rewrite itself. The language can express/check these representations, but the public advice path cannot construct them.
- **Belongs in:** Explicit routing projection in provider representation advice, checked against lookup keys; whole-key routing should remain only the automatic planner default.

### 8. The roadmap still specifies obsolete capacity and Group restrictions [F] [severity low]

- **Evidence — capacity doc:** `doc/SEQUENCE-PLAN.md:180-181`:
  > “Checks without a machine conservatively require capacities for all unknown-length stores.”

  **Code:** `languages/cq-lang-sequence/src/contract.rs:1116-1119`:
  ```rust
  let capacity = capacity.or(carried);
  fact.len = Len::Unknown(capacity);
  *fact.shape.last_mut().expect("row level") = fact.len.clone();
  ```
  Structural checking records an absent capacity rather than rejecting it. The authored test at `languages/cq-lang-sequence/tests/sequence_language.rs:978-989` explicitly allows the unknown-length host Store and rejects it only after separated grading. This also conflicts with the roadmap’s own “host (and ungraded) stores need none” at `SEQUENCE-PLAN.md:163`.

  **Evidence — Group doc:** `doc/SEQUENCE-PLAN.md:165`:
  > “Grouping executes at host, never per tile or at a separated pool/task.”

  **Code:** `languages/cq-lang-sequence/src/grading.rs:537-540`:
  ```rust
  let partial = self.partial_groups[&self.name(owner)][slot];
  if level != 0
      && !partial
      && (!self.levels[level].children.is_empty() || !self.key_partitioned(inner))
  ```
  Partial groups bypass that host-only rejection. Authored tests at `languages/cq-lang-sequence/tests/sequence_language.rs:2082-2128` grade partial Groups at `pool`.
- **Violation:** Two important admissibility contracts in the roadmap no longer describe the checker. The formal document already describes partial Group modes and host-growable stores, so readers encounter incompatible specifications of the same IR.
- **Belongs in:** One authoritative Sequence language/grading specification, with the roadmap updated to describe current contracts rather than superseded restrictions.

The dominant problem is not that Tile/Store interpretation is wholly absent: `Analysis.tilings`, publication kinds and dispatch producer levels already record much of it.
The remaining leaks are duplicated semantic analyses, syntax/name-based eligibility, and target/topology policy embedded in shared planning.
The highest-risk correction is to make allocation admissibility consume checked size facts; the largest maintainability gains come from consuming recorded Group modes and explicit capability/provenance data.

## Canon strategy regression cases (focused coverage exercised)

Integration reported passing focused Structures, Sequence, selection, planner,
physical realization, Pull, storage and load suites. Pull translation passed
17/17 after correcting a stale assertion. Feature suites passed: own-dialect
239, rewrites 195, storage counters 137, Tasks 63 with one ignored, and
cq-workloads build plus 49 tests. These are focused acceptance results,
not final combined gates, SF1 execution, GPU acceptance, or benchmark evidence.
This documentation worker did not rerun them.

- `runtime/cq-storage/tests/dedup.rs`:
  `whole_stream_sort_removes_nonadjacent_duplicates`,
  `wide_rows_and_opaque_ord_fields_need_no_row_traits`,
  `verified_prefix_runs_still_sort_and_remove_duplicates`, and
  `run_boundaries_are_not_duplicate_identity` cover complete-stream and
  complete-row identity, opaque field ordering, and repeated rows inside
  equal-prefix runs.
- `io/cq-load/tests/prefix_order.rs`:
  `load_check_visits_each_adjacent_pair_once_without_reordering`,
  `unsorted_prefixes_reject_at_the_first_descending_pair`,
  `equal_prefixes_never_imply_unique_rows`, and
  `recovering_rows_discards_the_order_witness` cover load verification and
  witness lifetime. The `PrefixOrdered` compile-fail doctest in
  `runtime/cq-storage/src/dedup.rs` prevents public-field witness forgery.
- `runtime/cq-storage/tests/counters.rs`:
  `sort_canonicalization_does_not_count_hashing_or_set_insertions` keeps
  hash and set-insertion instrumentation specific to actual membership work.
- `features/sequence-tasks/tests/conformance.rs`:
  `canon_sorts_the_whole_stream_across_task_boundaries`;
  `features/sequence-tasks/tests/grading.rs`:
  `tasks_canon_shapes_use_parallel_sort_and_remove_cross_part_duplicates`,
  `tasks_answer_heads_use_parallel_sort_without_hash_or_clone_bounds`, and
  `tasks_wide_valuation_canon_compares_every_field` cover parallel sorting,
  global versus per-part boundaries, computed heads, and wide valuations.
- `features/own-dialect/tests/queries.rs`:
  `consumer_observes_recorded_whole_stream_canon_barriers` checks that push
  callbacks observe the recorded whole-stream Sort barrier, rather than a
  printer-local per-element hash exception.

Hash membership indexes still serve probes. CPU Datalog's DL-InsertNew
hash-seen admission and its consumer-canonical context are unchanged;
these cases do not claim an engine-wide Datalog admission migration.

Parent-owned integration cases:
`languages/cq-lang-structures/tests/structures_language.rs` names
`canon_strategy_rejects_legacy_provider_syntax` and
`ordered_canon_requires_complete_direct_source`;
`passes/cq-sequence-pull/tests/translation.rs` names
`ordered_canon_consumes_verified_source_without_hashing`.
These parser/direct-source regressions are included in the reported focused
coverage. Sort's optional `using Type` is a recorded target
sort/unique implementation; catalog refinement preserves the strategy and
cannot turn Ordered into Sort.
