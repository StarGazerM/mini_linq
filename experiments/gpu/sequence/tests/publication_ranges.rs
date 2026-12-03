//! Publication range providers against a CPU oracle. The probe kernel lives in
//! this package: cuda-oxide names embedded bundles by package, so a test-local
//! `cuda_module` inside cq-gpu-sequence-runtime would shadow its own `build`
//! module.

use std::sync::Arc;

use cq_gpu_sequence_runtime::{
    Auxiliary, Bounds, Buffer, ColumnDescriptor, Counted, Geometry, PayloadDescriptor, PayloadKind, Pool,
    RangeBuilder, Result,
};

const ELEMENT: Geometry = Geometry { block_threads: 256, shared_bytes: 0 };
const AUX: Auxiliary = Auxiliary {
    selection: ELEMENT,
    offsets: ELEMENT,
    range: ELEMENT,
    canon: ELEMENT,
    group: ELEMENT,
    group_reduce: Geometry { block_threads: 256, shared_bytes: 4096 },
    bounds: ELEMENT,
};

#[cuda_host::cuda_module]
mod publication_probe {
    use cq_gpu_sequence_runtime::{device, PublicationView};
    use cuda_device::{kernel, launch_bounds, launch_contract, thread};

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub unsafe fn probe(view: PublicationView, keys: *const i64, count: u32, out: *mut u32) {
        let i = thread::threadIdx_x() as usize;
        if i < count as usize {
            let (lo, hi) = unsafe { device::publication_range(view.index, *keys.add(i)) };
            unsafe {
                *out.add(2 * i) = lo;
                *out.add(2 * i + 1) = hi;
            }
        }
        let len = unsafe { device::publication_len(view.index) };
        if i == 0 {
            unsafe { *out.add(2 * count as usize) = len };
        }
        let mut row = i;
        while row < len as usize {
            unsafe { *out.add(2 * count as usize + 1 + row) = device::range_payload(*view.payload, row as u64) as u32 };
            row += 256;
        }
    }
}

/// Build over `keys` leading columns of `rows` (the last column is the
/// payload) and compare every probe interval and the payload order: exactly,
/// and as counted publications whose capacity exceeds the live rows (the
/// padding rows hold values no live row has).
fn check(pool: &Arc<Pool>, builder: &RangeBuilder, rows: &[Vec<i64>], keys: usize, bounds: Bounds, probes: &[i64]) -> Result<()> {
    check_extent(pool, builder, rows, keys, bounds, probes, None)?;
    for pad in [1, 5000] {
        check_extent(pool, builder, rows, keys, bounds, probes, Some(rows.len() + pad))?;
    }
    Ok(())
}

