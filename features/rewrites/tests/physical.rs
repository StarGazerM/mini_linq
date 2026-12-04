use cq_lang_physical::{self as ir, Choice, Mode, Operator};
use cq_rewrite_passes::{canon_prefixes, lazy_semijoins, merge_joins, smallest_intersections};
use cq_testkit::{PassCase, SCENARIOS, Scenario, semantics};
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};

#[test]
fn cartesian_let_operands_use_whole_relation_reads() {
    use std::collections::HashSet;
    let r0 = [(1,), (2,)];
    let r1 = [(3, 4), (5, 6)];
    cq_storage::counters::reset();
    let built: HashSet<_> = ::mini_linq::compile! {
        pipeline { physical = [::cq_rewrites::build_host_reads]; }
        struct BuiltCartesian;
        relation r0(c0: i32); relation r1(c0: i32, c1: i32);
        relation answer(c0: i32, c1: i32);
        answer(v0, v2) :- r0(v0), r1(v1, v2);
    }
    .collect();
    assert_eq!(cq_storage::counters::snapshot().index_builds, 0);
    let fine: HashSet<_> = ::mini_linq::compile! {
        pipeline { plan = ::cq_planners::order(written, fine); }
        struct FineCartesian;
        relation r0(c0: i32); relation r1(c0: i32, c1: i32);
        relation answer(c0: i32, c1: i32);
        answer(v0, v2) :- r0(v0), r1(v1, v2);
    }
    .collect();
    let expected = HashSet::from([(&1, &4), (&1, &6), (&2, &4), (&2, &6)]);
    assert_eq!(built, expected);
    assert_eq!(fine, expected);
    // Fine splitting may rejoin on v1; only zero-column indexes are forbidden.
    assert!(cq_storage::counters::operators().iter().all(|operator| {
        operator.label.kind != "INDEX_BUILD" || !operator.label.key.is_empty()
    }));
}

type Rewrite = fn(&ir::Program, TokenStream) -> syn::Result<ir::Program>;

fn scenario(name: &str) -> &'static Scenario {
    SCENARIOS.iter().find(|s| s.name == name).unwrap()
}

fn altered_head(p: &ir::Program) -> ir::Program {
    let mut p = p.clone();
    p.program.head.args = p.program.head.args.into_iter().rev().collect();
    p
}

fn unknown_key(p: &ir::Program) -> ir::Program {
    let mut p = p.clone();
    let key = p
        .program
        .definitions
        .iter_mut()
        .find_map(|d| match &mut d.operator {
            Operator::Probe(_, k) | Operator::Merge(_, k) | Operator::Semi(_, k) => Some(k),
            _ => None,
        })
        .unwrap();
    let unbound: syn::Ident = syn::parse_quote!(unbound);
    key.columns = [unbound].into_iter().collect();
    p
}

fn conform(source: ir::Program, expected: &str, rewrite: Rewrite, case_name: &str) {
    let case = scenario(case_name).case().unwrap();
    PassCase {
        source,
        expected_next: Some(syn::parse_str::<ir::Program>(expected).unwrap()),
        compile: Box::new(move |p| rewrite(p, TokenStream::new())),
        check: Box::new(ir::check_rewrite),
        mutations: vec![Box::new(altered_head), Box::new(unknown_key)],
        answers: Some(Box::new(|p, db| {
            semantics::evaluate_ra(&cq_physical_lowering::erase(p), db).output
        })),
    }
    .run(Some(case))
    .unwrap();
}

