//! GPU-Launch: checked launch records of every graded dispatch.
use crate::Roots;
use cq_lang_sequence::{Analysis, Monoid, Obligation, OutputProtocol, Program, Term};
use cq_lang_structures::Capability;
use cq_lang_structures::physical::symbol_name;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct Machine {
    pub block_threads: u32,
    /// Initial row capacity of a `reserve` output without a declared capacity.
    pub reserve_rows: usize,
    /// GR-RetainPrefix: evidence-bounded rows a stored prefix must reach to
    /// replace a stream root smaller than one root tile as the distributed root.
    pub retain_prefix_rows: usize,
    /// GR-RootTile: root tiles that fill the device (two resident blocks per
    /// SM); a smaller estimated root is cut into about this many tiles.
    pub root_tiles: usize,
    /// Target refinement records concrete provider/storage bindings upstream.
    pub bindings: fn(&cq_lang_structures::physical::Program, &cq_lang_structures::Program, &Program, &cq_lang_structures::Analysis, &crate::Analysis) -> syn::Result<crate::bindings::Bindings>,
    /// Target realization after publication storage is recorded.
    pub realize: fn(&cq_lang_structures::physical::Program, &cq_lang_structures::Program, &Program, &cq_lang_structures::Analysis, &crate::Analysis) -> syn::Result<crate::realization::Realization>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Partition {
    /// Every source has an evidence bound at most `max_rows` and no materialized child.
    One { max_rows: u32 },
    Tiles {
        rows: usize,
    },
    /// Large domains use ordinary root tiles. A nonempty one-tile chain can
    /// distribute the positions of its recorded child level across blocks.
    Fanout { rows: usize },
    /// GPU-RootSpread: root tiles of `clamp(ceil(domain / resident), 1, max_rows)`
    /// rows, `resident` the recorded launch preparation's block capacity. The
    /// resulting tile count caps the grid except when root sharing is recorded.
    /// `max_rows` is the declared tile, else one block pass of source rows.
    Spread {
        max_rows: usize,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Publication {
    Rows,
    DeferredRange { provider: String, keys: Vec<String> },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OffsetScan {
    None,
    DeviceExclusive,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FoldCompletion {
    Local,
    BlockPartials { monoids: Vec<Monoid> },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Synchronization {
    CountAndFailure,
    /// GPU-CallerOwned: count and failure are observed by the enclosing
    /// publication point, never by this dispatch.
    CallerOwned,
    RangeOffsets,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grid {
    /// SM count times actual kernel resident blocks, capped by the part count.
    KernelOccupancy,
    /// One thread per element: `ceil(elements / block_threads)` blocks.
    Elements { block_threads: u32 },
}
/// Cold reservation for an ordinary output dispatch. A seed is never a
/// certificate that the output fits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReservationSeed {
    Zero,
    /// The Store's declared capacity.
    Declared,
    /// The physical result's conditional BE-PrefixBound.
    Evidence(u32),
    /// The machine's default reservation for an undeclared `reserve`.
    Rows(usize),
}

/// Owner of the capacity hint. Only a validated prefix is published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitialCapacity {
    NoStore,
    /// Context-local compiled dispatch state, initialized from the seed.
    DispatchCount(ReservationSeed),
    /// The arena's last validated count (GPU-ReservePrevious).
    PreviousCount,
}
/// Output compaction: each lane gathers its live stripe items and the block
/// reserves one contiguous output range per stripe batch. A fold result
/// publishes through a per-row reservation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reservation {
    StripeBatch,
}
/// Implementation scope of a fold at its stripe level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FoldScope {
    /// Block partials over the whole dispatch domain, then the combine step.
    Whole,
    /// Block-local fold enclosing the first `n` local tiles of its level.
    Tiles(usize),
}
/// The list a split fills: a unit (a root group's product, a lane's range) of
/// more than `tiny` rows is appended to a list of at most `entries` units
/// instead of being expanded by the block that found it; a later launch
/// divides the listed units' rows evenly among blocks. A unit past
/// `entries` is expanded in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitList {
    pub tiny: u32,
    pub entries: usize,
}
/// How a strip's range expansion is divided among blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Split {
    /// The block that owns the parent batch expands its ranges (with the
    /// launch's expansion pool, if it has one).
    #[default]
    None,
    /// GPU-OutputSplit: the chain's last expansion, whose children are
    /// written straight to the output; listed ranges are written by a split
    /// launch after the dispatch.
    Output(SplitList),
    /// GPU-LevelSplit: the chain's first expansion, followed by another;
    /// a level launch runs the rest of the chain over the listed ranges.
    Level(SplitList),
}
/// One strip-mined level: the dispatch source, then each expanding lookup in
/// pre-order. Implicit tile defaults are resolved here, never in a printer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Strip {
    /// Rows per expansion batch; None at the source, which uses `partition`.
    pub rows: Option<usize>,
    /// Rows per lane per stripe batch.
    pub items: usize,
    /// Nested local partitions after the level's first tile.
    pub nested: Vec<usize>,
    pub fold: Option<FoldScope>,
    /// Selected with the launch's balance ([`select_balance`]).
    pub split: Split,
}
/// GPU-FactorRoot: a chain's root rows grouped by `keys`, the root columns
/// its operations read, which are the root source's leading physical fields.
/// The chain runs once per group, on the group's first row. `payload` are
/// the root's other columns, which only the output reads. With an
/// output-read payload column the group's row interval travels in `group`
/// and the terminal writes each leaf row times the group's rows (product);
/// with none (`group == None`) the root is the distinct key projection.
/// GPU-OutputSplit: a product's heavy units go to `split`'s list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactorRoot {
    pub keys: Vec<String>,
    pub payload: Vec<String>,
    pub group: Option<String>,
    pub split: Option<SplitList>,
}
/// The units a chain's root is divided into before its first strip runs.
/// Selected once, before printing ([`select_balance`]); a printer reads them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RootUnits {
    /// GPU-FactorRoot: one unit per key group instead of one per row.
    pub factor: Option<FactorRoot>,
    /// GPU-RootSelect: a select launch first keeps the root positions whose
    /// first lookup has a match (of a factored root, each group's first row
    /// only); the dispatch reads those positions.
    pub select: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainExecution {
    pub strips: Vec<Strip>,
    /// Last child strip at which a one-tile root must split; an earlier scan
    /// with enough children for the grid claims the split first.
    pub split_child: Option<usize>,
    pub roots: RootUnits,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Execution {
    pub partition: Partition,
    pub block_threads: u32,
    pub publication: Publication,
    pub offsets: OffsetScan,
    pub fold: FoldCompletion,
    pub synchronization: Vec<Synchronization>,
    pub capacity: InitialCapacity,
    pub reservation: Reservation,
    /// One record per publication chain, in Sequence constructor order.
    pub chains: Vec<ChainExecution>,
    pub share: Share,
    pub meta: Meta,
}

/// GPU-ResidentMeta: where a launch attempt's count, failure and claim-cursor
/// words live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meta {
    /// A fresh zeroed allocation per attempt.
    Fresh,
    /// The arena's resident words, zero on entry. The last block to finish
    /// publishes count and failure to the arena's result words and re-zeroes
    /// every word the launch used, so no attempt allocates or clears metadata.
    Resident,
}

