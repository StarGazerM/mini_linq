//! Bounded, deterministic Sequence decomposition with replayable rewrite advice.
//!
//! Planning takes Physical, Structures and Sequence as distinct inputs. Provider
//! rewrites return the changed upper programs alongside Sequence; replay must
//! retain the complete returned stack rather than only its Sequence annotation.
#![forbid(unsafe_code)]

use cq_lang_sequence::structures::{self, physical};
use cq_lang_sequence::{Analysis, Catalog, Machine, OutputProtocol, Program, Term};
use cq_syntax::symbol_name;
use quote::quote;
use syn::Ident;

mod catalog;
pub mod cost;
pub use cost::{Cost, cost};
mod advice;
mod decomposition;
mod key_partition;
mod placement;
mod planner;
pub use key_partition::{KeyPartitionPolicy, decompose_with_key_partitions};
pub mod rewrites;
pub use planner::Planner;

pub use crate::rewrites::select_from_catalog;

/// One invocation of the same checked library function exposed by a rewrite macro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Advice {
    Evidence(cq_lang_sequence::Evidence),
    KeyPartition(crate::rewrites::KeyPartition),
    Store(Ident),
    StoreLevel(Ident),
    Publish {
        name: Ident,
        producer: Ident,
    },
    Tile {
        name: Ident,
        n: usize,
        items: Option<usize>,
    },
    Partition {
        name: Ident,
        n: usize,
        items: Option<usize>,
    },
    Segment {
        name: Ident,
        n: usize,
        items: Option<usize>,
    },
    Output(OutputProtocol),
    /// BE-WitnessSchedule: serial early stop under a checked candidate extent.
    WitnessSerial {
        name: Ident,
        window: u128,
    },
    /// Store a cooperative witness's parent stream for per-position reduction.
    WitnessCut {
        name: Ident,
        producer: Ident,
    },
    Grade {
        name: Ident,
        level: Vec<Ident>,
        machine: Ident,
    },
}

impl Advice {
    /// Replay a checked rewrite; this never bypasses its construction checker.
    /// Return the complete stack because key-partition advice can retype providers.
    pub fn apply(&self, physical: &physical::Program, structures: &structures::Program, source: &Program) -> syn::Result<(physical::Program, structures::Program, Program)> {
        self.apply_in(&mut Default::default(), physical, structures, source)
    }

    pub fn apply_in(
        &self,
        checker: &mut cq_lang_sequence::contract::Checker,
        physical: &physical::Program,
        structures: &structures::Program,
        source: &Program,
    ) -> syn::Result<(physical::Program, structures::Program, Program)> {
        let (upper, program) = self.apply_program_in(checker, physical, structures, source)?;
        let (physical, structures) = upper.unwrap_or_else(|| (physical.clone(), structures.clone()));
        Ok((physical, structures, program))
    }

