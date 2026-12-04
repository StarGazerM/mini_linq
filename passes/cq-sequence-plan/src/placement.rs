//! DESIGN contract7-placement
//! Owns execution-level placement from checked dependencies and representation, not Rust meaning.
//! Contract 7, BE-RustRepresentation; source: doc/PLANNING-REDESIGN.md Contract and Architecture.
//! Logical Rust placement follows free variables (whole environment when lexically opaque).
//! DO NOT add Before sets/written-order chains, recognize `if` comparisons, or inspect syn::Type.
//! Device Rust requires identity read columns and closed captures; otherwise retain host execution.
//! DO NOT reorder joins here; Sequence placement preserves the recorded Physical plan.

use std::collections::{BTreeMap, BTreeSet};

use cq_lang_sequence::structures::{self, physical::{self, Operator}};
use cq_lang_sequence::{Definition, Guard, Len, Machine, Program, Term};
use cq_syntax::symbol_name;
use syn::Ident;

use crate::Advice;

pub(crate) fn boundaries(
    physical: &physical::Program,
    structures: &structures::Program,
    program: &Program,
    machine: &Machine,
    facts: &cq_lang_sequence::Analysis,
    catalog: &cq_lang_sequence::Catalog,
) -> syn::Result<Vec<Advice>> {
    let structures_analysis = structures::contract::check(physical, structures)?;
    let physical = structures_analysis.executable(physical);
    let Some(child) = machine.root.children.first() else {
        return Ok(Vec::new());
    };
    let host = vec![machine.root.name.clone()];
    let mut producer_level = vec![machine.root.name.clone(), child.name.clone()];
    if let Some(producer) = child.children.first() {
        producer_level.push(producer.name.clone());
    }
    let definitions = &program.sequence.definitions;
    let indices: BTreeMap<_, _> = definitions
        .iter()
        .enumerate()
        .map(|(i, definition)| (symbol_name(&definition.name), i))
        .collect();
    let host_operations = host_operations(physical, &structures_analysis, facts);
    let mut host_feeds = BTreeSet::new();
    for definition in definitions {
        let mut refs = Vec::new();
        references(&definition.term, definitions, &indices, &mut refs);
        if requires_host(&definition.term, &host_operations)
            || refs.iter().any(|name| {
                host_feeds.contains(&symbol_name(name))
                    && !matches!(
                        definitions[indices[&symbol_name(name)]].term,
                        Term::Store { .. }
                    )
            })
        {
            host_feeds.insert(symbol_name(&definition.name));
        }
    }
    let authored: BTreeSet<_> = program
        .graded
        .iter()
        .flat_map(|graded| &graded.grades)
        .map(|grade| symbol_name(&grade.name))
        .collect();
    let mut names: BTreeSet<_> = indices.keys().cloned().collect();
    let mut published = BTreeSet::new();
    let mut advice = Vec::new();
    for definition in definitions {
        if !matches!(definition.term, Term::Store { .. })
            || authored.contains(&symbol_name(&definition.name))
        {
            continue;
        }
        let Some(result) = facts.results.get(&symbol_name(&definition.name)) else {
            continue;
        };
        // A row crosses below host only when every column has a recorded
        // device representation; machines whose child level runs host Rust
        // need none (BE-RustRepresentation).
        if !child.host_rust
            && !structures_analysis.layouts.get(result).is_some_and(|columns| {
                columns.iter().all(|column| {
                    facts.representation.identity.contains(column)
                        || facts.representation.encoded.contains(column)
                })
            })
        {
            continue;
        }
        let physical_result = physical
            .program
            .definitions
            .iter()
            .find(|physical| symbol_name(&physical.name) == *result)
            .expect("checked result");
        if !structures_analysis.filtered.contains_key(result)
            && !physical_result.operator.operands().iter().any(|input| {
                physical
                    .program
                    .definitions
                    .iter()
                    .any(|source| {
                        source.name == **input && matches!(source.operator, Operator::Guard(_))
                    })
            })
        {
            continue;
        }
        if !host_feeds.contains(&symbol_name(&definition.name))
            || !reads_at(&definition.term, Some(result), &structures_analysis, facts, catalog, &host, &host)
        {
            continue;
        }
        let mut fresh = format!("__sequence_host_{}", symbol_name(&definition.name));
        while !names.insert(fresh.clone()) {
            fresh.push('_');
        }
        let producer = Ident::new(&fresh, definition.name.span());
        advice.push(Advice::Publish {
            name: definition.name.clone(),
            producer: producer.clone(),
        });
        advice.push(Advice::Grade {
            name: producer,
            level: host.clone(),
            machine: machine.name.clone(),
        });
        advice.push(Advice::Grade {
            name: definition.name.clone(),
            level: vec![machine.root.name.clone(), child.name.clone()],
            machine: machine.name.clone(),
        });
    }
    for definition in definitions {
        // Unary consumers do not merge the driver spaces of their input.
        // In particular, lowering records set union as `canon union [...]`.
        // Publish its independent arms before placing the consumer at host.
        let mut term = &definition.term;
        while let Term::Store { inner, .. }
        | Term::Canon(inner)
        | Term::Map(_, inner)
        | Term::Compact(_, inner)
        | Term::Flatten(inner)
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Lookup { inner, .. } = term
        {
            term = inner;
        }
        let Term::Union(arms) = term else { continue };
        let mut domains = BTreeSet::new();
        driver_domains(term, definitions, &indices, &mut domains);
        if domains.len() <= 1
            || authored.contains(&symbol_name(&definition.name))
            || !arms.iter().all(|arm| matches!(arm, Term::Ref(_)))
        {
            continue;
        }
        advice.push(Advice::Grade {
            name: definition.name.clone(),
            level: host.clone(),
            machine: machine.name.clone(),
        });
        for arm in arms {
            let Term::Ref(name) = arm else { unreachable!() };
            if authored.contains(&symbol_name(name)) || !published.insert(symbol_name(name)) {
                continue;
            }
            if host_feeds.contains(&symbol_name(name)) {
                advice.push(Advice::Store(name.clone()));
                advice.push(Advice::Grade {
                    name: name.clone(),
                    level: host.clone(),
                    machine: machine.name.clone(),
                });
                continue;
            }
            let mut fresh = format!("__sequence_publish_{}", symbol_name(name));
            while !names.insert(fresh.clone()) {
                fresh.push('_');
            }
            let producer = Ident::new(&fresh, name.span());
            advice.push(Advice::Publish {
                name: name.clone(),
                producer: producer.clone(),
            });
            advice.push(Advice::Grade {
                name: producer,
                level: producer_level.clone(),
                machine: machine.name.clone(),
            });
            advice.push(Advice::Grade {
                name: name.clone(),
                level: host.clone(),
                machine: machine.name.clone(),
            });
        }
    }
    Ok(advice)
}

