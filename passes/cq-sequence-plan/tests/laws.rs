#[macro_use]
mod support;
use cq_lang_sequence::structures::{Program as Structures, physical::Program as Physical};
use cq_lang_sequence::{
    Analysis, Catalog, CodecToken, Guard, Len, LevelNode, Machine, OutputProtocol, Program, Term,
    check_grading, check_rewrite,
};
use cq_sequence_plan::{Advice, Planned, decompose};
use proc_macro2::TokenStream;
use quote::quote;

// Target descriptions are local data: planner laws must not depend on target crates.
fn node(
    name: &str,
    collaborative: bool,
    dynamic: bool,
    width: Option<usize>,
    children: Vec<LevelNode>,
) -> LevelNode {
    LevelNode {
        shared_bytes: None,
        name: syn::parse_str(name).unwrap(),
        host_rust: matches!(name, "host" | "pool" | "task"),
        collaborative,
        dynamic,
        width,
        children,
    }
}

fn machines() -> Vec<Machine> {
    vec![
        Machine {
            refine: None,
            root_partition: None,
            layout: None,
            name: syn::parse_quote!(sequential),
            items: 1,
            key_partition_threshold: 65536,
            key_partition_cache_threshold: 6 * 1024 * 1024,
            root: node("host", false, false, None, vec![]),
        },
        Machine {
            refine: None,
            root_partition: None,
            layout: None,
            name: syn::parse_quote!(tasks),
            items: 1,
            key_partition_threshold: 65536,
            key_partition_cache_threshold: 6 * 1024 * 1024,
            root: node(
                "host",
                false,
                false,
                None,
                vec![node(
                    "pool",
                    false,
                    true,
                    Some(8),
                    vec![node("task", false, false, None, vec![])],
                )],
            ),
        },
        Machine {
            refine: None,
            root_partition: None,
            layout: None,
            name: syn::parse_quote!(target),
            items: 4,
            key_partition_threshold: 65536,
            key_partition_cache_threshold: 6 * 1024 * 1024,
            root: node(
                "host",
                false,
                false,
                None,
                vec![node(
                    "device",
                    false,
                    true,
                    None,
                    vec![node(
                        "block",
                        true,
                        false,
                        Some(32),
                        vec![node("lane", false, false, None, vec![])],
                    )],
                )],
            ),
        },
    ]
}

fn catalog(machine: &Machine) -> Catalog {
    fn paths(node: &LevelNode, mut path: Vec<String>, result: &mut Vec<Vec<String>>) {
        path.push(node.name.to_string());
        result.push(path.clone());
        for child in &node.children {
            paths(child, path.clone(), result);
        }
    }
    let mut levels = Vec::new();
    paths(&machine.root, Vec::new(), &mut levels);
    let declared: cq_lang_sequence::structures::Providers = syn::parse_quote!(providers {
        index = Index { reads [exact, range, membership, ordered], build inferred };
        sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared };
    });
    let mut catalog = Catalog {
        codecs: vec![CodecToken {
            codec: None,
            codec_id: None,
            ordered: true,
            levels: levels.clone(),
        }],
        ..Catalog::default()
    };
    for declaration in declared.declarations {
        catalog.register(declaration, levels.clone());
    }
    catalog
}

fn scan(sequence: TokenStream) -> (Physical, Structures, Program) {
    fixture! {
        physical {
            relation R(a:i32);
            r = let canon rename R {a -> a};
            return r as answer(a);
        }
        structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            r host scan = @reader as Reader [];
            r rows = @sort as ::cq_storage::dedup::Sort; r canon = rows;
        }
        sequence { #sequence }
    }
}

fn join() -> (Physical, Structures, Program) {
    fixture! {
        physical {
            relation L(a:i32); relation R(a:i32,b:i32);
            l = pipe rename L {a -> a};
            r = let rename R {a -> a,b -> b};
            j = let canon probe first [a] l,r;
            return j as answer(a,b);
        }
        structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; index = Index { reads [exact, range, membership, ordered], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            r = @index as Index [a];
            j rows = @sort as ::cq_storage::dedup::Sort;
            j canon = rows;
        }
        sequence {
            provider = store rows r;
            input = store rows l;
            result = store flatten lookup r [a] input;
        }
    }
}

fn filtered_multi_join() -> (Physical, Structures, Program) {
    let (physical, structures) = structure_fixture! {
        physical {
            relation L(a:i32); relation R(a:i32,rtag:i32); relation S(a:i32,stag:i32);
            relation Q(a:i32,qtag:i32);
            l = pipe rename L {a -> a};
            r = pipe rename R {a -> a,rtag -> rtag};
            s = pipe rename S {a -> a,stag -> stag};
            q = pipe rename Q {a -> a,qtag -> qtag};
            qf = let point select q if (qtag = 5);
            rf = let point select r if (rtag = 7);
            sf = let point select s if (stag = 9);
            jq = pipe probe first [a] l,qf;
            jr = pipe probe first [a] jq,rf;
            joined = pipe probe first [a] jr,sf;
            result = let canon project joined keep {a};
            return result as answer(a);
        }
        structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; index = Index { reads [exact, range, membership, ordered], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader []; r host scan = @reader as Reader []; s host scan = @reader as Reader [];
            q host scan = @reader as Reader []; q host result(qf) = @reader as Reader [qtag]; qf = @index as Index [a];
            r host result(rf) = @reader as Reader [rtag]; s host result(sf) = @reader as Reader [stag];
            rf = @index as Index [a]; sf = @index as Index [a];
            result rows = @sort as ::cq_storage::dedup::Sort; result canon = rows;
        }
    };
    let program = cq_sequence_lowering::compile(&physical, &structures).unwrap();
    (physical, structures, program)
}