/// GPU-ExpansionShare: how blocks divide the descendants of a root tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Share {
    /// The block that claimed the root tile expands all of its descendants.
    None,
    /// At every expansion, a block holding more than `min_chunks` child
    /// batches publishes its expansion state to one of `slots` pool slots;
    /// idle blocks copy the state and claim batches until all are claimed.
    Expansions { slots: usize, min_chunks: usize },
    /// GPU-FrontierResume: after its first batch, a producer may save an
    /// expansion with at least `min_chunks` remaining while a later pass
    /// exists. The dispatch runs `passes` (≥ 2) launches; each later launch
    /// partitions the batches saved by the one before among its blocks.
    Frontier { slots: usize, min_chunks: usize, passes: u32 },
}

/// Pool slots for published expansions under `Spread`.
pub const SHARE_SLOTS: usize = 256;
/// An expansion with more child batches left than this is published, and only
/// while blocks wait with nothing to steal. A bound of 32 left ranges no block
/// could hand out: in DOOP kernels whose batches cost tens of microseconds,
/// those ranges (stolen halves included) ended most launches while the other
/// blocks idled. Below 4, small cheap expansions pay the offer's barriers and
/// copies for no shorter tail (Polonius).
pub const SHARE_MIN_CHUNKS: usize = 4;

// The arena frontier layout uses `FRONTIER_SLOTS` lengths followed by an
// aligned u64 prefix in the resident pool. This is not the general stealing
// pool: 256 slots saturated in 9-94 heavy invocations per dataset of
// #126/#132 (R10Shape-data/trace, `cq_frontier` lines), keeping their work in
// the producing block; 1,024 slots of up to 8.2 KB descriptors are 8.4 MB
// per pool.
const FRONTIER_SLOTS: usize = 1024;
// A frontier producer offers an expansion with at least this many batches
// left (R10Finish: s11-m8 traces).
const FRONTIER_MIN_CHUNKS: usize = 2;

