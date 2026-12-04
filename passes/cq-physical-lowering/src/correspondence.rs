//! Logical erasure and admissibility obligations, independent of lowering decisions.

use cq_lang_ix as ix;
use cq_lang_physical as physical;

/// Check source/target contracts, logical erasure, IX demands, and recorded decisions.
/// Materialization is free whenever the language premises hold.
/// Formal rule CK-Physical: Check local contracts, RA erasure, IX demands and decision admissibility.
pub fn check(source: &ix::Program, target: &physical::Program) -> syn::Result<()> {
    ix::contract::check(source)?;
    let info = ix::ra::contract::check(&source.ra)?;
    let requirements = ix::read_requirements(source, &info)?;
    check_indexed(&source.ra, &info, &requirements, target)
}

pub(super) fn check_indexed(
    ra: &ix::ra::Program,
    info: &ix::ra::Analysis,
    requirements: &super::Requirements<'_>,
    target: &physical::Program,
) -> syn::Result<()> {
    let mut erased = super::erase(target);
    // RA permits a redundant recheck of a wholly exact source, but Physical
    // must discharge it. Restore just that annotation for structural equality;
    // the check below still compares every predicate and bound in full.
    for (actual, expected) in erased.plan.definitions.iter_mut().zip(&ra.plan.definitions) {
        if let (ix::ra::Operator::Bounded(a), ix::ra::Operator::Bounded(e)) =
            (&mut actual.operator, &expected.operator)
        {
            for (p, q) in a.predicates.iter_mut().zip(&e.predicates) {
                if !p.residual && q.residual && e.discharges(q) {
                    p.residual = true;
                }
            }
        }
    }
    if erased != *ra {
        let construct = ra
            .plan
            .definitions
            .iter()
            .zip(&erased.plan.definitions)
            .find(|(a, b)| a != b)
            .map(|(a, _)| &a.result)
            .unwrap_or(&target.program.returned);
        return Err(syn::Error::new_spanned(
            construct,
            format!("result `{construct}`: physical erasure differs from the source RA program"),
        ));
    }
    super::check_demands(info, requirements, target)
}