pub(crate) fn advise(
    physical: &physical::Program,
    structures: &structures::Program,
    program: &Program,
    machine: &Machine,
    parallel: bool,
    facts: &cq_lang_sequence::Analysis,
    source: &Program,
    catalog: &cq_lang_sequence::Catalog,
) -> syn::Result<Vec<Advice>> {
    let structures_analysis = structures::contract::check(physical, structures)?;
    // Sequence names resolve in the executable graph Structures checked.
    let physical = structures_analysis.executable(physical);
    let host = vec![machine.root.name.clone()];
    let publication = if parallel {
        machine
            .root
            .children
            .first()
            .map(|child| vec![machine.root.name.clone(), child.name.clone()])
            .unwrap_or_else(|| host.clone())
    } else {
        host.clone()
    };
    let producer = if publication.len() > 1 {
        machine.root.children[0]
            .children
            .first()
            .map(|child| {
                let mut path = publication.clone();
                path.push(child.name.clone());
                path
            })
            .unwrap_or_else(|| publication.clone())
    } else {
        host.clone()
    };
    let definitions = &program.sequence.definitions;
    let indices: BTreeMap<_, _> = definitions
        .iter()
        .enumerate()
        .map(|(i, d)| (symbol_name(&d.name), i))
        .collect();
    let recorded: BTreeMap<_, _> = program
        .graded
        .as_ref()
        .into_iter()
        .flat_map(|g| &g.grades)
        .map(|g| {
            let mut level = g.level.clone();
            if level
                .first()
                .is_some_and(|n| symbol_name(n) != symbol_name(&machine.root.name))
            {
                level.insert(0, machine.root.name.clone());
            }
            (symbol_name(&g.name), level)
        })
        .collect();
    let authored: BTreeSet<_> = source
        .graded
        .iter()
        .flat_map(|graded| &graded.grades)
        .map(|grade| symbol_name(&grade.name))
        .collect();
    let producer_model = producer.iter().skip(1).fold(&machine.root, |node, name| {
        node.children
            .iter()
            .find(|child| child.name == *name)
            .expect("selected machine path")
    });
    let opaque = if producer_model.host_rust {
        BTreeSet::new()
    } else {
        host_operations(physical, &structures_analysis, facts)
    };
    let row_predicates: BTreeSet<_> = physical
        .program
        .definitions
        .iter()
        .filter(|definition| row_predicate(&definition.operator))
        .map(|definition| symbol_name(&definition.name))
        .collect();
    let mut stores = BTreeSet::new();
    let mut levels: Vec<Option<Vec<Ident>>> = definitions
        .iter()
        .map(|d| recorded.get(&symbol_name(&d.name)).cloned())
        .collect();
    let mut advice = Vec::new();
    for (i, d) in definitions.iter().enumerate() {
        let result = facts.results.get(&symbol_name(&d.name)).map(String::as_str);
        let host_reads = reads_at(&d.term, result, &structures_analysis, facts, catalog, &host, &host);
        let descendant_reads = reads_at(&d.term, result, &structures_analysis, facts, catalog, &producer, &publication)
            || reads_at(&d.term, result, &structures_analysis, facts, catalog, &publication, &publication);
        // BE-Length permits a growing publication at host, not at a separated
        // level. In particular, equal-support choice arms may have different
        // lengths; do not invent a capacity to make their split dispatch fit.
        // A witness cut is the exception: its count stays on the device for
        // its only reader, the witness (BE-WitnessCut).
        let growing_store = matches!(d.term, Term::Store { capacity: None, .. })
            && matches!(
                facts.lengths.get(&symbol_name(&d.name)),
                Some(Len::Unknown(None))
            )
            && !facts.witness_cut_publications.contains_key(&symbol_name(&d.name));
        let at_host = matches!(d.term, Term::Rows(_))
            || requires_host(&d.term, &opaque)
            || (host_reads && (!descendant_reads || growing_store));
        if at_host && levels[i].is_none() {
            levels[i] = Some(host.clone());
        }
        if i + 1 == definitions.len() && !matches!(d.term, Term::Store { .. }) {
            advice.push(Advice::Store(d.name.clone()));
            stores.insert(i);
        }
    }
    // Host-only evaluation stops at a checked numeric publication boundary.
    // Pulling a descendant-only lookup through that boundary would invalidate
    // its recorded provider token even though its rows can be published at host.
    for i in (0..definitions.len()).rev() {
        if levels[i].as_ref() != Some(&host) {
            continue;
        }
        let mut refs = Vec::new();
        references(&definitions[i].term, definitions, &indices, &mut refs);
        for name in refs {
            if let Some(&source) = indices.get(&symbol_name(name))
                && !recorded.contains_key(&symbol_name(name))
                && !matches!(definitions[source].term, Term::Store { .. })
                && !stores.contains(&source)
            {
                let definition = &definitions[source];
                let result = facts.results.get(&symbol_name(name)).map(String::as_str);
                if !requires_host(&definition.term, &opaque)
                    && !reads_at(&definition.term, result, &structures_analysis, facts, catalog, &host, &host)
                    && (reads_at(
                        &definition.term,
                        result,
                        &structures_analysis,
                        facts,
                        catalog,
                        &producer,
                        &publication,
                    ) || reads_at(
                        &definition.term,
                        result,
                        &structures_analysis,
                        facts,
                        catalog,
                        &publication,
                        &publication,
                    ))
                {
                    advice.push(Advice::Store(name.clone()));
                    stores.insert(source);
                    continue;
                }
                levels[source] = Some(host.clone());
            }
        }
    }
    for i in (0..definitions.len()).rev() {
        let d = &definitions[i];
        let stored = matches!(d.term, Term::Store { .. }) || stores.contains(&i);
        if levels[i].is_none() {
            let preferred = if stored {
                if i + 1 == definitions.len()
                    || facts
                        .results
                        .get(&symbol_name(&d.name))
                        .is_some_and(|result| rebuilds_native_provider(physical, structures, &structures_analysis, result))
                    || has_row_work(
                        &d.term,
                        definitions,
                        &indices,
                        &row_predicates,
                        &mut BTreeSet::new(),
                    )
                {
                    publication.clone()
                } else {
                    host.clone()
                }
            } else {
                producer.clone()
            };
            let result = facts.results.get(&symbol_name(&d.name)).map(String::as_str);
            let selected = [&preferred, &publication, &producer, &host]
                .into_iter()
                .position(|level| {
                    let read_level = if stored && level == &publication && publication != host {
                        &producer
                    } else {
                        level
                    };
                    reads_at(&d.term, result, &structures_analysis, facts, catalog, read_level, level)
                });
            // Keep an impossible candidate visible to the catalog checker.
            levels[i] = Some(match selected {
                Some(1) => publication.clone(),
                Some(2) => producer.clone(),
                Some(3) => host.clone(),
                _ => preferred,
            });
        }
        let level = levels[i].as_ref().unwrap().clone();
        let read_level = if stored && level == publication && publication != host {
            producer.clone()
        } else {
            level
        };
        let mut refs = Vec::new();
        references(&d.term, definitions, &indices, &mut refs);
        for name in refs {
            if let Some(&source) = indices.get(&symbol_name(name))
                && levels[source].is_none()
                && !matches!(definitions[source].term, Term::Store { .. })
                && !stores.contains(&source)
            {
                levels[source] = Some(read_level.clone());
            }
        }
    }
    // BE-Scope: a retained descendant result still cannot be read directly by
    // a host operation. Publish its completed producer at host, rather than
    // pulling the lookup pipeline (or an opaque consumer) across its boundary.
    // A bare host `store producer` already expresses that transfer.
    let mut names: BTreeSet<_> = indices.keys().cloned().collect();
    let mut host_publications = BTreeMap::new();
    for (i, definition) in definitions.iter().enumerate() {
        if levels[i].as_ref() != Some(&host)
            || matches!(&definition.term, Term::Store { inner, .. } if matches!(inner.as_ref(), Term::Ref(_)))
        {
            continue;
        }
        let mut refs = Vec::new();
        references(&definition.term, definitions, &indices, &mut refs);
        for name in refs {
            let source = indices[&symbol_name(name)];
            if levels[source].as_ref() == Some(&host)
                || authored.contains(&symbol_name(name))
                || (!matches!(definitions[source].term, Term::Store { .. })
                    && !stores.contains(&source))
                || host_publications.contains_key(&source)
            {
                continue;
            }
            let mut fresh = format!("__sequence_publish_{}", symbol_name(name));
            while !names.insert(fresh.clone()) {
                fresh.push('_');
            }
            let published_producer = Ident::new(&fresh, name.span());
            let level = levels[source].as_ref().unwrap();
            let producer_level = if *level == publication {
                producer.clone()
            } else {
                level.clone()
            };
            host_publications.insert(source, producer_level.clone());
            advice.push(Advice::Publish {
                name: name.clone(),
                producer: published_producer.clone(),
            });
            advice.push(Advice::Grade {
                name: published_producer,
                level: producer_level,
                machine: machine.name.clone(),
            });
            levels[source] = Some(host.clone());
        }
    }
    // A host view stays a view when its retained consumer is also at host.
    // Materialize only actual crossings into a descendant execution extent.
    for (i, definition) in definitions.iter().enumerate() {
        let level = levels[i].as_ref().unwrap();
        let stored = matches!(definition.term, Term::Store { .. }) || stores.contains(&i);
        let read_level = if let Some(producer_level) = host_publications.get(&i) {
            producer_level
        } else if stored && *level == publication && publication != host {
            &producer
        } else {
            level
        };
        let mut refs = Vec::new();
        references(&definition.term, definitions, &indices, &mut refs);
        for name in refs {
            if let Some(&source) = indices.get(&symbol_name(name))
                && let Some(source_level) = &levels[source]
                && source_level != read_level
                && read_level.starts_with(source_level)
                && !matches!(definitions[source].term, Term::Store { .. })
                && stores.insert(source)
            {
                advice.push(Advice::Store(definitions[source].name.clone()));
            }
        }
    }
    for (d, level) in definitions.iter().zip(levels) {
        if !authored.contains(&symbol_name(&d.name))
            && recorded.get(&symbol_name(&d.name)) != level.as_ref()
        {
            advice.push(Advice::Grade {
                name: d.name.clone(),
                level: level.unwrap_or_else(|| host.clone()),
                machine: machine.name.clone(),
            });
        }
    }
    Ok(advice)
}