fn reorderable_multi_join() -> (Physical, Structures, Program) {
    let (physical, structures) = structure_fixture! {
        physical {
            relation L(a:i32); relation R(a:i32); relation S(a:i32);
            l = pipe rename L {a -> a};
            r = let rename R {a -> a};
            s = let rename S {a -> a};
            jr = pipe probe first [a] l,r;
            result = let canon probe first [a] jr,s;
            return result as answer(a);
        }
        structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; index = Index { reads [exact, range, membership, ordered], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader []; r host scan = @reader as Reader []; s host scan = @reader as Reader [];
            r = @index as Index [a]; s = @index as Index [a];
            result rows = @sort as ::cq_storage::dedup::Sort; result canon = rows;
        }
    };
    let program = cq_sequence_lowering::compile(&physical, &structures).unwrap();
    (physical, structures, program)
}

fn replay(physical: &Physical, structures: &Structures, source: &Program, machine: &Machine, planned: &Planned) -> Analysis {
    let (mut current_physical, mut current_structures, mut current) =
        (physical.clone(), structures.clone(), source.clone());
    for (index, advice) in planned.trace.iter().enumerate() {
        let (next_physical, next_structures, next) = advice
            .apply(&current_physical, &current_structures, &current)
            .unwrap_or_else(|error| panic!("trace step {index} {advice:?}: {error}"));
        check_rewrite(&current_physical, &current_structures, &current, &next_physical, &next_structures, &next)
            .unwrap_or_else(|error| panic!("rewrite law at step {index} {advice:?}: {error}"));
        (current_physical, current_structures, current) = (next_physical, next_structures, next);
    }
    assert_eq!(current_physical, planned.physical);
    assert_eq!(current_structures, planned.structures);
    assert_eq!(current, planned.program, "trace must reconstruct the exact returned syntax");
    check_rewrite(physical, structures, source, &current_physical, &current_structures, &current)
        .expect("the complete trace preserves the source");
    check_grading(&current_physical, &current_structures, &current, machine)
        .expect("the final replay must satisfy machine grading")
}

#[test]
fn decomposition_preserves_join_order_with_count_evidence() {
    let (physical, mut structures, source) = reorderable_multi_join();
    let mut estimated = source.clone();
    estimated.evidence = syn::parse_quote!(evidence from authored("passes/cq-sequence-plan/tests/laws.rs fixture") {
        count L = 1; count R = 10; count S = 900;
    });
    for machine in machines() {
        let available = catalog(&machine);
        let ordinary = decompose(&physical, &structures, &source, &machine, &available).unwrap();
        let advised = decompose(&physical, &structures, &estimated, &machine, &available).unwrap();
        assert_eq!(
            ordinary.physical,
            physical
        );
        assert_eq!(
            advised.physical,
            physical
        );
        assert_eq!(advised.program.evidence, estimated.evidence);
        replay(&physical, &structures, &source, &machine, &ordinary);
        replay(&physical, &structures, &estimated, &machine, &advised);
        assert_eq!(
            decompose(&physical, &structures, &estimated, &machine, &available).unwrap(),
            advised
        );
    }
}

#[test]
fn decomposition_preserves_authored_sequence_and_join_order() {
    let (physical, mut structures, source) = filtered_multi_join();
    let (authored_physical, authored_structures, authored) = Advice::Store(syn::parse_quote!(jr)).apply(&physical, &structures, &source).unwrap();
    for machine in machines() {
        let available = catalog(&machine);
        let planned = decompose(&authored_physical, &authored_structures, &authored, &machine, &available).unwrap();
        assert_eq!(
            planned.physical,
            authored_physical
        );
        assert!(matches!(
            planned
                .program
                .sequence
                .definitions
                .iter()
                .find(|definition| definition.name == "jr")
                .unwrap()
                .term,
            Term::Store { .. }
        ));
        replay(&authored_physical, &authored_structures, &authored, &machine, &planned);

        let decomposed = decompose(&physical, &structures, &source, &machine, &available).unwrap();
        assert_eq!(
            decomposed.physical,
            physical
        );
        replay(&physical, &structures, &source, &machine, &decomposed);
    }
}

#[test]
fn pl_closure_replays_every_intermediate_rewrite_and_final_grading() {
    for machine in machines() {
        for (physical, structures, source) in [scan(quote!(input = rows r; result = input;)), join()] {
            let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
            assert!(
                !planned.trace.is_empty(),
                "unauthored scheduling needs advice"
            );
            let analysis = replay(&physical, &structures, &source, &machine, &planned);
            assert_eq!(
                analysis.levels.len(),
                planned.program.sequence.definitions.len()
            );
            assert!(
                analysis.output.is_some(),
                "planning must complete the output protocol"
            );
        }
    }
}

