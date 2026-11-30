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
//! 1. Group discovery intersects each component group's points-to ranges
//!    once and appends fixed-size, nonempty point tiles. Over budget, it saves
//!    the discovery lane and the number of tiles already retained.
//! 2. A warp takes a tile, probes the remaining predicates per point, and
//!    writes matching heaps straight into an unpublished lease. Wide heap
//!    ranges are expanded cooperatively. The same kernel handles overflow
//!    tiles without a second submission.
//! 3. Only the checked output length is downloaded. If the lease was short,
//!    its initialized prefix is copied; only warps with missing rows replay,
//!    each lane skipping its retained prefix and filling its own exact suffix.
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

// A tile holds (delta run, points run), delta interval, component, and
// points interval. Large spans are split; empty spans consume no scratch.
const TILE_WORDS: usize = 6;
const TILE_ROWS: u64 = 256;
const RESULT: usize = 0;
const TILES: usize = 1;
const GROUP_COUNT: usize = 2;
const SCANNED: usize = 3;
const COLD_GROUP_LANES: usize = 4;
const TAIL_ROWS: usize = 5;
const COLD_WARPS: usize = 6;
const META_WORDS: usize = COLD_WARPS + 1;
const POISON: u64 = 1 << 63;

/// In a lane's deterministic visit order, writes below the initial capacity
/// always form a prefix, regardless of inter-lane scheduling. A short lease
/// needs one continuation per affected lane, not one descriptor per match.
struct PairWriter<W: Word> {
    delta: RadixLayoutView<W, u64>,
    out: *mut u64,
    capacity: u64,
    meta: *mut u64,
    replay: bool,
    prefix: u64,
    tail: u64,
    invalid: bool,
    wide: u32,
    wide_base: u32,
    wide_to: u32,
}

impl<W: Word> PairWriter<W> {
    #[inline(always)]
    unsafe fn visit(&mut self, (r, first, last): (u32, u64, u64), to: i64) {
        unsafe {
            if self.invalid { return; }
            let rows = last - first;
            let (first, n, base) = if self.replay {
                let skip = rows.min(self.prefix);
                self.prefix -= skip;
                let n = rows - skip;
                let base = self.tail;
                self.tail += n;
                (first + skip, n, base)
            } else {
                // Limiting each invalid lane to one failed reservation keeps
                // the poisoned cursor from wrapping, even for corrupt extents.
                let base = reserve(self.meta, rows);
                if base > u32::MAX as u64 { self.invalid = true; return; }
                let n = rows.min(self.capacity.saturating_sub(base));
                self.prefix += n;
                self.tail += rows - n;
                (first, n, base)
            };
            // A tile shares the same delta interval. Hold its first wide
            // full-range match until reconvergence and use the entire warp.
            if n >= 32 && n == rows && self.wide == 0 {
                self.wide = n as u32;
                self.wide_base = base as u32;
                self.wide_to = to as u32;
            } else {
                let mut i = 0;
                while i < n {
                    let heap = decode_key(self.delta, r, first + i, 1);
                    *self.out.add((base + i) as usize) = (heap as u64) << 32 | to as u32 as u64;
                    i += 1;
                }
            }
        }
    }

    #[inline(always)]
    unsafe fn flush_warp(&mut self, r: u32, first: u64) {
        use cuda_device::warp::{ballot_sync, lane_id, shuffle_sync};
        let lane = lane_id();
        let mut pending = ballot_sync(u32::MAX, self.wide != 0);
        while pending != 0 {
            let src = pending.trailing_zeros();
            let base = shuffle_sync(u32::MAX, self.wide_base, src) as u64;
            let to = shuffle_sync(u32::MAX, self.wide_to, src) as u64;
            let n = shuffle_sync(u32::MAX, self.wide, src) as u64;
            let mut i = lane as u64;
            while i < n {
                unsafe {
                    let heap = decode_key(self.delta, r, first + i, 1);
                    *self.out.add((base + i) as usize) = (heap as u64) << 32 | to;
                }
                i += 32;
            }
            pending &= pending - 1;
        }
        self.wide = 0;
    }
}

