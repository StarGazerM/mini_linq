//! Choose stable storage layouts in the independently checked occurrence order.
//! A derived, returned or negated relation's canonical layout is the first
//! full layout keyed by every column (a read binding all columns); otherwise
//! the admission anti-join read adds the identity all-column-keyed layout.
//! Any other input relation names its first read layout and adds none: its
//! input is a set by the IO contract. It is an ordinary layout. Every
//! layout keyed by all columns is a payload-free hash set; the others are
//! grouped hash maps. Every negation projection records the default `hash_set`
//! Fx key-set provider; Storage rewrites may select another and fork copies it.
//! A DL-Specialize view gets its read layouts like any relation, each a
//! filtered layout (`view: Some(ViewLayout { base: None })`, DL-FilterView)
//! maintained with its base, and no canonical layout. A zero-column view gets
//! no layout at all: its occurrences are guard reads (DL-ViewGuard).
use cq_datalog_support::ensure;
use cq_lang_datalog_incremental as incremental;
use cq_lang_datalog_storage::{
    BodyItem, Hasher, Layout, Policy, Program, Provider, Providers, VIEW_OF_BASE, ViewLayout,
    provider,
};
use cq_syntax::symbol_name;
use std::collections::BTreeSet;

pub fn compile(source: &incremental::Program) -> syn::Result<Program> {
    let analysis = incremental::contract::check(source)?;
    let (layouts, delta_layouts, canonical) = choose_layouts(source, &analysis);
    let mut target = Program {
        incremental: source.clone(),
        device: None,
        // Base tokens; `hash_set` also types the recorded negation key sets.
        tokens: vec![
            provider::hash_set(),
            provider::hash_map(),
            provider::rows_vec(),
        ],
        providers: source
            .strata
            .source
            .declarations
            .iter()
            .zip(canonical)
            .map(|(declaration, canonical)| {
                let rows = rows(declaration);
                Providers {
                    canonical,
                    delta: rows.clone(),
                    next: rows,
                    delta_init: syn::parse_quote!(::std::vec::Vec::new()),
                    next_init: syn::parse_quote!(::std::vec::Vec::new()),
                }
            })
            .collect(),
        layouts,
        delta_layouts,
        reads: Vec::new(),
        negations: Vec::new(),
        policy: Policy {
            insertion: syn::parse_quote!(all_columns),
            negation_keys: syn::parse_quote!(borrowed),
        },
    };
    (target.reads, target.negations) = cq_lang_datalog_storage::read_plan(&target, &analysis)?;
    check(source, &target)?;
    Ok(target)
}
/// Formal rule CK-DL-Storage: independent data-refinement correspondence.
/// Target admission checks its embedded Incremental source; equality admits the input too.
pub fn check(source: &incremental::Program, target: &Program) -> syn::Result<()> {
    cq_lang_datalog_storage::contract::check(target)?;
    ensure(
        source == &target.incremental,
        target,
        "storage changed its incremental source",
    )
}
/// The `rows_vec` buffer of a relation's full rows.
fn rows(declaration: &cq_syntax::RelationDecl) -> Provider {
    let token = provider::rows_vec();
    let row = cq_lang_datalog_storage::row_type(declaration);
    let ty = provider::spell(&token, &row, &syn::parse_quote!(()), Hasher::None)
        .expect("rows_vec spells unhashed rows");
    Provider {
        token: token.token,
        ty,
    }
}
/// Default providers (DL-LayoutProtocol): a layout keyed by every column has no
/// payload, so it is a `hash_set`; other layouts are `hash_map`s grouping their
/// payload rows by key. Both record the default Fx hasher. A view's layout is
/// filtered and maintained with its base.
fn layout(
    declaration: &cq_syntax::RelationDecl,
    columns: Vec<usize>,
    key: usize,
    delta: bool,
    view: bool,
) -> Layout {
    let token = if key == columns.len() {
        provider::hash_set()
    } else {
        provider::hash_map()
    };
    let (key_row, payload) = cq_lang_datalog_storage::layout_schema(declaration, &columns, key);
    let ty = provider::spell(&token, &key_row, &payload, Hasher::Fx)
        .expect("base tokens spell the Fx hasher");
    Layout {
        relation: declaration.name.clone(),
        columns,
        key,
        protocol: token
            .protocol
            .expect("base layout tokens declare a protocol"),
        provider: Provider {
            token: token.token,
            ty,
        },
        hasher: Hasher::Fx,
        maintenance: if view {
            syn::Ident::new(VIEW_OF_BASE, proc_macro2::Span::call_site())
        } else if delta {
            syn::parse_quote!(replace_each_run)
        } else {
            syn::parse_quote!(admitted_rows)
        },
        view: view.then_some(ViewLayout { base: None }),
    }
}
/// Formal rule DL-Canonical: read layouts first, then one canonical member per relation.
fn choose_layouts(
    source: &incremental::Program,
    analysis: &incremental::Analysis,
) -> (Vec<Layout>, Vec<Layout>, Vec<Option<usize>>) {
    let mut layouts = Vec::new();
    let mut delta_layouts = Vec::new();
    let mut seen = BTreeSet::new();
    let mut ordered: Vec<_> = source.variants.iter().collect();
    ordered.sort_by_key(|variant| (variant.rule, variant.delta));
    for variant in ordered {
        let mut bound = BTreeSet::new();
        let order = incremental::variant_order(&source.strata.source.rules[variant.rule], variant)
            .expect("checked occurrence order");
        for (position, item) in variant.query.body.iter().enumerate() {
            let BodyItem::Positive { atom } = item else {
                continue;
            };
            let (keys, key, factored) =
                cq_lang_datalog_storage::read_columns(variant, position, atom, &bound);
            let source_position = variant.source_occurrence(order[position]);
            let is_delta = variant.reads_delta(order[position]);
            let relation = if is_delta {
                let BodyItem::Positive { atom: base } =
                    &source.strata.source.rules[variant.rule].body[source_position]
                else {
                    unreachable!("changing source position is a positive atom")
                };
                &base.relation
            } else {
                &atom.relation
            };
            // DL-ViewGuard: a zero-column view gets no layouts, only guard reads.
            if !source.strata.source.guard(relation)
                && (!is_delta || key != 0 || position != 0 || factored)
                && seen.insert((is_delta, symbol_name(relation), keys.clone(), key))
            {
                let selected = if is_delta {
                    &mut delta_layouts
                } else {
                    &mut layouts
                };
                let declaration =
                    &source.strata.source.declarations[analysis.positions[&symbol_name(relation)]];
                let view = source.strata.source.view(relation).is_some();
                let mut layout = layout(declaration, keys, key, is_delta, view);
                layout.relation = relation.clone();
                selected.push(layout);
            }
            bound.extend(atom.variables().map(symbol_name));
        }
    }
    // Admission, outputs and frozen-key scans read complete rows through an
    // all-column key: reuse a full layout already keyed by all columns, else
    // complete it in identity order. An input relation without those consumers
    // names its first read layout; one with no read gets an empty-key layout.
    // A view has none of these consumers and no canonical layout.
    let canonical = source
        .strata
        .source
        .declarations
        .iter()
        .enumerate()
        .map(|(index, declaration)| {
            if source.strata.source.view(&declaration.name).is_some() {
                return None;
            }
            let name = symbol_name(&declaration.name);
            let complete_key = analysis.component[index].is_some()
                || source.strata.source.outputs.iter().any(|output| *output == declaration.name)
                || source.variants.iter().any(|variant| {
                    variant.query.body.iter().any(|item| {
                        matches!(item, BodyItem::Negation(negative) if negative.atom.relation == declaration.name)
                    })
                });
            let arity = declaration.arity();
            Some(layouts
                .iter()
                .position(|layout| symbol_name(&layout.relation) == name && layout.key == arity)
                .or_else(|| {
                    (!complete_key)
                        .then(|| layouts.iter().position(|layout| symbol_name(&layout.relation) == name))
                        .flatten()
                })
                .unwrap_or_else(|| {
                    let key = if complete_key { arity } else { 0 };
                    layouts.push(layout(declaration, (0..arity).collect(), key, false, false));
                    layouts.len() - 1
                }))
        })
        .collect();
    (layouts, delta_layouts, canonical)
}
