use cuda_device::thread;
use gpu_device_columns::{decode_source, SourceView};
use rccl_cub::__private::{self as radix, RadixKey};

/// One warp owns this many consecutive directory entries.
pub(crate) const DIRECTORY_TILE: usize = 256;

/// RCCL's pinned u32-key/u32-value radix policy (sm_80+): single-tile items
/// per thread, one-sweep items per thread, and its shared-memory extents.
pub(crate) const TIGHT_SINGLE_ITEMS: usize = radix::radix_single_items(4);
pub(crate) const TIGHT_ITEMS: usize = radix::radix_items(17, 4);
pub(crate) const TIGHT_THREADS: usize = 384;
const TIGHT_UNION_BYTES: usize = TIGHT_THREADS * TIGHT_ITEMS * 4;
const TIGHT_SHARED_BYTES: usize = radix::radix_shared_bytes(TIGHT_ITEMS, 4);
/// u32 keys take at most four 8-bit one-sweep passes.
pub(crate) const TIGHT_PASSES: usize = 4;

/// Live rows of a publication whose extent is `rows`. A null `count` means the
/// extent is exact. Otherwise `count` is the producing dispatch's metadata:
/// word 0 is the whole-attempt demand (it may exceed the extent) and word 2 a
/// sticky failure. A short or failed attempt has no live rows; the first
/// thread of the grid then sets the hole's `poison` word (idempotent), which
/// the hole's final dispatch reports as a shortfall distinct from failure.
#[cuda_device::device]
#[inline(always)]
pub(crate) unsafe fn live_rows(rows: u32, count: *const u32, poison: *mut u32) -> u32 {
    if count.is_null() {
        return rows;
    }
    let (demand, failed) = unsafe { (*count, *count.add(2)) };
    if failed == 0 && demand <= rows {
        return demand;
    }
    if thread::index_1d().get() == 0 && !poison.is_null() {
        unsafe { *poison = 1 };
    }
    0
}

/// Exact extrema of one sort lane, written by its first consumer:
/// `[min, !max]`, both initialized to `u32::MAX` and reduced by atomic min.
/// Returns the minimum and the number of significant bits of `max - min`.
#[cuda_device::device]
#[inline(always)]
unsafe fn lane_width(extrema: *const u32) -> (u32, u32) {
    let (min, max) = unsafe { (*extrema, !*extrema.add(1)) };
    (min, u32::BITS - max.wrapping_sub(min).leading_zeros())
}

/// Whether a lane's sorted result is in the second buffer pair: one-sweep
/// passes alternate from the first pair and stop after the exact width.
#[cuda_device::device]
#[inline(always)]
unsafe fn result_in_second(extrema: *const u32, single: u32) -> bool {
    if extrema.is_null() || single != 0 {
        return false;
    }
    unsafe { lane_width(extrema).1.div_ceil(8) % 2 == 1 }
}