#[test]
fn named_smallest_projects_lookup_keys_and_preserves_full_expansions() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation L(a:i32); relation R(a:i32,x:i32);
        relation S(a:i32,x:i32,z:i32); relation T(a:i32,x:i32,w:i32);
        l = pipe rename L {a -> a};
        r = pipe rename R {a -> a,x -> x};
        candidate = pipe probe first [a] l,r;
        s = pipe rename S {a -> a,x -> x,z -> z};
        check_s = pipe semi eager [a,x] candidate,s;
        t = pipe rename T {a -> a,x -> x,w -> w};
        check_t = pipe semi eager [a,x] check_s,t;
        expand_s = pipe probe first [a,x] check_t,s;
        out = let canon probe first [a,x] expand_s,t;
        return out as answer(a,x,z,w);
    });
    assert_eq!(smallest_intersections(&source, quote!()).unwrap(), source);
    let target = smallest_intersections(&source, quote!(smallest(r, s, t))).unwrap();
    ir::check_rewrite(&source, &target).unwrap();
    let facts = ir::contract::check(&target).unwrap();
    assert_eq!(ir::candidate_prefixes(&target, &facts)[0].sides.len(), 3);
    cq_structure_selection::compile(&target).unwrap();
    assert_eq!(
        smallest_intersections(&target, quote!(smallest(r, s, t))).unwrap(),
        target
    );
    for name in ["expand_s", "out"] {
        assert_eq!(
            source
                .program
                .definitions
                .iter()
                .find(|d| d.name == name)
                .unwrap(),
            target
                .program
                .definitions
                .iter()
                .find(|d| d.name == name)
                .unwrap(),
        );
    }
    let mut wrong_provider = target.clone();
    let projection = wrong_provider
        .program
        .definitions
        .iter_mut()
        .find_map(|d| {
            if let Operator::Project(project) = &mut d.operator {
                Some(project)
            } else {
                None
            }
        })
        .unwrap();
    projection.input = syn::parse_quote!(r);
    ir::contract::check(&wrong_provider).unwrap();
    assert!(ir::check_rewrite(&source, &wrong_provider).is_err());
}

#[test]
fn merge_output_is_pinned_and_named_selection_is_exact() {
    let source = scenario("intersection").parse_physical().unwrap();
    let expected = include_str!("fixtures/merge.physical");
    conform(source.clone(), expected, merge_joins, "intersection");
    for args in [quote!(all), quote!(r2), quote!(r2,), quote!(r#r2)] {
        assert_eq!(
            merge_joins(&source, args).unwrap(),
            syn::parse_str::<ir::Program>(expected).unwrap()
        );
    }
    for args in [
        quote!(missing),
        quote!(r0),
        quote!(r2, r2),
        quote!(all, r2),
        quote!(r2 => X),
    ] {
        assert!(merge_joins(&source, args).is_err());
    }
    let source = scenario("fine_triangle").parse_physical().unwrap();
    assert_eq!(merge_joins(&source, quote!(all)).unwrap(), source);
    assert!(merge_joins(&source, quote!(r2)).is_err());
}

#[test]
fn merge_preserves_retention_and_allows_same_key_stream_chains() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation L(a:i32); relation R(a:i32); relation S(a:i32);
        l = let rename L {a -> x}; r = let rename R {a -> x};
        s = let rename S {a -> x};
        j = pipe probe first [x] l,r;
        k = let canon probe first [x] j,s; return k as answer(x);
    });
    let expected: ir::Program = syn::parse_quote!(physical {
        relation L(a:i32); relation R(a:i32); relation S(a:i32);
        l = let rename L {a -> x}; r = let rename R {a -> x};
        s = let rename S {a -> x};
        j = pipe merge [x] l,r;
        k = let canon merge [x] j,s; return k as answer(x);
    });
    assert_eq!(merge_joins(&source, quote!(all)).unwrap(), expected);
    let mut only_j = source.clone();
    only_j.program.definitions[3] = expected.program.definitions[3].clone();
    assert_eq!(merge_joins(&source, quote!(j)).unwrap(), only_j);
    assert!(merge_joins(&source, quote!(k)).is_err());
    let selected = cq_structure_selection::compile(&expected).unwrap();
    cq_testkit::structures::contract::check(&expected, &selected).unwrap();
}

#[test]
fn canon_output_is_pinned_and_existing_boundaries_are_preserved() {
    let source = scenario("fine_triangle").parse_physical().unwrap();
    let expected = include_str!("fixtures/canon.physical");
    conform(source.clone(), expected, canon_prefixes, "fine_triangle");
    assert_eq!(
        canon_prefixes(&source, quote!(r1)).unwrap(),
        syn::parse_str::<ir::Program>(expected).unwrap()
    );
    assert!(canon_prefixes(&source, quote!(r7)).is_err());
    let target = canon_prefixes(&source, quote!()).unwrap();
    assert_eq!(canon_prefixes(&target, quote!()).unwrap(), target);
    assert_eq!(target.program.definitions[7], source.program.definitions[7]);
}

