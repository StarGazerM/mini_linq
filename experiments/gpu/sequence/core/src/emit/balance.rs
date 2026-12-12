//! GPU-Launch balance selection: formal rules GPU-FactorRoot, GPU-RootSelect,
//! GPU-ExpansionShare, GPU-OutputSplit and GPU-LevelSplit.
//!
//! How a dispatch's work is divided among blocks is selected here, once per
//! dispatch and before any of its kernels is printed. The result is a launch
//! record accepted by [`cq_lang_gpu::select_balance`]; the printer reads that
//! record and selects nothing. This module reads checked facts and folded
//! chains only: it produces no device code and records no parameter use.

use std::collections::BTreeSet;

use cq_lang_gpu::publication::FlatRows;
use cq_lang_gpu::{ChainBalance, Execution, FactorRoot, Partition, RootUnits, Share, Split, SplitList, Synchronization};
use cq_lang_sequence::ResourceAllocation;

use super::{Chain, Compiler, Operation, error, output_slots};

/// GPU-OutputSplit: every nonempty unit, at most 2^18 listed. A unit written
/// in place occupies one warp for its rows whatever their number, so listing
/// small units too lets the split kernel fill every thread (DOOP -0.2..-0.8 %).
const OUTPUT_LIST: SplitList = SplitList { tiny: 0, entries: 1 << 18 };
/// GPU-LevelSplit: ranges of more than 32 children, at most 2^16 listed.
const LEVEL_LIST: SplitList = SplitList { tiny: 32, entries: 1 << 16 };

/// What the dispatch's publication fixes for the selection.
pub(super) struct Published<'a> {
    pub publication: &'a str,
    /// The deferred range provider the dispatch itself publishes, if any.
    pub virtual_range: Option<&'a str>,
    pub packed_columns: Option<&'a Vec<String>>,
    pub flat_layout: Option<&'a FlatRows>,
    /// A witness cut assigns an ordinal to each bag parent of this
    /// publication: equal root rows are not interchangeable.
    pub witness_cut: bool,
    /// SQ-ExpansionCounters: every expansion counts its children in place.
    pub counters: bool,
}

/// Select every chain's root units and strip splits, and whether the
/// recorded expansion pool is kept.
pub(super) fn select(
    compiler: &Compiler<'_>,
    published: &Published<'_>,
    execution: &Execution,
    chains: &[Chain],
) -> syn::Result<Execution> {
    let mut selected = Vec::with_capacity(chains.len());
    let mut pool = true;
    // A launch fills one output list.
    let mut listed = false;
    for (index, (chain, record)) in chains.iter().zip(&execution.chains).enumerate() {
        // Root units divide the dispatch's only chain, read from its source.
        let rooted = chains.len() == 1 && chain.stored.is_none();
        let mut factor = if rooted && !published.witness_cut {
            factor_root(compiler, published, chain)?
        } else {
            None
        };
        let select = rooted
            && matches!(execution.partition, Partition::Spread { .. })
            && selects(compiler, published, chain);
        // GPU-ExpansionShare: one expansion over the original roots is
        // distributed by the root tiles alone, without a pool of polling
        // helpers. A select can concentrate expensive ranges in a few tiles,
        // and a cooperative witness schedule keeps its pool. An `unshared;`
        // terminal drops the pool of any other expanding dispatch: its blocks
        // each expand their own root tile.
        if matches!(execution.share, Share::Expansions { .. })
            && !cooperative(chain)
            && (compiler.unshared || (record.strips.len() == 2 && !select))
        {
            pool = false;
        }
        // GPU-OutputSplit: a product root lists its heavy products.
        let product = factor.as_mut().is_some_and(|factor| {
            factor.split = factor.group.is_some().then_some(OUTPUT_LIST);
            factor.split.is_some()
        });
        listed |= product;
        let mut splits = vec![Split::None; record.strips.len()];
        if !product {
            let single_head = chains.len() == 1 && execution.synchronization == [Synchronization::CallerOwned];
            let (level, output) = split_expansions(compiler, published, index, chain, record, single_head, !listed)?;
            if let Some(level) = level {
                splits[level] = Split::Level(LEVEL_LIST);
            }
            if let Some(output) = output {
                splits[output] = Split::Output(OUTPUT_LIST);
                listed = true;
            }
        }
        selected.push(ChainBalance { roots: RootUnits { factor, select }, splits });
    }
    cq_lang_gpu::select_balance(execution, selected, pool)
}

