//! GPU planning advice around the generic Sequence planner.
//!
//! The planner (`cq_sequence_plan::decompose`) is target-neutral. This target
//! adds two choices from recorded evidence:
//!
//! - GR-RetainPrefix / GR-SegmentFanout, advice recorded before planning. A
//!   dispatch whose stream root fills less than one root tile runs its whole
//!   fan-out in one block: H05's authored order starts from the one-row ASIA
//!   region. The authored recipe R instead stores the joined Customer prefix,
//!   distributes the remaining expansions over it and publishes offsets before
//!   each fan-out (`tile 1024 items 4 store`). The advice retains (stores) the
//!   first expansion whose BE-PrefixEstimate reaches the machine's
//!   `retain_prefix_rows`, provided another expansion follows it, then
//!   segments every later expansion whose lookup does not cover a recorded key
//!   of its provider (a fan-out; keyed lookups match at most one row and stay
//!   inline). Join order is unchanged; both are the checked `store_level` and
//!   `segment` rewrites. The planner honors recorded advice (PL-Precedence).
//! - GR-RootTile, the machine's root partition advice (PL-RootParts). A
//!   dispatch's grid is its root-tile count. A root estimated to span more
//!   than one but fewer than `root_tiles` full tiles would otherwise launch
//!   only a few blocks (a literal-restricted Part root of 1,451 rows becomes
//!   six 256-row tiles); it is cut into about `root_tiles` tiles. A root that
//!   fits one tile keeps the width, so GPU-DistributeExpansion can slice its
//!   children across blocks; a large root keeps full tiles.
use std::collections::BTreeSet;

use cq_lang_sequence::contract::Checker;
use cq_lang_sequence::structures::{self, physical};
use cq_lang_sequence::{Analysis, Catalog, LevelNode, Machine, Program, Term};
use cq_syntax::symbol_name;
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::parse::{Parse, ParseStream};
use syn::{Ident, LitInt, Token, parenthesized};

/// One step of a GPU-planned trace: a generic planner step, or a checked
/// retention (GR-RetainPrefix).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Advice {
    Plan(cq_sequence_plan::Advice),
    /// Store an expansion whose evidence bound is `rows`.
    Retain {
        name: Ident,
        rows: u128,
        tile: usize,
        minimum: usize,
    },
}

impl Parse for Advice {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if !input.fork().parse::<Ident>().is_ok_and(|kind| kind == "retain") {
            return input.parse().map(Self::Plan);
        }
        input.parse::<Ident>()?;
        let arguments;
        parenthesized!(arguments in input);
        let name = arguments.parse()?;
        arguments.parse::<Token![,]>()?;
        let rows = arguments.parse::<LitInt>()?.base10_parse()?;
        arguments.parse::<Token![,]>()?;
        let tile = arguments.parse::<LitInt>()?.base10_parse()?;
        arguments.parse::<Token![,]>()?;
        let minimum = arguments.parse::<LitInt>()?.base10_parse()?;
        if !arguments.is_empty() {
            return Err(arguments.error("unexpected retain argument"));
        }
        Ok(Self::Retain { name, rows, tile, minimum })
    }
}

impl ToTokens for Advice {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        match self {
            Self::Plan(advice) => advice.to_tokens(tokens),
            Self::Retain { name, rows, tile, minimum } => {
                let rows = LitInt::new(&rows.to_string(), name.span());
                let tile = LitInt::new(&tile.to_string(), name.span());
                let minimum = LitInt::new(&minimum.to_string(), name.span());
                tokens.extend(quote!(retain(#name, #rows, #tile, #minimum)));
            }
        }
    }
}

impl From<cq_sequence_plan::Advice> for Advice {
    fn from(advice: cq_sequence_plan::Advice) -> Self {
        Self::Plan(advice)
    }
}

impl Advice {
    /// Replay a checked rewrite; this never bypasses its construction checker.
    pub fn apply(
        &self,
        physical: &physical::Program,
        structures: &structures::Program,
        source: &Program,
    ) -> syn::Result<(physical::Program, structures::Program, Program)> {
        self.apply_in(&mut Default::default(), physical, structures, source)
    }