fn has_row_work(
    term: &Term,
    definitions: &[cq_lang_sequence::Definition],
    indices: &BTreeMap<String, usize>,
    row_predicates: &BTreeSet<String>,
    seen: &mut BTreeSet<usize>,
) -> bool {
    match term {
        Term::Lookup { .. } => true,
        Term::Ref(name) => indices.get(&symbol_name(name)).is_some_and(|&i| {
            seen.insert(i)
                && has_row_work(
                    &definitions[i].term,
                    definitions,
                    indices,
                    row_predicates,
                    seen,
                )
        }),
        Term::Rows(_) => false,
        Term::Map(name, t) | Term::Compact(name, t) => {
            row_predicates.contains(&symbol_name(name))
                || has_row_work(t, definitions, indices, row_predicates, seen)
        }
        Term::Flatten(t)
        | Term::Fold(_, t)
        | Term::Group(_, t)
        | Term::Canon(t)
        | Term::Tile { inner: t, .. }
        | Term::PartitionK { inner: t, .. }
        | Term::Store { inner: t, .. } => {
            has_row_work(t, definitions, indices, row_predicates, seen)
        }
        Term::Union(terms) => terms
            .iter()
            .any(|t| has_row_work(t, definitions, indices, row_predicates, seen)),
        Term::Choose(arms) => arms
            .iter()
            .any(|(_, t)| has_row_work(t, definitions, indices, row_predicates, seen)),
    }
}

