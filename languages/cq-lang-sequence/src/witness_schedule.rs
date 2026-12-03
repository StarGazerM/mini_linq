//! Execution schedule of PH-Witness membership reads.
//!
//! A witness yields each parent position at most once, iff one candidate row
//! passes every test. Cooperative execution searches the candidates of all
//! parents in parallel and reduces per parent position; it is the default.
//! A serial early-stop search per parent is admissible only when checked
//! evidence bounds the candidate extent: never a guess from the window shape.
use std::collections::{BTreeMap, BTreeSet};

use cq_syntax::symbol_name;

use crate::{Program, Term, WitnessSchedule, bounds::Bound};

fn fail<T>(name: &syn::Ident, message: &str) -> syn::Result<T> {
    Err(syn::Error::new_spanned(name, format!("BE-WitnessSchedule: {message}")))
}

/// Checked upper bound on the right rows any one parent's probe can read,
/// summed over every run of the right relation: one when the probe key covers
/// a BE-PrefixBound key of the right result, else its evidence row bound.
pub fn witness_extent(
    witness: &crate::structures::executable::WitnessRead,
    prefix_bounds: &BTreeMap<String, Bound>,
) -> Option<u128> {
    let bound = prefix_bounds.get(&symbol_name(&witness.right))?;
    let key: BTreeSet<_> = witness.key.iter().map(symbol_name).collect();
    if bound.keys.iter().any(|unique| unique.is_subset(&key)) {
        return Some(1);
    }
    bound.rows
}

/// The Sequence definition (a non-canonical store or host rows), or the inline
/// host rows result, whose positions a witness compact reads through only
/// tiles and flattens; anything else has no stable parent cut.
fn parents(inner: &Term, program: &Program) -> Option<String> {
    let mut term = inner;
    while let Term::Flatten(inner) | Term::Tile { inner, .. } = term {
        term = inner;
    }
    match term {
        Term::Rows(name) => Some(symbol_name(name)),
        Term::Ref(name) => program
            .sequence
            .definitions
            .iter()
            .find(|definition| definition.name == *name)
            .filter(|definition| match &definition.term {
                Term::Store { inner, .. } => !matches!(inner.as_ref(), Term::Canon(_)),
                Term::Rows(_) => true,
                _ => false,
            })
            .map(|definition| symbol_name(&definition.name)),
        _ => None,
    }
}

/// Every PH-Witness compact `compact w lookup R [K] T`, with its parent cut.
fn witness_compacts(
    term: &Term,
    program: &Program,
    witnesses: &BTreeMap<String, crate::structures::executable::WitnessRead>,
    found: &mut BTreeMap<String, Vec<Option<String>>>,
) {
    if let Term::Compact(name, inner) = term
        && let Term::Lookup { inner: parent, .. } = inner.as_ref()
        && witnesses.contains_key(&symbol_name(name))
    {
        found.entry(symbol_name(name)).or_default().push(parents(parent, program));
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
        | Term::Store { inner, .. } => witness_compacts(inner, program, witnesses, found),
        Term::Choose(arms) => {
            for (_, arm) in arms {
                witness_compacts(arm, program, witnesses, found);
            }
        }
        Term::Union(arms) => {
            for arm in arms {
                witness_compacts(arm, program, witnesses, found);
            }
        }
        Term::Rows(_) | Term::Ref(_) => {}
    }
}

/// Formal rule BE-WitnessSchedule: every PH-Witness compact of the program is
/// cooperative unless one `witness w serial window N` statement names it;
/// that statement requires a positive `N` at least the checked candidate
/// extent (a covered prefix key, else the evidence row bound of the right
/// result, both over all of its runs). A cooperative witness records the
/// stable parent cut it reads through tiles and flattens only, if any.
pub(crate) fn check(
    program: &Program,
    witnesses: &BTreeMap<String, crate::structures::executable::WitnessRead>,
    prefix_bounds: &BTreeMap<String, Bound>,
) -> syn::Result<BTreeMap<String, WitnessSchedule>> {
    let mut found = BTreeMap::new();
    for definition in &program.sequence.definitions {
        witness_compacts(&definition.term, program, witnesses, &mut found);
    }
    let mut schedules: BTreeMap<_, _> = found
        .into_iter()
        .map(|(name, cuts)| {
            let first = cuts[0].clone();
            let parents = cuts.iter().all(|cut| *cut == first).then_some(first).flatten();
            (name, WitnessSchedule::Cooperative { parents })
        })
        .collect();
    let mut serial = BTreeSet::new();
    for statement in &program.sequence.witnesses {
        let name = symbol_name(&statement.name);
        if !serial.insert(name.clone()) {
            return fail(&statement.name, "duplicate serial witness schedule");
        }
        let Some(schedule) = schedules.get_mut(&name) else {
            return fail(&statement.name, "serial schedule names no PH-Witness compact of this program");
        };
        if statement.window == 0 {
            return fail(&statement.name, "a serial window must be positive");
        }
        match witness_extent(&witnesses[&name], prefix_bounds) {
            Some(extent) if extent <= statement.window => {}
            Some(_) => return fail(&statement.name, "evidence does not bound the candidate extent by the serial window"),
            None => return fail(&statement.name, "serial early stop requires evidence bounding the candidate extent"),
        }
        *schedule = WitnessSchedule::Serial { window: statement.window };
    }
    Ok(schedules)
}

/// GPU premise of BE-WitnessSchedule: a cooperative witness reduces per
/// stable parent position, so it reads a recorded parent cut.
pub(crate) fn check_materialized(
    program: &Program,
    schedules: &BTreeMap<String, WitnessSchedule>,
) -> syn::Result<()> {
    for (name, schedule) in schedules {
        if let WitnessSchedule::Cooperative { parents: None } = schedule {
            let ident = program
                .sequence
                .definitions
                .iter()
                .map(|definition| &definition.name)
                .find(|definition| symbol_name(definition) == *name)
                .cloned()
                .unwrap_or_else(|| syn::Ident::new(name, proc_macro2::Span::call_site()));
            return fail(&ident, "a cooperative witness on a GPU reads a stored, non-canonical parent cut through tiles and flattens only");
        }
    }
    Ok(())
}
