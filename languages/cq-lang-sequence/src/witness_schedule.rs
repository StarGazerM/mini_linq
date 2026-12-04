//! Execution schedule of PH-Witness membership reads.
//!
//! A witness yields each parent position at most once, iff one candidate row
//! passes every test. Cooperative execution searches the candidates of all
//! parents in parallel and reduces per parent position; it is the default.
//! A serial early-stop search per parent is admissible only when checked
//! evidence bounds the candidate extent: never a guess from the window shape.
use std::collections::{BTreeMap, BTreeSet};

use cq_syntax::symbol_name;

use crate::{Program, Term, WitnessParents, WitnessSchedule, bounds::Bound};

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
/// tiles and their flattens. The flatten of a lookup expansion renumbers
/// positions and is never stripped.
fn stored(inner: &Term, definitions: &BTreeMap<String, &Term>) -> Option<String> {
    match positional_core(inner) {
        Term::Rows(name) => Some(symbol_name(name)),
        Term::Ref(name) => match definitions.get(&symbol_name(name))? {
            Term::Store { inner, .. } if !matches!(inner.as_ref(), Term::Canon(_)) => Some(symbol_name(name)),
            Term::Rows(_) => Some(symbol_name(name)),
            _ => None,
        },
        _ => None,
    }
}

/// Below the tiles of a parent stream and the flattens that undo them.
fn positional_core(mut term: &Term) -> &Term {
    loop {
        term = match term {
            Term::Tile { inner, .. } => inner,
            Term::Flatten(inner) if matches!(inner.as_ref(), Term::Tile { .. }) => inner,
            _ => return term,
        };
    }
}

/// Every PH-Witness compact `compact w lookup R [K] T`, with its parent
/// positions or the first step that hides them.
fn witness_compacts(
    term: &Term,
    bounds: &Bounds<'_>,
    witnesses: &BTreeMap<String, crate::structures::executable::WitnessRead>,
    found: &mut BTreeMap<String, Vec<Result<WitnessParents, String>>>,
) {
    if let Term::Compact(name, inner) = term
        && let Term::Lookup { inner: parent, .. } = inner.as_ref()
        && witnesses.contains_key(&symbol_name(name))
    {
        found.entry(symbol_name(name)).or_default().push(bounds.parents(parent));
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
        | Term::Store { inner, .. } => witness_compacts(inner, bounds, witnesses, found),
        Term::Choose(arms) => {
            for (_, arm) in arms {
                witness_compacts(arm, bounds, witnesses, found);
            }
        }
        Term::Union(arms) => {
            for arm in arms {
                witness_compacts(arm, bounds, witnesses, found);
            }
        }
        Term::Rows(_) | Term::Ref(_) => {}
    }
}

/// Every PH-Witness compact with its parents, or the first reason none hold.
fn parent_positions(
    program: &Program,
    physical: &crate::structures::physical::Program,
    witnesses: &BTreeMap<String, crate::structures::executable::WitnessRead>,
    prefix_bounds: &BTreeMap<String, Bound>,
    results: &BTreeMap<String, String>,
) -> BTreeMap<String, Result<WitnessParents, String>> {
    let (definitions, operators) = indices(program, physical);
    let bounds = Bounds { definitions: &definitions, physical: &operators, results, prefix_bounds };
    let mut found = BTreeMap::new();
    for definition in &program.sequence.definitions {
        witness_compacts(&definition.term, &bounds, witnesses, &mut found);
    }
    let mut site = 0;
    found
        .into_iter()
        .map(|(name, reads)| {
            let first = reads[0].clone();
            let parents = match reads.iter().find(|read| read.is_err()) {
                Some(blocked) => blocked.clone(),
                None if reads.iter().all(|read| *read == first) => first,
                // Every compact reads one fused chain: a minted ordinal identifies each.
                None => Ok(WitnessParents::Dynamic { site: 0 }),
            };
            // Dense checker-assigned sites, in witness name order.
            let parents = parents.map(|parents| match parents {
                WitnessParents::Dynamic { .. } => {
                    site += 1;
                    WitnessParents::Dynamic { site: site - 1 }
                }
                other => other,
            });
            (name, parents)
        })
        .collect()
}

