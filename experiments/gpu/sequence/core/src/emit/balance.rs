//! GPU-Launch balance selection: formal rules GPU-FactorRoot, GPU-RootSelect
//! and GPU-ExpansionShare.
//!
//! How a dispatch's work is divided among blocks is selected here, once per
//! dispatch and before any of its kernels is printed. The result is a launch
//! record accepted by [`cq_lang_gpu::select_balance`]; the printer reads that
//! record and selects nothing. This module reads checked facts and folded
//! chains only: it produces no device code and records no parameter use.

use std::collections::BTreeSet;

use cq_lang_gpu::publication::FlatRows;
use cq_lang_gpu::{Execution, FactorRoot, Partition, RootUnits, Share};

use super::{Chain, Compiler, Operation, error, output_slots};

/// What the dispatch's publication fixes for the selection.
pub(super) struct Published<'a> {
    /// The deferred range provider the dispatch itself publishes, if any.
    pub virtual_range: Option<&'a str>,
    pub packed_columns: Option<&'a Vec<String>>,
    pub flat_layout: Option<&'a FlatRows>,
    /// A witness cut assigns an ordinal to each bag parent of this
    /// publication: equal root rows are not interchangeable.
    pub witness_cut: bool,
}

/// Select the root units of every chain and whether the recorded expansion
/// pool is kept.
pub(super) fn select(
    compiler: &Compiler<'_>,
    published: &Published<'_>,
    execution: &Execution,
    chains: &[Chain],
) -> syn::Result<Execution> {
    let mut roots = Vec::with_capacity(chains.len());
    let mut pool = true;
    for (chain, record) in chains.iter().zip(&execution.chains) {
        // Root units divide the dispatch's only chain, read from its source.
        let rooted = chains.len() == 1 && chain.stored.is_none();
        let factor = if rooted && !published.witness_cut {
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
        // and a cooperative witness schedule keeps its pool.
        if matches!(execution.share, Share::Expansions { .. })
            && record.strips.len() == 2
            && !select
            && !cooperative(chain)
        {
            pool = false;
        }
        roots.push(RootUnits { factor, select });
    }
    cq_lang_gpu::select_balance(execution, roots, pool)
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
    }))
}
