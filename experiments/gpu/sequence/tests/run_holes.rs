//! End-to-end GPU candidates, compared as bags rather than deduplicated sets.
//! Kernel modules use the same CUDA macro / merged-PTX build as other Sequence tests.
use gpu_datalog_runtime::{Buffer, Column, DeviceRadixRun, RadixLayout, RadixRunParams, ScalarTuple, SortedBatch, Packing, Pool, Word};
use std::sync::Arc;
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn runs(pool: &Arc<Pool>, packing: &Packing, rows: &[Vec<Vec<i128>>]) -> Result<Vec<SortedBatch<u64>>> {
    rows.iter()
        .map(|rows| {
            let mut words = rows
                .iter()
                .map(|row| packing.pack::<u64>(row))
                .collect::<Result<Vec<_>>>()?;
            words.sort_unstable();
            // Each candidate batch is sorted/unique; publication admits across batches.
            words.dedup();
            let len = words.len();
            let buffer = Buffer::from_host(pool.clone(), &words)?;
            // SAFETY: this upload is initialized, sorted and unique in the packing's order.
            unsafe { SortedBatch::from_sorted(buffer, len) }
        })
        .collect()
}

fn relation<K: ScalarTuple, W: Word + 'static>(
    pool: Arc<Pool>, packing: Packing, batches: Vec<SortedBatch<W>>,
) -> Result<RadixLayout<K, (), W, u64, ()>> {
    let mut index = DeviceRadixRun::<W,u64,()>::new_set(pool, RadixRunParams {
        ratio: 4, radix_bits: 0, merge_tile_rows: 32, block_threads: 256,
    }, packing.bits())?;
    for batch in batches {
        // SAFETY: fixture keys were encoded with this declared packing.
        let fresh = unsafe { index.fresh(batch.buffer(), batch.len())? };
        // SAFETY: read-only fresh excluded every committed full key.
        unsafe { index.append_sorted(fresh)?; }
    }
    RadixLayout::publish(&index, packing)
}

fn distinct(rows: &[Vec<Vec<i128>>]) -> std::collections::BTreeSet<&Vec<i128>> {
    rows.iter().flatten().collect()
}

fn bag(buffer: &Buffer<u64>, len: usize, packing: &Packing) -> Result<Vec<Vec<i128>>> {
    let mut rows = buffer
        .to_host_prefix(len)?
        .into_iter()
        .map(|word| packing.unpack(word))
        .collect::<Result<Vec<_>>>()?;
    rows.sort();
    Ok(rows)
}

fn join(left: &[Vec<Vec<i128>>], right: &[Vec<Vec<i128>>]) -> Vec<Vec<i128>> {
    let mut expected = Vec::new();
    for l in distinct(left) {
        for r in distinct(right) {
            if l[1] == r[0] {
                expected.push(vec![l[0], r[1]]);
            }
        }
    }
    expected.sort();
    expected
}

#[test]
fn native_word_alias_is_captured_from_the_host_view() -> Result {
    // Deliberately unavailable to the generated cuda_module's `use super::*`.
    type LocalWord = u64;
    let pool = Pool::new(0, 0, 0)?;
    let dp = Packing::with_columns(&[Column::I32, Column::I32])?;
    let ep = Packing::with_columns(&[Column::I32, Column::U32])?;
    let delta_rows = vec![vec![vec![-13, -7]]];
    let edge_rows = vec![vec![vec![-7, 19], vec![8, 23]]];
    let delta = relation::<(i32, i32), LocalWord>(
        pool.clone(), dp.clone(), runs(&pool, &dp, &delta_rows)?,
    )?;
    let edge = relation::<(i32, u32), LocalWord>(
        pool.clone(), ep.clone(), runs(&pool, &ep, &edge_rows)?,
    )?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(native_local_word);
    assert_eq!(
        bag(result.buffer(), result.len(), result.packing())?,
        join(&delta_rows, &edge_rows),
    );
    Ok(())
}