    fn apply_program_in(
        &self,
        checker: &mut cq_lang_sequence::contract::Checker,
        physical: &physical::Program,
        structures: &structures::Program,
        source: &Program,
    ) -> syn::Result<(Option<(physical::Program, structures::Program)>, Program)> {
        use crate::rewrites;
        let result = (|| {
        if let Self::KeyPartition(arguments) = self {
            return rewrites::key_partition_in(checker, physical, structures, source, arguments)
                .map(|(physical, structures, program)| (Some((physical, structures)), program));
        }
        let result = match self {
            Self::Evidence(evidence) => rewrites::record_evidence_in(checker, physical, structures, source, evidence),
            Self::KeyPartition(_) => unreachable!("handled above"),
            Self::Store(name) => rewrites::store_in(checker, physical, structures, source, quote!(#name)),
            Self::StoreLevel(name) => rewrites::store_level_in(checker, physical, structures, source, quote!(#name)),
            Self::Publish { name, producer } => {
                rewrites::publish_in(checker, physical, structures, source, name, producer)
            }
            Self::Tile { name, n, items }
            | Self::Partition { name, n, items }
            | Self::Segment { name, n, items } => {
                let n = syn::LitInt::new(&n.to_string(), name.span());
                let arguments = if let Some(items) = items {
                    let items = syn::LitInt::new(&items.to_string(), name.span());
                    quote!(#name, #n, items #items)
                } else {
                    quote!(#name, #n)
                };
                match self {
                    Self::Tile { .. } => rewrites::tile_in(checker, physical, structures, source, arguments),
                    Self::Partition { .. } => rewrites::partition_in(checker, physical, structures, source, arguments),
                    _ => rewrites::segment_in(checker, physical, structures, source, arguments),
                }
            }
            Self::Output(protocol) => rewrites::output_in(checker, physical, structures, source, quote!(#protocol)),
            Self::WitnessSerial { name, window } => {
                rewrites::witness_serial_in(checker, physical, structures, source, name, *window)
            }
            Self::WitnessCut { name, producer } => {
                rewrites::witness_cut_in(checker, physical, structures, source, name, producer)
            }
            Self::Grade {
                name,
                level,
                machine,
            } => {
                let mut target = source.clone();
                rewrites::grade_definitions_in(
                    checker,
                    physical,
                    structures,
                    &mut target,
                    machine,
                    &[cq_lang_sequence::Grade {
                        name: name.clone(),
                        level: level.clone(),
                    }],
                )
                .map(|()| target)
            }
        };
        result.map(|program| (None, program))
        })();
        result.map_err(|errors| {
            let mut annotated = None;
            for error in errors {
                let error = syn::Error::new(
                    error.span(),
                    format!("P-Decompose {}: {error}", quote!(#self)),
                );
                if let Some(previous) = &mut annotated {
                    syn::Error::combine(previous, error);
                } else {
                    annotated = Some(error);
                }
            }
            annotated.expect("syn::Error contains at least one diagnostic")
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub physical: physical::Program,
    pub structures: structures::Program,
    pub program: Program,
    pub trace: Vec<Advice>,
}

/// Fill only execution decomposition, preserving an explicitly authored join order.
/// Callers with an order-advice phase use this entry rather than selecting another
/// relational order. Its result has the same checked replay and grading contract.
pub fn decompose(physical: &physical::Program, structures: &structures::Program, program: &Program, machine: &Machine, catalog: &Catalog) -> syn::Result<Planned> {
    decompose_in(&mut Default::default(), physical, structures, program, machine, catalog, &[])
}

fn decompose_in(
    checker: &mut cq_lang_sequence::contract::Checker,
    physical: &physical::Program,
    structures: &structures::Program,
    program: &Program,
    machine: &Machine,
    catalog: &Catalog,
    policies: &[KeyPartitionPolicy],
) -> syn::Result<Planned> {
    checker.check_shared(physical, structures, program)?;
    key_partition::validate(program, policies)?;
    let mut prepared = Planned {
        physical: physical.clone(),
        structures: structures.clone(),
        program: program.clone(),
        trace: Vec::new(),
    };
    let facts = checker.check_shared(&prepared.physical, &prepared.structures, &prepared.program)?;
    for advice in witness_advice(&prepared, &facts)? {
        push(checker, &mut prepared, advice)?;
    }
    let physical = &prepared.physical;
    let structures = &prepared.structures;
    let program = &prepared.program;
    let prefix_trace = prepared.trace.clone();
    if machine.items == 0 {
        return Err(syn::Error::new(
            machine.name.span(),
            "P-Decompose: machine items must be positive",
        ));
    }
    if machine.key_partition_threshold == 0 {
        return Err(syn::Error::new(
            machine.name.span(),
            "P-Decompose: machine key partition threshold must be positive",
        ));
    }
    if machine.key_partition_cache_threshold == 0 {
        return Err(syn::Error::new(
            machine.name.span(),
            "P-Decompose: machine key partition cache threshold must be positive",
        ));
    }
    if let Some(graded) = &program.graded
        && symbol_name(&graded.machine) != symbol_name(&machine.name)
    {
        return Err(syn::Error::new(
            graded.machine.span(),
            "PL-Precedence: cannot replace an authored machine",
        ));
    }
    // Formal rule PL-Det: Preserve preferred geometry while first trying nested
    // flatten segmentation. Reduce items, then strip width; split dispatches only
    // if no single-dispatch schedule fits. PL-Cost compares legal schedules.
    let parallel = !machine.root.children.is_empty();
    let widths = decomposition::widths(&machine.root);
    let width = widths.first().copied();
    let mut schedules = vec![(width, machine.items)];
    let mut items = machine.items;
    while items > 1 {
        items = (items / 2).max(1);
        schedules.push((width, items));
    }
    schedules.extend(widths.iter().skip(1).map(|&width| (Some(width), 1)));
    let mut error = None;
    let cuts = if parallel && machine.layout.is_some() {
        program
            .sequence
            .definitions
            .iter()
            .filter(|definition| {
                matches!(
                    definition.term,
                    Term::Flatten(_) | Term::Choose(_) | Term::Union(_)
                ) && !program
                    .graded
                    .iter()
                    .flat_map(|graded| &graded.grades)
                    .any(|grade| grade.name == definition.name)
            })
            .map(|definition| definition.name.clone())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let stages = if parallel && machine.layout.is_some() {
        cuts.len() + 3
    } else {
        1
    };
    let mut split_best: Option<(Cost, Planned)> = None;
    for stage in 0..stages {
        if stage == cuts.len() + 1
            && let Some((_, planned)) = split_best.take()
        {
            return Ok(planned);
        }
        let prepared = (|| {
            let mut stores = if stage == 0 {
                Planned {
                    physical: physical.clone(),
                    structures: structures.clone(),
                    program: program.clone(),
                    trace: Vec::new(),
                }
            } else {
                let single = stage.checked_sub(1).and_then(|index| cuts.get(index));
                resource_stages(
                    checker,
                    physical,
                    structures,
                    program,
                    single.is_some() || stage == cuts.len() + 2,
                    single,
                )?
            };
            stores.trace.splice(0..0, prefix_trace.iter().cloned());
            let mut placed = prepare(checker, &stores.physical, &stores.structures, &stores.program, machine, catalog, parallel)?;
            stores.trace.append(&mut placed.trace);
            placed.trace = stores.trace;
            Ok::<_, syn::Error>(placed)
        })();
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(failure) => {
                candidate_error(&mut error, stage, None, None, None, failure);
                continue;
            }
        };
        let segmentable = prepared.program.sequence.definitions.iter().any(|definition| {
            matches!(&definition.term, Term::Flatten(inner) if matches!(inner.as_ref(), Term::Lookup { .. }))
        });
        let facts = checker.check_shared(&prepared.physical, &prepared.structures, &prepared.program)?;
        let partition_choices = key_partition::choices(&prepared.physical, &prepared.structures, &prepared.program, &facts, policies)?;
        let partial_groups = key_partition::has_partial_groups(&prepared.physical, &prepared.program);
        for &(width, items) in &schedules {
            let mut best: Option<(Cost, Planned)> = None;
            for segmented in [true, false] {
                if segmented && (!parallel || width.is_none() || !segmentable) {
                    continue;
                }
                for (keyed, candidate_policies, partial_groups) in partition_choices
                    .iter()
                    .filter(|_| partial_groups)
                    .map(|choice| (true, choice.as_slice(), true))
                    .chain(std::iter::once((false, policies, false)))
                    .chain(
                        partition_choices
                            .iter()
                            .map(|choice| (true, choice.as_slice(), false)),
                    )
                {
                    match candidate(
                        checker,
                        &prepared,
                        machine,
                        catalog,
                        width,
                        items,
                        segmented,
                        program,
                        candidate_policies,
                        keyed,
                        partial_groups,
                    ) {
                        Ok((analysis, planned)) => {
                            let cost = Cost::from_analysis(&planned.physical, &planned.structures, &planned.program, machine, &analysis)?;
                            if best
                                .as_ref()
                                .is_none_or(|(current, _)| cost.better_than(current))
                            {
                                best = Some((cost, planned));
                            }
                        }
                        Err(failure) => {
                            candidate_error(
                                &mut error,
                                stage,
                                width,
                                Some(items),
                                Some(segmented),
                                failure,
                            );
                        }
                    }
                }
            }
            if let Some((cost, planned)) = best {
                if stage > 0 && stage <= cuts.len() {
                    if split_best
                        .as_ref()
                        .is_none_or(|(current, _)| cost.better_than(current))
                    {
                        split_best = Some((cost, planned));
                    }
                    break;
                }
                return Ok(planned);
            }
        }
    }
    if parallel && machine.layout.is_none() {
        // Complete host execution is an explicit final candidate, not a
        // replacement for an authored grade or an ignored admission failure.
        let host = prepare(checker, physical, structures, program, machine, catalog, false)
            .and_then(|mut prepared| {
                prepared.trace.splice(0..0, prefix_trace.iter().cloned());
                candidate(
                    checker, &prepared, machine, catalog, None, 1, false,
                    program, policies, false, false,
                )
            });
        match host {
            Ok((_, planned)) => return Ok(planned),
            Err(failure) => candidate_error(
                &mut error, stages, None, Some(1), Some(false), failure,
            ),
        }
    }
    Err(error
        .unwrap_or_else(|| syn::Error::new(machine.name.span(), "P-Decompose: no legal candidate")))
}

fn candidate_error(
    errors: &mut Option<syn::Error>,
    stage: usize,
    width: Option<usize>,
    items: Option<usize>,
    segmented: Option<bool>,
    failure: syn::Error,
) {
    // Preserve every component: syn::Error's Display intentionally prints only
    // its first diagnostic, including when a checked rewrite combined failures.
    for failure in failure {
        let failure = syn::Error::new(
            failure.span(),
            format!(
                "P-Decompose candidate stage={stage} tile={width:?} items={items:?} segmented={segmented:?}: {failure}"
            ),
        );
        if let Some(errors) = errors {
            errors.combine(failure);
        } else {
            *errors = Some(failure);
        }
    }
}

fn resource_stages(
    checker: &mut cq_lang_sequence::contract::Checker,
    physical: &physical::Program,
    structures: &structures::Program,
    source: &Program,
    split_choices: bool,
    single: Option<&Ident>,
) -> syn::Result<Planned> {
    let mut planned = Planned {
        physical: physical.clone(),
        structures: structures.clone(),
        program: source.clone(),
        trace: Vec::new(),
    };
    // Prepare the checked publication alternative once, only when the
    // unstaged schedules cannot satisfy this machine's obligations.
    for definition in &source.sequence.definitions {
        if (matches!(&definition.term, Term::Flatten(_))
            || (split_choices && matches!(&definition.term, Term::Choose(_) | Term::Union(_))))
            && single.is_none_or(|name| definition.name == *name)
            && !authored_grade(source, &definition.name)
        {
            let advice = if matches!(definition.term, Term::Flatten(_)) {
                let sink = sink_cut(source, &definition.name);
                if sink == definition.name {
                    Advice::StoreLevel(sink)
                } else {
                    Advice::Store(sink)
                }
            } else {
                Advice::Store(definition.name.clone())
            };
            push(checker, &mut planned, advice)?;
        }
    }
    Ok(planned)
}

fn authored_grade(source: &Program, name: &Ident) -> bool {
    source
        .graded
        .iter()
        .flat_map(|graded| &graded.grades)
        .any(|grade| grade.name == *name)
}

/// Formal rule PL-SinkCut: a dispatch cut after the expansion `name` materializes
/// only after every following filter whose inputs are already bound there.
/// Walk the expansion's single-consumer pipe through Map and Compact steps (a
/// Compact may test a non-expanding lookup of the same stream); stop at the next
/// expansion, any other operator, a shared or authored definition. Store the last
/// Compact reached: every step passed preserves or removes rows, so the stored
/// rows never exceed the expansion's, and a trailing Map, which only widens
/// rows, stays after the cut. Without a following Compact the expansion is stored.
fn sink_cut(source: &Program, name: &Ident) -> Ident {
    let mut current = name.clone();
    let mut target = name.clone();
    loop {
        let mut consumers = source
            .sequence
            .definitions
            .iter()
            .filter(|definition| references(&definition.term, &current) > 0);
        let (Some(consumer), None) = (consumers.next(), consumers.next()) else {
            break;
        };
        if authored_grade(source, &consumer.name)
            || references(&consumer.term, &current) != 1
            || !filter_step(&consumer.term, &current)
        {
            break;
        }
        if matches!(consumer.term, Term::Compact(..)) {
            target = consumer.name.clone();
        }
        current = consumer.name.clone();
    }
    target
}

/// A Map, or a Compact of `input` itself or of a lookup streaming `input`.
fn filter_step(term: &Term, input: &Ident) -> bool {
    let stream = match term {
        Term::Map(_, inner) => inner.as_ref(),
        Term::Compact(_, inner) => match inner.as_ref() {
            Term::Lookup { inner, .. } => inner.as_ref(),
            inner => inner,
        },
        _ => return false,
    };
    matches!(stream, Term::Ref(name) if name == input)
}

/// References to `name` as a stream or a lookup provider within `term`.
fn references(term: &Term, name: &Ident) -> usize {
    match term {
        Term::Ref(reference) => usize::from(reference == name),
        Term::Rows(_) => 0,
        Term::Lookup { provider, inner, .. } => usize::from(provider == name) + references(inner, name),
        Term::Map(_, inner)
        | Term::Flatten(inner)
        | Term::Compact(_, inner)
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Canon(inner)
        | Term::Tile { inner, .. }
        | Term::PartitionK { inner, .. }
        | Term::Store { inner, .. } => references(inner, name),
        Term::Union(arms) => arms.iter().map(|arm| references(arm, name)).sum(),
        Term::Choose(arms) => arms.iter().map(|(_, arm)| references(arm, name)).sum(),
    }
}

fn prepare(
    checker: &mut cq_lang_sequence::contract::Checker,
    physical: &physical::Program,
    structures: &structures::Program,
    source: &Program,
    machine: &Machine,
    catalog: &Catalog,
    parallel: bool,
) -> syn::Result<Planned> {
    let mut planned = Planned {
        physical: physical.clone(),
        structures: structures.clone(),
        program: source.clone(),
        trace: Vec::new(),
    };
    let source_facts = checker.check_shared(&planned.physical, &planned.structures, &planned.program)?;
    let boundaries = placement::boundaries(&planned.physical, &planned.structures, &planned.program, machine, &source_facts, catalog)?;
    push_all(checker, &mut planned, boundaries)?;
    let facts = checker.check_shared(&planned.physical, &planned.structures, &planned.program)?;
    let placement = placement::advise(&planned.physical, &planned.structures, &planned.program, machine, parallel, &facts, source, catalog)?;
    push_all(checker, &mut planned, placement)?;
    Ok(planned)
}

#[allow(clippy::too_many_arguments)]
fn candidate(
    checker: &mut cq_lang_sequence::contract::Checker,
    source: &Planned,
    machine: &Machine,
    catalog: &Catalog,
    width: Option<usize>,
    items: usize,
    segmented: bool,
    authored: &Program,
    policies: &[KeyPartitionPolicy],
    keyed: bool,
    partial_groups: bool,
) -> syn::Result<(Analysis, Planned)> {
    let mut planned = source.clone();
    key_partition::apply(
        checker,
        &mut planned,
        authored,
        machine,
        catalog,
        policies,
        keyed,
        false,
        partial_groups,
    )?;
    if !machine.root.children.is_empty() {
        let mut decomposed =
            decomposition::advise(checker, &planned.physical, &planned.structures, &planned.program, machine, width, items, segmented)?;
        planned.trace.append(&mut decomposed.trace);
        planned.physical = decomposed.physical;
        planned.structures = decomposed.structures;
        planned.program = decomposed.program;
    }
    key_partition::apply(
        checker,
        &mut planned,
        authored,
        machine,
        catalog,
        policies,
        keyed,
        true,
        partial_groups,
    )?;
    // Formal rule PL-Precedence: Recorded grades, tiles and output are never replaced by generated advice.
    if source.program.sequence.output.is_none() {
        let last =
            planned.program.sequence.definitions.last().ok_or_else(|| {
                syn::Error::new(machine.name.span(), "P-Decompose: empty Sequence")
            })?;
        let protocol = if matches!(
            last.term,
            Term::Store {
                capacity: Some(_),
                ..
            }
        ) {
            OutputProtocol::Bounded
        } else if reserving(&machine.root) || variable_output(&planned.physical, &last.term, &planned.program) {
            OutputProtocol::Reserve
        } else {
            OutputProtocol::Count
        };
        push(checker, &mut planned, Advice::Output(protocol))?;
    }
    // Formal rule PL-Closure: Each step uses a checked public rewrite; the completed trace satisfies machine grading.
    let analysis = checker.check_grading(&planned.physical, &planned.structures, &planned.program, machine)?;
    catalog::check(&planned.physical, &planned.structures, &planned.program, &analysis, catalog)?;
    Ok((analysis, planned))
}

fn push_all(
    checker: &mut cq_lang_sequence::contract::Checker,
    planned: &mut Planned,
    advice: Vec<Advice>,
) -> syn::Result<()> {
    let mut advice = advice.into_iter().peekable();
    while let Some(step) = advice.next() {
        let Advice::Grade {
            name,
            level,
            machine,
        } = &step
        else {
            push(checker, planned, step)?;
            continue;
        };
        let mut grades = vec![cq_lang_sequence::Grade {
            name: name.clone(),
            level: level.clone(),
        }];
        let mut trace = vec![step.clone()];
        while let Some(Advice::Grade { machine: next, .. }) = advice.peek() {
            if next != machine {
                break;
            }
            let next = advice.next().expect("peeked grade");
            let Advice::Grade { name, level, .. } = &next else {
                unreachable!()
            };
            grades.push(cq_lang_sequence::Grade {
                name: name.clone(),
                level: level.clone(),
            });
            trace.push(next);
        }
        // Grades are nonsemantic; the typed checked rewrite validates the
        // complete batch once while the replay trace retains individual steps.
        crate::rewrites::grade_definitions_in(checker, &planned.physical, &planned.structures, &mut planned.program, machine, &grades)?;
        planned.trace.extend(trace);
    }
    Ok(())
}

fn push(
    checker: &mut cq_lang_sequence::contract::Checker,
    planned: &mut Planned,
    advice: Advice,
) -> syn::Result<()> {
    if let Advice::Grade {
        name,
        level,
        machine,
    } = &advice
    {
        crate::rewrites::grade_definitions_in(
            checker,
            &planned.physical,
            &planned.structures,
            &mut planned.program,
            machine,
            &[cq_lang_sequence::Grade {
                name: name.clone(),
                level: level.clone(),
            }],
        )
        .map_err(|error| {
            syn::Error::new(
                error.span(),
                format!("P-Decompose {}: {error}", quote!(#advice)),
            )
        })?;
    } else {
        let (upper, program) = advice.apply_program_in(checker, &planned.physical, &planned.structures, &planned.program)?;
        if let Some((physical, structures)) = upper {
            planned.physical = physical;
            planned.structures = structures;
        }
        planned.program = program;
    }
    planned.trace.push(advice);
    Ok(())
}

/// Formal rule PL-Reserve: a level that executes no host Rust publishes by
/// reservation (counting and writing together), never by a host replay of its
/// producer, so a machine with such a level reserves its unbounded final store.
pub(crate) fn reserving(level: &cq_lang_sequence::LevelNode) -> bool {
    !level.host_rust || level.children.iter().any(reserving)
}

fn variable_output(physical: &physical::Program, term: &Term, program: &Program) -> bool {
    match term {
        Term::Canon(_) | Term::Compact(_, _) => true,
        Term::Rows(_) => false,
        Term::Group(name, inner) => {
            physical
                .program
                .definitions
                .iter()
                .any(|definition| {
                    definition.name == *name
                        && matches!(&definition.operator,
                cq_lang_sequence::structures::physical::Operator::Group(group)
                    if !group.keys.is_empty())
                })
                || variable_output(physical, inner, program)
        }
        Term::Ref(name) => program
            .sequence
            .definitions
            .iter()
            .find(|d| symbol_name(&d.name) == symbol_name(name))
            .is_some_and(|d| variable_output(physical, &d.term, program)),
        Term::Map(_, t)
        | Term::Flatten(t)
        | Term::Fold(_, t)
        | Term::PartitionK { inner: t, .. }
        | Term::Tile { inner: t, .. }
        | Term::Store { inner: t, .. }
        | Term::Lookup { inner: t, .. } => variable_output(physical, t, program),
        Term::Union(terms) => terms.iter().any(|t| variable_output(physical, t, program)),
        Term::Choose(arms) => arms.iter().any(|(_, t)| variable_output(physical, t, program)),
    }
}

/// Largest checked candidate extent searched serially per parent.
const SERIAL_WITNESS_WINDOW: u128 = 32;

/// The serial window PL-WitnessSchedule records for `witness`: its checked
/// candidate extent, at least one, when that is at most the serial window.
pub fn serial_witness_window(
    witness: &structures::executable::WitnessRead,
    prefix_bounds: &std::collections::BTreeMap<String, cq_lang_sequence::bounds::Bound>,
) -> Option<u128> {
    cq_lang_sequence::witness_extent(witness, prefix_bounds)
        .filter(|extent| *extent <= SERIAL_WITNESS_WINDOW)
        .map(|extent| extent.max(1))
}

/// Formal rule PL-WitnessSchedule: A PH-Witness whose checked candidate extent is at most the serial window is scheduled serial at that extent; every other witness stays cooperative. A target refinement that needs parent identity cuts a parentless cooperative witness by the checked witness_cut rewrite in its own plan pass.
fn witness_advice(planned: &Planned, facts: &Analysis) -> syn::Result<Vec<Advice>> {
    let witnesses = structures::contract::check(&planned.physical, &planned.structures)?.bounded_witnesses;
    let mut advice = Vec::new();
    for (name, schedule) in &facts.witness_schedules {
        let cq_lang_sequence::WitnessSchedule::Cooperative { .. } = schedule else { continue };
        if let Some(window) = serial_witness_window(&witnesses[name], &facts.prefix_bounds) {
            let name = Ident::new(name, planned.program.sequence.definitions[0].name.span());
            advice.push(Advice::WitnessSerial { name, window });
        }
    }
    Ok(advice)
}

#[cfg(test)]
mod witness_tests {
    use super::*;

    /// `w` tests each row of `lx`, or, with `fanout`, of `l` expanded by `r`,
    /// whose rows share `a`.
    fn planned(fanout: bool, sequence: proc_macro2::TokenStream) -> Planned {
        use syn::parse::Parser;
        let (relation, definitions, parent) = if fanout {
            (quote!(relation R(a:u32,b:u32);), quote!(r = let rename R {a -> a,b -> b}; j = pipe probe first [a] l,r;), quote!(j))
        } else {
            (quote!(), quote!(lx = pipe select l if (x > 0);), quote!(lx))
        };
        let provider = fanout.then(|| quote!(r host scan = @reader as Reader []; r = @provider as Provider [a];));
        let (physical, structures, program) = (|input: syn::parse::ParseStream<'_>| {
            let physical: physical::Program = input.parse()?;
            let structures = structures::Program::parse(input, &physical)?;
            Ok((physical, structures, input.parse()?))
        })
        .parse2(quote! {
            physical {
                relation L(a:u32,x:i64); relation S(a:u32,y:i64); #relation
                l = pipe rename L {a -> a,x -> x};
                #definitions
                s = let rename S {a -> a,y -> y};
                w = pipe @w_idx bounded [#parent] with s as [wj] key [a] ordered y identity [0 < x exact] membership where [0 discharged as [wt] select (y < x)];
                answer = let canon project w keep {a,x};
                return answer as answer(a,x);
            } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
                l host scan = @reader as Reader [];
                s host scan = @reader as Reader [];
                s = @provider as Provider [a];
                #provider
                answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
            } #sequence
        })
        .unwrap();
        Planned { physical, structures, program, trace: Vec::new() }
    }

    fn advice(planned: &Planned) -> Vec<Advice> {
        let facts = cq_lang_sequence::contract::check(&planned.physical, &planned.structures, &planned.program).unwrap();
        witness_advice(planned, &facts).unwrap()
    }

    #[test]
    fn only_evidence_within_the_serial_window_plans_a_witness_schedule() {
        // Direct, Dynamic and Stored parents alike stay cooperative without evidence.
        let direct = planned(false, quote! {
            sequence { l = rows l; lx = map lx l; w = compact w lookup s [a] lx; result = store canon map answer w; }
        });
        assert!(advice(&direct).is_empty());
        let fanout = planned(true, quote! {
            sequence { l = rows l; w = compact w lookup s [a] flatten lookup r [a] l; result = store canon map answer w; }
        });
        assert!(advice(&fanout).is_empty());
        let stored = planned(false, quote! {
            sequence { l = rows l; lx = map lx l; parents = store lx; w = compact w lookup s [a] flatten tile 8 parents; result = store canon map answer w; }
        });
        assert!(advice(&stored).is_empty());
        let bounded = planned(false, quote! {
            sequence { l = rows l; lx = map lx l; w = compact w lookup s [a] lx; result = store canon map answer w; }
            evidence from authored("witness advice fixture") { count S = 32; }
        });
        assert_eq!(advice(&bounded), vec![syn::parse_quote!(witness_serial(w, 32))]);
    }
}