// Rebuilding a row-oriented native provider requires descendant row work.
// Columns already expose the descriptors consumed by source provider builds;
// retain their host boundary instead of materializing an identity row stream.
// Both choices use declared ABI facts, never Rust spelling or catalog levels.
// A retained row bag is also a publication: unlike columns, a packed radix
// relation cannot lend an interval view of a selected subset of its rows.
fn rebuilds_native_provider(
    physical: &physical::Program,
    structures: &structures::Program,
    structures_analysis: &structures::Analysis,
    result: &str,
) -> bool {
    let builds = structures_analysis.built.get(result);
    if builds.is_none() && !structures_analysis.retained.contains_key(result) {
        return false;
    }
    let mut selected = false;
    let mut source = result.to_owned();
    loop {
        let Some(definition) = physical
            .program
            .definitions
            .iter()
            .find(|definition| symbol_name(&definition.name) == source)
        else {
            return false;
        };
        match &definition.operator {
            Operator::Rename(rename) => {
                let host = symbol_name(&rename.relation);
                return structures.structures.entries.iter().any(|entry| {
                    let cq_lang_sequence::structures::Structure::Host { reader, keyed, .. } =
                        &entry.structure
                    else {
                        return false;
                    };
                    matches!(reader, cq_lang_sequence::structures::ReaderRef::Scan)
                        && structures_analysis
                            .physical
                            .hosts
                            .get(&symbol_name(&entry.name))
                            == Some(&host)
                        && {
                            use structures::provider::NativeAbi;
                            let abi = structures_analysis.facts(&keyed.provider).abi;
                            (selected && entry.name == definition.name && abi == Some(NativeAbi::RadixRelation))
                                || (matches!(abi, Some(NativeAbi::Range | NativeAbi::Radix | NativeAbi::RadixRelation))
                                    && builds.is_some_and(|layouts| {
                                        layouts.iter().any(|(_, provider)| *provider != keyed.provider)
                                    }))
                        }
                });
            }
            Operator::Project(project) => source = symbol_name(&project.input),
            op @ (Operator::Select(_) | Operator::Point(..) | Operator::Bounded(_)) => {
                let select = structures::executable::selection(op).expect("executable selection");
                selected = true;
                source = symbol_name(&select.input)
            }
            _ => return false,
        }
    }
}

fn requires_host(term: &Term, opaque: &BTreeSet<String>) -> bool {
    match term {
        Term::Group(_, inner) => !crate::key_partition::contains_partition(inner),
        Term::Map(name, inner) | Term::Compact(name, inner) => {
            opaque.contains(&symbol_name(name)) || requires_host(inner, opaque)
        }
        // Provider construction has its own stored boundary. Reading its
        // recorded layout does not re-evaluate its host predicate.
        Term::Lookup { inner, .. }
        | Term::Flatten(inner)
        | Term::Fold(_, inner)
        | Term::Canon(inner)
        | Term::Store { inner, .. }
        | Term::PartitionK { inner, .. }
        | Term::Tile { inner, .. } => requires_host(inner, opaque),
        Term::Union(arms) => arms.iter().any(|term| requires_host(term, opaque)),
        Term::Choose(arms) => arms.iter().any(|(_, term)| requires_host(term, opaque)),
        _ => false,
    }
}