#[test]
fn delta_edge_runs_empty_delta_and_retry() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let dp = Packing::with_columns(&[Column::I32, Column::I32])?;
    let ep = Packing::with_columns(&[Column::I32, Column::U32])?;
    let edge_rows = vec![
        vec![],
        (0..4097).map(|z| vec![-7, z]).collect(),
        vec![vec![-7, 0], vec![9, u32::MAX as i128]],
        vec![],
    ];
    let edge = relation::<(i32,u32),u64>(
        pool.clone(),
        ep.clone(),
        runs(&pool, &ep, &edge_rows)?,
    )?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool.clone());
    cq_gpu_runtime::enable_arena_timing(false);
    for delta_rows in [
        vec![vec![vec![-13, -7], vec![i32::MIN as i128, 9]]],
        vec![vec![]],
    ] {
        let delta = relation::<(i32,i32),u64>(
            pool.clone(),
            dp.clone(),
            runs(&pool, &dp, &delta_rows)?,
        )?;
        let result = cq_gpu_sequence_test_macros::planned_arena_hole!(linear);
        assert_eq!(
            bag(result.buffer(), result.len(), result.packing())?,
            join(&delta_rows, &edge_rows)
        );
        assert!(cq_gpu_runtime::take_last_timings().is_none());
    }
    cq_gpu_runtime::enable_arena_timing(true);
    let delta_rows = vec![vec![vec![-13, -7]]];
    let delta = relation::<(i32,i32),u64>(
        pool.clone(),
        dp.clone(),
        runs(&pool, &dp, &delta_rows)?,
    )?;
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(linear);
    let timing = cq_gpu_runtime::take_last_timings();
    cq_gpu_runtime::enable_arena_timing(false);
    assert!(timing.is_some());
    assert_eq!(
        bag(result.buffer(), result.len(), result.packing())?,
        join(&delta_rows, &edge_rows)
    );
    // Opt-in artifact location avoids writing into the source tree during tests.
    if let Some(path) = std::env::var_os("CQ_RUN_HOLE_SOURCE") {
        std::fs::write(
            path,
            cq_gpu_sequence_test_macros::arena_hole_source!(linear),
        )?;
    }
    Ok(())
}

#[test]
fn previous_count_is_only_a_hint_and_retained_batches_stay_immutable() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let dp = Packing::with_columns(&[Column::I32, Column::I32])?;
    let ep = Packing::with_columns(&[Column::I32, Column::U32])?;
    let edge_rows = vec![vec![vec![7, 11], vec![7, 12]]];
    let edge = relation::<(i32,u32),u64>(
        pool.clone(),
        ep.clone(),
        runs(&pool, &ep, &edge_rows)?,
    )?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool.clone());
    let mut retained = Vec::new();
    for (rows, attempts) in [(1, 2), (2, 1), (1, 1), (0, 1), (1, 1)] {
        let delta_rows = vec![(0..rows).map(|x| vec![x, 7]).collect::<Vec<_>>()];
        let delta = relation::<(i32,i32),u64>(
            pool.clone(),
            dp.clone(),
            runs(&pool, &dp, &delta_rows)?,
        )?;
        let before = gpu_datalog_runtime::readback_count();
        let result = cq_gpu_sequence_test_macros::planned_arena_hole_previous!(linear);
        assert_eq!(gpu_datalog_runtime::readback_count() - before, attempts);
        assert_eq!(arena.previous_count(), result.len());
        let expected = join(&delta_rows, &edge_rows);
        assert_eq!(
            bag(result.buffer(), result.len(), result.packing())?,
            expected
        );
        retained.push((result, expected));
    }
    for (result, expected) in retained {
        assert_eq!(
            bag(result.buffer(), result.len(), result.packing())?,
            expected
        );
    }
    arena.clear();
    assert_eq!(arena.previous_count(), 0);
    Ok(())
}