/// Formal rule GPU-Launch: grading records partition, fold completion and
/// synchronization before emission; target realization owns launch preparation.
pub(crate) fn derive(
    physical: &cq_lang_structures::physical::Program,
    structure_analysis: &cq_lang_structures::Analysis,
    program: &Program,
    analysis: &Analysis,
    refinement: &crate::Program,
    machine: &Machine,
) -> syn::Result<Vec<Execution>> {
    if machine.block_threads == 0 {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            "GPU-Launch: zero block width",
        ));
    }
    let (definitions, published, sources) = chain_sources(program, analysis);
    let physical: BTreeMap<_, _> = physical.program.definitions
        .iter()
        .map(|d| (symbol_name(&d.name), &d.operator))
        .collect();
    let mut host_results = BTreeSet::new();
    let mut host_references = BTreeSet::new();
    for definition in &program.sequence.definitions {
        let name = symbol_name(&definition.name);
        if analysis
            .levels
            .get(&name)
            .is_some_and(|level| level.len() == 1)
            && !published.contains(&name)
        {
            references(
                &definition.term,
                &definitions,
                &sources,
                &mut host_references,
            );
            if let Some(result) = analysis.results.get(&name) {
                let mut pending = vec![result.clone()];
                while let Some(result) = pending.pop() {
                    if host_results.insert(result.clone()) {
                        if let Some(operator) = physical.get(&result) {
                            pending.extend(operator.operands().into_iter().map(symbol_name));
                        }
                    }
                }
            }
        }
    }
    let final_name = program
        .sequence
        .definitions
        .last()
        .map(|d| symbol_name(&d.name));
    let mut executions = Vec::with_capacity(analysis.dispatches.len());
    for dispatch in &analysis.dispatches {
        let mut execution = Execution {
            partition: Partition::Tiles {
                rows: dispatch.parts.unwrap_or(machine.block_threads as usize),
            },
            block_threads: machine.block_threads,
            publication: Publication::Rows,
            offsets: OffsetScan::None,
            fold: FoldCompletion::Local,
            synchronization: vec![Synchronization::CountAndFailure],
            capacity: InitialCapacity::NoStore,
            reservation: Reservation::StripeBatch,
            chains: Vec::new(),
            share: Share::None,
            meta: Meta::Fresh,
        };
        if let Some(name) = dispatch
            .inner_stores
            .iter()
            .rev()
            .find(|name| matches!(definitions[*name], Term::Store { .. }))
        {
            let term = definitions[name];
            let (inner, declared) = if let Term::Store { inner, capacity } = term {
                (inner.as_ref(), capacity.is_some())
            } else {
                (term, false)
            };
            // Formal rule GPU-DispatchReservation: seed the ordinary dispatch's
            // context-local count slot; neither a seed nor history is a bound.
            execution.capacity = match dispatch.concatenation {
                OutputProtocol::Reserve if refinement.previous => InitialCapacity::PreviousCount,
                _ if declared => InitialCapacity::DispatchCount(ReservationSeed::Declared),
                _ => {
                    let seed = match prefix_rows(analysis, name) {
                        Some(rows) => ReservationSeed::Evidence(rows),
                        None if dispatch.concatenation == OutputProtocol::Reserve => {
                            ReservationSeed::Rows(machine.reserve_rows)
                        }
                        None => ReservationSeed::Zero,
                    };
                    InitialCapacity::DispatchCount(seed)
                }
            };
            let chains = linear(inner, &definitions, &sources, analysis);
            // BE-WitnessSchedule: a Dynamic witness's ordinals are minted once
            // per parent row, so its chain's root loop is never sliced.
            let dynamic_chain = holds_dynamic(inner, &definitions, &sources, analysis);
            if chains.iter().any(|steps| tile_fold_over_witness(steps)) {
                return Err(syn::Error::new(
                    proc_macro2::Span::call_site(),
                    "BE-WitnessSchedule: a tile-scoped fold above a cooperative witness needs a store between them",
                ));
            }
            for steps in &chains {
                let mut dimensions = Vec::new();
                for step in steps {
                    match step {
                        Step::Tile { .. } => dimensions.push(true),
                        Step::Lookup(..) => dimensions.push(false),
                        Step::Flatten => {
                            dimensions.pop();
                        }
                        Step::Fold(monoid) if dimensions.last() != Some(&true) => {
                            match &mut execution.fold {
                                FoldCompletion::Local => {
                                    execution.fold = FoldCompletion::BlockPartials {
                                        monoids: vec![monoid.clone()],
                                    }
                                }
                                FoldCompletion::BlockPartials { monoids } => {
                                    monoids.push(monoid.clone())
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if chains.len() == 1
                    && Some(name) != final_name.as_ref()
                    && !host_references.contains(name)
                    // A witness cut publishes flat parent rows (BE-WitnessCut).
                    && !analysis.witness_cut_publications.contains_key(name)
                    && analysis.results.get(name).is_some_and(|result| {
                        !structure_analysis.built.contains_key(result)
                            && !host_results.contains(result)
                    })
                {
                    // A cooperative witness publishes its parents, never a deferred range.
                    if let Some(at) = steps.iter().rposition(|s| matches!(s, Step::Lookup(_, _, false))) {
                        if steps[at + 1..]
                            .iter()
                            .all(|s| matches!(s, Step::Flatten | Step::Store))
                            && steps[at + 1..].iter().any(|s| matches!(s, Step::Flatten))
                        {
                            let Step::Lookup(provider, keys, _) = &steps[at] else {
                                unreachable!()
                            };
                            if analysis.obligations.iter().any(|o| {
                                matches!(o,
                                Obligation::Provider { provider: p, keys: k, instance, .. }
                                if p == provider && k == keys
                                    && structure_analysis.providers.get(&instance.token)
                                        .is_some_and(|declaration| declaration.facts.contiguous_range))
                            }) {
                                execution.publication = Publication::DeferredRange {
                                    provider: provider.clone(),
                                    keys: keys.clone(),
                                };
                                execution.offsets = OffsetScan::DeviceExclusive;
                                execution
                                    .synchronization
                                    .push(Synchronization::RangeOffsets);
                            }
                        }
                    }
                }
            }
            let deferred = match &execution.publication {
                Publication::DeferredRange { provider, keys } => Some((provider, keys)),
                Publication::Rows => None,
            };
            execution.chains = chains
                .iter()
                .map(|steps| {
                    let mut strips = Vec::new();
                    for (operations, source) in levels(steps, deferred) {
                        strips.push(strip(operations, source, machine.block_threads as usize));
                    }
                    ChainExecution { strips, split_child: None, roots: RootUnits::default() }
                })
                .collect();
            let width = dispatch.parts.unwrap_or(machine.block_threads as usize);
            if (refinement.roots != Roots::Spread || !fold_free(&execution))
                && underfilled_expansion(&execution, &chains, analysis, width)
            {
                execution.partition = Partition::Fanout { rows: width };
                for (steps, chain) in chains.iter().zip(&mut execution.chains).filter(|_| !dynamic_chain) {
                    if chain.strips.len() > 1 && root_estimate(steps, analysis).is_none_or(|n| n <= width as u128) {
                        // A slice below a cooperative election would split the
                        // elected subset again: the first witness is the latest.
                        let children = root_loop_children(steps, chain);
                        let children = first_election(steps).map_or(children, |election| children.min(election));
                        chain.split_child = (children != 0).then_some(children);
                    }
                }
            } else if dispatch.parts.is_none()
                && let Some(max_rows) = root_bound(&execution, &chains, analysis)
                && max_rows <= execution.block_threads
            {
                execution.partition = Partition::One { max_rows };
            }
        }
        if let Some(max_rows) = spread_rows(refinement, &execution, dispatch.parts) {
            execution.partition = Partition::Spread { max_rows };
            execution.share = shared_expansions(&execution);
        }
        execution.meta = resident_meta(&execution);
        executions.push(execution);
    }
    Ok(executions)
}

/// Formal rule GPU-RootSpread: under `roots spread`, a fold-free dispatch with
/// a publication records `Spread`, bounded by its declared distributed tile or
/// else one block pass of its widest source strip. Folds keep their declared
/// partition, because block-local fold scopes depend on the root tile.
fn spread_rows(refinement: &crate::Program, execution: &Execution, parts: Option<usize>) -> Option<usize> {
    (refinement.roots == Roots::Spread
        && !execution.chains.is_empty()
        && fold_free(execution))
        .then(|| {
            parts.unwrap_or_else(|| {
                let items = execution
                    .chains
                    .iter()
                    .filter_map(|chain| chain.strips.first())
                    .map(|strip| strip.items)
                    .max()
                    .unwrap_or(1);
                execution.block_threads as usize * items
            })
        })
}

fn root_result<'a>(steps: &'a [Step], analysis: &'a Analysis) -> Option<&'a String> {
    match steps.first()? {
        Step::Rows(name) => Some(name),
        Step::Stored(name) => analysis.results.get(name),
        _ => None,
    }
}

fn root_rows(steps: &[Step], analysis: &Analysis) -> Option<u128> {
    analysis.prefix_bounds.get(root_result(steps, analysis)?)?.rows
}

/// BE-PrefixEstimate of the root: geometry advice, never a capacity.
fn root_estimate(steps: &[Step], analysis: &Analysis) -> Option<u128> {
    analysis.prefix_bounds.get(root_result(steps, analysis)?)?.estimate
}

// A whole fold's suffix executes in its combine kernel, not in the root loop.
fn root_loop_children(steps: &[Step], chain: &ChainExecution) -> usize {
    steps.iter().take_while(|s| !matches!(s, Step::Fold(_)))
        .filter(|s| matches!(s, Step::Lookup(..)))
        .take(chain.strips.len().saturating_sub(1)).count()
}

/// The root-loop child (1-based, as `split_child`) of the first cooperative
/// witness: its candidates are elected per parent, so every CTA must reach
/// it with the same parents and no slice may lie deeper (GPU-ChildSlice).
/// Formal rule GPU-ElectionSlice: a child slice lies at or above the first cooperative witness lookup of its root loop; derivation records min(children, first election) and the checker rejects a deeper slice, so blocks elect disjoint parents.
fn first_election(steps: &[Step]) -> Option<usize> {
    steps
        .iter()
        .take_while(|s| !matches!(s, Step::Fold(_)))
        .filter(|s| matches!(s, Step::Lookup(..)))
        .position(|s| matches!(s, Step::Lookup(_, _, true)))
        .map(|at| at + 1)
}

// Formal rule GPU-OnePart: the evidence for every source must fit a block,
// and no strip may materialize a child. Deferred ranges publish parents.
fn root_bound(execution: &Execution, chains: &[Vec<Step>], analysis: &Analysis) -> Option<u32> {
    if chains.is_empty() { return None; }
    chains.iter().zip(&execution.chains).try_fold(0u32, |max, (steps, chain)| {
        if chain.strips.len() != 1 { return None; }
        Some(max.max(u32::try_from(root_rows(steps, analysis)?).ok()?))
    })
}

// Formal rule GPU-DistributeExpansion: tile-local folds must preserve their
// exact cover. Whole-domain folds instead combine the blocks' disjoint work.
fn underfilled_expansion(
    execution: &Execution, chains: &[Vec<Step>], analysis: &Analysis, width: usize,
) -> bool {
    execution.chains.iter().flat_map(|c| &c.strips)
        .all(|s| !matches!(s.fold, Some(FoldScope::Tiles(_))))
        && chains.iter().zip(&execution.chains).any(|(steps, chain)| {
            root_loop_children(steps, chain) != 0
                && root_estimate(steps, analysis).is_none_or(|rows| rows <= width as u128)
        })
}

fn fold_free(execution: &Execution) -> bool {
    execution.fold == FoldCompletion::Local
        && execution.chains.iter().flat_map(|chain| &chain.strips)
            .all(|strip| strip.fold.is_none())
}

fn expanding_spread(execution: &Execution) -> bool {
    matches!(
        (&execution.partition, execution.chains.as_slice()),
        (Partition::Spread { .. }, [chain]) if chain.strips.len() >= 2
    )
}

/// Formal rule GPU-ExpansionShare: a spread single-chain dispatch that expands
/// at least once may hand any expansion's child batches to other blocks. A
/// block whose expansion holds more than `min_chunks` batches publishes the
/// expansion's block state (parents, range begins, offsets) to one of `slots`
/// pool slots; every batch is claimed exactly once, by the owner or by an idle
/// block that copied the state, so the published multiset is unchanged.
fn shared_expansions(execution: &Execution) -> Share {
    if expanding_spread(execution) {
        Share::Expansions { slots: SHARE_SLOTS, min_chunks: SHARE_MIN_CHUNKS }
    } else {
        Share::None
    }
}

fn prefix_rows(analysis: &Analysis, store: &str) -> Option<u32> {
    let result = analysis.results.get(store)?;
    u32::try_from(analysis.prefix_bounds.get(result)?.rows?).ok()
}

/// Formal rule GPU-ResidentMeta: an arena terminal (`reserve_previous`, the
/// recorded arena protocol) without a block-partial combine keeps its metadata
/// in the arena's resident words. The combine kernel reads the dispatch's
/// words after the main kernel, so a block-partial fold keeps fresh words.
fn resident_meta(execution: &Execution) -> Meta {
    if execution.capacity == InitialCapacity::PreviousCount
        && execution.fold == FoldCompletion::Local
    {
        Meta::Resident
    } else {
        Meta::Fresh
    }
}

/// Sequence definitions, dispatch publications, and the publication
/// boundaries where a dispatch chain stops (completed or host stores).
fn chain_sources<'a>(
    program: &'a Program,
    analysis: &Analysis,
) -> (
    BTreeMap<String, &'a Term>,
    BTreeSet<String>,
    BTreeSet<String>,
) {
    let definitions: BTreeMap<_, _> = program
        .sequence
        .definitions
        .iter()
        .map(|d| (symbol_name(&d.name), &d.term))
        .collect();
    let published: BTreeSet<_> = analysis
        .dispatches
        .iter()
        .filter_map(|d| {
            d.inner_stores
                .iter()
                .rev()
                .find(|name| matches!(definitions[*name], Term::Store { .. }))
                .cloned()
        })
        .collect();
    let mut sources = published.clone();
    sources.extend(
        program
            .sequence
            .definitions
            .iter()
            .filter_map(|definition| {
                let name = symbol_name(&definition.name);
                (matches!(definition.term, Term::Store { .. })
                    && analysis
                        .levels
                        .get(&name)
                        .is_some_and(|level| level.len() == 1))
                .then_some(name)
            }),
    );
    (definitions, published, sources)
}

/// Strip-mined levels of one chain in pre-order: the source, then the
/// remainder after each expanding lookup. A fold placed at a level splits its
/// walk at the fold; a deferred-range lookup closes the chain without a level.
fn levels<'a>(
    steps: &'a [Step],
    deferred: Option<(&String, &Vec<String>)>,
) -> Vec<(&'a [Step], bool)> {
    fn level<'a>(
        operations: &'a [Step],
        source: bool,
        deferred: Option<(&String, &Vec<String>)>,
        output: &mut Vec<(&'a [Step], bool)>,
    ) {
        output.push((operations, source));
        let at = fold_scope(operations, source).and_then(|_| {
            operations
                .iter()
                .position(|step| matches!(step, Step::Fold(_)))
        });
        match at {
            Some(at) => {
                walk(&operations[..at], deferred, output);
                walk(&operations[at + 1..], deferred, output);
            }
            None => walk(operations, deferred, output),
        }
    }
    fn walk<'a>(
        operations: &'a [Step],
        deferred: Option<(&String, &Vec<String>)>,
        output: &mut Vec<(&'a [Step], bool)>,
    ) {
        for (at, step) in operations.iter().enumerate() {
            if let Step::Lookup(provider, keys, witness) = step {
                let rest = &operations[at + 1..];
                if !witness
                    && deferred == Some((provider, keys))
                    && rest
                        .iter()
                        .all(|step| matches!(step, Step::Flatten | Step::Store))
                {
                    return;
                }
                level(rest, false, deferred, output);
                return;
            }
        }
    }
    let mut output = Vec::new();
    level(steps, true, deferred, &mut output);
    output
}

/// Tiles of a level before its first expanding lookup or fold.
fn local_tiles(operations: &[Step]) -> Vec<(usize, Option<usize>)> {
    operations
        .iter()
        .take_while(|step| !matches!(step, Step::Lookup(..) | Step::Fold(_)))
        .filter_map(|step| match step {
            Step::Tile { n, items } => Some((*n, *items)),
            _ => None,
        })
        .collect()
}

/// Innermost open partition: a tile index, or None for an open lookup/none.
fn active_tile(operations: &[Step]) -> Option<usize> {
    let mut partitions = Vec::new();
    for (index, step) in operations.iter().enumerate() {
        match step {
            Step::Tile { .. } => partitions.push(Some(index)),
            Step::Lookup(..) => partitions.push(None),
            Step::Flatten => {
                partitions.pop();
            }
            _ => {}
        }
    }
    partitions.last().copied().flatten()
}

/// A fold whose open tile encloses a cooperative witness would group the
/// witness's candidate strip, not its logical parent positions.
fn tile_fold_over_witness(steps: &[Step]) -> bool {
    steps.iter().enumerate().any(|(at, step)| {
        matches!(step, Step::Fold(_))
            && active_tile(&steps[..at]).is_some_and(|tile| {
                steps[tile + 1..at].iter().any(|step| matches!(step, Step::Lookup(_, _, true)))
                    && !steps[tile + 1..at].iter().any(|step| matches!(step, Step::Store))
            })
    })
}

/// The level's fold scope: the fold's innermost open partition is a tile of
/// this level, or the whole domain at the source with no open tile.
fn fold_scope(operations: &[Step], source: bool) -> Option<FoldScope> {
    let at = operations
        .iter()
        .position(|step| matches!(step, Step::Fold(_)))?;
    let target = active_tile(&operations[..at]);
    let next = operations
        .iter()
        .position(|step| matches!(step, Step::Lookup(..)))
        .unwrap_or(at)
        .min(at);
    let current = active_tile(&operations[..next]);
    if !(source && target.is_none()) && (target != current || target.is_none()) {
        return None;
    }
    Some(match target {
        None => FoldScope::Whole,
        Some(target) => FoldScope::Tiles(
            operations[..=target]
                .iter()
                .filter(|step| matches!(step, Step::Tile { .. }))
                .count(),
        ),
    })
}

/// Resolve a level's implicit strip defaults: omitted items cover a tile with
/// one block pass, an expansion without a tile batches one block of children,
/// and an untiled level processes one item per lane.
fn strip(operations: &[Step], source: bool, block: usize) -> Strip {
    let tiles: Vec<_> = local_tiles(operations)
        .into_iter()
        .map(|(n, items)| (n, items.unwrap_or(n.div_ceil(block))))
        .collect();
    Strip {
        rows: (!source).then(|| tiles.first().map_or(block, |tile| tile.0)),
        items: tiles.last().map_or(1, |tile| tile.1),
        nested: tiles.iter().skip(1).map(|tile| tile.0).collect(),
        fold: fold_scope(operations, source),
        split: Split::None,
    }
}

fn resident_raw_terminal<'a>(
    analysis: &'a crate::Analysis,
    index: usize,
) -> Option<&'a crate::publication::PublicationRecord> {
    let dispatch = &analysis.dispatches[index];
    let (terminal, _) = analysis.output.as_ref()?;
    if dispatch.inner_stores.last() != Some(terminal) || !analysis.previous(dispatch) {
        return None;
    }
    let execution = &analysis.launches[index];
    if execution.meta != Meta::Resident
        || execution.capacity != InitialCapacity::PreviousCount
        || execution.publication != Publication::Rows
        || execution.offsets != OffsetScan::None
        || execution.fold != FoldCompletion::Local
    {
        return None;
    }
    analysis.gpu_publications.get(terminal).filter(|record| record.arena.is_some())
}