// Provider levels describe where a read executes, independently of where its
// index was constructed. This also keeps authored grades untouched: impossible
// authored reads are rejected by the final catalog check, not silently moved.
// Lookup admission is the catalog checker's own predicate (including
// PL-Resident for a host handle read below host), never a second rule.
fn reads_at(
    term: &Term,
    result: Option<&str>,
    structures_analysis: &structures::Analysis,
    facts: &cq_lang_sequence::Analysis,
    catalog: &cq_lang_sequence::Catalog,
    level: &[Ident],
    canon_level: &[Ident],
) -> bool {
    use cq_lang_sequence::Obligation;
    let at = |registered: &[String], level: &[Ident]| {
        registered.len() == level.len()
            && registered
                .iter()
                .zip(level)
                .all(|(name, ident)| ident == name.as_str())
    };
    match term {
        Term::Lookup {
            provider, inner, ..
        } => {
            let provider = symbol_name(provider);
            facts.obligations.iter().all(|obligation| {
                let Obligation::Provider {
                    provider: name,
                    capability,
                    instance,
                    ..
                } = obligation
                else {
                    return true;
                };
                *name != provider
                    || crate::catalog::provider_admitted(
                        structures_analysis,
                        facts,
                        catalog,
                        &provider,
                        capability,
                        instance,
                        level.len() > 1,
                        |registered| registered.iter().any(|registered| at(registered, level)),
                    )
            }) && reads_at(inner, result, structures_analysis, facts, catalog, level, canon_level)
        }
        Term::Canon(inner) => {
            facts.obligations.iter().all(|obligation| {
                // Placement predicts the boundary level; grading records it.
                let Obligation::Canon {
                    result: name,
                    canonical,
                    answer_index,
                    ..
                } = obligation
                else {
                    return true;
                };
                result != Some(name.as_str())
                    || crate::catalog::canon_available(
                        catalog,
                        canonical.as_ref(),
                        answer_index.as_ref(),
                        |registered| registered.iter().any(|level| at(level, canon_level)),
                    )
            }) && reads_at(inner, result, structures_analysis, facts, catalog, level, canon_level)
        }
        Term::Map(_, inner)
        | Term::Compact(_, inner)
        | Term::Flatten(inner)
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Store { inner, .. }
        | Term::PartitionK { inner, .. }
        | Term::Tile { inner, .. } => reads_at(inner, result, structures_analysis, facts, catalog, level, canon_level),
        Term::Union(arms) => arms
            .iter()
            .all(|term| reads_at(term, result, structures_analysis, facts, catalog, level, canon_level)),
        Term::Choose(arms) => arms
            .iter()
            .all(|(_, term)| reads_at(term, result, structures_analysis, facts, catalog, level, canon_level)),
        Term::Ref(_) | Term::Rows(_) => true,
    }
}

fn references<'a>(
    term: &'a Term,
    definitions: &'a [Definition],
    indices: &BTreeMap<String, usize>,
    result: &mut Vec<&'a Ident>,
) {
    match term {
        Term::Ref(name) => result.push(name),
        Term::Rows(_) => {}
        Term::Map(_, t)
        | Term::Compact(_, t)
        | Term::Flatten(t)
        | Term::Fold(_, t)
        | Term::Group(_, t)
        | Term::Canon(t)
        | Term::Tile { inner: t, .. }
        | Term::PartitionK { inner: t, .. }
        | Term::Store { inner: t, .. }
        | Term::Lookup { inner: t, .. } => references(t, definitions, indices, result),
        Term::Union(terms) => {
            for t in terms {
                references(t, definitions, indices, result);
            }
        }
        Term::Choose(arms) => {
            for (guard, t) in arms {
                // BE-Choose reads a published count at the choice's own grade.
                // It is a scope dependency even when neither arm reads its rows.
                if let Guard::Lt(length, _) | Guard::Ge(length, _) = guard {
                    length_references(length, definitions, indices, result);
                }
                if let Guard::Statistic(read) = guard {
                    result.push(&read.ready);
                }
                references(t, definitions, indices, result);
            }
        }
    }
}

fn length_references<'a>(
    length: &Len,
    definitions: &'a [Definition],
    indices: &BTreeMap<String, usize>,
    result: &mut Vec<&'a Ident>,
) {
    match length {
        Len::Input(name) | Len::Scan(name) => {
            if let Some(&index) = indices.get(name) {
                result.push(&definitions[index].name);
            }
        }
        Len::CeilDiv(inner, _) => length_references(inner, definitions, indices, result),
        Len::Add(left, right) => {
            length_references(left, definitions, indices, result);
            length_references(right, definitions, indices, result);
        }
        Len::Lit(_) | Len::Unknown(_) => {}
    }
}

fn driver_domains(
    term: &Term,
    definitions: &[cq_lang_sequence::Definition],
    indices: &BTreeMap<String, usize>,
    domains: &mut BTreeSet<String>,
) {
    match term {
        Term::Rows(name) => {
            domains.insert(symbol_name(name));
        }
        Term::Ref(name) => {
            let definition = &definitions[indices[&symbol_name(name)]];
            if matches!(definition.term, Term::Store { .. }) {
                domains.insert(symbol_name(name));
            } else {
                driver_domains(&definition.term, definitions, indices, domains);
            }
        }
        Term::Map(_, inner)
        | Term::Compact(_, inner)
        | Term::Flatten(inner)
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Canon(inner)
        | Term::Tile { inner, .. }
        | Term::PartitionK { inner, .. }
        | Term::Store { inner, .. }
        | Term::Lookup { inner, .. } => driver_domains(inner, definitions, indices, domains),
        Term::Union(arms) => {
            for arm in arms {
                driver_domains(arm, definitions, indices, domains);
            }
        }
        Term::Choose(arms) => {
            for (_, arm) in arms {
                driver_domains(arm, definitions, indices, domains);
            }
        }
    }
}

// Row-to-row comparisons and noncontiguous domains (including inequality
// against a captured constant) require actual rows, not one host interval.
fn row_predicate(operator: &Operator) -> bool {
    use cq_syntax::EqualityValue;
    use cq_syntax::constraint::{Comparison, Constraint, Term as Scalar};

    fn constraint(predicate: &Constraint) -> bool {
        match predicate {
            Constraint::Compare {
                left,
                comparison,
                right,
            } => {
                (matches!(left, Scalar::Variable(_)) && matches!(right, Scalar::Variable(_)))
                    || (matches!(comparison, Comparison::Ne(_))
                        && (matches!(left, Scalar::Variable(_))
                            || matches!(right, Scalar::Variable(_))))
            }
            Constraint::Between { term, low, high } => {
                matches!(term, Scalar::Variable(_))
                    && (matches!(low, Scalar::Variable(_)) || matches!(high, Scalar::Variable(_)))
            }
            Constraint::Or(_) => predicate.variables().next().is_some(),
            Constraint::In { term, .. } => matches!(term, Scalar::Variable(_)),
        }
    }

    match operator {
        Operator::Guard(_) => true,
        op @ (Operator::Select(_) | Operator::Point(..) | Operator::Bounded(_)) => {
            let select = structures::executable::selection(op).expect("executable selection");
            select
                .condition
                .equalities
                .iter()
                .any(|equality| matches!(equality.right, EqualityValue::Variable(_)))
                || select.condition.constraints.iter().any(constraint)
        }
        _ => false,
    }
}