#[device]
unsafe fn add(ptr: *mut u64, n: u64) -> u64 {
    unsafe { cuda_device::atomic::DeviceAtomicU64::from_ptr(ptr) }.fetch_add(n, cuda_device::atomic::AtomicOrdering::Relaxed)
}

#[device]
unsafe fn fail(meta: *mut u64) {
    unsafe { cuda_device::atomic::DeviceAtomicU64::from_ptr(meta.add(RESULT)) }
        .fetch_or(POISON, cuda_device::atomic::AtomicOrdering::Relaxed);
}

#[device]
unsafe fn reserve(meta: *mut u64, rows: u64) -> u64 {
    if rows <= u32::MAX as u64 {
        let base = unsafe { add(meta.add(RESULT), rows) };
        if base <= u32::MAX as u64 - rows { return base; }
    }
    unsafe { fail(meta) };
    POISON
}

#[device]
unsafe fn record_extent(meta: *mut u64, counter: usize, n: u64, limit: u64) {
    if n != 0 && unsafe { add(meta.add(counter), n) }.saturating_add(n) > limit {
        unsafe { fail(meta) };
    }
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

    /// Build only nonempty tiles; emit a continuation only on a table miss.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn resident_groups<WD: Copy + Word, WH: Copy + Word, WC: Copy + Word, WV: Copy + Word>(
        delta: RadixLayoutView<WD, u64>, hat: RadixLayoutView<WH, u64>, component: RadixLayoutView<WC, u64>,
        points: RadixLayoutView<WV, u64>, tiles: *mut u64, capacity: u64, meta: *mut u64, cold: *mut u64,
        reachable_count: *const u64, supertype_count: *const u64, var_type_count: *const u64, load_count: *const u64,
    ) {
        unsafe {
            let lane = thread_index() as u64;
            if lane >= *delta.count || *hat.count == 0 || *component.count == 0 || *points.count == 0
                || *reachable_count == 0 || *supertype_count == 0 || *var_type_count == 0 || *load_count == 0 { return; }
            let mut kept = 0;
            let mut spilled = false;
            let mut groups = 0u64;
            let mut scanned = 0u64;
            visit_groups(delta, hat, component, lane, thread_stride(), |group| {
                groups = groups.saturating_add(1);
                visit_spans(points, group[3] as i64, |r, start, end| {
                    let length = end - start;
                    scanned = scanned.saturating_add(length);
                    if spilled { return; }
                    let chunks = length.div_ceil(TILE_ROWS);
                    let base = add(meta.add(TILES), chunks.min(capacity + 1));
                    let live = chunks.min(capacity.saturating_sub(base));
                    let mut i = 0;
                    while i < live {
                        let begin = start + i * TILE_ROWS;
                        *tiles.add((base + i) as usize * TILE_WORDS).cast::<[u64; TILE_WORDS]>() = [
                            group[0] << 32 | r as u64, group[1], group[2], group[4],
                            begin, begin.saturating_add(TILE_ROWS).min(end),
                        ];
                        i += 1;
                    }
                    kept += live;
                    spilled = live != chunks;
                });
            });
            record_extent(meta, GROUP_COUNT, groups, u32::MAX as u64);
            record_extent(meta, SCANNED, scanned, u64::MAX - 1);
            if spilled {
                let at = add(meta.add(COLD_GROUP_LANES), 1) as usize;
                *cold.add(at * 2) = lane;
                *cold.add(at * 2 + 1) = kept;
            }
        }
    }

    #[inline(always)]
    fn visit_groups<WD: Word, WH: Word, WC: Word>(
        delta: RadixLayoutView<WD, u64>, hat: RadixLayoutView<WH, u64>, component: RadixLayoutView<WC, u64>,
        mut position: u64, stride: u64, mut visit: impl FnMut([u64; GROUP_WORDS]),
    ) {
        unsafe {
            let total = keys(delta);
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
        load: RadixLayoutView<WL, u64>, points: RadixLayoutView<WV, u64>, delta_group: (u32, u64, u64),
        element: i64, points_run: u32, slot: u64, writer: &mut PairWriter<WD>,
    ) {
        unsafe {
            let base = decode_key(points, points_run, slot, 1);
            let (load_low, load_high, load_fits) = prefix1(load, base);
            if !load_fits { return; }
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
    fn thread_stride() -> u64 { cuda_device::thread::gridDim_x() as u64 * 256 }

    #[inline(always)]
    fn visit_spans<WV: Word>(
        points: RadixLayoutView<WV, u64>, heap: i64, mut visit: impl FnMut(u32, u64, u64),
    ) {
        unsafe {
            let (low, high, fits) = prefix1(points, heap);
            if !fits { return; }
            let mut r = 0;
            while r < points.keys.run_count {
                let (first, end) = interval(run(points.keys, r), low, high);
                if first < end { visit(r, first, end); }
                r += 1;
            }
        }
    }

    #[inline(always)]
    unsafe fn scan_span<WD: Word, WR: Word, WS: Word, WT: Word, WL: Word, WV: Word>(
        reachable: RadixLayoutView<WR, u64>, supertype: RadixLayoutView<WS, u64>, var_type: RadixLayoutView<WT, u64>,
        load: RadixLayoutView<WL, u64>, points: RadixLayoutView<WV, u64>, group: (u32, u64, u64),
        element: i64, r: u32, mut start: u64, end: u64, active: bool, w: &mut PairWriter<WD>,
    ) {
        let lane = cuda_device::warp::lane_id() as u64;
        while start < end {
            unsafe {
                if active && lane < end - start {
                    probe_point(reachable, supertype, var_type, load, points, group, element, r, start + lane, w);
                }
                if group.2 - group.1 >= 32 { w.flush_warp(group.0, group.1); }
            }
            start = start.saturating_add(32);
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn resident_scan<WD: Copy + Word, WH: Copy + Word, WC: Copy + Word, WR: Copy + Word,
        WS: Copy + Word, WT: Copy + Word, WL: Copy + Word, WV: Copy + Word>(
        delta: RadixLayoutView<WD, u64>, hat: RadixLayoutView<WH, u64>, component: RadixLayoutView<WC, u64>,
        reachable: RadixLayoutView<WR, u64>, supertype: RadixLayoutView<WS, u64>, var_type: RadixLayoutView<WT, u64>,
        load: RadixLayoutView<WL, u64>, points: RadixLayoutView<WV, u64>, tiles: *const u64, capacity: u64,
        cold: *const u64, group_stride: u64, meta: *mut u64, warps: *mut u64, marks: *mut u64,
        out: *mut u64, initial_capacity: u64, replay: u32,
    ) {
        use cuda_device::warp::{ballot_sync, lane_id};
        unsafe {
            let lane = lane_id();
            let id = thread_index() as u64 / 32;
            let stride = thread_stride() / 32;
            let (warp, mask) = if replay == 0 { (id, u32::MAX) } else {
                if id >= *meta.add(COLD_WARPS) { return; }
                let task = *warps.add(id as usize);
                (task >> 32, task as u32)
            };
            let active = mask >> lane & 1 != 0;
            let mark = marks.add((warp * 32 + lane as u64) as usize * 2);
            let (prefix, tail) = if replay != 0 && active {
                (*mark, initial_capacity + *mark.add(1))
            } else { (0, 0) };
            let mut w = PairWriter { delta, meta, out, capacity: initial_capacity, replay: replay != 0,
                prefix, tail, invalid: false, wide: 0, wide_base: 0, wide_to: 0 };
            let mut i = warp;
            let count = (*meta.add(TILES)).min(capacity);
            let cold_count = *meta.add(COLD_GROUP_LANES);
            if i >= count && i >= cold_count { return; }
            while i < count {
                let t = tiles.add(i as usize * TILE_WORDS);
                let runs = *t;
                scan_span(reachable, supertype, var_type, load, points, ((runs >> 32) as u32, *t.add(1), *t.add(2)),
                    *t.add(3) as i64, runs as u32, *t.add(4), *t.add(5), active, &mut w);
                i += stride;
            }
            // Reconstruct only spans beyond this discovery lane's retained
            // tile prefix. Each original interval, even a very long one, is
            // probed by a whole warp rather than a serial spilling thread.
            let mut i = warp;
            while i < cold_count {
                let item = cold.add(i as usize * 2);
                let mut skip = *item.add(1);
                visit_groups(delta, hat, component, *item, group_stride, |g| {
                    visit_spans(points, g[3] as i64, |r, start, end| {
                        let chunks = (end - start).div_ceil(TILE_ROWS);
                        if skip >= chunks { skip -= chunks; return; }
                        let first = start + skip * TILE_ROWS;
                        skip = 0;
                        scan_span(reachable, supertype, var_type, load, points, (g[0] as u32, g[1], g[2]),
                            g[4] as i64, r, first, end, active, &mut w);
                    });
                });
                i += stride;
            }
            if replay == 0 {
                let mask = ballot_sync(u32::MAX, w.tail != 0);
                if w.tail != 0 {
                    *mark = w.prefix;
                    *mark.add(1) = add(meta.add(TAIL_ROWS), w.tail);
                }
                if mask != 0 && lane == 0 {
                    let at = add(meta.add(COLD_WARPS), 1);
                    *warps.add(at as usize) = warp << 32 | mask as u64;
                }
            }
        }
    }

    /// Exercise the production extent operations at boundaries impractical
    /// to reach with materialized test inputs; never submitted by the hole.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn exercise_extents(meta: *mut u64, spill: u64, scanned: u64) {
        if thread_index() == 0 {
            unsafe {
                record_extent(meta, SCANNED, scanned, u64::MAX - 1);
                reserve(meta, spill);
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
    // Mutable scratch never crosses streams: a pool is bound to its stream.
    static FRAME: std::cell::RefCell<Option<std::sync::Arc<Buffer<u64>>>> = const { std::cell::RefCell::new(None) };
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
            let output_hint = arena.capacity_hint(&packing).clamp(1 << 12, u32::MAX as usize);
            let (lease, rows) = resident_attempt(
                arena, &packing, module, (TABLE_BYTES, output_hint), delta.view_on(&pool)?,
                hat.view_on(&pool)?, component.view_on(&pool)?, reachable.view_on(&pool)?, supertype.view_on(&pool)?,
                var_type.view_on(&pool)?, load.view_on(&pool)?, points.view_on(&pool)?,
            )?;
            arena.record_count(rows);
            // Both the prefix and any exact tail were initialized on this stream.
            unsafe { lease.finish(rows, owners) }
        })
    })()
    .expect("hand-written VPT_LoadArray@3 failed")
}

const TABLE_BYTES: usize = 8 << 20;

/// Direct materialization with a bounded tile workspace. Neither tile counts
/// nor continuation sizes cross the final host-sized publication boundary.
#[allow(clippy::too_many_arguments)]
fn resident_attempt<WD: Word + 'static, WH: Word + 'static, WC: Word + 'static, WR: Word + 'static,
    WS: Word + 'static, WT: Word + 'static, WL: Word + 'static, WV: Word + 'static>(
    arena: &mut CandidateArena, packing: &Packing, module: &kernels::LoadedModule,
    (tile_bytes, output_hint): (usize, usize),
    delta: RadixLayoutView<WD, u64>, hat: RadixLayoutView<WH, u64>,
    component: RadixLayoutView<WC, u64>, reachable: RadixLayoutView<WR, u64>, supertype: RadixLayoutView<WS, u64>,
    var_type: RadixLayoutView<WT, u64>, load: RadixLayoutView<WL, u64>, points: RadixLayoutView<WV, u64>,
) -> gpu_datalog_runtime::Result<(gpu_datalog_runtime::CandidateLease, usize)> {
    use cuda_core::LaunchConfig1D;
    let pool = arena.pool().clone();
    let stream = pool.stream();
    let cfg = |blocks| LaunchConfig1D::new(blocks, 256, 0);
    let tile_cap = tile_bytes / (8 * TILE_WORDS);
    let group_fn = module.prepare_resident_groups::<WD, WH, WC, WV>(cfg(1))?;
    let scan_fn = module.prepare_resident_scan::<WD, WH, WC, WR, WS, WT, WL, WV>(cfg(1))?;
    let group_blocks = grid(group_fn.function(), TABLE_BYTES / 16)?;
    let scan_blocks = grid(scan_fn.function(), TABLE_BYTES / 16)?;
    let group_lanes = group_blocks as usize * 256;
    let scan_lanes = scan_blocks as usize * 256;
    let sizes = [tile_cap * TILE_WORDS, 2 * group_lanes, scan_lanes / 32, 2 * scan_lanes];
    let frame = FRAME.with(|cache| -> gpu_datalog_runtime::Result<_> {
        let mut cache = cache.borrow_mut();
        let len = sizes.iter().sum();
        if cache.as_ref().is_none_or(|b| !std::sync::Arc::ptr_eq(b.pool(), &pool) || b.len() < len) {
            // Stream order protects reuse. No stale continuation is reachable:
            // only this attempt's initialized tile and queue prefixes are read.
            *cache = Some(std::sync::Arc::new(unsafe { Buffer::uninitialized(pool.clone(), len)? }));
        }
        Ok(cache.as_ref().expect("allocated manual workspace").clone())
    })?;
    let mut next = frame.ptr();
    let [tiles, cold, warps, marks] = sizes.map(|words| {
        let start = next;
        next = next.wrapping_add(words);
        start
    });
    let meta = Buffer::<u64>::zeroed(pool.clone(), META_WORDS)?;
    let mut lease = arena.reserve(packing.clone(), output_hint)?;
    let capacity = lease.capacity();
    module.resident_groups::<WD, WH, WC, WV>(stream,
        &module.prepare_resident_groups::<WD, WH, WC, WV>(cfg(group_blocks))?, delta, hat, component, points,
        tiles, tile_cap as u64, meta.ptr(), cold, reachable.count, supertype.count, var_type.count, load.count)?;
    let launch = module.prepare_resident_scan::<WD, WH, WC, WR, WS, WT, WL, WV>(cfg(scan_blocks))?;
    let emit = |out, replay| module.resident_scan::<WD, WH, WC, WR, WS, WT, WL, WV>(stream, &launch,
        delta, hat, component, reachable, supertype, var_type, load, points, tiles, tile_cap as u64,
        cold, group_lanes as u64, meta.ptr(), warps, marks, out, capacity as u64, replay);
    emit(lease.buffer().ptr(), 0)?;
    let rows = meta.to_host_prefix(1)?[RESULT];
    gpu_datalog_runtime::record_readback();
    if rows > u32::MAX as u64 { return Err("manual group, span or candidate count overflow".into()); }
    if rows as usize > capacity {
        let exact = arena.reserve(packing.clone(), rows as usize)?;
        if capacity != 0 {
            // The atomic reservations cover every prefix row, including a
            // partially fitting group. Keep the lease live through this copy.
            unsafe { cuda_core::simt::memory::memcpy_dtod_async(exact.buffer().cu_deviceptr(),
                lease.buffer().cu_deviceptr(), capacity * 8, stream.cu_stream())?; }
        }
        emit(exact.buffer().ptr(), 1)?;
        lease = exact;
    }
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
        let launch = module.prepare_exercise_extents(cuda_core::LaunchConfig1D::new(1, 256, 0))?;
        for (kept, spill, scanned, extra, valid) in [
            (u32::MAX as u64 - 1, 1, 0, 0, true),
            (u32::MAX as u64, 1, 0, 0, false),
            (0, 0, u64::MAX - 1, 1, false),
            (POISON, 1, 0, 0, false),
            (0, u64::MAX, 0, 0, false),
        ] {
            let mut counts = [0; META_WORDS];
            counts[RESULT] = kept;
            counts[SCANNED] = scanned;
            let meta = Buffer::from_host(pool.clone(), &counts)?;
            module.exercise_extents(pool.stream(), &launch, meta.ptr(), spill, extra)?;
            let result = meta.to_host_prefix(1)?[RESULT];
            if valid { assert_eq!(result, u32::MAX as u64); } else { assert_ne!(result & POISON, 0); }
        }
        Ok(())
    }

    /// The fixture words are sorted, unsigned 8-bit fields in schema order.
    fn layout<K: ScalarTuple>(pool: &Arc<Pool>, words: &[u64]) -> Result<RadixLayout<K, (), u64, u64, ()>> {
        layout_bits(pool, words, 8)
    }

    fn layout_bits<K: ScalarTuple>(pool: &Arc<Pool>, words: &[u64], bits: u32) -> Result<RadixLayout<K, (), u64, u64, ()>> {
        let pack = Packing::with_fields(&vec![(bits, false); K::COLUMNS.len()])?;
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
        let wide = layout::<(u32, u32)>(&pool, &(0x0100..0x0141).collect::<Vec<_>>())?;
        let mut wide_rows = Vec::new();
        for heap in 0..65u64 { wide_rows.extend([19, 19, 19, 20, 20].map(|to| heap << 32 | to)); }
        let tile = 8 * TILE_WORDS;
        for (d, budgets, want) in [
            (&delta, (3 * tile, 12), expected.as_slice()),
            (&delta, (tile, 12), expected.as_slice()),
            (&delta, (3 * tile, 1), expected.as_slice()),
            (&delta, (tile, 1), expected.as_slice()),
            (&wide, (tile, 67), wide_rows.as_slice()),
            (&wide, (0, 0), wide_rows.as_slice()),
            (&delta, (0, 0), expected.as_slice()),
            (&empty, (0, 0), &[][..]),
        ] {
            // Force the chosen output budget instead of reusing a larger idle lease.
            let mut arena = CandidateArena::new(pool.clone());
            let (lease, n) = resident_attempt(&mut arena, &output, &module, budgets,
                d.view(), hat.view(), component.view(), reachable.view(), supertype.view(), var_type.view(),
                load.view(), points.view())?;
            let batch = unsafe { lease.finish(n, vec![])? };
            let mut actual = batch.buffer().to_host()?;
            actual.sort_unstable();
            assert_eq!(actual, want, "(tile bytes, initial rows) = {budgets:?}");
        }
        // Both sides of a single split points span produce a hit. Force
        // discovery to keep exactly its first tile, then cross the initial
        // output boundary inside a wide match while replaying the rest.
        let many_points = layout_bits::<(u32, u32)>(&pool,
            &(0..320u64).map(|base| (1 << 16) | base).collect::<Vec<_>>(), 16)?;
        let far_load = layout_bits::<(u32, u32, u32)>(&pool,
            &[(12 << 32) | (19 << 16) | 1, (300 << 32) | (20 << 16) | 1], 16)?;
        let mut arena = CandidateArena::new(pool.clone());
        let (lease, n) = resident_attempt(&mut arena, &output, &module, (tile, 67), wide.view(),
            hat.view(), component.view(), reachable.view(), supertype.view(), var_type.view(), far_load.view(),
            many_points.view())?;
        let mut actual = unsafe { lease.finish(n, vec![])? }.buffer().to_host()?;
        actual.sort_unstable();
        assert_eq!(actual, wide_rows);
        Ok(())
    }
}