/// Formal rule GPU-CallerOwned: the enclosing binding can own completion of
/// a raw terminal append only when no subsequent Sequence operation needs
/// its length, offsets, or partial folds. Intermediate stores stay private.
/// Caller-owned output cannot replay an incomplete witness attempt.
/// A witness cut without a host bound may overflow on the device and replay
/// the original terminal, which a mutated head cursor cannot (BE-WitnessCut);
/// so may a Dynamic witness's ordinal domain (BE-WitnessSchedule).
fn admits_caller_owned(analysis: &crate::Analysis, index: usize) -> bool {
    use crate::publication::{Granularity, PackedKeys, PublicationStorage};
    analysis
        .witness_cut_publications
        .values()
        .all(|capacity| matches!(capacity, cq_lang_sequence::WitnessCutCapacity::RootBound { .. }))
        && !analysis.witness_schedules.values().any(dynamic)
        && resident_raw_terminal(analysis, index).is_some_and(|record| {
            matches!(&record.storage,
                PublicationStorage::PackedKeys(PackedKeys { granularity: Granularity::Rows, .. }))
        })
}

/// Checked GPU-IR rewrite at a binding-requested head terminal: the eligible
/// dispatch's completion becomes caller-owned. A refusal leaves the ordinary
/// arena protocol untouched; an accepted rewrite must satisfy GPU-Launch.
pub fn request_caller_owned(program: &Program, analysis: &mut crate::Analysis) -> syn::Result<bool> {
    let Some(index) = (0..analysis.dispatches.len()).find(|&index| {
        admits_caller_owned(analysis, index)
            && matches!(
                analysis.launches[index].synchronization.as_slice(),
                [Synchronization::CountAndFailure] | [Synchronization::CallerOwned]
            )
    }) else {
        return Ok(false);
    };
    analysis.launches[index].synchronization[0] = Synchronization::CallerOwned;
    check(program, analysis)?;
    Ok(true)
}