fn check_extent(pool: &Arc<Pool>, builder: &RangeBuilder, rows: &[Vec<i64>], keys: usize, bounds: Bounds, probes: &[i64],
    capacity: Option<usize>) -> Result<()> {
    // SAFETY: this package's test binary embeds exactly this probe bundle.
    let module = unsafe { publication_probe::load(pool.context())? };
    let prepared = module.prepare_probe(cuda_core::LaunchConfig1D::new(1, 256, 0))?;
    let width = keys + 1;
    let n = rows.len();
    let extent = capacity.unwrap_or(n);
    let mut flat: Vec<i64> = rows.iter().flatten().copied().collect();
    flat.extend(std::iter::repeat_n(12345, width * (extent - n + 1))); // capacity padding
    let mut expected = rows.iter().collect::<Vec<_>>();
    expected.sort_by(|a, b| a[..keys].cmp(&b[..keys]));
    let mut oracle = Vec::new();
    for &key in probes {
        oracle.push(expected.partition_point(|r| r[0] < key) as u32);
        oracle.push(expected.partition_point(|r| r[0] <= key) as u32);
    }
    oracle.push(n as u32);
    let storage = Arc::new(Buffer::from_host(pool.clone(), &flat)?);
    let columns = (0..width)
        .map(|slot| unsafe {
            let column_bounds = if slot < keys { bounds } else { Bounds::Inclusive { min: i64::MIN, max: i64::MAX } };
            ColumnDescriptor::from_rows(storage.clone(), extent, width, slot, column_bounds)
        })
        .collect::<Result<Vec<_>>>()?;
    let payload = [PayloadDescriptor { column: columns[keys].clone(), kind: PayloadKind::I64 }];
    let meta = Buffer::from_host(pool.clone(), &[n as u32, 0, 0, 0])?;
    let poison = Buffer::<u32>::zeroed(pool.clone(), 1)?;
    let owner = match capacity {
        None => builder.build_publication(&columns[..keys], &payload)?,
        Some(capacity) => unsafe {
            builder.build_counted(&columns[..keys], &payload, Counted { meta: meta.ptr(), capacity, poison: poison.ptr() })?
        },
    };
    let queries = Buffer::from_host(pool.clone(), probes)?;
    let output = Buffer::<u32>::zeroed(pool.clone(), 2 * probes.len() + 1 + n)?;
    unsafe {
        if n == 0 && capacity.is_none() {
            assert!(owner.view().index.is_null() && owner.view().payload.is_null());
        }
        module.probe(pool.stream(), &prepared, owner.view(), queries.ptr(), probes.len() as u32, output.ptr())?;
    }
    let output = output.to_host()?;
    assert_eq!(output[..oracle.len()], oracle[..], "probe intervals and live length");
    assert_eq!(poison.to_host()?, [0], "a fitting counted attempt does not poison its hole");
    // Tuples equal on every key may appear in any order; compare as sorted groups.
    let mut got = output[oracle.len()..].iter().map(|&p| rows[p as usize].clone()).collect::<Vec<_>>();
    let mut want = expected.iter().map(|r| (*r).clone()).collect::<Vec<_>>();
    for (g, w) in got.chunk_by_mut(|a, b| a[..keys] == b[..keys]).zip(want.chunk_by_mut(|a, b| a[..keys] == b[..keys])) {
        g.sort();
        w.sort();
    }
    assert_eq!(got, want, "payload order");
    Ok(())
}

/// A counted attempt that missed its capacity, or failed, publishes no rows
/// (no probe can observe its partial rows) and sets the hole's poison word.
#[test]
fn short_or_failed_counted_attempt_publishes_nothing_and_poisons() -> Result<()> {
    let pool = Pool::new(0, 1 << 20, 128 << 20)?;
    let builder = RangeBuilder::new(&pool, &AUX)?;
    let module = unsafe { publication_probe::load(pool.context())? };
    let prepared = module.prepare_probe(cuda_core::LaunchConfig1D::new(1, 256, 0))?;
    let capacity = 6000usize;
    let flat = (0..capacity as i64).flat_map(|i| [i % 7, i]).collect::<Vec<_>>();
    let storage = Arc::new(Buffer::from_host(pool.clone(), &flat)?);
    for (keys, bounds) in [(1, Bounds::Inclusive { min: 0, max: 6 }), (1, Bounds::Inclusive { min: i64::MIN, max: i64::MAX }),
        (0, Bounds::Inclusive { min: 0, max: 6 })] {
        for meta in [[capacity as u32 + 1, 0, 0, 0], [3, 0, 1, 0]] {
            let columns = (0..2).map(|slot| unsafe {
                ColumnDescriptor::from_rows(storage.clone(), capacity, 2, slot,
                    if slot == 0 { bounds } else { Bounds::Inclusive { min: 0, max: capacity as i64 } })
            }).collect::<Result<Vec<_>>>()?;
            let meta = Buffer::from_host(pool.clone(), &meta)?;
            let poison = Buffer::<u32>::zeroed(pool.clone(), 1)?;
            let owner = unsafe {
                builder.build_counted(&columns[..keys], &[PayloadDescriptor { column: columns[1].clone(), kind: PayloadKind::I64 }],
                    Counted { meta: meta.ptr(), capacity, poison: poison.ptr() })?
            };
            let probes = [0i64, 3, 6];
            let queries = Buffer::from_host(pool.clone(), &probes)?;
            let output = Buffer::<u32>::zeroed(pool.clone(), 2 * probes.len() + 1)?;
            unsafe { module.probe(pool.stream(), &prepared, owner.view(), queries.ptr(), probes.len() as u32, output.ptr())? };
            assert_eq!(output.to_host()?, [0; 7], "no probe observes a short or failed attempt");
            assert_eq!(poison.to_host()?, [1], "the hole is poisoned");
        }
    }
    Ok(())
}

