fn parse_annotations(physical: &physical::Program, tokens: proc_macro2::TokenStream) -> ir::Program {
    use syn::parse::Parser;
    (|input: syn::parse::ParseStream<'_>| ir::Program::parse(input, physical)).parse2(tokens).unwrap()
}

use cq_lang_structures::{self as ir, Structure, physical};
use cq_rewrite_passes::join_filter;
use cq_structure_selection::retype;
use quote::{ToTokens, quote};

/// The advice table declaring the test's conservative filter token.
fn filter_alias() -> ir::Providers {
    syn::parse_quote!(providers { filter_alias = FilterAlias { reads [membership], build inferred }; })
}

/// The test's opaque exact provider token; its spelling establishes nothing.
fn provider_alias() -> ir::Declaration {
    syn::parse_quote!(
        provider_alias = ProviderAlias { reads [exact, membership], supports [keys], build inferred };
    )
}

fn source() -> (physical::Program, ir::Program) {
    let p: physical::Program = syn::parse_quote! { physical {
        relation L(a:i64,b:i64); relation R(c:i64,d:i64);
        l = pipe rename L {a -> x,b -> y};
        r = pipe rename R {c -> x,d -> z};
        s = pipe @s_idx bounded [] with r as [] key [] ordered z identity [0 > 1 exact] rows where [0 discharged as [s] select (z > 1)];
        b = let project s keep {x,z};
        j = pipe probe first [x] l,b;
        out = let canon project j keep {x,y,z}; return out as answer(x,y,z);
    }};
    let structures = cq_structure_selection::compile(&p).unwrap();
    (p, structures)
}

#[test]
fn advisory_insertion_and_retyping_preserve_every_other_decision() {
    let (physical, before) = source();
    assert!(
        ir::contract::check(&physical, &before)
            .unwrap()
            .join_filters
            .is_empty()
    );
    let added = join_filter(&physical, &before, quote!(l)).unwrap();

    assert_eq!(join_filter(&physical, &added, quote!(l)).unwrap(), added);
    let declared = filter_alias();
    for args in [
        quote!(#declared l join_filter => @filter_alias as FilterAlias),
        quote!(#declared join_filter => @filter_alias as FilterAlias),
    ] {
        let changed = retype(&physical, &added, args).unwrap();

        let facts = ir::contract::check(&physical, &changed).unwrap();
        assert_eq!(facts.join_filters["l"].len(), 1);
        assert_eq!(
            facts.join_filters["l"][0].provider,
            syn::parse_quote!(@filter_alias as FilterAlias)
        );
        assert_eq!(facts.join_filters["l"][0].covering, "j");
        assert_eq!(
            parse_annotations(&physical, changed.to_token_stream()),
            changed
        );
        assert_eq!(
            &changed.structures.entries[..before.structures.entries.len()],
            &before.structures.entries[..]
        );
    }
    assert!(
        retype(
            &physical,
            &before,
            quote!(#declared l join_filter => @filter_alias as FilterAlias)
        )
        .is_err()
    );
    assert!(
        retype(
            &physical,
            &added,
            quote!(#declared b join_filter => @filter_alias as FilterAlias)
        )
        .is_err()
    );
    assert!(join_filter(&physical, &before, quote!(r)).is_err());
}

#[test]
fn contract_rejects_missing_cover_rust_between_and_anti() {
    let (physical, source) = source();
    let good = join_filter(&physical, &source, quote!(l)).unwrap();
    for mutation in 0..4 {
        let mut bad = good.clone();
        let mut bad_physical = physical.clone();
        match mutation {
            0 => {
                for entry in &mut bad.structures.entries {
                    if let Structure::JoinFilter { filter, .. } = &mut entry.structure {
                        filter.covering = syn::parse_quote!(missing);
                    }
                }
            }
            1 => {
                let defs = &mut bad_physical.program.definitions;
                let i = defs.iter().position(|d| d.name == "j").unwrap();
                defs.insert(
                    i,
                    syn::parse_quote!(g = pipe guard l if (panic!("must run"));),
                );
                if let physical::Operator::Probe(_, k) = &mut defs[i + 1].operator {
                    k.left = syn::parse_quote!(g);
                }
            }
            2 => {
                let d = bad_physical
                    .program
                    .definitions
                    .iter_mut()
                    .find(|d| d.name == "j")
                    .unwrap();
                d.operator = syn::parse_quote!(anti eager [x] l,b);
            }
            _ => {
                // A filter may not become the sole check of the join constraint.
                bad_physical
                    .program
                    .definitions
                    .retain(|d| d.name == "l" || d.name == "out");
            }
        }
        if mutation >= 2 {
            let out = bad_physical
                .program
                .definitions
                .iter_mut()
                .find(|d| d.name == "out")
                .unwrap();
            let input = if mutation == 2 { quote!(j) } else { quote!(l) };
            out.operator = syn::parse2(quote!(project #input keep {x,y})).unwrap();
            bad_physical.program.head.args = syn::parse_quote!(x, y);
        }
        physical::contract::check(&bad_physical).expect("mutation remains valid Physical");
        assert!(ir::contract::check(&bad_physical, &bad).is_err(), "mutation {mutation}");
    }
}

#[test]
fn explicit_advice_can_cover_a_total_unfiltered_build() {
    let (mut p, _) = source();
    let s = p
        .program
        .definitions
        .iter_mut()
        .find(|d| d.name == "s")
        .unwrap();
    s.operator = syn::parse_quote!(project r keep {x,z});
    let (physical, selected) = cq_structure_selection::compile_with(&p, quote!(positional(L, R))).unwrap();
    assert!(
        ir::contract::check(&physical, &selected)
            .unwrap()
            .join_filters
            .is_empty()
    );
    let advised = join_filter(&physical, &selected, quote!(l)).unwrap();

    assert_eq!(ir::contract::check(&physical, &advised).unwrap().join_filters.len(), 1);
}

#[test]
fn routed_exact_provider_retyping_preserves_join_filter_obligations() {
    let (physical, source) = source();
    let before = join_filter(&physical, &source, quote!(l)).unwrap();
    let expected = ir::contract::check(&physical, &before).unwrap().join_filters;
    for provider in [
        quote!(@sharded(@sharded_index as ::cq_storage::sharded::Index<_, _>) as ::cq_storage::sharded::Sharded<::cq_storage::sharded::Index<_, _>>),
        quote!(@sharded(@sorted_run as ::cq_storage::SortedRun<_, _>) as ::cq_storage::sharded::Sharded<::cq_storage::SortedRun<_, _>>),
        quote!(@sharded(@sorted_run as ::cq_storage::SortedRun<_, _>) as ::cq_storage::sharded::Sharded<::cq_storage::SortedRun<_, _>, _>),
        quote!(@sharded(@radix_run as ::cq_storage::RadixRun<_, _>) as ::cq_storage::sharded::Sharded<::cq_storage::RadixRun<_, _>>),
    ] {
        let changed = retype(&physical, &before, quote!(b => #provider supports [keys])).unwrap();

        let facts = ir::contract::check(&physical, &changed).unwrap();
        for filter in facts.join_filters.values().flatten() {
            assert!(!facts.facts(&filter.provider).borrowed_filter);
            assert!(!facts.facts(&filter.provider).attached_filter);
        }
        assert_eq!(facts.join_filters, expected);
        assert_eq!(ir::join_filter_candidates(&physical, &changed, &facts, "j").len(), 1);
        assert_eq!(changed, parse_annotations(&physical, changed.to_token_stream()));
    }
}

#[test]
fn routed_filter_eligibility_uses_declared_support_not_type_names() {
    let (physical, source) = source();
    let before = join_filter(&physical, &source, quote!(l)).unwrap();
    let expected = ir::contract::check(&physical, &before).unwrap().join_filters;
    let declared = quote!(providers {
        provider_alias = ProviderAlias { reads [exact, membership], supports [keys], build inferred };
        membership_only = MembershipOnly { reads [membership], supports [keys], build inferred };
        nested_router = ::cq_storage::sharded::Sharded<::cq_storage::sharded::Index<_, _>> {
            reads [exact, membership], supports [keys], build typed
        };
    });
    for provider in [
        quote!(@provider_alias as ProviderAlias),
        quote!(@sharded(@membership_only as MembershipOnly) as ::cq_storage::sharded::Sharded<MembershipOnly>),
        quote!(@sharded(@hash_index as ::cq_storage::HashIndex<'_, _, _>) as ::cq_storage::sharded::Sharded<::cq_storage::HashIndex<'_, _, _>>),
        quote!(@sharded(@sharded_index as ::cq_storage::sharded::Index<_, _>) as ::cq_storage::sharded::Sharded<::cq_storage::sharded::Index<_, _>, UnknownRouter>),
        // A spelling naming a router is opaque; only a recorded `sharded`
        // token routes, and a routed instance is never routed again.
        quote!(
            @sharded(
                @nested_router as ::cq_storage::sharded::Sharded<::cq_storage::sharded::Index<_, _>>
            ) as ::cq_storage::sharded::Sharded<
                ::cq_storage::sharded::Sharded<::cq_storage::sharded::Index<_, _>>,
            >
        ),
    ] {
        // Opaque Rust types do not establish capabilities. Recorded layout
        // and declared support establish eligibility; rustc checks the traits.
        assert!(retype(&physical, &before, quote!(#declared b => #provider)).is_err());
        let changed = retype(&physical, &before, quote!(#declared b => #provider supports [keys])).unwrap();
        let facts = ir::contract::check(&physical, &changed).unwrap();

        assert_eq!(facts.join_filters, expected);
        assert_eq!(ir::join_filter_candidates(&physical, &changed, &facts, "j").len(), 1);
    }
    let routed_twice = quote!(
        @sharded(@sharded(@sharded_index as ::cq_storage::sharded::Index<_, _>) as ::cq_storage::sharded::Sharded<::cq_storage::sharded::Index<_, _>>)
            as ::cq_storage::sharded::Sharded<::cq_storage::sharded::Sharded<::cq_storage::sharded::Index<_, _>>>
    );
    assert!(retype(&physical, &before, quote!(b => #routed_twice supports [keys])).is_err());
}

#[test]
fn join_filter_requires_a_recorded_single_level_exact_layout() {
    let (physical, source) = source();
    let before = join_filter(&physical, &source, quote!(l)).unwrap();
    for replacement in [
        syn::parse_quote!(b = @provider_alias as ProviderAlias [x][z];),
        syn::parse_quote!(b = @provider_alias as ProviderAlias [x] membership;),
    ] {
        let mut changed = before.clone();
        let slot = changed
            .structures
            .entries
            .iter_mut()
            .find(|entry| entry.name == "b" && matches!(entry.structure, Structure::Built { .. }))
            .unwrap();
        *slot = replacement;
        changed.structures.declare(&[provider_alias()]).unwrap();
        assert!(ir::contract::check(&physical, &changed).is_err());
    }
}

#[test]
fn advice_keeps_all_witnesses_and_is_idempotent_after_coalescing() {
    let physical: physical::Program = syn::parse_quote! { physical {
        relation L(a:i64,b:i64); relation R(c:i64,d:i64);
        l = pipe rename L {a -> x,b -> y};
        r = pipe rename R {c -> x,d -> z};
        s = pipe @s_idx bounded [] with r as [] key [] ordered z identity [0 > 1 exact] rows where [0 discharged as [s] select (z > 1)];
        b = let project s keep {x,z};
        q = pipe semi eager [x] l,b;
        j = pipe probe first [x] q,b;
        out = let canon project j keep {x,y,z}; return out as answer(x,y,z);
    }};
    let selected = cq_structure_selection::compile(&physical).unwrap();
    let advised = join_filter(&physical, &selected, quote!(l)).unwrap();

    assert_eq!(
        advised
            .structures
            .entries
            .iter()
            .filter(|entry| { matches!(&entry.structure, Structure::JoinFilter { .. }) })
            .count(),
        2
    );
    assert_eq!(
        ir::contract::check(&physical, &advised).unwrap().join_filters["l"].len(),
        1
    );
    assert_eq!(join_filter(&physical, &advised, quote!(l)).unwrap(), advised);
    let declared = filter_alias();
    let retyped = retype(
        &physical,
        &advised,
        quote!(#declared l join_filter => @filter_alias as FilterAlias),
    )
    .unwrap();
    assert_eq!(
        ir::contract::check(&physical, &retyped).unwrap().join_filters["l"].len(),
        1
    );
    assert_eq!(join_filter(&physical, &retyped, quote!(l)).unwrap(), retyped);
}