/// Formal rule GPU-FrontierResume: a resident raw terminal with a single
/// expanding, fold-free spread chain can publish its unfinished intervals
/// in one launch and resume them before the same arena attempt completes.
fn admits_frontier(analysis: &crate::Analysis, index: usize) -> bool {
    let execution = &analysis.launches[index];
    resident_raw_terminal(analysis, index).is_some()
        && analysis.refinement.roots == Roots::Spread
        && expanding_spread(execution)
        && fold_free(execution)
}

/// Checked GPU-IR rewrite of the graded terminal's expansion share at an
/// explicit arena request. Unlike caller-owned completion, an unsupported
/// frontier is a translation error.
pub fn request_frontier(program: &Program, analysis: &mut crate::Analysis, passes: u32) -> syn::Result<()> {
    if passes < 2 {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            "GPU-FrontierResume requires at least two passes",
        ));
    }
    let index = (0..analysis.dispatches.len()).find(|&index| {
        matches!(analysis.launches[index].share, Share::Expansions { slots: SHARE_SLOTS, .. })
            && admits_frontier(analysis, index)
    });
    let Some(index) = index else {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            "GPU-FrontierResume requires a resident raw arena terminal with a single expanding, fold-free spread chain and the standard expansion pool",
        ));
    };
    analysis.launches[index].share =
        Share::Frontier { slots: FRONTIER_SLOTS, min_chunks: FRONTIER_MIN_CHUNKS, passes };
    check(program, analysis)
}