#[test]
fn canon_avoids_projection_that_preserves_an_inferred_key() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation R(a:i32); r = let rename R {a -> x};
        b = pipe bind r with y:i32 = (*x + 1);
        p = pipe project b keep {x}; return p as answer(x);
    });
    assert_eq!(canon_prefixes(&source, quote!()).unwrap(), source);
    assert_eq!(canon_prefixes(&source, quote!(p)).unwrap(), source);
    cq_structure_selection::compile(&source).unwrap();
}

#[test]
fn canon_prefixes_propagates_new_boundaries_before_later_decisions() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation R(a:i32,b:i32,c:i32);
        r = pipe rename R {a -> x,b -> y,c -> z};
        p = pipe project r keep {x,y};
        b = pipe bind p with extra:i32 = (*x + 1);
        q = pipe project b keep {x,y};
        return canon q as answer(x,y);
    });
    let target = canon_prefixes(&source, quote!(all)).unwrap();
    assert!(target.program.definitions[1].canon.is_some());
    assert!(target.program.definitions[3].canon.is_none());
}

#[test]
fn canonical_projects_preserves_needed_upstream_union_boundary() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation R(a:i32);
        r = let rename R {a -> x};
        copy = pipe project r keep {x};
        combined = let canon union r,copy;
        projected = pipe project combined keep {x};
        return projected as answer(x);
    });
    let target = cq_testkit::rewrites::canonical_projects(&source).unwrap();
    assert_eq!(target, source);
    ir::contract::check(&target).unwrap();
}

#[test]
fn canon_records_the_choice_without_classifying_column_types() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation R(a:i32,b:f64,c:i32);
        r = pipe rename R {a -> x,b -> y,c -> z};
        p = pipe project r keep {x,y};
        q = let canon project p keep {x}; return q as answer(x);
    });
    let mut expected = source.clone();
    expected.program.definitions[1].canon = Some(Default::default());
    expected.program.definitions[1].mode = syn::parse_quote!(let);
    assert_eq!(canon_prefixes(&source, quote!(all)).unwrap(), expected);
    assert_eq!(canon_prefixes(&source, quote!(p)).unwrap(), expected);
}