fn indices<'a>(
    program: &'a Program,
    physical: &'a crate::structures::physical::Program,
) -> (BTreeMap<String, &'a Term>, BTreeMap<String, &'a crate::structures::physical::Operator>) {
    let definitions = program
        .sequence
        .definitions
        .iter()
        .map(|definition| (symbol_name(&definition.name), &definition.term))
        .collect();
    let operators = physical
        .program
        .definitions
        .iter()
        .map(|definition| (symbol_name(&definition.name), &definition.operator))
        .collect();
    (definitions, operators)
}

/// Formal rule BE-WitnessSchedule: every PH-Witness compact of the program is
/// cooperative unless one `witness w serial window N` statement names it;
/// that statement requires a positive `N` at least the checked candidate
/// extent (a covered prefix key, else the evidence row bound of the right
/// result, both over all of its runs). A cooperative witness records its
/// parent positions: a stored cut read through tiles only, else the root of a
/// path on which every parent row is exactly one root row.
pub(crate) fn check(
    program: &Program,
    physical: &crate::structures::physical::Program,
    witnesses: &BTreeMap<String, crate::structures::executable::WitnessRead>,
    prefix_bounds: &BTreeMap<String, Bound>,
    results: &BTreeMap<String, String>,
) -> syn::Result<BTreeMap<String, WitnessSchedule>> {
    let mut schedules: BTreeMap<_, _> = parent_positions(program, physical, witnesses, prefix_bounds, results)
        .into_iter()
        .map(|(name, parents)| (name, WitnessSchedule::Cooperative { parents: parents.ok() }))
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

/// Target premise of BE-WitnessSchedule, checked by a refinement whose
/// cooperative witnesses reduce per stable parent position (ST-Refine): every
/// cooperative witness reads a stored cut, direct root positions or minted
/// ordinals; otherwise the error names the first step hiding its parents.
pub fn require_witness_parents(
    physical: &crate::structures::physical::Program,
    structure_analysis: &crate::structures::Analysis,
    program: &Program,
    analysis: &crate::Analysis,
) -> syn::Result<()> {
    let physical = structure_analysis.executable(physical);
    let witnesses = &structure_analysis.bounded_witnesses;
    let blocked = analysis
        .witness_schedules
        .iter()
        .find(|(_, schedule)| matches!(schedule, WitnessSchedule::Cooperative { parents: None }));
    let Some((name, _)) = blocked else { return Ok(()) };
    let reason = parent_positions(program, &physical, witnesses, &analysis.prefix_bounds, &analysis.results)
        .remove(name)
        .and_then(Result::err)
        .unwrap_or_default();
    let ident = program
        .sequence
        .definitions
        .iter()
        .map(|definition| &definition.name)
        .find(|definition| symbol_name(definition) == *name)
        .cloned()
        .unwrap_or_else(|| syn::Ident::new(name, proc_macro2::Span::call_site()));
    fail(&ident, &format!("cooperative witness `{name}` needs a parent cut: {reason}"))
}

/// Formal rule BE-WitnessCut: a cooperative witness's parent store is a dedicated cut iff it is a fresh flat bag store (no Canon, one row level) whose only reader, by reference, length guard, statistic or output, is that witness's parent slot, and whose producer reads no Dynamic witness in its own dispatch; its capacity is RootBound when its term reaches host rows through filters, non-expanding maps and length-preserving tiles only, else its declared capacity hint, else Device. Host rows and shared stores are aliases without an entry.
pub(crate) fn cut_publications(
    program: &Program,
    physical: &crate::structures::physical::Program,
    analysis: &crate::Analysis,
) -> BTreeMap<String, crate::WitnessCutCapacity> {
    let mut readers = BTreeMap::<String, usize>::new();
    for definition in &program.sequence.definitions {
        count_readers(&definition.term, &mut readers);
    }
    if let Some(last) = program.sequence.definitions.last() {
        *readers.entry(symbol_name(&last.name)).or_default() += 1;
    }
    let (definitions, operators) = indices(program, physical);
    let bounds = Bounds {
        definitions: &definitions,
        physical: &operators,
        results: &analysis.results,
        prefix_bounds: &analysis.prefix_bounds,
    };
    analysis
        .witness_schedules
        .values()
        .filter_map(|schedule| match schedule {
            WitnessSchedule::Cooperative { parents: Some(WitnessParents::Stored(parents)) } => Some(parents),
            _ => None,
        })
        .filter_map(|parents| {
            let Term::Store { capacity, inner } = definitions.get(parents)? else { return None };
            let flat = analysis.shapes.get(parents).is_some_and(|shape| shape.len() == 1);
            // A producer minting Dynamic ordinals owns its own retry at its
            // dispatch boundary: it is an ordinary publication, never a cut.
            let mints = holds_dynamic(inner, &definitions, &analysis.witness_schedules);
            (readers.get(parents) == Some(&1) && flat && !mints && !matches!(inner.as_ref(), Term::Canon(_))).then(|| {
                let capacity = match (bounds.root(inner), capacity) {
                    (Some(root), _) => crate::WitnessCutCapacity::RootBound { root },
                    (None, Some(capacity)) => crate::WitnessCutCapacity::Capacity(*capacity),
                    (None, None) => crate::WitnessCutCapacity::Device,
                };
                (parents.clone(), capacity)
            })
        })
        .collect()
}

/// The producer of a store reads a Dynamic witness in its own dispatch:
/// through pipe references, never into another stored definition.
fn holds_dynamic(term: &Term, definitions: &BTreeMap<String, &Term>, schedules: &BTreeMap<String, WitnessSchedule>) -> bool {
    let recurse = |term: &Term| holds_dynamic(term, definitions, schedules);
    match term {
        Term::Rows(_) => false,
        Term::Ref(name) => match definitions.get(&symbol_name(name)) {
            Some(Term::Store { .. }) | None => false,
            Some(term) => recurse(term),
        },
        Term::Compact(name, inner) if matches!(inner.as_ref(), Term::Lookup { .. }) => {
            matches!(
                schedules.get(&symbol_name(name)),
                Some(WitnessSchedule::Cooperative { parents: Some(WitnessParents::Dynamic { .. }) })
            ) || recurse(inner)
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

/// Every read of a definition: references, length guards and statistics.
fn count_readers(term: &Term, readers: &mut BTreeMap<String, usize>) {
    let length = |len: &crate::Len, readers: &mut BTreeMap<String, usize>| {
        fn names(len: &crate::Len, out: &mut Vec<String>) {
            match len {
                crate::Len::Input(name) | crate::Len::Scan(name) => out.push(name.clone()),
                crate::Len::Add(left, right) => {
                    names(left, out);
                    names(right, out);
                }
                crate::Len::CeilDiv(inner, _) => names(inner, out),
                crate::Len::Lit(_) | crate::Len::Unknown(_) => {}
            }
        }
        let mut out = Vec::new();
        names(len, &mut out);
        for name in out {
            *readers.entry(name).or_default() += 1;
        }
    };
    match term {
        Term::Ref(name) => *readers.entry(symbol_name(name)).or_default() += 1,
        Term::Rows(_) => {}
        Term::Map(_, inner)
        | Term::Compact(_, inner)
        | Term::Flatten(inner)
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Canon(inner)
        | Term::Tile { inner, .. }
        | Term::PartitionK { inner, .. }
        | Term::Lookup { inner, .. }
        | Term::Store { inner, .. } => count_readers(inner, readers),
        Term::Choose(arms) => {
            for (guard, arm) in arms {
                match guard {
                    crate::Guard::Lt(len, _) | crate::Guard::Ge(len, _) => length(len, readers),
                    crate::Guard::Statistic(read) => *readers.entry(symbol_name(&read.ready)).or_default() += 1,
                    crate::Guard::WorkersLt(_) | crate::Guard::Else => {}
                }
                count_readers(arm, readers);
            }
        }
        Term::Union(arms) => {
            for arm in arms {
                count_readers(arm, readers);
            }
        }
    }
}

struct Bounds<'a> {
    definitions: &'a BTreeMap<String, &'a Term>,
    physical: &'a BTreeMap<String, &'a crate::structures::physical::Operator>,
    results: &'a BTreeMap<String, String>,
    prefix_bounds: &'a BTreeMap<String, Bound>,
}

impl Bounds<'_> {
    /// A stored cut read through tiles only; else the root whose rows are
    /// each exactly one parent row; else, over one fused chain from its root,
    /// an ordinal minted at the witness; else the first step that hides the
    /// parents. Sites are numbered by the caller.
    fn parents(&self, term: &Term) -> Result<WitnessParents, String> {
        if let Some(cut) = stored(term, self.definitions) {
            return Ok(WitnessParents::Stored(cut));
        }
        match self.direct(term) {
            Ok(root) => Ok(WitnessParents::Direct { root }),
            Err(_) => self.fused(term).map(|()| WitnessParents::Dynamic { site: 0 }),
        }
    }

    /// `term` streams rows of one dispatch root through per-row steps and
    /// expansions only: every parent row is visited once by one fused chain.
    fn fused(&self, term: &Term) -> Result<(), String> {
        match term {
            Term::Rows(_) => Ok(()),
            Term::Ref(name) => {
                let key = symbol_name(name);
                match self.definitions.get(&key) {
                    Some(Term::Store { .. } | Term::Rows(_)) => Ok(()),
                    Some(term) => self.fused(term),
                    None => Err(format!("`{key}` has no Sequence definition")),
                }
            }
            // A membership, semi/anti or witness compact keeps each of its
            // parents at most once; its lookup is a test, not a nesting.
            Term::Compact(_, inner) if let Term::Lookup { inner, .. } = inner.as_ref() => self.fused(inner),
            Term::Tile { inner, .. } | Term::Map(_, inner) | Term::Compact(_, inner) => self.fused(inner),
            Term::Flatten(inner) => match inner.as_ref() {
                Term::Tile { inner, .. } | Term::Lookup { inner, .. } => self.fused(inner),
                _ => Err("a flatten of nested rows has no fused parent rows".to_owned()),
            },
            Term::Lookup { provider, .. } => Err(format!("unflattened `lookup {provider}` nests its parents")),
            Term::Union(_) => Err("a union repeats parent rows across its arms".to_owned()),
            Term::Choose(_) => Err("a choose has no single fused chain".to_owned()),
            Term::Fold(..) | Term::Group(..) | Term::Canon(_) | Term::PartitionK { .. } => {
                Err("a fold, group, canon or partition reorders or merges its rows".to_owned())
            }
            Term::Store { .. } => Err("an inline store is its own root".to_owned()),
        }
    }

    /// The chain root of `term` when every row of `term` is one distinct
    /// root row: one-to-one Physical steps, membership and witness compacts,
    /// tiles, and flattened lookups matching at most one provider row (a
    /// covered BE-PrefixBound key, over every run of the provider).
    fn direct(&self, term: &Term) -> Result<String, String> {
        match term {
            Term::Rows(name) => Ok(symbol_name(name)),
            Term::Ref(name) => {
                let key = symbol_name(name);
                match self.definitions.get(&key) {
                    Some(Term::Store { .. } | Term::Rows(_)) => Ok(key),
                    Some(term) => self.direct(term),
                    None => Err(format!("`{key}` has no Sequence definition")),
                }
            }
            Term::Tile { inner, .. } => self.direct(inner),
            Term::Flatten(inner) => match inner.as_ref() {
                Term::Tile { .. } => self.direct(inner),
                Term::Lookup { provider, keys, inner } => {
                    self.unique(provider, keys)?;
                    self.direct(inner)
                }
                _ => Err("a flatten of nested rows renumbers its parents".to_owned()),
            },
            // A membership or witness compact keeps each parent at most once.
            Term::Compact(_, inner) if let Term::Lookup { inner, .. } = inner.as_ref() => self.direct(inner),
            Term::Map(name, inner) | Term::Compact(name, inner) => {
                self.one_to_one(&symbol_name(name), inner)?;
                self.direct(inner)
            }
            Term::Lookup { provider, .. } => Err(format!("unflattened `lookup {provider}` nests its parents")),
            Term::Union(_) => Err("a union repeats root positions".to_owned()),
            Term::Choose(_) => Err("a choose has no single root".to_owned()),
            Term::Fold(..) | Term::Group(..) | Term::Canon(_) | Term::PartitionK { .. } => {
                Err("a fold, group, canon or partition reorders or merges its rows".to_owned())
            }
            Term::Store { .. } => Err("an inline store is its own root".to_owned()),
        }
    }

    /// A lookup that matches at most one provider row per parent, over every
    /// run of the provider: its keys cover a BE-PrefixBound key.
    fn unique(&self, provider: &syn::Ident, keys: &[syn::Ident]) -> Result<(), String> {
        let name = symbol_name(provider);
        let result = self.results.get(&name).unwrap_or(&name);
        let keys: BTreeSet<_> = keys.iter().map(symbol_name).collect();
        let covered = self
            .prefix_bounds
            .get(result)
            .is_some_and(|bound| bound.keys.iter().any(|unique| unique.is_subset(&keys)));
        covered.then_some(()).ok_or_else(|| {
            format!("`lookup {name} [{}]` may match several provider rows per parent", keys.into_iter().collect::<Vec<_>>().join(", "))
        })
    }

    /// `name` reaches the rows of `inner` through one-to-one Physical steps;
    /// over a flattened lookup, through them to its probe of the provider.
    fn one_to_one(&self, name: &str, inner: &Term) -> Result<(), String> {
        use crate::structures::physical::Operator;
        let fails = || Err(format!("`{name}` is not a one-to-one Physical step of its input"));
        if let Some(input) = self.result(inner) {
            return if self.filters(name, &input) { Ok(()) } else { fails() };
        }
        let Term::Flatten(lookup) = inner else { return fails() };
        let Term::Lookup { provider, inner, .. } = lookup.as_ref() else { return fails() };
        let provider = symbol_name(provider);
        let provider = self.results.get(&provider).unwrap_or(&provider);
        let probe = self.filtered(name);
        match (self.physical.get(&probe), self.result(inner)) {
            (Some(Operator::Probe(_, keyed)), Some(input))
                if symbol_name(&keyed.right) == *provider && self.filters(&symbol_name(&keyed.left), &input) =>
            {
                Ok(())
            }
            _ => fails(),
        }
    }

    /// Host rows whose known length bounds every row of `term`, when the
    /// term never expands: no lookup, generator, union, fold or group.
    fn root(&self, term: &Term) -> Option<String> {
        match term {
            Term::Rows(name) => Some(symbol_name(name)),
            Term::Ref(name) => self.root(self.definitions.get(&symbol_name(name))?),
            Term::Store { inner, .. } | Term::Canon(inner) | Term::Tile { inner, .. } => self.root(inner),
            Term::Flatten(inner) if matches!(inner.as_ref(), Term::Tile { .. }) => self.root(inner),
            // A membership or witness compact keeps at most its parents.
            Term::Compact(_, inner) if let Term::Lookup { inner, .. } = inner.as_ref() => self.root(inner),
            Term::Map(name, inner) | Term::Compact(name, inner) => {
                let input = self.result(inner)?;
                self.filters(&symbol_name(name), &input).then(|| self.root(inner)).flatten()
            }
            _ => None,
        }
    }

    fn result(&self, term: &Term) -> Option<String> {
        match term {
            Term::Rows(name) | Term::Map(name, _) | Term::Compact(name, _) => Some(symbol_name(name)),
            Term::Ref(name) => self.results.get(&symbol_name(name)).cloned(),
            Term::Store { inner, .. } | Term::Canon(inner) | Term::Tile { inner, .. } | Term::Flatten(inner) => {
                self.result(inner)
            }
            _ => None,
        }
    }

    /// The Physical chain from `result` back to `input` only filters or maps rows one to one.
    fn filters(&self, result: &str, input: &str) -> bool {
        let mut current = result.to_owned();
        while current != input {
            match self.filter_input(&current) {
                Some(next) => current = next,
                None => return false,
            }
        }
        true
    }

    /// The first result below `result` that is not a one-to-one step.
    fn filtered(&self, result: &str) -> String {
        let mut current = result.to_owned();
        while let Some(next) = self.filter_input(&current) {
            current = next;
        }
        current
    }

    /// The input of a Physical step that keeps or maps each row at most once.
    fn filter_input(&self, result: &str) -> Option<String> {
        use crate::structures::physical::Operator;
        let next = match self.physical.get(result)? {
            Operator::Select(select) | Operator::Point(_, select) => &select.input,
            Operator::Bounded(bounded) if bounded.closed_window() => &bounded.read.right,
            Operator::Guard(guard) => &guard.input,
            Operator::Bind(bind) if bind.for_token.is_none() => &bind.input,
            Operator::Project(project) => &project.input,
            Operator::Semi(_, keyed) | Operator::Anti(_, keyed) => &keyed.left,
            _ => return None,
        };
        Some(symbol_name(next))
    }
}