/// Results whose operations must run at host. A PH-Witness read has no
/// Sequence term for its probe or tests: its membership projection, the only
/// named Sequence step, runs where every one of its virtual operations can.
fn host_operations(
    physical: &physical::Program,
    structures_analysis: &structures::Analysis,
    facts: &cq_lang_sequence::Analysis,
) -> BTreeSet<String> {
    let mut host: BTreeSet<_> = physical
        .program
        .definitions
        .iter()
        .filter(|definition| facts.representation.requires_host(&structures_analysis.physical, definition))
        .map(|definition| symbol_name(&definition.name))
        .collect();
    let witnesses: Vec<_> = structures_analysis
        .bounded_witnesses
        .iter()
        .filter(|(_, witness)| {
            std::iter::once(&witness.probe)
                .chain(&witness.predicates)
                .any(|operation| host.contains(operation))
        })
        .map(|(name, _)| name.clone())
        .collect();
    host.extend(witnesses);
    host
}

#[cfg(test)]
mod tests {
    use super::*;
    include!("../tests/support/mod.rs");
    use cq_lang_sequence::structures::{Program as Structures, physical::Program as Physical};
    use cq_lang_sequence::structures::Providers;
    use cq_lang_sequence::{Catalog, LevelNode};

    fn machine() -> Machine {
        fn node(name: &str, children: Vec<LevelNode>) -> LevelNode {
            LevelNode {
                name: syn::parse_str(name).unwrap(),
                host_rust: name == "host",
                collaborative: name == "block",
                dynamic: name == "device",
                width: (name == "block").then_some(32),
                shared_bytes: None,
                children,
            }
        }
        Machine {
            refine: None,
            root_partition: None,
            name: syn::parse_quote!(target),
            items: 1,
            key_partition_threshold: 65536,
            key_partition_cache_threshold: 6 * 1024 * 1024,
            layout: None,
            root: node("host", vec![node("device", vec![node("block", vec![])])]),
        }
    }

    fn membership() -> (Physical, Structures, Program) {
        let (physical, structures) = structure_fixture! {
            physical {
                relation L(a:i32); relation R(a:i32,s:StringCode);
                l = pipe rename L {a -> a};
                r = let rename R {a -> a,s -> s};
                answer = let canon semi eager [a] l,r;
                return answer as answer(a);
            }
            structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; index = Index { reads [exact, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                l host scan = @reader as Reader []; r host scan = @reader as Reader [];
                r = @index as Index [a]; answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
            }
        };
        let program = cq_sequence_lowering::compile(&physical, &structures).unwrap();
        (physical, structures, program)
    }

    fn catalog(levels: Vec<Vec<String>>) -> Catalog {
        let declared: Providers = syn::parse_quote!(providers {
            index = Index { reads [exact, membership], build inferred };
            sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared };
        });
        let mut declarations = declared.declarations.into_iter();
        let mut catalog = Catalog::default();
        catalog.register(declarations.next().unwrap(), levels);
        catalog.register(
            declarations.next().unwrap(),
            vec![
                vec!["host".into()],
                vec!["host".into(), "device".into()],
                vec!["host".into(), "device".into(), "block".into()],
            ],
        );
        catalog
    }

