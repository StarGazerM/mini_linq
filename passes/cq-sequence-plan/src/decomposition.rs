use cq_lang_sequence::{LevelNode, Machine, Program, Term};

use crate::{Advice, Planned};

/// Enumerate paired partitions in definition order. Named pipe producers remain
/// named: the shared rewrite follows their references without fusing them.
/// Existing tiles are authored scheduling choices, including their item counts.
pub(crate) fn advise(
    checker: &mut cq_lang_sequence::contract::Checker,
    physical: &cq_lang_sequence::structures::physical::Program,
    structures: &cq_lang_sequence::structures::Program,
    program: &Program,
    machine: &Machine,
    width: Option<usize>,
    items: usize,
    segmented: bool,
) -> syn::Result<Planned> {
    let mut planned = Planned {
        physical: physical.clone(),
        structures: structures.clone(),
        program: program.clone(),
        trace: Vec::new(),
    };
    let Some(width) = width else {
        return Ok(planned);
    };
    let mut analysis = checker.check_shared(physical, structures, program)?;
    for definition in &program.sequence.definitions {
        if !matches!(definition.term, Term::Store { .. }) {
            continue;
        }
        let Some(grade) = program.graded.as_ref().and_then(|graded| {
            graded
                .grades
                .iter()
                .find(|grade| grade.name == definition.name)
        }) else {
            continue;
        };
        if grade.level.len() > 1
            && let Term::Store { inner, .. } = &definition.term
            && let Term::Ref(producer) = inner.as_ref()
            && program.graded.as_ref().is_some_and(|graded| {
                graded
                    .grades
                    .iter()
                    .any(|grade| grade.name == *producer && grade.level.len() == 1)
            })
        {
            continue; // A host-produced upload is not a device computation.
        }
        if grade.level.len() == 1 && grade.level[0] == machine.root.name {
            let Term::Store { inner, .. } = &definition.term else {
                unreachable!()
            };
            let Term::Ref(producer) = inner.as_ref() else {
                continue;
            };
            if !program.graded.as_ref().is_some_and(|graded| {
                graded
                    .grades
                    .iter()
                    .any(|grade| grade.name == *producer && grade.level.len() > 1)
            }) {
                continue;
            }
        }
        if has_tile(&planned.program, &definition.term) {
            continue;
        }
        if let Some(name) = unstored_input(&planned.program, &definition.term) {
            crate::push(checker, &mut planned, Advice::Store(name))?;
            // Root partition advice reads the root through the planned program's results.
            analysis = checker.check_shared(&planned.physical, &planned.structures, &planned.program)?;
        }
        let n = if let Some(tile) = blocked_vector_rows(&planned.structures, &planned.program, &definition.term) {
            width.div_ceil(tile).checked_mul(tile).ok_or_else(|| {
                syn::Error::new_spanned(&definition.name, "BE-Blocks: source tile width overflows usize")
            })?
        } else {
            // PL-RootParts: the machine may size the root parts from the checked analysis.
            machine
                .root_partition
                .map_or(width, |partition| partition(&planned.program, &analysis, &definition.name, width))
        };
        let step = Advice::Partition {
            name: definition.name.clone(),
            n,
            items: (items > 1 && expands(&planned.program, &definition.term)).then_some(items),
        };
        crate::push(checker, &mut planned, step)?;
    }
    if !segmented {
        return Ok(planned);
    }
    // The first partition distributes the input. Every named expansion after
    // that partition publishes offsets before another contiguous partition.
    // Physical retention boundaries already present in the input stay intact.
    let inner_width = width.checked_mul(items).ok_or_else(|| {
        syn::Error::new(
            machine.name.span(),
            "P-Decompose: partition width overflows usize",
        )
    })?;
    for definition in &program.sequence.definitions {
        if !matches!(&definition.term, Term::Flatten(inner) if matches!(inner.as_ref(), Term::Lookup { .. }))
        {
            continue;
        }
        let Some(grade) = program.graded.as_ref().and_then(|graded| {
            graded
                .grades
                .iter()
                .find(|grade| grade.name == definition.name)
        }) else {
            continue;
        };
        if grade.level.len() == 1 && grade.level[0] == machine.root.name {
            continue;
        }
        // Segment introduces an inline Store. BE-Boundary requires every
        // separated Store to be named, so only a collaborative grade admits
        // this local offsets publication; a task/pool keeps the plain schedule.
        let collaborative = grade
            .level
            .iter()
            .skip(1)
            .try_fold(&machine.root, |level, name| {
                level.children.iter().find(|child| child.name == *name)
            })
            .is_some_and(|level| level.collaborative);
        if !collaborative {
            continue;
        }
        if has_tile(program, &definition.term) {
            continue;
        }
        let step = Advice::Segment {
            name: definition.name.clone(),
            n: inner_width,
            items: (items > 1).then_some(items),
        };
        crate::push(checker, &mut planned, step)?;
    }
    Ok(planned)
}

