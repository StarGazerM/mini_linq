use cq_lang_sequence::structures::{Program as Structures, physical::Program as Physical};
use cq_lang_sequence::{Catalog, CodecToken, LevelNode, Machine, Program, WitnessSchedule, contract};
use cq_sequence_plan::{Advice, decompose};
use quote::{ToTokens, quote};

/// `w` accepts each row of the bag stream `lx` once iff one `s` row with its
/// key `a` has `y < x`; `s` has no key covered by `a`.
fn stack(evidence: proc_macro2::TokenStream) -> (Physical, Structures, Program) {
    use syn::parse::Parser;
    let text = quote! {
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
        } sequence {
            l = rows l; lx = map lx l;
            w = compact w lookup s [a] lx;
            result = store canon map answer w;
            output count;
        }
        #evidence
    };
    (|input: syn::parse::ParseStream<'_>| {
        let physical: Physical = input.parse()?;
        let structures = Structures::parse(input, &physical)?;
        Ok((physical, structures, input.parse()?))
    })
    .parse2(text)
    .unwrap()
}

fn counted(rows: usize) -> proc_macro2::TokenStream {
    quote!(evidence from authored("witness schedule planner fixture") { count S = #rows; })
}

fn machine() -> Machine {
    let level = |name: &str, children| LevelNode {
        name: syn::parse_str(name).unwrap(),
        host_rust: true,
        collaborative: false,
        dynamic: name == "pool",
        width: (name == "pool").then_some(4),
        shared_bytes: None,
        children,
    };
    Machine {
        gpu: None,
        name: syn::parse_quote!(tasks),
        layout: None,
        items: 1,
        key_partition_threshold: 65536,
        key_partition_cache_threshold: 1 << 20,
        root: level("host", vec![level("pool", vec![level("task", vec![])])]),
    }
}

fn catalog(structures: &Structures) -> Catalog {
    let levels = vec![
        vec!["host".into()],
        vec!["host".into(), "pool".into()],
        vec!["host".into(), "pool".into(), "task".into()],
    ];
    let mut catalog = Catalog {
        codecs: vec![CodecToken { codec: None, codec_id: None, ordered: true, levels: levels.clone() }],
        ..Catalog::default()
    };
    for declaration in &structures.structures.providers.declarations {
        catalog.register(declaration.clone(), levels.clone());
    }
    catalog
}

fn replay(physical: &Physical, structures: &Structures, source: &Program, planned: &cq_sequence_plan::Planned) {
    let mut replayed = source.clone();
    for advice in &planned.trace {
        let parsed: Advice = syn::parse2(advice.to_token_stream()).unwrap();
        assert_eq!(*advice, parsed);
        replayed = parsed.apply(physical, structures, &replayed).unwrap().2;
    }
    assert_eq!(replayed, planned.program);
}

#[test]
fn planner_records_serial_only_under_evidence_within_one_warp() {
    for (rows, serial) in [(8usize, true), (32, true), (33, false)] {
        let (physical, structures, source) = stack(counted(rows));
        let planned = decompose(&physical, &structures, &source, &machine(), &catalog(&structures)).unwrap();
        let schedule = &contract::check(&planned.physical, &planned.structures, &planned.program)
            .unwrap()
            .witness_schedules["w"];
        let expected = if serial {
            WitnessSchedule::Serial { window: rows as u128 }
        } else {
            WitnessSchedule::Cooperative { parents: None }
        };
        assert_eq!(*schedule, expected, "{rows} rows");
        replay(&physical, &structures, &source, &planned);
    }
    // No evidence: the witness stays cooperative and a host plan needs no cut.
    let (physical, structures, source) = stack(quote!());
    let planned = decompose(&physical, &structures, &source, &machine(), &catalog(&structures)).unwrap();
    assert!(planned.program.sequence.witnesses.is_empty());
    assert!(!planned.trace.iter().any(|advice| matches!(advice, Advice::WitnessSerial { .. } | Advice::WitnessCut { .. })));
}

#[test]
fn forged_serial_schedules_are_rejected() {
    let (physical, structures, source) = stack(counted(8));
    let planned = decompose(&physical, &structures, &source, &machine(), &catalog(&structures)).unwrap();
    assert_eq!(planned.program.sequence.witnesses.len(), 1);
    // A narrower window than the evidence bound.
    let mut narrow = planned.program.clone();
    narrow.sequence.witnesses[0].window = 4;
    assert!(contract::check(&planned.physical, &planned.structures, &narrow).is_err());
    // The same schedule once its evidence is removed.
    let mut unsupported = planned.program.clone();
    unsupported.evidence = Default::default();
    assert!(contract::check(&planned.physical, &planned.structures, &unsupported).is_err());
    // A serial schedule on a non-witness result.
    let mut misplaced = planned.program.clone();
    misplaced.sequence.witnesses[0].name = syn::parse_quote!(lx);
    assert!(contract::check(&planned.physical, &planned.structures, &misplaced).is_err());
}

#[test]
fn witness_cut_stores_the_bag_parent_stream_without_canonicalizing() {
    let (physical, structures, source) = stack(quote!());
    let advice: Advice = syn::parse_quote!(witness_cut(w, parents));
    let (_, _, cut) = advice.apply(&physical, &structures, &source).unwrap();
    let parents = cut.sequence.definitions.iter().find(|definition| definition.name == "parents").unwrap();
    assert_eq!(parents.term, syn::parse_quote!(store lx));
    assert_eq!(
        contract::check(&physical, &structures, &cut).unwrap().witness_schedules["w"],
        WitnessSchedule::Cooperative { parents: Some("parents".into()) },
    );
    // The cut needs one compact of a PH-Witness and a fresh producer.
    assert!(syn::parse2::<Advice>(quote!(witness_cut(lx, other))).unwrap().apply(&physical, &structures, &source).is_err());
    assert!(syn::parse2::<Advice>(quote!(witness_cut(w, l))).unwrap().apply(&physical, &structures, &source).is_err());
}