#[test]
fn smallest_output_is_pinned_for_adjacent_and_hoisted_corpus_pairs() {
    let source: ir::Program = syn::parse_str(include_str!("fixtures/adjacent.physical")).unwrap();
    conform(
        source.clone(),
        include_str!("fixtures/smallest.physical"),
        smallest_intersections,
        "fine_triangle",
    );
    let expected = smallest_intersections(&source, quote!(r4)).unwrap();
    assert_eq!(
        expected,
        smallest_intersections(&source, quote!(all)).unwrap()
    );
    let source = scenario("fine_triangle").parse_physical().unwrap();
    let expected = include_str!("fixtures/smallest_hoisted.physical");
    conform(
        source.clone(),
        expected,
        smallest_intersections,
        "fine_triangle",
    );
    let target = syn::parse_str::<ir::Program>(expected).unwrap();
    for args in [quote!(), quote!(all), quote!(r4), quote!(r#r4)] {
        assert_eq!(smallest_intersections(&source, args).unwrap(), target);
    }
    assert_eq!(smallest_intersections(&target, quote!()).unwrap(), target);
    for args in [quote!(r2), quote!(r6), quote!(missing)] {
        assert!(smallest_intersections(&source, args).is_err());
    }
}

#[test]
fn smallest_three_way_definition_advice_is_exact_and_checked() {
    let source: ir::Program = syn::parse_str(include_str!("fixtures/three_way.physical")).unwrap();
    let expected: ir::Program =
        syn::parse_str(include_str!("fixtures/three_way_smallest.physical")).unwrap();
    for args in [
        quote!(),
        quote!(all),
        quote!(candidate),
        quote!(smallest(r, s, t)),
        quote!(smallest(t, r#r, s)),
    ] {
        let target = smallest_intersections(&source, args.clone()).unwrap();
        assert_eq!(target, expected);
        assert_eq!(smallest_intersections(&target, args).unwrap(), target);
        ir::check_rewrite(&source, &target).unwrap();
        let facts = ir::contract::check(&target).unwrap();
        let candidates = ir::candidate_prefixes(&target, &facts);
        assert_eq!(candidates.len(), 1);
        assert_eq!(
            candidates[0].sides,
            vec![
                ("r".into(), vec!["a".into()]),
                ("s".into(), vec!["a".into()]),
                ("t".into(), vec!["a".into()]),
            ]
        );
        let selected = cq_structure_selection::compile(&target).unwrap();
        cq_testkit::structures::contract::check(&target, &selected).unwrap();
    }
    // The rewrite neither infers nor alters Rust representations.
    let opaque: ir::Program =
        syn::parse_str(&include_str!("fixtures/three_way.physical").replace("i32", "OpaqueColumn"))
            .unwrap();
    assert!(smallest_intersections(&opaque, quote!(smallest(r, s, t))).is_ok());
    assert!(!source.program.definitions.iter().any(|definition| matches!(
        &definition.operator, Operator::Probe(_, key) if matches!(key.choice, Some(Choice::Smallest(_)))
    )));
}

#[test]
fn smallest_definition_advice_rejects_missing_and_inadmissible_sites() {
    let source: ir::Program = syn::parse_str(include_str!("fixtures/three_way.physical")).unwrap();
    for args in [
        quote!(smallest()),
        quote!(smallest(r)),
        quote!(smallest(r, r)),
        quote!(smallest(r, s)),
        quote!(smallest(r, s, t_missing)),
        quote!(smallest(r, s, missing)),
        quote!(smallest(l, r, s, t)),
        quote!(smallest(r, s, t), smallest(t, s, r)),
        quote!(smallest(r, s, t), candidate),
        quote!(smallest(R, S, T)),
    ] {
        assert!(smallest_intersections(&source, args).is_err());
    }
    for index in [2, 4] {
        let mut blocked = source.clone();
        // An intermediate materialization/canon ends the admissible chain.
        blocked.program.definitions[index].canon = Some(Default::default());
        blocked.program.definitions[index].mode = Mode::Let(Default::default());
        assert!(smallest_intersections(&blocked, quote!(smallest(r, s, t))).is_err());
    }
    let mut ambiguous = source.clone();
    // Independent sites with equal relation contents retain distinct definition names.
    let mut other = source.clone();
    for definition in &mut other.program.definitions {
        definition.name = quote::format_ident!("{}_other", definition.name);
        if let Operator::Probe(_, key) | Operator::Semi(_, key) = &mut definition.operator {
            key.left = quote::format_ident!("{}_other", key.left);
            key.right = quote::format_ident!("{}_other", key.right);
        }
    }
    ambiguous
        .program
        .definitions
        .extend(other.program.definitions);
    // A union keeps both independently named sites live.
    let union: ir::Program = syn::parse_quote!(physical {
        relation X(a:i32,v:i32);
        result = pipe rename X {a -> a,v -> v};
        result_other = pipe rename X {a -> a,v -> v};
        both = let canon union result,result_other;
        return both as answer(a,v);
    });
    ambiguous
        .program
        .definitions
        .push(union.program.definitions[2].clone());
    ambiguous.program.returned = syn::parse_quote!(both);
    ir::contract::check(&ambiguous).unwrap();
    assert!(
        smallest_intersections(&ambiguous, quote!(smallest(r, s, t))).is_ok()
    );
}

#[test]
fn smallest_rejects_mutations_of_its_local_premises() {
    let source: ir::Program = syn::parse_str(include_str!("fixtures/adjacent.physical")).unwrap();
    let target = smallest_intersections(&source, quote!()).unwrap();
    for mutate in [0, 1, 2] {
        let mut invalid = target.clone();
        match mutate {
            0 => {
                invalid.program.definitions[5].canon = Some(Default::default());
                invalid.program.definitions[5].mode = Mode::Let(Default::default());
            }
            1 => invalid.program.definitions[5].mode = Mode::Let(Default::default()),
            _ => {
                invalid.program.definitions.swap(2, 6);
            }
        }
        assert!(ir::check_rewrite(&source, &invalid).is_err());
    }
    let structures = cq_structure_selection::compile(&target).unwrap();
    cq_testkit::structures::contract::check(&target, &structures).unwrap();
}

#[test]
fn smallest_hoists_relational_dependency_chains_in_order() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation L(a:i32,b:i32); relation R(b:i32,c:i32); relation S(a:i32,c:i32);
        l = pipe rename L {a -> a,b -> b};
        r = let rename R {b -> b,c -> c};
        candidate = pipe probe first [b] l,r;
        s0 = pipe rename S {a -> a,c -> c};
        s1 = pipe point select s0 if (a = 1);
        s2 = pipe @s2_idx bounded [] with s1 as [] key [] ordered c identity [0 >= 0 exact] rows where [0 discharged as [s2] select (c >= 0)];
        s = let project s2 keep {a,c};
        checked = let canon semi eager [a,c] candidate,s;
        return checked as answer(a,b,c);
    });
    let expected: ir::Program = syn::parse_quote!(physical {
        relation L(a:i32,b:i32); relation R(b:i32,c:i32); relation S(a:i32,c:i32);
        l = pipe rename L {a -> a,b -> b};
        r = let rename R {b -> b,c -> c};
        s0 = pipe rename S {a -> a,c -> c};
        s1 = pipe point select s0 if (a = 1);
        s2 = pipe @s2_idx bounded [] with s1 as [] key [] ordered c identity [0 >= 0 exact] rows where [0 discharged as [s2] select (c >= 0)];
        s = let project s2 keep {a,c};
        candidate = pipe probe smallest [b] l,r;
        checked = let canon semi eager [a,c] candidate,s;
        return checked as answer(a,b,c);
    });
    let target = smallest_intersections(&source, quote!(candidate)).unwrap();
    assert_eq!(target, expected);
    assert_eq!(smallest_intersections(&target, quote!()).unwrap(), target);
    ir::check_rewrite(&source, &target).unwrap();
    cq_structure_selection::compile(&target).unwrap();
    let database: cq_testkit::Database = [
        ("L".into(), [vec![1, 10], vec![2, 20]].into_iter().collect()),
        (
            "R".into(),
            [vec![10, 3], vec![10, -1], vec![20, 4]]
                .into_iter()
                .collect(),
        ),
        (
            "S".into(),
            [vec![1, 3], vec![1, -1], vec![2, 4]].into_iter().collect(),
        ),
    ]
    .into_iter()
    .collect();
    let source_ra = cq_physical_lowering::erase(&source);
    let target_ra = cq_physical_lowering::erase(&target);
    cq_testkit::ra::check_rewrite(&source_ra, &target_ra).unwrap();
    assert_eq!(
        semantics::evaluate_ra(&source_ra, &database).output,
        semantics::evaluate_ra(&target_ra, &database).output
    );
    assert_eq!(
        semantics::evaluate_ra(&target_ra, &database).output,
        cq_testkit::Rows::from([vec![1, 10, 3]])
    );
}

