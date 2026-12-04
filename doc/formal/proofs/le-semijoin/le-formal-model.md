# Lookup & Expand: paper model and mini_linq ownership

**Review document only; no implementation or repository changes.**
[P] = Birler, Kemper, Neumann, *Robust Join Processing with Diamond Hardened Joins*,
PVLDB 17(11):3215–3228 (2024), [DOI](https://doi.org/10.14778/3681954.3681995).
Primary local sources: `/data/design-notes/engine-refs/diamond.pdf` and
`diamond-flow.txt` in the same directory. Repository paths below are relative to
`/data/mini_linq`; design-note paths are relative to `/data/design-notes`.
Rules marked **[FORMALIZATION]** transcribe the paper's definitions/prose into
judgments, not additional published numbered theorems. **[PROPOSAL]** marks IR
choices; **[INFERENCE]** marks deductions. No execution or benchmark was run.

**Numbering correction:** in the published PDF, Eq. (1) defines the relation-set
metavariable `R`; Eq. (2) gives the expression grammar requested as “Eq. 1.”
Both are reproduced below. Eq. (7) is a *non-equivalence*, not a rewrite.
[P §3.3, Eqs. (1)–(8); `engine-refs/diamond.pdf:228-237`.]

## 1. Paper model

### 1.1 Expressions, heads, and legal lookup edges

Let relation names denote distinct query occurrences (including self-joins).
Use calligraphic `\mathcal R` for a set of relations, `rels(S)` for all relations
in an expression, and `H(S)` for its expanded head. A set of relations denotes
their implicit join, **not union of their rows**. Outgoing edges denote iterators;
attributes below an edge are unavailable until expansion.
[P §3.3, Eqs. (1)–(5); `engine-refs/diamond-flow.txt:830-847`.]

$$
\mathcal R ::= \text{any set of relations, including }\varnothing \tag{P1}
$$
$$
S ::= \mathcal R\mid(S)\mid S\to S\mid e(S)\mid head(S). \tag{P2}
$$

**[FORMALIZATION]** `WF` below includes valid occurrence identities and predicate
availability. `JoinEdge(A,B)` means a genuine join predicate connects the sets;
`Avail(θ,L,R)` means its operands occur in the two heads. Internal equalities
already imply any omitted redundant equality. Ordinary Lookup does not evaluate
predicates on hidden tuples; Expand3 explicitly handles a deferred cyclic edge.
[P §3.3 footnote 3; §4 boundary/equality discussion; §3.5.3.]

$$
\frac{WF(L)\quad WF(R)\quad rels(L)\cap rels(R)=\varnothing
\quad JoinEdge(rels(L),rels(R))\quad Avail(\theta,L,R)}
{WF(L\xrightarrow{\theta}R)\quad H(L\to R)=H(L)}\quad\textsc{Lookup-WF}
$$

For ordinary optimizer construction, `θ` contains all nonredundant crossing
conditions after boundary expansion. For the Expand3 construction it contains
only its available primary conditions; the residual predicate is attached to
Expand3. No lookup represents a cross product. Disconnected components need an
explicit product outside this grammar, not a zero-key “lookup.”
[P §3.3 footnote 3; §4; §4.2.]

### 1.2 Eqs. (3)–(8), as rules

`WF(both)` means both sides have the indicated heads, valid lookup edges and
compatible predicate interpretation. Eq. (3)'s empty relation-*set* is a
notational terminator, not a lookup into a zero-row database relation. `head`
extracts the expanded relation-set of a state: Eq. (4) does **not** undo runtime
filtering by projecting a lookup result back to the original unfiltered input.
[P §3.3, Eqs. (1), (3), (4); operational Lookup in §3.2.]

$$
\frac{}{\mathcal R\to\varnothing\equiv\mathcal R}\ (3)
\qquad
\frac{WF(\mathcal R\to S)}{head(\mathcal R\to S)\equiv\mathcal R}\ (4)
$$
$$
\frac{WF(\text{both})}
{e_{\mathcal R_2}((\mathcal R_1\to(\mathcal R_2\to S_2))\to S_3)
\equiv((\mathcal R_1\cup\mathcal R_2)\to S_2)\to S_3}\ (5)
$$
$$
\frac{}{S_1\to S_2\to S_3\equiv S_1\to(S_2\to S_3)}\ (6)
$$
$$
\frac{}{\bigl((S_1\to S_2)\to S_3\bigr)
\not\equiv_{\rm general} S_1\to(S_2\to S_3)}\ (7)
$$
$$
\frac{WF(\text{both})}
{(S_1\to S_2)\to S_3\equiv(S_1\to S_3)\to S_2}\ (8)
$$

Eq. (6) is right association, not associativity; (7) forbids that general
reassociation; (8) permutes sibling lookups without changing their parent.
After complete expansion different factorization states can compute the same
join: equality of final flat answers is not equality of intermediate state.
[P §3.3, Eqs. (6)–(8); §4 minimized states.]

### 1.3 Match-producing denotation, not semijoin plus rejoin

**[FORMALIZATION]** A record contains visible tuple values and named references.
For an immutable table `B` over **records of expression `S`**, let
`M_B(t) = [u ∈ B | θ(t,u)]`. A reference `ι = ref(B,M_B(t))` denotes that exact
match group, including any iterators stored in its records. Treat it as a stable
reiterable group identity; an individual enumeration cursor may advance locally.
[P §3.2 produce/consume pseudocode, Fig. 2; §3.3; Fig. 4.]

$$
\frac{t\in\llbracket L\rrbracket\quad M_B(t)\ne[]\quad
\iota=ref(B,M_B(t))}{(t,\iota)\in\llbracket Lookup_B(L)\rrbracket}
\quad\textsc{Lookup-Hit}
\qquad
\frac{M_B(t)=[]}{Lookup_B(t)=[]}\quad\textsc{Lookup-Miss}
$$
$$
\frac{(t,\iota)\in\llbracket P\rrbracket\quad u\in deref(\iota)}
{t\oplus u\in\llbracket Expand_\iota(P)\rrbracket}\quad\textsc{Expand}
$$
$$
\frac{B=Build_K(\llbracket R_3\rrbracket)}
{\llbracket e_{R_3}(R_2\to R_3)\rrbracket
=\llbracket R_2\bowtie R_3\rrbracket}\quad\textsc{Join-Decompose}
$$

`⊕` merges compatible visible values and carries the child's remaining references.
Lookup emits at most one record per probe tuple; Expand enumerates the stored
matches, **without another search by the original lookup key**. Adjacent Lookup
and Expand can compile to the same machine code as a binary hash join; an
unmaterialized probe-side reference can stay in a register/cache.
[P §3.2 Fig. 2; `engine-refs/diamond-flow.txt:521-547,611-635,855-863`.]

### 1.4 Outer modes (§3.7)

**[FORMALIZATION]** Let `A` = produce-all, `N` = produce-null, `⊥_L/⊥_R` be
null-extended tuples, and `matched(u)` mean some left tuple matched `u` during
Lookup. Ordinary hits use the preceding rule and mark matched build rows if `N`.
[P §3.7 pseudocode and definitions; `engine-refs/diamond-flow.txt:1209-1276`.]

$$
\frac{A\quad M_B(t)=[]}{(t,NULL)\in Lookup^{A,N}_B(L)}
\qquad
\frac{N\quad\text{left input exhausted}\quad u\in B\quad\neg matched(u)}
{(\bot_L,ref(B,[u]))\in Lookup^{A,N}_B(L)}
$$
$$
\frac{(t,NULL)\in P}{t\oplus\bot_R\in Expand(P)}
\qquad
\frac{(A,N)=(1,0),(0,1),(1,1)}
{Expand(Lookup^{A,N}(L,R))=L\ \text{LEFT/RIGHT/FULL OUTER JOIN}\ R}
$$

Unmatched-right emission is a completion action, not a streaming hit; the build
reserves match markers. Null production belongs to Lookup. Expand motion across
these Lookup modes is supported, but arbitrary outer-join/Lookup reorderings
still require compensation. Bloom existence filters cannot replace this exact
operation across outer joins. [P §3.7, displayed counterexample; footnote 8.]

### 1.5 GYO tree and two-phase theorem (§3.4)

**[FORMALIZATION]** For remaining relations `U`, define
`J_U(r)=attrs(r) ∩ ⋃_{s∈U\{r}} attrs(s)` after equality normalization. Start with
`E_r=r`; `attach(E_p,E_r)` adds a sibling lookup edge from the head of `E_p`.
[P §3.4 Fig. 5, footnote 5; §4 redundant-equality discussion.]

$$
\frac{r,p\in U\quad r\ne p\quad\varnothing\ne J_U(r)\subseteq attrs(p)}
{(U,\{E_v\})\Longrightarrow
(U\setminus\{r\},\ E_p:=E_p\to E_r)}\quad\textsc{Remove-Ear}
$$
$$
\frac{Q\text{ connected and }\alpha\text{-acyclic}\quad
(U,E)\Longrightarrow^*(\{r\},E_r)}
{Plan(Q)=e^*(E_r)\quad LookupOnly(E_r)\quad ExpandOnly(e^*)}
\quad\textsc{Two-Phase}
$$

The edge is **containing parent → removed ear**; keeping only ear-removal order
and discarding the parent loses the construction. Descendant tables are built
first. By induction every retained child record has completions in its subtree;
the join-tree separator makes those completions compatible with a surviving
parent. Every root record surviving its lookups, and every record reachable
through its references, extends to a full answer. Expansion therefore cannot
create dangling tuples. This does **not** require every unreachable row in every
built table to be globally reduced. [P §3.4; **[INFERENCE]** induction spelling.]

**[INFERENCE]** For a fixed full equijoin, under the paper's in-memory hash-cost
model, construction is `O(Σ|R|)` and enumeration `O(|Q_full|)` up to query-dependent
constants: `O(Σ|R|+|Q_full|)`, hence the stated instance optimality. Do not replace
`|Q_full|` with a much smaller DISTINCT projection or aggregate result without
additional reasoning. This is an existence theorem, not a promise every chosen
L&E plan is two-phase. [P §3.4; §3.6; `diamond-flow.txt:888-904,957-970,1169-1174`.]

### 1.6 Expand3 and its placement (§§3.5.3, 4.2)

For `R(a,b) ⋈ S(b,c) ⋈ T(c,a)`, build primary tables `S[b]`, `T[a]` and secondary
tables `S[b,c]`, `T[a,c]`. The two primary lookups yield `r,ι_S,ι_T`; they do not
check `S.c=T.c`. Expand3 checks that residual edge while enumerating matches.
[P §3.5.3, unnumbered `expand3` algorithm.]

$$
\frac{s\in deref(\iota_S)\quad t\in deref(\iota_T)\quad s.c=t.c}
{r\oplus s\oplus t\in e^3_{S,T}(r,\iota_S,\iota_T)}
\qquad
\frac{|\iota_S|\le|\iota_T|}
{e^3(r,\iota_S,\iota_T)=
[\,r\oplus s\oplus t\mid s\in\iota_S,\ t\in T[r.a,s.c]\,]}
$$

The opposite branch enumerates `ι_T` and probes `S[r.b,t.c]`. Work is proportional
to the smaller candidate group **plus emitted matches**, not the candidate
Cartesian product; ties may choose either side. Preserve payload multiplicities,
not just the set of `c` values. Probe-side Lookups and Expand3 are not pipeline
breakers. [P §3.5.3, pseudocode and following quadrangle example.]

$$
\frac{\text{new lookup closes a nonredundant cycle}\quad
\text{boundary would require }e_S(R\to S)\quad
\theta=\theta_{RS}\land\theta_{RT}\land\theta_{ST}}
{e_T(e_S(R\to S)\to T)\rightsquigarrow
 e^3_{S,T}((R\to S)\to T)}\quad\textsc{Cycle-Expand3}
$$

This is a qualified candidate rule, not “every required expansion means a cycle”:
a chain's missing boundary attribute also requires expansion in a bad shape.
Keep the genuine-cycle premise and assign all three predicates exactly once.
The paper's §4.2 prose names `R.a=T.a` when describing the missing boundary, but
in its displayed triangle `R.a` is already visible; it is `S.c=T.c` that needs
`S` expanded. [P §§3.5.3, 4.2; **[INFERENCE]** correction of that prose.]

The triangle has `O(N^1.5)` worst-case evaluation for equal-sized inputs under the
stated algorithm. The larger-class existence result additionally requires an
optimal fractional cover in `{0,½,1}`, `|Rmax|≤|Rmin|²` for weight-½ relations,
and binary/ternary joins **and semijoin reductions**. Footnote 6 explicitly says
the implementation omits duplicate/projection treatment needed by its strict
composed-ternary argument. No blanket WCOJ guarantee follows from adding Expand3.
[P §3.5.1 footnote 6; §3.5.2 Lemma 3.2; §3.5.3.]

### 1.7 Optimizer state and first need (§4)

**[FORMALIZATION]** `μ(P)` contracts matching Lookup/Expand pairs via Eq. (5).
It is a tree of relation-sets, with lookups as edges, e.g.
`μ(e_S(R→S)→T) = {R,S}→{T}`. Preserve the cheapest plan **per normalized state**,
not merely per relation subset. Sibling-order equivalence (8) must not create
spurious distinct states. [P §4 minimized expressions and memo insertion.]

$$
\frac{\mu(P)=\mu(P')\quad cost(P)\le cost(P')}
{Memo[rels(P),\mu(P)]:=P}\quad\textsc{Memo}
$$
$$
B(A,B)=\{r\in A\mid\exists s\in B:\ (r,s)\text{ has a nonredundant join condition}\}.
$$
$$
\frac{(A,B)\in connectedComponentPairs(Q)\quad P\in Memo[A]\quad Q'\in Memo[B]
\quad L=e_{B(A,B)}(P)\quad R=e_{B(B,A)}(Q')}
{Candidate(L\to R)}\quad\textsc{Boundary}
$$

Here `e_X` expands the required relation nodes **and their ancestor paths** until
`X⊆H`; it does not expand unrelated descendants. Default expansion is at first
predicate need; `e*` exposes final full output. Track equality classes so a
redundant transitive predicate does not force expansion.
[P §4 `computeBoundary` pseudocode and equality example.]

$$
\frac{L,R\text{ satisfy Boundary}\quad
L'=earlyExpand(L,\widehat{|L|},\widehat{|R|})\quad
R'=earlyExpand(R,\widehat{|R|},\widehat{|L|})}
{Candidate(L'\to R')}\quad\textsc{Early-Expand}
$$

`earlyExpand` is a greedy cardinality-based heuristic, motivated by avoiding
pointer chasing/cache misses for low-multiplicity deferred expansions. The paper
supplies no numeric cutoff or complete reliable-estimate test. Its final block
prints `right=e(p1,req2)`; **[INFERENCE]** use `p2` as in the preceding boundary
block, otherwise the second subplan is lost. The rule is a symmetric mathematical
statement, not an invented exact implementation of that heuristic. Footnote 9
says to underestimate potential Expand cost and refers the full cost function to
a technical report. [P §4; `diamond.pdf:350-395`; `diamond-flow.txt:1416-1421`.]

### 1.8 SIP is separate and optional (§4.1)

$$
\frac{F\supseteq\pi_K(B)\quad\text{later exact matching with }B\text{ remains}}
{ProbeInput:=\{t\in ProbeInput\mid F.mayContain(t[K])\}}\quad\textsc{SIP}
$$

Build Bloom filters during existing hash builds; prefer smaller-input builds
first and filter larger inputs. This is not reverse GYO, not an exact match
reference, and not a prerequisite for the acyclic two-phase theorem. It improves
non-two-phase plans too. The outer-mode counterexample limits unsafe movement.
[P §4.1; §3.7; `diamond-flow.txt:1405-1414,1445-1450`.]

## 2. Materialization: build expressions, stream probes

**[FORMALIZATION]** For every `L→S`, the right side is a build input, even if `S`
is itself an L&E expression. Build its visible records **with their iterators**;
do not replace `S` by `e*(S)`. The left side streams through Lookup. An interior
relation can thus be a streaming *probe input* while its output is being
materialized as its parent's *build input*. [P §3.2 Fig. 4; §3.3 footnote 4.]

$$
\frac{K\subseteq attrs(H(S))\quad S\Downarrow\text{records }(h,\bar\iota)}
{Build_K(S)=\{k\mapsto[(h,\bar\iota)\mid h[K]=k]\}}
\qquad
\frac{B=Build_K(S)}{L\to S=Pipeline(L,Lookup_B)}
$$

The following are **[INFERENCE] concrete instances of Figs. 3–5**, not additional
paper diagrams. All examples are connected equijoins with no unmentioned cross-
branch predicates; build tables remain alive through every referencing expansion.

| Shape and two-phase expression | Materialized sides (dependency order) | Pipelined side and final enumeration |
|---|---|---|
| Chain `A(a,b),B(b,c),C(c,d)`: `e*(A→(B→C))` | Build `C[c]`; stream `B` probing it; build `(B→C)[b]` with rows `(b,c,ι_C)`, not `B⋈C`. | Stream `A`, look up `(B→C)[b]`; expand `ι_B`, then its `ι_C`. Never materialize the root stream or expanded chain solely for these joins. |
| Same chain rooted in middle: `e*((B→A)→C)` | Build `A[b]` and `C[c]`; neither contains child iterators. | Stream `B`, perform both lookups before either expansion; enumerate both match groups. |
| Star `F(k1,…,km),D_i(ki,payload_i)`: `e*(…((F→D1)→D2)…→Dm)` | Build each `D_i[ki]`; no table on `F⋈D_i`. | Stream `F`; keep its `m` references locally; after all hits enumerate their product. |
| Snowflake `F(a,b),D(a,c),E(b,d),L(c,x),M(d,y)`: `e*((F→(D→L))→(E→M))` | Build `L[c]`, `M[d]`; stream `D→L` into a table keyed by `a` storing `ι_L`; stream `E→M` into a table keyed by `b` storing `ι_M`. | Stream `F`; lookup both interior tables; expand `D,E` and inherited `L,M` references. No expanded `D⋈L` or `E⋈M` build. |

“Two-phase” is the operator/data-dependency property (no expansion before a
subsequent ordinary lookup in these plans), **not a demand for a global barrier
materializing all surviving root records**. Each root tuple may flow through its
lookups and then expansions while later root tuples have not yet been read.
Hash builds are the blocking boundaries. [P §3.2 pseudocode/Figs. 3–4; §3.4;
**[INFERENCE]** streaming interpretation.]

## 3. Current implementation: evidence and gaps

### 3.1 Actual printed chain and triangle

The `le_chain`/`le_triangle` CQ source is embedded in their `.vo:1`; separate
`.cq` files for these two names are not present in the inspected fixture set.
The following snippets preserve step/result order and names, omitting declarations.
[`features/planners/tests/fixtures/le_chain.vo:1`, `le_triangle.vo:1`.]

```text
# le_chain.vo:1 — Edge@0(a,b), Edge@1(b,c), Edge@2(d,c)
Edge@0(a,b); Edge@1(b,_); Edge@1(b,c); Edge@2(_,c); Edge@2(d,c);
# le_chain.ra:1
r0=rename Edge(a,b); r1=rename Edge(b,c);
r2=semijoin r0 with r1; r3=natural_join r2 with r1;
r4=rename Edge(d,c);
r5=semijoin r3 with r4; r6=natural_join r5 with r4;
r7=project r6 keep {a,d};
# le_triangle.vo:1
R@0(a,b); S@1(b,_); T@2(_,a); S@1(b,c); T@2(c,a);
# le_triangle.ra:1
r0=rename R(a,b); r1=rename S(b,c); r2=semijoin r0 with r1;
r3=rename T(c,a); r4=semijoin r2 with r3;
r5=natural_join r4 with r1; r6=natural_join r5 with r3;
r7=project r6 keep {a,b,c};
```

**Chain: diagnosis confirmed at VO/RA.** `Edge@1` expands before `Edge@2`'s
lookup because `c` must become visible on the one prefix. The right operands
are base occurrence relations, not `(Edge@1→Edge@2)` records carrying iterators.
The paper's same-root fix is `e*(Edge@0→(Edge@1→Edge@2))`, which probes/builds
`Edge@1→Edge@2` independently of the `Edge@0` stream. Merely delaying a cursor
within the existing chain cannot produce this tree.
[`features/planners/tests/fixtures/le_chain.{vo,ra}:1`; `le_chain.vo.expected:7-21`;
`features/planners/plan/src/le.rs:159-179,191-199`; P §3.4 Fig. 5.]

**Triangle: two preliminary checks, not a paper two-phase plan.** Its checks use
`b` and `a`; after expanding `S`, the final natural join tests `(c,a)` against `T`.
That operation can still reject rows and is not expansion of the earlier `a`-
keyed match reference. For example `R={(1,2)}, S={(2,3)}, T={(4,1)}` passes both
prechecks but has empty full join. **[INFERENCE]** Thus an apparent textual
“lookup,lookup,expand,expand” split proves no no-dangling property. Expand3 would
instead intersect the two stored groups on `c`.
[`features/planners/tests/fixtures/le_triangle.{vo,ra}:1`; P §§3.5.3, 4.2.]

**Qualifications to the diagnosis:** (i) these RA fixtures have two logical
accesses per target, but do not prove two physical hash searches in every backend;
`retain_lookups` can reuse eligible references; (ii) Masks is configured, but both
fixtures have **no extra Masks reductions** because there are no filters;
(iii) Plan-Le invokes `simplify_expansions`, not the distinct generic
`simplify_reductions` producer. H05 does visibly have extra Masks reductions
`Nation←Region`, `Customer←Nation`, `Orders←Customer`.
[`features/rewrites/passes/src/structures/retain_lookups.rs:4-10,21-115`;
`features/planners/tests/fixtures/le_chain.vo.expected:9`, `le_triangle.vo.expected:9`;
`features/planners/plan/src/lib.rs:123-126,226-228,327-340`;
`features/planners/tests/fixtures/le_retail_h05.vo:1`.]

### 3.2 Model-to-implementation gap table

| Paper element | Current contract/implementation | Gap or qualification |
|---|---|---|
| Tree of heads and lookup edges; nested build expression (§3.3, Fig. 4) | VO is a step sequence with source CQ blocks; `ir_vo.tex:4-18,155-180`. `Scope` has one `bound` set/`steps` list; `features/planners/plan/src/le.rs:21-26`. | No independent inner lookup subtree for an atom chain. Existing source blocks are not arbitrary generated lookup-build blocks. |
| Match-producing Lookup / consuming Expand (§3.2) | RL-Check emits `p⋉r`; RL-Join emits `p⋈r`: `doc/formal/passes.tex:815-828`; `passes/cq-relational-lowering/src/lib.rs:573-608`. | Existence-only check loses iterator identity; full read joins again. RA names explicitly promise no reusable iterator: `doc/formal/ir_ra.tex:163-170`. |
| GYO parent→ear tree / two-phase proof (§3.4) | O-LeEarOrder extracts children; code ignores `parent` via `Absorb { child, .. }`: `doc/formal/passes.tex:1520-1523`; `features/planners/plan/src/le.rs:171-189`. | Ear order is not the lookup tree. Automatic outer/written ownership is fixed: `doc/formal/passes.tex:1552-1569`. Chain refutes prose `1605-1613`. |
| Global two-phase property | CK-Le counts each occurrence's lookup/expansion and checks ownership/WF: `doc/formal/passes.tex:1542-1550`; `passes/cq-order/src/le.rs:99-137,165-180`. | Local “lookup before its expansion” does not imply all relevant lookups precede growth; checker certifies neither reference flow nor GYO tree/no dangling tuples. |
| Boundary / minimized-state search / earlyExpand (§4) | Written-chain keys and recursive demand: `features/planners/plan/src/le.rs:63-108,159-164,191-199,262-275`. | First need exists only within fixed written ownership; no tree-of-sets memo or cost-based earlyExpand in this producer. |
| Build records retaining child iterators (Fig. 4) | Structures has `share`/`repr witness`: `doc/formal/ir_structures.tex:34-36`; rewrite finds eager Semi and later Probe: `features/rewrites/passes/src/structures/retain_lookups.rs:21-95`. | Optional representation repair, not semantic producer/consumer identity or a new nested lookup tree. |
| Retained lookup validity (§3.2) | Same build/key/provider, earlier build, eager semi, later probe, key-preserving forwarding path: `languages/cq-lang-structures/src/share.rs:150-221`. | Forwarding excludes Probe/Merge: `share.rs:12-22`; an intervening payload join blocks ordinary reuse. It cannot generally carry a nested lookup through a Fig. 4 build by rearranging the plan. |
| Expand3 (§§3.5.3, 4.2) | Physical `smallest` discovers an adjacent one-new-column probe/check intersection: `doc/formal/ir_physical.tex:159-205`. | Useful adaptive intersection, but not a named pair of L&E iterators or general subplan ternary expansion; no Expand3 operator in current RA/Physical grammar (`ir_ra.tex:6-16`; `ir_physical.tex:6-16`). |
| Optional Bloom SIP (§4.1) vs exact filtering | Plan-Le adds Masks: `doc/formal/passes.tex:1512-1518`; Structures has separate `join_filter`: `doc/formal/ir_structures.tex:32-33`. | Masks is an additional exact reducer, not the paper's iterator mechanism or SIP build-order policy. |
| Outer produce-all/null (§3.7) | VO/RA/Physical grammars: `doc/formal/ir_vo.tex:6-18`, `ir_ra.tex:6-16`, `ir_physical.tex:6-16`. | No corresponding Lookup modes/match-marker semantics. Ordered fallback/anti is not SQL outer Lookup. |
| Eq. (5) state minimization vs deletion (§4) | RA absorption and LE dead-expansion laws: `doc/formal/passes.tex:1648-1718`. | These are flat-result rewrites, not normalization of reference-bearing memo state. Their semantic validity does not supply the missing paper plan. |

`ir_vo.tex`/`ir_ra.tex` in the table mean `doc/formal/ir_vo.tex`/`doc/formal/ir_ra.tex`
(and similarly Physical/Structures). The synthesis correctly identifies the
semijoin/rejoin issue, but “VO already has the right vocabulary” is incomplete:
partial/full reads lack **nested build-expression shape** and reference identity.
Also, first-need/early expansion is a planning choice, not something Structures
may independently decide after the plan is fixed.
[`engine-refs/synthesis.md:28-45,59-84`; `engine-refs/umbra-lookup-expand.md:19-33,49-69`;
`ir-redesign.md:25-30`; P §4.]

## 4. Two remaining architectures [PROPOSAL]

**Decision constraint:** new RA Lookup/Expand grammar or iterator semantics is excluded: RA remains the set-operator DAG, and L&E realizes its joins without changing their answers (`e(R→S)=R⋈S`).

### 4.1 Shape 1 — Existing RA semantics, Physical lowering owns L&E

```text
# Existing RA grammar:
b = natural_join R2 with R3;
q = natural_join R1 with b;
# Proposed Physical grammar/realization, not RA syntax:
B3 = build [key23] R3;
B2 = build [key12] { scan R2; lookup i3 into B3; };
q  = pipe { scan R1; lookup i2 into B2; expand i2; expand i3; };
```

**Required shape:** RA must name a join result as a right/build-side subplan: `R1⋈(R2⋈R3)`, not only `(R1⋈R2)⋈R3`. A star uses `(...(F⋈D1)⋈D2)...`; a snowflake needs interior `D⋈L` and `E⋈M` right operands. **RA already expresses all these**; its names promise no eager materialization and it owns association. [`doc/formal/ir_ra.tex:4-16,40-44,163-170`; P Figs. 3–4.]

**Current production:** flat VO atom steps feed one prefix; ordinary lowering does **not** construct the required bushy chain. VO's hoisted blocks are tied to source occurrences/arms, not arbitrary generated build subplans. Plan-Le fixes the written outer and emits §3.1's flat shape.
“RA can express it” is true; “current Plan-Le/VO lowering supplies it” is false.
[`doc/formal/ir_vo.tex:11-18,155-180`; `passes/cq-relational-lowering/src/lib.rs:577-608`; `doc/formal/passes.tex:1552-1569`; `features/planners/tests/fixtures/le_chain.ra:1`.]

**Owners:** planner → ordinary relational order/association recorded in RA;
VO → source correspondence, scope/dependencies. A checked shape-construction/
reassociation step uses existing RA syntax and preserves predicate/Rust/reduction/
block obligations; it must not silently override current placement contracts.
Physical → probe/build orientation consistent with the DAG, lookup tree after
legal motions, expansion positions/earlyExpand, named iterators, factorized build
boundaries and Expand3. Structures → concrete tables storing nested iterators,
lifetimes, primary/secondary indexes, never a different lookup tree.
Sequence remains a schedule annotation over the realization stack.
[`doc/formal/ir_ra.tex:172-194`; `doc/formal/passes.tex:958-990`;
`ir-redesign.md:25-39,79-99,104-115`; P §§3.2–4.2.]

**Seams:** `γ` flattens factorized records *in the proof*, not by mandatory runtime
materialization. Certificate `C` checks decomposition/motion rules, available keys,
reference provenance/liveness, predicate coverage (including Expand3's deferred
edge), and output. Internal states need not have RA's flat headings:
$$
\frac{WF(A)\quad WF(P)\quad C:A\rightsquigarrow P\quad\gamma(\llbracket P\rrbracket)=\llbracket A\rrbracket}
{A\preceq P}\qquad
\frac{Providers(S)\models\text{named builds, live exact groups, primary/secondary keys of }P}
{(P,S)\text{ realizes }P}
$$
This is whole-plan refinement, not intermediate-node equality or producer replay.
Structures may change layout but cannot enumerate a deferred child early.
[P §§3.2–3.5.3; `ir-redesign.md:25-39,120-133`.]

**Migration/P7:** medium–large. Delete automatic VO partial/full L&E pairing;
produce/check ordinary RA association; a **Physical-owner** branch adds the
reference-capable execution grammar. Separate **Structures-owner** and, only if
needed, **IX-owner** branches add their facts. RA/VO gain no grammar. Direct join
decomposition removes L&E semijoin+rejoin, absorption repair, `retain_lookups`
discovery and Smallest-chain reconstruction from this path; genuine reducers
and unrelated Smallest/retention optimizations remain. [`ir-redesign.md:49-61`; §3.2.]

**Limit:** fixing one RA tree before lowering is not §4's full constructive search
over minimized L&E states. Physical can search motions/decompositions of supplied
shapes; complete alternatives require exposing the relevant ordinary RA shapes
to that search. Ear order alone is insufficient. [P §4; `engine-refs/umbra-lookup-expand.md:19-33,53-69`.]

### 4.2 Shape 2 — Divergent language, VO → LE → Physical (no RA)

```text
LE ::= declarations; named P*; output p
P  ::= leaf relation-map | lookup i(P,P,θ,mode)
     | expand i(P) | expand3 i,j(P,θ) | scoped non-join forms
State ::= Node {expanded relation-set; children: lookup edges to State}
```

**Owners:** LE owns lookup tree/orientation, heads, iterator ids, required/early expansion positions, right-side build expressions and Expand3; its optimizer uses minimized states. VO supplies dependencies/correspondence, not a competing frozen L&E schedule; occurrence provenance dies at that seam.
Physical consumes choices; Structures realizes tables/carriers. LE is standalone, not an embedded upper IR. [P §4; `ir-redesign.md:9-30,79-99`.]

**Seams:** VO→LE checks `⟦VO⟧=⟦e*(LE)⟧` plus exact scope, predicate, Rust, negation/fallback and reduction correspondence. LE→Physical checks a name map preserving every lookup edge, build side, expand position and Expand3 pair, plus `γ(⟦Physical⟧)=⟦e*(LE)⟧`; Structures uses the provider rule above.
Flattening means the selected output, not forced enumeration before projection. Source constructs need complete LE forms or their existing route; CQ fallback is not SQL outer join.
[`doc/formal/ir_vo.tex:41-88,155-180,234-243`; P §§3.3, 3.7; `ir-redesign.md:32-39`.]

**Migration/P7:** large: new language/parser/printer/checker, routing, VO seam and
direct Physical lowering, plus shape 1's realization changes. **LE-owner** adds
only LE grammar; Physical/Structures require separate owner branches; RA stays
unchanged. This path deletes Plan-Le's flat pairing and bypasses RA semijoin+rejoin,
absorption repair, `retain_lookups` inference and Smallest reconstruction.
The ordinary RA path remains for non-L&E plans. [`ir-redesign.md:49-61,79-99`; §3.2.]

## 5. Recommendation and risk [PROPOSAL]

**Prefer shape 1** for two-phase realization of an ordinary chosen join shape: RA already has bushy grammar; fix emitted association, then pull expansion through the build in Physical. Choose shape 2 if constructive L&E-state enumeration itself is the required planning interface. [P Fig. 4, §4; `doc/formal/ir_ra.tex:163-170`.]

**Main risk:** claiming a local probe split implements Fig. 4 while still building
the expanded inner join. The seam must preserve nested-reference lifetimes and
logical multiplicity through materialization/projection; pointer identity is not
row identity. Current same-key forwarding witnesses cannot establish that full
contract. [P Fig. 4; §3.5.1 footnote 6; `languages/cq-lang-structures/src/share.rs:189-221`;
**[INFERENCE]** risk assessment.]

**Review criteria, not checks run:** print chain/snowflake builds holding child iterators, star lookups before expansion, and triangle Expand3 with named groups and secondary indexes; reject invalid lifetimes, missing predicates and zero-edge lookups; distinguish GYO-certified two-phase from general L&E; keep SIP/reducers separate.
