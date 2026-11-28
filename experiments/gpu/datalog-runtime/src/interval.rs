//! Interval rows: a relation whose last two packed fields are a half-open
//! point interval `[lo, hi)` and whose leading fields are its key. A sorted
//! (`(key, lo, hi)` word order) set of such rows is *coalesced* when, per key,
//! its intervals are disjoint and not touching; then the rows of one key are
//! also sorted by `hi`, and each covered point lies in exactly one row.
//!
//! Primitives (theory/REPORT.md §4, P1 and P2), all stream ordered on the
//! caller's pool and with one count readback each:
//! - [`coalesce`]: sorted rows → coalesced rows covering the same points
//!   (segmented running max of `hi` per key, start flags, ordered compaction).
//! - [`difference`]: coalesced candidates minus the coverage of coalesced
//!   accepted runs (predecessor search, then a forward scan over the
//!   overlapping accepted rows; 0..k pieces per candidate, count then write).
//! - [`fresh`]: what an interval-schema admission needs: sorted candidate rows
//!   → coalesced coverage minus *all* committed runs' coverage.
//!
//! [`exclusive_scan`] is the shared u32-count → u64-offset prefix sum.
use crate::{runs::RunView, Buffer, Packing, Pool, Result, SortedBatch, Word};
use cuda_core::{DeviceCopy, LaunchConfig1D};
use std::sync::Arc;

/// Field geometry of an interval packing: key = every field before `lo`.
/// Only [`IntervalShape::of`] constructs one.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IntervalShape {
    pub(crate) key_shift: u32,
    pub(crate) key_bits: u32,
    pub(crate) lo_shift: u32,
    pub(crate) hi_shift: u32,
    pub(crate) bits: u32,
}
// SAFETY: plain integers.
unsafe impl DeviceCopy for IntervalShape {}

impl IntervalShape {
    /// The last two fields are `lo` and `hi`, of equal unsigned width ≤ 32;
    /// the key fields above them use at most 64 bits.
    pub fn of(packing: &Packing) -> Result<Self> {
        let fields: Vec<_> = packing.packed_fields().collect();
        let [.., lo, hi] = fields[..] else {
            return Err("an interval packing needs lo and hi fields".into());
        };
        if lo.bits != hi.bits || lo.bits > 32 || lo.signed != 0 || hi.signed != 0 || hi.shift != 0 {
            return Err("interval bounds must be equal-width unsigned fields of at most 32 bits, last".into());
        }
        let key_bits = packing.bits() - 2 * lo.bits;
        if key_bits > 64 {
            return Err("interval keys wider than 64 bits are unsupported".into());
        }
        Ok(Self { key_shift: lo.shift + lo.bits, key_bits, lo_shift: lo.shift, hi_shift: 0, bits: lo.bits })
    }
}

fn empty<W: Word>(pool: &Arc<Pool>) -> Result<SortedBatch<W>> {
    // SAFETY: an empty prefix is trivially initialized, sorted and unique.
    unsafe { SortedBatch::from_sorted(Buffer::uninitialized(pool.clone(), 0)?, 0) }
}

fn read_u64(pool: &Arc<Pool>, buffer: &Buffer<u64>) -> Result<u64> {
    let mut value = 0u64;
    // SAFETY: the preceding kernels initialized one u64; the target outlives sync.
    unsafe {
        cuda_core::simt::memory::memcpy_dtoh_async(&mut value, buffer.cu_deviceptr(), 8, pool.stream().cu_stream())?;
    }
    crate::record_readback();
    pool.stream().synchronize()?;
    Ok(value)
}

fn grid(items: usize) -> u32 {
    items.clamp(1, 142 * 64) as u32
}