/// GPU-LevelSplit and GPU-OutputSplit eligibility of one chain: the strips
/// of its level-split and output-split expansions.
///
/// The terminal requests splits (`split;`). A split expansion is a keyed
/// range read of a run or radix provider with nothing that needs a lane's
/// own state: no witness, smallest probe, whole-relation read, fold, child
/// slice, deferred range or in-place child count. The output split takes the
/// chain's last expansion when only flattens, tiles and maps that keep every
/// row follow it (a dropped row would leave its reserved output row
/// unwritten). The level split takes the first expansion of a caller-owned
/// single chain when another expansion follows and its parents carry no
/// witness ordinal.
fn split_expansions(
    compiler: &Compiler<'_>,
    published: &Published<'_>,
    index: usize,
    chain: &Chain,
    record: &cq_lang_gpu::ChainExecution,
    single_head: bool,
    output_free: bool,
) -> syn::Result<(Option<usize>, Option<usize>)> {
    let expansions: Vec<usize> = chain.operations.iter().enumerate()
        .filter(|(_, operation)| matches!(operation, Operation::Lookup { membership: false, .. }))
        .map(|(at, _)| at)
        .collect();
    let (Some(&first), Some(&last)) = (expansions.first(), expansions.last()) else {
        return Ok((None, None));
    };
    if !compiler.output_split
        || published.virtual_range.is_some()
        || published.counters
        || record.split_child.is_some()
        || chain.operations.iter().any(|operation| matches!(operation, Operation::Fold(_)))
        // Strip `k` is the chain's `k`-th expansion.
        || expansions.len() + 1 != record.strips.len()
    {
        return Ok((None, None));
    }
    let splittable = |at: usize| {
        matches!(&chain.operations[at], Operation::Lookup { provider, keys, smallest: None, witness: None, .. }
            if !keys.is_empty()
                && !compiler.rows.whole_lookups.contains_key(provider)
                && (compiler.rows.run_provider(provider) || compiler.rows.has_radix_provider(provider)))
    };
    let mut output = None;
    let rest = &chain.operations[last + 1..];
    if output_free
        && splittable(last)
        && rest.iter().all(|operation| matches!(operation, Operation::Flatten | Operation::Tile | Operation::Map(..)))
    {
        let mut drops = false;
        for operation in rest {
            if let Operation::Map(name, input) = operation {
                drops |= compiler.rows.map_filters(name, input)?;
            }
        }
        if !drops {
            output = Some(expansions.len());
        }
    }
    // The first expansion's recorded payload parents (BE-Resource).
    let ordinal = compiler.analysis.resources.get(published.publication)
        .and_then(|resource| resource.shape.chains.get(index))
        .into_iter()
        .flatten()
        .find(|allocation| !matches!(allocation, ResourceAllocation::Fold))
        .is_some_and(|allocation| matches!(allocation,
            ResourceAllocation::WitnessPayload { .. } | ResourceAllocation::OrdinalPayload { .. }));
    let level = (single_head && first != last && splittable(first) && !ordinal).then_some(1);
    Ok((level, output))
}

/// The chain holds a witness range read, whose schedule is cooperative.
fn cooperative(chain: &Chain) -> bool {
    chain.operations.iter().any(|operation| {
        matches!(operation, Operation::Lookup { witness: Some(_), membership: false, .. })
    })
}

