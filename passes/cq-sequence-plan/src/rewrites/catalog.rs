use cq_lang_sequence::{Catalog, CatalogEntry, structures};
use cq_syntax::symbol_name;
use quote::quote;
use structures::{Capability, Facts, Provider, Structure, physical::Operator};

/// Freeze target-owned support in the recorded provider from its declared facts.
pub(crate) fn provider_support(
    facts: &Facts,
    membership_only: bool,
) -> Option<structures::ProviderSupport> {
    use structures::ProviderCapability::{Expand, Keys, Retain};
    let capabilities: Vec<_> = facts
        .supports
        .iter()
        .filter(|capability| !membership_only || **capability == Keys)
        .map(|capability| match capability {
            Retain => quote!(retain),
            Expand => quote!(expand),
            Keys => quote!(keys),
        })
        .collect();
    (!capabilities.is_empty()).then(|| syn::parse_quote!(supports [#(#capabilities),*]))
}

fn supplies_support(facts: &Facts, required: &[structures::ProviderCapability]) -> bool {
    required.iter().all(|capability| {
        facts.supports(*capability)
            || *capability == structures::ProviderCapability::Retain
                && facts.supports(structures::ProviderCapability::Expand)
    })
}

/// The declared facts of a catalog entry (PL-Catalog: declared by the catalog).
fn entry_facts(catalog: &Catalog, entry: &CatalogEntry) -> Facts {
    catalog
        .facts(&entry.provider)
        .expect("PL-Catalog: every catalog entry token is declared by its catalog")
}

/// Retype advice installing `provider` with its catalog declarations.
fn retype_advice(
    catalog: &Catalog,
    index: usize,
    span: proc_macro2::Span,
    provider: &Provider,
    supports: Option<structures::ProviderSupport>,
) -> proc_macro2::TokenStream {
    let declarations = provider
        .tokens()
        .filter_map(|token| catalog.declaration(token));
    let index = syn::LitInt::new(&index.to_string(), span);
    quote!(providers { #(#declarations)* } entry(#index) => #provider #supports)
}

/// Only live decisions constrain replacement. Unused support may change with
/// the selected implementation; a retained witness or filter may not go stale.
fn required_support(
    physical: &structures::physical::Program,
    analysis: &structures::Analysis,
    name: &str,
    keyed: &structures::Keyed,
    host: bool,
) -> Vec<structures::ProviderCapability> {
    use structures::ProviderCapability::{Expand, Keys, Retain};
    let levels = keyed.level_names();
    let selected = |keys: &[String]| {
        if host {
            let mut columns = levels.concat();
            columns.sort();
            return columns == keys;
        }
        analysis
            .built
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|built| {
                structures::prefix_depth(&built.0, keys).map(|depth| (built, depth))
            })
            .min_by_key(|((layout, _), depth)| (layout.len() != *depth, layout.len()))
            .is_some_and(|((layout, provider), _)| *layout == levels && *provider == keyed.provider)
    };
    let selected_candidate = |prefix: &[String], column: &str| {
        !host
            && levels.len() == 2
            && levels[0] == prefix
            && levels[1] == [column]
            && analysis
                .candidate_on(name, prefix, column)
                .is_some_and(|provider| *provider == keyed.provider)
    };
    let candidates = structures::physical::candidate_prefixes(physical, &analysis.physical);
    let mut required = Vec::new();
    if analysis.witnesses.keys().any(|first| {
        let share = &analysis.shares[first];
        share.build == name
            && candidates
                .iter()
                .find(|candidate| {
                    symbol_name(candidate.reader) == share.force
                        && candidate
                            .sides
                            .iter()
                            .any(|(build, prefix)| *build == name && *prefix == share.keys)
                })
                .map_or_else(
                    || selected(&share.keys),
                    |candidate| selected_candidate(&share.keys, &candidate.column),
                )
    }) {
        required.push(Retain);
    }
    for definition in &physical.program.definitions {
        if !analysis.expands.contains(&symbol_name(&definition.name)) {
            continue;
        }
        let Operator::Probe(_, read) = &definition.operator else {
            continue;
        };
        let mut keys: Vec<_> = read.columns.iter().map(symbol_name).collect();
        keys.sort();
        let needed = if matches!(read.choice, Some(structures::physical::Choice::Smallest(_))) {
            candidates
                .iter()
                .filter(|candidate| candidate.reader == &definition.name)
                .any(|candidate| {
                    candidate.sides.iter().any(|(build, prefix)| {
                        *build == name && selected_candidate(prefix, &candidate.column)
                    })
                })
        } else {
            symbol_name(&read.right) == name && selected(&keys)
        };
        if needed {
            required.push(Expand);
            break;
        }
    }
    if analysis.join_filters.values().flatten().any(|filter| {
        if symbol_name(&filter.build) != name {
            return false;
        }
        physical
            .program
            .definitions
            .iter()
            .find(|definition| definition.name == filter.covering)
            .is_some_and(|definition| match &definition.operator {
                Operator::Probe(_, read) | Operator::Semi(_, read) => {
                    let mut keys: Vec<_> = read.columns.iter().map(symbol_name).collect();
                    keys.sort();
                    selected(&keys)
                }
                _ => false,
            })
    }) {
        required.push(Keys);
    }
    required
}

/// Replace built providers with a catalog entry satisfying all of their
/// read obligations, preferring the recorded token and then catalog order.
///
/// Catalog levels constrain reads, not construction. Structures has no machine
/// grading; Sequence planning checks each selected token at its actual read levels.
/// Host scan adapters are preserved. Unsupported keyed host reads are retained
/// through `build_host_reads`; built indexes preserve their membership certificates.
/// Unlike `plan`, this operation explicitly replaces recorded providers.
/// The explicit Physical base drives read obligations; the returned pair includes
/// any Physical retention rewrite together with its selected Structures layer.
/// Callers must pass both returned bases to subsequent checking and Sequence
/// lowering; retention can change Physical even when selecting only providers.
/// Formal rule PL-Select: Stable-partition catalog order by recorded token, then select its first eligible entry.
pub fn select_from_catalog(
    physical: &structures::physical::Program,
    source: &structures::Program,
    catalog: &Catalog,
) -> syn::Result<(structures::physical::Program, structures::Program)> {
    select(physical, source, catalog, None)
}

/// Select providers while retaining admitted native results when a checked
/// representation rewrite is inapplicable. `admitted` names results whose
/// existing provider obligations the caller's target catalog already supports;
/// the target must still check scheduled read levels after planning.
/// Native row collections retain their collection ABI in this mode.
/// Keyed host adapters are retained even when their storage type is already
/// admitted: a lazy host fallback is not the published storage value itself.
pub fn select_from_catalog_preserving(
    physical: &structures::physical::Program,
    source: &structures::Program,
    catalog: &Catalog,
    admitted: &std::collections::BTreeSet<String>,
) -> syn::Result<(structures::physical::Program, structures::Program)> {
    select(physical, source, catalog, Some(admitted))
}

fn select(
    physical: &structures::physical::Program,
    source: &structures::Program,
    catalog: &Catalog,
    admitted: Option<&std::collections::BTreeSet<String>>,
) -> syn::Result<(structures::physical::Program, structures::Program)> {
    let mut target = source.clone();
    let analysis = structures::contract::check(physical, source)?;
    // Read obligations name the executable graph; retyping rewrites the source.
    let executable = analysis.executable(physical);
    let candidates = structures::physical::candidate_prefixes(executable, &analysis.physical);
    for (index, entry) in source.structures.entries.iter().enumerate() {
        let name = symbol_name(&entry.name);
        let mut required = Vec::new();
        let kind = match &entry.structure {
            Structure::Built { keyed, .. } => {
                if let Some(admitted) = admitted
                    && keyed.levels.len() > 1
                {
                    // Range over flat rows is not the Candidates protocol of a
                    // nested directory. Keep its admitted native representation.
                    if admitted.contains(&name) {
                        continue;
                    }
                    return Err(syn::Error::new_spanned(
                        &entry.name,
                        "PL-Select: native candidate directory is not admitted by the target catalog",
                    ));
                }
                let levels = keyed.level_names();
                for (reader, columns, _) in analysis
                    .physical
                    .keyed_reads
                    .get(&name)
                    .into_iter()
                    .flatten()
                {
                    if structures::prefix_depth(&levels, columns).is_none() {
                        continue;
                    }
                    // A separate positional key set discharges membership reads.
                    let operator = executable
                        .program
                        .definitions
                        .iter()
                        .find(|definition| symbol_name(&definition.name) == *reader)
                        .map(|definition| &definition.operator);
                    // A merge consumes ordered payload rows: an ordered key set
                    // is not ordered-admissible for a Merge build.
                    let capabilities: &[Capability] = match operator {
                        Some(Operator::Semi(..) | Operator::Anti(..)) => {
                            if analysis
                                .keysets
                                .contains_key(&(name.clone(), columns.clone()))
                            {
                                continue;
                            }
                            &[Capability::Membership]
                        }
                        // A PH-Witness probe tests candidate payloads, not a nonempty bucket.
                        Some(Operator::Probe(..))
                            if keyed.membership.is_some() && !witness_probe(&analysis, reader) =>
                        {
                            &[Capability::Membership]
                        }
                        Some(Operator::Merge(..)) => &[Capability::Ordered, Capability::Exact],
                        _ => &[Capability::Exact],
                    };
                    for capability in capabilities {
                        if !required.contains(capability) {
                            required.push(capability.clone());
                        }
                    }
                }
                for (_, columns) in analysis
                    .physical
                    .merge_reads
                    .get(&name)
                    .into_iter()
                    .flatten()
                {
                    if structures::prefix_depth(&levels, columns).is_some() {
                        for capability in [Capability::Ordered, Capability::Exact] {
                            if !required.contains(&capability) {
                                required.push(capability);
                            }
                        }
                    }
                }
                for (result, prefix) in candidates.iter().flat_map(|candidate| &candidate.sides) {
                    if *result == name && structures::prefix_depth(&levels, prefix).is_some() {
                        for capability in [Capability::Range, Capability::Membership] {
                            if !required.contains(&capability) {
                                required.push(capability);
                            }
                        }
                    }
                }
                if keyed.membership.is_some() && !required.contains(&Capability::Membership) {
                    required.push(Capability::Membership);
                }
                "index"
            }
            // Formal rule PL-Distinct: a canonical rows record is an identity
            // index whose build yields the distinct complete rows.
            Structure::Rows { .. }
                if matches!(
                    analysis.canonical.get(&name),
                    Some(structures::CanonSource::Rows(_))
                ) =>
            {
                required.push(Capability::Distinct);
                "canon"
            }
            Structure::HeadDedup { .. } => {
                required.push(Capability::Distinct);
                "canon"
            }
            Structure::Rows { .. } if admitted.is_some() => continue,
            Structure::Rows { .. } => {
                required.push(Capability::Range);
                "rows"
            }
            Structure::Selection { .. } => {
                required.push(Capability::Positions);
                "selection"
            }
            Structure::KeySet { .. } | Structure::JoinFilter { .. } => {
                required.push(Capability::Membership);
                "set"
            }
            // A canonical reference names an index typed by its own entry.
            Structure::Dedup { .. } => continue,
            Structure::Host { .. }
            | Structure::Native { .. }
            | Structure::Group { .. }
            | Structure::Read { .. }
            | Structure::Repr { .. }
            | Structure::Stage { .. }
            | Structure::Share { .. } => continue,
        };
        if kind == "canon" && target.encoded.blocks.reads.contains_key(&format!("canon:{name}")) {
            required.push(Capability::ComparatorRows);
        }
        let support_required = match &entry.structure {
            Structure::Built { keyed, .. } => {
                required_support(executable, &analysis, &name, keyed, false)
            }
            _ => Vec::new(),
        };
        // An ordinary rows buffer prefers no recorded token (catalog order).
        let recorded_provider = match &entry.structure {
            Structure::Built { keyed, .. } => Some(&keyed.provider),
            Structure::Rows { provider, .. } if kind == "canon" => Some(provider),
            Structure::HeadDedup { provider, .. }
            | Structure::Selection { provider, .. }
            | Structure::KeySet { provider, .. } => Some(provider),
            Structure::JoinFilter { filter, .. } => Some(&filter.provider),
            _ => None,
        };
        let recorded = |entry: &&CatalogEntry| {
            recorded_provider.is_some_and(|provider| entry.covers(provider))
        };
        let selected = catalog
            .providers
            .iter()
            .filter(recorded)
            .chain(catalog.providers.iter().filter(|entry| !recorded(entry)))
            .find(|candidate| {
                let facts = entry_facts(catalog, candidate);
                !candidate.levels.is_empty()
                    // Native full-key relations require their producer's schema
                    // and radix advice; a bare catalog token cannot build them.
                    && (facts.abi != Some(structures::provider::NativeAbi::RadixRelation)
                        || recorded(&candidate))
                    && if kind == "selection" {
                        recorded(&candidate)
                    } else if kind == "canon" {
                        // Packed bounds are runtime codec facts, never inferred from Rust types.
                        facts.packed_bits.is_none()
                            && required.iter().all(|capability| facts.reads(capability))
                    } else {
                        supplies_support(&facts, &support_required)
                            && required.iter().all(|capability| facts.reads(capability))
                    }
            })
            .map(|candidate| {
                // A recorded instance keeps its concrete spelling; a new
                // token is spelled by its catalog entry.
                let provider = if recorded(&candidate) {
                    recorded_provider.expect("recorded").clone()
                } else {
                    candidate.provider.clone()
                };
                let supports = match &entry.structure {
                    Structure::Built { keyed, .. } => provider_support(
                        &entry_facts(catalog, candidate),
                        keyed.membership.is_some(),
                    ),
                    _ => None,
                };
                (provider, supports)
            });
        let Some((provider, supports)) = selected else {
            if kind == "selection" {
                return Err(syn::Error::new_spanned(
                    &entry.name,
                    "PL-Select: recorded positional selection constructor is not admitted by the target catalog",
                ));
            }
            if admitted.is_some_and(|names| names.contains(&name)) {
                continue;
            }
            return Err(syn::Error::new(
                entry.name.span(),
                format!(
                    "PL-Select: structure `{name}` entry {index} ({kind}) has unmet catalog read/support obligation {required:?}/{support_required:?}"
                ),
            ));
        };
        if kind == "canon" {
            if let Structure::Rows { provider: slot, .. }
            | Structure::HeadDedup { provider: slot, .. } =
                &mut target.structures.entries[index].structure
            {
                *slot = provider;
            }
            target.structures.declare(&catalog.declarations)?;
            continue;
        }
        match cq_structure_selection::retype(
            physical,
            &target,
            retype_advice(catalog, index, entry.name.span(), &provider, supports),
        ) {
            Ok(selected) => target = selected,
            Err(_) if admitted.is_some_and(|names| names.contains(&name)) => {}
            Err(error) => {
                return Err(syn::Error::new(
                    error.span(),
                    format!("PL-Select: structure `{name}` ({kind}): {error}"),
                ));
            }
        }
    }
    let (target_physical, target) = retain_host_indexes(physical, &target, catalog, admitted)?;
    structures::check_retention_rewrite(physical, source, &target_physical, &target)?;
    Ok((target_physical, target))
}

fn retain_host_indexes(
    physical: &structures::physical::Program,
    source: &structures::Program,
    catalog: &Catalog,
    admitted: Option<&std::collections::BTreeSet<String>>,
) -> syn::Result<(structures::physical::Program, structures::Program)> {
    if admitted.is_none() {
        return retain_host_index(physical, source, catalog, None);
    }
    let mut target = source.clone();
    let mut physical = physical.clone();
    let names: std::collections::BTreeSet<_> = source
        .structures
        .entries
        .iter()
        .filter(
            |entry| matches!(&entry.structure, Structure::Host { reader, .. } if !matches!(reader, structures::ReaderRef::Scan)),
        )
        .map(|entry| symbol_name(&entry.name))
        .collect();
    for name in names {
        match retain_host_index(&physical, &target, catalog, Some(&name)) {
            Ok((selected_physical, selected)) => {
                physical = selected_physical;
                target = selected;
            }
            Err(_) if admitted.is_some_and(|names| names.contains(&name)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok((physical, target))
}

fn retain_host_index(
    physical: &structures::physical::Program,
    source: &structures::Program,
    catalog: &Catalog,
    selected: Option<&str>,
) -> syn::Result<(structures::physical::Program, structures::Program)> {
    let analysis = structures::contract::check(physical, source)?;
    let executable = analysis.executable(physical);
    let needed = structures::required_columns(executable, &analysis.physical);
    let mut target = source.clone();
    let mut target_physical = physical.clone();
    let mut retained = std::collections::BTreeSet::new();
    let mut indexes = std::collections::BTreeSet::new();
    for entry in &source.structures.entries {
        let Structure::Host { reader, keyed, .. } = &entry.structure else {
            continue;
        };
        let name = symbol_name(&entry.name);
        if selected.is_some_and(|selected| name != selected) {
            continue;
        }
        let reader_name = reader.result().map(symbol_name);
        let mut keys = keyed.level_names().concat();
        keys.sort();
        let stream = analysis
            .physical
            .keyed_reads
            .get(&name)
            .is_some_and(|reads| {
                reads.iter().any(|(read, columns, supply)| {
                    Some(read) == reader_name.as_ref()
                        && *columns == keys
                        && (*supply == structures::physical::syntax::SupplyKind::Stream
                            || executable
                                .program
                                .definitions
                                .iter()
                                .any(|definition| {
                                    symbol_name(&definition.name) == *read
                                        && matches!(
                                            &definition.operator,
                                            Operator::Semi(..) | Operator::Anti(..)
                                        )
                                }))
                })
            });
        let support_required = required_support(executable, &analysis, &name, keyed, true);
        if !stream || analysis.built_on(&name, &keys).is_some() {
            continue;
        }
        let membership = analysis.membership.contains(&(name.clone(), keys.clone()));
        let mut required = Vec::new();
        for (read, columns, _) in &analysis.physical.keyed_reads[&name] {
            if *columns != keys {
                continue;
            }
            let capability = match executable
                .program
                .definitions
                .iter()
                .find(|definition| symbol_name(&definition.name) == *read)
                .map(|definition| &definition.operator)
            {
                Some(Operator::Semi(..) | Operator::Anti(..)) => Capability::Membership,
                Some(Operator::Probe(..)) if membership && !witness_probe(&analysis, read) => Capability::Membership,
                Some(Operator::Merge(..)) => Capability::Ordered,
                _ => Capability::Range,
            };
            if !required.contains(&capability) {
                required.push(capability);
            }
            // Range and merge reads consume payload rows, not only keys.
            if (required.contains(&Capability::Range) || required.contains(&Capability::Ordered))
                && !required.contains(&Capability::Exact)
            {
                required.push(Capability::Exact);
            }
        }
        let projected = (executable.program.definitions.iter().any(|definition|
            symbol_name(&definition.name) == name
                && matches!(&definition.operator, Operator::Rename(rename) if rename.constants.is_none()))
            && !analysis.physical.scanned.contains(&name)
            && needed[&name].len() < analysis.layouts[&name].len()
            && analysis.physical.keyed_reads[&name].iter().all(|(reader, columns, supply)| {
                *columns == keys && matches!(supply, structures::physical::syntax::SupplyKind::Stream | structures::physical::syntax::SupplyKind::Const)
                    && executable.program.definitions.iter().any(|definition| {
                        symbol_name(&definition.name) == *reader
                            && matches!(&definition.operator, Operator::Semi(..) | Operator::Anti(..))
                                || symbol_name(&definition.name) == *reader
                                    && matches!(&definition.operator, Operator::Probe(_, read)
                                        if matches!(read.choice, Some(structures::physical::Choice::First(_))))
                    })
            })).then(|| needed[&name].iter().cloned().collect::<Vec<_>>());
        let native = catalog.providers.iter().find(|candidate| {
            let facts = entry_facts(catalog, candidate);
            candidate.covers(&keyed.provider)
                && supplies_support(&facts, &support_required)
                && !candidate.levels.is_empty()
                && required.iter().all(|capability| facts.reads(capability))
        });
        if selected.is_none() && native.is_some() {
            continue;
        }
        let candidate = native.or_else(|| catalog.providers.iter().find(|candidate| {
            let facts = entry_facts(catalog, candidate);
            !candidate.levels.is_empty()
                && facts.abi != Some(structures::provider::NativeAbi::RadixRelation)
                && supplies_support(&facts, &support_required)
                && required.iter().all(|capability| facts.reads(capability))
        })).ok_or_else(|| syn::Error::new(
            entry.name.span(),
            format!("PL-Select: structure `{name}` host adapter `{reader_name:?}` has unmet catalog read obligation {required:?}"),
        ))?;
        let build = &entry.name;
        if retained.insert(name.clone()) {
            target_physical =
                cq_structure_selection::build_host_reads(&target_physical, quote!(#build))
                    .map_err(|error| {
                        syn::Error::new(error.span(), format!("PL-Select: {error}"))
                    })?;
        }
        if indexes.insert((name.clone(), keys.clone())) {
            // A retained native representation keeps its original row ABI.
            let projected = if native.is_some() { None } else { projected };
            let provider = if native.is_some() {
                &keyed.provider
            } else {
                &candidate.provider
            };
            let supports = provider_support(&entry_facts(catalog, candidate), membership);
            let columns: Vec<_> = keys
                .iter()
                .map(|key| syn::Ident::new(key, entry.name.span()))
                .collect();
            let projection = projected.map(|columns| {
                let payload: Vec<_> = columns
                    .iter()
                    .map(|column| syn::Ident::new(column, entry.name.span()))
                    .collect();
                quote!(payload [#(#payload),*] constants {})
            });
            // Retention changes the provider's ownership, not its read protocol.
            let membership = membership.then(|| quote!(membership));
            target.structures.entries.push(syn::parse_quote!(
                #build = #provider [#(#columns),*] #membership #supports #projection;
            ));
        }
    }
    // Retention replaces keyed host access, not the original column scan.
    target.structures.entries.retain(|entry| {
        !retained.contains(&symbol_name(&entry.name))
            || !matches!(&entry.structure, Structure::Host { reader, .. } if !matches!(reader, structures::ReaderRef::Scan))
    });
    target.structures.declare(&catalog.declarations)?;
    structures::contract::check(&target_physical, &target)?;
    Ok((target_physical, target))
}

/// The keyed probe of a PH-Witness read enumerates candidate rows for its tests.
fn witness_probe(analysis: &structures::Analysis, reader: &str) -> bool {
    analysis.bounded_witnesses.values().any(|witness| witness.probe == reader)
}

#[cfg(test)]
mod tests {
    use super::*;
    include!("../../tests/support/mod.rs");

    #[test]
    fn catalog_patterns_preserve_concrete_native_built_and_host_providers() {
        for (mode, entry) in [
            (
                quote!(pipe),
                quote!(r host result(answer) = @native as Native<(i32,), (i32,)> [a];),
            ),
            (
                quote!(let),
                quote!(r = @native as Native<(i32,), (i32,)> [a];),
            ),
        ] {
            let (physical, source) = structure_fixture! {
                physical {
                    relation L(a:i32); relation R(a:i32,b:i32);
                    consumer canonical;
                    l = pipe rename L {a -> a};
                    r = #mode rename R {a -> a,b -> b};
                    answer = pipe probe first [a] l,r;
                    return answer as answer(a,b);
                }
                structures { providers { host_columns = HostColumns { reads [exact, range, membership], build inferred }; native = Native<_, _> { reads [exact, range, membership], build typed }; }
                    l host scan = @host_columns as HostColumns [];
                    r host scan = @native as Native<(i32,), (i32,)> [];
                    #entry
                }
            };
            let declared: structures::Providers = syn::parse_quote!(providers {
                index = Index { reads [exact, range, membership], build inferred };
                native = Native<_, _> { reads [exact, range, membership], build typed };
            });
            let mut catalog = Catalog::default();
            for declaration in declared.declarations {
                catalog.register(declaration, vec![vec!["host".into(), "device".into()]]);
            }
            let (selected_physical, selected) = select_from_catalog(&physical, &source, &catalog).unwrap();
            structures::check_rewrite(&physical, &source, &selected_physical, &selected).unwrap();
            assert_eq!(selected_physical, physical);
            assert_eq!(selected, source);
        }
    }
}
