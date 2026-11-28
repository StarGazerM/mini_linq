use crate::{Analysis, BodyItem, Program};
use cq_datalog_support::{columns, ensure, equalities, filters};
use cq_syntax::{rust, symbol_name};
use std::collections::{BTreeMap, BTreeSet};

/// Check declared representations and each recorded occurrence binding.
/// Per-layout maintenance covers even unused extra layouts.
/// Occurrence positions refer to emitted variant order; source positions and
/// delta identity are recovered only from the independently checked driver.
pub(crate) fn check(program: &Program, analysis: &Analysis) -> syn::Result<()> {
    for (layout, maintenance) in program
        .layouts
        .iter()
        .map(|layout| (layout, "admitted_rows"))
        .chain(
            program
                .delta_layouts
                .iter()
                .map(|layout| (layout, "replace_each_run")),
        )
    {
        ensure(
            layout.maintenance == maintenance,
            &layout.maintenance,
            "layout maintenance differs from its full or delta lifetime",
        )?;
        let index = analysis
            .positions
            .get(&symbol_name(&layout.relation))
            .ok_or_else(|| {
                syn::Error::new_spanned(&layout.relation, "layout relation is not declared")
            })?;
        let arity = program.incremental.strata.source.declarations[*index].arity();
        let columns: BTreeSet<_> = layout.columns.iter().copied().collect();
        ensure(
            layout.columns.len() == arity
                && columns.len() == arity
                && columns.iter().copied().eq(0..arity),
            &layout.relation,
            "layout columns must be a complete column permutation",
        )?;
        ensure(
            layout.key <= arity,
            &layout.relation,
            "layout key exceeds relation arity",
        )?;
        // A set layout has no payload: every column is part of its key.
        ensure(
            layout.protocol != crate::LayoutProtocol::Set || layout.key == arity,
            &layout.relation,
            "set layouts must be keyed by every column",
        )?;
        // Formal rule DL-LayoutProtocol: the token declares the protocol the
        // layout records; the spelling is the token's spelling of its schema.
        let declaration = &program.incremental.strata.source.declarations[*index];
        let (key, payload) = crate::layout_schema(declaration, &layout.columns, layout.key);
        let token = crate::provider::check_instance(
            &program.tokens,
            &layout.provider,
            &key,
            &payload,
            layout.hasher,
        )?;
        ensure(
            token.protocol == Some(layout.protocol),
            &layout.relation,
            "layout protocol differs from its provider token's declared protocol",
        )?;
    }
    for layout in &program.delta_layouts {
        let index = analysis.positions[&symbol_name(&layout.relation)];
        ensure(
            program.incremental.strata.source.declarations[index]
                .value
                .is_none(),
            &layout.relation,
            "delta layout must name a base IDB relation",
        )?;
    }
    let mut reads = BTreeMap::new();
    for read in &program.reads {
        ensure(
            reads.insert((read.variant, read.position), read).is_none(),
            program,
            "duplicate storage read binding",
        )?;
    }
    let mut negations = Vec::new();
    for (variant_index, variant) in program.incremental.variants.iter().enumerate() {
        let query = &program.incremental.strata.source.rules[variant.rule];
        let head = analysis.positions[&symbol_name(&query.head.relation)];
        let component = analysis.component[head].expect("checked IDB component");
        let mut bound = BTreeSet::new();
        let order = crate::incremental::variant_order(query, variant)?;
        for (position, &source_position) in order.iter().enumerate() {
            // DL-FanBack's re-read reads the changing occurrence again.
            let item = &query.body[variant.source_occurrence(source_position)];
            match item {
                BodyItem::Positive { atom } => {
                    let read = reads.remove(&(variant_index, position)).ok_or_else(|| {
                        syn::Error::new_spanned(atom, "storage omitted a read binding")
                    })?;
                    let is_delta = variant.reads_delta(source_position);
                    if read.kind == "direct" {
                        ensure(
                            is_delta
                                && read.index == analysis.positions[&symbol_name(&atom.relation)]
                                && read.columns.iter().copied().eq(0..atom.args.len()),
                            atom,
                            "direct read must scan its delta relation in declaration order",
                        )?;
                    } else {
                        ensure(
                            if is_delta {
                                read.kind == "delta"
                            } else {
                                read.kind == "full"
                            },
                            atom,
                            "read kind differs from its recorded variant occurrence",
                        )?;
                        let layouts = if is_delta {
                            &program.delta_layouts
                        } else {
                            &program.layouts
                        };
                        let layout = layouts.get(read.index).ok_or_else(|| {
                            syn::Error::new_spanned(atom, "read names an undeclared layout")
                        })?;
                        ensure(
                            layout.relation == atom.relation && read.columns == layout.columns,
                            atom,
                            "read relation or column permutation differs from its layout",
                        )?;
                        if position == 0 && variant.factor {
                            ensure(
                                is_delta && layout.key == 0
                                    && Some(&read.columns) == crate::incremental::factored_root(variant).as_ref(),
                                atom,
                                "a factored delta root reads its unkeyed J ++ P delta layout",
                            )?;
                        }
                        for &column in &layout.columns[..layout.key] {
                            let arg = &atom.args[column];
                            let available = match rust::variable(arg) {
                                Some(id) => bound.contains(&symbol_name(id)),
                                None => !matches!(rust::unparen(arg), syn::Expr::Infer(_)),
                            };
                            ensure(
                                available,
                                arg,
                                "layout key column must be bound before this occurrence or constant",
                            )?;
                        }
                    }
                    bound.extend(atom.variables().map(symbol_name));
                }
                BodyItem::Let(binding) => {
                    bound.extend(rust::bindings(&binding.pattern).iter().map(symbol_name));
                }
                BodyItem::For(binding) => {
                    bound.extend(rust::bindings(&binding.pattern).iter().map(symbol_name));
                }
                BodyItem::Negation(negative) => {
                    let atom = &negative.atom;
                    let entry = (
                        component,
                        analysis.positions[&symbol_name(&atom.relation)],
                        columns(atom),
                        filters(atom),
                        equalities(atom),
                    );
                    if !negations.contains(&entry) {
                        negations.push(entry);
                    }
                }
                _ => {}
            }
        }
    }
    ensure(
        reads.is_empty(),
        program,
        "storage read binding does not name a positive occurrence",
    )?;
    ensure(
        program.negations.len() == negations.len()
            && program.negations.iter().zip(&negations).all(
                |(recorded, (component, relation, columns, filters, equalities))| {
                    recorded.component == *component
                        && recorded.relation == *relation
                        && recorded.columns == *columns
                        && recorded.filters == *filters
                        && recorded.equalities == *equalities
                },
            ),
        program,
        "storage negative projection coverage changed",
    )?;
    // Formal rule DL-LayoutProtocol: a negation key set is a payload-free set
    // of projected keys; its token declares that protocol and its spelling is
    // the token's spelling of the recorded hasher over the inferred key row.
    let (key, payload) = crate::negative_schema();
    for negative in &program.negations {
        let token = crate::provider::check_instance(
            &program.tokens,
            &negative.provider,
            &key,
            &payload,
            negative.hasher,
        )?;
        ensure(
            token.protocol == Some(crate::LayoutProtocol::Set)
                || (program.device.is_some()
                    && token.protocol == Some(crate::LayoutProtocol::Bulk)),
            &negative.provider.token,
            "negation key set provider token must declare set protocol (or bulk for device storage)",
        )?;
    }
    Ok(())
}
