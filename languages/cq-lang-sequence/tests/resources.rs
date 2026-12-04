mod common;
use common::Stack as Program;
use cq_lang_sequence::{
    Analysis, DispatchShape, LevelNode, Machine, ResourceAllocation,
};
use quote::quote;

fn machine() -> Machine {
    fn node(name: &str, children: Vec<LevelNode>) -> LevelNode {
        LevelNode {
            name: syn::parse_str(name).unwrap(),
            host_rust: name == "host",
            collaborative: name == "team",
            dynamic: name == "engine",
            width: (name == "team").then_some(8),
            shared_bytes: (name == "team").then_some(1024),
            children,
        }
    }
    Machine {
        refine: None,
        root_partition: None,
        name: syn::parse_quote!(target),
        items: 3,
        key_partition_threshold: 65536,
        key_partition_cache_threshold: 6 * 1024 * 1024,
        root: node(
            "host",
            vec![node(
                "engine",
                vec![node("team", vec![node("item", vec![])])],
            )],
        ),
        // Deliberately not a target layout: the callback sees only structural facts.
        layout: Some(|shape| Ok(shape.chains.iter().map(Vec::len).sum())),
    }
}

fn lookup_program(body: proc_macro2::TokenStream, grades: proc_macro2::TokenStream) -> Program {
    syn::parse2(quote! {
        physical {
            relation L(a:u32); relation R(a:u32,b:u32);
            l = pipe rename L {a -> a};
            r = let rename R {a -> a,b -> b};
            j = let canon probe first [a] l,r;
            return j as answer(a,b);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            r = @provider as Provider [a];
            j rows = @sort as ::cq_storage::dedup::Sort; j canon = rows;
        } sequence { #body }
        graded target { #grades }
    })
    .unwrap()
}

fn shape<'a>(analysis: &'a Analysis, publication: &str) -> &'a DispatchShape {
    &analysis
        .resources
        .values()
        .find(|usage| usage.shape.publication == publication)
        .expect("recorded publication resources")
        .shape
}

fn parents(allocation: &ResourceAllocation) -> Vec<&str> {
    let ResourceAllocation::Payload { parents } = allocation else {
        panic!("expected payload allocation")
    };
    parents.iter().map(|column| column.name.as_str()).collect()
}

#[test]
fn predicates_survive_projection_without_carrying_dead_columns() {
    let program: Program = syn::parse_quote! {
        physical {
            relation L(a:u32,x:i64,dead:i64); relation R(a:u32,b:u32);
            l = pipe rename L {a -> a,x -> x,dead -> dead};
            r = let rename R {a -> a,b -> b};
            j = pipe probe first [a] l,r;
            selected = pipe select j if (x > 0);
            projected = let canon project selected keep {b};
            return projected as answer(b);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            r = @provider as Provider [a];
            projected rows = @sort as ::cq_storage::dedup::Sort; projected canon = rows;
        } sequence {
            result = store canon map projected compact selected flatten lookup r [a] rows l;
        } graded target { result at engine; }
    };
    let analysis = common::check_grading(&program, &machine()).unwrap();
    let structures =
        cq_lang_structures::contract::check(&program.physical, &program.structures).unwrap();
    let carried = cq_lang_structures::demand::carried_columns(
        &program.physical,
        &program.structures,
        &structures,
    );
    assert_eq!(carried["l"], ["a", "x"]);
    assert_eq!(carried["r"], ["a", "b"]);
    assert_eq!(carried["j"], ["b", "x"]);
    assert_eq!(carried["projected"], ["b"]);
    let shape = shape(&analysis, "result");
    assert_eq!(shape.level, ["host", "engine", "team"]);
    assert_eq!(shape.width, Some(8));
    assert_eq!(shape.chains.len(), 1);
    assert_eq!(shape.chains[0].len(), 1);
    assert_eq!(parents(&shape.chains[0][0]), ["x"]);
    let ResourceAllocation::Payload { parents } = &shape.chains[0][0] else {
        unreachable!()
    };
    assert_eq!(parents[0].types, vec![syn::parse_quote!(i64)]);
    assert!(parents[0].coded);
}

