//! GPU-Launch, GPU-PublicationStorage and GPU-IR rewrite laws over supplied
//! records (moved from the Sequence language tests with the GPU records).
use cq_lang_gpu::{Analysis, Roots, publication};
use cq_lang_sequence::structures;
use cq_lang_sequence::{LevelNode, Machine, Monoid, OutputProtocol, Program};
use quote::{ToTokens, quote};

/// Fixture stack: the selected Sequence syntax is parsed separately from its bases.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stack {
    physical: structures::physical::Program,
    structures: structures::Program,
    program: Program,
}

impl syn::parse::Parse for Stack {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let physical: structures::physical::Program = input.parse()?;
        let structures = structures::Program::parse(input, &physical)?;
        Ok(Self { physical, structures, program: input.parse()? })
    }
}

impl std::ops::Deref for Stack {
    type Target = Program;
    fn deref(&self) -> &Program { &self.program }
}

impl std::ops::DerefMut for Stack {
    fn deref_mut(&mut self) -> &mut Program { &mut self.program }
}

fn node(name: &str, collaborative: bool, dynamic: bool, children: Vec<LevelNode>) -> LevelNode {
    LevelNode {
        shared_bytes: None,
        name: syn::parse_str(name).unwrap(),
        host_rust: name == "host",
        collaborative,
        dynamic,
        width: (name == "block").then_some(256),
        children,
    }
}

fn machine(root: LevelNode) -> Machine {
    Machine {
        refine: None,
        root_partition: None,
        layout: None,
        name: syn::parse_quote!(target),
        items: 4,
        key_partition_threshold: 65536,
        key_partition_cache_threshold: 6 * 1024 * 1024,
        root,
    }
}

fn sequential() -> Machine {
    machine(node("host", false, false, vec![]))
}

fn device() -> Machine {
    machine(node(
        "host",
        false,
        false,
        vec![node("device", false, true, vec![node("block", true, false, vec![node("lane", false, false, vec![])])])],
    ))
}

