//! Independent set realization of recorded Round bindings and CQ holes.
//!
//! Layouts are flat sets in their recorded column order, not production maps.
//! Provider representation, pull/push plumbing, timing, and observers are not
//! denotational operations. We retain the recorded scans, CQ Rust expressions,
//! seed/step schedules, admission, publication transactions, and termination.
use cq_datalog_support::Fresh;
use cq_lang_datalog_round::{self as round, InputSource, Layout, Program, RuleHole, Stratum};
use cq_syntax::symbol_name;
use proc_macro2::TokenStream;
use quote::quote;
use std::collections::BTreeMap;

pub fn emit(program: &Program) -> syn::Result<TokenStream> {
    round::contract::check(program)?;
    let context = &program.context;
    let mut fresh = Fresh::new(program);
    let mut bindings = Vec::new();
    // DL-ViewGuard: a zero-column view has no layout; the reference keeps its
    // full state as the set of its rows (`{()}` or empty), extended with every
    // selected projection, and tests guards against these sets.
    let guards: BTreeMap<usize, syn::Ident> = (0..context.relations.len())
        .filter(|&view| {
            context.view(view).is_some() && context.relations[view].declaration.arity() == 0
        })
        .map(|view| (view, fresh.id("round_view_full")))
        .collect();
    for full in guards.values() {
        bindings.push(quote!(let mut #full = ::std::collections::HashSet::<()>::new();));
    }
    for relation in &context.relations {
        if let Some(delta) = &relation.delta_host {
            let types = relation.declaration.columns.iter().map(|c| &c.ty);
            bindings.push(
                quote!(let mut #delta = ::std::collections::HashSet::<(#(#types,)*)>::new();),
            );
        }
    }
    for layout in context.layouts.iter().chain(&context.delta_layouts) {
        let relation = &context.relations[layout.relation];
        let host = &layout.host;
        let types = layout
            .columns
            .iter()
            .map(|&i| &relation.declaration.columns[i].ty);
        bindings.push(quote!(let mut #host = ::std::collections::HashSet::<(#(#types,)*)>::new();));
    }
    // An EDB's input set extends every full layout of that relation.
    for (index, relation) in context.relations.iter().enumerate() {
        let Some(value) = &relation.declaration.value else {
            continue;
        };
        let types = relation.declaration.columns.iter().map(|c| &c.ty);
        let tuple = quote!((#(#types,)*));
        let expression = &value.expression;
        let row = fresh.id("round_input");
        let input = fresh.id("round_input_rows");
        bindings.push(quote!(
            let #input = ::std::iter::IntoIterator::into_iter(#expression)
                .map(|#row| ::std::borrow::Borrow::<#tuple>::borrow(&#row).clone())
                .collect::<::std::collections::HashSet<#tuple>>();
        ));
        for layout in context
            .layouts
            .iter()
            .filter(|layout| layout.relation == index)
        {
            bindings.push(extend_layout(layout, &input, &mut fresh));
        }
        // DL-FilterView: each view of the input holds its matching projection.
        for view in context.views_of(index) {
            let rows = fresh.id("round_view_rows");
            let selected = view_rows(context, view, &input, &mut fresh);
            bindings.push(quote!(let #rows = #selected;));
            for layout in context.layouts.iter().filter(|layout| layout.relation == view) {
                bindings.push(extend_layout(layout, &rows, &mut fresh));
            }
            if let Some(full) = guards.get(&view) {
                bindings.push(quote!(#full.extend(#rows.iter().cloned());));
            }
        }
    }
    let mut components = Vec::new();
    for stratum in &context.strata {
        let mut keys = Vec::new();
        for key in &stratum.keys {
            let name = &key.name;
            let evaluation = hole(program, key.hole, &mut fresh)?;
            keys.push(quote!(let #name = &#evaluation;));
        }
        let seeds = schedule(program, stratum, &stratum.seeds, &guards, &mut fresh)?;
        let steps = schedule(program, stratum, &stratum.steps, &guards, &mut fresh)?;
        let deltas = stratum
            .termination
            .iter()
            .map(|&index| {
                context.relations[index]
                    .delta_host
                    .as_ref()
                    .expect("checked delta binding")
            })
            .collect::<Vec<_>>();
        let termination = match stratum.termination_test.to_string().as_str() {
            "sum_delta_lengths" => quote!((0usize #(+ #deltas.len())*) != 0),
            "any_delta" => quote!(false #(|| !#deltas.is_empty())*),
            _ => unreachable!("checked termination test"),
        };
        // The two admitted loop spellings have identical seed/step control flow.
        // Component scope keeps borrowed key rows alive without cloning keys.
        let seed = fresh.id("round_seed");
        components.push(quote!({
            #(#keys)*
            ::cq_datalog_testkit::eval_round(|#seed| {
                if #seed { #seeds } else { #steps }
                #termination
            });
        }));
    }
    let outputs = context
        .outputs
        .iter()
        .map(|output| {
            let relation = &context.relations[output.relation];
            let canonical = &context.layouts[relation.providers.canonical_layout()];
            let host = &canonical.host;
            let row = fresh.id("round_output_row");
            let columns = (0..relation.declaration.arity()).map(|column| {
                let position = canonical
                    .columns
                    .iter()
                    .position(|&c| c == column)
                    .expect("checked canonical permutation");
                let position = syn::Index::from(position);
                quote!(#row.#position)
            });
            match output.conversion.to_string().as_str() {
                // The reference owns its canonical layout set. Both recorded
                // conversions return its rows in declaration order.
                "borrowed_cloned_into_iter" | "owned_into_iter" => quote!(#host
                    .into_iter()
                    .map(|#row| (#(#columns,)*))
                    .collect::<::std::collections::HashSet<_>>()),
                _ => unreachable!("checked output conversion"),
            }
        })
        .collect::<Vec<_>>();
    let result = if outputs.len() == 1 {
        outputs[0].clone()
    } else {
        quote!((#(#outputs,)*))
    };
    Ok(quote!({ #(#bindings)* #(#components)* #result }))
}

/// Read the CQ declarations' actual host expressions, not Source rules or the
/// Incremental variant behind this hole. In particular, scan and execution
/// bindings remain visible in the generated native query.
fn hole(program: &Program, index: usize, fresh: &mut Fresh) -> syn::Result<TokenStream> {
    let cq = &program.holes[index].cq;
    let inputs = cq.inputs().collect::<Vec<_>>();
    let positions: BTreeMap<_, _> = inputs
        .iter()
        .enumerate()
        .map(|(i, declaration)| (symbol_name(&declaration.name), i))
        .collect();
    let values = inputs.iter().map(|declaration| {
        let expression = &declaration
            .value
            .as_ref()
            .expect("checked hole input")
            .expression;
        quote!(&(#expression))
    });
    let output = cq.output().expect("checked hole output");
    let key_hole = program
        .context
        .strata
        .iter()
        .any(|stratum| stratum.keys.iter().any(|key| key.hole == index));
    let borrowed = output
        .columns
        .iter()
        .map(|column| key_hole && matches!(&column.ty, syn::Type::Reference(_)))
        .collect::<Vec<_>>();
    // CPU key rows store column references, while their CQ input schemas describe
    // the referents. Keep the reference evaluator's comparisons at logical depth.
    let borrowed_negative_inputs = program
        .context
        .strata
        .iter()
        .flat_map(|stratum| &stratum.keys)
        .filter(|key| !key.columns.is_empty())
        .map(|key| symbol_name(&key.name))
        .collect::<Vec<_>>();
    let types = output.columns.iter().map(|column| &column.ty);
    let state = fresh.id("round_hole_inputs");
    let candidates = fresh.id("round_hole_rows");
    let domains = crate::reference::domains(inputs.iter().copied());
    let evaluation = crate::reference::emit_query(
        &cq.query,
        &state,
        &positions,
        &domains,
        &candidates,
        &borrowed,
        &borrowed_negative_inputs,
        fresh,
    )?;
    Ok(quote!({
        let #state = (#(#values,)*);
        let mut #candidates = ::std::collections::HashSet::<(#(#types,)*)>::new();
        #evaluation
        #candidates
    }))
}

fn schedule(
    program: &Program,
    stratum: &Stratum,
    rules: &[RuleHole],
    guards: &BTreeMap<usize, syn::Ident>,
    fresh: &mut Fresh,
) -> syn::Result<TokenStream> {
    let context = &program.context;
    let allocate = stratum
        .members
        .iter()
        .map(|&index| {
            let relation = &context.relations[index];
            let next = &relation.next;
            let types = relation.declaration.columns.iter().map(|column| &column.ty);
            let next_canonical = &relation.next_canonical;
            let canonical = context.layouts[relation.providers.canonical_layout()]
                .columns
                .iter()
                .map(|&column| &relation.declaration.columns[column].ty);
            let views = context.views_of(index).into_iter().map(|view| {
                let view = &context.relations[view];
                let next = &view.next;
                let types = view.declaration.columns.iter().map(|column| &column.ty);
                quote!(let mut #next = ::std::collections::HashSet::<(#(#types,)*)>::new();)
            });
            quote!(
                let mut #next = ::std::collections::HashSet::<(#(#types,)*)>::new();
                let mut #next_canonical = ::std::collections::HashSet::<(#(#canonical,)*)>::new();
                #(#views)*
            )
        })
        .collect::<Vec<_>>();
    let mut evaluate = Vec::new();
    let mut admit = Vec::new();
    for rule in rules {
        let rows = fresh.id("round_candidates");
        let query = hole(program, rule.hole, fresh)?;
        let mut scan_bindings = Vec::new();
        if let Some(scan) = &rule.scan {
            let host = match scan.source {
                InputSource::Delta(index) => context.relations[index]
                    .delta_host
                    .as_ref()
                    .expect("checked scan delta"),
                InputSource::Layout(index) => &context.layouts[index].host,
                InputSource::DeltaLayout(index) => &context.delta_layouts[index].host,
            };
            let binding = &scan.binding;
            scan_bindings.push(quote!(let #binding = &#host;));
            // Certified execution may rename this one immutable whole-input
            // scan. Sequential reference evaluation binds the exact same set.
            for execution in program
                .execution
                .iter()
                .filter(|entry| entry.hole == rule.hole)
            {
                let binding = &execution.binding;
                scan_bindings.push(quote!(let #binding = &#host;));
            }
        }
        // DL-ViewGuard: a guarded hole yields no candidates unless every guard
        // holds: the view's delta set at the delta position, else its full set.
        let tests = rule.guards.iter().map(|guard| {
            if guard.delta {
                let delta = context.relations[guard.relation]
                    .delta_host
                    .as_ref()
                    .expect("checked view delta");
                quote!(!#delta.is_empty())
            } else {
                let full = &guards[&guard.relation];
                quote!(!#full.is_empty())
            }
        });
        evaluate.push(if rule.guards.is_empty() {
            quote!(let #rows = { #(#scan_bindings)* #query };)
        } else {
            quote!(let #rows = if #(#tests)&&* {
                #(#scan_bindings)* #query
            } else {
                ::std::collections::HashSet::new()
            };)
        });
        let relation = &context.relations[rule.head];
        let next = &relation.next;
        let next_canonical = &relation.next_canonical;
        let canonical = &context.layouts[relation.providers.canonical_layout()];
        let committed = &canonical.host;
        let row = fresh.id("round_candidate");
        let key = canonical.columns.iter().map(|&index| {
            let index = syn::Index::from(index);
            quote!(#row.#index.clone())
        });
        // Anti-join with the committed canonical layout, then first insertion
        // into the round's new version of that layout.
        admit.push(quote!(for #row in #rows {
            let key = (#(#key,)*);
            if !#committed.contains(&key) && #next_canonical.insert(key) { #next.insert(#row); }
        }));
    }
    let mut publish = Vec::new();
    for transaction in &stratum.publication {
        let relation = &context.relations[transaction.relation];
        let next = &relation.next;
        let mut fed = false;
        for operation in &transaction.operations {
            let maintained = &context.relations[operation.view.unwrap_or(transaction.relation)];
            let delta = maintained
                .delta_host
                .as_ref()
                .expect("checked publication delta");
            match operation.kind.to_string().as_str() {
                "full_layouts" => {
                    for &index in &operation.layouts {
                        publish.push(extend_layout(&context.layouts[index], next, fresh));
                    }
                    // DL-FilterView: views select from the admitted rows once.
                    if !std::mem::replace(&mut fed, true) {
                        for view in context.views_of(transaction.relation) {
                            let view_next = &context.relations[view].next;
                            let selected = view_rows(context, view, next, fresh);
                            publish.push(quote!(#view_next = #selected;));
                            if let Some(full) = guards.get(&view) {
                                publish.push(quote!(#full.extend(#view_next.iter().cloned());));
                            }
                        }
                    }
                }
                "view_layouts" => {
                    for &index in &operation.layouts {
                        let layout = &context.layouts[index];
                        publish.push(extend_layout(layout, &maintained.next, fresh));
                    }
                }
                "delta_swap" | "view_swap" => {
                    let next = &maintained.next;
                    publish.push(quote!(#delta = #next;));
                }
                "delta_rebuild" | "view_rebuild" => {
                    for &index in &operation.layouts {
                        let layout = &context.delta_layouts[index];
                        let host = &layout.host;
                        let extend = extend_layout(layout, delta, fresh);
                        publish.push(quote!(#host.clear(); #extend));
                    }
                }
                _ => unreachable!("checked publication operation"),
            }
        }
    }
    let phases = stratum
        .phases
        .iter()
        .map(|phase| match phase.to_string().as_str() {
            "evaluate" => quote!(#(#evaluate)*),
            "admit" => quote!(#(#admit)*),
            "publish" => quote!(#(#publish)*),
            _ => unreachable!("checked round phase"),
        });
    Ok(quote!(#(#allocate)* #(#phases)*))
}

fn extend_layout(layout: &Layout, input: &syn::Ident, fresh: &mut Fresh) -> TokenStream {
    let host = &layout.host;
    let row = fresh.id("round_layout_row");
    let columns = layout.columns.iter().map(|&index| {
        let index = syn::Index::from(index);
        quote!(#row.#index.clone())
    });
    quote!(#host.extend(#input.iter().map(|#row| (#(#columns,)*)));)
}

/// σ_P then the injective projection of the rows of `input` for view
/// relation `view` (DL-FilterView), as a set of view rows. Constants of
/// code-domain columns are compared through the column's domain (A-Domain).
fn view_rows(
    context: &round::RoundContext,
    view: usize,
    input: &syn::Ident,
    fresh: &mut Fresh,
) -> TokenStream {
    let (definition, base) = context.view(view).expect("checked view relation");
    let columns = &context.relations[base].declaration.columns;
    let row = fresh.id("round_view_row");
    let constants = definition.constants().into_iter().map(|(position, constant)| {
        let domain = columns[position].domain.as_ref().map(|domain| &domain.expression);
        let value = crate::reference::translate("exact", domain, quote!(#constant));
        let position = syn::Index::from(position);
        quote!(#row.#position == (#value))
    });
    let repeats = definition.repeats().into_iter().map(|(second, first)| {
        let (second, first) = (syn::Index::from(second), syn::Index::from(first));
        quote!(#row.#second == #row.#first)
    });
    let tests: Vec<_> = constants.chain(repeats).collect();
    let projection = definition.columns().into_iter().map(|position| {
        let position = syn::Index::from(position);
        quote!(#row.#position.clone())
    });
    let types = context.relations[view]
        .declaration
        .columns
        .iter()
        .map(|column| &column.ty);
    quote!(#input
        .iter()
        .filter(|#row| #((#tests))&&*)
        .map(|#row| (#(#projection,)*))
        .collect::<::std::collections::HashSet<(#(#types,)*)>>())
}