#[test]
fn every_choice_arm_contributes_in_order() {
    let program = lookup_program(
        quote! {
            result = store capacity 128 choose [
                len l < 8 => flatten lookup r [a] rows l,
                else => flatten lookup r [a] rows l
            ];
        },
        quote!(result at engine;),
    );
    let analysis = common::check_grading(&program, &machine()).unwrap();
    let shape = shape(&analysis, "result");
    assert_eq!(shape.chains.len(), 2);
    for chain in &shape.chains {
        assert_eq!(chain.len(), 1);
        assert_eq!(parents(&chain[0]), ["a"]);
    }
}

#[test]
fn fold_scope_precedes_its_input_payload_and_uses_only_the_sum_column() {
    let program = lookup_program(
        quote! {
            result = store fold sum b flatten lookup r [a] rows l;
            answer = store flatten lookup r [a] rows l;
        },
        quote!(result at engine; answer at engine;),
    );
    let analysis = common::check_grading(&program, &machine()).unwrap();
    let chain = &shape(&analysis, "result").chains[0];
    assert_eq!(chain.len(), 2);
    assert_eq!(chain[0], ResourceAllocation::Fold);
    assert!(parents(&chain[1]).is_empty());
}

#[test]
fn a_fold_inside_a_child_tile_follows_the_parent_payload() {
    let program = lookup_program(
        quote! {
            result = store flatten fold sum b tile 8 items 3 flatten lookup r [a] rows l;
            answer = store flatten lookup r [a] rows l;
        },
        quote!(result at engine; answer at engine;),
    );
    let analysis = common::check_grading(&program, &machine()).unwrap();
    let chain = &shape(&analysis, "result").chains[0];
    assert_eq!(chain.len(), 2);
    assert!(parents(&chain[0]).is_empty());
    assert_eq!(chain[1], ResourceAllocation::Fold);
}

#[test]
fn ordinary_range_publications_allocate_payload_but_published_reads_do_not() {
    let program = lookup_program(
        quote! {
            view = flatten lookup r [a] rows l;
            first = store capacity 128 view;
            result = store capacity 128 canon first;
        },
        quote!(view at engine.team; first at engine; result at engine;),
    );
    let analysis = common::check_grading(&program, &machine()).unwrap();
    // This machine has no deferred-range execution refinement. Its terminal
    // lookup therefore expands rows; only the later read of the completed
    // publication avoids allocating the lookup's payload scratch again.
    let first = &shape(&analysis, "first").chains[0];
    assert_eq!(first.len(), 1);
    assert_eq!(parents(&first[0]), ["a"]);
    assert!(shape(&analysis, "result").chains[0].is_empty());
}

#[test]
fn membership_reads_do_not_allocate_payload_scratch() {
    for operation in [quote!(semi), quote!(anti)] {
        let program: Program = syn::parse2(quote! {
            physical {
                relation L(a:u32); relation R(a:u32);
                l = pipe rename L {a -> a};
                r = let rename R {a -> a};
                j = let canon #operation eager [a] l,r;
                return j as answer(a);
            } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
                l host scan = @reader as Reader [];
                r host scan = @reader as Reader [];
                r = @provider as Provider [a];
                j rows = @sort as ::cq_storage::dedup::Sort; j canon = rows;
            } sequence {
                result = store tile 8 compact j lookup r [a] rows l;
            } graded target { result at engine; }
        })
        .unwrap();
        let analysis = common::check_grading(&program, &machine()).unwrap();
        let shape = shape(&analysis, "result");
        assert_eq!(shape.tile, Some(8));
        assert_eq!(shape.items, 1);
        assert!(shape.chains[0].is_empty());
    }
}