    fn apply_in(
        &self,
        checker: &mut Checker,
        physical: &physical::Program,
        structures: &structures::Program,
        source: &Program,
    ) -> syn::Result<(physical::Program, structures::Program, Program)> {
        match self {
            Self::Plan(advice) => advice.apply_in(checker, physical, structures, source),
            Self::Retain { name, rows, tile, minimum } => {
                retain(checker, physical, structures, source, name, *rows, *tile, *minimum)
                    .map(|program| (physical.clone(), structures.clone(), program))
                    .map_err(|errors| {
                        let mut annotated: Option<syn::Error> = None;
                        for error in errors {
                            let error = syn::Error::new(error.span(), format!("P-Decompose {}: {error}", quote!(#self)));
                            match &mut annotated {
                                Some(previous) => previous.combine(error),
                                None => annotated = Some(error),
                            }
                        }
                        annotated.expect("syn::Error contains at least one diagnostic")
                    })
            }
        }
    }
}

/// A GPU-planned stack with its replayable trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub physical: physical::Program,
    pub structures: structures::Program,
    pub program: Program,
    pub trace: Vec<Advice>,
}

impl From<cq_sequence_plan::Planned> for Planned {
    fn from(planned: cq_sequence_plan::Planned) -> Self {
        Self {
            physical: planned.physical,
            structures: planned.structures,
            program: planned.program,
            trace: planned.trace.into_iter().map(Advice::Plan).collect(),
        }
    }
}

/// Record retention advice, then decompose with the generic planner.
pub fn decompose(
    physical: &physical::Program,
    structures: &structures::Program,
    program: &Program,
    machine: &Machine,
    catalog: &Catalog,
) -> syn::Result<Planned> {
    let mut checker = Checker::default();
    let analysis = checker.check_shared(physical, structures, program)?;
    let mut prepared = Planned {
        physical: physical.clone(),
        structures: structures.clone(),
        program: program.clone(),
        trace: Vec::new(),
    };
    for advice in advise(program, &analysis, machine, &crate::launch_machine()) {
        (prepared.physical, prepared.structures, prepared.program) =
            advice.apply_in(&mut checker, &prepared.physical, &prepared.structures, &prepared.program)?;
        prepared.trace.push(advice);
    }
    let facts = checker.check_shared(&prepared.physical, &prepared.structures, &prepared.program)?;
    for advice in witness_cuts(&prepared, &facts)? {
        (prepared.physical, prepared.structures, prepared.program) =
            advice.apply_in(&mut checker, &prepared.physical, &prepared.structures, &prepared.program)?;
        prepared.trace.push(advice);
    }
    let planned = cq_sequence_plan::decompose(&prepared.physical, &prepared.structures, &prepared.program, machine, catalog)?;
    prepared.trace.extend(planned.trace.into_iter().map(Advice::Plan));
    Ok(Planned { physical: planned.physical, structures: planned.structures, program: planned.program, trace: prepared.trace })
}

/// Only the GPU election needs an addressable parent. Leave witnesses with
/// checked short extents to the generic serial scheduling pass.
fn witness_cuts(prepared: &Planned, facts: &Analysis) -> syn::Result<Vec<Advice>> {
    use cq_lang_sequence::WitnessSchedule;
    let mut missing = facts.witness_schedules.iter()
        .filter(|(_, schedule)| matches!(schedule, WitnessSchedule::Cooperative { parents: None }))
        .peekable();
    if missing.peek().is_none() { return Ok(Vec::new()); }
    let witnesses = structures::contract::check(&prepared.physical, &prepared.structures)?.bounded_witnesses;
    let mut names: BTreeSet<_> = prepared.program.sequence.definitions.iter().map(|d| symbol_name(&d.name)).collect();
    let mut advice = Vec::new();
    for (name, _) in missing {
        if cq_sequence_plan::serial_witness_window(&witnesses[name], &facts.prefix_bounds).is_some() { continue; }
        let span = prepared.program.sequence.definitions[0].name.span();
        let mut producer = format!("__sequence_witness_{name}");
        while !names.insert(producer.clone()) { producer.push('_'); }
        advice.push(cq_sequence_plan::Advice::WitnessCut {
            name: Ident::new(name, span), producer: Ident::new(&producer, span),
        }.into());
    }
    Ok(advice)
}

fn width(level: &LevelNode) -> Option<usize> {
    level.width.or_else(|| level.children.iter().find_map(width))
}

/// The stream root reached from `term`, recording named expansions root first.
fn stream(program: &Program, term: &Term, path: &mut Vec<Ident>) -> Option<String> {
    match term {
        Term::Rows(name) => Some(symbol_name(name)),
        Term::Ref(name) => {
            let definition = program.sequence.definitions.iter().find(|definition| definition.name == *name)?;
            match &definition.term {
                Term::Store { .. } | Term::Rows(_) => Some(symbol_name(name)),
                inner => {
                    let root = stream(program, inner, path)?;
                    if expansion(inner) {
                        path.push(name.clone());
                    }
                    Some(root)
                }
            }
        }
        Term::Map(_, inner)
        | Term::Flatten(inner)
        | Term::Compact(_, inner)
        | Term::Canon(inner)
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Tile { inner, .. }
        | Term::Lookup { inner, .. } => stream(program, inner, path),
        Term::Store { .. } | Term::PartitionK { .. } | Term::Choose(_) | Term::Union(_) => None,
    }
}

fn expansion(term: &Term) -> bool {
    matches!(term, Term::Flatten(inner) if matches!(inner.as_ref(), Term::Lookup { .. }))
}

/// Formal rule GR-RetainPrefix: When a GPU dispatch streams a root whose BE-PrefixEstimate is below one root tile, retain the first expansion whose estimate reaches the machine's retain_prefix_rows if another expansion follows it; stop searching at the first unknown estimate.
/// Formal rule GR-SegmentFanout: After a retained prefix, segment every expansion whose lookup covers no recorded key of its provider, at the machine's distributing width times its items.
fn advise(program: &Program, analysis: &Analysis, machine: &Machine, launch: &cq_lang_gpu::Machine) -> Vec<Advice> {
    let Some(tile) = width(&machine.root) else {
        return Vec::new();
    };
    let bounds = &analysis.prefix_bounds;
    let rows = |name: &str| bounds.get(name).and_then(|bound| bound.estimate);
    let fan_out = |name: &Ident| {
        let Some(definition) = program.sequence.definitions.iter().find(|definition| definition.name == *name) else {
            return false;
        };
        let Term::Flatten(inner) = &definition.term else {
            return false;
        };
        let Term::Lookup { provider, keys, .. } = inner.as_ref() else {
            return false;
        };
        let keys: BTreeSet<_> = keys.iter().map(symbol_name).collect();
        !bounds
            .get(&symbol_name(provider))
            .is_some_and(|bound| bound.keys.iter().any(|key| key.is_subset(&keys)))
    };
    let mut chosen = BTreeSet::new();
    let mut advice = Vec::new();
    // Later expansions see longer chains; the longest decides each prefix.
    for definition in program.sequence.definitions.iter().rev() {
        if !expansion(&definition.term) {
            continue;
        }
        let mut path = Vec::new();
        let Some(root) = stream(program, &Term::Ref(definition.name.clone()), &mut path) else {
            continue;
        };
        if rows(&root).is_none_or(|rows| rows >= tile as u128) {
            continue;
        }
        for (index, name) in path.iter().enumerate() {
            let Some(bound) = rows(&symbol_name(name)) else {
                break;
            };
            if bound >= launch.retain_prefix_rows as u128 {
                if index + 1 < path.len() && chosen.insert(symbol_name(name)) {
                    advice.push(Advice::Retain {
                        name: name.clone(),
                        rows: bound,
                        tile,
                        minimum: launch.retain_prefix_rows,
                    });
                    // The store consuming the rest of the chain is distributed
                    // over the retained prefix, one root tile per part.
                    let last = path.last().expect("nonempty chain");
                    if let Some(consumer) = program.sequence.definitions.iter().find(|store| {
                        let Term::Store { inner, .. } = &store.term else {
                            return false;
                        };
                        let mut consumed = Vec::new();
                        stream(program, inner, &mut consumed).is_some() && consumed.contains(last)
                    }) {
                        advice.push(Advice::Plan(cq_sequence_plan::Advice::Partition {
                            name: consumer.name.clone(),
                            n: tile,
                            items: None,
                        }));
                    }
                    for later in &path[index + 1..] {
                        if fan_out(later) && chosen.insert(symbol_name(later)) {
                            advice.push(Advice::Plan(cq_sequence_plan::Advice::Segment {
                                name: later.clone(),
                                n: tile * machine.items,
                                items: (machine.items > 1).then_some(machine.items),
                            }));
                        }
                    }
                }
                break;
            }
        }
    }
    advice
}

/// Check a recorded retention against the recorded evidence, then store it.
#[allow(clippy::too_many_arguments)]
fn retain(
    checker: &mut Checker,
    physical: &physical::Program,
    structures: &structures::Program,
    source: &Program,
    name: &Ident,
    rows: u128,
    tile: usize,
    minimum: usize,
) -> syn::Result<Program> {
    let analysis = checker.check_shared(physical, structures, source)?;
    let bound = analysis.prefix_bounds.get(&symbol_name(name)).and_then(|bound| bound.estimate);
    if bound != Some(rows) {
        return Err(syn::Error::new_spanned(
            name,
            format!("GR-RetainPrefix: recorded estimate {rows} differs from the evidence estimate {bound:?}"),
        ));
    }
    // Check the recorded candidate's premises, not the producer's chosen advice.
    // Policy parameters are explicit in the trace, like tile/segment widths.
    let valid = tile > 0
        && minimum > 0
        && rows >= minimum as u128
        && source.sequence.definitions.iter().any(|definition| {
            if !expansion(&definition.term) {
                return false;
            }
            let mut path = Vec::new();
            let Some(root) = stream(source, &Term::Ref(definition.name.clone()), &mut path) else {
                return false;
            };
            if !analysis
                .prefix_bounds
                .get(&root)
                .and_then(|bound| bound.estimate)
                .is_some_and(|rows| rows < tile as u128)
            {
                return false;
            }
            let Some(index) = path.iter().position(|candidate| candidate == name) else {
                return false;
            };
            index + 1 < path.len()
                && path[..index].iter().all(|earlier| {
                    analysis
                        .prefix_bounds
                        .get(&symbol_name(earlier))
                        .and_then(|bound| bound.estimate)
                        .is_some_and(|rows| rows < minimum as u128)
                })
        });
    if !valid {
        return Err(syn::Error::new_spanned(
            name,
            "GR-RetainPrefix: recorded prefix violates root, threshold, first-bound or following-expansion premises",
        ));
    }
    cq_sequence_plan::rewrites::store_level_in(checker, physical, structures, source, quote!(#name))
}

/// Formal rule GR-RootTile: A GPU store dispatch whose root estimate lies strictly between its width and width times the machine's root_tiles partitions its root into ceil(estimate / root_tiles) rows per tile; other dispatches keep the width.
pub(crate) fn root_tile(program: &Program, analysis: &Analysis, store: &Ident, width: usize) -> usize {
    tile(program, analysis, store, width, crate::launch_machine().root_tiles)
}

fn tile(program: &Program, analysis: &Analysis, store: &Ident, width: usize, root_tiles: usize) -> usize {
    let Some(definition) = program.sequence.definitions.iter().find(|definition| definition.name == *store) else {
        return width;
    };
    let Term::Store { inner, .. } = &definition.term else {
        return width;
    };
    let Some(root) = stream(program, inner, &mut Vec::new()) else {
        return width;
    };
    let result = analysis.results.get(&root).cloned().unwrap_or(root);
    let Some(estimate) = analysis.prefix_bounds.get(&result).and_then(|bound| bound.estimate) else {
        return width;
    };
    let full = (width as u128).saturating_mul(root_tiles as u128);
    if root_tiles == 0 || estimate <= width as u128 || estimate >= full {
        return width;
    }
    estimate.div_ceil(root_tiles as u128) as usize
}

/// GR-RootTile for a target that authors its own widths: the planner's
/// estimate decides the tile of each authored partition.
pub fn authored_tile(
    physical: &physical::Program,
    structures: &structures::Program,
    program: &Program,
    store: &Ident,
    width: usize,
) -> syn::Result<usize> {
    let analysis = Checker::default().check_shared(physical, structures, program)?;
    Ok(root_tile(program, &analysis, store, width))
}

#[cfg(test)]
mod tests {
    include!("../../tests/support/stack.rs");
    use super::*;

    fn program() -> (physical::Program, structures::Program, Program) {
        let stack: Stack = syn::parse_quote! {
            physical {
                relation R(a:i32); relation S(a:i32,b:i32); relation T(b:i32,c:i32);
                r = pipe rename R {a -> a};
                s = let rename S {a -> a,b -> b};
                t = let rename T {b -> b,c -> c};
                joined = pipe probe first [a] r,s;
                last = pipe probe first [b] joined,t;
                answer = let canon project last keep {a,b,c};
                return answer as answer(a,b,c);
            }
            structures {
                providers {
                    reader = Reader { reads [exact, range, membership], build inferred };
                    index = Index { reads [exact, range, membership], build inferred };
                    sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared };
                }
                r host scan = @reader as Reader [];
                s host scan = @reader as Reader [];
                t host scan = @reader as Reader [];
                s = @index as Index [a]; t = @index as Index [b];
                answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
            }
            sequence {
                r = rows r; s = store rows s; t = store rows t;
                joined = flatten lookup s [a] r;
                last = flatten lookup t [b] joined;
                result = store canon map answer last;
            }
            evidence from authored("experiments/gpu/sequence/core/src/plan.rs fixture") {
                count R = 1;
                count S = 100;
                count T = 1000;
            }
        };
        (stack.physical, stack.structures, stack.program)
    }

    fn retain(name: Ident, rows: u128, tile: usize, minimum: usize) -> Advice {
        Advice::Retain { name, rows, tile, minimum }
    }

    #[test]
    fn retention_checks_policy_and_chain_premises_without_replaying_advice() {
        let (physical, structures, source) = program();
        // Independent policy records are legal; neither is required to equal a
        // producer's preferred machine geometry.
        for (tile, minimum) in [(32, 50), (64, 100)] {
            retain(syn::parse_quote!(joined), 100, tile, minimum).apply(&physical, &structures, &source).unwrap();
        }
        for (rows, tile, minimum) in [(99, 32, 50), (100, 1, 50), (100, 32, 101)] {
            assert!(retain(syn::parse_quote!(joined), rows, tile, minimum).apply(&physical, &structures, &source).is_err());
        }
        let mut no_follower = source.clone();
        no_follower.sequence.definitions[4].term = syn::parse_quote!(store flatten lookup t [b] joined);
        cq_lang_sequence::contract::check(&physical, &structures, &no_follower).unwrap();
        assert!(retain(syn::parse_quote!(joined), 100, 32, 50).apply(&physical, &structures, &no_follower).is_err());
    }

    #[test]
    fn gpu_trace_steps_round_trip_in_planner_advice_syntax() {
        for invocation in ["retain(joined, 150000, 1024, 10000)", "store_level(joined)", "partition(result, 256, items 4)"] {
            let advice: Advice = syn::parse_str(invocation).unwrap();
            assert_eq!(advice, syn::parse2(advice.to_token_stream()).unwrap());
        }
        assert!(matches!(syn::parse_str::<Advice>("store(result)").unwrap(), Advice::Plan(_)));
        assert!(syn::parse_str::<Advice>("retain(joined, 1, 2)").is_err());
    }

    #[test]
    fn witness_cut_applies_only_to_a_wide_unaddressable_parent() {
        let build = |parent: TokenStream, store: TokenStream| {
            let stack: Stack = syn::parse2(quote! {
                physical {
                    relation L(a:u32,x:i64); relation S(a:u32,y:i64);
                    l = pipe rename L {a -> a,x -> x};
                    lx = pipe select l if (x > 0); s = let rename S {a -> a,y -> y};
                    w = pipe @w_idx bounded [lx] with s as [wj] key [a] ordered y identity [0 < x exact]
                        membership where [0 discharged as [wt] select (y < x)];
                    answer = let canon project w keep {a,x}; return answer as answer(a,x);
                } structures { providers {
                    reader = Reader { reads [exact, range, membership], build inferred };
                    index = Index { reads [exact, range, membership], build inferred };
                    sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared };
                }
                    l host scan = @reader as Reader []; s host scan = @reader as Reader []; s = @index as Index [a];
                    answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
                }
                sequence {
                    l = rows l; lx = map lx l; #store
                    w = compact w lookup s [a] #parent; result = store canon map answer w;
                }
            }).unwrap();
            Planned { physical: stack.physical, structures: stack.structures, program: stack.program, trace: Vec::new() }
        };
        let cuts = |p: &Planned| {
            let facts = cq_lang_sequence::contract::check(&p.physical, &p.structures, &p.program).unwrap();
            witness_cuts(p, &facts).unwrap()
        };
        assert!(cuts(&build(quote!(lx), quote!())).is_empty());
        assert!(cuts(&build(quote!(flatten tile 8 parents), quote!(parents = store lx;))).is_empty());
        let mut planned = build(quote!(choose [len l < 4 => lx, else => lx]), quote!());
        let advice = cuts(&planned);
        assert_eq!(advice, vec![syn::parse_quote!(witness_cut(w, __sequence_witness_w))]);
        let mut applied = planned.clone();
        applied.program = advice[0].apply(&planned.physical, &planned.structures, &planned.program).unwrap().2;
        assert!(cuts(&applied).is_empty());
        planned.program.evidence = syn::parse_quote!(evidence from authored("short unaddressable parent") { count S = 8; });
        assert!(cuts(&planned).is_empty(), "serial proof takes precedence over a GPU cut");
    }

    #[test]
    fn root_tile_cuts_only_roots_between_one_and_all_tiles() {
        let (physical, structures, mut source) = program();
        source.sequence.definitions[1].term = syn::parse_quote!(store rows s);
        let analysis = Checker::default().check_shared(&physical, &structures, &source).unwrap();
        let store: Ident = syn::parse_quote!(s);
        // S is estimated at 100 rows.
        assert_eq!(tile(&source, &analysis, &store, 32, 8), 13);
        assert_eq!(tile(&source, &analysis, &store, 100, 8), 100);
        assert_eq!(tile(&source, &analysis, &store, 10, 8), 10);
        assert_eq!(tile(&source, &analysis, &store, 32, 0), 32);
    }
}