#[cuda_device::device]
#[inline(always)]
unsafe fn key_lower_bound(keys: *const u32, mut lo: u32, mut hi: u32, key: u32) -> u32 {
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if unsafe { *keys.add(mid as usize) } < key {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

#[cuda_device::device]
#[inline(always)]
unsafe fn ordered_key(key: SourceView, order: *const u32, pos: usize) -> i64 {
    let row = if order.is_null() { pos } else { unsafe { *order.add(pos) as usize } };
    unsafe { decode_source(key, row as u64) }
}

/// Locate a tile's endpoint ranks together. Neighboring sorted rows then
/// delimit disjoint directory intervals, including holes and the sentinel.
/// Entry `d` indexes the relative key `first + d`; `entries` includes the
/// end sentinel and each entry has exactly one writer.
#[cuda_device::device]
#[inline(always)]
unsafe fn fill_dense(keys: *const u32, first: u32, rows: u32, entries: u32, offsets: *mut u32) {
    use cuda_device::warp;
    let lane = warp::lane_id() as usize;
    let mut start = thread::index_1d().get() / 32 * DIRECTORY_TILE;
    let stride = thread::gridDim_x() as usize * (256 / 32) * DIRECTORY_TILE;
    while start < entries as usize {
        let last = (start + DIRECTORY_TILE).min(entries as usize) - 1;
        let target = if lane == 0 { start } else { last };
        let rank = if target == 0 {
            0
        } else if target + 1 == entries as usize {
            rows
        } else if lane < 2 {
            unsafe { key_lower_bound(keys, 0, rows, first + target as u32) }
        } else {
            0
        };
        let lo = warp::shuffle_sync(u32::MAX, rank, 0);
        let hi = warp::shuffle_sync(u32::MAX, rank, 1);
        let span = hi - lo;
        // Do not walk a huge duplicate run for a tiny directory slice.
        // Search locally only if that takes fewer probes than a linear pass.
        let search_cost = (last - start + 1) * (u32::BITS - span.leading_zeros()) as usize;
        if span == 0 || span as usize > search_cost {
            let mut d = start + lane;
            while d <= last {
                let rank = unsafe { key_lower_bound(keys, lo, hi, first + d as u32) };
                unsafe { *offsets.add(d) = rank };
                d += 32;
            }
        } else {
            let mut row = lo as usize + lane;
            while row <= hi as usize {
                let mut d = if row == lo as usize {
                    start
                } else {
                    unsafe { (*keys.add(row - 1) - first) as usize + 1 }
                };
                let end = if row == hi as usize { last } else { unsafe { (*keys.add(row) - first) as usize } };
                while d <= end {
                    unsafe { *offsets.add(d) = row as u32 };
                    d += 1;
                }
                row += 32;
            }
        }
        start += stride;
    }
}

#[cuda_device::cuda_module]
pub mod build {
    use super::*;
    use cuda_device::{kernel, launch_bounds, launch_contract};

    /// Exact numeric source bounds, including strided and packed publications.
    /// Every lane participates, including lanes outside a short final prefix.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn numeric_bounds(input: SourceView, rows: u32, partial: *mut i64) {
        let lane = thread::index_1d().get();
        let stride = thread::gridDim_x() as usize * 256;
        let mut row = lane;
        let mut min = i64::MAX;
        let mut max = i64::MIN;
        while row < rows as usize {
            // DECODE V: bound reduction reconstructs every source value before index planning; P6 reuse recorded encoded-domain bounds.
            let value = unsafe { gpu_device_columns::decode_source(input, row as u64) };
            min = min.min(value);
            max = max.max(value);
            row += stride;
        }
        let mut distance = 16;
        while distance > 0 {
            min = min.min(cuda_device::warp::shuffle_xor_u64(min as u64, distance) as i64);
            max = max.max(cuda_device::warp::shuffle_xor_u64(max as u64, distance) as i64);
            distance /= 2;
        }
        if lane % 32 == 0 {
            unsafe {
                *partial.add((lane / 32) * 2) = min;
                *partial.add((lane / 32) * 2 + 1) = max;
            }
        }
    }

    /// Decode a key through an optional base-row permutation.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn keys_and_rows(
        key: SourceView,
        base: i64,
        source: *const u32,
        rows: u32,
        keys: *mut u32,
        order: *mut u32,
    ) {
        let mut i = thread::blockIdx_x() as usize * 256 + thread::threadIdx_x() as usize;
        let stride = thread::gridDim_x() as usize * 256;
        while i < rows as usize {
            unsafe {
                let row = if source.is_null() {
                    i as u32
                } else {
                    *source.add(i)
                };
                // DECODE V: index key extraction reconstructs values before sorting; P6 sort recorded codes or keep index runs plain.
                *keys.add(i) = decode_source(key, row as u64).wrapping_sub(base) as u32;
                *order.add(i) = row;
            }
            i += stride;
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn dense_directory(keys: *const u32, rows: u32, entries: u32, offsets: *mut u32) {
        unsafe { fill_dense(keys, 0, rows, entries, offsets) }
    }

    /// Publish a sorted stream of u32 keys relative to `base`. The device
    /// chooses the representation from the exact first and last key: dense
    /// offsets when the span plus its sentinel fits `capacity` data words,
    /// otherwise the exact signed keys (`capacity` >= 2 * extent). Header word
    /// 3 carries the live row count (see `live_rows`), which `rows_out` also
    /// receives for the payload snapshots; no live row publishes a header only.
    /// The sorted keys are in the second pair when the leading lane `lead`
    /// says so; then its row order also moves to `values_a`, the provider's
    /// order (a null `lead` means the result is already in the first pair).
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn budget_directory(
        keys_a: *const u32,
        keys_b: *const u32,
        values_a: *mut u32,
        values_b: *const u32,
        lead: *const u32,
        single: u32,
        rows: u32,
        count: *const u32,
        poison: *mut u32,
        base: i64,
        capacity: u32,
        output: *mut u32,
        rows_out: *mut u64,
    ) {
        unsafe {
            let rows = live_rows(rows, count, poison);
            if rows == 0 {
                if thread::index_1d().get() == 0 {
                    *output.cast::<i64>() = base;
                    *output.add(2) = 0;
                    *output.add(3) = 0;
                    if !rows_out.is_null() { *rows_out = 0; }
                }
                return;
            }
            let second = result_in_second(lead, single);
            let keys = if second { keys_b } else { keys_a };
            let first = *keys;
            let last = *keys.add(rows as usize - 1);
            let span = last - first;
            let entries = span as u64 + 2;
            // The sentinel's search key is `last + 1`; it must not wrap.
            let dense = entries <= capacity as u64 && last != u32::MAX;
            if thread::index_1d().get() == 0 {
                *output.cast::<i64>() = base + first as i64;
                *output.add(2) = if dense { span + 1 } else { 0 };
                *output.add(3) = rows;
                if !rows_out.is_null() { *rows_out = rows as u64; }
            }
            let stride = thread::gridDim_x() as usize * 256;
            if second {
                let mut i = thread::index_1d().get();
                while i < rows as usize {
                    *values_a.add(i) = *values_b.add(i);
                    i += stride;
                }
            }
            let data = output.add(crate::device::PUBLICATION_HEADER_WORDS);
            if dense {
                fill_dense(keys, first, rows, entries as u32, data);
            } else {
                let mut i = thread::index_1d().get();
                while i < rows as usize {
                    *data.cast::<i64>().add(i) = base + *keys.add(i) as i64;
                    i += stride;
                }
            }
        }
    }

    /// Header of a publication without directory keys: its live row count.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn publication_header(rows: u32, count: *const u32, poison: *mut u32, output: *mut u32, rows_out: *mut u64) {
        unsafe {
            let rows = live_rows(rows, count, poison);
            if thread::index_1d().get() == 0 {
                *output.cast::<i64>() = 0;
                *output.add(2) = 0;
                *output.add(3) = rows;
                if !rows_out.is_null() { *rows_out = rows as u64; }
            }
        }
    }

    /// First consumer of one sort lane of a validated publication: gather
    /// `key - base` in the previous lane's order (identity for the first lane)
    /// and reduce the lane's exact extrema. Writes the second pair when this
    /// lane sorts in one tile (`single`), else the first. Pairs are `rows`
    /// (the extent) apart; only the live prefix (`live_rows`) is written.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn tight_lane(
        key: SourceView,
        base: i64,
        values_a: *const u32,
        values_b: *const u32,
        previous: *const u32,
        previous_single: u32,
        rows: u32,
        count: *const u32,
        poison: *mut u32,
        single: u32,
        keys_out: *mut u32,
        values_out: *mut u32,
        extrema: *mut u32,
    ) {
        use cuda_device::atomic::{AtomicOrdering, DeviceAtomicU32};
        use cuda_device::warp;
        unsafe {
            let order = if previous.is_null() {
                core::ptr::null()
            } else if result_in_second(previous, previous_single) {
                values_b
            } else {
                values_a
            };
            let (keys_out, values_out) = if single != 0 {
                (keys_out.add(rows as usize), values_out.add(rows as usize))
            } else {
                (keys_out, values_out)
            };
            let live = live_rows(rows, count, poison);
            let mut low = u32::MAX;
            let mut high = 0u32;
            let mut i = thread::index_1d().get();
            let stride = thread::gridDim_x() as usize * 256;
            while i < live as usize {
                // Each row reads its own order slot before any lane writes it.
                let row = if order.is_null() { i as u32 } else { *order.add(i) };
                let value = decode_source(key, row as u64).wrapping_sub(base) as u32;
                *keys_out.add(i) = value;
                *values_out.add(i) = row;
                low = low.min(value);
                high = high.max(value);
                i += stride;
            }
            low = warp::redux_sync_min_u32(u32::MAX, low);
            high = warp::redux_sync_max_u32(u32::MAX, high);
            if warp::lane_id() == 0 {
                DeviceAtomicU32::from_ptr(extrema).fetch_min(low, AtomicOrdering::Relaxed);
                DeviceAtomicU32::from_ptr(extrema.add(1)).fetch_min(!high, AtomicOrdering::Relaxed);
            }
        }
    }

    /// Stable single-tile sort of one lane over exactly its significant bits
    /// (at least one, so the striped store always runs).
    #[kernel(launch_context = launch_context)]
    #[launch_bounds(256, 1)]
    #[launch_contract(domain = 1, coordinates = u32, block = (256, 1, 1))]
    pub fn tight_single_tile(
        keys_in: *const u32,
        values_in: *const u32,
        keys_out: *mut u32,
        values_out: *mut u32,
        rows: u32,
        count: *const u32,
        extrema: *const u32,
    ) {
        let shared_memory = rccl_memory::static_block_shared_memory!(
            __CQ_TIGHT_SINGLE_TILE_PAIRS,
            33_856usize,
            32usize
        );
        unsafe {
            // A short attempt already poisoned its hole in `tight_lane`.
            let rows = live_rows(rows, count, core::ptr::null_mut()) as usize;
            if rows == 0 {
                return;
            }
            let (min, bits) = lane_width(extrema);
            radix::radix_single_tile_pairs_agent::<u32, u32, u32, _, _, _, _, 256, TIGHT_SINGLE_ITEMS, false>(
                (core::slice::from_raw_parts(keys_in, rows), core::slice::from_raw_parts(values_in, rows)),
                (
                    cuda_device::DisjointSlice::from_raw_parts(keys_out, rows),
                    cuda_device::DisjointSlice::from_raw_parts(values_out, rows),
                ),
                0..bits.max(1),
                (
                    <u32 as RadixKey>::default_ordered,
                    move |key: u32| key.wrapping_sub(min),
                    move |bits: u32| bits.wrapping_add(min),
                    <u32 as RadixKey>::rank_digit,
                ),
                launch_context,
                shared_memory,
            );
        }
    }

    /// Digit histograms of the lane's significant passes only.
    #[kernel]
    #[launch_bounds(128)]
    #[launch_contract(domain = 1, coordinates = u32, block = (128, 1, 1))]
    pub fn tight_histogram(keys: *const u32, rows: u32, count: *const u32, extrema: *const u32, bins: *mut u64) {
        let shared_memory = rccl_memory::static_block_shared_memory!(
            __CQ_TIGHT_RADIX_HISTOGRAM,
            4_096usize,
            16usize
        );
        unsafe {
            let rows = live_rows(rows, count, core::ptr::null_mut());
            if rows == 0 {
                return;
            }
            let (min, bits) = lane_width(extrema);
            radix::radix_histogram_agent::<u32, u32, _, _, _, 128, 16, TIGHT_PASSES>(
                core::slice::from_raw_parts(keys, rows as usize),
                0..bits.div_ceil(8) * 8,
                <u32 as RadixKey>::default_ordered,
                move |key: u32| key.wrapping_sub(min),
                <u32 as RadixKey>::digit,
                cuda_device::DisjointSlice::from_raw_parts(bins, TIGHT_PASSES * 256),
                shared_memory,
            );
        }
    }

    #[kernel(launch_context = launch_context)]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, coordinates = u32, block = (256, 1, 1))]
    pub fn tight_exclusive_sum(bins: *mut u64, rows: u32, count: *const u32, extrema: *const u32) {
        let rows = unsafe { live_rows(rows, count, core::ptr::null_mut()) } as usize;
        let (_, bits) = unsafe { lane_width(extrema) };
        let passes = bits.div_ceil(8);
        if rows == 0 || thread::blockIdx_x() >= passes { return; }
        let shared_memory = rccl_memory::static_block_shared_memory!(
            __CQ_TIGHT_RADIX_EXCLUSIVE_SUM,
            2_336usize,
            16usize
        );
        let bin_thread = thread::index_1d_u32(launch_context);
        unsafe {
            radix::radix_exclusive_sum_agent::<TIGHT_PASSES>(
                cuda_device::DisjointSlice::from_raw_parts(bins, TIGHT_PASSES * 256 + 1),
                bin_thread,
                shared_memory,
                rows,
                passes * 8,
            );
        }
    }

    /// One 8-bit one-sweep pass; passes beyond the lane's exact width return
    /// at entry, so the result is in pair `passes % 2` (see `result_in_second`).
    /// The grid covers the extent; blocks beyond the live tiles return before
    /// taking a tile, so the remaining blocks claim exactly the live tiles.
    #[kernel]
    #[launch_bounds(384)]
    #[launch_contract(domain = 1, coordinates = u32, block = (384, 1, 1))]
    pub fn tight_onesweep(
        lookback: *mut i32,
        counters: *mut i32,
        bins: *const u64,
        keys_in: *const u32,
        values_in: *const u32,
        keys_out: *mut u32,
        values_out: *mut u32,
        rows: u32,
        count: *const u32,
        pass: u32,
        extrema: *const u32,
    ) {
        let rows = unsafe { live_rows(rows, count, core::ptr::null_mut()) } as usize;
        let tiles = rows.div_ceil(TIGHT_THREADS * TIGHT_ITEMS);
        if thread::blockIdx_x() as usize >= tiles {
            return;
        }
        let (min, bits) = unsafe { lane_width(extrema) };
        if pass * 8 >= bits {
            return;
        }
        let shared_memory = rccl_memory::static_block_shared_memory!(
            __CQ_TIGHT_RADIX_ONESWEEP_PAIRS,
            TIGHT_SHARED_BYTES,
            16usize
        );
        unsafe {
            radix::radix_onesweep_pairs_agent::<u32, u32, u32, _, _, _, _, TIGHT_THREADS, TIGHT_ITEMS, TIGHT_UNION_BYTES>(
                (
                    cuda_device::DisjointSlice::from_raw_parts(lookback, tiles * 256),
                    cuda_device::DisjointSlice::from_raw_parts(counters, TIGHT_PASSES),
                    core::slice::from_raw_parts(bins, TIGHT_PASSES * 256 + 1),
                ),
                (
                    core::slice::from_raw_parts(keys_in, rows),
                    core::slice::from_raw_parts(values_in, rows),
                    cuda_device::DisjointSlice::from_raw_parts(keys_out, rows),
                    cuda_device::DisjointSlice::from_raw_parts(values_out, rows),
                ),
                (bits.div_ceil(8) as usize, pass as usize, 0, bits.div_ceil(8) * 8),
                (
                    <u32 as RadixKey>::default_ordered,
                    move |key: u32| key.wrapping_sub(min),
                    move |bits: u32| bits.wrapping_add(min),
                    <u32 as RadixKey>::digit,
                ),
                shared_memory,
            );
        }
    }

    /// Publish a sorted key stream. `words` counts payload words only; the
    /// caller reserves at least two per extent row, plus an i64-aligned
    /// header. Header word 3 and `rows_out` carry the live row count.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn adaptive_directory(
        key: SourceView,
        sorted_rows: *const u32,
        rows: u32,
        count: *const u32,
        poison: *mut u32,
        words: u64,
        output: *mut u32,
        rows_out: *mut u64,
    ) {
        let mut i = thread::blockIdx_x() as usize * 256 + thread::threadIdx_x() as usize;
        let stride = thread::gridDim_x() as usize * 256;
        unsafe {
            let rows = live_rows(rows, count, poison);
            if rows == 0 {
                if i == 0 {
                    *output.cast::<i64>() = 0;
                    *output.add(2) = 0;
                    *output.add(3) = 0;
                    if !rows_out.is_null() { *rows_out = 0; }
                }
                return;
            }
            let base = ordered_key(key, sorted_rows, 0);
            let last = ordered_key(key, sorted_rows, rows as usize - 1);
            let delta = last.wrapping_sub(base) as u64;
            let domain = if delta < (u32::MAX - 1) as u64 && delta + 2 <= words {
                delta as u32 + 1
            } else {
                0
            };
            if i == 0 {
                *output.cast::<i64>() = base;
                *output.add(2) = domain;
                *output.add(3) = rows;
                if !rows_out.is_null() { *rows_out = rows as u64; }
            }
            let data = output.add(crate::device::PUBLICATION_HEADER_WORDS);
            if domain == 0 {
                while i < rows as usize {
                    *data.cast::<i64>().add(i) = ordered_key(key, sorted_rows, i);
                    i += stride;
                }
            } else {
                // One lower bound per entry: even a large hole is filled in parallel.
                while i <= domain as usize {
                    let mut lo = 0;
                    if i == domain as usize {
                        lo = rows;
                    } else if i != 0 {
                        let target = base + i as i64; // never past the observed maximum
                        let mut hi = rows;
                        while lo < hi {
                            let mid = lo + (hi - lo) / 2;
                            if ordered_key(key, sorted_rows, mid as usize) < target {
                                lo = mid + 1;
                            } else {
                                hi = mid;
                            }
                        }
                    }
                    *data.add(i) = lo;
                    i += stride;
                }
            }
        }
    }

    /// Decode one sort lane over the extent `rows`. Rows beyond the live
    /// prefix (`live_rows`) get the all-ones sentinel in every lane: a stable
    /// sort then keeps every live row, ties included, ahead of the padding.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    // DECODE V: multi-key index build expands each column before lexicographic sorting; P6 retain encoded keys.
    pub fn sequence_decode_column(
        key: SourceView,
        base: i64,
        source: *const u32,
        rows: u32,
        count: *const u32,
        poison: *mut u32,
        out: *mut u32,
        high: *mut u32,
    ) {
        let mut i = thread::blockIdx_x() as usize * 256 + thread::threadIdx_x() as usize;
        let stride = thread::gridDim_x() as usize * 256;
        let live = unsafe { live_rows(rows, count, poison) } as usize;
        while i < rows as usize {
            unsafe {
                // DECODE V: permutation gather reconstructs keys for a later sort; P6 compare encoded fields.
                let value = if i < live { ordered_key(key, source, i).wrapping_sub(base) as u64 } else { u64::MAX };
                *out.add(i) = value as u32;
                if !high.is_null() {
                    *high.add(i) = (value >> 32) as u32;
                }
            }
            i += stride;
        }
    }

    /// Snapshot a payload projection in occurrence order over the live prefix
    /// of a counted publication (`live_rows`); the extent's tail stays unset.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn counted_gather(source: SourceView, order: *const u32, rows: u32, count: *const u32, output: *mut i64) {
        let live = unsafe { live_rows(rows, count, core::ptr::null_mut()) } as usize;
        let mut i = thread::index_1d().get();
        let stride = thread::gridDim_x() as usize * 256;
        while i < live {
            unsafe {
                let row = if order.is_null() { i as u64 } else { *order.add(i) as u64 };
                // DECODE ?: native gather snapshots a build-time projection for range payload probes.
                *output.add(i) = decode_source(source, row);
            }
            i += stride;
        }
    }

    /// Formal rule GPU-SelectRows: one pass. Each warp owns contiguous 256-row
    /// chunks: eight ballots decide the chunk's selected rows, one atomic
    /// reserves their output range, and the warp writes them in source order.
    /// Chunks land in unspecified order; the device count is the selected total.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn range_select(column: SourceView, rows: u32, start: i64, end: i64, out: *mut u32, count: *mut u32) {
        use cuda_device::warp;
        const CHUNK_BALLOTS: u64 = 8;
        let lane = warp::lane_id();
        let below = warp::lanemask_lt();
        let warps = thread::gridDim_x() as u64 * 8;
        let mut chunk = (thread::blockIdx_x() as u64 * 256 + thread::threadIdx_x() as u64) / 32;
        while chunk * 32 * CHUNK_BALLOTS < rows as u64 {
            let base = chunk * 32 * CHUNK_BALLOTS;
            let mut ballots = [0u32; 8];
            let mut total = 0u32;
            let mut k = 0u64;
            while k < CHUNK_BALLOTS {
                let row = base + k * 32 + lane as u64;
                let keep = row < rows as u64 && {
                    // DECODE V: range selection decodes before relational comparison; P6 translate bounds into the encoded domain.
                    let value = unsafe { decode_source(column, row) };
                    start <= value && value < end
                };
                let ballot = warp::ballot_sync(u32::MAX, keep);
                ballots[k as usize] = ballot;
                total += ballot.count_ones();
                k += 1;
            }
            if total != 0 {
                let mut at = 0u32;
                if lane == 0 {
                    at = unsafe { cuda_device::atomic::DeviceAtomicU32::from_ptr(count) }
                        .fetch_add(total, cuda_device::atomic::AtomicOrdering::Relaxed);
                }
                let mut at = warp::shuffle_sync(u32::MAX, at, 0);
                let mut k = 0u64;
                while k < CHUNK_BALLOTS {
                    let ballot = ballots[k as usize];
                    if (ballot >> lane) & 1 != 0 {
                        let row = base + k * 32 + lane as u64;
                        unsafe { *out.add((at + (ballot & below).count_ones()) as usize) = row as u32; }
                    }
                    at += ballot.count_ones();
                    k += 1;
                }
            }
            chunk += warps;
        }
    }
}
