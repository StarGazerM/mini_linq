mod common;
use common::Stack;
use cq_lang_sequence::WitnessSchedule;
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
    // A pipe map has no stable positions; a stored bag stream and its tiles do.
    assert_eq!(schedule(cooperative(quote!(lx), quote!())), WitnessSchedule::Cooperative { parents: None });
    assert_eq!(
        schedule(cooperative(quote!(flatten tile 8 cut), quote!(cut = store lx;))),
        WitnessSchedule::Cooperative { parents: Some("cut".into()) },
    );
    // Evidence alone never makes a witness serial: only a recorded statement does.
    let analysis = serial(quote!(), counted(8)).unwrap();
    assert_eq!(analysis.witness_schedules["w"], WitnessSchedule::Cooperative { parents: None });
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
    let mut uncut = cooperative(quote!(lx), quote!());
    uncut.program.graded = Some(syn::parse_quote!(graded gpu { l at host; lx at host; w at host; result at host; }));
    assert!(common::check_grading(&uncut, &machine).unwrap_err().to_string().contains("BE-WitnessSchedule"));
    // The same rule on a host machine leaves the uncut witness cooperative.
    machine.gpu = None;
    common::check_grading(&uncut, &machine).unwrap();
}