fn grade(program: &mut Stack, grades: proc_macro2::TokenStream) {
    program.graded = Some(syn::parse2(quote!(graded target { #grades })).unwrap());
}

/// A graded Sequence analysis without GPU records yet.
fn graded(p: &Stack, machine: &Machine) -> Analysis {
    Analysis {
        sequence: cq_lang_sequence::check_grading(&p.physical, &p.structures, &p.program, machine).unwrap(),
        refinement: Default::default(),
        launches: Vec::new(),
        gpu_bindings: Default::default(),
        gpu_publications: Default::default(),
    }
}

fn checked_structures(p: &Stack) -> structures::Analysis {
    structures::contract::check(&p.physical, &p.structures).unwrap()
}

fn lookup_program(body: proc_macro2::TokenStream) -> Stack {
    syn::parse2(quote! {
        physical {
            relation L(a:i32); relation R(a:i32,b:i32);
            l = pipe rename L {a -> a};
            r = let rename R {a -> a,b -> b};
            j = let canon probe first [a] l,r;
            return j as answer(a,b);
        } structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            r = @provider as Provider [a];
            j rows = @sort as ::cq_storage::dedup::Sort; j canon = rows;
        }
        sequence { #body }
    })
    .unwrap()
}

fn launch_fixture(deferred: bool) -> (Stack, Analysis) {
    let mut p = lookup_program(quote! {
        a = store flatten lookup r [a] rows l;
        output count;
    });
    p.evidence = syn::parse_quote!(evidence from authored("launch fixture") { count L = 1024; });
    grade(&mut p, quote!(a at device;));
    let mut analysis = graded(&p, &device());
    assert_eq!(analysis.dispatches.len(), 1);
    let source = cq_lang_gpu::Strip { rows: None, items: 3, nested: vec![], fold: None, split: cq_lang_gpu::Split::None };
    let mut strips = vec![source];
    if !deferred {
        strips.push(cq_lang_gpu::Strip {
            rows: Some(17), items: 2, nested: vec![], fold: None, split: cq_lang_gpu::Split::None,
        });
    }
    // Supply launch facts directly: checking must not reproduce the producer's
    // chosen defaults (these positive implicit sizes deliberately differ).
    analysis.launches = vec![cq_lang_gpu::Execution {
        partition: cq_lang_gpu::Partition::Tiles { rows: 19 },
        block_threads: 256,
        publication: if deferred {
            cq_lang_gpu::Publication::DeferredRange { provider: "r".into(), keys: vec!["a".into()] }
        } else {
            cq_lang_gpu::Publication::Rows
        },
        offsets: if deferred { cq_lang_gpu::OffsetScan::DeviceExclusive } else { cq_lang_gpu::OffsetScan::None },
        fold: cq_lang_gpu::FoldCompletion::Local,
        synchronization: if deferred {
            vec![cq_lang_gpu::Synchronization::CountAndFailure, cq_lang_gpu::Synchronization::RangeOffsets]
        } else {
            vec![cq_lang_gpu::Synchronization::CountAndFailure]
        },
        capacity: cq_lang_gpu::InitialCapacity::DispatchCount(cq_lang_gpu::ReservationSeed::Zero),
        reservation: cq_lang_gpu::Reservation::StripeBatch,
        chains: vec![cq_lang_gpu::ChainExecution { strips, split_child: None, roots: Default::default() }],
        share: cq_lang_gpu::Share::None,
        meta: cq_lang_gpu::Meta::Fresh,
    }];
    cq_lang_gpu::check(&p, &analysis).unwrap();
    (p, analysis)
}

fn reject_launch(p: &Stack, analysis: &Analysis) {
    let error = cq_lang_gpu::check(p, analysis).unwrap_err().to_string();
    assert!(error.contains("GPU-Launch:"), "{error}");
}

#[test]
fn reservation_evidence_must_name_the_published_result_bound() {
    use cq_lang_gpu::{InitialCapacity::DispatchCount, ReservationSeed};
    let (p, mut analysis) = launch_fixture(false);
    let result = analysis.results["a"].clone();
    analysis.prefix_bounds.get_mut(&result).unwrap().rows = Some(17);
    for (seed, accepted) in [
        (ReservationSeed::Evidence(17), true),
        (ReservationSeed::Evidence(16), false),
        (ReservationSeed::Zero, false),
        (ReservationSeed::Declared, false),
    ] {
        analysis.launches[0].capacity = DispatchCount(seed);
        assert_eq!(cq_lang_gpu::check(&p, &analysis).is_ok(), accepted);
    }
}

fn compact_publication_program(union: bool) -> Stack {
    let (union_definition, union_structure, output, body) = if union {
        (
            quote!(merged = let canon union j,j;),
            quote!(merged rows = @sort as ::cq_storage::dedup::Sort; merged canon = rows;),
            quote!(merged),
            quote! {
                joined = store flatten lookup r [a] left;
                merged = store union [joined,joined];
                out = store canon merged;
            },
        )
    } else {
        (
            quote!(),
            quote!(),
            quote!(j),
            quote! {
                joined = store flatten lookup r [a] left;
                out = store joined;
            },
        )
    };
    syn::parse2(quote! {
        physical {
            relation L(a:i32,parent:i32); relation R(a:i32,b:i32);
            l = pipe rename L {a -> a,parent -> parent};
            r = let rename R {a -> a,b -> b};
            j = let canon probe first [a] l,r;
            #union_definition
            return #output as answer(a,parent,b);
        }
        structures {
            providers {
                reader = Reader { reads [exact, range, membership], build inferred };
                provider = Provider { reads [exact, range, membership], build inferred };
                sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared };
            }
            l host scan = @reader as Reader [];
            r host scan = @reader as Reader [];
            r = @provider as Provider [a];
            j rows = @sort as ::cq_storage::dedup::Sort; j canon = rows;
            #union_structure
        }
        sequence {
            left = store rows l;
            right = store rows r;
            #body
        }
    })
    .unwrap()
}

fn grouped_program(keys: proc_macro2::TokenStream, body: proc_macro2::TokenStream) -> Stack {
    let accumulator = quote!(grouped group = @group_map as ::std::collections::HashMap<_, (usize, i64, Option<i64>, Option<i64>,)>;);
    let mut program: Stack = syn::parse2(quote! {
        physical {
            relation R(k:i32, witness:i32, value:i64);
            r = let canon rename R {k -> k, witness -> witness, value -> value};
            grouped = pipe group r by [#keys] {
                n: usize = count();
                total: i64 = sum(value);
                low: Option<i64> = min(value);
                high: Option<i64> = max(value);
            };
            return grouped as answer(#keys, n, total, low, high);
        }
        structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared }; }
            r host scan = @reader as Reader [];
            r rows = @sort as ::cq_storage::dedup::Sort; r canon = rows;
            #accumulator
        }
        sequence { #body }
    })
    .unwrap();
    program.structures.structures.declare(&[syn::parse_quote!(
        group_map = ::std::collections::HashMap<_, _, ::cq_storage::HashState> { reads [], build typed };
    )]).unwrap();
    program
}

fn publication_bounds(program: &Stack, analysis: &mut Analysis) {
    for column in checked_structures(program).physical.headings.values().flatten() {
        analysis.gpu_bindings.carriers.insert(column.clone(), syn::parse_quote!(i32));
        analysis.gpu_bindings.bounds.insert(
            column.clone(),
            cq_lang_gpu::bindings::ColumnBounds::Scalar { ty: syn::parse_quote!(i32) },
        );
    }
}

fn publication_rows(record: &publication::PublicationRecord) -> &publication::FlatRows {
    let publication::PublicationStorage::FlatRows(rows) = &record.storage else {
        panic!("expected a flat publication");
    };
    rows
}

#[test]
fn flat_publications_record_each_heading_without_shared_padding() {
    let p = compact_publication_program(false);
    let mut analysis = graded(&p, &sequential());
    publication_bounds(&p, &mut analysis);
    let structures = checked_structures(&p);
    let mut records = publication::derive(&p.physical, &p.program, &structures, &analysis).unwrap();
    for (name, columns) in [
        ("left", vec!["a", "parent"]),
        ("right", vec!["a", "b"]),
        ("joined", vec!["a", "b", "parent"]),
    ] {
        let rows = publication_rows(&records[name]);
        assert_eq!(rows.columns, columns);
        assert_eq!(rows.width, columns.len());
    }
    publication::check(&p.physical, &p.program, &structures, &analysis, &records).unwrap();
    // Physical order belongs to the supplied record: checking does not replay
    // the selector's sorted order.
    let publication::PublicationStorage::FlatRows(rows) = &mut records.get_mut("right").unwrap().storage else {
        unreachable!()
    };
    rows.columns.reverse();
    publication::check(&p.physical, &p.program, &structures, &analysis, &records).unwrap();
}

#[test]
fn flat_publications_reject_missing_duplicate_unrelated_fields_and_stride() {
    let p = compact_publication_program(false);
    let mut analysis = graded(&p, &sequential());
    publication_bounds(&p, &mut analysis);
    let structures = checked_structures(&p);
    let records = publication::derive(&p.physical, &p.program, &structures, &analysis).unwrap();
    for (columns, width) in [
        (vec!["a"], 1),
        (vec!["a", "a", "parent"], 3),
        (vec!["a", "parent", "b"], 3),
        (vec!["a", "b"], 2),
        (vec!["a", "parent"], 0),
        (vec!["a", "parent"], 3),
        // The joined consumer reads `a` as its lookup key: a producer that
        // omits it is illegal even though the shared logical carrier has `a`.
        (vec!["parent"], 1),
    ] {
        let mut mutant = records.clone();
        mutant.get_mut("left").unwrap().storage = publication::PublicationStorage::FlatRows(publication::FlatRows {
            columns: columns.into_iter().map(str::to_owned).collect(),
            width,
        });
        let error = publication::check(&p.physical, &p.program, &structures, &analysis, &mutant)
            .unwrap_err()
            .to_string();
        assert!(error.contains("GPU-PublicationStorage:"), "{error}");
    }
}

#[test]
fn host_union_staging_has_its_own_checked_compact_heading() {
    let p = compact_publication_program(true);
    let mut analysis = graded(&p, &sequential());
    publication_bounds(&p, &mut analysis);
    let structures = checked_structures(&p);
    let records = publication::derive(&p.physical, &p.program, &structures, &analysis).unwrap();
    let staging = records["merged"].union_staging.as_ref().unwrap();
    assert_eq!(staging.columns, ["a", "b", "parent"]);
    assert_eq!(staging.width, 3);
    assert_eq!(staging, publication_rows(&records["merged"]));
    publication::check(&p.physical, &p.program, &structures, &analysis, &records).unwrap();
    for (columns, width) in [
        (vec!["a", "b"], 2),
        (vec!["a", "b", "parent", "parent"], 4),
        (vec!["a", "b", "parent", "unrelated"], 4),
        (vec!["a", "b", "parent"], 4),
    ] {
        let mut mutant = records.clone();
        mutant.get_mut("merged").unwrap().union_staging = Some(publication::FlatRows {
            columns: columns.into_iter().map(str::to_owned).collect(),
            width,
        });
        assert!(publication::check(&p.physical, &p.program, &structures, &analysis, &mutant).is_err());
    }
}

#[test]
fn deferred_publication_keeps_parent_fields_but_not_provider_payload() {
    let mut p = compact_publication_program(false);
    grade(&mut p, quote!(left at host; right at host; joined at device; out at host;));
    let mut analysis = graded(&p, &device());
    publication_bounds(&p, &mut analysis);
    let (_, launch) = launch_fixture(true);
    let joined = analysis
        .dispatches
        .iter()
        .position(|dispatch| dispatch.inner_stores.iter().any(|store| store == "joined"))
        .unwrap();
    let (_, rows) = launch_fixture(false);
    analysis.launches = (0..analysis.dispatches.len())
        .map(|index| if index == joined { launch.launches[0].clone() } else { rows.launches[0].clone() })
        .collect();
    let structures = checked_structures(&p);
    let provider = structures.built["r"][0].1.clone();
    analysis.gpu_bindings.providers.insert(
        "r".into(),
        vec![cq_lang_gpu::bindings::ProviderLayout {
            provider,
            abi: cq_lang_gpu::bindings::ProviderAbi::Range,
            keys: vec!["a".into()],
            payload: vec!["b".into()],
            directory: Some(cq_lang_gpu::bindings::DirectoryPolicy::DenseU32 { terminal_entries: 1 }),
            radix: None,
        }],
    );
    let records = publication::derive(&p.physical, &p.program, &structures, &analysis).unwrap();
    let rows = publication_rows(&records["joined"]);
    assert_eq!(rows.columns, ["a", "parent"]);
    assert_eq!(rows.width, 2);
    publication::check(&p.physical, &p.program, &structures, &analysis, &records).unwrap();
    for columns in [vec!["a"], vec!["a", "b", "parent"]] {
        let mut mutant = records.clone();
        mutant.get_mut("joined").unwrap().storage = publication::PublicationStorage::FlatRows(publication::FlatRows {
            width: columns.len(),
            columns: columns.into_iter().map(str::to_owned).collect(),
        });
        assert!(publication::check(&p.physical, &p.program, &structures, &analysis, &mutant).is_err());
    }
}

#[test]
fn grouped_publications_store_only_the_group_result_fields() {
    let p = grouped_program(
        quote!(k),
        quote! {
            input = store rows r;
            out = store group grouped canon input;
        },
    );
    let analysis = graded(&p, &sequential());
    let structures = checked_structures(&p);
    let records = publication::derive(&p.physical, &p.program, &structures, &analysis).unwrap();
    assert_eq!(publication_rows(&records["input"]).columns, ["k", "value", "witness"]);
    assert_eq!(publication_rows(&records["out"]).columns, ["high", "k", "low", "n", "total"]);
    assert_eq!(publication_rows(&records["out"]).width, 5);
    publication::check(&p.physical, &p.program, &structures, &analysis, &records).unwrap();
}

#[test]
fn launch_checker_accepts_recorded_positive_implicit_sizes() {
    for deferred in [false, true] {
        let (p, mut analysis) = launch_fixture(deferred);
        for rows in [1, 37, 1024] {
            analysis.launches[0].partition = cq_lang_gpu::Partition::Tiles { rows };
            cq_lang_gpu::check(&p, &analysis).unwrap();
        }
        analysis.launches[0].partition = cq_lang_gpu::Partition::One { max_rows: 1 };
        reject_launch(&p, &analysis);
        analysis.prefix_bounds.get_mut("l").unwrap().rows = Some(1);
        if deferred {
            cq_lang_gpu::check(&p, &analysis).unwrap();
        } else {
            reject_launch(&p, &analysis);
        }
    }
}

#[test]
fn fanout_requires_materialized_children_and_refuses_tile_local_folds() {
    let (p, mut deferred) = launch_fixture(true);
    deferred.launches[0].partition = cq_lang_gpu::Partition::Fanout { rows: 19 };
    assert!(cq_lang_gpu::check(&p, &deferred).unwrap_err().to_string().contains("GPU-FanoutLegal"));

    let (p, mut materialized) = launch_fixture(false);
    let execution = &mut materialized.launches[0];
    execution.partition = cq_lang_gpu::Partition::Fanout { rows: 19 };
    execution.chains[0].strips[1].fold = Some(cq_lang_gpu::FoldScope::Tiles(1));
    assert!(cq_lang_gpu::check(&p, &materialized).unwrap_err().to_string().contains("GPU-FanoutLegal"));
}

#[test]
fn launch_checker_rejects_offsets_that_contradict_the_publication() {
    let (p, mut analysis) = launch_fixture(true);
    analysis.launches[0].offsets = cq_lang_gpu::OffsetScan::None;
    reject_launch(&p, &analysis);
    let (p, mut analysis) = launch_fixture(false);
    analysis.launches[0].offsets = cq_lang_gpu::OffsetScan::DeviceExclusive;
    reject_launch(&p, &analysis);
}

#[test]
fn launch_checker_rejects_wrong_synchronization() {
    for deferred in [false, true] {
        let (p, mut analysis) = launch_fixture(deferred);
        analysis.launches[0].synchronization.remove(0);
        reject_launch(&p, &analysis);
        let (p, mut analysis) = launch_fixture(deferred);
        let points = &mut analysis.launches[0].synchronization;
        points.push(points.last().unwrap().clone());
        reject_launch(&p, &analysis);
    }
    let (p, mut analysis) = launch_fixture(true);
    analysis.launches[0].synchronization.pop();
    reject_launch(&p, &analysis);
    let (p, mut analysis) = launch_fixture(true);
    analysis.launches[0].synchronization.reverse();
    reject_launch(&p, &analysis);
    let (p, mut analysis) = launch_fixture(false);
    analysis.launches[0].synchronization.push(cq_lang_gpu::Synchronization::RangeOffsets);
    reject_launch(&p, &analysis);
}

#[test]
fn launch_checker_requires_one_record_per_dispatch() {
    let (p, mut analysis) = launch_fixture(false);
    analysis.launches.clear();
    reject_launch(&p, &analysis);
}

/// The arena terminal: the base `reserve` output refined by GPU-ReservePrevious.
fn arena_fixture() -> (Stack, Analysis) {
    let (mut p, mut analysis) = launch_fixture(false);
    publication_bounds(&p, &mut analysis);
    let structures = checked_structures(&p);
    analysis.gpu_publications = publication::derive(&p.physical, &p.program, &structures, &analysis).unwrap();
    assert!(!cq_lang_gpu::request_caller_owned(&p, &mut analysis).unwrap()); // ordinary count
    assert!(cq_lang_gpu::request_frontier(&p, &mut analysis, 2).is_err());
    p.sequence.output = Some(OutputProtocol::Reserve);
    analysis.output = Some(("a".into(), OutputProtocol::Reserve));
    analysis.dispatches[0].concatenation = OutputProtocol::Reserve;
    analysis.refinement.previous = true;
    analysis.refinement.check_base(&p).unwrap();
    let execution = &mut analysis.launches[0];
    execution.capacity = cq_lang_gpu::InitialCapacity::PreviousCount;
    execution.meta = cq_lang_gpu::Meta::Resident;
    cq_lang_gpu::check(&p, &analysis).unwrap();
    (p, analysis)
}

#[test]
fn reserve_previous_refines_only_a_reserve_output() {
    let (mut p, mut analysis) = arena_fixture();
    // Without the refinement the previous-count seed contradicts `reserve`.
    analysis.refinement.previous = false;
    reject_launch(&p, &analysis);
    p.sequence.output = Some(OutputProtocol::Count);
    assert!(cq_lang_gpu::Program { previous: true, roots: Roots::Declared }.check_base(&p).is_err());
}

#[test]
fn caller_owned_refines_only_the_checked_raw_terminal() {
    let (p, mut analysis) = arena_fixture();

    // A binding request is permission, not a change to every arena dispatch.
    assert_eq!(analysis.launches[0].synchronization, [cq_lang_gpu::Synchronization::CountAndFailure]);
    let before = analysis.clone();
    assert!(cq_lang_gpu::request_caller_owned(&p, &mut analysis).unwrap());
    assert_eq!(analysis.launches[0].synchronization, [cq_lang_gpu::Synchronization::CallerOwned]);
    cq_lang_gpu::check(&p, &analysis).unwrap();

    let refused = |mutate: fn(&mut Analysis)| {
        let mut fallback = before.clone();
        mutate(&mut fallback);
        assert!(!cq_lang_gpu::request_caller_owned(&p, &mut fallback).unwrap());
        assert_eq!(fallback.launches[0].synchronization, [cq_lang_gpu::Synchronization::CountAndFailure]);
        let mut forged = analysis.clone();
        mutate(&mut forged);
        reject_launch(&p, &forged);
    };
    refused(|a| a.launches[0].meta = cq_lang_gpu::Meta::Fresh);
    refused(|a| a.launches[0].offsets = cq_lang_gpu::OffsetScan::DeviceExclusive);
    refused(|a| a.launches[0].fold = cq_lang_gpu::FoldCompletion::BlockPartials { monoids: vec![Monoid::Count] });
    refused(|a| a.output = Some(("other".into(), OutputProtocol::Reserve)));
    refused(|a| a.gpu_publications.get_mut("a").unwrap().arena = None);
    refused(|a| {
        a.witness_schedules.insert("w".into(), cq_lang_sequence::WitnessSchedule::Cooperative {
            parents: Some(cq_lang_sequence::WitnessParents::Dynamic { site: 0 }),
        });
    });
    refused(|a| { a.witness_cut_publications.insert("cut".into(), cq_lang_sequence::WitnessCutCapacity::Device); });
    refused(|a| {
        a.gpu_publications.get_mut("a").unwrap().storage =
            publication::PublicationStorage::FlatRows(publication::FlatRows { columns: vec!["a".into(), "b".into()], width: 2 })
    });
}

#[test]
fn direct_witness_allows_caller_owned_output() {
    let (p, mut analysis) = arena_fixture();
    analysis.witness_schedules.insert("w".into(), cq_lang_sequence::WitnessSchedule::Cooperative {
        parents: Some(cq_lang_sequence::WitnessParents::Direct { root: "l".into() }),
    });
    assert!(cq_lang_gpu::request_caller_owned(&p, &mut analysis).unwrap());
}

/// A small root feeds an ordinary lookup (child 1), a witness election (2),
/// then another lookup (3). A unique first lookup preserves the root ordinal;
/// a fanout requires a Dynamic ordinal minted before splitting its window.
fn witness_chain(unique: bool, parent: proc_macro2::TokenStream) -> Stack {
    let (relation, rename) = if unique {
        (quote!(relation R(a:u32);), quote!(r = let rename R {a -> a};))
    } else {
        (quote!(relation R(a:u32,b:u32);), quote!(r = let rename R {a -> a,b -> b};))
    };
    syn::parse2(quote! {
        physical {
            relation L(a:u32,x:i64); #relation relation S(a:u32,y:i64); relation T(a:u32,z:i64);
            l = pipe rename L {a -> a,x -> x}; #rename
            s = let rename S {a -> a,y -> y}; t = let rename T {a -> a,z -> z};
            j = pipe probe first [a] l,r;
            jx = pipe select j if (x > 0);
            w = pipe @w_idx bounded [jx] with s as [wj] key [a] ordered y identity [0 < x exact]
                membership where [0 discharged as [wt] select (y < x)];
            k = pipe probe first [a] w,t; answer = let canon project k keep {a,z}; return answer as answer(a,z);
        } structures { providers {
            reader = Reader { reads [exact, range, membership], build inferred };
            provider = Provider { reads [exact, range, membership], build inferred };
            sort = ::cq_storage::dedup::Sort { reads [distinct, comparator_rows], build inferred, shared };
        }
            l host scan = @reader as Reader []; r host scan = @reader as Reader [];
            s host scan = @reader as Reader []; t host scan = @reader as Reader [];
            r = @provider as Provider [a]; s = @provider as Provider [a]; t = @provider as Provider [a];
            answer rows = @sort as ::cq_storage::dedup::Sort; answer canon = rows;
        } sequence {
            result = store canon map answer flatten lookup t [a] compact w lookup s [a] #parent;
        } graded target { result at device; }
        evidence from authored("witness election split fixture") { count L = 4; }
    }).unwrap()
}

/// Observe the checked launch before the unrelated provider binding phase.
fn witness_launch(p: &Stack) -> syn::Result<Analysis> {
    thread_local! { static CAPTURE: std::cell::RefCell<Option<Analysis>> = const { std::cell::RefCell::new(None) }; }
    let target = cq_lang_gpu::Machine {
        block_threads: 256, reserve_rows: 1024, retain_prefix_rows: 1 << 20, root_tiles: 2,
        bindings: |_,_,_,_,a| {
            CAPTURE.with(|slot| slot.replace(Some(a.clone())));
            Err(syn::Error::new(proc_macro2::Span::call_site(), "launch captured"))
        },
        realize: |_,_,_,_,_| unreachable!(),
    };
    let error = cq_lang_gpu::check_grading(&p.physical, &p.structures, p, &device(), &Default::default(), &target).unwrap_err();
    CAPTURE.with(|slot| slot.take()).ok_or(error)
}

fn split_launch(unique: bool) -> (Stack, Analysis) {
    let p = witness_chain(unique, quote!(map jx flatten lookup r [a] rows l));
    let analysis = witness_launch(&p).unwrap();
    assert!(matches!(analysis.launches[0].partition, cq_lang_gpu::Partition::Fanout { .. }));
    (p, analysis)
}

fn check_split(p: &Stack, analysis: &Analysis, split: usize) -> syn::Result<()> {
    let mut forged = analysis.clone();
    forged.launches[0].chains[0].split_child = Some(split);
    cq_lang_gpu::check(&p.program, &forged)
}

#[test]
fn a_child_slice_never_lies_below_the_first_witness_election() {
    use cq_lang_sequence::{WitnessParents, WitnessSchedule};
    let (p, analysis) = split_launch(true);
    assert!(matches!(analysis.witness_schedules["w"], WitnessSchedule::Cooperative { parents: Some(WitnessParents::Direct { .. }) }));
    assert_eq!(analysis.launches[0].chains[0].split_child, Some(2));
    check_split(&p, &analysis, 1).unwrap();
    check_split(&p, &analysis, 2).unwrap();
    assert!(check_split(&p, &analysis, 3).unwrap_err().to_string().contains("below the first cooperative witness election"));
}

#[test]
fn a_dynamic_witness_dispatch_is_never_split_below_its_root() {
    use cq_lang_sequence::{WitnessParents, WitnessSchedule};
    let (p, analysis) = split_launch(false);
    assert!(matches!(analysis.witness_schedules["w"], WitnessSchedule::Cooperative { parents: Some(WitnessParents::Dynamic { .. }) }));
    assert_eq!(analysis.launches[0].chains[0].split_child, None);
    assert!(check_split(&p, &analysis, 1).unwrap_err().to_string().contains("a Dynamic witness's chain is never split"));
}

#[test]
fn gpu_refinement_rejects_an_unaddressable_witness() {
    let mut p = witness_chain(false, quote!(map jx flatten lookup r [a] rows l));
    p.program.sequence = syn::parse_quote!(sequence {
        l = rows l;
        jx = map jx flatten lookup r [a] l;
        w = compact w lookup s [a] choose [len l < 4 => jx, else => jx];
        result = store canon map answer flatten lookup t [a] w;
    });
    grade(&mut p, quote!(l at host; jx at host; w at host; result at host;));
    let message = witness_launch(&p).unwrap_err().to_string();
    assert!(message.contains("BE-WitnessSchedule") && message.contains("a choose has no single fused chain"), "{message}");
}

#[test]
fn frontier_refines_only_the_checked_expanding_arena_terminal() {
    let (p, mut analysis) = arena_fixture();
    analysis.refinement.roots = Roots::Spread;
    let execution = &mut analysis.launches[0];
    execution.partition = cq_lang_gpu::Partition::Spread { max_rows: 5 };
    execution.share = cq_lang_gpu::Share::Expansions { slots: 256, min_chunks: 32 };
    cq_lang_gpu::check(&p, &analysis).unwrap();

    let before = analysis.clone();
    assert!(cq_lang_gpu::request_frontier(&p, &mut analysis.clone(), 1).is_err());
    cq_lang_gpu::request_frontier(&p, &mut analysis, 3).unwrap();
    let frontier = cq_lang_gpu::Share::Frontier { slots: 1024, min_chunks: 2, passes: 3 };
    assert_eq!(analysis.launches[0].share, frontier);
    assert!(cq_lang_gpu::request_caller_owned(&p, &mut analysis).unwrap());
    assert_eq!(analysis.launches[0].share, frontier);
    cq_lang_gpu::check(&p, &analysis).unwrap();

    // Both explicit requests and forged records must respect eligibility.
    let refused = |mutate: fn(&mut Analysis)| {
        let mut invalid = before.clone();
        mutate(&mut invalid);
        assert!(cq_lang_gpu::request_frontier(&p, &mut invalid, 2).unwrap_err().to_string().contains("GPU-FrontierResume"));
        invalid.launches[0].share = frontier;
        reject_launch(&p, &invalid);
    };
    refused(|a| a.launches[0].meta = cq_lang_gpu::Meta::Fresh);
    refused(|a| a.launches[0].partition = cq_lang_gpu::Partition::One { max_rows: 1 });
    refused(|a| a.launches[0].chains[0].strips.truncate(1));
    refused(|a| a.launches[0].chains[0].strips[0].fold = Some(cq_lang_gpu::FoldScope::Whole));
    refused(|a| a.output = Some(("other".into(), OutputProtocol::Reserve)));
    refused(|a| a.gpu_publications.get_mut("a").unwrap().arena = None);

    for (slots, min_chunks, passes) in [(256, 2, 2), (1024, 0, 2), (1024, 2, 1)] {
        let mut forged = before.clone();
        forged.launches[0].share = cq_lang_gpu::Share::Frontier { slots, min_chunks, passes };
        reject_launch(&p, &forged);
    }
    let mut wrong_pool = before;
    wrong_pool.launches[0].share = cq_lang_gpu::Share::Expansions { slots: 7, min_chunks: 2 };
    assert!(cq_lang_gpu::request_frontier(&p, &mut wrong_pool, 2).is_err());
}

#[test]
fn launch_checker_rejects_zero_partition_rows() {
    let (p, mut analysis) = launch_fixture(false);
    analysis.launches[0].partition = cq_lang_gpu::Partition::Tiles { rows: 0 };
    reject_launch(&p, &analysis);
}

#[test]
fn launch_checker_accepts_any_legal_spread_share_and_meta() {
    let (p, mut analysis) = launch_fixture(false);
    analysis.refinement.roots = Roots::Spread;
    let execution = &mut analysis.launches[0];
    // Any positive bound, slot count and batch threshold is sound; none is
    // the producer's default.
    execution.partition = cq_lang_gpu::Partition::Spread { max_rows: 5 };
    execution.share = cq_lang_gpu::Share::Expansions { slots: 7, min_chunks: 0 };
    cq_lang_gpu::check(&p, &analysis).unwrap();
    // Sharing and resident words are optional.
    analysis.launches[0].share = cq_lang_gpu::Share::None;
    cq_lang_gpu::check(&p, &analysis).unwrap();
}

#[test]
fn launch_checker_rejects_illegal_spread_share_and_meta() {
    let (p, analysis) = launch_fixture(false);
    let mutated = |roots: Roots, mutate: &dyn Fn(&mut cq_lang_gpu::Execution)| {
        let mut analysis = analysis.clone();
        analysis.refinement.roots = roots;
        mutate(&mut analysis.launches[0]);
        cq_lang_gpu::check(&p, &analysis).is_err()
    };
    // Without `roots spread` a dispatch neither spreads nor shares.
    assert!(mutated(Roots::Declared, &|execution| execution.partition = cq_lang_gpu::Partition::Spread { max_rows: 5 }));
    assert!(mutated(Roots::Declared, &|execution| {
        execution.share = cq_lang_gpu::Share::Expansions { slots: 7, min_chunks: 2 }
    }));
    // Resident words need the arena terminal protocol.
    assert!(mutated(Roots::Declared, &|execution| execution.meta = cq_lang_gpu::Meta::Resident));
    // Under `roots spread` a fold-free dispatch spreads with a positive bound.
    assert!(mutated(Roots::Spread, &|_| {}));
    assert!(mutated(Roots::Spread, &|execution| execution.partition = cq_lang_gpu::Partition::Spread { max_rows: 0 }));
    assert!(mutated(Roots::Spread, &|execution| {
        execution.partition = cq_lang_gpu::Partition::Spread { max_rows: 5 };
        execution.share = cq_lang_gpu::Share::Expansions { slots: 0, min_chunks: 2 };
    }));
}

#[test]
fn balance_is_selected_into_a_checked_launch_record() {
    let (p, mut analysis) = launch_fixture(false);
    analysis.refinement.roots = Roots::Spread;
    analysis.launches[0].partition = cq_lang_gpu::Partition::Spread { max_rows: 5 };
    analysis.launches[0].share = cq_lang_gpu::Share::Expansions { slots: 7, min_chunks: 2 };
    let execution = analysis.launches[0].clone();
    let list = cq_lang_gpu::SplitList { tiny: 32, entries: 1 << 18 };
    let factor = |keys: &[&str], payload: &[&str], group: Option<&str>| cq_lang_gpu::FactorRoot {
        keys: keys.iter().map(|column| column.to_string()).collect(),
        payload: payload.iter().map(|column| column.to_string()).collect(),
        group: group.map(str::to_owned),
        split: group.map(|_| list),
    };
    let splits = |split| vec![cq_lang_gpu::Split::None, split];
    let units = |factor, select| vec![cq_lang_gpu::ChainBalance {
        roots: cq_lang_gpu::RootUnits { factor, select },
        splits: splits(cq_lang_gpu::Split::None),
    }];
    // A dropped pool is recorded as no share; a kept one is the record's own.
    let direct = cq_lang_gpu::select_balance(&execution, units(None, false), false).unwrap();
    assert_eq!(direct.share, cq_lang_gpu::Share::None);
    let roots = units(Some(factor(&["a"], &["b", "c"], Some("c"))), true);
    let selected = cq_lang_gpu::select_balance(&execution, roots.clone(), true).unwrap();
    assert_eq!(selected.share, execution.share);
    assert_eq!(selected.chains[0].roots, roots[0].roots);
    // The selected record prints, parses back equal, and meets the checker.
    analysis.launches[0] = selected;
    cq_lang_gpu::check(&p, &analysis).unwrap();
    let records = analysis.records();
    let parsed: cq_lang_gpu::Records = syn::parse2(records.to_token_stream()).unwrap();
    assert_eq!(parsed.launches, records.launches);
    // Every chain records its root units.
    assert!(cq_lang_gpu::select_balance(&execution, vec![], true).is_err());
    // A factored root has disjoint, nonempty keys and payload, and its group
    // interval travels in a payload column.
    for forged in [
        factor(&[], &["b"], None),
        factor(&["a"], &[], None),
        factor(&["a"], &["a"], None),
        factor(&["a"], &["b"], Some("a")),
    ] {
        assert!(cq_lang_gpu::select_balance(&execution, units(Some(forged.clone()), false), true).is_err());
        let mut forged_record = analysis.clone();
        forged_record.launches[0].chains[0].roots.factor = Some(forged);
        reject_launch(&p, &forged_record);
    }
    // Exactly a product root lists its heavy products.
    for forged in [
        cq_lang_gpu::FactorRoot { split: None, ..factor(&["a"], &["b"], Some("b")) },
        cq_lang_gpu::FactorRoot { split: Some(list), ..factor(&["a"], &["b"], None) },
        cq_lang_gpu::FactorRoot {
            split: Some(cq_lang_gpu::SplitList { tiny: 32, entries: 0 }),
            ..factor(&["a"], &["b"], Some("b"))
        },
    ] {
        assert!(cq_lang_gpu::select_balance(&execution, units(Some(forged), false), true).is_err());
    }
    // An output split takes the chain's last expansion and prints back equal;
    // the source strip expands nothing, and a launch fills one output list.
    let split = |roots: cq_lang_gpu::RootUnits, splits: Vec<cq_lang_gpu::Split>| {
        cq_lang_gpu::select_balance(&execution, vec![cq_lang_gpu::ChainBalance { roots, splits }], true)
    };
    let plain = cq_lang_gpu::RootUnits::default;
    let output = split(plain(), splits(cq_lang_gpu::Split::Output(list))).unwrap();
    assert_eq!(output.chains[0].strips[1].split, cq_lang_gpu::Split::Output(list));
    analysis.launches[0] = output;
    cq_lang_gpu::check(&p, &analysis).unwrap();
    let records = analysis.records();
    let parsed: cq_lang_gpu::Records = syn::parse2(records.to_token_stream()).unwrap();
    assert_eq!(parsed.launches, records.launches);
    assert!(split(plain(), vec![cq_lang_gpu::Split::Output(list), cq_lang_gpu::Split::None]).is_err());
    assert!(split(plain(), vec![cq_lang_gpu::Split::None]).is_err());
    let product = cq_lang_gpu::RootUnits { factor: Some(factor(&["a"], &["b"], Some("b"))), select: false };
    assert!(split(product, splits(cq_lang_gpu::Split::Output(list))).is_err());
    // A level split needs a later expansion of a caller-owned single chain.
    assert!(split(plain(), splits(cq_lang_gpu::Split::Level(list))).is_err());
    // A frontier's relaunches keep their descriptor pools.
    let mut frontier = execution.clone();
    frontier.share = cq_lang_gpu::Share::Frontier { slots: 1024, min_chunks: 2, passes: 3 };
    assert!(cq_lang_gpu::select_balance(&frontier, units(None, false), false).is_err());
    // A select resizes a spread root only.
    let (p, mut tiled) = launch_fixture(false);
    tiled.launches[0].chains[0].roots.select = true;
    reject_launch(&p, &tiled);
}

#[test]
fn refinement_program_round_trips_and_defaults_to_empty() {
    for (tokens, program) in [
        (quote!(gpu {}), cq_lang_gpu::Program::default()),
        (quote!(gpu { output reserve_previous; }), cq_lang_gpu::Program { previous: true, roots: Roots::Declared }),
        (quote!(gpu { roots spread; }), cq_lang_gpu::Program { previous: false, roots: Roots::Spread }),
        (quote!(gpu { output reserve_previous; roots spread; }), cq_lang_gpu::Program { previous: true, roots: Roots::Spread }),
    ] {
        let parsed: cq_lang_gpu::Program = syn::parse2(tokens.clone()).unwrap();
        assert_eq!(parsed, program);
        assert_eq!(parsed.to_token_stream().to_string(), tokens.to_string());
    }
    assert_eq!(syn::parse2::<cq_lang_gpu::Program>(quote!()).unwrap(), cq_lang_gpu::Program::default());
    // Output precedes roots; nothing else is a GPU refinement statement.
    for misplaced in [quote!(gpu { roots spread; output reserve_previous; }), quote!(gpu { output reserve; })] {
        assert!(syn::parse2::<cq_lang_gpu::Program>(misplaced).is_err());
    }
}

#[test]
fn printed_records_parse_to_equal_records_and_are_checked() {
    {
        let (p, mut analysis) = launch_fixture(false);
        publication_bounds(&p, &mut analysis);
        let structures = checked_structures(&p);
        analysis.gpu_publications = publication::derive(&p.physical, &p.program, &structures, &analysis).unwrap();
        let records = analysis.records();
        let printed = records.to_token_stream();
        let parsed: cq_lang_gpu::Records = syn::parse2(printed.clone()).unwrap();
        assert_eq!(parsed, records, "{printed}");
        assert_eq!(parsed.to_token_stream().to_string(), printed.to_string());
        let refining = cq_lang_sequence::Refining {
            physical: &p.physical,
            structures: &p.structures,
            program: &p.program,
            structure_analysis: &structures,
            analysis: &analysis.sequence,
        };
        parsed.clone().check(&refining, &analysis.refinement).unwrap();
        // A parsed record set meets the same checkers as a derived one.
        let mut forged = parsed;
        forged.launches[0].offsets = cq_lang_gpu::OffsetScan::DeviceExclusive;
        assert!(forged.check(&refining, &analysis.refinement).is_err());
    }
}