/// P1: the first `n` rows of `rows` → coalesced rows covering the same points.
/// # Safety
/// The first `n` rows are initialized in `shape`'s packing with `lo < hi`
/// (rows with `lo >= hi` are not rejected; the output is then unspecified),
/// sorted by word, ready on `pool`'s stream and immutable until this returns.
pub unsafe fn coalesce<W: Word>(pool: &Arc<Pool>, shape: IntervalShape, rows: &Buffer<W>, n: usize) -> Result<SortedBatch<W>> {
    if n > rows.len() || !pool.shares_memory(rows.pool()) {
        return Err("interval rows exceed their buffer or belong to another pool".into());
    }
    if n == 0 {
        return empty(pool);
    }
    crate::phases::admission_scope!(c"admit/interval-coalesce", n);
    let module = module(pool)?;
    let stream = pool.stream();
    let tiles = n.div_ceil(1024);
    let tile_head = Buffer::<u32>::zeroed(pool.clone(), tiles)?;
    let tile_max = Buffer::<u32>::zeroed(pool.clone(), tiles)?;
    let carry = Buffer::<u32>::zeroed(pool.clone(), tiles)?;
    // Per-tile start counts, scanned in place into exclusive tile offsets.
    let offsets = Buffer::<u64>::zeroed(pool.clone(), tiles)?;
    let total = Buffer::<u64>::zeroed(pool.clone(), 1)?;
    // SAFETY: coalesce_flags writes every row's running maximum.
    let runmax = unsafe { Buffer::<u32>::uninitialized(pool.clone(), n)? };
    let shared = || LaunchConfig1D::new(grid(tiles), 256, 4096);
    module.coalesce_tiles::<W>(stream, &module.prepare_coalesce_tiles::<W>(shared())?,
        rows.ptr(), n as u64, shape, tile_head.ptr(), tile_max.ptr())?;
    module.coalesce_carry(stream, &module.prepare_coalesce_carry(LaunchConfig1D::new(1, 256, 4096))?,
        tile_head.ptr(), tile_max.ptr(), tiles as u64, carry.ptr())?;
    module.coalesce_flags::<W>(stream, &module.prepare_coalesce_flags::<W>(shared())?,
        rows.ptr(), n as u64, shape, carry.ptr(), runmax.ptr(), offsets.ptr())?;
    module.scan_top(stream, &module.prepare_scan_top(LaunchConfig1D::new(1, 256, 256 * 8))?,
        offsets.ptr(), tiles as u64, total.ptr())?;
    let groups = read_u64(pool, &total)? as usize;
    // SAFETY: coalesce_write and coalesce_finish initialize all `groups` rows.
    let output = unsafe { Buffer::<W>::uninitialized(pool.clone(), groups)? };
    let his = unsafe { Buffer::<u32>::uninitialized(pool.clone(), groups)? };
    module.coalesce_write::<W>(stream, &module.prepare_coalesce_write::<W>(shared())?,
        rows.ptr(), n as u64, shape, runmax.ptr(), offsets.ptr(), output.ptr(), his.ptr())?;
    module.coalesce_finish::<W>(stream, &module.prepare_coalesce_finish::<W>(LaunchConfig1D::new(grid(groups.div_ceil(256)), 256, 0))?,
        output.ptr(), his.ptr(), groups as u64, shape)?;
    // SAFETY: coalesced groups are emitted in input order, disjoint per key.
    unsafe { SortedBatch::from_sorted(output, groups) }
}

/// P2 against borrowed runs: `candidates` minus the coverage of every run in
/// `accepted`, applied one run at a time. Rows with `lo >= hi` are not
/// rejected; they cover nothing and their output is unspecified.
/// # Safety
/// Every row is `shape`'s packing with `lo < hi`, ready on `pool`'s stream and
/// immutable until this returns. `candidates` is coalesced. Each accepted run
/// is sorted and per key pairwise non-overlapping (touching rows are fine).
pub(crate) unsafe fn difference_views<W: Word>(
    pool: &Arc<Pool>, shape: IntervalShape, candidates: SortedBatch<W>, accepted: &[RunView<W>],
) -> Result<SortedBatch<W>> {
    let module = module(pool)?;
    let stream = pool.stream();
    let mut current = candidates;
    for run in accepted {
        if current.is_empty() || run.len == 0 {
            continue;
        }
        crate::phases::admission_scope!(c"admit/interval-difference", current.len());
        let n = current.len();
        let counts = Buffer::<u32>::zeroed(pool.clone(), n)?;
        let launch = LaunchConfig1D::new(grid(n.div_ceil(256)), 256, 0);
        let prepared = module.prepare_difference::<W>(launch)?;
        let null = std::ptr::null_mut();
        module.difference::<W>(stream, &prepared, current.buffer().ptr(), n as u64, run.ptr, run.len as u64,
            shape, counts.ptr(), std::ptr::null(), null)?;
        let (starts, total) = exclusive_scan_on(pool, &module, &counts, n)?;
        let pieces = read_u64(pool, &total)? as usize;
        // SAFETY: the write pass initializes every counted piece.
        let output = unsafe { Buffer::<W>::uninitialized(pool.clone(), pieces)? };
        if pieces != 0 {
            module.difference::<W>(stream, &prepared, current.buffer().ptr(), n as u64, run.ptr, run.len as u64,
                shape, counts.ptr(), starts.ptr(), output.ptr())?;
        }
        // SAFETY: pieces of disjoint, non-touching candidates stay in order.
        current = unsafe { SortedBatch::from_sorted(output, pieces)? };
    }
    Ok(current)
}