#[test]
fn smallest_visits_independent_pairs_hoisted_before_the_current_candidate() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation L(a:i32,b:i32); relation R(b:i32,c:i32); relation S(a:i32,c:i32);
        relation U(d:i32,e:i32); relation V(e:i32,f:i32); relation W(d:i32,f:i32);
        l = pipe rename L {a -> a,b -> b}; r = pipe rename R {b -> b,c -> c};
        u = pipe rename U {d -> d,e -> e}; v = pipe rename V {e -> e,f -> f};
        candidate = pipe probe first [b] l,r;
        inner = pipe probe first [e] u,v;
        w = pipe rename W {d -> d,f -> f};
        inner_checked = let probe first [d,f] inner,w;
        s = pipe rename S {a -> a,c -> c};
        checked = pipe probe first [a,c] candidate,s;
        out = let canon probe first [] checked,inner_checked;
        return out as answer(a,b,c,d,e,f);
    });
    let expected: ir::Program = syn::parse_quote!(physical {
        relation L(a:i32,b:i32); relation R(b:i32,c:i32); relation S(a:i32,c:i32);
        relation U(d:i32,e:i32); relation V(e:i32,f:i32); relation W(d:i32,f:i32);
        l = pipe rename L {a -> a,b -> b}; r = pipe rename R {b -> b,c -> c};
        u = pipe rename U {d -> d,e -> e}; v = pipe rename V {e -> e,f -> f};
        w = pipe rename W {d -> d,f -> f};
        inner = pipe probe smallest [e] u,v;
        inner_checked = let probe first [d,f] inner,w;
        s = pipe rename S {a -> a,c -> c};
        candidate = pipe probe smallest [b] l,r;
        checked = pipe probe first [a,c] candidate,s;
        out = let canon probe first [] checked,inner_checked;
        return out as answer(a,b,c,d,e,f);
    });
    let target = smallest_intersections(&source, quote!(all)).unwrap();
    assert_eq!(target, expected);
    assert_eq!(
        smallest_intersections(&source, quote!(candidate, inner)).unwrap(),
        target
    );
    assert_eq!(
        smallest_intersections(
            &source,
            quote!(smallest(r, s), smallest(v, w))
        )
        .unwrap(),
        target
    );
    assert_eq!(smallest_intersections(&target, quote!()).unwrap(), target);
    ir::check_rewrite(&source, &target).unwrap();
    cq_structure_selection::compile(&target).unwrap();
    let named = smallest_intersections(&source, quote!(candidate)).unwrap();
    assert!(named.program.definitions.iter().any(|d| d.name == "inner"
        && matches!(&d.operator, Operator::Probe(_, k) if matches!(k.choice, Some(Choice::First(_))))));
    assert_eq!(
        smallest_intersections(&source, quote!(smallest(s, r))).unwrap(),
        named
    );
}