#[test]
fn head_dispatches_share_count_and_keys_but_not_claim_cursors() -> Result {
    use gpu_datalog_runtime::{CandidateArena, EpochCut, EpochMember};
    let pool = Pool::new(0, 0, 0)?;
    let packing = Packing::with_columns(&[Column::I32, Column::U32])?;
    let group = EpochCut::new(pool.clone(), &[EpochMember::Head; 2])?;
    let mut arena = CandidateArena::new(pool.clone());
    arena.begin_head(&group, 1, packing.clone(), 0)?;
    // Exceed both the retained slot's capacity and the sharing threshold.
    let per_hole = (arena.head_capacity() / 2 + 17).max(50_000);
    let rows = vec![(0..per_hole).map(|i| vec![-7, i as i128]).collect::<Vec<_>>()];
    let edge = relation::<(i32, u32), u64>(
        pool.clone(), packing.clone(), runs(&pool, &packing, &rows)?,
    )?;
    // RootSelect must retain the first root and discard the second. The single
    // hot key leaves enough child batches for idle blocks to steal.
    let dp = Packing::with_columns(&[Column::I32, Column::I32])?;
    let delta_rows = vec![vec![vec![-7, -7], vec![8, 9]]];
    let delta = relation::<(i32, i32), u64>(
        pool.clone(), dp.clone(), runs(&pool, &dp, &delta_rows)?,
    )?;
    let append = |mut arena: &mut CandidateArena, publish: bool| {
        cq_gpu_sequence_test_macros::planned_head_hole!(reserve_previous gated_native_linear)
    };
    let resume = |mut arena: &mut CandidateArena, publish: bool| {
        cq_gpu_sequence_test_macros::planned_head_hole!(frontier; reserve_previous gated_native_linear)
    };
    if option_env!("CQ_EXPANSION_COUNTERS").is_some() {
        // Diagnostics need a validated count per hole; even this eligible join
        // must publish privately instead of appending to the active group.
        let result = resume(&mut arena, true).unwrap();
        assert_eq!(bag(result.buffer(), result.len(), result.packing())?, rows[0]);
        assert_eq!(arena.previous_count(), per_hole);
        assert_eq!(append(&mut arena, false).unwrap().len(), 0);
        assert_eq!(group.read()?, [0; 4]);
        return Ok(());
    }
    for replay in [false, true] {
        let before = gpu_datalog_runtime::readback_count();
        assert!(append(&mut arena, true).is_none());
        assert!(resume(&mut arena, true).is_none());
        assert_eq!(gpu_datalog_runtime::readback_count(), before);
        assert_eq!(group.record(&group.read()?, 1), (2 * per_hole, false));
        assert_eq!(gpu_datalog_runtime::readback_count(), before + 1);
        if !replay {
            arena.retry_head(2 * per_hole)?;
        }
    }
    // SAFETY: the replay fit both complete appends, as checked above.
    let batch = unsafe { arena.finish_head(2 * per_hole)? };
    group.complete(1);
    let mut expected: Vec<_> = rows[0].iter().chain(&rows[0]).cloned().collect();
    expected.sort();
    assert_eq!(bag(batch.buffer(), batch.len(), batch.packing())?, expected);
    // No active head: a closed gate must not acquire a target or a lease.
    assert!(append(&mut arena, false).is_none());

    // The same spread join keeps private completion under ordinary reserve.
    let publish = true;
    let fallback = cq_gpu_sequence_test_macros::planned_head_hole!(reserve gated_native_linear).unwrap();
    assert_eq!(bag(fallback.buffer(), fallback.len(), fallback.packing())?, rows[0]);

    arena.begin_head(&group, 1, packing.clone(), 1)?;
    let (_, _, cursor) = arena.head_target(&packing)?;
    // SAFETY: seed only the active head's cursor on the writer stream. A
    // single reservation now wraps without materializing 2^32 candidates.
    unsafe {
        cuda_core::simt::memory::memset_d8_async(
            cursor as u64, 0xff, std::mem::size_of::<u32>(), pool.stream().cu_stream(),
        )?;
    }
    assert!(resume(&mut arena, true).is_none());
    let (rows, failed) = group.record(&group.read()?, 1);
    assert!(failed);
    // A later hole can use the reset dispatch scratch but cannot clear the
    // head's sticky failure. Do not publish the failed prefix.
    assert!(append(&mut arena, true).is_none());
    assert_eq!(group.record(&group.read()?, 1), (rows + per_hole, true));
    Ok(())
}

#[test]
fn nonlinear_delta_full_visits_every_full_run() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let packing = Packing::with_columns(&[Column::I32, Column::I32])?;
    let rows = vec![
        vec![vec![-3, -2], vec![-2, 5]],
        vec![],
        vec![vec![5, -3], vec![-3, -2]],
        vec![vec![-2, 8], vec![8, -3]],
    ];
    let delta_rows = vec![vec![vec![-11, -3], vec![-12, -2], vec![17, 5], vec![19, 8]]];
    let delta = relation::<(i32,i32),u64>(
        pool.clone(),
        packing.clone(),
        runs(&pool, &packing, &delta_rows)?,
    )?;
    let full = relation::<(i32,i32),u64>(
        pool.clone(),
        packing.clone(),
        runs(&pool, &packing, &rows)?,
    )?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(nonlinear);
    assert_eq!(
        bag(result.buffer(), result.len(), result.packing())?,
        join(&delta_rows, &rows)
    );
    Ok(())
}

#[test]
fn two_edge_occurrences_keep_independent_lookup_positions() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let dp = Packing::with_columns(&[Column::I32, Column::I32])?;
    let ep = Packing::with_columns(&[Column::I32, Column::U32])?;
    let delta_rows = vec![vec![vec![-2, 7], vec![7, -2], vec![-2, -2]]];
    let edge_rows = vec![
        vec![vec![-2, 0], vec![7, u32::MAX as i128]],
        vec![],
        vec![vec![-2, 11], vec![7, 12]],
        vec![vec![-2, 0]],
    ];
    let delta = relation::<(i32,i32),u64>(
        pool.clone(),
        dp.clone(),
        runs(&pool, &dp, &delta_rows)?,
    )?;
    let edge = relation::<(i32,u32),u64>(
        pool.clone(),
        ep.clone(),
        runs(&pool, &ep, &edge_rows)?,
    )?;
    let mut expected = Vec::new();
    for d in distinct(&delta_rows) {
        for l in distinct(&edge_rows).into_iter().filter(|e| e[0] == d[0]) {
            for r in distinct(&edge_rows).into_iter().filter(|e| e[0] == d[1]) {
                expected.push(vec![l[1], r[1]]);
            }
        }
    }
    expected.sort();
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(double);
    assert_eq!(
        bag(result.buffer(), result.len(), result.packing())?,
        expected
    );
    Ok(())
}