/// P2: coalesced `candidates` minus the coverage of each `accepted` run.
/// # Safety
/// As [`difference_views`], for every batch.
pub unsafe fn difference<W: Word>(
    pool: &Arc<Pool>, shape: IntervalShape, candidates: SortedBatch<W>, accepted: &[SortedBatch<W>],
) -> Result<SortedBatch<W>> {
    if !accepted.iter().chain([&candidates]).all(|batch| pool.shares_memory(batch.buffer().pool())) {
        return Err("interval batches belong to another pool".into());
    }
    let views: Vec<_> = accepted.iter().map(SortedBatch::view).collect();
    difference_views(pool, shape, candidates, &views)
}

/// Interval-schema admission: sorted unique candidate rows → their coalesced
/// coverage minus the coverage of every committed run. Committed runs must
/// each be sorted and per key non-overlapping; they may touch each other.
/// # Safety
/// As [`coalesce`] for `sorted` and [`difference_views`] for `committed`.
pub(crate) unsafe fn fresh<W: Word>(
    pool: &Arc<Pool>, shape: IntervalShape, sorted: &SortedBatch<W>, committed: &[RunView<W>],
) -> Result<SortedBatch<W>> {
    // SAFETY: forwarded premises; coalesce's output is coalesced.
    unsafe {
        let coalesced = coalesce(pool, shape, sorted.buffer(), sorted.len())?;
        difference_views(pool, shape, coalesced, committed)
    }
}

/// Exclusive prefix sums of the first `items` u32 `counts` as u64 offsets, and the total.
pub(crate) fn exclusive_scan(pool: &Arc<Pool>, counts: &Buffer<u32>, items: usize) -> Result<(Buffer<u64>, Buffer<u64>)> {
    if items > counts.len() {
        return Err("scan items exceed the count buffer".into());
    }
    exclusive_scan_on(pool, &*module(pool)?, counts, items)
}

fn exclusive_scan_on(
    pool: &Arc<Pool>, module: &interval_kernels::LoadedModule, counts: &Buffer<u32>, items: usize,
) -> Result<(Buffer<u64>, Buffer<u64>)> {
    let stream = pool.stream();
    let tiles = items.div_ceil(1024).max(1);
    let sums = Buffer::<u64>::zeroed(pool.clone(), tiles)?;
    let total = Buffer::<u64>::zeroed(pool.clone(), 1)?;
    // SAFETY: scan_apply writes every offset below `items`.
    let offsets = unsafe { Buffer::<u64>::uninitialized(pool.clone(), items.max(1))? };
    if items == 0 {
        return Ok((offsets, total));
    }
    let blocks = grid(tiles);
    module.scan_tiles(stream, &module.prepare_scan_tiles(LaunchConfig1D::new(blocks, 256, 8))?,
        counts.ptr(), items as u64, sums.ptr())?;
    module.scan_top(stream, &module.prepare_scan_top(LaunchConfig1D::new(1, 256, 256 * 8))?,
        sums.ptr(), tiles as u64, total.ptr())?;
    module.scan_apply(stream, &module.prepare_scan_apply(LaunchConfig1D::new(blocks, 256, 256 * 8))?,
        counts.ptr(), items as u64, sums.ptr(), offsets.ptr())?;
    Ok((offsets, total))
}

/// Loads the interval kernels into `pool`'s context (see [`crate::sweep::preload`]).
pub(crate) fn preload(pool: &Pool) -> Result<()> {
    module(pool).map(drop)
}

thread_local! {
    static MODULE: std::cell::RefCell<Option<(Arc<cuda_core::CudaContext>, std::rc::Rc<interval_kernels::LoadedModule>)>> =
        const { std::cell::RefCell::new(None) };
}

