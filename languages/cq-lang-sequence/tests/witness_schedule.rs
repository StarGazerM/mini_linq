mod common;
use common::Stack;
use cq_lang_sequence::{WitnessCutCapacity, WitnessParents, WitnessSchedule};
use quote::quote;

/// `w` accepts each `lx` row once iff one `s` row with its key `a` has `y < x`.
/// `lx` is a bag stream; `s` has no key covered by `a`.
fn stack(sequence: proc_macro2::TokenStream, evidence: proc_macro2::TokenStream) -> Stack {
    syn::parse2(quote! {
        physical {
            relation L(a:u32,x:i64); relation S(a:u32,y:i64);
            l = pipe rename L {a -> a,x -> x};
            lx = pipe select l if (x > 0);
            s = let rename S {a -> a,y -> y};
            w = pipe @w_idx bounded [lx] with s as [wj] key [a] ordered y identity [0 < x exact] membership where [0 discharged as [wt] select (y < x)];
            answer = let canon project w keep {a,x};
            return answer as answer(a,x);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            s host scan = @reader as Reader [];
            s = @provider as Provider [a];
            answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
        } sequence { #sequence }
        #evidence
    })
    .unwrap()
}

fn cooperative(parent: proc_macro2::TokenStream, cut: proc_macro2::TokenStream) -> Stack {
    stack(
        quote! {
            l = rows l; lx = map lx l; #cut
            w = compact w lookup s [a] #parent;
            result = store canon map answer w;
        },
        quote!(),
    )
}

fn serial(statements: proc_macro2::TokenStream, evidence: proc_macro2::TokenStream) -> syn::Result<cq_lang_sequence::Analysis> {
    common::check(&stack(
        quote! {
            l = rows l; lx = map lx l;
            w = compact w lookup s [a] lx;
            result = store canon map answer w;
            #statements
        },
        evidence,
    ))
}

fn counted(rows: usize) -> proc_macro2::TokenStream {
    quote!(evidence from authored("witness schedule fixture") { count S = #rows; })
}

fn error(result: syn::Result<cq_lang_sequence::Analysis>) -> String {
    result.expect_err("rejected schedule").to_string()
}

#[test]
fn witnesses_default_to_cooperative_over_their_stable_parent_cut() {
    let schedule = |stack: Stack| common::check(&stack).unwrap().witness_schedules["w"].clone();
    let direct = WitnessSchedule::Cooperative { parents: Some(WitnessParents::Direct { root: "l".into() }) };
    // A pipe filter keeps root positions; a stored bag stream and its tiles are a cut.
    assert_eq!(schedule(cooperative(quote!(lx), quote!())), direct);
    assert_eq!(
        schedule(cooperative(quote!(flatten tile 8 cut), quote!(cut = store lx;))),
        WitnessSchedule::Cooperative { parents: Some(WitnessParents::Stored("cut".into())) },
    );
    // Evidence alone never makes a witness serial: only a recorded statement does.
    let analysis = serial(quote!(), counted(8)).unwrap();
    assert_eq!(analysis.witness_schedules["w"], direct);
}

/// `w` reads `s` by `a` for each row of `l` expanded by `r` on `a`; with
/// `unique`, `r` is keyed by `a` alone, so each `l` row matches at most one
/// `r` row. `parent` is the witness's parent stream; `jx` filters the expansion.
fn probed(unique: bool, parent: proc_macro2::TokenStream) -> Stack {
    probed_sequence(unique, quote! {
        l = rows l;
        jx = map jx flatten lookup r [a] l;
        w = compact w lookup s [a] #parent;
        result = store canon map answer w;
    })
}

fn probed_sequence(unique: bool, sequence: proc_macro2::TokenStream) -> Stack {
    let (relation, rename) = if unique {
        (quote!(relation R(a:u32);), quote!(r = let rename R {a -> a};))
    } else {
        (quote!(relation R(a:u32,b:u32);), quote!(r = let rename R {a -> a,b -> b};))
    };
    syn::parse2(quote! {
        physical {
            relation L(a:u32,x:i64); #relation relation S(a:u32,y:i64);
            l = pipe rename L {a -> a,x -> x};
            #rename
            s = let rename S {a -> a,y -> y};
            j = pipe probe first [a] l,r;
            jx = pipe select j if (x > 0);
            w = pipe @w_idx bounded [jx] with s as [wj] key [a] ordered y identity [0 < x exact] membership where [0 discharged as [wt] select (y < x)];
            answer = let canon project w keep {a,x};
            return answer as answer(a,x);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            s host scan = @reader as Reader [];
            r = @provider as Provider [a];
            s = @provider as Provider [a];
            answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
        } sequence { #sequence }
    })
    .unwrap()
}

#[test]
fn a_unique_expansion_keeps_direct_root_positions_and_a_fanout_mints_dynamic_ones() {
    let parents = |stack: Stack| match common::check(&stack).unwrap().witness_schedules["w"].clone() {
        WitnessSchedule::Cooperative { parents } => parents,
        serial => panic!("{serial:?}"),
    };
    let direct = Some(WitnessParents::Direct { root: "l".into() });
    // Each `jx` row is one `l` row: the probe matches one `r` row per run.
    assert_eq!(parents(probed(true, quote!(jx))), direct);
    assert_eq!(parents(probed(true, quote!(flatten tile 4 jx))), direct);
    // Two `r` rows with the same `a` give one `l` position two parents: the
    // fused chain mints an ordinal per parent row at the witness instead.
    let dynamic = Some(WitnessParents::Dynamic { site: 0 });
    assert_eq!(parents(probed(false, quote!(jx))), dynamic);
    assert_eq!(parents(probed(false, quote!(flatten tile 4 jx))), dynamic);
    // A choose has no single fused chain: no parent identity at all.
    assert_eq!(parents(probed(false, quote!(choose [len l < 4 => jx, else => jx]))), None);
}

/// `v` tests each row `w` accepts from the fanout `jx`, through `parent`.
fn chained(cut: proc_macro2::TokenStream, parent: proc_macro2::TokenStream) -> Stack {
    syn::parse2(quote! {
        physical {
            relation L(a:u32,x:i64); relation R(a:u32,b:u32); relation S(a:u32,y:i64);
            l = pipe rename L {a -> a,x -> x};
            r = let rename R {a -> a,b -> b};
            s = let rename S {a -> a,y -> y};
            j = pipe probe first [a] l,r;
            jx = pipe select j if (x > 0);
            w = pipe @w_idx bounded [jx] with s as [wj] key [a] ordered y identity [0 < x exact] membership where [0 discharged as [wt] select (y < x)];
            v = pipe @v_idx bounded [w] with s as [vj] key [a] ordered y identity [0 < x exact] membership where [0 discharged as [vt] select (y < x)];
            answer = let canon project v keep {a,x};
            return answer as answer(a,x);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            s host scan = @reader as Reader [];
            r = @provider as Provider [a];
            s = @provider as Provider [a];
            answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
        } sequence {
            l = rows l;
            jx = map jx flatten lookup r [a] l;
            w = compact w lookup s [a] jx;
            #cut
            v = compact v lookup s [a] #parent;
            result = store canon map answer v;
        }
    })
    .unwrap()
}

/// A witness compact on a witness compact is one fused chain, never a
/// nested lookup.
#[test]
fn chained_witnesses_over_a_fanout_get_dense_dynamic_sites() {
    let schedules = common::check(&chained(quote!(), quote!(w))).unwrap().witness_schedules;
    let dynamic = |site| WitnessSchedule::Cooperative { parents: Some(WitnessParents::Dynamic { site }) };
    // Sites are dense in witness name order.
    assert_eq!(schedules["v"], dynamic(0));
    assert_eq!(schedules["w"], dynamic(1));
}

/// A store whose producer mints Dynamic ordinals retries at its own dispatch
/// boundary: a later witness reads it as Stored, but it is never a cut.
#[test]
fn a_store_produced_by_a_dynamic_witness_is_never_a_cut() {
    let analysis = common::check(&chained(quote!(cut = store w;), quote!(cut))).unwrap();
    assert_eq!(analysis.witness_schedules["w"], WitnessSchedule::Cooperative {
        parents: Some(WitnessParents::Dynamic { site: 0 })
    });
    assert_eq!(analysis.witness_schedules["v"], WitnessSchedule::Cooperative {
        parents: Some(WitnessParents::Stored("cut".into()))
    });
    assert!(analysis.witness_cut_publications.is_empty());
}

thread_local! {
    /// The checked GPU executions handed to the target's bindings.
    static DERIVED: std::cell::RefCell<Option<cq_lang_sequence::Analysis>> = const { std::cell::RefCell::new(None) };
}

/// A GPU target whose device level distributes collaborative blocks; its
/// bindings capture the derived and checked executions, then stop grading.
fn gpu_target() -> cq_lang_sequence::Machine {
    let level = |name: &str, host_rust, collaborative, dynamic, width, children| cq_lang_sequence::LevelNode {
        name: syn::parse_str(name).unwrap(),
        host_rust,
        collaborative,
        dynamic,
        width,
        shared_bytes: None,
        children,
    };
    cq_lang_sequence::Machine {
        gpu: Some(cq_lang_sequence::gpu::Machine {
            block_threads: 256,
            reserve_rows: 1024,
            retain_prefix_rows: 1 << 20,
            root_tiles: 2,
            bindings: |_, _, _, _, analysis| {
                DERIVED.with(|derived| *derived.borrow_mut() = Some(analysis.clone()));
                Err(syn::Error::new(proc_macro2::Span::call_site(), "executions captured"))
            },
            realize: |_, _, _, _, _| unreachable!("stopped at bindings"),
        }),
        name: syn::parse_quote!(target),
        items: 4,
        key_partition_threshold: 65536,
        key_partition_cache_threshold: 1 << 20,
        root: level("host", true, false, false, None, vec![level(
            "device",
            false,
            false,
            true,
            None,
            vec![level("block", false, true, false, Some(256), vec![level("lane", false, false, false, None, vec![])])],
        )]),
        layout: None,
    }
}

/// BE-WitnessSchedule on a GPU: the ordinals of a Dynamic witness are minted
/// once per parent row, so its dispatch is never split below the root; the
/// same small root with Direct parents is split across blocks.
#[test]
fn a_dynamic_witness_dispatch_is_never_split_below_its_root() {
    let graded = |unique| {
        let mut stack = probed_sequence(unique, quote! {
            result = store map answer compact w lookup s [a] map jx flatten lookup r [a] rows l;
        });
        stack.program.evidence = syn::parse_quote!(evidence from authored("witness split fixture") { count L = 4; });
        stack.program.graded = Some(syn::parse_quote!(graded target { result at device; }));
        let stopped = common::check_grading(&stack, &gpu_target()).unwrap_err().to_string();
        assert!(stopped.contains("executions captured"), "{stopped}");
        let analysis = DERIVED.with(|derived| derived.borrow_mut().take()).unwrap();
        (stack, analysis)
    };
    let splits = |analysis: &cq_lang_sequence::Analysis| -> Vec<usize> {
        analysis
            .dispatches
            .iter()
            .filter_map(|dispatch| dispatch.gpu.as_ref())
            .flat_map(|execution| &execution.chains)
            .filter_map(|chain| chain.split_child)
            .collect()
    };
    let (_, direct) = graded(true);
    let split = splits(&direct);
    assert!(!split.is_empty(), "the Direct control splits its small root");
    let (stack, dynamic) = graded(false);
    assert!(matches!(
        dynamic.witness_schedules["w"],
        WitnessSchedule::Cooperative { parents: Some(WitnessParents::Dynamic { .. }) }
    ));
    assert!(splits(&dynamic).is_empty(), "a Dynamic witness's dispatch is never split");
    // A planner that split it anyway is rejected by the launch checker.
    let mut forged = dynamic.clone();
    for execution in forged.dispatches.iter_mut().filter_map(|dispatch| dispatch.gpu.as_mut()) {
        if matches!(execution.partition, cq_lang_sequence::gpu::Partition::Fanout { .. }) {
            for chain in &mut execution.chains {
                chain.split_child = Some(split[0]);
            }
        }
    }
    assert!(!splits(&forged).is_empty(), "the fixture has a fanout dispatch to split");
    let error = cq_lang_sequence::gpu::check(&stack, &forged).unwrap_err().to_string();
    assert!(error.contains("a Dynamic witness's chain is never split"), "{error}");
}

/// GPU-ChildSlice below an election: each `l` row is expanded by `r` (one
/// match, Direct parents), elected by the witness `w`, then expanded by `t`.
/// Slicing at `w` lets each CTA elect its own parents; slicing the later `t`
/// would repeat the election in every CTA and split only its elected subset.
fn elected_then_expanded() -> Stack {
    syn::parse2(quote! {
        physical {
            relation L(a:u32,x:i64); relation R(a:u32); relation S(a:u32,y:i64); relation T(a:u32,z:i64);
            l = pipe rename L {a -> a,x -> x};
            r = let rename R {a -> a};
            s = let rename S {a -> a,y -> y};
            t = let rename T {a -> a,z -> z};
            j = pipe probe first [a] l,r;
            jx = pipe select j if (x > 0);
            w = pipe @w_idx bounded [jx] with s as [wj] key [a] ordered y identity [0 < x exact] membership where [0 discharged as [wt] select (y < x)];
            k = pipe probe first [a] w,t;
            answer = let canon project k keep {a,z};
            return answer as answer(a,z);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            s host scan = @reader as Reader [];
            t host scan = @reader as Reader [];
            r = @provider as Provider [a];
            s = @provider as Provider [a];
            t = @provider as Provider [a];
            answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
        } sequence {
            result = store map answer flatten lookup t [a] compact w lookup s [a] map jx flatten lookup r [a] rows l;
        }
        evidence from authored("election split fixture") { count L = 4; }
    })
    .unwrap()
}

#[test]
fn a_child_slice_never_lies_below_the_first_witness_election() {
    let mut stack = elected_then_expanded();
    stack.program.graded = Some(syn::parse_quote!(graded target { result at device; }));
    let stopped = common::check_grading(&stack, &gpu_target()).unwrap_err().to_string();
    assert!(stopped.contains("executions captured"), "{stopped}");
    let analysis = DERIVED.with(|derived| derived.borrow_mut().take()).unwrap();
    assert!(matches!(
        analysis.witness_schedules["w"],
        WitnessSchedule::Cooperative { parents: Some(WitnessParents::Direct { .. }) }
    ));
    // Root-loop children: `r` (1), the election `w` (2), `t` (3).
    let execution = analysis.dispatches.iter().find_map(|dispatch| dispatch.gpu.as_ref()).unwrap();
    assert!(matches!(execution.partition, cq_lang_sequence::gpu::Partition::Fanout { .. }));
    assert_eq!(execution.chains[0].split_child, Some(2), "the first election is the latest split");
    // A split at or above the election is accepted; one below it is not.
    let with_split = |split| {
        let mut forged = analysis.clone();
        let execution = forged.dispatches.iter_mut().find_map(|dispatch| dispatch.gpu.as_mut()).unwrap();
        execution.chains[0].split_child = Some(split);
        cq_lang_sequence::gpu::check(&stack, &forged)
    };
    with_split(1).unwrap();
    with_split(2).unwrap();
    let error = with_split(3).unwrap_err().to_string();
    assert!(error.contains("below the first cooperative witness election"), "{error}");
}

#[test]
fn serial_witness_requires_evidence_bounding_its_candidate_extent() {
    for window in [8u128, 9] {
        let analysis = serial(quote!(witness w serial window #window;), counted(8)).unwrap();
        assert_eq!(analysis.witness_schedules["w"], WitnessSchedule::Serial { window });
    }
    assert!(error(serial(quote!(witness w serial window 7;), counted(8))).contains("does not bound"));
    assert!(error(serial(quote!(witness w serial window 8;), quote!())).contains("requires evidence"));
    assert!(error(serial(quote!(witness w serial window 0;), counted(0))).contains("positive"));
    assert!(error(serial(quote!(witness lx serial window 8;), counted(8))).contains("names no PH-Witness"));
    assert!(error(serial(quote!(witness w serial window 8; witness w serial window 9;), counted(8))).contains("duplicate"));
}

#[test]
fn serial_statements_follow_every_definition_and_roundtrip() {
    let program: cq_lang_sequence::Program = syn::parse2(quote! {
        sequence { l = rows l; witness w serial window 4; roots spread; output count; }
    })
    .unwrap();
    assert_eq!(program, syn::parse2(quote::ToTokens::to_token_stream(&program)).unwrap());
    assert!(syn::parse2::<cq_lang_sequence::Program>(quote! {
        sequence { witness w serial window 4; l = rows l; }
    })
    .is_err());
}

#[test]
fn a_covered_prefix_key_bounds_the_extent_by_one_across_runs() {
    let witness = cq_lang_sequence::structures::executable::WitnessRead {
        probe: "wj".into(),
        predicates: vec!["wt".into()],
        left: syn::parse_quote!(lx),
        right: syn::parse_quote!(s),
        key: vec![syn::parse_quote!(a)],
        discharged: ["wt".to_owned()].into(),
    };
    let bound = |keys: &[&str], rows| cq_lang_sequence::bounds::Bound {
        rows,
        keys: vec![keys.iter().map(|key| key.to_string()).collect()],
        estimate: None,
    };
    let extent = |bound| cq_lang_sequence::witness_extent(&witness, &[("s".to_owned(), bound)].into());
    assert_eq!(extent(bound(&["a"], None)), Some(1));
    assert_eq!(extent(bound(&["a", "y"], Some(1000))), Some(1000));
    assert_eq!(extent(bound(&["a", "y"], None)), None);
}

#[test]
fn gpu_grading_rejects_a_cooperative_witness_without_a_parent_cut() {
    let mut machine = cq_lang_sequence::Machine {
        gpu: Some(cq_lang_sequence::gpu::Machine {
            block_threads: 256,
            reserve_rows: 1024,
            retain_prefix_rows: 1024,
            root_tiles: 2,
            bindings: |_, _, _, _, _| unreachable!("rejected before target bindings"),
            realize: |_, _, _, _, _| unreachable!("rejected before realization"),
        }),
        name: syn::parse_quote!(gpu),
        items: 1,
        key_partition_threshold: 65536,
        key_partition_cache_threshold: 1 << 20,
        root: cq_lang_sequence::LevelNode {
            name: syn::parse_quote!(host),
            host_rust: true,
            collaborative: false,
            dynamic: false,
            width: None,
            shared_bytes: None,
            children: Vec::new(),
        },
        layout: None,
    };
    let mut unfused = probed(false, quote!(choose [len l < 4 => jx, else => jx]));
    unfused.program.graded = Some(syn::parse_quote!(graded gpu { l at host; jx at host; w at host; result at host; }));
    let message = common::check_grading(&unfused, &machine).unwrap_err().to_string();
    assert!(
        message.contains("BE-WitnessSchedule") && message.contains("a choose has no single fused chain"),
        "{message}"
    );
    // The same rule on a host machine leaves the uncut witness cooperative.
    machine.gpu = None;
    common::check_grading(&unfused, &machine).unwrap();
}

fn cuts(stack: &Stack) -> std::collections::BTreeMap<String, WitnessCutCapacity> {
    common::check(stack).unwrap().witness_cut_publications
}

#[test]
fn a_dedicated_filter_only_cut_is_bounded_by_its_host_root() {
    // `lx` filters host rows `l`: the cut never exceeds the host-known |l|.
    let cut = cooperative(quote!(flatten tile 8 cut), quote!(cut = store lx;));
    assert_eq!(cuts(&cut), [("cut".to_owned(), WitnessCutCapacity::RootBound { root: "l".into() })].into());
    // An uncut pipe parent records no cut publication.
    assert!(cuts(&cooperative(quote!(lx), quote!())).is_empty());
    // Another reader or a length guard make it a shared publication, an alias.
    for extra in [
        quote!(cut = store lx; other = store cut;),
        quote!(cut = store lx; other = store choose [len cut < 4 => lx, else => lx];),
    ] {
        let analysis = common::check(&cooperative(quote!(cut), extra.clone()));
        assert!(analysis.as_ref().is_ok_and(|analysis| analysis.witness_cut_publications.is_empty()), "{extra}: {:?}", analysis.err());
    }
}

/// `w` reads `s` for each row of the expansion `j` of `l` by `r`.
fn expanded(cut: proc_macro2::TokenStream) -> Stack {
    syn::parse2(quote! {
        physical {
            relation L(a:u32,x:i64); relation R(a:u32,b:u32); relation S(b:u32,y:i64);
            l = pipe rename L {a -> a,x -> x};
            r = let rename R {a -> a,b -> b};
            s = let rename S {b -> b,y -> y};
            j = pipe probe first [a] l,r;
            w = pipe @w_idx bounded [j] with s as [wj] key [b] ordered y identity [0 < x exact] membership where [0 discharged as [wt] select (y < x)];
            answer = let canon project w keep {b};
            return answer as answer(b);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            s host scan = @reader as Reader [];
            r = @provider as Provider [a];
            s = @provider as Provider [b];
            answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
        } sequence {
            l = rows l;
            #cut
            w = compact w lookup s [b] cut;
            result = store canon map answer w;
        }
    })
    .unwrap()
}

#[test]
fn an_expanded_cut_has_only_a_device_count_or_a_capacity_hint() {
    assert_eq!(
        cuts(&expanded(quote!(cut = store flatten lookup r [a] l;))),
        [("cut".to_owned(), WitnessCutCapacity::Device)].into(),
    );
    // A declared capacity is a reservation hint, never a bound.
    assert_eq!(
        cuts(&expanded(quote!(cut = store capacity 64 flatten lookup r [a] l;))),
        [("cut".to_owned(), WitnessCutCapacity::Capacity(64))].into(),
    );
}