#[test]
fn anti_membership_checks_all_blocked_runs_without_multiplying_rows() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let dp = Packing::with_columns(&[Column::I32, Column::I32])?;
    let bp = Packing::with_columns(&[Column::I32])?;
    let delta_rows = vec![
        vec![vec![-5, 1], vec![-2, 2], vec![8, -9]],
        vec![vec![-5, 1]],
    ];
    let blocked_rows = vec![vec![], vec![vec![-2]], vec![vec![8]], vec![vec![-2]]];
    let delta = relation::<(i32,i32),u64>(
        pool.clone(),
        dp.clone(),
        runs(&pool, &dp, &delta_rows)?,
    )?;
    let blocked = relation::<(i32,),u64>(
        pool.clone(),
        bp.clone(),
        runs(&pool, &bp, &blocked_rows)?,
    )?;
    let mut expected: Vec<_> = delta_rows
        .iter()
        .flatten()
        .filter(|d| !blocked_rows.iter().flatten().any(|b| b[0] == d[0]))
        .cloned()
        .collect();
    expected.sort();
    expected.dedup();
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(anti);
    assert_eq!(
        bag(result.buffer(), result.len(), result.packing())?,
        expected
    );
    let fixtures::StructuresStack { physical, structures: native } = fixtures::fixture("native_anti");
    assert!(
        cq_lang_structures::contract::check(&physical, &native)?
            .built
            .is_empty()
    );
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(native_anti);
    assert_eq!(
        bag(result.buffer(), result.len(), result.packing())?,
        expected
    );
    Ok(())
}

#[test]
fn multi_run_scan_admits_boundary_duplicates_and_preserves_unsigned_symbols() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let packing = Packing::with_columns(&[Column::I32, Column::U32])?;
    let rows = vec![
        vec![],
        vec![vec![i32::MIN as i128, u32::MAX as i128]],
        vec![vec![-1, 0], vec![4, 19]],
        vec![],
        vec![vec![-1, 0]],
        vec![],
    ];
    let edge = relation::<(i32,u32),u64>(
        pool.clone(),
        packing.clone(),
        runs(&pool, &packing, &rows)?,
    )?;
    let mut expected: Vec<_> = rows.iter().flatten().cloned().collect();
    expected.sort();
    expected.dedup();
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(scan);
    assert_eq!(
        bag(result.buffer(), result.len(), result.packing())?,
        expected
    );
    Ok(())
}

#[test]
fn wide_multi_run_scan_preserves_both_word_halves() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let packing = Packing::with_columns(&[Column::I32; 4])?;
    let rows = vec![
        vec![],
        vec![vec![i32::MIN as i128, i32::MAX as i128, -1, 0], vec![-1, 0, 1, 2]],
        vec![vec![i32::MAX as i128, i32::MIN as i128, 3, -4]],
        vec![],
        vec![vec![-1, 0, 1, 2], vec![1i128 << 20, -(1i128 << 28), 7, 9]],
    ];
    let mut uploaded = Vec::new();
    for run in &rows {
        let mut words = run
            .iter()
            .map(|row| packing.pack::<u128>(row))
            .collect::<Result<Vec<_>>>()?;
        words.sort_unstable();
        words.dedup();
        let len = words.len();
        let buffer = Buffer::from_host(pool.clone(), &words)?;
        // SAFETY: every uploaded word is initialized and the run is sorted/unique.
        uploaded.push(unsafe { SortedBatch::from_sorted(buffer, len)? });
    }
    let edge = relation::<(i32,i32,i32,i32),u128>(pool.clone(), packing, uploaded)?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(wide_scan);
    assert_eq!(result.packing().word_bits(), 128);
    let lanes = result.buffer().to_host_prefix(result.len() * 2)?;
    let mut actual = lanes
        .chunks_exact(2)
        .map(|lanes| {
            let word = lanes[0] as u128 | ((lanes[1] as u128) << 64);
            result.packing().unpack(word)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut expected: Vec<_> = rows.into_iter().flatten().collect();
    actual.sort();
    expected.sort();
    expected.dedup();
    assert_eq!(actual, expected);
    Ok(())
}

#[path = "support/run_holes.rs"]
mod fixtures;

#[test]
fn run_binding_accepts_a_source_present_nonleading_lookup_key() {
    let fixtures::StructuresStack { mut physical, structures: mut source } = fixtures::fixture("nonlinear");
    // Keep the lawful lookup [y], but store the full rows physically as (z,y).
    let columns = &mut physical.program.declarations[1].columns;
    *columns = std::mem::take(columns).into_iter().rev().collect();
    source
        .structures
        .declare(&cq_gpu_sequence::providers::declarations())
        .unwrap();
    cq_gpu_sequence_core::runs::bind(&physical, &source).unwrap();
}

#[test]
fn run_binding_rejects_an_index_without_the_join_prefix() {
    let fixtures::StructuresStack { physical, structures: mut source } = fixtures::fixture("linear");
    source.structures.entries[2] =
        syn::parse_quote!(e = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider [z][y];);
    source.structures.declare(&cq_gpu_sequence::providers::declarations()).unwrap();
    assert!(cq_gpu_sequence_core::runs::bind(&physical, &source).is_err());
}

#[test]
fn run_binding_rejects_lookup_key_outside_recorded_layout() {
    let fixtures::StructuresStack { physical, structures: mut source } = fixtures::fixture("linear");
    source.structures.entries[2] = syn::parse_quote!(e = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider [missing][z];);
    source
        .structures
        .declare(&cq_gpu_sequence::providers::declarations())
        .unwrap();
    assert!(cq_gpu_sequence_core::runs::bind(&physical, &source).is_err());
}

#[test]
fn native_host_lookup_uses_supplied_runs_without_building() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let dp = Packing::with_columns(&[Column::I32, Column::I32])?;
    let ep = Packing::with_columns(&[Column::I32, Column::U32])?;
    let left = vec![vec![vec![-13, -7], vec![2, 9]]];
    let right = vec![vec![vec![-7, 0], vec![9, 4]], vec![vec![-7, 8]], vec![]];
    let delta = relation::<(i32,i32),u64>(
        pool.clone(),
        dp.clone(),
        runs(&pool, &dp, &left)?,
    )?;
    let edge = relation::<(i32,u32),u64>(
        pool.clone(),
        ep.clone(),
        runs(&pool, &ep, &right)?,
    )?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(native_linear);
    assert_eq!(
        bag(result.buffer(), result.len(), result.packing())?,
        join(&left, &right)
    );
    Ok(())
}