#[test]
fn later_lookup_keys_are_live_across_an_earlier_payload() {
    let program: Program = syn::parse_quote! {
        physical {
            relation L(a:u32,x:u32); relation R(a:u32,b:u32); relation S(x:u32,c:u32);
            l = pipe rename L {a -> a,x -> x};
            r = let rename R {a -> a,b -> b};
            s = let rename S {x -> x,c -> c};
            first = pipe probe first [a] l,r;
            second = pipe probe first [x] first,s;
            projected = let canon project second keep {c};
            return projected as answer(c);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            s host scan = @reader as Reader [];
            r = @provider as Provider [a];
            s = @provider as Provider [x];
            projected rows = @sort as ::cq_storage::dedup::Sort; projected canon = rows;
        } sequence {
            result = store canon map projected flatten lookup s [x] flatten lookup r [a] rows l;
        } graded target { result at engine; }
    };
    let analysis = common::check_grading(&program, &machine()).unwrap();
    let chain = &shape(&analysis, "result").chains[0];
    assert_eq!(chain.len(), 2);
    assert_eq!(parents(&chain[0]), ["x"]);
    assert!(parents(&chain[1]).is_empty());
}

#[test]
fn union_retains_every_arm_without_reusing_allocations() {
    let program: Program = syn::parse_quote! {
        physical {
            relation L(a:u32); relation R(a:u32,b:u32);
            l = pipe rename L {a -> a};
            r = let rename R {a -> a,b -> b};
            j = let probe first [a] l,r;
            out = let canon union j,j;
            return out as answer(a,b);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; rows = Rows { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            r = @provider as Provider [a];
            j rows = @rows as Rows;
            out rows = @sort as ::cq_storage::dedup::Sort; out canon = rows;
        } sequence {
            result = store capacity 128 canon union [
                flatten lookup r [a] rows l,
                flatten lookup r [a] rows l
            ];
        } graded target { result at engine; }
    };
    let analysis = common::check_grading(&program, &machine()).unwrap();
    let shape = shape(&analysis, "result");
    assert_eq!(shape.chains.len(), 2);
    for chain in &shape.chains {
        assert_eq!(chain.len(), 1);
        assert_eq!(parents(&chain[0]), ["a"]);
    }
}

#[test]
fn a_host_consumer_requires_expanded_rows_instead_of_virtual_ranges() {
    let program: Program = syn::parse_quote! {
        physical {
            relation L(a:u32); relation R(a:u32,b:u32);
            l = pipe rename L {a -> a};
            r = let rename R {a -> a,b -> b};
            j = let canon probe first [a] l,r;
            guarded = pipe guard j if (a % 2 == 0);
            return guarded as answer(a,b);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            r = @provider as Provider [a];
            j rows = @sort as ::cq_storage::dedup::Sort;
            j canon = rows;
        } sequence {
            view = flatten lookup r [a] rows l;
            first = store view;
            result = store map guarded first;
        } graded target {
            view at engine.team;
            first at host;
            result at host;
        }
    };
    let analysis = common::check_grading(&program, &machine()).unwrap();
    assert!(
        !analysis
            .dispatches
            .iter()
            .any(|dispatch| { dispatch.inner_stores.iter().any(|name| name == "result") })
    );
    let chain = &shape(&analysis, "first").chains[0];
    assert_eq!(chain.len(), 1);
    assert_eq!(parents(&chain[0]), ["a"]);
}

fn witness_program(schedule: proc_macro2::TokenStream, evidence: proc_macro2::TokenStream) -> Program {
    syn::parse2(quote! {
        physical {
            relation L(a:u32,x:i64); relation R(a:u32,b:u32); relation S(b:u32,y:i64);
            l = pipe rename L {a -> a,x -> x};
            r = let rename R {a -> a,b -> b};
            s = let rename S {b -> b,y -> y};
            j = pipe probe first [a] l,r;
            w = pipe @w_idx bounded [j] with s as [wj] key [b] ordered y identity [0 < x exact] membership where [0 discharged as [wt] select (y < x)];
            projected = let canon project w keep {b};
            return projected as answer(b);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            s host scan = @reader as Reader [];
            r = @provider as Provider [a];
            s = @provider as Provider [b];
            projected rows = @sort as ::cq_storage::dedup::Sort; projected canon = rows;
        } sequence {
            result = store canon map projected compact w lookup s [b] flatten lookup r [a] rows l;
            #schedule
        } graded target { result at engine; }
        #evidence
    })
    .unwrap()
}

#[test]
fn witness_tests_keep_their_parent_columns_live_across_an_earlier_payload() {
    // `x` is read only by the PH-Witness test `y < x` of `w`; its parent
    // slot must survive the earlier expansion of `j` under either schedule.
    let analysis = common::check_grading(&witness_program(quote!(), quote!()), &machine()).unwrap();
    let chain = &shape(&analysis, "result").chains[0];
    assert_eq!(chain.len(), 2);
    assert_eq!(parents(&chain[0]), ["x"]);
    // Cooperative: the candidates are a payload level carrying the parent's
    // continuation (`b`) and test (`x`) columns, never the provider's `y`.
    let ResourceAllocation::WitnessPayload { parents: carried } = &chain[1] else {
        panic!("expected a cooperative witness payload")
    };
    assert_eq!(carried.iter().map(|column| column.name.as_str()).collect::<Vec<_>>(), ["b", "x"]);
    // Serial under evidence: a membership search, with no candidate level.
    let serial = witness_program(
        quote!(witness w serial window 4;),
        quote!(evidence from authored("witness resources fixture") { count S = 4; }),
    );
    let analysis = common::check_grading(&serial, &machine()).unwrap();
    let chain = &shape(&analysis, "result").chains[0];
    assert_eq!(chain.len(), 1);
    assert_eq!(parents(&chain[0]), ["x"]);
}

#[test]
fn a_direct_witness_carries_the_root_ordinal_through_its_unique_expansion() {
    // `r` is keyed by `a` alone: each `l` row matches at most one `r` row, so
    // `w`'s parents are `l` positions, carried as an ordinal by the expansion.
    let program: Program = syn::parse2(quote! {
        physical {
            relation L(a:u32,x:i64); relation R(a:u32); relation S(a:u32,y:i64);
            l = pipe rename L {a -> a,x -> x};
            r = let rename R {a -> a};
            s = let rename S {a -> a,y -> y};
            j = pipe probe first [a] l,r;
            w = pipe @w_idx bounded [j] with s as [wj] key [a] ordered y identity [0 < x exact] membership where [0 discharged as [wt] select (y < x)];
            projected = let canon project w keep {a};
            return projected as answer(a);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            s host scan = @reader as Reader [];
            r = @provider as Provider [a];
            s = @provider as Provider [a];
            projected rows = @sort as ::cq_storage::dedup::Sort; projected canon = rows;
        } sequence {
            result = store canon map projected compact w lookup s [a] flatten lookup r [a] rows l;
        } graded target { result at engine; }
    })
    .unwrap();
    let analysis = common::check_grading(&program, &machine()).unwrap();
    assert_eq!(
        analysis.witness_schedules["w"],
        cq_lang_sequence::WitnessSchedule::Cooperative {
            parents: Some(cq_lang_sequence::WitnessParents::Direct { root: "l".into() })
        },
    );
    let chain = &shape(&analysis, "result").chains[0];
    assert!(matches!(chain[0], ResourceAllocation::OrdinalPayload { .. }), "{chain:?}");
    assert!(matches!(chain[1], ResourceAllocation::WitnessPayload { .. }), "{chain:?}");
    // The fanout of `witness_program` mints its ordinal at the witness: the
    // expansion stays a plain payload.
    let analysis = common::check_grading(&witness_program(quote!(), quote!()), &machine()).unwrap();
    assert_eq!(
        analysis.witness_schedules["w"],
        cq_lang_sequence::WitnessSchedule::Cooperative {
            parents: Some(cq_lang_sequence::WitnessParents::Dynamic { site: 0 })
        },
    );
    assert!(matches!(shape(&analysis, "result").chains[0][0], ResourceAllocation::Payload { .. }));
    assert!(matches!(shape(&analysis, "result").chains[0][1], ResourceAllocation::WitnessPayload { .. }));
}
