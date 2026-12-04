//! PH-Witness schedule rewrites. Neither changes the construction or its support.
use cq_lang_sequence::{Definition, Program, Term, WitnessStatement};
use cq_syntax::symbol_name;
use syn::Ident;

use super::checked_in;

/// Record `witness name serial window N`; the checker admits it only with
/// evidence bounding the witness's candidate extent by `window`.
/// Formal rule EXT-SeqWitness: Recording a serial witness schedule or cutting a witness's parent stream into a stored, non-canonical definition leaves the construction and its support unchanged.
pub fn witness_serial_in(
    checker: &mut cq_lang_sequence::contract::Checker,
    physical: &cq_lang_sequence::structures::physical::Program,
    structures: &cq_lang_sequence::structures::Program,
    source: &Program,
    name: &Ident,
    window: u128,
) -> syn::Result<Program> {
    let mut target = source.clone();
    target.sequence.witnesses.push(WitnessStatement { name: name.clone(), window });
    checked_in(checker, physical, structures, source, target)
}

/// Store the parent stream of the witness compact `name` as `producer`,
/// keeping only its tiles and flattens at the witness, so a cooperative
/// witness reduces per stable parent position. The store is never canonical.
pub fn witness_cut_in(
    checker: &mut cq_lang_sequence::contract::Checker,
    physical: &cq_lang_sequence::structures::physical::Program,
    structures: &cq_lang_sequence::structures::Program,
    source: &Program,
    name: &Ident,
    producer: &Ident,
) -> syn::Result<Program> {
    if source.sequence.definitions.iter().any(|definition| definition.name == *producer) {
        return Err(syn::Error::new_spanned(producer, "witness cut producer name already exists"));
    }
    let mut target = source.clone();
    let mut cuts = Vec::new();
    for (index, definition) in target.sequence.definitions.iter_mut().enumerate() {
        cut(&mut definition.term, name, producer, &mut |parents| cuts.push((index, parents)));
    }
    let [(index, parents)] = <[_; 1]>::try_from(cuts).map_err(|_| {
        syn::Error::new_spanned(name, "witness cut requires exactly one compact of this PH-Witness")
    })?;
    target.sequence.definitions.insert(index, Definition {
        name: producer.clone(),
        term: Term::Store { capacity: None, inner: Box::new(parents) },
    });
    checked_in(checker, physical, structures, source, target)
}

fn cut(term: &mut Term, name: &Ident, producer: &Ident, found: &mut impl FnMut(Term)) {
    if let Term::Compact(compact, inner) = term
        && symbol_name(compact) == symbol_name(name)
        && let Term::Lookup { inner: parents, .. } = inner.as_mut()
    {
        found(std::mem::replace(core(parents), Term::Ref(producer.clone())));
        return;
    }
    match term {
        Term::Map(_, inner)
        | Term::Compact(_, inner)
        | Term::Flatten(inner)
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Canon(inner)
        | Term::Tile { inner, .. }
        | Term::PartitionK { inner, .. }
        | Term::Lookup { inner, .. }
        | Term::Store { inner, .. } => cut(inner, name, producer, found),
        Term::Choose(arms) => {
            for (_, arm) in arms {
                cut(arm, name, producer, found);
            }
        }
        Term::Union(arms) => {
            for arm in arms {
                cut(arm, name, producer, found);
            }
        }
        Term::Rows(_) | Term::Ref(_) => {}
    }
}

/// The parent stream below its tiles and the flattens that undo them; the
/// flatten of a lookup expansion is part of the stream the cut stores.
fn core(term: &mut Term) -> &mut Term {
    let wrapper = matches!(term, Term::Tile { .. })
        || matches!(term, Term::Flatten(inner) if matches!(inner.as_ref(), Term::Tile { .. }));
    if !wrapper {
        return term;
    }
    match term {
        Term::Tile { inner, .. } | Term::Flatten(inner) => core(inner),
        _ => unreachable!("a tile or the flatten of a tile"),
    }
}