#[test]
fn native_host_lookup_accepts_a_leading_full_key_column() {
    let fixtures::StructuresStack { physical, structures: mut source } = fixtures::fixture("native_linear");
    source.structures.entries[1] = syn::parse_quote!(e host scan = @radix_relation input { keys 2; columns [[0] i32 => i32, [1] u32 => u32] } radix { word u64; offset u64; ratio 4; radix_bits 0; merge_tile 32 } as ::gpu_datalog_runtime::RadixLayout<(i32,u32),(),u64,u64,()> [];);
    source.structures.entries[2] = syn::parse_quote!(e host result(joined) = @radix_relation input { keys 2; columns [[0] i32 => i32, [1] u32 => u32] } radix { word u64; offset u64; ratio 4; radix_bits 0; merge_tile 32 } as ::gpu_datalog_runtime::RadixLayout<(i32,u32),(),u64,u64,()> [y];);
    source
        .structures
        .declare(&cq_gpu_sequence::providers::declarations())
        .unwrap();
    let physical = &physical;
    let bound = cq_gpu_sequence_core::runs::bind(physical, &source).unwrap();
    let sequence = cq_sequence_lowering::compile(physical, &bound).unwrap();
    let machine = cq_gpu_sequence::machine();
    let sequence = cq_gpu_sequence_core::runs::record_representation(physical, &bound, &sequence).unwrap();
    let planned =
        cq_sequence_plan::decompose(physical, &bound, &sequence, &machine, &cq_gpu_sequence::catalog()).unwrap();
    let analysis = cq_lang_sequence::check_grading(&planned.physical, &planned.structures, &planned.program, &machine).unwrap();
    cq_gpu_sequence_core::translate_arena(
        &planned.physical,
        &planned.structures,
        &planned.program,
        &analysis,
        &syn::parse_quote!(&mut arena),
    )
    .unwrap();
}

#[test]
fn host_captures_are_lazy_once_per_invocation_and_survive_retry() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let packing = Packing::with_columns(&[Column::I32, Column::U32])?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool.clone());
    for length in [0usize, 4097, 0, 4097] {
        let calls = std::cell::Cell::new([0usize; 3]);
        let host_key = || {
            let mut counts = calls.get();
            counts[0] += 1;
            calls.set(counts);
            -7i32
        };
        let allow = || {
            let mut counts = calls.get();
            counts[1] += 1;
            calls.set(counts);
            true
        };
        let host_value = || {
            let mut counts = calls.get();
            counts[2] += 1;
            calls.set(counts);
            23u32
        };
        let rows = vec![(0..length).map(|value| vec![-7, value as i128]).collect()];
        let edge = relation::<(i32,u32),u64>(
            pool.clone(),
            packing.clone(),
            runs(&pool, &packing, &rows)?,
        )?;
        let result = cq_gpu_sequence_test_macros::planned_arena_hole!(capture);
        assert_eq!(
            bag(result.buffer(), result.len(), result.packing())?,
            vec![vec![-7, 23]; length]
        );
        assert_eq!(calls.get(), [usize::from(length != 0); 3]);
    }
    Ok(())
}