#[test]
fn smallest_never_moves_interposed_rust_guards_or_bindings() {
    let sources: [ir::Program; 2] = [
        syn::parse_quote!(physical {
            relation L(a:i32,b:i32); relation R(b:i32,c:i32); relation S(a:i32,c:i32);
            l = pipe rename L {a -> a,b -> b}; r = pipe rename R {b -> b,c -> c};
            candidate = pipe probe first [b] l,r;
            s0 = pipe rename S {a -> a,c -> c};
            s = let guard s0 if (opaque(a,c));
            checked = let canon probe first [a,c] candidate,s;
            return checked as answer(a,b,c);
        }),
        syn::parse_quote!(physical {
            relation L(a:i32,b:i32); relation R(b:i32,c:i32); relation S(a:i32,c:i32);
            l = pipe rename L {a -> a,b -> b}; r = pipe rename R {b -> b,c -> c};
            candidate = pipe probe first [b] l,r;
            s0 = pipe rename S {a -> a,c -> c};
            value = pipe bind s0 with unused:i32 = (partial(a));
            s = let project value keep {a,c};
            checked = let canon probe first [a,c] candidate,s;
            return checked as answer(a,b,c);
        }),
    ];
    for source in sources {
        let facts = ir::contract::check(&source).unwrap();
        let candidate = source
            .program
            .definitions
            .iter()
            .find(|d| d.name == "candidate")
            .unwrap();
        let checked = source
            .program
            .definitions
            .iter()
            .find(|d| d.name == "checked")
            .unwrap();
        assert!(ir::binary_intersection(candidate, checked, &facts).is_some());
        assert_eq!(smallest_intersections(&source, quote!()).unwrap(), source);
        assert!(smallest_intersections(&source, quote!(candidate)).is_err());
        assert!(smallest_intersections(&source, quote!(smallest(r, s0))).is_err());
    }
}

#[test]
fn smallest_does_not_bypass_a_candidate_consumer() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation L(a:i32,b:i32); relation R(b:i32,c:i32); relation S(a:i32,c:i32);
        l = pipe rename L {a -> a,b -> b}; r = pipe rename R {b -> b,c -> c};
        candidate = pipe probe first [b] l,r;
        projected = pipe project candidate keep {a,b,c};
        s = pipe rename S {a -> a,c -> c};
        checked = let canon probe first [a,c] projected,s;
        return checked as answer(a,b,c);
    });
    ir::contract::check(&source).unwrap();
    assert_eq!(smallest_intersections(&source, quote!()).unwrap(), source);
    assert!(smallest_intersections(&source, quote!(candidate)).is_err());
}