/// GPU-Launch: what a launch's recorded balance must satisfy whatever
/// selected it. Root units divide one chain; a select needs the spread
/// root it resizes; a factored root has disjoint, nonempty keys and payload
/// and carries its group interval in a payload column. A launch fills at
/// most one output list: a product root's, or that of one chain's last
/// expansion. A level split takes the first of several expansions of a
/// caller-owned single chain. Split chains publish rows, hold no fold and
/// no child slice, and expand ranges of a root that is not a product.
fn balance(execution: &Execution) -> Result<(), &'static str> {
    let listed = |list: &SplitList| (1..=u32::MAX as usize).contains(&list.entries);
    let mut output_lists = 0usize;
    for chain in &execution.chains {
        let RootUnits { factor, select } = &chain.roots;
        if (factor.is_some() || *select) && execution.chains.len() != 1 {
            return Err("root units divide a single chain");
        }
        if *select && !matches!(execution.partition, Partition::Spread { .. }) {
            return Err("GPU-RootSelect requires a spread root");
        }
        if let Some(FactorRoot { keys, payload, group, split }) = factor {
            let distinct: std::collections::BTreeSet<&String> = keys.iter().chain(payload).collect();
            if keys.is_empty() || payload.is_empty() || distinct.len() != keys.len() + payload.len() {
                return Err("GPU-FactorRoot requires disjoint, nonempty key and payload columns");
            }
            if group.as_ref().is_some_and(|group| !payload.contains(group)) {
                return Err("GPU-FactorRoot carries its group interval in a payload column");
            }
            if group.is_some() != split.is_some() || split.as_ref().is_some_and(|list| !listed(list)) {
                return Err("GPU-OutputSplit: exactly a product root lists its heavy products");
            }
            output_lists += usize::from(split.is_some());
        }
        let product = factor.as_ref().is_some_and(|factor| factor.group.is_some());
        for (level, strip) in chain.strips.iter().enumerate() {
            let list = match &strip.split {
                Split::None => continue,
                Split::Output(list) => {
                    if level == 0 || level + 1 != chain.strips.len() {
                        return Err("GPU-OutputSplit splits a chain's last expansion");
                    }
                    output_lists += 1;
                    list
                }
                Split::Level(list) => {
                    if level != 1
                        || chain.strips.len() < 3
                        || execution.chains.len() != 1
                        || execution.synchronization != [Synchronization::CallerOwned]
                    {
                        return Err("GPU-LevelSplit splits the first of several expansions of a caller-owned single chain");
                    }
                    list
                }
            };
            if !listed(list)
                || product
                || chain.split_child.is_some()
                || execution.publication != Publication::Rows
                || chain.strips.iter().any(|strip| strip.fold.is_some())
            {
                return Err("a split expansion publishes rows of a chain without a fold, child slice or product root");
            }
        }
    }
    if output_lists > 1 {
        return Err("GPU-OutputSplit: a launch fills one output list");
    }
    Ok(())
}

/// The balance selected for one chain: its root units and one split per
/// strip (the source strip, which expands nothing, never splits).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainBalance {
    pub roots: RootUnits,
    pub splits: Vec<Split>,
}

/// Checked GPU-IR refinement of one launch's balance, selected once before
/// printing: each chain's root units and strip splits, and whether the
/// recorded expansion pool is kept. Dropping the pool records `Share::None`
/// (the block that claimed a root tile expands all of its descendants),
/// which is always a valid schedule; a frontier's relaunches need their
/// descriptors.
pub fn select_balance(execution: &Execution, chains: Vec<ChainBalance>, pool: bool) -> syn::Result<Execution> {
    let error = |message: &str| syn::Error::new(proc_macro2::Span::call_site(), format!("GPU-Launch: {message}"));
    if chains.len() != execution.chains.len() {
        return Err(error("every chain records its balance"));
    }
    let mut selected = execution.clone();
    for (chain, balance) in selected.chains.iter_mut().zip(chains) {
        if balance.splits.len() != chain.strips.len() {
            return Err(error("every strip records its split"));
        }
        chain.roots = balance.roots;
        for (strip, split) in chain.strips.iter_mut().zip(balance.splits) {
            strip.split = split;
        }
    }
    if !pool {
        if matches!(selected.share, Share::Frontier { .. }) {
            return Err(error("GPU-FrontierResume keeps its descriptor pools"));
        }
        selected.share = Share::None;
    }
    balance(&selected).map_err(error)?;
    Ok(selected)
}