fn module(pool: &Pool) -> Result<std::rc::Rc<interval_kernels::LoadedModule>> {
    MODULE.with(|cache| {
        if let Some((context, module)) = cache.borrow().as_ref() {
            if Arc::ptr_eq(context, pool.context()) {
                return Ok(module.clone());
            }
        }
        let module = std::rc::Rc::new(unsafe { interval_kernels::load(pool.context())? });
        *cache.borrow_mut() = Some((pool.context().clone(), module.clone()));
        Ok(module)
    })
}

#[cuda_host::cuda_module]
mod interval_kernels {
    use super::IntervalShape;
    use crate::Word;
    use cuda_device::{
        atomic::{AtomicOrdering::Relaxed, DeviceAtomicU32, DeviceAtomicU64},
        device, kernel, launch_bounds, launch_contract, thread, DynamicSharedArray,
    };

    #[device]
    fn key_of<W: Word>(word: &W, shape: IntervalShape) -> u64 {
        if shape.key_bits == 0 { 0 } else { word.extract(shape.key_shift, shape.key_bits) }
    }
    #[device]
    fn lo_of<W: Word>(word: &W, shape: IntervalShape) -> u32 {
        word.extract(shape.lo_shift, shape.bits) as u32
    }
    #[device]
    fn hi_of<W: Word>(word: &W, shape: IntervalShape) -> u32 {
        word.extract(shape.hi_shift, shape.bits) as u32
    }
    /// Row `i` starts a new key (row 0 always does).
    #[device]
    fn key_head<W: Word>(rows: *const W, i: u64, shape: IntervalShape) -> bool {
        i == 0 || unsafe { key_of(&*rows.add(i as usize), shape) != key_of(&*rows.add(i as usize - 1), shape) }
    }

    /// Inclusive segmented max scan over 256 threads of `(head, value)`.
    /// `flags`/`values` are 256-entry shared arrays.
    #[device]
    fn segmented_max(head: u32, value: u32, flags: *mut u32, values: *mut u32, tid: u32) -> (u32, u32) {
        unsafe {
            *flags.add(tid as usize) = head;
            *values.add(tid as usize) = value;
            thread::sync_threads();
            let mut offset = 1u32;
            while offset < 256 {
                let (other_flag, other_value) = if tid >= offset {
                    (*flags.add((tid - offset) as usize), *values.add((tid - offset) as usize))
                } else {
                    (0, 0)
                };
                thread::sync_threads();
                if tid >= offset {
                    if *flags.add(tid as usize) == 0 {
                        let mine = *values.add(tid as usize);
                        *values.add(tid as usize) = if other_value > mine { other_value } else { mine };
                    }
                    *flags.add(tid as usize) |= other_flag;
                }
                thread::sync_threads();
                offset *= 2;
            }
            (*flags.add(tid as usize), *values.add(tid as usize))
        }
    }

