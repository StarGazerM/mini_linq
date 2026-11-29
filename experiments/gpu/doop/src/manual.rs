//! Hand-written rule holes (feature `manual-joins`), called by the round
//! printer in place of generated holes (`print_rounds(manual(...))`).
//!
//! `VPT_LoadArray@3`, the version driven by new `arrayindexpointsto` rows:
//!
//! ```text
//! varpointsto(heap, to) :- reachable(m), loadarrayindex(base, to, m),
//!     varpointsto(baseheap, base), Δarrayindexpointsto(baseheap, heap),
//!     var_type(to, type), heapallocation_type(baseheap, bht),
//!     componenttype(bht, bct), supertypeof(type, bct).
//! ```
//!
//! The generated plan expands `varpointsto(baseheap, ·)` once per delta row
//! and then probes `loadarrayindex` by base: on scala that is 23.2 G rows over
//! all rounds, of which 175 M pass the probe. Nothing between the expansion
//! and the output reads `heap`, and the delta's 52.8 M rows have only 0.64 M
//! distinct `baseheap`s. So the join is factorized by `baseheap`:
//! 1. `resident_groups`: one descriptor per distinct delta `baseheap` (a group
//!    of heaps) and component type of its allocation type;
//! 2. `resident_spans` + `resident_tile_offsets`: each group's
//!    `varpointsto(baseheap, ·)` range per run, prefix-summed on the device
//!    (360 M rows on scala instead of 23.2 G);
//! 3. `resident_scan`: one thread per spanned row, balanced over the grid,
//!    probes the small `loadarrayindex` by base, then `reachable`,
//!    `var_type` and `supertypeof`, and appends one pair (group, `to`) with
//!    the group's output rows reserved;
//! 4. `resident_expand`: one warp per pair writes every heap of its group.
//! Groups and pairs that exceed their bounded tables are visited inline.
//! Per-worker continuations keep the table prefixes valid across that spill.
//! Only the final candidate length crosses the existing host-sized batch ABI.
use cuda_device::device;
use gpu_datalog_runtime::radix_run::device::{decode_key, encode_prefix, interval, run};
use gpu_datalog_runtime::{Buffer, CandidateArena, CandidateBatch, Packing, RadixLayout, RadixLayoutView, Scalar, Word};

/// Inclusive key bounds of the one-field prefix `a`.
#[device]
unsafe fn prefix1<W: Word>(view: RadixLayoutView<W, u64>, a: i64) -> (W, W, bool) {
    let values = [a];
    unsafe { encode_prefix(view, values.as_ptr(), 1) }
}

/// Inclusive key bounds of the two-field prefix `(a, b)`.
#[device]
unsafe fn prefix2<W: Word>(view: RadixLayoutView<W, u64>, a: i64, b: i64) -> (W, W, bool) {
    let values = [a, b];
    unsafe { encode_prefix(view, values.as_ptr(), 2) }
}

/// Whether any run holds a key within the bounds.
#[device]
unsafe fn any<W: Word>(view: RadixLayoutView<W, u64>, (low, high, fits): (W, W, bool)) -> bool {
    if !fits {
        return false;
    }
    let mut index = 0;
    while index < view.keys.run_count {
        let (first, last) = unsafe { interval(run(view.keys, index), low, high) };
        if first < last {
            return true;
        }
        index += 1;
    }
    false
}

/// Run and slot of a position in the concatenation of all runs' keys.
#[device]
unsafe fn locate<W: Word>(view: RadixLayoutView<W, u64>, mut position: u64) -> (u32, u64) {
    let mut index = 0;
    while index < view.keys.run_count {
        let length = unsafe { run(view.keys, index) }.keys_len;
        if position < length {
            break;
        }
        position -= length;
        index += 1;
    }
    (index, position)
}

/// Keys in all runs.
#[device]
unsafe fn keys<W: Word>(view: RadixLayoutView<W, u64>) -> u64 {
    let mut total = 0;
    let mut index = 0;
    while index < view.keys.run_count {
        total += unsafe { run(view.keys, index) }.keys_len;
        index += 1;
    }
    total
}

/// Words of one group: delta run, first and end slot, `baseheap`, and the
/// component type of its allocation type.
const GROUP_WORDS: usize = 5;

/// Words of one output pair: the group's first delta slot, the first output
/// row, `(heaps << 32) | to`, and the group's delta run.
const PAIR_WORDS: usize = 4;

// Only RESULT crosses the current CandidateBatch publication ABI.
const RESULT: usize = 0;
const KEPT_ROWS: usize = 1;
const SPILL_ROWS: usize = 2;
const PAIRS: usize = 3;
const GROUP_COUNT: usize = 4;
const SCANNED: usize = 5;
const SPILL_SCANNED: usize = 6;
const FAILED: usize = 7;
const NO_SPILL: u64 = u64::MAX;

