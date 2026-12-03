use cq_lang_sequence::check_grading;
include!("support/stack.rs");
use quote::ToTokens;

#[test]
fn triangle_retains_i64_payloads_and_its_recorded_plan() {
    let Stack { physical, structures, program } = syn::parse_quote! {
        physical {
            relation E(src:i64,dst:i64) = (edges);
            l = pipe rename E {src -> a,dst -> b};
            r = let rename E {src -> b,dst -> c};
            s = let rename E {src -> a,dst -> c};
            candidate = pipe probe first [b] l,r;
            checked = let canon probe first [a,c] candidate,s;
            return checked as answer(a,b,c);
        }
        structures { providers { device_columns = ::cq_gpu_runtime::DeviceColumns<_> { reads [], build typed, abi columns, bounds resident_columns }; range_provider = ::cq_gpu_sequence_runtime::RangeProvider { reads [exact, range, membership], build inferred, abi range, contiguous_range }; radix_set = ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()> { reads [distinct, resident], build inferred }; }
            l host scan = @device_columns input { keys 0; columns [i64 => i64, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(i64,i64)> [];
            r host scan = @device_columns input { keys 0; columns [i64 => i64, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(i64,i64)> [];
            s host scan = @device_columns input { keys 0; columns [i64 => i64, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(i64,i64)> [];
            r = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider [b];
            s = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider [a][c];
            r rows = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider;
            s rows = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider;
            checked rows = @radix_set as ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()>;
            checked canon = rows;
        }
        sequence {
            Edges = store rows l;
            ByB = store rows r;
            ByA = store rows s;
            result = store canon flatten map checked flatten lookup s [a,c]
                flatten lookup r [b] tile 1024 items 4 Edges;
            output count;
        }
        graded gpu { Edges at host; ByB at host; ByA at host; result at device; }
    };
    let program = cq_gpu_sequence_core::runs::record_representation(&physical, &structures, &program).unwrap();
    let analysis = check_grading(&physical, &structures, &program, &cq_gpu_sequence::machine()).unwrap();
    assert_eq!(analysis.dispatches.len(), 1);
    assert_eq!(
        analysis.dispatches[0].gpu.as_ref().unwrap().capacity,
        cq_lang_sequence::gpu::InitialCapacity::DispatchCount(
            cq_lang_sequence::gpu::ReservationSeed::Zero
        )
    );
    let translated = cq_gpu_sequence::translate(&physical, &structures, &program, &analysis).unwrap();
    let generated = translated.to_token_stream().to_string();
    assert!(generated.contains("PayloadKind :: I64"), "{generated}");
    assert!(
        generated.contains("device :: decode ("),
        "i64 range payloads must use the full-width decoder: {generated}"
    );
    assert!(
        generated.contains("< i64 as :: gpu_datalog_runtime :: Scalar > :: COLUMN"),
        "payload width must come from the recorded scalar provider: {generated}"
    );
    assert_eq!(analysis.results["result"], "checked");

    // An authored smallest probe is not permission to emit a first-probe
    // fallback: a non-radix side (here a Range provider) has no exact
    // candidate reads, so GPU-Smallest rejects the program.
    let mut smallest_physical = physical.clone();
    let mut smallest_structures = structures.clone();
    smallest_physical.program.definitions[3].operator =
        syn::parse_quote!(probe smallest [b] l,r);
    let provider = smallest_structures.structures
        .entries
        .iter_mut()
        .find(|entry| {
            entry.name == "r"
                && matches!(
                    entry.structure,
                    cq_lang_sequence::structures::Structure::Built { .. }
                )
        })
        .unwrap();
    *provider =
        syn::parse_quote!(r = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider [b][c];);
    smallest_structures.structures
        .declare(&cq_gpu_sequence::providers::declarations())
        .unwrap();
    let analysis = check_grading(&smallest_physical, &smallest_structures, &program, &cq_gpu_sequence::machine()).unwrap();
    let error = cq_gpu_sequence::translate(&smallest_physical, &smallest_structures, &program, &analysis).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("T-Gpu: probe smallest is realized only over two-level radix layouts")
    );
}

#[test]
fn two_key_membership_preserves_narrow_signed_last_key() -> cq_gpu_sequence_runtime::Result<()> {
    membership_case(1i64 << 16)
}

#[test]
#[should_panic(expected = "GPU domain key field exceeds 32 bits")]
fn two_key_membership_rejects_wide_domain_key() {
    membership_case(1i64 << 32).unwrap();
}

fn membership_case(span: i64) -> cq_gpu_sequence_runtime::Result<()> {
    use cq_gpu_runtime::{Codec, DeviceColumns, Dictionary, Pool};
    let pool = Pool::new(0, 0, 0)?;
    let raw = vec![
        (0i64, 7i64),
        (0, span + 7),
        (0, -span + 7),
        (0, 8),
        (1, 7),
    ];
    let edges = DeviceColumns::from_rows(
        pool.clone(),
        &raw,
        &mut Dictionary::default(),
        &[Codec::For, Codec::For],
    )?;
    // Exceed the declared cold reservation, fit the validated count, then
    // grow beyond it and shrink again in the same compiled module/context.
    for count in [1, 1, 2, raw.len(), 1] {
        let stored = DeviceColumns::from_rows(
            pool.clone(),
            &raw[..count],
            &mut Dictionary::default(),
            &[Codec::For, Codec::For],
        )?;
        let output = cq_gpu_sequence_test_macros::sequence! {
        physical {
            relation R(a:i64,c:i64) = (&edges);
            relation S(a:i64,c:i64) = (&stored);
            l = pipe rename R {a -> a,c -> c};
            s = let rename S {a -> a,c -> c};
            checked = let canon semi eager [a,c] l,s;
            return checked as answer(a,c);
        }
        structures { providers { device_columns = ::cq_gpu_runtime::DeviceColumns<_> { reads [], build typed, abi columns, bounds resident_columns }; range_provider = ::cq_gpu_sequence_runtime::RangeProvider { reads [exact, range, membership], build inferred, abi range, contiguous_range }; radix_set = ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()> { reads [distinct, resident], build inferred }; }
            l host scan = @device_columns input { keys 0; columns [i64 => i64, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(i64,i64)> [];
            s host scan = @device_columns input { keys 0; columns [i64 => i64, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(i64,i64)> [];
            s = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider [a][c];
            s rows = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider;
            checked rows = @radix_set as ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()>;
            checked canon = rows;
        }
        sequence {
            Edges = store rows l;
            ByA = store rows s;
            result = store capacity 0 canon compact checked lookup s [a,c]
                flatten tile 1024 items 4 Edges;
            output count;
        }
        graded gpu { Edges at host; ByA at host; result at device; }
        };
        let mut actual: Vec<(i64, i64)> = output.to_host()?;
        actual.sort_unstable();
        let mut expected = raw[..count].to_vec();
        expected.sort_unstable();
        assert_eq!(actual, expected);
    }
    Ok(())
}

#[test]
fn bounded_witness_filters_a_bag_before_its_continuation() -> cq_gpu_sequence_runtime::Result<()> {
    use cq_gpu_runtime::{Codec, DeviceColumns, Dictionary, Pool};
    let pool = Pool::new(0, 0, 0)?;
    // One parent has no common witness, two equal-valued parent positions
    // have witnesses in disjoint tiles, and the last has its only match
    // in the final partial tile. Cross-tile OR must never merge the parents.
    let mut rows = vec![(0i32,1i32); 96 * 256 + 1];
    rows[256] = (2,2);
    rows[64 * 256] = (2,2);
    rows[96 * 256] = (3,3);
    let candidates = DeviceColumns::from_rows(pool.clone(), &rows,
        &mut Dictionary::default(), &[Codec::For, Codec::For])?;
    let populated = [(1i32,), (2,), (2,), (3,)];
    let expected = [(2,12), (2,12), (3,13)];
    for (input, wanted) in [
        (&populated[..], &expected[..]),
        (&populated[1..], &[][..]), // nonempty root, empty device prefix
        (&populated[..0], &[][..]), // host-known empty root
        (&populated[..], &expected[..]),
    ] {
        let parents = DeviceColumns::from_rows(pool.clone(), input,
            &mut Dictionary::default(), &[Codec::For])?;
        let output = cq_gpu_sequence_test_macros::sequence! {
        physical {
            relation Parents(p:i32) = (&parents);
            relation Candidates(v:i32, tag:i32) = (&candidates);
            consumer canonical;
            l = pipe rename Parents {p -> p};
            copies = pipe rename Parents {p -> q};
            product = pipe probe first [] l,copies;
            chosen = pipe select product if (q = 1);
            projected = pipe project chosen keep {p};
            r = pipe rename Candidates {v -> v, tag -> tag};
            yes = pipe @i0 bounded [projected] with r as [j] key [] ordered v identity [0 <= p exact]
                membership where [0 discharged as [limit] select (v <= p),
                    1 residual as [valid] guard (*v == *tag && *tag >= *p)];
            again = pipe @i1 bounded [yes] with r as [j2] key [] ordered v identity [2 <= p exact]
                membership where [2 discharged as [limit2] select (v <= p),
                    3 residual as [valid2] guard (*v == *tag && *tag >= *p)];
            decorated = pipe bind again with n:i32 = (p.wrapping_add(10));
            return decorated as answer(p,n);
        }
        structures {
            providers { device_columns = ::cq_gpu_runtime::DeviceColumns<_>
                { reads [], build typed, abi columns, bounds resident_columns }; }
            l host scan = @device_columns input { keys 0; columns [i32 => i32] }
                as ::cq_gpu_runtime::DeviceColumns<'static,(i32,)> [];
            copies host scan = @device_columns input { keys 0; columns [i32 => i32] }
                as ::cq_gpu_runtime::DeviceColumns<'static,(i32,)> [];
            r host scan = @device_columns input { keys 0; columns [i32 => i32, i32 => i32] }
                as ::cq_gpu_runtime::DeviceColumns<'static,(i32,i32)> [];
        }
        sequence {
            parents = store rows l; candidates = rows r;
            // The fanout parent count lives only on device. Four product
            // rows fit the filter, so its one-row reservation must replay.
            cut = store capacity 1 map projected map chosen flatten lookup copies [] flatten tile 256 parents;
            accepted = compact yes lookup r [] flatten tile 256 cut;
            // Both witnesses use the same parent ordinals, but their election
            // flags must be independent. No second parent cut is needed.
            twice = compact again lookup r [] accepted;
            // Three surviving bag parents force a retry of the first attempt.
            output_rows = store capacity 1 map decorated twice; output count;
        }
        graded gpu { parents at host; candidates at host; cut at host.device;
            accepted at host.device.block; twice at host.device.block; output_rows at host.device; }
        };
        let mut rows: Vec<(i32,i32)> = output.to_host()?;
        rows.sort_unstable();
        assert_eq!(rows, wanted);
    }
    Ok(())
}
