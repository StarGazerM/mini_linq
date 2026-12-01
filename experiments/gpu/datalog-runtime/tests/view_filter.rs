//! GPU-FilterView: the device filter and projection against the host model.
use gpu_datalog_runtime::{Column, DeviceRadixRun, Packing, RadixRunParams, SortedBatch, ViewFilter, field_ordinal};
use gpu_device_columns::{Buffer, Pool};

type Result<T = (), E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

const PARAMS: RadixRunParams = RadixRunParams { ratio: 4, radix_bits: 0, merge_tile_rows: 32, block_threads: 256 };

fn random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Sorted distinct packed rows of `source`, drawn so that about half match.
fn rows(source: &Packing, count: usize, draw: impl Fn(&mut u64) -> Vec<i128>) -> Result<Vec<u128>> {
    let mut state = 0x9e37_79b9_7f4a_7c15;
    let mut rows = (0..count).map(|_| source.pack::<u128>(&draw(&mut state))).collect::<std::result::Result<Vec<_>, _>>()?;
    rows.sort();
    rows.dedup();
    Ok(rows)
}

fn check(filter: &ViewFilter, rows: &[u128]) -> Result {
    let pool = Pool::new(0, 0, 0)?;
    let sorter = DeviceRadixRun::<u64, u64, ()>::new_set(pool.clone(), PARAMS, filter.bits())?;
    let batch = if rows.is_empty() {
        // SAFETY: an empty prefix is sorted and unique.
        unsafe { SortedBatch::from_sorted(Buffer::from_host(pool.clone(), &[0_u128])?, 0)? }
    } else {
        // SAFETY: the upload initialized sorted distinct rows.
        unsafe { SortedBatch::from_sorted(Buffer::from_host(pool.clone(), rows)?, rows.len())? }
    };
    // SAFETY: distinct rows of the filter's source packing; injective projection.
    let device = unsafe { filter.filter_project(&sorter, &batch)? };
    let expected = filter.apply_host::<u128, u64>(rows)?;
    assert_eq!(device.buffer().to_host_prefix(device.len())?, expected);
    Ok(())
}

#[test]
#[ignore = "device: GPU-FilterView kernel, flagged selection and sort"]
fn filter_project_matches_host_model() -> Result {
    // R(a: i16, b: u32 code, c: i16, d: u8, e: i16) viewed as R(x, k, y, 7, x):
    // a codec constant, an unsigned literal and a signed repeat (monotone).
    let source = Packing::with_columns(&[Column::I16, Column::U32, Column::I16, Column::U8, Column::I16])?;
    let code = 0x8000_0001_u32;
    let constants = [(1, field_ordinal::<u32>(&code)), (3, field_ordinal::<u8>(&7))];
    let mixed = ViewFilter::new(&source, &constants, &[(4, 0)], &[0, 2])?;
    assert!(mixed.monotone());
    let data = rows(&source, 200_000, |state| {
        let small = |state: &mut u64| (random(state) % 301) as i128 - 150;
        let a = small(state);
        vec![
            a,
            if random(state) % 2 == 0 { code as i128 } else { (random(state) % 3) as i128 },
            small(state),
            if random(state) % 2 == 0 { 7 } else { (random(state) % 9) as i128 },
            if random(state) % 2 == 0 { a } else { small(state) },
        ]
    })?;
    check(&mixed, &data)?;
    check(&mixed, &[])?;
    // R(y, x, y) viewed as R_P(x, y): matching rows need the sort.
    let source = Packing::with_columns(&[Column::I32, Column::U32, Column::I32])?;
    let unordered = ViewFilter::new(&source, &[], &[(2, 0)], &[1, 0])?;
    assert!(!unordered.monotone());
    let data = rows(&source, 200_000, |state| {
        let y = (random(state) % 2001) as i128 - 1000;
        vec![y, (random(state) % 5000) as i128, if random(state) % 2 == 0 { y } else { -y - 1 }]
    })?;
    check(&unordered, &data)
}