/// One traversal lane. Atomic tickets below capacity are necessarily a prefix
/// of this lane's visits, regardless of the interleaving with other lanes.
/// Save its prefix length and reserve a contiguous suffix in the spill region.
/// Replay needs no assumptions about *inter*-lane ordering.
struct PairWriter<W: Word> {
    delta: RadixLayoutView<W, u64>,
    pairs: *mut u64,
    capacity: u64,
    meta: *mut u64,
    out: *mut u64,
    writing: bool,
    prefix: u64,
    offset: u64,
}

impl<W: Word> PairWriter<W> {
    #[inline(always)]
    unsafe fn visit(&mut self, (r, first, last): (u32, u64, u64), to: i64) {
        unsafe {
            let rows = last - first;
            if self.writing {
                if self.prefix != 0 {
                    self.prefix -= 1;
                } else {
                    let mut i = 0;
                    while i < rows {
                        let heap = decode_key(self.delta, r, first + i, 1);
                        *self.out.add((self.offset + i) as usize) = ((heap as u64) << 32) | (to as u64 & 0xffff_ffff);
                        i += 1;
                    }
                    self.offset += rows;
                }
            } else {
                let ticket = add(self.meta.add(PAIRS), 1);
                if ticket < self.capacity {
                    let base = reserve_rows(self.meta, KEPT_ROWS, rows);
                    let pair = self.pairs.add(ticket as usize * PAIR_WORDS);
                    *pair = first;
                    *pair.add(1) = base;
                    *pair.add(2) = (rows << 32) | (to as u64 & 0xffff_ffff);
                    *pair.add(3) = r as u64;
                    self.prefix += 1;
                } else {
                    self.offset = self.offset.saturating_add(rows);
                }
            }
        }
    }

    #[inline(always)]
    unsafe fn finish(self, mark: *mut u64) {
        if !self.writing {
            unsafe {
                *mark = if self.offset == 0 { NO_SPILL } else { self.prefix };
                if self.offset != 0 { *mark.add(1) = reserve_rows(self.meta, SPILL_ROWS, self.offset); }
            }
        }
    }
}

#[device]
unsafe fn add(ptr: *mut u64, n: u64) -> u64 {
    unsafe { cuda_device::atomic::DeviceAtomicU64::from_ptr(ptr) }.fetch_add(n, cuda_device::atomic::AtomicOrdering::Relaxed)
}

#[device]
unsafe fn fail(meta: *mut u64) {
    unsafe { cuda_device::atomic::DeviceAtomicU64::from_ptr(meta.add(FAILED)) }
        .store(1, cuda_device::atomic::AtomicOrdering::Relaxed);
}

#[device]
unsafe fn reserve_rows(meta: *mut u64, counter: usize, rows: u64) -> u64 {
    let base = unsafe { add(meta.add(counter), rows) };
    if base.saturating_add(rows) > u32::MAX as u64 { unsafe { fail(meta) }; }
    base
}

/// One `loadarrayindex(base, to, m)` row at slot `slot` of run `load_run`:
/// reachable `m`, then each type of `to` that is a supertype of `component`.
#[device]
#[allow(clippy::too_many_arguments)]
unsafe fn load_row<WD: Word, WR: Word, WS: Word, WT: Word, WL: Word>(
    reachable: RadixLayoutView<WR, u64>,
    supertype: RadixLayoutView<WS, u64>,
    var_type: RadixLayoutView<WT, u64>,
    load: RadixLayoutView<WL, u64>,
    load_run: u32,
    slot: u64,
    component: i64,
    group: (u32, u64, u64),
    writer: &mut PairWriter<WD>,
) {
    let to = unsafe { decode_key(load, load_run, slot, 1) };
    let method = unsafe { decode_key(load, load_run, slot, 2) };
    if !unsafe { any(reachable, prefix1(reachable, method)) } {
        return;
    }
    let (low, high, fits) = unsafe { prefix1(var_type, to) };
    if !fits {
        return;
    }
    let mut index = 0;
    while index < var_type.keys.run_count {
        let (first, last) = unsafe { interval(run(var_type.keys, index), low, high) };
        let mut position = first;
        while position < last {
            let ty = unsafe { decode_key(var_type, index, position, 1) };
            if unsafe { any(supertype, prefix2(supertype, ty, component)) } {
                unsafe { writer.visit(group, to) };
            }
            position += 1;
        }
        index += 1;
    }
}

#[cuda_device::cuda_module]
pub mod kernels {
    use super::*;
    use cuda_device::{kernel, launch_bounds, launch_contract};

