use cuda_device::thread;
use gpu_device_columns::{decode_source, SourceView};

/// One warp owns this many consecutive directory entries.
pub(crate) const DIRECTORY_TILE: usize = 256;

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

    /// Publish a nonempty sorted stream of u32 keys relative to `base`. The
    /// device chooses the representation from the exact first and last key:
    /// dense offsets when the span plus its sentinel fits `capacity` data
    /// words, otherwise the exact signed keys (`capacity` >= 2 * rows).
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn budget_directory(keys: *const u32, rows: u32, base: i64, capacity: u32, output: *mut u32) {
        unsafe {
            let first = *keys;
            let last = *keys.add(rows as usize - 1);
            let span = last - first;
            let entries = span as u64 + 2;
            // The sentinel's search key is `last + 1`; it must not wrap.
            let dense = entries <= capacity as u64 && last != u32::MAX;
            if thread::index_1d().get() == 0 {
                *output.cast::<i64>() = base + first as i64;
                *output.add(2) = if dense { span + 1 } else { 0 };
                *output.add(3) = 0;
            }
            let data = output.add(crate::device::PUBLICATION_HEADER_WORDS);
            if dense {
                fill_dense(keys, first, rows, entries as u32, data);
            } else {
                let mut i = thread::index_1d().get();
                let stride = thread::gridDim_x() as usize * 256;
                while i < rows as usize {
                    *data.cast::<i64>().add(i) = base + *keys.add(i) as i64;
                    i += stride;
                }
            }
        }
    }

    /// Publish a nonempty sorted key stream. `words` counts payload words only;
    /// the caller reserves at least two per row, plus an i64-aligned header.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn adaptive_directory(
        key: SourceView,
        sorted_rows: *const u32,
        rows: u32,
        words: u64,
        output: *mut u32,
    ) {
        let mut i = thread::blockIdx_x() as usize * 256 + thread::threadIdx_x() as usize;
        let stride = thread::gridDim_x() as usize * 256;
        unsafe {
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
                *output.add(3) = 0;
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

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    // DECODE V: multi-key index build expands each column before lexicographic sorting; P6 retain encoded keys.
    pub fn sequence_decode_column(
        key: SourceView,
        base: i64,
        source: *const u32,
        rows: u32,
        out: *mut u32,
        high: *mut u32,
    ) {
        let mut i = thread::blockIdx_x() as usize * 256 + thread::threadIdx_x() as usize;
        let stride = thread::gridDim_x() as usize * 256;
        while i < rows as usize {
            unsafe {
                // DECODE V: permutation gather reconstructs keys for a later sort; P6 compare encoded fields.
                let value = ordered_key(key, source, i).wrapping_sub(base) as u64;
                *out.add(i) = value as u32;
                if !high.is_null() {
                    *high.add(i) = (value >> 32) as u32;
                }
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