/// GPU-Launch checker: validate supplied launch records against the
/// checked dispatches without selecting defaults. Any positive implicit strip
/// is sound; explicit tiles, fold scopes and the output protocol are facts.
/// Offset scans and synchronization follow the recorded publication kind.
pub fn check(program: &Program, analysis: &crate::Analysis) -> syn::Result<()> {
    let error = |message: &str| {
        syn::Error::new(
            proc_macro2::Span::call_site(),
            format!("GPU-Launch: {message}"),
        )
    };
    if analysis.launches.len() != analysis.dispatches.len() {
        return Err(error("dispatch lacks its launch record"));
    }
    let (definitions, _, sources) = chain_sources(program, analysis);
    for (index, (dispatch, execution)) in analysis.dispatches.iter().zip(&analysis.launches).enumerate() {
        if execution.block_threads == 0 {
            return Err(error("zero block width"));
        }
        if matches!(execution.partition, Partition::Tiles { rows: 0 }) {
            return Err(error("zero partition rows"));
        }
        // GPU-OffsetScan: deferred lengths need an exclusive scan and its
        // total/failure readback after the producer's count/failure readback.
        // Rows have neither range offsets nor a range readback.
        let (offsets, synchronization): (_, &[Synchronization]) = match &execution.publication {
            Publication::Rows if execution.synchronization == [Synchronization::CallerOwned] => {
                if !admits_caller_owned(analysis, index) {
                    return Err(error("GPU-CallerOwned requires a resident raw packed-key terminal"));
                }
                (OffsetScan::None, &[Synchronization::CallerOwned])
            }
            Publication::Rows => (OffsetScan::None, &[Synchronization::CountAndFailure]),
            Publication::DeferredRange { .. } => (
                OffsetScan::DeviceExclusive,
                &[
                    Synchronization::CountAndFailure,
                    Synchronization::RangeOffsets,
                ],
            ),
        };
        if execution.offsets != offsets {
            return Err(error("offset scan contradicts the recorded publication"));
        }
        if execution.synchronization.as_slice() != synchronization {
            return Err(error(
                "synchronization contradicts the recorded publication",
            ));
        }
        // Explicit roots policy fixes spread geometry, independent of estimates.
        let spreads = analysis.refinement.roots == Roots::Spread
            && !execution.chains.is_empty()
            && fold_free(execution);
        let partition = match &execution.partition {
            Partition::Spread { max_rows } =>
                spreads && *max_rows > 0 && dispatch.parts.is_none_or(|parts| parts == *max_rows),
            Partition::Fanout { rows } =>
                !spreads && *rows > 0 && dispatch.parts.is_none_or(|parts| parts == *rows),
            Partition::Tiles { rows } => !spreads && dispatch.parts.is_none_or(|parts| parts == *rows),
            Partition::One { max_rows } =>
                !spreads && dispatch.parts.is_none() && *max_rows <= execution.block_threads,
        };
        if !partition {
            return Err(error(
                "root partition contradicts the recorded roots policy",
            ));
        }
        balance(execution).map_err(|message| error(message))?;
        // GPU-ExpansionShare: sharing is optional; when recorded, the dispatch
        // is a spread single chain that expands at least once, with between
        // one and 65,536 pool slots and a u32 batch threshold.
        if let Share::Expansions { slots, min_chunks } = execution.share {
            if !expanding_spread(execution)
                || !(1..=65_536).contains(&slots)
                || u32::try_from(min_chunks).is_err()
            {
                return Err(error(
                    "expansion sharing requires a spread single-chain dispatch that expands",
                ));
            }
        }
        if let Share::Frontier { slots, min_chunks, passes } = execution.share {
            if !admits_frontier(analysis, index)
                || slots != FRONTIER_SLOTS
                || min_chunks == 0
                || u32::try_from(min_chunks).is_err()
                || passes < 2
            {
                return Err(error(
                    "GPU-FrontierResume requires a resident expanding spread arena terminal, a 1024-slot pool, a positive u32 batch threshold and at least two passes",
                ));
            }
        }
        // GPU-ResidentMeta: fresh words are always sound; resident words need
        // the arena terminal protocol without a block-partial combine.
        if execution.meta == Meta::Resident
            && !(execution.capacity == InitialCapacity::PreviousCount
                && execution.fold == FoldCompletion::Local)
        {
            return Err(error(
                "resident metadata contradicts the arena terminal protocol",
            ));
        }
        let Some(name) = dispatch
            .inner_stores
            .iter()
            .rev()
            .find(|name| matches!(definitions[*name], Term::Store { .. }))
        else {
            if execution.capacity != InitialCapacity::NoStore {
                return Err(error("capacity without a publication store"));
            }
            if !execution.chains.is_empty() || !matches!(execution.partition, Partition::Tiles { .. }) {
                return Err(error("chain records without a publication store"));
            }
            continue;
        };
        let Term::Store { inner, capacity } = definitions[name] else {
            unreachable!()
        };
        use InitialCapacity::DispatchCount;
        let evidence = prefix_rows(analysis, name);
        let capacity = if analysis.previous(dispatch) {
            execution.capacity == InitialCapacity::PreviousCount
        } else {
            match (&dispatch.concatenation, &execution.capacity, capacity) {
                (OutputProtocol::Bounded | OutputProtocol::Count | OutputProtocol::Reserve,
                    DispatchCount(ReservationSeed::Declared), Some(_)) => true,
                (OutputProtocol::Count | OutputProtocol::Reserve,
                    DispatchCount(ReservationSeed::Evidence(rows)), None) => Some(*rows) == evidence,
                (OutputProtocol::Count, DispatchCount(ReservationSeed::Zero), None) => evidence.is_none(),
                (OutputProtocol::Reserve, DispatchCount(ReservationSeed::Rows(rows)), None) => {
                    evidence.is_none() && *rows > 0
                }
                _ => false,
            }
        };
        if !capacity {
            return Err(error("initial capacity contradicts the output protocol"));
        }
        let deferred = match &execution.publication {
            Publication::DeferredRange { provider, keys } => Some((provider, keys)),
            Publication::Rows => None,
        };
        let chains = linear(inner, &definitions, &sources, analysis);
        if chains.len() != execution.chains.len() {
            return Err(error("chain records differ from the publication's chains"));
        }
        if let Partition::One { max_rows } = execution.partition
            && root_bound(execution, &chains, analysis).is_none_or(|bound| bound > max_rows)
        {
            return Err(error("GPU-OnePart: one part lacks bounded non-expanding root evidence"));
        }
        // Formal rule GPU-FanoutLegal: check the supplied geometry, not the
        // estimates or the last-child preference used to select it.
        let fanout = matches!(execution.partition, Partition::Fanout { .. });
        if fanout {
            if execution.chains.iter().flat_map(|c| &c.strips)
                .any(|s| matches!(s.fold, Some(FoldScope::Tiles(_))))
            {
                return Err(error("GPU-FanoutLegal: fanout cannot split a tile-local fold"));
            }
            if !chains.iter().zip(&execution.chains).any(|(s, c)| root_loop_children(s, c) > 0) {
                return Err(error("GPU-FanoutLegal: fanout requires a materialized root-loop child"));
            }
        }
        let dynamic_chain = holds_dynamic(inner, &definitions, &sources, analysis);
        for (steps, record) in chains.iter().zip(&execution.chains) {
            if record.split_child.is_some_and(|i| !fanout || i == 0 || i > root_loop_children(steps, record)) {
                return Err(error("GPU-ChildSlice: split must name a materialized root-loop child of a fanout partition"));
            }
            if record.split_child.is_some() && dynamic_chain {
                return Err(error("GPU-ChildSlice: a Dynamic witness's chain is never split below its root"));
            }
            if record.split_child.zip(first_election(steps)).is_some_and(|(split, election)| split > election) {
                return Err(error("GPU-ChildSlice: a split may not lie below the first cooperative witness election"));
            }
            let levels = levels(steps, deferred);
            if levels.len() != record.strips.len() {
                return Err(error("strip records differ from the chain's levels"));
            }
            for ((operations, source), strip) in levels.into_iter().zip(&record.strips) {
                let tiles = local_tiles(operations);
                let explicit_items = tiles.last().and_then(|tile| tile.1);
                let sound = strip.items > 0
                    && explicit_items.is_none_or(|items| items == strip.items)
                    && strip
                        .nested
                        .iter()
                        .eq(tiles.iter().skip(1).map(|tile| &tile.0))
                    && match (source, strip.rows) {
                        (true, None) => true,
                        (false, Some(rows)) => {
                            rows > 0 && tiles.first().is_none_or(|tile| tile.0 == rows)
                        }
                        _ => false,
                    }
                    && strip.fold == fold_scope(operations, source)
                    && (strip.fold != Some(FoldScope::Whole)
                        || matches!(execution.fold, FoldCompletion::BlockPartials { .. }));
                if !sound {
                    return Err(error("strip record contradicts its tiles or fold scope"));
                }
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
enum Step {
    Rows(String),
    Stored(String),
    Tile { n: usize, items: Option<usize> },
    /// Expanding lookup; `true` for a cooperative PH-Witness, which expands its
    /// candidates like Lookup+Flatten and then yields each parent position once.
    Lookup(String, Vec<String>, bool),
    Flatten,
    Store,
    Fold(Monoid),
    Other,
}
fn dynamic(schedule: &cq_lang_sequence::WitnessSchedule) -> bool {
    matches!(schedule, cq_lang_sequence::WitnessSchedule::Cooperative { parents: Some(cq_lang_sequence::WitnessParents::Dynamic { .. }) })
}

/// The publication's own term (through unpublished references) reads a
/// Dynamic witness.
fn holds_dynamic(term: &Term, defs: &BTreeMap<String, &Term>, published: &BTreeSet<String>, analysis: &Analysis) -> bool {
    let recurse = |term: &Term| holds_dynamic(term, defs, published, analysis);
    match term {
        Term::Rows(_) => false,
        Term::Ref(name) => {
            let name = symbol_name(name);
            !published.contains(&name) && defs.get(&name).is_some_and(|term| recurse(term))
        }
        Term::Compact(name, inner) if matches!(inner.as_ref(), Term::Lookup { .. }) => {
            analysis.witness_schedules.get(&symbol_name(name)).is_some_and(dynamic) || recurse(inner)
        }
        Term::Map(_, inner)
        | Term::Compact(_, inner)
        | Term::Flatten(inner)
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Canon(inner)
        | Term::Tile { inner, .. }
        | Term::PartitionK { inner, .. }
        | Term::Lookup { inner, .. }
        | Term::Store { inner, .. } => recurse(inner),
        Term::Choose(arms) => arms.iter().any(|(_, arm)| recurse(arm)),
        Term::Union(arms) => arms.iter().any(recurse),
    }
}

fn linear(
    term: &Term,
    defs: &BTreeMap<String, &Term>,
    published: &BTreeSet<String>,
    analysis: &Analysis,
) -> Vec<Vec<Step>> {
    let lookup = |provider: &syn::Ident, keys: &[syn::Ident]| {
        let mut keys: Vec<_> = keys.iter().map(symbol_name).collect();
        keys.sort();
        (symbol_name(provider), keys)
    };
    let (inner, steps) = match term {
        Term::Rows(name) => return vec![vec![Step::Rows(symbol_name(name))]],
        Term::Union(arms) => {
            return arms
                .iter()
                .flat_map(|arm| linear(arm, defs, published, analysis))
                .collect();
        }
        Term::Choose(arms) => {
            return arms
                .iter()
                .flat_map(|(_, arm)| linear(arm, defs, published, analysis))
                .collect();
        }
        Term::Ref(name) => {
            let name = symbol_name(name);
            return if published.contains(&name) {
                vec![vec![Step::Stored(name)]]
            } else {
                linear(defs[&name], defs, published, analysis)
            };
        }
        Term::Compact(name, inner) if matches!(inner.as_ref(), Term::Lookup { .. }) => {
            let Term::Lookup { provider, keys, inner } = inner.as_ref() else {
                unreachable!()
            };
            // BE-WitnessSchedule: cooperative candidates are a payload expansion level.
            if matches!(
                analysis.witness_schedules.get(&symbol_name(name)),
                Some(cq_lang_sequence::WitnessSchedule::Cooperative { .. })
            ) {
                let (provider, keys) = lookup(provider, keys);
                (inner.as_ref(), vec![Step::Lookup(provider, keys, true), Step::Flatten])
            } else {
                (inner.as_ref(), vec![Step::Other])
            }
        }
        Term::Map(_, inner)
        | Term::Compact(_, inner)
        | Term::Canon(inner)
        | Term::Group(_, inner) => (inner.as_ref(), vec![Step::Other]),
        Term::Flatten(inner) => (inner.as_ref(), vec![Step::Flatten]),
        Term::Store { inner, .. } => (inner.as_ref(), vec![Step::Store]),
        Term::Tile { inner, n, items } => (
            inner.as_ref(),
            vec![Step::Tile {
                n: *n,
                items: *items,
            }],
        ),
        Term::Fold(monoid, inner) => (inner.as_ref(), vec![Step::Fold(monoid.clone())]),
        Term::Lookup {
            provider,
            keys,
            inner,
        } => {
            let (provider, keys) = lookup(provider, keys);
            let step = if analysis.capabilities.get(&(provider.clone(), keys.clone()))
                == Some(&Capability::Membership)
            {
                Step::Other
            } else {
                Step::Lookup(provider, keys, false)
            };
            (inner.as_ref(), vec![step])
        }
        Term::PartitionK { inner, .. } => (inner.as_ref(), vec![Step::Other]),
    };
    let mut chains = linear(inner, defs, published, analysis);
    for chain in &mut chains {
        chain.extend(steps.iter().cloned());
    }
    chains
}
fn references(
    term: &Term,
    defs: &BTreeMap<String, &Term>,
    sources: &BTreeSet<String>,
    output: &mut BTreeSet<String>,
) {
    match term {
        Term::Ref(name) => {
            let name = symbol_name(name);
            if output.insert(name.clone()) && !sources.contains(&name) {
                references(defs[&name], defs, sources, output);
            }
        }
        Term::Rows(_) => {}
        Term::Choose(arms) => {
            for (_, arm) in arms {
                references(arm, defs, sources, output);
            }
        }
        Term::Union(arms) => {
            for arm in arms {
                references(arm, defs, sources, output);
            }
        }
        Term::Map(_, inner)
        | Term::Compact(_, inner)
        | Term::Flatten(inner)
        | Term::Canon(inner)
        | Term::Group(_, inner)
        | Term::Fold(_, inner)
        | Term::Store { inner, .. }
        | Term::Tile { inner, .. }
        | Term::Lookup { inner, .. }
        | Term::PartitionK { inner, .. } => references(inner, defs, sources, output),
    }
}

#[cfg(test)]
mod witness_tests {
    use super::*;

    #[test]
    fn a_tile_fold_may_not_group_a_cooperative_witness_candidate_strip() {
        let witness = |cooperative| Step::Lookup("s".into(), vec!["a".into()], cooperative);
        let tile = || Step::Tile { n: 8, items: None };
        let chain = |steps: Vec<Step>| [vec![Step::Rows("l".into())], steps].concat();
        let fold = || Step::Fold(Monoid::Count);
        assert!(tile_fold_over_witness(&chain(vec![tile(), witness(true), Step::Flatten, fold()])));
        // A store between the witness and the fold reduces materialized parents.
        assert!(!tile_fold_over_witness(&chain(vec![tile(), witness(true), Step::Flatten, Step::Store, fold()])));
        // Whole-domain folds and ordinary expansions keep their scopes.
        assert!(!tile_fold_over_witness(&chain(vec![witness(true), Step::Flatten, fold()])));
        assert!(!tile_fold_over_witness(&chain(vec![tile(), witness(false), Step::Flatten, fold()])));
        // A tile opened after the witness groups compacted parents only.
        assert!(!tile_fold_over_witness(&chain(vec![witness(true), Step::Flatten, tile(), fold()])));
    }
}