    /// Step 1: a thread per delta position; the first position of each
    /// `baseheap` writes one group per component type of its allocation type.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn resident_groups<WD: Copy + Word, WH: Copy + Word, WC: Copy + Word>(
        delta: RadixLayoutView<WD, u64>, hat: RadixLayoutView<WH, u64>, component: RadixLayoutView<WC, u64>,
        groups: *mut u64, capacity: u64, meta: *mut u64, group_skip: *mut u32,
        reachable_count: *const u64, supertype_count: *const u64, var_type_count: *const u64,
        load_count: *const u64, points_count: *const u64,
    ) {
        unsafe {
            if thread_index() as u64 >= *delta.count || *hat.count == 0 || *component.count == 0
                || *reachable_count == 0 || *supertype_count == 0 || *var_type_count == 0
                || *load_count == 0 || *points_count == 0 { return; }
            let mut kept = 0u32;
            let mut spilled = false;
            visit_groups(delta, hat, component, |group| {
                let at = add(meta.add(GROUP_COUNT), 1);
                if at == u32::MAX as u64 { fail(meta); }
                if at < capacity {
                    *groups.add(at as usize * GROUP_WORDS).cast::<[u64; GROUP_WORDS]>() = group;
                    kept += 1;
                } else {
                    spilled = true;
                }
            });
            *group_skip.add(thread_index()) = if spilled { kept } else { u32::MAX };
        }
    }

    #[inline(always)]
    fn visit_groups<WD: Word, WH: Word, WC: Word>(
        delta: RadixLayoutView<WD, u64>, hat: RadixLayoutView<WH, u64>, component: RadixLayoutView<WC, u64>,
        mut visit: impl FnMut([u64; GROUP_WORDS]),
    ) {
        unsafe {
            let total = keys(delta);
            let stride = cuda_device::thread::gridDim_x() as u64 * 256;
            let mut position = cuda_device::thread::blockIdx_x() as u64 * 256 + cuda_device::thread::threadIdx_x() as u64;
            while position < total {
                let (group_run, slot) = locate(delta, position);
                position += stride;
                let heap_base = decode_key(delta, group_run, slot, 0);
                if slot != 0 && decode_key(delta, group_run, slot - 1, 0) == heap_base {
                    continue;
                }
                let (low, high, _) = prefix1(delta, heap_base);
                let (first, last) = interval(run(delta.keys, group_run), low, high);
                let (hat_low, hat_high, hat_fits) = prefix1(hat, heap_base);
                if !hat_fits {
                    continue;
                }
                let mut hat_run = 0;
                while hat_run < hat.keys.run_count {
                    let (hat_first, hat_last) = interval(run(hat.keys, hat_run), hat_low, hat_high);
                    let mut hat_slot = hat_first;
                    while hat_slot < hat_last {
                        let heap_type = decode_key(hat, hat_run, hat_slot, 1);
                        hat_slot += 1;
                        let (component_low, component_high, component_fits) = prefix1(component, heap_type);
                        if !component_fits {
                            continue;
                        }
                        let mut component_run = 0;
                        while component_run < component.keys.run_count {
                            let (component_first, component_last) =
                                interval(run(component.keys, component_run), component_low, component_high);
                            let mut component_slot = component_first;
                            while component_slot < component_last {
                                let element = decode_key(component, component_run, component_slot, 1);
                                component_slot += 1;
                                visit([group_run as u64, first, last, heap_base as u64, element as u64]);
                            }
                            component_run += 1;
                        }
                    }
                    hat_run += 1;
                }
            }
        }
    }

    #[inline(always)]
    unsafe fn probe_point<WD: Word, WR: Word, WS: Word, WT: Word, WL: Word, WV: Word>(
        reachable: RadixLayoutView<WR, u64>, supertype: RadixLayoutView<WS, u64>, var_type: RadixLayoutView<WT, u64>,
        load: RadixLayoutView<WL, u64>, points: RadixLayoutView<WV, u64>, group: *const u64, points_run: u32,
        slot: u64, writer: &mut PairWriter<WD>,
    ) {
        unsafe {
            let base = decode_key(points, points_run, slot, 1);
            let (load_low, load_high, load_fits) = prefix1(load, base);
            if !load_fits { return; }
            let delta_group = (*group as u32, *group.add(1), *group.add(2));
            let element = *group.add(4) as i64;
            let mut load_run = 0;
            while load_run < load.keys.run_count {
                let (load_first, load_last) = interval(run(load.keys, load_run), load_low, load_high);
                let mut load_slot = load_first;
                while load_slot < load_last {
                    load_row(reachable, supertype, var_type, load, load_run, load_slot, element, delta_group, writer);
                    load_slot += 1;
                }
                load_run += 1;
            }
        }
    }

    #[inline(always)]
    fn thread_index() -> usize {
        cuda_device::thread::blockIdx_x() as usize * 256 + cuda_device::thread::threadIdx_x() as usize
    }

    #[inline(always)]
    unsafe fn writer<WD: Word>(
        delta: RadixLayoutView<WD, u64>, pairs: *mut u64, capacity: u64, meta: *mut u64,
        mark: *const u64, writing: bool, out: *mut u64,
    ) -> Option<PairWriter<WD>> {
        unsafe {
            let (prefix, offset) = if writing {
                // The caller has already validated the total and reserved it.
                if *meta.add(SPILL_ROWS) == 0 || *mark == NO_SPILL { return None; }
                (*mark, *meta.add(KEPT_ROWS) + *mark.add(1))
            } else { (0, 0) };
            Some(PairWriter { delta, pairs, capacity, meta, out, writing, prefix, offset })
        }
    }

    /// Cold suffix of each group-discovery lane. Walk its original immutable
    /// delta/hat/component sequence, skipping exactly the already saved groups.
    /// A group too large for the span workspace needs no span storage at all.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn spill_groups<WD: Copy + Word, WH: Copy + Word, WC: Copy + Word, WR: Copy + Word,
        WS: Copy + Word, WT: Copy + Word, WL: Copy + Word, WV: Copy + Word>(
        delta: RadixLayoutView<WD, u64>, hat: RadixLayoutView<WH, u64>, component: RadixLayoutView<WC, u64>,
        reachable: RadixLayoutView<WR, u64>, supertype: RadixLayoutView<WS, u64>, var_type: RadixLayoutView<WT, u64>,
        load: RadixLayoutView<WL, u64>, points: RadixLayoutView<WV, u64>, capacity: u64, group_skip: *const u32,
        pairs: *mut u64, pair_capacity: u64, meta: *mut u64, marks: *mut u64, writing: u32, out: *mut u64,
    ) {
        unsafe {
            if *meta.add(GROUP_COUNT) <= capacity { return; }
            // Lanes beyond delta.count did not initialize a group continuation.
            if thread_index() as u64 >= *delta.count { return; }
            let mut skip = *group_skip.add(thread_index());
            if skip == u32::MAX { return; }
            let mark = marks.add(thread_index() * 2);
            let Some(mut w) = writer(delta, pairs, pair_capacity, meta, mark, writing != 0, out) else { return; };
            let mut scanned = 0u64;
            visit_groups(delta, hat, component, |group| {
                if skip != 0 { skip -= 1; return; }
                let (low, high, fits) = prefix1(points, group[3] as i64);
                if !fits { return; }
                let mut r = 0;
                while r < points.keys.run_count {
                    let (mut i, end) = interval(run(points.keys, r), low, high);
                    if writing == 0 { scanned = scanned.saturating_add(end - i); }
                    while i < end {
                        probe_point(reachable, supertype, var_type, load, points, group.as_ptr(), r, i, &mut w);
                        i += 1;
                    }
                    r += 1;
                }
            });
            if scanned != 0 && add(meta.add(SPILL_SCANNED), scanned).saturating_add(scanned) == u64::MAX {
                fail(meta);
            }
            w.finish(mark);
        }
    }

    // Each resident warp scans its own contiguous partition of the live
    // segments. The second-level scan only touches one word per resident warp,
    // independent of both the number of groups and the work of a skewed span.
    #[inline(always)]
    fn partition_width(segments: u64, partitions: u64) -> u64 {
        segments.div_ceil(partitions * 32).max(1) * 32
    }

    #[inline(always)]
    fn warp_prefix(mut sum: u64, lane: u32) -> u64 {
        let mut distance = 1;
        while distance < 32 {
            let prior = cuda_device::warp::shuffle_up_u64(sum, distance);
            if lane >= distance { sum = sum.saturating_add(prior); }
            distance *= 2;
        }
        sum
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn resident_spans<WV: Copy + Word>(
        points: RadixLayoutView<WV, u64>, groups: *const u64, capacity: u64, meta: *const u64,
        spans: *mut u64, tiles: *mut u64,
    ) {
        unsafe {
            let count = (*meta.add(GROUP_COUNT)).min(capacity);
            if count == 0 || *meta.add(FAILED) != 0 { return; }
            let runs = points.keys.run_count as u64;
            let segments = count * runs;
            let tid = cuda_device::thread::threadIdx_x();
            let lane = tid & 31;
            let warp = cuda_device::thread::blockIdx_x() as u64 * 8 + (tid / 32) as u64;
            let width = partition_width(segments, cuda_device::thread::gridDim_x() as u64 * 8);
            let mut start = warp * width;
            let end = (start + width).min(segments);
            let mut carry = 0u64;
            while start < end {
                let segment = start + lane as u64;
                let (first, last) = if segment < end {
                    let heap = *groups.add((segment / runs) as usize * GROUP_WORDS + 3) as i64;
                    let (low, high, fits) = prefix1(points, heap);
                    if fits { interval(run(points.keys, (segment % runs) as u32), low, high) } else { (0, 0) }
                } else { (0, 0) };
                let length = last - first;
                let sum = warp_prefix(length, lane);
                if segment < end {
                    *spans.add(segment as usize * 2) = first;
                    *spans.add(segment as usize * 2 + 1) = carry.saturating_add(sum - length);
                }
                carry = carry.saturating_add(cuda_device::warp::shuffle_down_u64(sum, 31 - lane));
                start += 32;
            }
            if lane == 0 { *tiles.add(warp as usize) = carry; }
        }
    }

    // This launch uses exactly one warp. Zero-work segments/tiles may have
    // duplicate offsets; the row lookup takes the *last* prefix <= row.
    #[kernel]
    #[launch_bounds(32)]
    #[launch_contract(domain = 1, block = (32, 1, 1))]
    pub fn resident_tile_offsets(tiles: *mut u64, partitions: u64, runs: u64, capacity: u64, meta: *mut u64) {
        unsafe {
            let groups = (*meta.add(GROUP_COUNT)).min(capacity);
            if groups == 0 || *meta.add(FAILED) != 0 { return; }
            let segments = groups * runs;
            let count = segments.div_ceil(partition_width(segments, partitions));
            let lane = cuda_device::thread::threadIdx_x();
            let mut start = 0;
            let mut carry = 0u64;
            while start < count {
                let i = start + lane as u64;
                let length = if i < count { *tiles.add(i as usize) } else { 0 };
                let sum = warp_prefix(length, lane);
                if i < count { *tiles.add(i as usize) = carry.saturating_add(sum - length); }
                carry = carry.saturating_add(cuda_device::warp::shuffle_down_u64(sum, 31 - lane));
                start += 32;
            }
            if lane == 0 { *meta.add(SCANNED) = carry; }
        }
    }

    #[inline(always)]
    unsafe fn last_prefix(prefix: *const u64, stride: usize, row: u64, mut low: u64, mut high: u64) -> u64 {
        while low + 1 < high {
            let mid = low + (high - low) / 2;
            if unsafe { *prefix.add(mid as usize * stride) } <= row { low = mid; } else { high = mid; }
        }
        low
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn resident_scan<WD: Copy + Word, WR: Copy + Word, WS: Copy + Word, WT: Copy + Word, WL: Copy + Word, WV: Copy + Word>(
        delta: RadixLayoutView<WD, u64>,
        reachable: RadixLayoutView<WR, u64>, supertype: RadixLayoutView<WS, u64>, var_type: RadixLayoutView<WT, u64>,
        load: RadixLayoutView<WL, u64>, points: RadixLayoutView<WV, u64>, groups: *const u64, spans: *const u64,
        tiles: *const u64, partitions: u64, pairs: *mut u64, pair_capacity: u64, meta: *mut u64,
        group_capacity: u64, marks: *mut u64, writing: u32, out: *mut u64,
    ) {
        unsafe {
            let rows = *meta.add(SCANNED);
            if thread_index() as u64 >= rows || rows == u64::MAX { return; }
            let mark = marks.add(thread_index() * 2);
            let Some(mut w) = writer(delta, pairs, pair_capacity, meta, mark, writing != 0, out) else { return; };
            let runs = points.keys.run_count as u64;
            let segments = (*meta.add(GROUP_COUNT)).min(group_capacity) * runs;
            let width = partition_width(segments, partitions);
            let tile_count = segments.div_ceil(width);
            let stride = cuda_device::thread::gridDim_x() as u64 * 256;
            let mut row = cuda_device::thread::blockIdx_x() as u64 * 256 + cuda_device::thread::threadIdx_x() as u64;
            while row < rows {
                let tile = last_prefix(tiles, 1, row, 0, tile_count);
                let local = row - *tiles.add(tile as usize);
                let first = tile * width;
                let segment = last_prefix(spans.add(1), 2, local, first, (first + width).min(segments));
                let slot = *spans.add(segment as usize * 2) + (local - *spans.add(segment as usize * 2 + 1));
                probe_point(
                    reachable, supertype, var_type, load, points, groups.add((segment / runs) as usize * GROUP_WORDS),
                    (segment % runs) as u32, slot, &mut w,
                );
                row = row.saturating_add(stride);
            }
            w.finish(mark);
        }
    }

    /// Publish a checked device count. A poisoned attempt has no live prefix.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn seal(meta: *mut u64) {
        if cuda_device::thread::threadIdx_x() == 0 {
            unsafe {
                let rows = (*meta.add(KEPT_ROWS)).saturating_add(*meta.add(SPILL_ROWS));
                let scanned = (*meta.add(SCANNED)).saturating_add(*meta.add(SPILL_SCANNED));
                *meta.add(RESULT) = if *meta.add(FAILED) != 0 || scanned == u64::MAX
                    || rows > u32::MAX as u64 || *meta.add(PAIRS) > rows { NO_SPILL } else { rows };
            }
        }
    }

    /// One warp per saved pair, writing the front of the result. Inline
    /// writers own disjoint ranges after it.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn resident_expand<WD: Copy + Word>(
        delta: RadixLayoutView<WD, u64>, pairs: *const u64, pair_capacity: u64, meta: *const u64,
        out: *mut u64, output_capacity: u64,
    ) {
        unsafe {
            let count = (*meta.add(PAIRS)).min(pair_capacity);
            if *meta.add(RESULT) <= output_capacity {
                expand(delta, pairs, count, out);
            }
        }
    }

    #[inline(always)]
    fn expand<WD: Word>(delta: RadixLayoutView<WD, u64>, pairs: *const u64, count: u64, out: *mut u64) {
        unsafe {
            let lane = (cuda_device::thread::threadIdx_x() % 32) as u64;
            let warps = cuda_device::thread::gridDim_x() as u64 * 8;
            let mut index = cuda_device::thread::blockIdx_x() as u64 * 8 + (cuda_device::thread::threadIdx_x() / 32) as u64;
            while index < count {
                let pair = pairs.add(index as usize * PAIR_WORDS);
                let (first, base, packed, group_run) = (*pair, *pair.add(1), *pair.add(2), *pair.add(3) as u32);
                let (rows, to) = (packed >> 32, packed & 0xffff_ffff);
                let mut row = lane;
                while row < rows {
                    let heap = decode_key(delta, group_run, first + row, 1);
                    *out.add((base + row) as usize) = ((heap as u64) << 32) | to;
                    row += 32;
                }
                index += warps;
            }
        }
    }
}