pub(crate) fn width(level: &LevelNode) -> Option<usize> {
    level
        .width
        .or_else(|| level.children.iter().find_map(width))
}

/// Descending strip widths derived only from the machine's distributing width.
/// Halving retains a bounded logarithmic search, including non-power-of-two widths.
pub(crate) fn widths(level: &LevelNode) -> Vec<usize> {
    let mut widths = Vec::new();
    if let Some(mut n) = width(level) {
        while n > 0 {
            widths.push(n);
            n /= 2;
        }
    }
    widths
}

/// Source vector geometry is a Structures provider fact, not a machine-width
/// guess. Alignment is selected here and subsequently checked independently.
fn blocked_vector_rows(structures: &cq_lang_sequence::structures::Program, program: &Program, term: &Term) -> Option<usize> {
    match term {
        Term::Rows(name) => program.representation.blocks.scans.get(&cq_lang_sequence::structures::symbol_name(name)).map(|scan| structures.encoded.blocks.sources[&scan.source].vector_rows),
        Term::Ref(name) => producer(program, name).and_then(|term| blocked_vector_rows(structures, program, term)),
        Term::Map(_, inner) | Term::Compact(_, inner) | Term::Flatten(inner) | Term::Lookup { inner, .. } | Term::Fold(_, inner) | Term::Group(_, inner) | Term::Canon(inner) | Term::Store { inner, .. } => blocked_vector_rows(structures, program, inner),
        Term::Choose(arms) => arms.iter().filter_map(|(_, term)| blocked_vector_rows(structures, program, term)).max(),
        Term::Union(arms) => arms.iter().filter_map(|term| blocked_vector_rows(structures, program, term)).max(),
        Term::Tile { .. } | Term::PartitionK { .. } => None,
    }
}

fn unstored_input(program: &Program, term: &Term) -> Option<syn::Ident> {
    match term {
        Term::Ref(name) => match producer(program, name)? {
            Term::Rows(source) if program.representation.blocks.scans.contains_key(&cq_lang_sequence::structures::symbol_name(source)) => None,
            Term::Rows(_) => Some(name.clone()),
            Term::Store { .. } => None,
            term => unstored_input(program, term),
        },
        Term::Map(_, inner)
        | Term::Flatten(inner)
        | Term::Compact(_, inner)
        | Term::Lookup { inner, .. }
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Canon(inner)
        | Term::Store { inner, .. } => unstored_input(program, inner),
        Term::Tile { .. }
        | Term::PartitionK { .. }
        | Term::Union(_)
        | Term::Choose(_)
        | Term::Rows(_) => None,
    }
}

fn producer<'a>(program: &'a Program, name: &syn::Ident) -> Option<&'a Term> {
    program
        .sequence
        .definitions
        .iter()
        .find(|definition| definition.name == *name)
        .map(|definition| &definition.term)
}

fn has_tile(program: &Program, term: &Term) -> bool {
    match term {
        Term::Tile { .. } | Term::PartitionK { .. } => true,
        Term::Ref(name) => producer(program, name).is_some_and(|term| match term {
            // A published nested cover already supplies the parts for a
            // partial fold, unlike an ordinary flat stored producer.
            Term::Store { inner, .. } => {
                matches!(inner.as_ref(), Term::Tile { .. } | Term::PartitionK { .. })
            }
            term => has_tile(program, term),
        }),
        Term::Map(_, inner)
        | Term::Flatten(inner)
        | Term::Compact(_, inner)
        | Term::Lookup { inner, .. }
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Canon(inner)
        | Term::Store { inner, .. } => has_tile(program, inner),
        Term::Union(arms) => arms.iter().any(|term| has_tile(program, term)),
        Term::Choose(arms) => arms.iter().any(|(_, term)| has_tile(program, term)),
        Term::Rows(_) => false,
    }
}

fn expands(program: &Program, term: &Term) -> bool {
    match term {
        Term::Flatten(inner) if matches!(inner.as_ref(), Term::Lookup { .. }) => true,
        Term::Ref(name) => producer(program, name)
            .is_some_and(|term| !matches!(term, Term::Store { .. }) && expands(program, term)),
        Term::Map(_, inner)
        | Term::Flatten(inner)
        | Term::Compact(_, inner)
        | Term::Lookup { inner, .. }
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Canon(inner)
        | Term::Tile { inner, .. }
        | Term::PartitionK { inner, .. }
        | Term::Store { inner, .. } => expands(program, inner),
        Term::Union(arms) => arms.iter().any(|term| expands(program, term)),
        Term::Choose(arms) => arms.iter().any(|(_, term)| expands(program, term)),
        Term::Rows(_) => false,
    }
}