fn with_payload(keys: &[Vec<i64>]) -> Vec<Vec<i64>> {
    keys.iter().enumerate().map(|(i, k)| k.iter().copied().chain([i as i64]).collect()).collect()
}

#[test]
fn wide_signed_publication_ranges_follow_the_sorted_live_prefix() -> Result<()> {
    let pool = Pool::new(0, 1 << 20, 128 << 20)?;
    let builder = RangeBuilder::new(&pool, &AUX)?;
    let probes = [i64::MIN, -18, -17, -16, -15, -14, -13, 0, i64::MAX];
    // Four full-width keys (eight sort lanes, two sorter chunks).
    for leading in [vec![], vec![-17, -15, -17, -14, -17], vec![i64::MAX, i64::MIN, -17, i64::MAX, i64::MIN, i64::MAX]] {
        let keys = leading.iter().enumerate()
            .map(|(i, &k)| vec![k, 0, 0, [i64::MAX, i64::MIN, 0][i % 3]]).collect::<Vec<_>>();
        check(&pool, &builder, &with_payload(&keys), 4, Bounds::Inclusive { min: i64::MIN, max: i64::MAX }, &probes)?;
    }
    Ok(())
}

#[test]
fn u32_publication_directory_is_dense_or_sparse_by_exact_device_span() -> Result<()> {
    let pool = Pool::new(0, 1 << 20, 256 << 20)?;
    let builder = RangeBuilder::new(&pool, &AUX)?;
    let top = u32::MAX as i64;
    let u32_bounds = Bounds::Inclusive { min: 0, max: top };
    let cases: [(Vec<i64>, Vec<i64>); 4] = [
        // Dense: a small span far above zero, with holes and duplicates.
        (vec![3_000_017, 3_000_009, 3_000_017, 3_000_011, 3_000_009, 3_000_030],
            vec![0, 3_000_008, 3_000_009, 3_000_010, 3_000_017, 3_000_030, 3_000_031, top]),
        // Sparse: two rows whose span exceeds every dense reservation.
        (vec![7, 7 + (1 << 21), 7],
            vec![0, 6, 7, 8, 1 << 21, 7 + (1 << 21), 8 + (1 << 21), top]),
        // The sentinel's search key would wrap: exact sparse keys.
        (vec![top, top - 1, top],
            vec![0, top - 2, top - 1, top]),
        // A single occurrence.
        (vec![42], vec![41, 42, 43]),
    ];
    for (leading, probes) in &cases {
        let single = leading.iter().map(|&k| vec![k]).collect::<Vec<_>>();
        check(&pool, &builder, &with_payload(&single), 1, u32_bounds, probes)?;
        let pairs = leading.iter().enumerate().map(|(i, &k)| vec![k, (7 - i as i64) % 3]).collect::<Vec<_>>();
        check(&pool, &builder, &with_payload(&pairs), 2, u32_bounds, probes)?;
    }
    Ok(())
}

/// Multi-tile one-sweep sorts with every device pass count (1..4 significant
/// bytes, odd and even, so the result lands in either buffer pair), lanes of
/// unequal width, an all-equal lane (zero passes) and many duplicates.
#[test]
fn multi_tile_lanes_sort_exactly_their_significant_bytes() -> Result<()> {
    let pool = Pool::new(0, 1 << 24, 1 << 30)?;
    let builder = RangeBuilder::new(&pool, &AUX)?;
    let u32_bounds = Bounds::Inclusive { min: 0, max: u32::MAX as i64 };
    let mut seed = 0x2545f4914f6cdd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (n, spans) in [(20_000usize, [1i64 << 5, 1 << 12]), (40_000, [1 << 20, 1 << 31]), (9_000, [1, 1 << 9]),
        (30_000, [1 << 31, 1 << 7])] {
        let offset = 3_000_000i64;
        let rows = (0..n).map(|_| spans.iter()
            .map(|&span| (offset + (next() % span as u64) as i64).min(u32::MAX as i64)).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        let probes = [0, offset, offset + 1, offset + 17, offset + (spans[0] / 2), offset + spans[0] - 1, u32::MAX as i64];
        check(&pool, &builder, &with_payload(&rows), 2, u32_bounds, &probes)?;
        let single = rows.iter().map(|r| vec![r[0]]).collect::<Vec<_>>();
        check(&pool, &builder, &with_payload(&single), 1, u32_bounds, &probes)?;
    }
    Ok(())
}
