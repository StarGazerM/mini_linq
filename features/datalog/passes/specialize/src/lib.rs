//! Formal rule DL-Specialize: a positive body atom `R(a₁…aₙ)` with a closed
//! constant or an atom-local repeated variable reads the derived view `R_P`,
//! defined by the explicit `view R_P = R(a₁…aₙ);`, at the atom's column
//! positions (wildcards stay columns). Identical (base, pattern) pairs share
//! one view, named `__cq_view_<R>_<n>` fresh in the source. Negated atoms,
//! heads and atoms of distinct variables and `_` are unchanged. A view is no
//! component member and has no rules: `component[R_P] = component[R]`, so an
//! `R_P` occurrence is changing exactly when the replaced R occurrence was.
//! The pass runs after `stratify` (and after invariant hoisting, if any); its
//! checker re-derives every occurrence from the unspecialized strata.
use cq_datalog_support::{Fresh, ensure};
use cq_lang_datalog_strata::{Program, contract, source};
use cq_syntax::{RelationDecl, symbol_name};
use proc_macro2::Span;
use source::BodyItem;
use source::views::{self, Slot, View};
use std::collections::{BTreeMap, BTreeSet};
use syn::{Expr, Ident};

pub fn compile(source: &Program) -> syn::Result<Program> {
    contract::check(source)?;
    ensure(
        source.source.views.is_empty(),
        source,
        "DL-Specialize runs once, on unspecialized strata",
    )?;
    let mut target = source.clone();
    let mut fresh = Fresh::new(source);
    let mut counters = BTreeMap::new();
    let mut created: Vec<(View, Vec<Slot>, &RelationDecl)> = Vec::new();
    for rule in &mut target.source.rules {
        let rule_variables = views::rule_variables(rule);
        for item in rule.body.iter_mut() {
            let BodyItem::Positive { atom } = item else {
                continue;
            };
            let slots = views::pattern(atom, &rule_variables);
            if !views::filters(&slots) {
                continue;
            }
            let base = symbol_name(&atom.relation);
            let shared = created
                .iter()
                .find(|(view, pattern, _)| symbol_name(&view.base) == base && *pattern == slots);
            let name = match shared {
                Some((view, _, _)) => view.name.clone(),
                None => {
                    let declaration = source
                        .source
                        .declarations
                        .iter()
                        .find(|declaration| symbol_name(&declaration.name) == base)
                        .expect("checked atom relation");
                    let name = fresh_view(&mut fresh, &mut counters, &base);
                    let view = View {
                        name: name.clone(),
                        base: declaration.name.clone(),
                        args: view_arguments(declaration, &slots),
                    };
                    created.push((view, slots.clone(), declaration));
                    name
                }
            };
            atom.args = views::project(&slots, &atom.args);
            atom.relation = name;
        }
    }
    for (view, slots, base) in &created {
        let mut declaration = (*base).clone();
        declaration.name = view.name.clone();
        declaration.columns = views::columns(slots)
            .into_iter()
            .map(|position| base.columns[position].clone())
            .collect();
        declaration.value = None;
        declaration.hosts.clear();
        target.source.declarations.push(declaration);
        target
            .source
            .models
            .insert(symbol_name(&view.name), syn::parse_quote!(set));
    }
    target.source.views = created.into_iter().map(|(view, _, _)| view).collect();
    check(source, &target)?;
    Ok(target)
}

/// `__cq_view_<R>_<n>`, reserved against every source token.
fn fresh_view(fresh: &mut Fresh, counters: &mut BTreeMap<String, usize>, base: &str) -> Ident {
    let next = counters.entry(base.to_owned()).or_insert(0);
    loop {
        let id = Ident::new(&format!("__cq_view_{base}_{next}"), Span::mixed_site());
        *next += 1;
        if fresh.reserve(&id) {
            return id;
        }
    }
}

/// The view's own arguments: each column is the base column's name (renamed
/// away from the constants' free names), a repeat repeats its first column,
/// and a constant keeps the atom's expression.
fn view_arguments(base: &RelationDecl, slots: &[Slot]) -> cq_syntax::CommaList<Expr> {
    let reserved: BTreeSet<String> = slots
        .iter()
        .filter_map(|slot| match slot {
            Slot::Constant(constant) => Some(cq_syntax::rust::free_variables(constant).names),
            _ => None,
        })
        .flatten()
        .collect();
    let variable = |position: usize| -> Expr {
        let column = &base.columns[position].name;
        let mut name = symbol_name(column);
        if !reserved.contains(&name) {
            return syn::parse_quote!(#column);
        }
        while reserved.contains(&name) {
            name = format!("__cq_{name}");
        }
        let id = Ident::new(&name, column.span());
        syn::parse_quote!(#id)
    };
    slots
        .iter()
        .enumerate()
        .map(|(position, slot)| match slot {
            Slot::Column => variable(position),
            Slot::Constant(constant) => constant.clone(),
            Slot::Repeat(first) => variable(*first),
        })
        .collect()
}

/// Independent DL-Specialize check: erasing the views restores the source
/// exactly, and every positive source atom is re-derived: a filtering atom
/// reads a view of its base with its pattern and exactly its column
/// arguments; any other atom is unchanged. Views are fresh, shared per
/// (base, pattern), all used, and take their base's component.
pub fn check(source: &Program, target: &Program) -> syn::Result<()> {
    contract::check(source)?;
    let analysis = contract::check(target)?;
    ensure(
        source.source.views.is_empty(),
        source,
        "DL-Specialize starts from unspecialized strata",
    )?;
    ensure(
        cq_lang_datalog_strata::views::erase(target)? == *source,
        target,
        "DL-Specialize changed the program beyond its views and their reads",
    )?;
    let mut fresh = Fresh::new(source);
    let mut patterns = Vec::new();
    for view in &target.source.views {
        ensure(
            fresh.reserve(&view.name),
            &view.name,
            "view name is not fresh in the source",
        )?;
        let pattern = (symbol_name(&view.base), view.slots());
        ensure(
            !patterns.contains(&pattern),
            &view.name,
            "identical view patterns must share one view",
        )?;
        patterns.push(pattern);
        let component = |id: &Ident| analysis.component[analysis.positions[&symbol_name(id)]];
        ensure(
            component(&view.name) == component(&view.base),
            &view.name,
            "a view takes its base's component",
        )?;
    }
    let mut used = BTreeSet::new();
    for (before, after) in source.source.rules.iter().zip(&target.source.rules) {
        let rule_variables = views::rule_variables(before);
        for (original, item) in before.body.iter().zip(after.body.iter()) {
            let BodyItem::Positive { atom } = original else {
                continue;
            };
            let BodyItem::Positive { atom: read } = item else {
                return Err(syn::Error::new_spanned(item, "DL-Specialize changed a positive atom's kind"));
            };
            let slots = views::pattern(atom, &rule_variables);
            match target.source.view(&read.relation) {
                None => ensure(
                    !views::filters(&slots),
                    read,
                    "DL-Specialize left a filtering atom unspecialized",
                )?,
                Some(view) => {
                    ensure(
                        views::filters(&slots)
                            && symbol_name(&view.base) == symbol_name(&atom.relation)
                            && view.slots() == slots,
                        read,
                        "view read does not match its atom's base and pattern",
                    )?;
                    ensure(
                        read.args == views::project(&slots, &atom.args),
                        read,
                        "view read must pass exactly the atom's column arguments",
                    )?;
                    used.insert(symbol_name(&view.name));
                }
            }
        }
    }
    ensure(
        used.len() == target.source.views.len(),
        target,
        "every view must replace an atom",
    )
}