#[test]
fn packed_filter_publishes_device_rows_for_whole_lookup() {
    use cq_lang_sequence::gpu::realization::{SourceOrigin, Step};
    let fixtures::StructuresStack { physical, structures } = fixtures::fixture("encoded_filtered_whole");
    let structures = cq_gpu_sequence_core::runs::bind(&physical, &structures).unwrap();
    let source = cq_sequence_lowering::compile(&physical, &structures).unwrap();
    let source = cq_gpu_sequence_core::runs::record_representation(&physical, &structures, &source).unwrap();
    assert!(source.representation.encoded.contains("tag"));
    let machine = cq_gpu_sequence::machine();
    let mut catalog = cq_gpu_sequence::catalog();
    catalog.codecs.push(cq_lang_sequence::CodecToken {
        codec_id: Some(cq_lang_structures::CodecId(0)),
        codec: Some(syn::parse_quote!(TagCodec)),
        ..catalog.codecs[0].clone()
    });
    let plan = cq_sequence_plan::decompose(&physical, &structures, &source, &machine, &catalog).unwrap();
    let analysis = cq_lang_sequence::check_grading(&plan.physical, &plan.structures, &plan.program, &machine).unwrap();
    let realized = &analysis.gpu_bindings.realization;
    assert_eq!(realized.rejection, None);
    assert!(realized.whole_lookups.contains("selected"));
    assert!(!realized.sources.contains_key("selected"));
    assert!(realized.sources.values().all(|s| matches!(s.origin, SourceOrigin::RadixRelation { .. })));
    assert!(realized.steps.iter().any(|(_, step)| matches!(step, Step::Dispatch { result, .. } if result == "selected")));
    assert!(!realized.steps.iter().any(|(_, step)| matches!(step, Step::Upload { .. })));
    cq_gpu_sequence_core::translate_arena(&plan.physical, &plan.structures, &plan.program, &analysis, &syn::parse_quote!(&mut arena)).unwrap();
}

#[test]
fn packed_filter_whole_lookup_preserves_projected_bags() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let dp = Packing::with_columns(&[Column::I32])?;
    let ep = Packing::with_columns(&[Column::U32, Column::U16])?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool.clone());
    for (drivers, edges, wanted) in [
        (vec![vec![vec![-3], vec![8]]],
         vec![vec![vec![7, 1], vec![9, 3]], vec![vec![7, 1], vec![7, 2]]], 7u32),
        (vec![vec![vec![8]]], vec![vec![vec![9, 3]]], 7),
        (vec![vec![vec![8]]], vec![vec![]], 7),
        (vec![vec![]], vec![vec![vec![7, 1]]], 7),
    ] {
        let driver = relation::<(i32,), u64>(pool.clone(), dp.clone(), runs(&pool, &dp, &drivers)?)?;
        let edge = relation::<(u32,u16), u64>(pool.clone(), ep.clone(), runs(&pool, &ep, &edges)?)?;
        let result = cq_gpu_sequence_test_macros::planned_arena_hole!(filtered_whole);
        let mut expected = Vec::new();
        for driver in distinct(&drivers) {
            for edge in distinct(&edges) {
                if edge[0] == i128::from(wanted) {
                    expected.push(vec![driver[0], edge[0]]);
                }
            }
        }
        expected.sort();
        assert_eq!(bag(result.buffer(), result.len(), result.packing())?, expected);
    }
    Ok(())
}

#[test]
fn constant_atom_filters_before_projection_exactly_like_cpu() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let packing = Packing::with_columns(&[Column::I32, Column::U32])?;
    let rows = vec![
        vec![],
        vec![vec![-7, 0], vec![4, 19]],
        vec![vec![-7, u32::MAX as i128], vec![-7, 0]],
    ];
    let edge = relation::<(i32,u32),u64>(
        pool.clone(),
        packing.clone(),
        runs(&pool, &packing, &rows)?,
    )?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(constant_atom);
    let mut expected = rows
        .iter()
        .flatten()
        .filter(|row| row[0] == -7)
        .map(|row| vec![row[1]])
        .collect::<Vec<_>>();
    expected.sort();
    expected.dedup();
    assert_eq!(
        bag(result.buffer(), result.len(), result.packing())?,
        expected
    );
    Ok(())
}

fn wide_runs<W: gpu_datalog_runtime::Word>(
    pool: &Arc<Pool>,
    packing: &Packing,
    rows: &[Vec<Vec<i128>>],
) -> Result<Vec<SortedBatch<W>>> {
    rows.iter()
        .map(|rows| {
            let mut words = rows
                .iter()
                .map(|row| packing.pack::<W>(row))
                .collect::<Result<Vec<_>>>()?;
            words.sort_unstable();
            words.dedup();
            let length = words.len();
            let buffer = Buffer::from_host(pool.clone(), &words)?;
            // SAFETY: every word was initialized above, then sorted and deduplicated.
            unsafe { SortedBatch::from_sorted(buffer, length) }
        })
        .collect()
}

