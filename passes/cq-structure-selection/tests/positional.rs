fn parse_annotations(physical: &physical::Program, tokens: proc_macro2::TokenStream) -> ir::Program {
    use syn::parse::Parser;
    (|input: syn::parse::ParseStream<'_>| ir::Program::parse(input, physical)).parse2(tokens).unwrap()
}

use cq_lang_physical as physical;
use cq_lang_structures::{self as ir, Structure};
use quote::{ToTokens, quote};
fn physical() -> physical::Program {
    syn::parse_quote! { physical {
        relation L(a:i64,b:i64); relation R(c:i64,d:i64);
        l = pipe rename L {a -> x,b -> y};
        r = pipe rename R {c -> x,d -> z};
        s = let point select r if (z = 1);
        t = let semi eager [x] l,s;
        u = pipe semi eager [x] s,t;
        j = pipe probe first [x] u,t;
        out = let canon project j keep {x,y}; return out as answer(x,y);
    }}
}
fn selected() -> (physical::Program, ir::Program) {
    cq_structure_selection::compile_with(&physical(), quote!(positional(L, R))).unwrap()
}
#[test]
fn decisions_roundtrip_and_physical_is_identical() {
    let source = physical();
    let (physical, target) = selected();
    assert_eq!(source, physical);
    assert_eq!(
        source.to_token_stream().to_string(),
        physical.to_token_stream().to_string()
    );
    assert_eq!(
        parse_annotations(&physical, target.to_token_stream()),
        target
    );
    let facts = ir::contract::check(&physical, &target).unwrap();
    assert_eq!(facts.selections.len(), 2);
    assert_eq!(facts.keysets.len(), 2);
    assert!(
        target
            .to_token_stream()
            .to_string()
            .contains("AdaptiveKeySet < _ , :: cq_storage :: I64Codec , 67108864 >")
    );
    assert_eq!(facts.reads.len(), 3);
    assert_eq!(
        facts
            .retained
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["out"]
    );
    assert_eq!(
        cq_structure_selection::compile_with(&source, quote!()).unwrap(),
        (source.clone(), cq_structure_selection::compile(&source).unwrap())
    );
}
#[test]
fn lineage_and_summary_forgery_are_rejected_independently() {
    for alteration in 0..4 {
        let (physical, mut target) = selected();
        for e in &mut target.structures.entries {
            match (&mut e.structure, alteration) {
                (Structure::Selection { origin, .. }, 0) => {
                    origin.base = syn::parse_quote!(L);
                    break;
                }
                (Structure::Selection { origin, .. }, 1) => {
                    origin.columns.pop();
                    break;
                }
                (Structure::Selection { origin, .. }, 2) => {
                    origin.columns[1].column = origin.columns[0].column.clone();
                    break;
                }
                (
                    Structure::Read {
                        predicate: ir::ReadPredicate::Membership { build, .. },
                        ..
                    },
                    3,
                ) => {
                    *build = syn::parse_quote!(j);
                    break;
                }
                _ => {}
            }
        }
        assert!(
            ir::contract::check(&physical, &target).is_err(),
            "forgery {alteration}"
        );
    }
}

#[test]
fn positional_marker_capabilities_are_rustc_obligations() {
    let (physical, mut target) = selected();
    let entry = target
        .structures
        .entries
        .iter_mut()
        .find(|entry| matches!(entry.structure, Structure::Read { .. }))
        .unwrap();
    let Structure::Read { marker, .. } = &mut entry.structure else {
        unreachable!()
    };
    *marker = syn::parse_quote!(CustomColumnMarker);
    ir::contract::check(&physical, &target).unwrap();
}

#[test]
fn keyset_provider_and_codec_capabilities_are_rustc_obligations() {
    for (token, ty) in [
        (
            "std_hash_set",
            syn::parse_quote!(::std::collections::HashSet<_>),
        ),
        (
            "adaptive_keyset",
            syn::parse_quote!(::cq_storage::AdaptiveKeySet<_, ::cq_storage::BorrowedI64TupleCodec, 64>),
        ),
    ] {
        let (physical, mut target) = selected();
        let entry = target
            .structures
            .entries
            .iter_mut()
            .find(|entry| matches!(entry.structure, Structure::KeySet { .. }))
            .unwrap();
        let Structure::KeySet { provider, .. } = &mut entry.structure else {
            unreachable!()
        };
        *provider = cq_lang_structures::provider::base::instance(token, ty);
        target
            .structures
            .declare(&[cq_lang_structures::provider::base::declaration(token)])
            .unwrap();
        // Lineage, ownership and demand are checked here; provider/codec
        // implementations for those recorded keys are checked by Rust.
        ir::contract::check(&physical, &target).unwrap();
    }
}
#[test]
fn representation_rewrite_cannot_change_an_execution_choice() {
    let (source_physical, source) = selected();
    let mut physical = source_physical.clone();
    if let physical::Operator::Semi(_, k) = &mut physical.program.definitions[3].operator {
        k.choice = Some(syn::parse_quote!(lazy));
    }
    assert!(ir::check_rewrite(&source_physical, &source, &physical, &source).is_err());
}
#[test]
fn duplicate_and_missing_summaries_and_false_payload_indices_fail() {
    let (physical, source) = selected();
    let mut duplicate = source.clone();
    duplicate
        .structures
        .entries
        .push(source.structures.entries.last().unwrap().clone());
    assert!(ir::contract::check(&physical, &duplicate).is_err());
    for kind in ["read", "build"] {
        let mut target = source.clone();
        target.structures.entries.retain(|e| {
            if kind == "read" {
                !matches!(e.structure, Structure::Read { .. })
            } else {
                !matches!(e.structure, Structure::Built { .. })
            }
        });
        assert!(ir::contract::check(&physical, &target).is_err());
    }
}

#[test]
fn index_only_rhs_prunes_dependent_candidates_without_changing_the_old_representation() {
    let physical = syn::parse_quote! { physical {
        relation L(a:i64,b:i64); relation H(c:i64); relation R(d:i64,e:i64);
        l = pipe rename L {a -> x,b -> y}; h = pipe rename H {c -> x};
        a = let semi eager [x] l,h;
        r = pipe rename R {d -> x,e -> z};
        t = let semi eager [x] r,a;
        out = let canon project t keep {x,z}; return out as answer(x,z);
    }};
    let original = cq_structure_selection::compile(&physical).unwrap();
    let (_, selected) = cq_structure_selection::compile_with(&physical, quote!(positional(L, H, R))).unwrap();
    assert_eq!(original, selected);
}

#[test]
fn eager_semi_with_joined_support_admits_left_positional_keyset() {
    let source = syn::parse_quote! { physical {
        relation L(a:i64); relation R(b:i64); relation S(c:i64);
        l = pipe rename L {a -> x};
        r = pipe rename R {b -> x};
        s = pipe rename S {c -> x};
        support = let probe first [x] r,s;
        filtered = let semi eager [x] l,support;
        outer = pipe rename L {a -> x};
        out = let canon semi eager [x] outer,filtered;
        return out as answer(x);
    }};
    let mut target = cq_structure_selection::compile(&source).unwrap();
    target.structures.entries.push(syn::parse_quote!(
        filtered rows = @vec as ::std::vec::Vec<_>;
    ));
    target.structures.entries.push(syn::parse_quote!(
        filtered keyset =
            @adaptive_keyset as ::cq_storage::AdaptiveKeySet<_, ::cq_storage::NoDense, 67108864>
            [x] owned base L lineage { x -> a };
    ));
    target
        .structures
        .declare(&[
            cq_lang_structures::provider::base::declaration("vec"),
            cq_lang_structures::provider::base::declaration("adaptive_keyset"),
        ])
        .unwrap();
    ir::contract::check(&source, &target).unwrap();
}

fn join_filter_plan(branch: bool) -> (physical::Program, ir::Program) {
    let build = if branch {
        quote! {
            h = pipe rename H {e -> z,f -> w};
            b = let probe first [z] s,h;
        }
    } else {
        quote!(b = let project s keep {x,z};)
    };
    let source: physical::Program = syn::parse2(quote! { physical {
        relation L(a:i64,b:i64); relation R(c:i64,d:i64); relation H(e:i64,f:i64);
        l = pipe rename L {a -> x,b -> y};
        r = pipe rename R {c -> x,d -> z};
        s = pipe @ix_s bounded [] with r as [] key [] ordered z identity [0 > 1 exact] rows where [0 discharged as [s] select (z > 1)];
        #build
        j = pipe probe first [x] l,b;
        out = let canon project j keep {x,y,z}; return out as answer(x,y,z);
    }})
    .unwrap();
    cq_structure_selection::compile_with(&source, quote!(positional(L, R, H))).unwrap()
}

#[test]
fn every_join_filter_records_one_checked_policy() {
    let (physical, selected) = join_filter_plan(false);
    let with_policy = |policy: proc_macro2::TokenStream| {
        let mut program = selected.clone();
        for entry in &mut program.structures.entries {
            if let Structure::JoinFilter { filter, .. } = &mut entry.structure {
                filter.policy = syn::parse2(policy.clone()).unwrap();
            }
        }
        program
    };
    let facts = ir::contract::check(&physical, &selected).unwrap();
    let recorded: ir::Policy = syn::parse_quote!(policy abandon 35 of R keys key_count);
    assert_eq!(facts.join_filters["l"][0].policy, recorded);
    assert_eq!(parse_annotations(&physical, selected.to_token_stream()), selected);
    for legal in [
        quote!(policy always),
        quote!(policy abandon 1 of R keys key_count),
        quote!(policy abandon 100 of R keys key_count),
    ] {
        ir::contract::check(&physical, &with_policy(legal)).unwrap();
    }
    for illegal in [
        quote!(policy abandon 0 of R keys key_count),
        quote!(policy abandon 101 of R keys key_count),
        quote!(policy abandon 35 of L keys key_count),
        quote!(policy abandon 35 of R keys stat_rows),
    ] {
        assert!(ir::contract::check(&physical, &with_policy(illegal)).is_err());
    }
    // The policy is mandatory: an entry without one does not parse.
    assert!(syn::parse_str::<ir::Entry>(
        "l join_filter = @filter as Filter build b [x] covering j marker ::cq_load::ColumnAt<0>;"
    ).is_err());
}

#[test]
fn join_filters_preserve_coverage_and_lineage() {
    for branch in [false, true] {
        let (physical, selected) = join_filter_plan(branch);
        let facts = ir::contract::check(&physical, &selected).unwrap();
        assert_eq!(facts.join_filters["l"].len(), 1);
        let filter = &facts.join_filters["l"][0];
        assert_eq!(
            filter.provider,
            syn::parse_quote!(@join_filter_membership as ::cq_storage::DenseMembership<_, 67108864>)
        );
        assert_eq!(filter.covering, "j");
        assert_eq!(
            parse_annotations(&physical, selected.to_token_stream()),
            selected
        );
        for forgery in 0..3 {
            let mut bad = selected.clone();
            for entry in &mut bad.structures.entries {
                if let Structure::JoinFilter { filter, .. } = &mut entry.structure {
                    match forgery {
                        0 => filter.covering = syn::parse_quote!(out),
                        1 => filter.build = syn::parse_quote!(s),
                        _ => filter.key = syn::parse_quote!([z]),
                    }
                }
            }
            assert!(ir::contract::check(&physical, &bad).is_err(), "forgery {forgery}");
        }
    }
}

#[test]
fn borrowed_run_filter_is_a_checked_recorded_scalar_realization() {
    let (physical, original) = join_filter_plan(false);
    let selected = cq_structure_selection::retype(&physical, &original, quote!(
        b => @sorted_run as ::cq_storage::SortedRun<_, _> supports [keys]
    )).unwrap();
    let default_facts = ir::contract::check(&physical, &selected).unwrap();
    let default_filter = &default_facts.join_filters["l"][0];
    assert!(!default_facts.facts(&default_filter.provider).borrowed_filter);
    assert!(!default_facts.facts(&default_filter.provider).attached_filter);
    assert!(matches!(default_filter.policy.abandon().unwrap().keys, ir::KeySource::KeyCount(_)));
    let selected = cq_structure_selection::retype(&physical, &selected, quote!(
        l join_filter => @borrowed_run_filter as ::cq_storage::RunFilterView<'_, _, _>
    )).unwrap();
    let facts = ir::contract::check(&physical, &selected).unwrap();
    let filter = &facts.join_filters["l"][0];
    assert!(facts.facts(&filter.provider).borrowed_filter);
    assert_eq!(filter.policy.statistic().unwrap(), "stat_keys");
    assert_eq!(parse_annotations(&physical, selected.to_token_stream()), selected);
    for invalid_accessor in [false, true] {
        let mut bad = selected.clone();
        for entry in &mut bad.structures.entries {
            if let Structure::JoinFilter { filter, .. } = &mut entry.structure {
                if invalid_accessor {
                    let ir::Activation::Abandon(abandon) = &mut filter.policy.activation else {
                        unreachable!("selected filter records an abandon policy")
                    };
                    abandon.keys = ir::KeySource::Statistic(syn::parse_quote!(stat_rows));
                } else {
                    filter.key = syn::parse_quote!([z]);
                }
            }
        }
        assert!(ir::contract::check(&physical, &bad).is_err());
    }
    for mutation in 0..3 {
        let mut bad = selected.clone();
        let provider = bad.structures.providers.declarations.iter_mut()
            .find(|provider| provider.token == "sorted_run").unwrap();
        let statistic = provider.facts.statistics.iter_mut()
            .find(|statistic| statistic.field == ir::stats::Field::Keys).unwrap();
        match mutation {
            0 => statistic.placement = ir::stats::Placement::Cuda,
            1 => statistic.precision = ir::stats::Precision::Estimate,
            _ => statistic.computation = ir::stats::Computation::Additional,
        }
        physical::contract::check(&physical).unwrap();
        assert!(ir::contract::check(&physical, &bad).is_err());
    }
    assert!(cq_structure_selection::retype(&physical, &selected, quote!(
        b => @hash_index as ::cq_storage::HashIndex<'_, _, _> supports [keys]
    )).is_err());
    let projected = cq_structure_selection::retype(&physical, &selected, quote!(
        l join_filter => @join_filter_membership as ::cq_storage::DenseMembership<_, 67108864>
    )).unwrap();
    let changed = cq_structure_selection::retype(&physical, &projected, quote!(
        b => @hash_index as ::cq_storage::HashIndex<'_, _, _> supports [keys]
    )).unwrap();
    let changed_facts = ir::contract::check(&physical, &changed).unwrap();
    assert!(!changed_facts.facts(&changed_facts.join_filters["l"][0].provider).borrowed_filter);
}

#[test]
fn attached_join_filter_requires_explicit_unambiguous_realization() {
    let (physical, original) = join_filter_plan(false);
    let selected = cq_structure_selection::retype(&physical, &original, quote!(
        l join_filter => @attached_join_filter_membership as ::cq_storage::AttachedDenseMembership<_, 67108864>
    )).unwrap();
    let facts = ir::contract::check(&physical, &selected).unwrap();
    let filter = &facts.join_filters["l"][0];
    assert!(facts.facts(&filter.provider).attached_filter);
    assert!(!facts.facts(&filter.provider).borrowed_filter);
    assert_eq!(parse_annotations(&physical, selected.to_token_stream()), selected);
    let mut bad = selected.clone();
    let provider = bad.structures.providers.declarations.iter_mut()
        .find(|provider| provider.token == "attached_join_filter_membership").unwrap();
    provider.facts.borrowed_filter = true;
    let error = ir::contract::check(&physical, &bad).err().expect("conflicting realization flags");
    assert!(error.to_string().contains("borrowed_filter and attached_filter are mutually exclusive"));
}

#[test]
fn membership_provider_selection_is_type_blind_and_has_no_redundant_filter() {
    for key_type in [
        quote!(i64),
        quote!(i32),
        quote!(u32),
        quote!(::opaque::KeyAlias),
        quote!((::opaque::KeyAlias)),
        quote!((i64, i64)),
    ] {
        let source: physical::Program = syn::parse2(quote! { physical {
            relation L(a:#key_type); relation R(a:#key_type,b:i64);
            l = pipe rename L {a -> x};
            r = pipe rename R {a -> x,b -> y};
            selected = let @ix_selected bounded [] with r as [] key [] ordered y identity [0 > 1 exact] rows where [0 discharged as [selected] select (y > 1)];
            joined = pipe probe first [x] l,selected;
            result = let canon project joined keep {x};
            return result as answer(x);
        }})
        .unwrap();
        let (physical, selected) = cq_structure_selection::compile_with(&source, quote!(positional(L, R))).unwrap();
        assert_eq!(source, physical);
        let facts = ir::contract::check(&physical, &selected).unwrap();
        assert!(
            facts
                .membership
                .contains(&("selected".into(), vec!["x".into()]))
        );
        assert_eq!(
            facts.built["selected"][0].1,
            syn::parse_quote!(@dense_membership as ::cq_storage::DenseMembership<_, 16777216>)
        );
        assert!(facts.join_filters.is_empty());
    }
}

#[test]
fn join_filter_capability_selection_does_not_inspect_key_types() {
    let (original_physical, original) = join_filter_plan(false);
    for key_type in [quote!(i32), quote!(u32), quote!(::opaque::KeyAlias)] {
        let mut source = original_physical.clone();
        for declaration in &mut source.program.declarations {
            for column in &mut declaration.columns {
                column.ty = syn::parse2(key_type.clone()).unwrap();
            }
        }
        let (_, selected) = cq_structure_selection::compile_with(&source, quote!(positional(L, R, H))).unwrap();
        assert_eq!(original.structures, selected.structures);
    }
}

#[test]
fn join_filter_cannot_cross_an_opaque_guard() {
    let (mut physical, selected) = join_filter_plan(true);
    let index = physical
        .program
        .definitions
        .iter()
        .position(|d| d.name == "j")
        .unwrap();
    physical.program.definitions.insert(
        index,
        syn::parse_quote!(g = pipe guard l if (panic!("must not disappear"));),
    );
    if let physical::Operator::Probe(_, k) =
        &mut physical.program.definitions[index + 1].operator
    {
        k.left = syn::parse_quote!(g);
    }
    assert!(ir::contract::check(&physical, &selected).is_err());
}

/// A filter reaches the scan through an intermediate probe only on a key
/// column the scan itself carries; a key bound by that probe's build is not
/// a scan column, so filtering the scan by it would be unsound.
#[test]
fn join_filters_cross_probes_only_on_scan_key_columns() {
    let plan = |key: proc_macro2::TokenStream| {
        let source: physical::Program = syn::parse2(quote! { physical {
            relation L(a:i64,b:i64); relation R(c:i64,d:i64); relation H(e:i64,f:i64);
            l = pipe rename L {a -> x,b -> y};
            h = pipe rename H {e -> y,f -> w};
            m = let @ix_m bounded [] with h as [] key [] ordered w identity [0 > 1 exact] rows where [0 discharged as [m] select (w > 1)];
            p = pipe probe first [y] l,m;
            r = pipe rename R {c -> #key,d -> z};
            s = pipe @ix_s bounded [] with r as [] key [] ordered z identity [0 > 1 exact] rows where [0 discharged as [s] select (z > 1)];
            b = let project s keep {#key,z};
            j = pipe probe first [#key] p,b;
            out = let canon project j keep {x,y,z}; return out as answer(x,y,z);
        }})
        .unwrap();
        let (physical, selected) = cq_structure_selection::compile_with(&source, quote!(positional(L, R, H))).unwrap();
        let facts = ir::contract::check(&physical, &selected).unwrap();
        let mut found: Vec<_> = facts
            .join_filters
            .get("l")
            .into_iter()
            .flatten()
            .map(|f| f.covering.to_string())
            .collect();
        found.sort();
        found
    };
    assert!(plan(quote!(x)).contains(&"j".to_owned()));
    assert!(!plan(quote!(w)).contains(&"j".to_owned()));
}

fn repeated_filter_plan(distinct_build: bool, distinct_layout: bool) -> (physical::Program, ir::Program) {
    let version = distinct_build.then(|| quote!(c = let project b keep {x,z};));
    let build = if distinct_build { quote!(c) } else { quote!(b) };
    let key = if distinct_layout {
        quote!(x, z)
    } else {
        quote!(x)
    };
    let first = if distinct_layout || distinct_build {
        quote!(probe first)
    } else {
        quote!(semi eager)
    };
    let projection = distinct_build.then(|| quote!(p = pipe project q keep {x,y};));
    let input = if distinct_build { quote!(p) } else { quote!(q) };
    let source: physical::Program = syn::parse2(quote! { physical {
        relation L(a:i64,b:i64); relation R(c:i64,d:i64);
        l = pipe rename L {a -> x,b -> y};
        r = pipe rename R {c -> x,d -> z};
        s = pipe @ix_s bounded [] with r as [] key [] ordered z identity [0 > 1 exact] rows where [0 discharged as [s] select (z > 1)];
        b = let project s keep {x,z};
        #version
        q = pipe #first [x] l,b;
        #projection
        j = pipe probe first [#key] #input,#build;
        out = let canon project j keep {x,z}; return out as answer(x,z);
    }})
    .unwrap();
    let (physical, selected) = cq_structure_selection::compile_with(&source, quote!(positional(L, R))).unwrap();
    assert_eq!(physical, source, "exact operators must remain");
    (physical, selected)
}

#[test]
fn equivalent_filter_witnesses_share_checked_runtime_work() {
    let (physical, selected) = repeated_filter_plan(false, false);
    let witnesses: Vec<_> = selected
        .structures
        .entries
        .iter()
        .filter_map(|entry| match &entry.structure {
            Structure::JoinFilter { filter, .. } if entry.name == "l" => Some(filter),
            _ => None,
        })
        .collect();
    assert_eq!(witnesses.len(), 2, "retain both validation witnesses");
    assert_eq!(
        ir::contract::check(&physical, &selected).unwrap().join_filters["l"].len(),
        1
    );
    assert_eq!(
        parse_annotations(&physical, selected.to_token_stream()),
        selected
    );

    // A witness that would otherwise be coalesced is still checked.
    // Column marker identity is a Rust ColumnSlot obligation, exercised by
    // provider-contract compile-fail tests rather than provider-name inspection.
    let mut invalid = selected.clone();
    for entry in &mut invalid.structures.entries {
        if let Structure::JoinFilter { filter, .. } = &mut entry.structure {
            if filter.covering == "j" {
                filter.covering = syn::parse_quote!(out);
            }
        }
    }
    assert!(ir::contract::check(&physical, &invalid).is_err());

    let mut different_type = selected;
    for entry in &mut different_type.structures.entries {
        if let Structure::JoinFilter { filter, .. } = &mut entry.structure {
            if filter.covering == "j" {
                filter.provider =
                    syn::parse_quote!(@other_conservative_filter as OtherConservativeFilter);
            }
        }
    }
    different_type.structures.declare(&[syn::parse_quote!(
        other_conservative_filter = OtherConservativeFilter { reads [membership], build inferred };
    )]).unwrap();
    assert_eq!(
        ir::contract::check(&physical, &different_type).unwrap().join_filters["l"].len(),
        2
    );
}

#[test]
fn filter_build_versions_and_key_layouts_remain_distinct() {
    let (physical, versions) = repeated_filter_plan(true, false);
    assert_eq!(
        ir::contract::check(&physical, &versions).unwrap().join_filters["l"].len(),
        2
    );
    let (physical, layouts) = repeated_filter_plan(false, true);
    let facts = ir::contract::check(&physical, &layouts).unwrap();
    assert_eq!(facts.join_filters["l"].len(), 2);
    assert_eq!(
        facts.join_filters["l"]
            .iter()
            .filter(|f| f.key == syn::parse_quote!([x]))
            .count(),
        2
    );
}

#[test]
fn filters_do_not_share_across_occurrences_of_one_host() {
    let source: physical::Program = syn::parse_quote! { physical {
        relation L(a:i64,b:i64); relation R(c:i64,d:i64);
        l = pipe rename L {a -> x,b -> y};
        m = pipe rename L {a -> x,b -> y};
        r = pipe rename R {c -> x,d -> z};
        b = let @ix_b bounded [] with r as [] key [] ordered z identity [0 > 1 exact] rows where [0 discharged as [b] select (z > 1)];
        p = pipe probe first [x] l,b;
        q = pipe probe first [x] m,b;
        out = let canon union p,q; return out as answer(x,y,z);
    }};
    let (physical, selected) = cq_structure_selection::compile_with(&source, quote!(positional(L, R))).unwrap();
    let facts = ir::contract::check(&physical, &selected).unwrap();
    assert_eq!(facts.join_filters["l"].len(), 1);
    assert_eq!(facts.join_filters["m"].len(), 1);
    assert_eq!(physical, source);
}

#[test]
fn filters_preserve_distinct_scalar_key_mappings_and_markers() {
    let source: physical::Program = syn::parse_quote! { physical {
        relation L(a:i64,b:i64); relation R(c:i64,d:i64,e:i64);
        l = pipe rename L {a -> x,b -> y};
        r = pipe rename R {c -> x,d -> y,e -> z};
        b = let @ix_b bounded [] with r as [] key [] ordered y identity [0 > 1 exact] rows where [0 discharged as [b] select (y > 1)];
        q = pipe semi eager [x,y] l,b;
        j = pipe probe first [x,y] q,b;
        out = let canon project j keep {x,y,z}; return out as answer(x,y,z);
    }};
    // Keep a payload demand so the build records an enumerable HashIndex,
    // rather than membership-only HashSet storage.
    let (physical, selected) = cq_structure_selection::compile_with(&source, quote!(positional(L, R))).unwrap();
    let facts = ir::contract::check(&physical, &selected).unwrap();
    let filters = &facts.join_filters["l"];
    assert_eq!(filters.len(), 2);
    assert_ne!(filters[0].key, filters[1].key);
    assert_ne!(filters[0].marker, filters[1].marker);
}

fn block_source() -> physical::Program {
    syn::parse_quote! { physical {
        relation R(a: OpaqueAlias [17], b: OtherSpelling [17]);
        r = pipe rename R { a -> x, b -> y };
        p = pipe @ix_p bounded [] with r as [] key [] ordered x identity [0 >= 3 exact] rows where [0 discharged as [p] select (x >= 3)];
        g = pipe guard p if (opaque(y));
        v = pipe bind g with value: u64 = (compute(x));
        out = let canon project v keep {x, value};
        return out as answer(x, value);
    }}
}

fn block_advice() -> proc_macro2::TokenStream {
    quote!(blocks(R {
        block_rows 1024; summary none;
        columns [a: bytes u64, b: plain u64];
    }))
}

#[test]
fn blocks_are_authored_complete_printable_and_preserve_physical() {
    let source = block_source();
    let ordinary = cq_structure_selection::compile(&source).unwrap();
    assert_eq!(ordinary.encoded, Default::default());
    let (physical, target) = cq_structure_selection::compile_with(&source, block_advice()).unwrap();
    cq_structure_selection::check(&physical, &target).unwrap();
    assert_eq!(physical, source);
    assert_eq!(parse_annotations(&physical, target.to_token_stream()), target);
    let facts = ir::contract::check(&physical, &target).unwrap();
    for result in ["r", "p", "g", "v", "out"] {
        assert!(matches!(facts.repr[result], ir::Repr::Positions { .. }));
    }
    let blocks = &target.encoded.blocks;
    assert_eq!(blocks.scans["r"].columns.len(), 2);
    assert_eq!(blocks.predicates["p"].strategy, ir::blocks::Strategy::Window);
    assert_eq!(blocks.reads["g"].fields.keys().map(String::as_str).collect::<Vec<_>>(), ["y"]);
    assert_eq!(blocks.reads["v"].fields.keys().map(String::as_str).collect::<Vec<_>>(), ["x"]);
    assert_eq!(blocks.reads["canon:out"].purpose, ir::encoded::ReadPurpose::PreserveCarrier);
    assert_eq!(blocks.reads["canon:out"].fields["x"].action, ir::blocks::ReadAction::Ordinal);
}

#[test]
fn blocks_author_exact_summary_levels_and_source_vector_geometry() {
    use ir::{blocks as b, encoded::BufferKind};
    for (spelling, summary, prune, buffer) in [
        ("none", b::Summary::None, b::Prune::None, None),
        ("minmax", b::Summary::BlockMinMax, b::Prune::BlockMinMax, Some(BufferKind::BlockSummaries)),
        ("vector_minmax", b::Summary::VectorMinMax, b::Prune::VectorMinMax, Some(BufferKind::VectorSummaries)),
    ] {
        let summary_token = syn::Ident::new(spelling, proc_macro2::Span::call_site());
        let source = block_source();
        let (physical, target) = cq_structure_selection::compile_with(&source, quote!(blocks(R {
            block_rows 2048; summary #summary_token;
            columns [a: bytes u64, b: plain u64];
        }))).unwrap();
        assert_eq!(physical, source);
        let blocks = &target.encoded.blocks;
        let binding = &blocks.sources[&blocks.scans["r"].source];
        assert_eq!((binding.block_rows, binding.vector_rows, binding.summary), (2048, 1024, summary));
        assert_eq!(blocks.predicates["p"].prune, prune);
        for column in binding.columns.values() {
            let mut expected = std::collections::BTreeSet::from([BufferKind::Payload, BufferKind::Headers]);
            expected.extend(buffer);
            assert_eq!(target.encoded.obligations.declarations[&column.declaration].buffers, expected);
        }
        let parsed = parse_annotations(&physical, target.to_token_stream());
        assert_eq!(parsed, target);
        ir::contract::check(&physical, &parsed).unwrap();
    }
}

#[test]
fn blocks_selection_rejects_column_free_predicate_leaves() {
    for condition in [
        quote!(1 < 2),
        quote!(x >= 3, 1 < 2),
        quote!((x >= 3) or (1 < 2)),
        quote!((x >= 3 and ((y < 9) or (1 < 2)))),
        quote!(x >= 3, 1 between 0 and y),
        quote!(x >= 3, 1 in {1, 2}),
    ] {
        let source: physical::Program = syn::parse2(quote! { physical {
            relation R(a: Alias [17], b: Alias [17]);
            r = pipe rename R { a -> x, b -> y };
            p = pipe select r if (#condition);
            return canon p as answer(x,y);
        }}).unwrap();
        cq_structure_selection::compile(&source).unwrap();
        assert!(cq_structure_selection::compile_with(&source, block_advice()).is_err());
    }
}

#[test]
fn blocks_checker_rejects_column_free_leaf_in_otherwise_valid_formula() {
    let source: physical::Program = syn::parse_quote! { physical {
        relation R(a: Alias [17], b: Alias [17]);
        r = pipe rename R { a -> x, b -> y };
        p = pipe select r if (x != 3);
        return canon p as answer(x,y);
    }};
    let (mut physical, target) = cq_structure_selection::compile_with(&source, block_advice()).unwrap();
    let physical::Operator::Select(select) = &mut physical.program.definitions[1].operator else { unreachable!() };
    select.condition = syn::parse_quote!(x != 3, 1 != 2);
    assert!(ir::contract::check(&physical, &target).is_err());
}

#[test]
fn blocks_retained_canonical_rows_reject_distinct_without_comparator() {
    let (physical, mut target) = cq_structure_selection::compile_with(&block_source(), block_advice()).unwrap();
    target.structures.providers.declarations.iter_mut()
        .find(|provider| provider.token == "sort").unwrap().facts.reads
        .retain(|capability| *capability != ir::Capability::ComparatorRows);
    assert!(ir::contract::check(&physical, &target).is_err());
}

#[test]
fn blocks_reject_partial_schema_and_unknown_hosts_without_type_recognition() {
    for advice in [
        quote!(blocks(R { block_rows 1024; summary none; columns [a: bytes u64]; })),
        quote!(blocks(Other { block_rows 1024; summary none; columns [a: bytes u64, b: plain u64]; })),
        quote!(blocks(R { block_rows 0; summary none; columns [a: bytes u64, b: plain u64]; })),
    ] {
        assert!(cq_structure_selection::compile_with(&block_source(), advice).is_err());
    }
    let mut source = block_source();
    source.program.declarations[0].columns[0].ty = syn::parse_quote!(UnrelatedRustTokens);
    let (_, selected) = cq_structure_selection::compile_with(&source, block_advice()).unwrap();
    assert_eq!(selected.encoded.blocks.sources.values().next().unwrap().columns["a"].logical, physical::syntax::LogicalTypeId(17));
}

#[test]
fn blocks_keep_exact_disjunction_and_cross_column_predicates() {
    for condition in [
        quote!(x != 3),
        quote!(x < y),
        quote!((x < 3 and y > 9) or (x > 7 and y < 2)),
    ] {
        let source: physical::Program = syn::parse2(quote! { physical {
            relation R(a: Alias [17], b: Alias [17]);
            r = pipe rename R { a -> x, b -> y };
            p = pipe select r if (#condition);
            return canon p as answer(x,y);
        }}).unwrap();
        let (physical, target) = cq_structure_selection::compile_with(&source, block_advice()).unwrap();
        assert_eq!(physical, source);
        let predicate = &target.encoded.blocks.predicates["p"];
        assert_eq!(predicate.strategy, ir::blocks::Strategy::Formula);
        assert_eq!(predicate.test, ir::blocks::Test::DecodeCodes);
        assert_eq!(predicate.prune, ir::blocks::Prune::None);
        let mut forged = target.clone();
        forged.encoded.blocks.predicates.get_mut("p").unwrap().strategy = ir::blocks::Strategy::Point;
        assert!(ir::contract::check(&physical, &forged).is_err());
        let mut forged = target.clone();
        forged.encoded.blocks.predicates.get_mut("p").unwrap().test = ir::blocks::Test::Encoded;
        assert!(ir::contract::check(&physical, &forged).is_err());
    }
}

#[test]
fn blocks_canonical_key_demand_cannot_be_replaced_by_positions() {
    let (physical, mut target) = cq_structure_selection::compile_with(&block_source(), block_advice()).unwrap();
    target.encoded.blocks.reads.get_mut("canon:out").unwrap().fields.clear();
    assert!(ir::contract::check(&physical, &target).is_err());
    let (physical, mut target) = cq_structure_selection::compile_with(&block_source(), block_advice()).unwrap();
    target.encoded.blocks.reads.get_mut("v").unwrap().fields.get_mut("x").unwrap().action = ir::blocks::ReadAction::BorrowedScoped;
    assert!(ir::contract::check(&physical, &target).is_err());
}

#[test]
fn blocks_join_and_index_boundaries_reject_before_printing() {
    let source: physical::Program = syn::parse_quote! { physical {
        relation R(a: Alias [17], b: Alias [17]);
        relation S(c: Alias [17]);
        r = pipe rename R {a -> x, b -> y};
        s = let rename S {c -> x};
        j = pipe probe first [x] r,s;
        return canon j as answer(x,y);
    }};
    cq_structure_selection::compile(&source).unwrap();
    assert!(cq_structure_selection::compile_with(&source, block_advice()).is_err());
    // A forged target with complete source declarations still fails the language
    // checker: changing the consumer is not a printer fallback.
    let mut target = cq_structure_selection::compile(&source).unwrap();
    let (_, selected) = cq_structure_selection::compile_with(&block_source(), block_advice()).unwrap();
    target.encoded = selected.encoded;
    target.encoded.blocks.predicates.clear();
    target.encoded.blocks.reads.clear();
    target.structures.entries.push(syn::parse_quote!(
        r repr = positions { R lineage { x -> a, y -> b } } owned [];
    ));
    assert!(ir::contract::check(&source, &target).is_err());
}

#[test]
fn blocks_base_group_keys_and_aggregates_reject_before_printing() {
    for (group, head) in [
        (quote!(group valuations by [x] { n: usize = count(); }), quote!(answer(x,n))),
        (quote!(group valuations by [] { n: u64 = sum(y); }), quote!(answer(n))),
    ] {
        let source: physical::Program = syn::parse2(quote! { physical {
            relation R(a: Alias [17], b: Alias [17]);
            r = pipe rename R {a -> x, b -> y};
            valuations = let canon project r keep {x,y};
            grouped = pipe #group;
            return dedup grouped as #head;
        }}).unwrap();
        cq_structure_selection::compile(&source).unwrap();
        assert!(cq_structure_selection::compile_with(&source, block_advice()).is_err());
    }
}

#[test]
fn blocks_groups_accept_owned_computed_operands() {
    let source: physical::Program = syn::parse_quote! { physical {
        relation R(a: Alias [17], b: Alias [17]);
        r = pipe rename R {a -> x, b -> y};
        v = pipe bind r with value: u64 = (compute(x));
        valuations = let canon project v keep {x,y,value};
        grouped = pipe group valuations by [] { total: u64 = sum(value); };
        return grouped as answer(total);
    }};
    let (physical, selected) = cq_structure_selection::compile_with(&source, block_advice()).unwrap();
    cq_structure_selection::check(&physical, &selected).unwrap();
    assert_eq!(selected.encoded.blocks.reads["v"].fields.len(), 1);
    assert!(!selected.encoded.blocks.reads.contains_key("grouped"));
}

#[test]
fn blocks_restricted_source_literals_reject_before_printing() {
    let source: physical::Program = syn::parse_quote! { physical {
        relation R(a: Alias [17], b: Alias [17]);
        r = let canon rename R {a -> x} constants {b = 7};
        return r as answer(x);
    }};
    cq_structure_selection::compile(&source).unwrap();
    assert!(cq_structure_selection::compile_with(&source, block_advice()).is_err());
}

#[test]
fn blocks_external_consumer_preserves_witness_values_and_owned_computations() {
    let source: physical::Program = syn::parse_quote! { physical {
        relation R(a: Alias [17], b: Alias [17]);
        capture { let group: u64 = 0; }
        r = pipe rename R {a -> x, b -> y};
        v = pipe bind r with value: u64 = (compute(y));
        out = let canon project v keep {x,y,value};
        return out as rows(group,x,y,value);
    }};
    let demand = ir::OutputConsumer {
        original_consumer: "aggregate".into(),
        head: ["group", "x", "y", "value"].map(String::from).into(),
        value_reads: ["group", "value"].map(String::from).into(),
    };
    let (physical, selected) = cq_structure_selection::compile_with_consumer(&source, block_advice(), Some(&demand)).unwrap();
    assert_eq!(physical, source);
    assert!(physical.program.consumer_canonical.is_none());
    let reads = &selected.encoded.blocks.reads;
    assert!(!reads.contains_key("rows"));
    let witnesses = &reads["output:rows:carrier"];
    assert_eq!(witnesses.purpose, ir::encoded::ReadPurpose::PreserveCarrier);
    assert_eq!(witnesses.consumer, ir::encoded::Consumer::Relational("aggregate".into()));
    assert_eq!(witnesses.fields.keys().map(String::as_str).collect::<Vec<_>>(), ["x", "y"]);
    assert_eq!(witnesses.fields["x"].action, ir::blocks::ReadAction::Ordinal);
    let logical = &reads["output:rows:read"];
    assert_eq!(logical.purpose, ir::encoded::ReadPurpose::OpaqueRustRead);
    assert_eq!(logical.consumer, ir::encoded::Consumer::OpaqueRust("aggregate".into()));
    assert!(logical.fields.is_empty());
    assert_eq!(reads["v"].fields.keys().map(String::as_str).collect::<Vec<_>>(), ["y"]);
    assert_eq!(parse_annotations(&physical, selected.to_token_stream()), selected);

    // Reading a base key requires a borrowing contract, not an ordinal
    // substitution or an owned temporary passed to a borrowed-value consumer.
    let mut reads_key = demand.clone();
    reads_key.value_reads.push("x".into());
    assert!(cq_structure_selection::compile_with_consumer(&source, block_advice(), Some(&reads_key)).is_err());
    let mut forged = selected.clone();
    forged.consumer = Some(reads_key);
    assert!(ir::contract::check(&physical, &forged).is_err());
}