#[test]
fn pl_det_repeated_inputs_produce_identical_programs_and_traces() {
    for machine in machines() {
        let catalog = catalog(&machine);
        for (physical, structures, source) in [scan(quote!(input = rows r; result = input;)), join()] {
            let before = source.clone();
            let first = decompose(&physical, &structures, &source, &machine, &catalog).unwrap();
            for _ in 0..4 {
                assert_eq!(decompose(&physical, &structures, &source, &machine, &catalog).unwrap(), first);
            }
            assert_eq!(source, before, "planning must not mutate its input");
        }
    }
}

#[test]
fn pl_precedence_keeps_authored_grades_while_filling_missing_grades() {
    for machine in machines() {
        let (physical, mut structures, mut source) = scan(quote!(input = store rows r; result = store input;));
        let machine_name = &machine.name;
        source.graded =
            Some(syn::parse2(quote!(graded #machine_name { result at host; })).unwrap());
        let authored = source.graded.as_ref().unwrap().grades[0].clone();
        let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
        let grades = &planned.program.graded.as_ref().unwrap().grades;
        assert_eq!(
            grades
                .iter()
                .filter(|grade| grade.name == authored.name)
                .collect::<Vec<_>>(),
            vec![&authored]
        );
        assert!(grades.iter().any(|grade| grade.name == "input"));
        assert!(
            !planned
                .trace
                .iter()
                .any(|advice| matches!(advice, Advice::Grade { name, .. } if name == "result"))
        );
        replay(&physical, &structures, &source, &machine, &planned);
    }
}

#[test]
fn pl_precedence_keeps_authored_tile_width_and_items() {
    for machine in machines() {
        let (physical, mut structures, source) = scan(quote! {
            input = store rows r;
            result = store tile 7 items 3 input;
        });
        let authored = source.sequence.definitions[1].term.clone();
        let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
        assert_eq!(planned.program.sequence.definitions[1].term, authored);
        assert!(!planned.trace.iter().any(|advice| matches!(advice,
            Advice::Tile { name, .. } | Advice::Partition { name, .. } | Advice::Segment { name, .. }
                if name == "result"
        )));
        replay(&physical, &structures, &source, &machine, &planned);
    }
}

#[test]
fn pl_precedence_keeps_each_authored_output_protocol_and_capacity() {
    for machine in machines() {
        for protocol in [
            OutputProtocol::Count,
            OutputProtocol::Reserve,
            OutputProtocol::Bounded,
        ] {
            let (physical, mut structures, mut source) = scan(quote! {
                input = store rows r;
                result = store capacity 123 input;
            });
            source.sequence.output = Some(protocol.clone());
            let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
            assert_eq!(planned.program.sequence.output, Some(protocol));
            assert!(matches!(
                planned.program.sequence.definitions.last().unwrap().term,
                cq_lang_sequence::Term::Store {
                    capacity: Some(123),
                    ..
                }
            ));
            assert!(
                !planned
                    .trace
                    .iter()
                    .any(|advice| matches!(advice, Advice::Output(_)))
            );
            replay(&physical, &structures, &source, &machine, &planned);
        }
    }
}

#[test]
fn pl_precedence_fully_authored_schedule_is_an_exact_fixed_point() {
    for machine in machines() {
        let (physical, mut structures, mut source) = scan(quote! {
            input = store rows r;
            result = store tile 7 items 3 input;
            output reserve;
        });
        let machine_name = &machine.name;
        let publication = machine
            .root
            .children
            .first()
            .map(|level| &level.name)
            .unwrap_or(&machine.root.name);
        source.graded = Some(
            syn::parse2(quote! {
                graded #machine_name { input at host; result at #publication; }
            })
            .unwrap(),
        );
        let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
        assert_eq!(planned.program, source);
        assert!(
            planned.trace.is_empty(),
            "fully authored decisions need no replacement advice"
        );
        replay(&physical, &structures, &source, &machine, &planned);
    }
}

#[test]
fn pl_precedence_rejects_replacing_an_authored_machine() {
    for machine in machines() {
        let (physical, mut structures, mut source) = scan(quote!(result = store rows r;));
        source.graded = Some(syn::parse_quote!(graded other_machine { result at host; }));
        let error = decompose(&physical, &structures, &source, &machine, &catalog(&machine))
            .unwrap_err()
            .to_string();
        assert!(error.contains("PL-Precedence"), "{error}");
    }
}

#[test]
fn catalog_rejects_an_unmet_provider_obligation() {
    let (physical, mut structures, source) = join();
    for machine in machines() {
        let mut available = catalog(&machine);
        decompose(&physical, &structures, &source, &machine, &available)
            .expect("the complete local catalog discharges the lookup");
        available.providers.clear();
        assert!(decompose(&physical, &structures, &source, &machine, &available).is_err());
    }
}

#[test]
fn catalog_rejects_an_unmet_codec_obligation() {
    let (physical, mut structures, source) = join();
    for machine in machines() {
        let mut available = catalog(&machine);
        available.codecs.clear();
        assert!(decompose(&physical, &structures, &source, &machine, &available).is_err());
    }
}

#[test]
fn catalog_rejects_an_unmet_canon_obligation() {
    let (physical, mut structures, source) = scan(quote!(input = store rows r; result = store canon input;));
    for machine in machines() {
        let mut available = catalog(&machine);
        decompose(&physical, &structures, &source, &machine, &available)
            .expect("the complete local catalog discharges canonicalization");
        available
            .providers
            .retain(|entry| entry.provider.token != "sort");
        assert!(decompose(&physical, &structures, &source, &machine, &available).is_err());
    }
}

#[test]
fn no_provider_catalog_still_supports_a_simple_scan() {
    let (physical, mut structures, source) = scan(quote!(input = rows r; result = input;));
    for machine in machines() {
        let mut available = catalog(&machine);
        available.providers.clear();
        assert_eq!(available.codecs[0].codec, None);
        let planned = decompose(&physical, &structures, &source, &machine, &available).unwrap();
        replay(&physical, &structures, &source, &machine, &planned);
    }
}

#[test]
fn catalog_provider_scope_is_the_read_level_not_the_host_store() {
    let machine = machines().pop().unwrap();
    let (physical, mut structures, source) = join();
    let mut available = catalog(&machine);
    available.providers[0].levels = vec![vec!["host".into()]];
    let planned = decompose(&physical, &structures, &source, &machine, &available).unwrap();
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    assert_eq!(analysis.levels["result"], ["host"]);
    // An unauthored read can move to host; an explicitly authored descendant
    // read remains a catalog error rather than silently changing its grade.
    let authored =
        cq_sequence_plan::rewrites::grade(&physical, &structures, &source, quote!(target, result at device)).unwrap();
    assert!(decompose(&physical, &structures, &authored, &machine, &available).is_err());
    available.providers[0].levels = vec![vec!["host".into(), "device".into(), "block".into()]];
    let planned = decompose(&physical, &structures, &source, &machine, &available).unwrap();
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    assert_eq!(analysis.levels["provider"], ["host"]);
    assert!(!analysis.dispatches.is_empty());
}

#[test]
fn host_views_are_not_materialized_before_an_existing_host_store() {
    for machine in machines() {
        let (physical, mut structures, source) = scan(quote! {
            input = rows r;
            retained = store input;
            result = store retained;
        });
        let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
        assert!(matches!(
            planned.program.sequence.definitions[0].term,
            cq_lang_sequence::Term::Rows(_)
        ));
        assert!(
            !planned
                .trace
                .iter()
                .any(|advice| matches!(advice, Advice::Store(name) if name == "input"))
        );
        replay(&physical, &structures, &source, &machine, &planned);
    }
}

#[test]
fn distinct_union_drivers_publish_in_deterministic_separate_dispatches() {
    let (physical, structures, source) = fixture! {
        physical {
            relation L(a:i32); relation R(a:i32); relation P(a:i32,b:i32);
            l = pipe rename L {a -> a};
            r = pipe rename R {a -> a};
            p = let rename P {a -> a,b -> b};
            left = pipe probe first [a] l,p;
            right = pipe probe first [a] r,p;
            joined = let union left,right;
            answer = let canon project joined keep {a,b};
            return answer as answer(a,b);
        }
        structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; index = Index { reads [exact, range, membership, ordered], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader []; r host scan = @reader as Reader [];
            p host scan = @reader as Reader []; p = @index as Index [a];
            joined rows = @index as Index;
            answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
        }
        sequence {
            l = store rows l; r = store rows r; p = store rows p;
            left = flatten lookup p [a] l;
            right = flatten lookup p [a] r;
            joined = store union [left,right];
            result = store canon map answer joined;
        }
    };
    let machine = machines().pop().unwrap();
    let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
    assert_eq!(
        planned,
        decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap()
    );
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    assert_eq!(analysis.levels["joined"], ["host"]);
    assert_eq!(analysis.levels["left"], ["host"]);
    assert_eq!(analysis.levels["right"], ["host"]);
    for (arm, driver) in [("left", "l"), ("right", "r")] {
        assert!(
            planned
                .trace
                .iter()
                .any(|advice| matches!(advice, Advice::Publish { name, .. } if name == arm))
        );
        let dispatch = analysis
            .dispatches
            .iter()
            .find(|dispatch| dispatch.inner_stores.iter().any(|name| name == arm))
            .unwrap();
        assert_eq!(dispatch.outer_store, driver);
        assert!(!dispatch.members.iter().any(|name| name == "joined"));
    }
}

#[test]
fn rust_without_identity_facts_and_its_feeds_stay_host() {
    let (physical, structures, source) = fixture! {
        physical {
            relation L(a:i32); relation R(a:i32,b:i32); relation S(b:i32,c:i32);
            l = pipe rename L {a -> a};
            r = let rename R {a -> a,b -> b};
            joined = pipe probe first [a] l,r;
            selected = pipe guard joined if (opaque(b));
            s = let rename S {b -> b,c -> c};
            after = pipe probe first [b] selected,s;
            answer = let canon project after keep {a,b,c};
            return answer as answer(a,b,c);
        }
        structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; index = Index { reads [exact, range, membership, ordered], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader []; r host scan = @reader as Reader [];
            s host scan = @reader as Reader []; r = @index as Index [a]; s = @index as Index [b];
            answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
        }
        sequence {
            l = rows l; r = store rows r;
            joined = flatten lookup r [a] l;
            selected = map selected joined;
            s = store rows s;
            after = flatten lookup s [b] selected;
            result = store canon map answer after;
        }
    };
    let machine = machines().pop().unwrap();
    let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    for name in ["l", "joined", "selected"] {
        assert_eq!(analysis.levels[name], ["host"], "{name}");
    }
    assert!(
        planned
            .trace
            .iter()
            .any(|advice| matches!(advice, Advice::Store(name) if name == "selected"))
    );
    assert!(
        analysis
            .dispatches
            .iter()
            .any(|dispatch| dispatch.outer_store == "selected")
    );
}

#[test]
fn relational_code_predicates_do_not_imply_host_placement() {
    let (physical, structures, source) = fixture! {
        physical {
            relation R(a:i32,s:StringCode);
            r = pipe rename R {a -> a,s -> s};
            selected = pipe select r if (s = 7);
            numeric = pipe project selected keep {a};
            answer = let canon project numeric keep {a};
            return answer as answer(a);
        }
        structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            r host scan = @reader as Reader [];
            answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
        }
        sequence {
            input = rows r;
            selected = compact selected input;
            numeric = map numeric selected;
            result = store canon map answer numeric;
        }
    };
    let machine = machines().pop().unwrap();
    let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    assert!(analysis.levels["selected"].len() > 1);
    assert!(analysis.levels["numeric"].len() > 1);
}

#[test]
fn host_opaque_filter_uploads_projected_index_before_device_lookups() {
    let physical = syn::parse_quote! {
        physical {
            relation L(a:i32); relation P(a:i32,s:StringCode);
            p = pipe rename P {a -> a,s -> s};
            filtered = pipe guard p if (accept(s));
            selected = let project filtered keep {a};
            l = pipe rename L {a -> a};
            joined = pipe probe first [a] l,selected;
            answer = let canon project joined keep {a};
            return answer as answer(a);
        }
    };
    let machine = machines().pop().unwrap();
    let available = catalog(&machine);
    let structures = cq_structure_selection::compile(&physical).unwrap();
    let (physical, structures) = cq_sequence_plan::select_from_catalog(&physical, &structures, &available).unwrap();
    let facts = cq_lang_sequence::structures::contract::check(&physical, &structures).unwrap();
    assert_eq!(facts.layouts["selected"], ["a"]);
    let mut source = cq_sequence_lowering::compile(&physical, &structures).unwrap();
    // The target records the projected key's device representation; the
    // unrepresented code payload remains available only to the host guard.
    source.representation.identity.insert("a".into());
    let planned = decompose(&physical, &structures, &source, &machine, &available).unwrap();
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    assert_eq!(analysis.levels["__sequence_host_selected"], ["host"]);
    assert_eq!(analysis.levels["selected"], ["host", "device"]);
    assert_eq!(analysis.levels["joined"], ["host", "device", "block"]);
    assert!(
        analysis
            .dispatches
            .iter()
            .all(|dispatch| !dispatch.members.iter().any(|name| name == "selected"))
    );
    assert!(
        analysis
            .dispatches
            .iter()
            .any(|dispatch| dispatch.members.iter().any(|name| name == "joined"))
    );
}

#[test]
fn automatic_h09_keeps_retained_dependencies_in_their_read_extent() {
    // A device target suite imports this shape: Part's opaque predicate is written
    // before Orders and the composite Lineitem/PartSupp join, not moved there.
    let physical = syn::parse_quote! {
        physical {
            relation Part(part_key:i32,part_name:StringCode);
            relation Orders(order_key:i32);
            relation Lineitem(order_key:i32,part_key:i32,supplier_key:i32);
            relation PartSupp(part_key:i32,supplier_key:i32);
            relation Supplier(supplier_key:i32,nation_key:i32);
            relation Nation(nation_key:i32);
            p = pipe rename Part {part_key -> part_key,part_name -> part_name};
            green = pipe guard p if (accept(part_name));
            o = let rename Orders {order_key -> order_key};
            po = pipe probe first [] green,o;
            l = let rename Lineitem {
                order_key -> order_key,part_key -> part_key,supplier_key -> supplier_key
            };
            pol = pipe probe first [order_key,part_key] po,l;
            ps = let rename PartSupp {part_key -> part_key,supplier_key -> supplier_key};
            valid = pipe probe first [part_key,supplier_key] pol,ps;
            s = let rename Supplier {supplier_key -> supplier_key,nation_key -> nation_key};
            supplied = pipe probe first [supplier_key] valid,s;
            n = let rename Nation {nation_key -> nation_key};
            joined = pipe probe first [nation_key] supplied,n;
            answer = let canon project joined keep {order_key,part_key,supplier_key};
            return answer as answer(order_key,part_key,supplier_key);
        }
    };
    let machine = machines().pop().unwrap();
    let available = catalog(&machine);
    let structures = cq_structure_selection::compile(&physical).unwrap();
    let (physical, structures) = cq_sequence_plan::select_from_catalog(&physical, &structures, &available).unwrap();
    let mut source = cq_sequence_lowering::compile(&physical, &structures).unwrap();
    source.evidence = syn::parse_quote!(evidence from authored("passes/cq-sequence-plan/tests/laws.rs fixture") {
        count Part = 200000; count Orders = 1500000; count Lineitem = 6001215;
        count PartSupp = 800000; count Supplier = 10000; count Nation = 25;
    });
    let planned = decompose(&physical, &structures, &source, &machine, &available).unwrap();
    assert_eq!(
        planned.physical,
        physical
    );
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    assert_eq!(analysis.levels["p"], ["host"]);
    assert_eq!(analysis.levels["green"], ["host"]);
    assert!(!analysis.dispatches.is_empty());
}

#[test]
fn host_predicate_publishes_a_retained_lookup_without_moving_its_producer() {
    let (physical, structures, source) = fixture! {
        physical {
            relation L(a:i32); relation R(a:i32,b:i32);
            l = pipe rename L {a -> a};
            r = let rename R {a -> a,b -> b};
            joined = let probe first [a] l,r;
            selected = pipe guard joined if (opaque(b));
            answer = let canon project selected keep {a,b};
            return answer as answer(a,b);
        }
        structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; index = Index { reads [exact, range, membership, ordered], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader []; r host scan = @reader as Reader [];
            r = @index as Index [a]; joined rows = @index as Index;
            answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
        }
        sequence {
            l = rows l; r = store rows r;
            joined = store flatten lookup r [a] l;
            selected = map selected joined;
            result = store canon map answer selected;
        }
    };
    let machine = machines().pop().unwrap();
    let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    assert_eq!(analysis.levels["joined"], ["host"]);
    assert_eq!(analysis.levels["selected"], ["host"]);
    assert_eq!(
        analysis.levels["__sequence_publish_joined"],
        ["host", "device", "block"]
    );
    assert!(
        planned
            .trace
            .iter()
            .any(|advice| matches!(advice, Advice::Publish { name, .. } if name == "joined"))
    );
    assert!(
        planned
            .trace
            .iter()
            .any(|advice| matches!(advice, Advice::Store(name) if name == "l"))
    );
}

#[test]
fn host_choice_publishes_counts_even_when_arms_do_not_read_the_counted_rows() {
    let machine = machines().pop().unwrap();
    for length in [
        Len::Input("counted".into()),
        Len::Add(
            Box::new(Len::Input("counted".into())),
            Box::new(Len::Add(
                Box::new(Len::Input("counted".into())),
                Box::new(Len::Lit(1)),
            )),
        ),
    ] {
        let (physical, mut structures, mut source) = join();
        let mut counted = source.sequence.definitions.last().unwrap().clone();
        counted.name = syn::parse_quote!(counted);
        source.sequence.definitions.insert(2, counted);
        let Term::Store { inner, .. } = &mut source.sequence.definitions.last_mut().unwrap().term
        else {
            unreachable!()
        };
        **inner = Term::Choose(vec![
            (Guard::Lt(length, 10), *inner.clone()),
            (Guard::Else, *inner.clone()),
        ]);
        source.graded = Some(syn::parse_quote!(graded target { result at host; }));
        let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
        let analysis = replay(&physical, &structures, &source, &machine, &planned);
        assert_eq!(analysis.levels["result"], ["host"]);
        assert_eq!(analysis.levels["counted"], ["host"]);
        assert_eq!(
            analysis.levels["__sequence_publish_counted"],
            ["host", "device", "block"]
        );
        assert!(
            planned
                .trace
                .iter()
                .any(|advice| matches!(advice, Advice::Publish { name, .. } if name == "counted"))
        );
    }
}

#[test]
fn retained_row_comparisons_publish_before_provider_lookup() {
    let machine = machines().pop().unwrap();
    for (condition, row_bound) in [
        (quote!(value < bound), true),
        (quote!(value = bound), true),
        (quote!(value < 10), false),
    ] {
        let (physical, structures, source) = fixture! {
            physical {
                relation Driver(a:i32);
                relation Provider(a:i32,value:i32,bound:i32);
                driver = pipe rename Driver {a -> a};
                provider = pipe rename Provider {a -> a,value -> value,bound -> bound};
                selected = let select provider if (#condition);
                present = pipe semi eager [a] driver,selected;
                answer = let canon project present keep {a};
                return answer as answer(a);
            }
            structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; index = Index { reads [exact, range, membership, ordered], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
                driver host scan = @reader as Reader [];
                provider host scan = @reader as Reader [];
                selected = @index as Index [a];
                answer rows = @sort as ::cq_storage::dedup::Sort;
                answer canon = rows;
            }
            sequence {
                input = rows driver;
                provider_input = rows provider;
                index = store compact selected provider_input;
                present = compact present lookup selected [a] input;
                result = store canon map answer present;
            }
        };
        let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
        let analysis = replay(&physical, &structures, &source, &machine, &planned);
        assert_eq!(analysis.levels["provider_input"], ["host"]);
        if row_bound {
            assert_eq!(analysis.levels["index"], ["host", "device"]);
            // outer_store names the input domain; the retained result is a
            // publication in inner_stores, not the dispatch's source.
            assert!(
                analysis
                    .dispatches
                    .iter()
                    .any(|dispatch| { dispatch.inner_stores.iter().any(|store| store == "index") })
            );
            assert!(
                planned
                    .trace
                    .iter()
                    .any(|advice| matches!(advice, Advice::Grade { name, level, .. }
                    if name == "index" && level.len() == 2))
            );
        } else {
            assert_eq!(analysis.levels["index"], ["host"]);
        }
    }
}

fn expanding_resource_fixture() -> (Physical, Structures, Program) {
    fixture! {
        physical {
            relation L(a:i32); relation R(a:i32,b:i32);
            relation S(b:i32,c:i32); relation T(c:i32,d:i32);
            l = pipe rename L {a -> a};
            r = let rename R {a -> a,b -> b};
            s = let rename S {b -> b,c -> c};
            t = let rename T {c -> c,d -> d};
            j = pipe probe first [a] l,r;
            k = pipe probe first [b] j,s;
            m = let canon probe first [c] k,t;
            return m as answer(a,b,c,d);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; index = Index { reads [exact, range, membership, ordered], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader []; r host scan = @reader as Reader [];
            s host scan = @reader as Reader []; t host scan = @reader as Reader [];
            r = @index as Index [a]; s = @index as Index [b]; t = @index as Index [c];
            m rows = @sort as ::cq_storage::dedup::Sort; m canon = rows;
        } sequence {
            l = rows l; r = store rows r; s = store rows s; t = store rows t;
            j = flatten lookup r [a] l;
            k = flatten lookup s [b] j;
            m = canon flatten lookup t [c] k;
            out = store m;
        }
    }
}

#[test]
fn resource_bounded_planning_separates_expanding_stages_with_checked_stores() {
    let (physical, mut structures, source) = expanding_resource_fixture();
    let mut machine = machines().pop().unwrap();
    machine.root.children[0].children[0].shared_bytes = Some(1);
    machine.layout = Some(|shape| {
        Ok(shape
            .chains
            .iter()
            .flatten()
            .filter(|allocation| {
                matches!(
                    allocation,
                    cq_lang_sequence::ResourceAllocation::Payload { .. }
                )
            })
            .count())
    });
    let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    assert!(
        planned
            .trace
            .iter()
            .any(|advice| matches!(advice, Advice::StoreLevel(name) if name == "j" || name == "k"))
    );
    assert!(!analysis.resources.is_empty());
    assert!(
        analysis
            .resources
            .values()
            .all(|resource| resource.required_bytes <= 1)
    );
}

#[test]
fn resource_recovery_prefers_smaller_items_before_smaller_tiles() {
    let (physical, mut structures, source) = expanding_resource_fixture();
    let mut machine = machines().pop().unwrap();
    machine.root.children[0].children[0].shared_bytes = Some(1);
    machine.layout = Some(|shape| Ok(shape.items));
    let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    assert!(
        analysis
            .resources
            .values()
            .all(|resource| resource.shape.items == 1)
    );
    assert!(planned.trace.iter().any(|step| matches!(
        step,
        Advice::Partition {
            n: 32,
            items: None,
            ..
        }
    )));
    assert!(
        !planned
            .trace
            .iter()
            .any(|step| matches!(step, Advice::StoreLevel(_)))
    );
}

#[test]
fn resource_recovery_uses_smaller_machine_derived_tiles() {
    let (physical, mut structures, source) = expanding_resource_fixture();
    let mut machine = machines().pop().unwrap();
    machine.root.children[0].children[0].shared_bytes = Some(16);
    machine.layout = Some(|shape| Ok(shape.tile.unwrap_or(1)));
    let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
    replay(&physical, &structures, &source, &machine, &planned);
    assert!(planned.trace.iter().any(|step| matches!(
        step,
        Advice::Partition {
            n: 16,
            items: None,
            ..
        }
    )));
    assert!(
        !planned
            .trace
            .iter()
            .any(|step| matches!(step, Advice::StoreLevel(_)))
    );
}

#[test]
fn resource_rejection_handles_nested_diagnostics() {
    const COMPONENTS: [&str; 2] = ["first layout failure", "second layout failure"];
    let (physical, mut structures, source) = expanding_resource_fixture();
    let mut machine = machines().pop().unwrap();
    machine.root.children[0].children[0].shared_bytes = Some(1);
    machine.layout = Some(|_| {
        let mut errors = syn::Error::new(proc_macro2::Span::call_site(), COMPONENTS[0]);
        errors.combine(syn::Error::new(
            proc_macro2::Span::call_site(),
            COMPONENTS[1],
        ));
        Err(errors)
    });
    let errors = decompose(&physical, &structures, &source, &machine, &catalog(&machine))
        .err()
        .expect("the supplied layout rejects every candidate");
    let diagnostics: Vec<_> = errors.into_iter().map(|error| error.to_string()).collect();
    // Candidate/rewrite annotations may change, but neither test-owned payload
    // may disappear when a nested syn::Error is propagated.
    for component in COMPONENTS {
        assert!(
            diagnostics.iter().any(|message| message.ends_with(component)),
            "lost layout diagnostic {component:?}: {diagnostics:?}"
        );
    }
}

#[test]
fn resource_recovery_splits_only_one_boundary_when_two_dispatches_fit() {
    let (physical, mut structures, source) = expanding_resource_fixture();
    let mut machine = machines().pop().unwrap();
    machine.root.children[0].children[0].shared_bytes = Some(2);
    machine.layout = Some(|shape| {
        Ok(shape
            .chains
            .iter()
            .flatten()
            .filter(|allocation| {
                matches!(
                    allocation,
                    cq_lang_sequence::ResourceAllocation::Payload { .. }
                )
            })
            .count())
    });
    let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    assert_eq!(
        planned
            .trace
            .iter()
            .filter(|step| matches!(step, Advice::StoreLevel(_)))
            .count(),
        1
    );
    assert!(
        analysis
            .resources
            .values()
            .all(|usage| usage.required_bytes <= 2)
    );
}

// PL-SinkCut: a split after an expansion stores only after the filters that
// expansion already binds, never the unfiltered expansion itself.
#[test]
fn resource_split_after_an_expansion_stores_after_its_bound_filters() {
    let (physical, structures, source) = fixture! {
        physical {
            relation L(a:i32); relation R(a:i32,b:i32);
            relation S(b:i32,c:i32); relation T(c:i32,d:i32);
            l = pipe rename L {a -> a};
            r = let rename R {a -> a,b -> b};
            s = let rename S {b -> b,c -> c};
            t = let rename T {c -> c,d -> d};
            j = pipe probe first [a] l,r;
            f = pipe select j if (a <= b);
            g = pipe select f if (b != a);
            k = pipe probe first [b] g,s;
            m = let canon probe first [c] k,t;
            return m as answer(a,b,c,d);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; index = Index { reads [exact, range, membership, ordered], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader []; r host scan = @reader as Reader [];
            s host scan = @reader as Reader []; t host scan = @reader as Reader [];
            r = @index as Index [a]; s = @index as Index [b]; t = @index as Index [c];
            m rows = @sort as ::cq_storage::dedup::Sort; m canon = rows;
        } sequence {
            l = rows l; r = store rows r; s = store rows s; t = store rows t;
            j = flatten lookup r [a] l;
            f = compact f j;
            g = compact g f;
            k = flatten lookup s [b] g;
            m = canon flatten lookup t [c] k;
            out = store m;
        }
    };
    let mut machine = machines().pop().unwrap();
    machine.root.children[0].children[0].shared_bytes = Some(2);
    machine.layout = Some(|shape| {
        Ok(shape
            .chains
            .iter()
            .flatten()
            .filter(|allocation| {
                matches!(
                    allocation,
                    cq_lang_sequence::ResourceAllocation::Payload { .. }
                )
            })
            .count())
    });
    let planned = decompose(&physical, &structures, &source, &machine, &catalog(&machine)).unwrap();
    let analysis = replay(&physical, &structures, &source, &machine, &planned);
    let stores: Vec<_> = planned
        .trace
        .iter()
        .filter_map(|step| match step {
            Advice::Store(name) | Advice::StoreLevel(name) if !["l", "r", "s", "t"].iter().any(|root| name == root) => Some(name.to_string()),
            _ => None,
        })
        .collect();
    // One split: after `j` it is the last bound filter `g`, after `k` it is `k`.
    assert!(stores == ["g"] || stores == ["k"], "{stores:?}");
    assert!(!planned.trace.iter().any(|step| matches!(step, Advice::StoreLevel(name) if name == "j")));
    assert!(analysis.resources.values().all(|usage| usage.required_bytes <= 2));
}

// PL-Catalog: a program declaring a token the target declares must declare it
// exactly as the catalog does; facts never come from a differing program table.
#[test]
fn program_declaration_differing_from_the_catalog_is_rejected() {
    for machine in machines() {
        let available = catalog(&machine);
        let (physical, structures, source) = join();
        decompose(&physical, &structures, &source, &machine, &available).unwrap();
        for declaration in [
            quote!(index = Index { reads [exact, range, membership], build inferred };),
            quote!(index = OtherIndex { reads [exact, range, membership, ordered], build inferred };),
            quote!(index = Index { reads [exact, range, membership, ordered], build typed };),
        ] {
            let (physical, mut structures, mut source) = join();
            let index = structures
                .structures
                .providers
                .declarations
                .iter_mut()
                .find(|declaration| declaration.token == "index")
                .unwrap();
            *index = syn::parse2(declaration).unwrap();
            let error = decompose(&physical, &structures, &source, &machine, &available)
                .unwrap_err()
                .to_string();
            assert!(error.contains("PL-Catalog"), "{error}");
        }
    }
}