/// GPU-RootSelect eligibility: after the root strip's own tile and flatten,
/// the chain's first step is a plain range expansion of a radix or run
/// provider other than the range this dispatch publishes.
fn selects(compiler: &Compiler<'_>, published: &Published<'_>, chain: &Chain) -> bool {
    let Some(Operation::Lookup { provider, membership: false, negated: false, smallest: None, witness: None, .. }) =
        chain.operations.iter().find(|operation| !matches!(operation, Operation::Tile | Operation::Flatten))
    else {
        return false;
    };
    published.virtual_range != Some(provider.as_str())
        && (compiler.rows.has_radix_provider(provider) || compiler.rows.run_provider(provider))
}

/// GPU-FactorRoot eligibility, structural and per chain: the terminal's
/// recorded request, a plain gathered terminal (no deferred range), a sorted
/// run source whose physical fields `0..|J|` are exactly the root columns any
/// operation reads and at least one other root column nothing but the output
/// reads, with no store, fold, canonicalization or witness range read (the
/// terminal is a set).
fn factor_root(
    compiler: &Compiler<'_>,
    published: &Published<'_>,
    chain: &Chain,
) -> syn::Result<Option<FactorRoot>> {
    if !compiler.factor_roots || published.virtual_range.is_some() {
        return Ok(None);
    }
    if chain.operations.iter().any(|operation| {
        matches!(
            operation,
            Operation::Store
                | Operation::Fold(_)
                | Operation::Canon
                | Operation::Lookup { witness: Some(_), membership: false, .. }
        )
    }) {
        return Ok(None);
    }
    let Some(fields) = compiler.rows.run_source_fields(&chain.source) else {
        return Ok(None);
    };
    let mut reads = BTreeSet::new();
    for operation in &chain.operations {
        match operation {
            Operation::Lookup { keys, smallest, witness, .. } => {
                if let Some(witness) = witness {
                    compiler.witness_parent_slots(witness, &mut reads)?;
                }
                for key in keys {
                    reads.insert(compiler.slot(key)?);
                }
                if let Some(probe) = smallest {
                    reads.extend(compiler.smallest_carried(probe)?);
                }
            }
            Operation::Map(name, input) => {
                compiler.rows.map_live_columns(name, input, &mut reads)?;
            }
            _ => {}
        }
    }
    let mut ordered = fields.to_vec();
    ordered.sort_by_key(|&(_, field)| field);
    let split = ordered.iter().take_while(|(slot, _)| reads.contains(slot)).count();
    let slots = |fields: &[(usize, usize)]| fields.iter().map(|&(slot, _)| slot).collect::<BTreeSet<usize>>();
    let (keys, payload) = (slots(&ordered[..split]), slots(&ordered[split..]));
    let output = output_slots(compiler, published.packed_columns, published.flat_layout)?;
    if keys.is_empty() || payload.is_empty() || payload.iter().any(|slot| reads.contains(slot)) {
        return Ok(None);
    }
    // Product mode carries the group interval in an output-read payload
    // slot, which the gathered terminal keeps per leaf row.
    let group = payload.iter().copied().find(|slot| output.contains(slot));
    let column = |slot: usize| {
        compiler
            .rows
            .columns
            .iter()
            .find(|(_, candidate)| **candidate == slot)
            .map(|(column, _)| column.clone())
            .ok_or_else(|| error("GPU-FactorRoot: a root field has no device column"))
    };
    // Recorded in physical field order.
    let columns = |slots: &BTreeSet<usize>, fields: &[(usize, usize)]| {
        let mut pending = slots.clone();
        fields.iter().filter(|(slot, _)| pending.remove(slot)).map(|&(slot, _)| column(slot)).collect::<syn::Result<Vec<_>>>()
    };
    Ok(Some(FactorRoot {
        keys: columns(&keys, &ordered[..split])?,
        payload: columns(&payload, &ordered[split..])?,
        group: group.map(column).transpose()?,
        split: None,
    }))
}