/// What each input of the replaced `VPT_LoadArray@3` hole must read, in order.
const READS: [&str; 8] = [
    "delta arrayindexpointsto",
    "heapallocation_type[0, 1]",
    "supertypeof[0, 1]",
    "reachable[0]",
    "componenttype[0, 1]",
    "var_type[0, 1]",
    "varpointsto[0, 1]",
    "loadarrayindex[0, 1, 2]",
];

thread_local! {
    static MODULE: std::cell::RefCell<Option<(std::sync::Arc<cuda_core::CudaContext>, kernels::LoadedModule)>> =
        const { std::cell::RefCell::new(None) };
}

/// Blocks for `work` threads, at most the kernel's resident blocks.
fn grid(function: &cuda_core::CudaFunction, work: usize) -> gpu_datalog_runtime::Result<u32> {
    let resident = cq_gpu_runtime::launch_grid_for_kernel(function, usize::MAX, 256, 0)?;
    Ok(work.div_ceil(256).clamp(1, resident as usize) as u32)
}

/// The `VPT_LoadArray@3` hole: see the module documentation.
#[allow(clippy::too_many_arguments)]
pub fn vpt_load_array_delta_index<KD, WD, KH, WH, KR, WR, KC, WC, KS, WS, KT, WT, KL, WL, KV, WV>(
    arena: &mut CandidateArena,
    reads: &[&str],
    delta: &RadixLayout<KD, (), WD, u64, ()>,
    hat: &RadixLayout<KH, (), WH, u64, ()>,
    supertype: &RadixLayout<KS, (), WS, u64, ()>,
    reachable: &RadixLayout<KR, (), WR, u64, ()>,
    component: &RadixLayout<KC, (), WC, u64, ()>,
    var_type: &RadixLayout<KT, (), WT, u64, ()>,
    points: &RadixLayout<KV, (), WV, u64, ()>,
    load: &RadixLayout<KL, (), WL, u64, ()>,
) -> CandidateBatch
where
    WD: Copy + Word + 'static,
    WH: Copy + Word + 'static,
    WR: Copy + Word + 'static,
    WC: Copy + Word + 'static,
    WS: Copy + Word + 'static,
    WT: Copy + Word + 'static,
    WL: Copy + Word + 'static,
    WV: Copy + Word + 'static,
{
    // The printer binds inputs by the descriptions declared in lib.rs; this
    // catches drift between that list and this function's parameter order.
    assert_eq!(reads, &READS[..], "VPT_LoadArray@3: lib.rs manual(...) reads differ from this function's parameters");
    (|| -> gpu_datalog_runtime::Result<CandidateBatch> {
        let pool = arena.pool().clone();
        let packing = Packing::with_columns(&[<u32 as Scalar>::COLUMN, <u32 as Scalar>::COLUMN])?;
        let owners = vec![
            delta.owner(), hat.owner(), reachable.owner(), component.owner(),
            supertype.owner(), var_type.owner(), load.owner(), points.owner(),
        ];
        MODULE.with(|cache| -> gpu_datalog_runtime::Result<CandidateBatch> {
            let mut cache = cache.borrow_mut();
            if cache.as_ref().is_none_or(|(context, _)| !std::sync::Arc::ptr_eq(context, pool.context())) {
                *cache = Some((pool.context().clone(), unsafe { kernels::load(pool.context())? }));
            }
            let (_, module) = cache.as_ref().expect("loaded module");
            let (lease, rows) = resident_attempt(
                arena, &packing, module, points.run_count(), (TABLE_BYTES, TABLE_BYTES), delta.view_on(&pool)?,
                hat.view_on(&pool)?, component.view_on(&pool)?, reachable.view_on(&pool)?, supertype.view_on(&pool)?,
                var_type.view_on(&pool)?, load.view_on(&pool)?, points.view_on(&pool)?,
            )?;
            arena.record_count(rows);
            // Saved-pair and inline writers initialized disjoint ranges on this stream.
            unsafe { lease.finish(rows, owners) }
        })
    })()
    .expect("hand-written VPT_LoadArray@3 failed")
}