#[test]
fn lazy_output_is_pinned_and_retained_membership_stays_eager() {
    let source = scenario("ya_composite_reduced").parse_physical().unwrap();
    conform(
        source.clone(),
        include_str!("fixtures/lazy.physical"),
        lazy_semijoins,
        "ya_composite_reduced",
    );
    assert!(lazy_semijoins(&source, quote!(r4)).is_err());
    let target = lazy_semijoins(&source, quote!(r2)).unwrap();
    assert_eq!(target, lazy_semijoins(&source, quote!(all)).unwrap());
    cq_structure_selection::compile(&target).unwrap();
}

#[test]
fn lazy_shared_keys_change_atomically_and_payload_conflicts_are_rejected() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation R(a:i32); relation S(a:i32);
        r = pipe rename R {a -> x}; s = pipe rename S {a -> x};
        a = pipe semi eager [x] r,s; b = let canon semi eager [x] a,s;
        return b as answer(x);
    });
    assert!(lazy_semijoins(&source, quote!(a)).is_err());
    let target = lazy_semijoins(&source, quote!(a, b)).unwrap();
    assert_eq!(target, lazy_semijoins(&source, quote!()).unwrap());
    let mut invalid = target.clone();
    if let Operator::Semi(_, k) = &mut invalid.program.definitions[3].operator {
        k.choice = Some(Choice::Eager(Default::default()));
    }
    assert!(ir::check_rewrite(&source, &invalid).is_err());
    let mut conflicting = source.clone();
    conflicting.program.definitions[3] = syn::parse_quote!(b = let canon probe first [x] a,s;);
    assert_eq!(lazy_semijoins(&conflicting, quote!()).unwrap(), conflicting);
    assert!(lazy_semijoins(&conflicting, quote!(a)).is_err());
}

#[test]
fn lazy_shared_keys_are_sets_even_when_written_in_different_orders() {
    let source: ir::Program = syn::parse_quote!(physical {
        relation R(a:i32,b:i32); relation S(a:i32,b:i32);
        r = pipe rename R {a -> x,b -> y}; s = pipe rename S {a -> x,b -> y};
        a = pipe semi eager [x,y] r,s; b = let canon semi eager [y,x] a,s;
        return b as answer(x,y);
    });
    assert!(lazy_semijoins(&source, quote!(a)).is_err());
    let target = lazy_semijoins(&source, quote!(a, b)).unwrap();
    cq_structure_selection::compile(&target).unwrap();
    let mut payload = source;
    payload.program.definitions[3] = syn::parse_quote!(b = let canon probe first [y,x] a,s;);
    assert_eq!(lazy_semijoins(&payload, quote!(all)).unwrap(), payload);
}

#[test]
fn all_corpus_programs_preserve_erasure_contract_and_set_answers() {
    for scenario in SCENARIOS {
        let source = scenario.parse_physical().unwrap();
        for rewrite in [
            merge_joins,
            canon_prefixes,
            smallest_intersections,
            lazy_semijoins,
        ] {
            let target =
                rewrite(&source, quote!()).unwrap_or_else(|e| panic!("{}: {e}", scenario.name));
            ir::check_rewrite(&source, &target).unwrap();
            cq_structure_selection::compile(&target).unwrap();
            let source_ra = cq_physical_lowering::erase(&source);
            let target_ra = cq_physical_lowering::erase(&target);
            cq_testkit::ra::check_rewrite(&source_ra, &target_ra).unwrap();
            let case = scenario.case().unwrap();
            assert_eq!(
                semantics::evaluate_ra(&target_ra, &case.database()).output,
                case.expected_rows(),
                "{}",
                scenario.name
            );
            assert_eq!(rewrite(&target, quote!()).unwrap(), target);
            assert_eq!(
                syn::parse2::<ir::Program>(target.to_token_stream()).unwrap(),
                target
            );
        }
    }
}