    fn filtered_codes(
        ty: proc_macro2::TokenStream,
        condition: proc_macro2::TokenStream,
    ) -> (Physical, Structures, Program) {
        fixture! {
            physical {
                relation R(a:i32,s:#ty);
                r = pipe rename R {a -> a,s -> s};
                selected = pipe select r if (#condition);
                answer = let canon project selected keep {a};
                return answer as answer(a);
            }
            structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                r host scan = @reader as Reader [];
                answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
            }
            sequence {
                input = store rows r;
                selected = compact selected input;
                result = store canon map answer selected;
            }
        }
    }

    #[test]
    fn rust_placement_uses_identity_facts_not_expression_recognition() {
        for (condition, host_only) in [
            (quote::quote!(*a == threshold()), false),
            (quote::quote!(opaque(a)), false),
        ] {
            let (physical, structures, source) = fixture! {
                physical {
                    relation R(a:i32);
                    r = pipe rename R {a -> a};
                    selected = pipe guard r if (#condition);
                    answer = let canon project selected keep {a};
                    return answer as answer(a);
                }
                structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                    r host scan = @reader as Reader [];
                    answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
                }
                sequence {
                    input = store rows r;
                    result = store canon map answer input;
                }
                representation { identity [a]; }
            };
            let facts = cq_lang_sequence::contract::check(&physical, &structures, &source).unwrap();
            let structures_analysis = cq_lang_sequence::structures::contract::check(&physical, &structures).unwrap();
            assert_eq!(
                host_operations(&physical, &structures_analysis, &facts).contains("selected"),
                host_only
            );
            let mut encoded = source.clone();
            encoded.representation.identity.clear();
            encoded.representation.encoded.insert("a".into());
            let encoded_facts = cq_lang_sequence::contract::check(&physical, &structures, &encoded).unwrap();
            assert!(host_operations(&physical, &structures_analysis, &encoded_facts).contains("selected"));
        }
    }

    #[test]
    fn encoded_integer_or_and_in_predicates_execute_below_host() {
        for condition in [
            quote::quote!((s = 1i32) or (s = 2i32)),
            quote::quote!(s in {1i32, 2i32}),
        ] {
            let (physical, structures, source) = filtered_codes(quote::quote!(i32), condition);
            let facts = cq_lang_sequence::contract::check(&physical, &structures, &source).unwrap();
            let structures_analysis = cq_lang_sequence::structures::contract::check(&physical, &structures).unwrap();
            assert!(!host_operations(&physical, &structures_analysis, &facts).contains("selected"));
            let advice = advise(&physical, &structures, 
                &source,
                &machine(),
                true,
                &facts,
                &source,
                &catalog(Vec::new()),
            ).unwrap();
            assert!(advice.iter().any(|advice| matches!(advice,
                Advice::Grade { name, level, .. }
                    if name == "selected" && level.iter().map(symbol_name).collect::<Vec<_>>()
                        == ["host", "device", "block"])));
        }
    }

    #[test]
    fn string_relational_predicates_use_the_same_device_placement_rules() {
        for condition in [
            quote::quote!((s = "green") or (s = "blue")),
            quote::quote!(s in {"green", "blue"}),
        ] {
            let (physical, structures, source) = filtered_codes(quote::quote!(String), condition);
            let facts = cq_lang_sequence::contract::check(&physical, &structures, &source).unwrap();
            let structures_analysis = cq_lang_sequence::structures::contract::check(&physical, &structures).unwrap();
            assert!(!host_operations(&physical, &structures_analysis, &facts).contains("selected"));
            let advice = advise(&physical, &structures, 
                &source,
                &machine(),
                true,
                &facts,
                &source,
                &catalog(Vec::new()),
            ).unwrap();
            assert!(advice.iter().any(|advice| matches!(advice,
                Advice::Grade { name, level, .. }
                    if name == "selected" && level.iter().map(symbol_name).collect::<Vec<_>>()
                        == ["host", "device", "block"])));
        }
    }

    #[test]
    fn stored_noncontiguous_integer_predicates_publish_device_filtered_rows() {
        for condition in [
            quote::quote!((s = 1i32) or (s = 2i32)),
            quote::quote!(s in {1i32, 2i32}),
            quote::quote!(s != 1i32),
            quote::quote!(s != @(constants.c_object_array), s != @(constants.c_string_array)),
        ] {
            let (physical, structures, source) = filtered_codes(quote::quote!(i32), condition);
            let (physical, structures, source) = Advice::Store(syn::parse_quote!(selected))
                .apply(&physical, &structures, &source)
                .unwrap();
            let facts = cq_lang_sequence::contract::check(&physical, &structures, &source).unwrap();
            let structures_analysis = cq_lang_sequence::structures::contract::check(&physical, &structures).unwrap();
            let selected = &physical.program.definitions[1].operator;
            assert!(row_predicate(selected));
            let advice = advise(&physical, &structures, 
                &source,
                &machine(),
                true,
                &facts,
                &source,
                &catalog(Vec::new()),
            ).unwrap();
            assert!(advice.iter().any(|advice| matches!(advice,
                Advice::Grade { name, level, .. }
                    if name == "selected" && level.iter().map(symbol_name).collect::<Vec<_>>()
                        == ["host", "device"])));
        }
    }

    #[test]
    fn membership_placement_does_not_infer_host_from_right_payload_type() {
        let (physical, structures, source) = membership();
        let facts = cq_lang_sequence::contract::check(&physical, &structures, &source).unwrap();
            let structures_analysis = cq_lang_sequence::structures::contract::check(&physical, &structures).unwrap();
        let target = machine();
        let available = catalog(vec![
            vec!["host".into(), "device".into()],
            vec!["host".into(), "device".into(), "block".into()],
        ]);
        assert!(!host_operations(&physical, &structures_analysis, &facts).contains("answer"));
        // A structural rename does not evaluate Rust on its payload. Neither
        // the payload's spelling nor its absence from the key requires host Rust.
        assert!(!host_operations(&physical, &structures_analysis, &facts).contains("r"));
        assert!(
            !boundaries(&physical, &structures, &source, &target, &facts, &available).unwrap()
                .iter()
                .any(|advice| matches!(advice, Advice::Publish { name, .. } if name == "answer"))
        );
        let advice = advise(&physical, &structures, &source, &target, true, &facts, &source, &available).unwrap();
        // STR-RowsByValue: the single-reader canon `answer` is not stored, so
        // like a canon pipe it executes at the provider's deepest level and
        // its output store is published at device.
        assert!(advice.iter().any(|advice| matches!(advice,
            Advice::Grade { name, level, .. }
                if name == "answer" && level.iter().map(symbol_name).collect::<Vec<_>>()
                    == ["host", "device", "block"])));
        assert!(advice.iter().any(|advice| matches!(advice,
            Advice::Grade { name, level, .. }
                if name == "__sequence_output" && level.iter().map(symbol_name).collect::<Vec<_>>()
                    == ["host", "device"])));
    }

    #[test]
    fn host_only_provider_reads_keep_integer_membership_at_host() {
        let (physical, structures, source) = membership();
        let facts = cq_lang_sequence::contract::check(&physical, &structures, &source).unwrap();
            let structures_analysis = cq_lang_sequence::structures::contract::check(&physical, &structures).unwrap();
        let advice = advise(&physical, &structures, 
            &source,
            &machine(),
            true,
            &facts,
            &source,
            &catalog(vec![vec!["host".into()]]),
        ).unwrap();
        assert!(advice.iter().any(|advice| matches!(advice,
            Advice::Grade { name, level, .. }
                if name == "answer" && level.iter().map(symbol_name).collect::<Vec<_>>()
                    == ["host"])));
    }

    #[test]
    fn unsupported_authored_provider_read_grade_is_not_replaced() {
        let (physical, structures, source) = membership();
        let source =
            crate::rewrites::grade(&physical, &structures, &source, quote::quote!(target, answer at host)).unwrap();
        let facts = cq_lang_sequence::contract::check(&physical, &structures, &source).unwrap();
            let structures_analysis = cq_lang_sequence::structures::contract::check(&physical, &structures).unwrap();
        let available = catalog(vec![
            vec!["host".into(), "device".into()],
            vec!["host".into(), "device".into(), "block".into()],
        ]);
        let advice = advise(&physical, &structures, &source, &machine(), true, &facts, &source, &available).unwrap();
        assert!(
            !advice
                .iter()
                .any(|advice| matches!(advice, Advice::Grade { name, .. } if name == "answer"))
        );
        assert!(!reads_at(
            &source
                .sequence
                .definitions
                .iter()
                .find(|definition| definition.name == "answer")
                .unwrap()
                .term,
            Some("answer"),
            &structures_analysis,
            &facts,
            &available,
            &[syn::parse_quote!(host)],
            &[syn::parse_quote!(host)],
        ));
    }

    fn native_program(
        abi: proc_macro2::TokenStream,
        ty: proc_macro2::TokenStream,
        input: proc_macro2::TokenStream,
    ) -> (Physical, Structures, Program) {
        let (physical, mut structures, source) = fixture! {
            physical {
                relation R(a:i32); relation L(a:i32);
                consumer canonical;
                l = pipe rename L {a -> a};
                r = let rename R {a -> a};
                answer = pipe probe first [a] l,r;
                return answer as answer(a);
            }
            structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; native = Native { reads [exact, range, membership], build inferred #abi }; index = Index { reads [exact, membership], build inferred }; } l host scan = @reader as Reader []; r host scan = @native #input as Native []; r = #ty [a]; }
            sequence {
                input = store rows l;
                r = store rows r;
                answer = flatten lookup r [a] input;
                result = store answer;
            }
        };
        structures.structures.declare(&[]).unwrap();
        (physical, structures, source)
    }

    // Native ABI: nativeness of the scanned host provider is its token's
    // declared `abi` fact. Catalog read levels are consumption facts only.
    #[test]
    fn rebuilding_a_declared_native_provider_publishes_device_rows() {
        let descendant = vec![
            vec!["host".into(), "device".into()],
            vec!["host".into(), "device".into(), "block".into()],
        ];
        let with_host: Vec<Vec<String>> = std::iter::once(vec!["host".into()])
            .chain(descendant.iter().cloned())
            .collect();
        for (abi, ty, input, native_levels, rebuilds) in [
            // A rebuilt index over a declared native provider is row work.
            (
                quote::quote!(, abi range),
                quote::quote!(@index as Index),
                quote::quote!(),
                descendant.clone(),
                true,
            ),
            // Legal alternative: a host read level does not revoke the
            // declared fact; level shape is not a nativeness proxy.
            (
                quote::quote!(, abi range),
                quote::quote!(@index as Index),
                quote::quote!(),
                with_host.clone(),
                true,
            ),
            // Column descriptors feed the source provider build directly;
            // no descendant identity-copy publication is needed.
            (
                quote::quote!(, abi columns),
                quote::quote!(@index as Index),
                quote::quote!(input { keys 0; columns [i32 => i32] }),
                with_host.clone(),
                false,
            ),
            // The already matching native representation stays at host.
            (
                quote::quote!(, abi range),
                quote::quote!(@native as Native),
                quote::quote!(),
                descendant.clone(),
                false,
            ),
            // Descendant-only levels without a declared ABI are not native.
            (
                quote::quote!(),
                quote::quote!(@index as Index),
                quote::quote!(),
                descendant.clone(),
                false,
            ),
        ] {
            let (physical, structures, source) = native_program(abi.clone(), ty, input);
            let facts = cq_lang_sequence::contract::check(&physical, &structures, &source).unwrap();
            let structures_analysis = cq_lang_sequence::structures::contract::check(&physical, &structures).unwrap();
            let mut available = catalog(descendant.clone());
            available.register(
                syn::parse_quote!(native = Native { reads [exact, range, membership], build inferred #abi };),
                native_levels,
            );
            assert_eq!(rebuilds_native_provider(&physical, &structures, &structures_analysis, "r"), rebuilds);
            assert!(
                crate::catalog::check(&physical, &structures, &source, &facts, &available)
                    .err()
                    .is_none_or(|error| !error.to_string().contains("PL-Catalog"))
            );
            let advice = advise(&physical, &structures, &source, &machine(), true, &facts, &source, &available).unwrap();
            let expected = if rebuilds {
                vec!["host", "device"]
            } else {
                vec!["host"]
            };
            assert!(advice.iter().any(|advice| matches!(advice,
                Advice::Grade { name, level, .. }
                    if name == "r" && level.iter().map(symbol_name).collect::<Vec<_>>() == expected)));
        }
    }

    // PL-Catalog: a program cannot drop the target's declared native ABI to
    // change placement; the record must equal the catalog declaration.
    #[test]
    fn native_abi_omitted_from_a_catalog_token_is_rejected() {
        let (physical, structures, source) = native_program(
            quote::quote!(),
            quote::quote!(@index as Index),
            quote::quote!(),
        );
        let facts = cq_lang_sequence::contract::check(&physical, &structures, &source).unwrap();
            let structures_analysis = cq_lang_sequence::structures::contract::check(&physical, &structures).unwrap();
        let levels = vec![vec!["host".into(), "device".into()]];
        let mut available = catalog(levels.clone());
        available.register(
            syn::parse_quote!(native = Native { reads [exact, range, membership], build inferred, abi range };),
            levels,
        );
        let error = crate::catalog::check(&physical, &structures, &source, &facts, &available).unwrap_err();
        assert!(error.to_string().contains("PL-Catalog"), "{error}");
    }
}