    /// The (head seen, trailing max) aggregate of one thread's four rows.
    #[device]
    fn thread_aggregate<W: Word>(rows: *const W, n: u64, first: u64, shape: IntervalShape) -> (u32, u32) {
        let (mut head, mut value) = (0u32, 0u32);
        let mut k = 0u64;
        while k < 4 {
            let i = first + k;
            if i < n {
                let hi = hi_of(unsafe { &*rows.add(i as usize) }, shape);
                if key_head(rows, i, shape) {
                    head = 1;
                    value = hi;
                } else if hi > value {
                    value = hi;
                }
            }
            k += 1;
        }
        (head, value)
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1), dynamic_shared_range = (4096, 4096))]
    pub fn coalesce_tiles<W: Word>(rows: *const W, n: u64, shape: IntervalShape, tile_head: *mut u32, tile_max: *mut u32) {
        let flags = DynamicSharedArray::<u32>::get();
        let values = unsafe { flags.add(256) };
        let tid = thread::threadIdx_x();
        let tiles = n.div_ceil(1024);
        let mut tile = thread::blockIdx_x() as u64;
        while tile < tiles {
            let (head, value) = thread_aggregate(rows, n, tile * 1024 + tid as u64 * 4, shape);
            let (head, value) = segmented_max(head, value, flags, values, tid);
            if tid == 255 {
                unsafe {
                    *tile_head.add(tile as usize) = head;
                    *tile_max.add(tile as usize) = value;
                }
            }
            thread::sync_threads();
            tile += thread::gridDim_x() as u64;
        }
    }

    /// Carry into each tile: the running max at the row before it, by one
    /// block's segmented scan over the tile aggregates, 256 tiles at a time.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1), dynamic_shared_range = (4096, 4096))]
    pub fn coalesce_carry(tile_head: *const u32, tile_max: *const u32, tiles: u64, carry: *mut u32) {
        let flags = DynamicSharedArray::<u32>::get();
        let values = unsafe { flags.add(256) };
        let tid = thread::threadIdx_x();
        let mut running = 0u32;
        let mut base = 0u64;
        while base < tiles {
            let tile = base + tid as u64;
            let (head, value) = if tile < tiles {
                unsafe { (*tile_head.add(tile as usize), *tile_max.add(tile as usize)) }
            } else {
                (0, 0)
            };
            segmented_max(head, value, flags, values, tid);
            if tile < tiles {
                let before = if tid == 0 {
                    running
                } else {
                    let (previous_head, previous) = unsafe { (*flags.add(tid as usize - 1), *values.add(tid as usize - 1)) };
                    if previous_head == 0 && running > previous { running } else { previous }
                };
                unsafe { *carry.add(tile as usize) = before };
            }
            let (chunk_head, chunk) = unsafe { (*flags.add(255), *values.add(255)) };
            running = if chunk_head != 0 || chunk > running { chunk } else { running };
            thread::sync_threads();
            base += 256;
        }
    }

    /// Per row: running max of `hi` within its key (`runmax`); per tile: the
    /// number of coalesced-group starts.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1), dynamic_shared_range = (4096, 4096))]
    pub fn coalesce_flags<W: Word>(
        rows: *const W, n: u64, shape: IntervalShape, carry: *const u32, runmax: *mut u32, tile_starts: *mut u64,
    ) {
        let flags = DynamicSharedArray::<u32>::get();
        let values = unsafe { flags.add(256) };
        let counter = unsafe { flags.add(512) };
        let tid = thread::threadIdx_x();
        let tiles = n.div_ceil(1024);
        let mut tile = thread::blockIdx_x() as u64;
        while tile < tiles {
            if tid == 0 {
                unsafe { *counter = 0 };
            }
            let first = tile * 1024 + tid as u64 * 4;
            let (head, value) = thread_aggregate(rows, n, first, shape);
            segmented_max(head, value, flags, values, tid);
            let tile_carry = unsafe { *carry.add(tile as usize) };
            // Exclusive prefix for this thread: the previous thread's inclusive
            // value, extended by the tile carry while no key head intervened.
            let mut before = if tid == 0 {
                tile_carry
            } else {
                let (previous_head, previous) = unsafe { (*flags.add(tid as usize - 1), *values.add(tid as usize - 1)) };
                if previous_head == 0 && tile_carry > previous { tile_carry } else { previous }
            };
            let mut starts = 0u32;
            let mut k = 0u64;
            while k < 4 {
                let i = first + k;
                if i < n {
                    let row = unsafe { &*rows.add(i as usize) };
                    let (lo, hi) = (lo_of(row, shape), hi_of(row, shape));
                    let running = if key_head(rows, i, shape) {
                        starts += 1;
                        hi
                    } else {
                        if lo > before {
                            starts += 1;
                        }
                        if hi > before { hi } else { before }
                    };
                    unsafe { *runmax.add(i as usize) = running };
                    before = running;
                }
                k += 1;
            }
            thread::sync_threads();
            if starts != 0 {
                unsafe { DeviceAtomicU32::from_ptr(counter) }.fetch_add(starts, Relaxed);
            }
            thread::sync_threads();
            if tid == 0 {
                unsafe { *tile_starts.add(tile as usize) = *counter as u64 };
            }
            thread::sync_threads();
            tile += thread::gridDim_x() as u64;
        }
    }

    #[device]
    fn group_start<W: Word>(rows: *const W, runmax: *const u32, i: u64, shape: IntervalShape) -> bool {
        key_head(rows, i, shape)
            || unsafe { lo_of(&*rows.add(i as usize), shape) > *runmax.add(i as usize - 1) }
    }

    /// Inclusive block sum scan of one u64 per thread (256 threads).
    #[device]
    fn block_inclusive(value: u64, shared: *mut u64, tid: u32) -> u64 {
        unsafe {
            *shared.add(tid as usize) = value;
            thread::sync_threads();
            let mut offset = 1u32;
            while offset < 256 {
                let other = if tid >= offset { *shared.add((tid - offset) as usize) } else { 0 };
                thread::sync_threads();
                *shared.add(tid as usize) += other;
                thread::sync_threads();
                offset *= 2;
            }
            *shared.add(tid as usize)
        }
    }

    /// Group starts write their row; each group's last row writes its `hi`.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1), dynamic_shared_range = (4096, 4096))]
    pub fn coalesce_write<W: Word>(
        rows: *const W, n: u64, shape: IntervalShape, runmax: *const u32, offsets: *const u64,
        output: *mut W, his: *mut u32,
    ) {
        let shared = DynamicSharedArray::<u64>::get();
        let tid = thread::threadIdx_x();
        let tiles = n.div_ceil(1024);
        let mut tile = thread::blockIdx_x() as u64;
        while tile < tiles {
            let first = tile * 1024 + tid as u64 * 4;
            let mut local = 0u64;
            let mut k = 0u64;
            while k < 4 {
                if first + k < n && group_start(rows, runmax, first + k, shape) {
                    local += 1;
                }
                k += 1;
            }
            let inclusive = block_inclusive(local, shared, tid);
            // Groups started before this thread's first row, globally.
            let mut started = unsafe { *offsets.add(tile as usize) } + inclusive - local;
            k = 0;
            while k < 4 {
                let i = first + k;
                if i < n {
                    if group_start(rows, runmax, i, shape) {
                        unsafe { *output.add(started as usize) = *rows.add(i as usize) };
                        started += 1;
                    }
                    if i + 1 == n || group_start(rows, runmax, i + 1, shape) {
                        unsafe { *his.add(started as usize - 1) = *runmax.add(i as usize) };
                    }
                }
                k += 1;
            }
            thread::sync_threads();
            tile += thread::gridDim_x() as u64;
        }
    }

    /// Rebuild each group word as (key, lo of its first row, group max hi).
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn coalesce_finish<W: Word>(output: *mut W, his: *const u32, groups: u64, shape: IntervalShape) {
        let mut g = thread::index_1d().get() as u64;
        let stride = thread::gridDim_x() as u64 * 256;
        while g < groups {
            unsafe {
                let row = *output.add(g as usize);
                let mut word = W::zero();
                if shape.key_bits != 0 {
                    word.insert(shape.key_shift, shape.key_bits, key_of(&row, shape));
                }
                word.insert(shape.lo_shift, shape.bits, lo_of(&row, shape) as u64);
                word.insert(shape.hi_shift, shape.bits, *his.add(g as usize) as u64);
                *output.add(g as usize) = word;
            }
            g += stride;
        }
    }

    /// Pieces of each candidate outside one accepted coalesced run. With a
    /// null `starts` it counts pieces into `counts`; otherwise it writes them
    /// from `starts[i]`.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn difference<W: Word>(
        candidates: *const W, n: u64, accepted: *const W, m: u64, shape: IntervalShape,
        counts: *mut u32, starts: *const u64, output: *mut W,
    ) {
        let mut i = thread::index_1d().get() as u64;
        let stride = thread::gridDim_x() as u64 * 256;
        let write = !starts.is_null();
        while i < n {
            unsafe {
                let row = *candidates.add(i as usize);
                let (key, lo, hi) = (key_of(&row, shape), lo_of(&row, shape), hi_of(&row, shape));
                // First accepted row with (key, lo) >= (key, candidate lo).
                let (mut begin, mut end) = (0u64, m);
                while begin < end {
                    let mid = begin + (end - begin) / 2;
                    let other = &*accepted.add(mid as usize);
                    let other_key = key_of(other, shape);
                    if other_key < key || (other_key == key && lo_of(other, shape) < lo) {
                        begin = mid + 1;
                    } else {
                        end = mid;
                    }
                }
                // The predecessor of a coalesced run may straddle `lo`.
                if begin > 0 {
                    let previous = &*accepted.add(begin as usize - 1);
                    if key_of(previous, shape) == key && hi_of(previous, shape) > lo {
                        begin -= 1;
                    }
                }
                let mut position = if write { *starts.add(i as usize) } else { 0 };
                let mut pieces = 0u32;
                let mut cursor = lo;
                let mut j = begin;
                while j < m {
                    let other = &*accepted.add(j as usize);
                    if key_of(other, shape) != key || lo_of(other, shape) >= hi {
                        break;
                    }
                    let (other_lo, other_hi) = (lo_of(other, shape), hi_of(other, shape));
                    if other_lo > cursor {
                        if write {
                            let mut piece = W::zero();
                            if shape.key_bits != 0 { piece.insert(shape.key_shift, shape.key_bits, key); }
                            piece.insert(shape.lo_shift, shape.bits, cursor as u64);
                            piece.insert(shape.hi_shift, shape.bits, other_lo as u64);
                            *output.add(position as usize) = piece;
                            position += 1;
                        }
                        pieces += 1;
                    }
                    if other_hi > cursor {
                        cursor = other_hi;
                    }
                    j += 1;
                }
                if cursor < hi {
                    if write {
                        let mut piece = W::zero();
                        if shape.key_bits != 0 { piece.insert(shape.key_shift, shape.key_bits, key); }
                        piece.insert(shape.lo_shift, shape.bits, cursor as u64);
                        piece.insert(shape.hi_shift, shape.bits, hi as u64);
                        *output.add(position as usize) = piece;
                    }
                    pieces += 1;
                }
                if !write {
                    *counts.add(i as usize) = pieces;
                }
            }
            i += stride;
        }
    }

    /// Per 1024-item tile sum.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1), dynamic_shared_range = (8, 8))]
    pub fn scan_tiles(counts: *const u32, items: u64, sums: *mut u64) {
        let shared = DynamicSharedArray::<u64>::get();
        let tid = thread::threadIdx_x();
        let tiles = items.div_ceil(1024);
        let mut tile = thread::blockIdx_x() as u64;
        while tile < tiles {
            if tid == 0 {
                unsafe { *shared = 0 };
            }
            thread::sync_threads();
            let mut local = 0u64;
            let mut k = 0u64;
            while k < 4 {
                let i = tile * 1024 + tid as u64 * 4 + k;
                if i < items {
                    local += unsafe { *counts.add(i as usize) } as u64;
                }
                k += 1;
            }
            if local != 0 {
                unsafe { DeviceAtomicU64::from_ptr(shared) }.fetch_add(local, Relaxed);
            }
            thread::sync_threads();
            if tid == 0 {
                unsafe { *sums.add(tile as usize) = *shared };
            }
            thread::sync_threads();
            tile += thread::gridDim_x() as u64;
        }
    }

    /// One block: tile sums become exclusive tile offsets; `total` gets the sum.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1), dynamic_shared_range = (2048, 2048))]
    pub fn scan_top(sums: *mut u64, tiles: u64, total: *mut u64) {
        let shared = DynamicSharedArray::<u64>::get();
        let tid = thread::threadIdx_x();
        let mut carry = 0u64;
        let mut base = 0u64;
        while base < tiles {
            let i = base + tid as u64;
            let value = if i < tiles { unsafe { *sums.add(i as usize) } } else { 0 };
            let inclusive = block_inclusive(value, shared, tid);
            let chunk = unsafe { *shared.add(255) };
            if i < tiles {
                unsafe { *sums.add(i as usize) = carry + inclusive - value };
            }
            carry += chunk;
            thread::sync_threads();
            base += 256;
        }
        if tid == 0 {
            unsafe { *total = carry };
        }
    }

    /// Exclusive offsets of every item: tile offset plus in-tile prefix.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1), dynamic_shared_range = (2048, 2048))]
    pub fn scan_apply(counts: *const u32, items: u64, sums: *const u64, offsets: *mut u64) {
        let shared = DynamicSharedArray::<u64>::get();
        let tid = thread::threadIdx_x();
        let tiles = items.div_ceil(1024);
        let mut tile = thread::blockIdx_x() as u64;
        while tile < tiles {
            let first = tile * 1024 + tid as u64 * 4;
            let mut local = 0u64;
            let mut k = 0u64;
            while k < 4 {
                if first + k < items {
                    local += unsafe { *counts.add((first + k) as usize) } as u64;
                }
                k += 1;
            }
            let inclusive = block_inclusive(local, shared, tid);
            let mut running = unsafe { *sums.add(tile as usize) } + inclusive - local;
            k = 0;
            while k < 4 {
                if first + k < items {
                    unsafe {
                        *offsets.add((first + k) as usize) = running;
                        running += *counts.add((first + k) as usize) as u64;
                    }
                }
                k += 1;
            }
            thread::sync_threads();
            tile += thread::gridDim_x() as u64;
        }
    }
}