#[test]
fn three_lane_scan_decodes_cross_lane_fields_and_publishes_exact_bag() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let packing = Packing::with_fields(&[(21, true), (31, true), (27, true), (29, true), (31, true), (27, true)])?;
    let rows = vec![
        vec![],
        vec![vec![-(1i128 << 20), -7, (1i128 << 26) - 1, 2, 3, 4], vec![-1, 3, 0, -5, 6, 7]],
        vec![
            vec![-1, 3, 0, -5, 6, 7],
            vec![(1i128 << 20) - 1, -(1i128 << 30), -(1i128 << 26), 0, 1, 2],
        ],
    ];
    let edge = relation::<(i32,i32,i32,i32,i32,i32),[u64;3]>(
        pool.clone(),
        packing.clone(),
        wide_runs::<[u64; 3]>(&pool, &packing, &rows)?,
    )?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(wide3_scan);
    let words = result.buffer().to_host_prefix(result.len() * 3)?;
    let mut actual = words
        .chunks_exact(3)
        .map(|word| result.packing().unpack([word[0], word[1], word[2]]))
        .collect::<Result<Vec<_>>>()?;
    let mut expected: Vec<_> = rows.into_iter().flatten().collect();
    actual.sort();
    expected.sort();
    expected.dedup();
    assert_eq!(actual, expected);
    Ok(())
}

#[test]
fn four_lane_scan_decodes_cross_lane_fields_and_publishes_exact_bag() -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let packing = Packing::with_fields(&[(31, true); 8])?;
    let rows = vec![
        vec![],
        vec![vec![-(1i128 << 30), -7, (1i128 << 30) - 1, 3, -9, 5, 6, 7]],
        vec![
            vec![-(1i128 << 30), -7, (1i128 << 30) - 1, 3, -9, 5, 6, 7],
            vec![-1, (1i128 << 30) - 1, 0, -(1i128 << 30), 4, 3, 2, 1],
        ],
    ];
    let edge = relation::<(i32,i32,i32,i32,i32,i32,i32,i32),[u64;4]>(
        pool.clone(),
        packing.clone(),
        wide_runs::<[u64; 4]>(&pool, &packing, &rows)?,
    )?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(wide4_scan);
    let words = result.buffer().to_host_prefix(result.len() * 4)?;
    let mut actual = words
        .chunks_exact(4)
        .map(|word| {
            result
                .packing()
                .unpack([word[0], word[1], word[2], word[3]])
        })
        .collect::<Result<Vec<_>>>()?;
    let mut expected: Vec<_> = rows.into_iter().flatten().collect();
    actual.sort();
    expected.sort();
    expected.dedup();
    assert_eq!(actual, expected);
    Ok(())
}

#[test]
fn wide_domain_key_is_refused_but_wide_computed_canonical_field_is_exact() -> Result {
    type Wide = gpu_datalog_runtime::RadixLayout<(i64,), (), u64, u64, ()>;
    let error = Wide::check_schema(&Packing::with_columns(&[Column::I64])?)
        .err().expect("64-bit domain key must be refused");
    assert!(error.to_string().contains("32"));
    let pool = Pool::new(0, 0, 0)?;
    let packing = Packing::with_fields(&[(5, false)])?;
    let rows = vec![vec![vec![1], vec![7], vec![31]]];
    let edge = relation::<(u32,),u64>(pool.clone(), packing.clone(), wide_runs::<u64>(&pool, &packing, &rows)?)?;
    let mut arena = gpu_datalog_runtime::CandidateArena::new(pool);
    let result = cq_gpu_sequence_test_macros::planned_arena_hole!(wide_computed);
    let words = result.buffer().to_host_prefix(result.len() * 2)?;
    let mut actual = words.chunks_exact(2)
        .map(|word| result.packing().unpack(word[0] as u128 | ((word[1] as u128) << 64)))
        .collect::<Result<Vec<_>>>()?;
    actual.sort();
    assert_eq!(actual, vec![vec![1, (1i128 << 50) + 1], vec![7, (1i128 << 50) + 7], vec![31, (1i128 << 50) + 31]]);
    Ok(())
}