const TABLE_BYTES: usize = 8 << 20;

/// Count with bounded group/span and pair tables. Materialize only after the
/// final count: CandidateLease::finish is still a host-sized publication ABI.
/// No path/capacity decision about scratch crosses that boundary.
#[allow(clippy::too_many_arguments)]
fn resident_attempt<WD: Word + 'static, WH: Word + 'static, WC: Word + 'static, WR: Word + 'static,
    WS: Word + 'static, WT: Word + 'static, WL: Word + 'static, WV: Word + 'static>(
    arena: &mut CandidateArena, packing: &Packing, module: &kernels::LoadedModule, runs: usize,
    (group_bytes, pair_bytes): (usize, usize),
    delta: RadixLayoutView<WD, u64>, hat: RadixLayoutView<WH, u64>,
    component: RadixLayoutView<WC, u64>, reachable: RadixLayoutView<WR, u64>, supertype: RadixLayoutView<WS, u64>,
    var_type: RadixLayoutView<WT, u64>, load: RadixLayoutView<WL, u64>, points: RadixLayoutView<WV, u64>,
) -> gpu_datalog_runtime::Result<(gpu_datalog_runtime::CandidateLease, usize)> {
    use cuda_core::LaunchConfig1D;
    let pool = arena.pool().clone();
    let stream = pool.stream();
    let cfg = |blocks| LaunchConfig1D::new(blocks, 256, 0);
    let group_cap = group_bytes / 8 / (GROUP_WORDS + 2 * runs);
    let pair_cap = pair_bytes / 8 / PAIR_WORDS;
    let segments = group_cap * runs; // bounded by group_bytes / 16
    let groups_fn = module.prepare_resident_groups::<WD, WH, WC>(cfg(1))?;
    let scan_fn = module.prepare_resident_scan::<WD, WR, WS, WT, WL, WV>(cfg(1))?;
    // Two u64 continuation words per lane. Replay uses exactly these grids.
    let group_blocks = grid(groups_fn.function(), TABLE_BYTES / 16)?;
    let scan_blocks = grid(scan_fn.function(), TABLE_BYTES / 16)?;
    let span_blocks = grid(module.prepare_resident_spans::<WV>(cfg(1))?.function(), segments)?;
    let partitions = span_blocks as usize * 8;
    let meta = Buffer::<u64>::zeroed(pool.clone(), FAILED + 1)?;
    let group_lanes = group_blocks as usize * 256;
    let scan_lanes = scan_blocks as usize * 256;
    // One transient allocation. Group/span share one table budget; each
    // continuation table is bounded by the launch envelope, not by the join.
    let sizes = [group_cap * GROUP_WORDS, 2 * segments, partitions, pair_cap * PAIR_WORDS,
        group_lanes / 2, group_lanes * 2, scan_lanes * 2];
    let frame = unsafe { Buffer::<u64>::uninitialized(pool.clone(), sizes.iter().sum())? };
    let mut next = frame.ptr();
    let [groups, spans, tiles, pairs, group_skip, group_marks, scan_marks] = sizes.map(|words| {
        let start = next;
        next = next.wrapping_add(words);
        start
    });
    module.resident_groups::<WD, WH, WC>(
        stream, &module.prepare_resident_groups::<WD, WH, WC>(cfg(group_blocks))?,
        delta, hat, component, groups, group_cap as u64, meta.ptr(), group_skip.cast(),
        reachable.count, supertype.count, var_type.count, load.count, points.count,
    )?;
    module.resident_spans::<WV>(
        stream, &module.prepare_resident_spans::<WV>(cfg(span_blocks))?,
        points, groups, group_cap as u64, meta.ptr(), spans, tiles,
    )?;
    module.resident_tile_offsets(
        stream, &module.prepare_resident_tile_offsets(LaunchConfig1D::new(1, 32, 0))?,
        tiles, partitions as u64, runs as u64, group_cap as u64, meta.ptr(),
    )?;
    let scan = module.prepare_resident_scan::<WD, WR, WS, WT, WL, WV>(cfg(scan_blocks))?;
    let spill = module.prepare_spill_groups::<WD, WH, WC, WR, WS, WT, WL, WV>(cfg(group_blocks))?;
    let traverse = |writing, out| -> gpu_datalog_runtime::Result<()> {
        module.resident_scan::<WD, WR, WS, WT, WL, WV>(stream, &scan, delta, reachable, supertype, var_type, load,
            points, groups, spans, tiles, partitions as u64, pairs, pair_cap as u64,
            meta.ptr(), group_cap as u64, scan_marks, writing, out)?;
        module.spill_groups::<WD, WH, WC, WR, WS, WT, WL, WV>(stream, &spill, delta, hat, component,
            reachable, supertype, var_type, load, points, group_cap as u64, group_skip.cast(), pairs,
            pair_cap as u64, meta.ptr(), group_marks, writing, out)?;
        Ok(())
    };
    traverse(0, std::ptr::null_mut())?;
    module.seal(stream, &module.prepare_seal(cfg(1))?, meta.ptr())?;

    // The sole host bridge is the final validated length. No group counts,
    // pair counts, spill controls or scanned extents are observed or retried.
    let rows = meta.to_host_prefix(1)?[RESULT];
    gpu_datalog_runtime::record_readback();
    if rows == NO_SPILL { return Err("manual group, span or candidate count overflow".into()); }
    let lease = arena.reserve(packing.clone(), rows as usize)?;
    let blocks = grid(module.prepare_resident_expand::<WD>(cfg(1))?.function(), pair_cap * 32)?;
    module.resident_expand::<WD>(
        stream, &module.prepare_resident_expand::<WD>(cfg(blocks))?, delta, pairs, pair_cap as u64,
        meta.ptr(), lease.buffer().ptr(), lease.capacity() as u64,
    )?;
    traverse(1, lease.buffer().ptr())?;
    Ok((lease, rows as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpu_datalog_runtime::{DeviceRadixRun, Pool, RadixRunParams, Result, ScalarTuple, SortedBatch};
    use std::sync::Arc;

    #[test]
    fn seal_rejects_combined_spill_overflow_and_sticky_failures() -> Result<()> {
        let pool = Pool::new(0, 0, 0)?;
        let module = unsafe { kernels::load(pool.context())? };
        let launch = module.prepare_seal(cuda_core::LaunchConfig1D::new(1, 256, 0))?;
        for (kept, spill, scanned, extra, failure, expected) in [
            (u32::MAX as u64 - 1, 1, 0, 0, 0, u32::MAX as u64),
            (u32::MAX as u64, 1, 0, 0, 0, u64::MAX),
            (0, 0, u64::MAX - 1, 1, 0, u64::MAX),
            (0, 0, 0, 0, 1, u64::MAX),
        ] {
            let mut counts = [0; FAILED + 1];
            counts[KEPT_ROWS] = kept;
            counts[SPILL_ROWS] = spill;
            counts[SCANNED] = scanned;
            counts[SPILL_SCANNED] = extra;
            counts[FAILED] = failure;
            let meta = Buffer::from_host(pool.clone(), &counts)?;
            module.seal(pool.stream(), &launch, meta.ptr())?;
            assert_eq!(meta.to_host_prefix(1)?[RESULT], expected);
        }
        Ok(())
    }

    /// The fixture words are sorted, unsigned 8-bit fields in schema order.
    fn layout<K: ScalarTuple>(pool: &Arc<Pool>, words: &[u64]) -> Result<RadixLayout<K, (), u64, u64, ()>> {
        let pack = Packing::with_fields(&vec![(8, false); K::COLUMNS.len()])?;
        let params = RadixRunParams { ratio: 4, radix_bits: 0, merge_tile_rows: 32, block_threads: 256 };
        let mut set = DeviceRadixRun::new_set(pool.clone(), params, pack.bits())?;
        if !words.is_empty() {
            assert!(words.windows(2).all(|pair| pair[0] < pair[1]));
            let data = Buffer::from_host(pool.clone(), words)?;
            unsafe { set.append_sorted(SortedBatch::from_sorted(data, words.len())?)?; }
        }
        RadixLayout::publish(&set, pack)
    }

    #[test]
    fn bounded_group_and_pair_spills_preserve_candidate_multiplicity() -> Result<()> {
        let pool = Pool::new(0, 0, 0)?;
        let mut arena = CandidateArena::new(pool.clone());
        let module = unsafe { kernels::load(pool.context())? };
        let delta = layout::<(u32, u32)>(&pool, &[0x0109, 0x010a, 0x020b])?;
        let hat = layout::<(u32, u32)>(&pool, &[0x0103, 0x0204])?;
        let component = layout::<(u32, u32)>(&pool, &[0x0305, 0x0306, 0x0405])?;
        let reachable = layout::<(u32,)>(&pool, &[1])?;
        let supertype = layout::<(u32, u32)>(&pool, &[0x0705, 0x0706, 0x0805])?;
        let var_type = layout::<(u32, u32)>(&pool, &[0x1307, 0x1308, 0x1407])?;
        let points = layout::<(u32, u32)>(&pool, &[0x010c, 0x010d, 0x020c, 0x020e])?;
        let load = layout::<(u32, u32, u32)>(&pool, &[0x0c1301, 0x0c1402, 0x0d1401])?;
        let empty = layout::<(u32, u32)>(&pool, &[])?;
        let output = Packing::with_columns(&[<u32 as Scalar>::COLUMN; 2])?;
        let mut expected = Vec::new();
        for heap in [9u64, 10] {
            expected.extend([19, 19, 19, 20, 20].map(|to| heap << 32 | to));
        }
        expected.extend([11u64 << 32 | 19; 2]);
        let group = (GROUP_WORDS + 2 * points.run_count()) * 8;
        let pair = PAIR_WORDS * 8;
        for (d, budgets, want) in [
            (&delta, (3 * group, 7 * pair), expected.as_slice()),
            (&delta, (group, 7 * pair), expected.as_slice()),
            (&delta, (3 * group, pair), expected.as_slice()),
            (&delta, (group, pair), expected.as_slice()),
            (&delta, (0, 0), expected.as_slice()),
            (&empty, (0, 0), &[][..]),
        ] {
            let (lease, n) = resident_attempt(&mut arena, &output, &module, points.run_count(), budgets,
                d.view(), hat.view(), component.view(), reachable.view(), supertype.view(), var_type.view(),
                load.view(), points.view())?;
            let batch = unsafe { lease.finish(n, vec![])? };
            let mut actual = batch.buffer().to_host()?;
            actual.sort_unstable();
            assert_eq!(actual, want, "table bytes {budgets:?}");
        }
        Ok(())
    }
}