/// GPU-CountedLaunch (R11Stage6 §3a): a head-eligible join captured inside a
/// conditional graph body (where allocation nodes are illegal) reads its root
/// count from a device word and appends to a `resident::Counted` bag. The
/// same captured launch then serves every count and lease: full and prefix
/// domains, an empty domain, a capacity miss whose replay after a lease swap
/// is exact, and an invalid (paged) lease. The graph launches read nothing back.
#[test]
fn counted_launch_appends_to_a_device_bag_inside_a_graph() -> Result {
    use gpu_datalog_runtime::resident::{Counted, Failure, Lease, SccGraph};
    use gpu_datalog_runtime::{CandidateArena, CountedTarget};
    // `Pool::new` runs on the legacy default stream, which can never join a
    // capture (CUDA 906). A resident SCC's writers run on a non-blocking lane.
    let pool = Pool::new(0, 0, 0)?.lane()?;
    cq_gpu_runtime::enable_arena_timing(false);
    let dp = Packing::with_columns(&[Column::I32, Column::I32])?;
    let ep = Packing::with_columns(&[Column::I32, Column::U32])?;
    let out = Packing::with_columns(&[Column::I32, Column::U32])?;
    let fan = 5000usize;
    let mut edges = vec![vec![-7, 3], vec![5, 1], vec![5, 2]];
    edges.extend((0..fan as i128).map(|z| vec![9, z]));
    let edge_rows = vec![edges];
    // One sorted run: its root positions are these rows in this order.
    let all = vec![vec![-13, 9], vec![-2, -7], vec![4, 5], vec![8, 100]];
    let delta = relation::<(i32, i32), u64>(pool.clone(), dp.clone(), runs(&pool, &dp, &[all.clone()])?)?;
    let edge = relation::<(i32, u32), u64>(pool.clone(), ep.clone(), runs(&pool, &ep, &edge_rows)?)?;
    let record = Buffer::<Counted>::zeroed(pool.clone(), 1)?;
    let domain = Buffer::<u64>::zeroed(pool.clone(), 1)?;
    let taken = Buffer::<u64>::from_host(pool.clone(), &[1])?;
    let big = Buffer::<u64>::zeroed(pool.clone(), fan + 16)?;
    let small = Buffer::<u64>::zeroed(pool.clone(), 2)?;
    let mut arena = CandidateArena::new(pool.clone());
    arena.bind_counted(Some(CountedTarget { bag: record.ptr(), domain: domain.ptr(), packing: out.clone() }));
    let publish = true;
    let set = |rows: &Buffer<u64>, capacity: usize, page_rows: u32, count: u64| -> Result {
        let lease = Lease { base: rows.ptr() as u64, capacity: capacity as u64, page_rows, layout: 0 };
        // SAFETY: host setup between launches on the launch stream.
        unsafe {
            record.write_async(&[Counted { lease, ..Counted::default() }])?;
            domain.write_async(&[count])?;
        }
        Ok(())
    };
    // Setup before capture: module load, launch caches and resident words.
    set(&big, fan + 16, 0, 0)?;
    cq_gpu_sequence_test_macros::planned_counted_hole!(reserve_previous gated_native_linear);
    assert_eq!(record.to_host()?[0].live, 0);
    let before = gpu_datalog_runtime::readback_count();
    let graph = SccGraph::build(&pool, 1, |scope| {
        let condition = scope.condition()?;
        scope.set(&condition, taken.ptr(), std::ptr::null(), std::ptr::null())?;
        scope.when(&condition, |body| {
            let (fork, join) = (pool.context().new_event(None)?, pool.context().new_event(None)?);
            fork.record(body.stream())?;
            pool.stream().wait(&fork)?;
            cq_gpu_sequence_test_macros::planned_counted_hole!(reserve_previous gated_native_linear);
            join.record(pool.stream())?;
            body.stream().wait(&join)?;
            Ok(())
        })
    })?;
    assert_eq!(gpu_datalog_runtime::readback_count(), before, "capture read nothing back");
    let run = |rows: &Buffer<u64>, capacity: usize, page_rows: u32, count: u64| -> Result<Counted> {
        set(rows, capacity, page_rows, count)?;
        graph.launch(pool.stream())?;
        Ok(record.to_host()?[0])
    };
    for count in [4usize, 2, 0] {
        let expected = join(&[all[..count].to_vec()], &edge_rows);
        let result = run(&big, fan + 16, 0, count as u64)?;
        assert_eq!((result.live as usize, result.status), (expected.len(), 0), "count {count}");
        assert_eq!(bag(&big, expected.len(), &out)?, expected, "count {count}");
    }
    // A capacity miss requests every row and writes only below the capacity.
    let expected = join(&[all.clone()], &edge_rows);
    let missed = run(&small, 2, 0, 4)?;
    assert_eq!((missed.live as usize, missed.status), (expected.len(), 0));
    assert!(bag(&small, 2, &out)?.iter().all(|row| expected.contains(row)));
    // The cut's exact retry swaps the lease; the same captured launch replays.
    let replayed = run(&big, expected.len(), 0, 4)?;
    assert_eq!((replayed.live as usize, replayed.status), (expected.len(), 0));
    assert_eq!(bag(&big, expected.len(), &out)?, expected);
    // A paged lease is not a writer's: the bag fails, sticky.
    assert_eq!(run(&big, fan, 512, 4)?.status, Failure::InvalidLease as u32);
    assert_eq!(gpu_datalog_runtime::readback_count(), before, "graph launches read nothing back");
    Ok(())
}
