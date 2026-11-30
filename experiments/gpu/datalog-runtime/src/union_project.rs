//! Support-preserving binary composition for a checked set terminal. A raw
//! expansion and a grouped union read the same two immutable snapshots.
//! Each grouped witness is looked up in every run; compact word fragments
//! are shared by its driver edges. Output groups can intern identical source
//! sets by comparing all membership words, or OR fragments in bounded stripes.
use cuda_device::{
    atomic::{AtomicOrdering::Relaxed, DeviceAtomicU32, DeviceAtomicU64},
    thread, warp,
};
use crate::radix_run::device::{decode_key, encode_prefix, interval, run};
use crate::{
    Buffer, CandidateArena, CandidateBatch, Packing, RadixLayout, RadixLayoutView, ScalarTuple, Word,
};

/// The two orientations are independent: physical driver column of the
/// witness, and canonical head column of the driver endpoint.
#[derive(Clone, Copy)]
#[repr(C)]
struct Projection {
    witness: u32,
    group_first: bool,
    group_signed: bool,
    member_signed: bool,
    low_width: u32,
    output_mask: u64,
    sign_bias: u64,
}
// SAFETY: plain fixed-width scalars, no references or ownership.
unsafe impl cuda_core::DeviceCopy for Projection {}

#[inline(always)]
fn up_pack(p: Projection, group: u32, member: u32) -> u64 {
    let (hi, lo) = if p.group_first { (group, member) } else { (member, group) };
    (((u64::from(hi) << p.low_width) | (u64::from(lo) & ((1u64 << p.low_width) - 1))) & p.output_mask) ^ p.sign_bias
}

// Zigzag is a bijection, not a hash. It keeps small signed coordinates dense.
#[inline(always)]
fn up_id(x: i64, signed: bool) -> u32 {
    if signed { ((x as u32) << 1) ^ ((x as i32 >> 31) as u32) } else { x as u32 }
}
#[inline(always)]
fn up_value(x: u32, signed: bool) -> u32 {
    if signed { (x >> 1) ^ 0u32.wrapping_sub(x & 1) } else { x }
}

const MASK: u32 = u32::MAX;
const FRAGMENT_WARPS: usize = 16;

#[inline(always)]
fn up_thread() -> (usize, usize) {
    (
        (thread::blockIdx_x() * 256 + thread::threadIdx_x()) as usize,
        (thread::gridDim_x() * 256) as usize,
    )
}

#[inline(always)]
unsafe fn up_warp_max(v: u32, dst: *mut u32) {
    let mut value = v;
    let mut step = 16;
    while step != 0 {
        value = value.max(warp::shuffle_xor_u64(value as u64, step) as u32);
        step /= 2;
    }
    if warp::lane_id() == 0 {
        unsafe { DeviceAtomicU32::from_ptr(dst) }.fetch_max(value, Relaxed);
    }
}

/// One reservation for all active lanes. All lanes of the warp participate.
#[inline(always)]
unsafe fn up_reserve(active: bool, total: *mut u32) -> u32 {
    let mask = warp::ballot_sync(MASK, active);
    let mut first = 0;
    if warp::lane_id() == 0 && mask != 0 {
        first = unsafe { DeviceAtomicU32::from_ptr(total) }.fetch_add(mask.count_ones(), Relaxed);
    }
    warp::shuffle_u64_sync(MASK, first as u64, 0) as u32 + (mask & warp::lanemask_lt()).count_ones()
}

/// Inclusive warp prefix and total, for enumerating the children of 32 words.
#[inline(always)]
fn up_prefix32(value: u32) -> (u32, u32) {
    let lane = warp::lane_id();
    let mut sum = value;
    let mut step = 1;
    while step < 32 {
        let prior = warp::shuffle_u64_sync(MASK, sum as u64, lane.wrapping_sub(step) & 31) as u32;
        if lane >= step { sum += prior; }
        step *= 2;
    }
    (sum - value, warp::shuffle_u64_sync(MASK, sum as u64, 31) as u32)
}

/// Consume compact `(destination group, zero-based source)` pairs. All four
/// representative workers share a source but own disjoint fragment windows.
#[inline(always)]
unsafe fn up_take_jobs(
    jobs: *const u64, count: *const u32, offset: *const u64, length: *const u32,
    frag: *const u64, words: usize, bits: *mut u32, warps_per_ref: usize,
) {
    unsafe {
        let warps_per_block = thread::blockDim_x() as usize / 32;
        let warp = thread::blockIdx_x() as usize * warps_per_block + thread::threadIdx_x() as usize / 32;
        let stride = thread::gridDim_x() as usize * warps_per_block;
        let end = *count as usize * warps_per_ref;
        let mut worker = warp;
        while worker < end {
            let job = *jobs.add(worker / warps_per_ref);
            let source = job as u32 as usize;
            let list = frag.add(*offset.add(source) as usize);
            let n = *length.add(source) as usize;
            let dst = bits.add((job >> 32) as usize * words);
            let mut j = warp::lane_id() as usize + (worker % warps_per_ref) * 32;
            while j < n {
                let v = *list.add(j);
                DeviceAtomicU32::from_ptr(dst.add((v >> 32) as usize)).fetch_or(v as u32, Relaxed);
                j += warps_per_ref * 32;
            }
            worker += stride;
        }
    }
}


// An invocation has one scratch lease. Regions are placed only by the ordered
// one-lane decision nodes, after the producing kernel finished. Rejected plans
// cannot write candidates. Offsets are in u64 lanes even for u32 regions.
const REGION_BYTES: usize = 256 << 20;
const SCRATCH_BYTES: usize = 512 << 20;
const RAW: u32 = 0;
const BUILD: u32 = 1;
const INTERN: u32 = 2;
const REP: u32 = 3;
const DENSE: u32 = 4;
const STRIPE: u32 = 5;
const EMPTY: u32 = 6;
const EDGES: usize = 0;
const FMAP: usize = 1;
const GMAP: usize = 2;
const SOURCES: usize = 3;
const SPANS: usize = 4;
const OFF: usize = 5;
const FRAG: usize = 6;
const LENGTH: usize = 7;
const WMAP: usize = 8;
const GDECODE: usize = 9;
const WDECODE: usize = 10;
const BITS: usize = 11;
const MEMBERS: usize = 12;
const TABLE: usize = 13;
const OWNER: usize = 14;
const RANK: usize = 15;
const CATALOG: usize = 16;
const JOBS: usize = 17;
const TILES: usize = 18;
const COUNTS: usize = 19;
const BASES: usize = 20;
const OUT_OFF: usize = 21;
const CHILD: usize = 22;
const HEADS: usize = 23;
const DIR: usize = 24;

#[repr(C)]
#[derive(Clone, Copy)]
struct Control {
    route: u32,
    driver: usize,
    very_hot: bool,
    maxima: [u32; 2],
    sources: u32,
    peak: u32,
    shape: [u32; 2],
    reps: u32,
    jobs: u32,
    sample: u64,
    limits: u64,
    children: u64,
    totals: [u64; 2],
    used: usize,
    checkpoint: usize,
    offsets: [usize; DIR + 1],
    table_slots: usize,
    after_rep_regions: usize,
    compact: bool,
    stripe_words: usize,
    stripe_blocks: usize,
    dir_width: usize,
    dir_low: u32,
}
unsafe impl cuda_core::DeviceCopy for Control {}
#[derive(Clone, Copy)]
#[repr(C)]
struct Work { ctl: *mut Control, slab: *mut u64, lanes: usize, blocks: usize }
unsafe impl cuda_core::DeviceCopy for Work {}

#[inline(always)]
unsafe fn region<T>(w: Work, slot: usize) -> *mut T {
    unsafe { w.slab.add((*w.ctl).offsets[slot]).cast() }
}

// Independent per-region AND aggregate ceilings. Check by division before
// multiplying, then use the available tail, not the original slab size.
#[inline(always)]
unsafe fn reserve(w: Work, slot: usize, items: usize, bytes: usize) -> bool {
    unsafe {
        if items > REGION_BYTES / bytes { return false; }
        let lanes = (items * bytes).div_ceil(8);
        let s = &mut *w.ctl;
        if lanes > w.lanes - s.used { return false; }
        s.offsets[slot] = s.used;
        s.used += lanes;
        true
    }
}
#[inline(always)]
unsafe fn clear(w: Work, slot: usize, n: usize) {
    unsafe {
        let ptr = region::<u32>(w, slot);
        let (mut i, step) = up_thread();
        while i < n { *ptr.add(i) = 0; i += step; }
    }
}

// At least one row-wide tile when possible. If even that doesn't fit,
// stripe across member words too. Concurrent blocks own disjoint tiles.
#[inline(always)]
unsafe fn bitmap_plan(w: Work) {
    unsafe {
        let s = w.ctl;
        let g = (*s).shape[0] as usize;
        let words = (*s).shape[1] as usize;
        (*s).used = (*s).checkpoint;
        (*s).jobs = 0;
        (*s).compact = false;
        if reserve(w, BITS, g * words, 4) {
            (*s).compact = (*s).very_hot && reserve(w, JOBS, (*s).driver, 8);
            (*s).route = DENSE;
            return;
        }
        if reserve(w, HEADS, g, 4) {
            let after_heads = (*s).used;
            // Optional packed references must not evict a wave of stripe
            // workers. Without this space use exact in-place edge links.
            if reserve(w, JOBS, (*s).driver, 4) && reserve(w, BASES, g, 8)
                && (w.lanes - (*s).used) * 2 >= g.min(w.blocks) * words {
                (*s).compact = true;
            } else { (*s).used = after_heads; }
            let available = (REGION_BYTES / 4).min((w.lanes - (*s).used) * 2);
            let width = available.min(words);
            if width != 0 {
                let blocks = (available / width).min(g).min(w.blocks);
                if reserve(w, BITS, blocks * width, 4) {
                    (*s).stripe_words = width;
                    (*s).stripe_blocks = blocks;
                    (*s).route = STRIPE;
                    return;
                }
            }
        }
        (*s).route = RAW;
    }
}

#[inline(always)]
unsafe fn stripe_source(w: Work, f: usize, first: usize, width: usize, bits: *mut u32, lane: usize, stride: usize) {
    unsafe {
        let off = *region::<u64>(w, OFF).add(f) as usize;
        let len = *region::<u32>(w, LENGTH).add(f) as usize;
        let mut k = lane;
        while k < len {
            let v = *region::<u64>(w, FRAG).add(off + k);
            let word = (v >> 32) as usize;
            if word >= first && word - first < width {
                DeviceAtomicU32::from_ptr(bits.add(word - first)).fetch_or(v as u32, Relaxed);
            }
            k += stride;
        }
    }
}

#[inline(always)]
unsafe fn stripe_publish(w: Work, p: Projection, cursor: *mut u64, out: *mut u64, cap: u64) {
    unsafe {
        let s = w.ctl;
        let block = thread::blockIdx_x() as usize;
        let blocks = (*s).stripe_blocks.min(thread::gridDim_x() as usize);
        if block >= blocks { return; }
        let tile = (*s).stripe_words;
        let words = (*s).shape[1] as usize;
        let bits = region::<u32>(w, BITS).add(block * tile);
        let t = thread::threadIdx_x() as usize;
        let mut g = block;
        while g < (*s).shape[0] as usize {
            let head = up_value(*region::<u32>(w, GDECODE).add(g), p.group_signed);
            let mut first = 0;
            while first < words {
                let width = tile.min(words - first);
                let mut j = t;
                while j < width { *bits.add(j) = 0; j += 256; }
                thread::sync_threads();
                if (*s).compact {
                    let range = *region::<u64>(w, BASES).add(g);
                    let refs = region::<u32>(w, JOBS).add(range as u32 as usize);
                    let mut i = t / 32;
                    while i < (range >> 32) as usize {
                        stripe_source(w, *refs.add(i) as usize, first, width, bits, t % 32, 32);
                        i += 8;
                    }
                } else {
                    let mut edge = *region::<u32>(w, HEADS).add(g);
                    while edge != 0 {
                        let item = *region::<u64>(w, EDGES).add((edge - 1) as usize);
                        stripe_source(w, (item as u32 - 1) as usize, first, width, bits, t, 256);
                        edge = (item >> 32) as u32;
                    }
                }
                thread::sync_threads();
                let mut j = t;
                while j - (warp::lane_id() as usize) < width {
                    let mut v = if j < width { *bits.add(j) } else { 0 };
                    let (prefix, rows) = up_prefix32(v.count_ones());
                    let start = if warp::lane_id() == 0 && rows != 0 {
                        DeviceAtomicU64::from_ptr(cursor).fetch_add(u64::from(rows), Relaxed)
                    } else { 0 };
                    let mut dst = warp::shuffle_u64_sync(MASK, start, 0) + u64::from(prefix);
                    if v != 0 && dst < cap {
                        let page = *region::<u32>(w, WDECODE).add(first + j) << 5;
                        while v != 0 && dst < cap {
                            *out.add(dst as usize) = up_pack(p, head, up_value(page | v.trailing_zeros(), p.member_signed));
                            dst += 1;
                            v &= v - 1;
                        }
                    }
                    j += 256;
                }
                thread::sync_threads();
                first += width;
            }
            g += blocks;
        }
    }
}

mod workers {
    use super::*;

    /// A bound, not a selectivity estimate. Any run-local equal-prefix
    /// interval of length > 2*pitch contains two consecutive sample anchors.
    /// Measure such intervals exactly; shorter intervals need no lookup.
    #[inline(always)]
    pub fn worker_fanout_bound<W: Copy + Word>(v: RadixLayoutView<W, u64>, pitch: usize, peak: *mut u32) {
        unsafe {
            let (id, stride) = up_thread();
            let mut bound = 0;
            let mut r = 0;
            while r < v.keys.run_count {
                let desc = run(v.keys, r);
                let n = desc.keys_len as usize;
                let mut i = id * pitch;
                while i + pitch < n {
                    let f = decode_key(v, r, i as u64, 0);
                    if f == decode_key(v, r, (i + pitch) as u64, 0) {
                        let (low, high, _) = encode_prefix(v, [f].as_ptr(), 1);
                        let (a, b) = interval(desc, low, high);
                        bound = bound.max((b - a) as u32);
                    }
                    i += stride * pitch;
                }
                r += 1;
            }
            up_warp_max(bound, peak);
        }
    }

    /// Bound the dense lookup directory by the actual first-column code range.
    #[inline(always)]
    pub fn up_limits<W: Copy + Word>(v: RadixLayoutView<W, u64>, limits: *mut u64) {
        unsafe {
            if up_thread().0 == 0 {
                let (mut low, mut high) = (u32::MAX, 0u32);
                let mut r = 0;
                while r < v.keys.run_count {
                    let len = run(v.keys, r).keys_len;
                    if len != 0 {
                        let bias = (*v.fields).signed << 31;
                        low = low.min((decode_key(v, r, 0u64, 0) as u32) ^ bias);
                        high = high.max((decode_key(v, r, len - 1, 0) as u32) ^ bias);
                    }
                    r += 1;
                }
                *limits = (u64::from(high) << 32) | u64::from(low);
            }
        }
    }

    /// Record sorted run boundaries by raw source symbol, twice per distinct
    /// prefix and not per candidate. Each half-word has exactly one writer.
    #[inline(always)]
    pub fn up_directory<W: Copy + Word>(
        v: RadixLayoutView<W, u64>,
        low: u32,
        width: usize,
        dir: *mut u32,
    ) {
        unsafe {
            let (id, stride) = up_thread();
            let mut r = 0;
            while r < v.keys.run_count {
                let n = run(v.keys, r).keys_len as usize;
                let base = dir.add(2 * r as usize * width);
                let mut i = id;
                while i < n {
                    let f = decode_key(v, r, i as u64, 0) as u32;
                    let span = base.add(2 * f.wrapping_sub(low) as usize);
                    if i == 0 || decode_key(v, r, (i - 1) as u64, 0) as u32 != f {
                        *span = i as u32;
                    }
                    if i + 1 == n || decode_key(v, r, (i + 1) as u64, 0) as u32 != f {
                        *span.add(1) = (i + 1) as u32;
                    }
                    i += stride;
                }
                r += 1;
            }
        }
    }

    /// Give each high-fanout edge a warp, including when the delta has too
    /// few rows for one thread per edge to fill the device.
    #[inline(always)]
    pub fn worker_scatter<WD: Copy + Word, WR: Copy + Word>(
        delta: RadixLayoutView<WD, u64>,
        rhs: RadixLayoutView<WR, u64>,
        p: Projection,
        count: *mut u64,
        out: *mut u64,
        capacity: u64,
    ) {
        unsafe {
            let (id, stride) = up_thread();
            let lane = warp::lane_id();
            let mut dr = 0;
            while dr < delta.keys.run_count {
                let n = run(delta.keys, dr).keys_len as usize;
                let mut i = id / 32;
                while i < n {
                    let f = [decode_key(delta, dr, i as u64, p.witness)];
                    let g = decode_key(delta, dr, i as u64, 1 - p.witness) as u32;
                    let (lo, hi, ok) = encode_prefix(rhs, f.as_ptr(), 1);
                    let mut r = 0;
                    while ok && r < rhs.keys.run_count {
                        let (a, b) = interval(run(rhs.keys, r), lo, hi);
                        let len = b - a;
                        if len != 0 {
                            let mut dst = 0;
                            if lane == 0 {
                                dst = DeviceAtomicU64::from_ptr(count).fetch_add(len, Relaxed);
                            }
                            let base = warp::shuffle_u64_sync(MASK, dst, 0);
                            let mut j = u64::from(lane);
                            while j < len && base + j < capacity {
                                let c = decode_key(rhs, r, a + j, 1) as u32;
                                *out.add((base + j) as usize) = up_pack(p, g, c);
                                j += 32;
                            }
                        }
                        r += 1;
                    }
                    i += stride / 32;
                }
                dr += 1;
            }
        }
    }

    /// Direct bag expansion, also used for a count-only systematic sample.
    /// Lanes probe adjacent roots independently, share one reservation, and
    /// cooperate on the long child spans so their writes remain coalesced.
    #[inline(always)]
    pub fn worker_direct<WD: Copy + Word, WR: Copy + Word>(
        delta: RadixLayoutView<WD, u64>,
        rhs: RadixLayoutView<WR, u64>,
        p: Projection,
        n: usize,
        draws: usize,
        count: *mut u64,
        out: *mut u64,
        capacity: u64,
        dir: *const u64,
        low: u32,
        width: usize,
    ) {
        unsafe {
            let (id, stride) = up_thread();
            let lane = warp::lane_id();
            let mut window = id - lane as usize;
            while window < draws {
                let i = window + lane as usize;
                let mut fits = false;
                let mut g = 0u32;
                let mut prefix = [0i64];
                if i < draws {
                    let mut pos = if draws == n {
                        i
                    } else {
                        (i * n + n / 2) / draws
                    };
                    let mut r = 0;
                    while pos >= run(delta.keys, r).keys_len as usize {
                        pos -= run(delta.keys, r).keys_len as usize;
                        r += 1;
                    }
                    prefix[0] = decode_key(delta, r, pos as u64, p.witness);
                    g = decode_key(delta, r, pos as u64, 1 - p.witness) as u32;
                    fits = true;
                }
                let (lo, hi, enc) = encode_prefix(rhs, prefix.as_ptr(), 1);
                let mut r = 0;
                while r < rhs.keys.run_count {
                    let (a, b) = if !dir.is_null() {
                        let index = (prefix[0] as u32).wrapping_sub(low) as usize;
                        let span = if fits && index < width {
                            *dir.add(r as usize * width + index)
                        } else {
                            0
                        };
                        (u64::from(span as u32), span >> 32)
                    } else if fits && enc {
                        interval(run(rhs.keys, r), lo, hi)
                    } else {
                        (0, 0)
                    };
                    if warp::ballot_sync(MASK, a != b) == 0 {
                        r += 1;
                        continue;
                    }
                    let len = b - a;
                    let mut sum = len;
                    let mut step = 1;
                    while step < 32 {
                        let prev = warp::shuffle_u64_sync(MASK, sum, lane.wrapping_sub(step) & 31);
                        if lane >= step {
                            sum += prev;
                        }
                        step *= 2;
                    }
                    let total = warp::shuffle_u64_sync(MASK, sum, 31);
                    let mut start = 0;
                    if lane == 0 && total != 0 {
                        start = DeviceAtomicU64::from_ptr(count).fetch_add(total, Relaxed);
                    }
                    let base = warp::shuffle_u64_sync(MASK, start, 0) + sum - len;
                    if capacity != 0 {
                        if len <= 8 {
                            let mut j = 0;
                            while j < len && base + j < capacity {
                                let c = decode_key(rhs, r, a + j, 1) as u32;
                                *out.add((base + j) as usize) = up_pack(p, g, c);
                                j += 1;
                            }
                        }
                        let mut todo = warp::ballot_sync(MASK, len > 8 && base < capacity);
                        while todo != 0 {
                            let owner = todo.trailing_zeros();
                            let first = warp::shuffle_u64_sync(MASK, a, owner);
                            let begin = warp::shuffle_u64_sync(MASK, base, owner);
                            let end =
                                warp::shuffle_u64_sync(MASK, len, owner).min(capacity - begin);
                            let head = warp::shuffle_u64_sync(MASK, u64::from(g), owner);
                            let mut j = u64::from(lane);
                            while j < end {
                                let c = decode_key(rhs, r, first + j, 1) as u32;
                                *out.add((begin + j) as usize) = up_pack(p, head as u32, c);
                                j += 32;
                            }
                            todo &= todo - 1;
                        }
                    }
                    r += 1;
                }
                window += stride;
            }
        }
    }

    /// Concatenate delta runs without assuming one run or a physical u64 key.
    #[inline(always)]
    pub fn up_delta<W: Copy + Word>(
        v: RadixLayoutView<W, u64>,
        p: Projection,
        edge: *mut u64,
        maxima: *mut u32,
        pilot: *const u64,
        threshold: u64,
    ) {
        unsafe {
            if !pilot.is_null() && *pilot < threshold { return; }
            let (id, stride) = up_thread();
            let (mut first, mut mg, mut mf) = (0usize, 0u32, 0u32);
            let mut r = 0;
            while r < v.keys.run_count {
                let len = run(v.keys, r).keys_len as usize;
                let mut i = id;
                while i < len {
                    let f = up_id(decode_key(v, r, i as u64, p.witness), (*v.fields.add(p.witness as usize)).signed != 0);
                    let g = up_id(decode_key(v, r, i as u64, 1 - p.witness), p.group_signed);
                    *edge.add(first + i) = (g as u64) << 32 | f as u64;
                    mg = mg.max(g);
                    mf = mf.max(f);
                    i += stride;
                }
                first += len;
                r += 1;
            }
            up_warp_max(mf, maxima);
            up_warp_max(mg, maxima.add(1));
        }
    }

    /// Compact the distinct witness symbols that need a lookup.
    #[inline(always)]
    pub fn up_sources(edge: *const u64, n: usize, map: *mut u32, list: *mut u32, count: *mut u32) {
        unsafe {
            let (id, stride) = up_thread();
            let lane = warp::lane_id() as usize;
            let mut w = id - lane;
            while w < n {
                let i = w + lane;
                let mut fresh = false;
                let mut f = 0;
                if i < n {
                    f = *edge.add(i) as u32;
                    fresh =
                        DeviceAtomicU32::from_ptr(map.add(f as usize)).fetch_or(1, Relaxed) == 0;
                }
                let pos = up_reserve(fresh, count);
                if fresh {
                    *list.add(pos as usize) = f;
                }
                w += stride;
            }
        }
    }

    /// Locate every queried prefix in every run, reserving child storage per witness.
    #[inline(always)]
    pub fn worker_ranges<W: Copy + Word>(
        v: RadixLayoutView<W, u64>,
        sources: *const u32,
        n: usize,
        actual: *const u32,
        map: *mut u32,
        spans: *mut u64,
        offset: *mut u64,
        total: *mut u64,
        maxword: *mut u32,
    ) {
        unsafe {
            let n = if actual.is_null() { n } else { (*actual as usize).min(n) };
            let (mut i, stride) = up_thread();
            let mut peak = 0;
            while i < n {
                let f = *sources.add(i);
                let signed = (*v.fields).signed != 0;
                let prefix = [if signed { i64::from(up_value(f, true) as i32) } else { i64::from(f) }];
                let (lo, hi, ok) = encode_prefix(v, prefix.as_ptr(), 1);
                let mut sum = 0;
                let mut r = 0;
                while r < v.keys.run_count {
                    let (a, b) = if ok {
                        interval(run(v.keys, r), lo, hi)
                    } else {
                        (0, 0)
                    };
                    let p = spans.add(2 * (i * v.keys.run_count as usize + r as usize));
                    *p = a;
                    *p.add(1) = b;
                    if b > a {
                        let signed = (*v.fields.add(1)).signed != 0;
                        let last = up_id(decode_key(v, r, b - 1, 1), signed);
                        // Zigzag's maximum over a sorted interval is at an endpoint.
                        let high = if signed { last.max(up_id(decode_key(v, r, a, 1), true)) } else { last };
                        peak = peak.max(high >> 5);
                        sum += b - a;
                    }
                    r += 1;
                }
                *map.add(f as usize) = if sum == 0 { 0 } else { i as u32 + 1 };
                *offset.add(i) = DeviceAtomicU64::from_ptr(total).fetch_add(sum, Relaxed);
                i += stride;
            }
            up_warp_max(peak, maxword);
        }
    }

    /// Rewrite source IDs and mark the head groups with a nonempty range.
    #[inline(always)]
    pub fn up_live_edges(edge: *mut u64, n: usize, fmap: *const u32, gmap: *mut u32) {
        unsafe {
            let (mut i, stride) = up_thread();
            while i < n {
                let e = *edge.add(i);
                let f = *fmap.add(e as u32 as usize);
                let g = (e >> 32) as u32;
                *edge.add(i) = (u64::from(g) << 32) | u64::from(f);
                if f != 0 {
                    DeviceAtomicU32::from_ptr(gmap.add(g as usize)).store(1, Relaxed);
                }
                i += stride;
            }
        }
    }

    /// Encode windows of sorted children into sparse `(word, bits)` fragments.
    #[inline(always)]
    pub fn worker_fragments<W: Copy + Word>(
        v: RadixLayoutView<W, u64>,
        spans: *const u64,
        n: usize,
        offset: *const u64,
        length: *mut u32,
        frag: *mut u64,
        wmap: *mut u32,
    ) {
        unsafe {
            // Assign (span, window cohort) jobs by warp; valid for either
            // the standalone 128-thread kernel or the fused 256-thread grid.
            let warps = thread::blockDim_x() as usize / 32;
            let mut job = thread::blockIdx_x() as usize * warps + thread::threadIdx_x() as usize / 32;
            let lane = warp::lane_id();
            while job / FRAGMENT_WARPS < n {
                let span = job / FRAGMENT_WARPS;
                let parent = span / v.keys.run_count as usize;
                let r = (span % v.keys.run_count as usize) as u32;
                let mut a = *spans.add(span * 2) + ((job % FRAGMENT_WARPS) * 32) as u64;
                let b = *spans.add(span * 2 + 1);
                while a < b {
                    let valid = a + u64::from(lane) < b;
                    let c = if valid {
                        up_id(decode_key(v, r, a + u64::from(lane), 1), (*v.fields.add(1)).signed != 0)
                    } else {
                        0
                    };
                    let word = c >> 5;
                    let mut mask = 1u32 << (c & 31);
                    // Segmented inclusive OR; only the last lane of a raw word
                    // in this window appends. Other windows/runs need not be
                    // stitched: their masks are combined in the final union.
                    let mut step = 1;
                    while step < 32 {
                        let from = lane.wrapping_sub(step) & 31;
                        let prev = warp::shuffle_u64_sync(
                            MASK,
                            (u64::from(word) << 32) | u64::from(mask),
                            from,
                        );
                        if lane >= step && prev >> 32 == u64::from(word) {
                            mask |= prev as u32;
                        }
                        step *= 2;
                    }
                    let next = warp::shuffle_u64_sync(MASK, word as u64, (lane + 1) & 31) as u32;
                    let end = valid && (lane == 31 || a + u64::from(lane) + 1 == b || next != word);
                    let at = up_reserve(end, length.add(parent));
                    if end {
                        *frag.add((*offset.add(parent) + u64::from(at)) as usize) =
                            (u64::from(word) << 32) | u64::from(mask);
                        DeviceAtomicU32::from_ptr(wmap.add(word as usize)).store(1, Relaxed);
                    }
                    a += (32 * FRAGMENT_WARPS) as u64;
                }
                job += thread::gridDim_x() as usize * warps;
            }
        }
    }

    /// Mark → dense positive ID. Zero remains the absent sentinel in `map`.
    #[inline(always)]
    pub fn up_rank(map: *mut u32, n: usize, decode: *mut u32, count: *mut u32) {
        unsafe {
            let (id, stride) = up_thread();
            let lane = warp::lane_id() as usize;
            let mut w = id - lane;
            while w < n {
                let i = w + lane;
                let active = i < n && *map.add(i) != 0;
                let pos = up_reserve(active, count);
                if active {
                    *map.add(i) = pos + 1;
                    *decode.add(pos as usize) = i as u32;
                }
                w += stride;
            }
        }
    }

    /// Replace raw word numbers with the compact per-invocation word IDs.
    #[inline(always)]
    pub fn up_remap_fragments(
        offset: *const u64,
        length: *const u32,
        n: usize,
        frag: *mut u64,
        wmap: *const u32,
    ) {
        unsafe {
            let (id, stride) = up_thread();
            let mut f = id / 32;
            while f < n {
                let p = frag.add(*offset.add(f) as usize);
                let mut j = warp::lane_id();
                let end = *length.add(f);
                while j < end {
                    let v = *p.add(j as usize);
                    *p.add(j as usize) =
                        (u64::from(*wmap.add((v >> 32) as usize) - 1) << 32) | u64::from(v as u32);
                    j += 32;
                }
                f += stride / 32;
            }
        }
    }

    /// One lane per edge, one ballot reservation for the live stripe references.
    #[inline(always)]
    pub fn worker_edge_jobs(edge: *const u64, n: usize, gmap: *const u32, first: usize,
                        groups: usize, jobs: *mut u64, count: *mut u32) {
        unsafe {
            let mut i = thread::blockIdx_x() as usize * thread::blockDim_x() as usize + thread::threadIdx_x() as usize;
            while i - (warp::lane_id() as usize) < n {
                let e = if i < n { *edge.add(i) } else { 0 };
                let source = e as u32;
                let g = if source != 0 { (*gmap.add((e >> 32) as usize) - 1) as usize } else { 0 };
                let live = source != 0 && g >= first && g - first < groups;
                let pos = up_reserve(live, count);
                if live {
                    *jobs.add(pos as usize) = (((g - first) as u64) << 32) | u64::from(source - 1);
                }
                i += thread::gridDim_x() as usize * thread::blockDim_x() as usize;
            }
        }
    }

    /// One lane per membership word: enumerate its set bits into a single
    /// warp-sized reservation, preserving representative (not catalog) IDs.
    #[inline(always)]
    pub fn worker_rep_jobs(members: *const u32, catalog: *const u32, reps: usize, width: usize,
                       jobs: *mut u64, count: *mut u32) {
        unsafe {
            let mut i = thread::blockIdx_x() as usize * thread::blockDim_x() as usize + thread::threadIdx_x() as usize;
            let step = thread::gridDim_x() as usize * thread::blockDim_x() as usize;
            while i - (warp::lane_id() as usize) < reps * width {
                let rep = i / width;
                let col = i % width;
                let mut v = if rep < reps { *members.add(*catalog.add(rep) as usize * width + col) } else { 0 };
                let (prefix, total) = up_prefix32(v.count_ones());
                if total == 0 { i += step; continue; }
                let base = if warp::lane_id() == 0 {
                    DeviceAtomicU32::from_ptr(count).fetch_add(total, Relaxed)
                } else { 0 };
                let mut at = warp::shuffle_u64_sync(MASK, u64::from(base), 0) as usize + prefix as usize;
                while v != 0 {
                    let source = col * 32 + v.trailing_zeros() as usize;
                    *jobs.add(at) = ((rep as u64) << 32) | source as u64;
                    at += 1;
                    v &= v - 1;
                }
                i += step;
            }
        }
    }

    #[inline(always)]
    pub fn worker_take_edge_jobs(jobs: *const u64, count: *const u32, offset: *const u64,
                             length: *const u32, frag: *const u64, words: usize, bits: *mut u32) {
        unsafe { up_take_jobs(jobs, count, offset, length, frag, words, bits, 1) }
    }

    #[inline(always)]
    pub fn worker_take_rep_jobs(jobs: *const u64, count: *const u32, offset: *const u64,
                            length: *const u32, frag: *const u64, words: usize, bits: *mut u32) {
        unsafe { up_take_jobs(jobs, count, offset, length, frag, words, bits, 4) }
    }

    /// Atomic bitwise union of source fragments into one stripe of groups.
    #[inline(always)]
    pub fn worker_union(
        edge: *const u64,
        n: usize,
        gmap: *const u32,
        offset: *const u64,
        length: *const u32,
        frag: *const u64,
        first: usize,
        groups: usize,
        words: usize,
        bits: *mut u32,
        shape: *const u32,
    ) {
        unsafe {
            // Speculative whole matrix: both consumers reject the same shape
            // before touching the matrix or cursor. Ordinary stripes use null.
            let (groups, words) = if shape.is_null() { (groups, words) } else {
                let (g, w) = (*shape as usize, *shape.add(1) as usize);
                if g * w > groups * words { return; }
                (g, w)
            };
            let (id, stride) = up_thread();
            let mut i = id / 32;
            while i < n {
                let e = *edge.add(i);
                let source = e as u32;
                if source != 0 {
                    let g = (*gmap.add((e >> 32) as usize) - 1) as usize;
                    if g >= first && g - first < groups {
                        let f = (source - 1) as usize;
                        let p = frag.add(*offset.add(f) as usize);
                        let end = *length.add(f);
                        let dst = bits.add((g - first) * words);
                        let mut j = warp::lane_id();
                        while j < end {
                            let v = *p.add(j as usize);
                            DeviceAtomicU32::from_ptr(dst.add((v >> 32) as usize))
                                .fetch_or(v as u32, Relaxed);
                            j += 32;
                        }
                    }
                }
                i += stride / 32;
            }
        }
    }

    // A row is the exact set of live source IDs of one compact head group.
    #[inline(always)]
    pub fn worker_members(edge: *const u64, n: usize, gmap: *const u32, width: usize, members: *mut u32) {
        unsafe {
            let (mut i, step) = up_thread();
            while i < n {
                let e = *edge.add(i);
                if e as u32 != 0 {
                    let f = (e as u32 - 1) as usize;
                    let g = (*gmap.add((e >> 32) as usize) - 1) as usize;
                    DeviceAtomicU32::from_ptr(members.add(g * width + f / 32)).fetch_or(1 << (f % 32), Relaxed);
                }
                i += step;
            }
        }
    }

    /// Hashes choose a probe sequence only. Every reuse compares all membership
    /// words; only the thread that wins a vacant slot allocates a union ID.
    #[inline(always)]
    pub fn up_intern(members: *const u32, groups: usize, width: usize, table: *mut u32, mask: usize,
                     owner: *mut u32, rank: *mut u32, catalog: *mut u32, count: *mut u32) {
        unsafe {
            let (id, stride) = up_thread();
            let lane = warp::lane_id();
            let mut g = id / 32;
            while g < groups {
                let row = members.add(g * width);
                let mut h = 0x811c9dc5u32;
                let mut k = lane as usize;
                while k < width {
                    h = (h ^ *row.add(k)).wrapping_mul(0x01000193);
                    k += 32;
                }
                // Mix lane index before reducing so permuting words across lanes
                // does not produce identical probe sequences.
                h = h.wrapping_mul(0x85ebca6b).rotate_left(lane);
                let mut step = 16;
                while step != 0 {
                    h ^= warp::shuffle_xor_u64(h as u64, step) as u32;
                    step /= 2;
                }
                let mut slot = h as usize & mask;
                loop {
                    let mut other = 0;
                    if lane == 0 {
                        let cell = DeviceAtomicU32::from_ptr(table.add(slot));
                        other = cell.load(Relaxed);
                        if other == 0 {
                            if let Err(old) = cell.compare_exchange(0, g as u32 + 1, Relaxed, Relaxed) {
                                other = old;
                            }
                        }
                    }
                    other = warp::shuffle_u64_sync(MASK, other as u64, 0) as u32;
                    if other == 0 {
                        if lane == 0 {
                            let r = DeviceAtomicU32::from_ptr(count).fetch_add(1, Relaxed);
                            *rank.add(g) = r;
                            *catalog.add(r as usize) = g as u32;
                            *owner.add(g) = g as u32;
                        }
                        break;
                    }
                    let rep = (other - 1) as usize;
                    let proposed = members.add(rep * width);
                    let mut equal = true;
                    let mut k = lane as usize;
                    while k < width && equal {
                        equal = *row.add(k) == *proposed.add(k);
                        k += 32;
                    }
                    if warp::ballot_sync(MASK, !equal) == 0 {
                        if lane == 0 { *owner.add(g) = rep as u32; }
                        break;
                    }
                    slot = (slot + 1) & mask;
                }
                g += stride / 32;
            }
        }
    }

    /// Each warp handles 32 possible sources of one representative group.
    #[inline(always)]
    pub fn worker_union_reps(members: *const u32, catalog: *const u32, reps: usize, width: usize,
                         offset: *const u64, length: *const u32, frag: *const u64, words: usize, bits: *mut u32) {
        unsafe {
            let (id, stride) = up_thread();
            let mut task = id / 32;
            while task < reps * width {
                let r = task / width;
                let k = task % width;
                let g = *catalog.add(r) as usize;
                let mut present = *members.add(g * width + k);
                while present != 0 {
                    let f = k * 32 + present.trailing_zeros() as usize;
                    let list = frag.add(*offset.add(f) as usize);
                    let end = *length.add(f);
                    let mut j = warp::lane_id();
                    while j < end {
                        let v = *list.add(j as usize);
                        DeviceAtomicU32::from_ptr(bits.add(r * words + (v >> 32) as usize)).fetch_or(v as u32, Relaxed);
                        j += 32;
                    }
                    present &= present - 1;
                }
                task += stride / 32;
            }
        }
    }

    /// Two passes over only the representative rows. The first stores one
    /// local offset per 32-word tile; the second materializes compact children.
    #[inline(always)]
    pub fn up_rep_children(bits: *const u32, reps: usize, words: usize, tiles: usize, counts: *mut u32,
                           tile_offset: *mut u32, bases: *const u64, wdecode: *const u32, children: *mut u32) {
        unsafe {
            let (id, stride) = up_thread();
            let lane = warp::lane_id();
            let mut i = id / 32;
            while i < reps * tiles {
                let r = i / tiles;
                let word = i % tiles * 32 + lane as usize;
                let mut v = if word < words { *bits.add(r * words + word) } else { 0 };
                if warp::ballot_sync(MASK, v != 0) != 0 {
                    let (prefix, total) = up_prefix32(v.count_ones());
                    if children.is_null() {
                        if lane == 0 {
                            *tile_offset.add(i) = DeviceAtomicU32::from_ptr(counts.add(r)).fetch_add(total, Relaxed);
                        }
                    } else if v != 0 {
                        let mut dest = *bases.add(r) as usize + *tile_offset.add(i) as usize + prefix as usize;
                        let page = *wdecode.add(word) << 5;
                        while v != 0 {
                            *children.add(dest) = page | v.trailing_zeros();
                            dest += 1;
                            v &= v - 1;
                        }
                    }
                }
                i += stride / 32;
            }
        }
    }

    #[inline(always)]
    pub fn up_rep_layout(groups: usize, owner: *const u32, rank: *const u32, counts: *const u32,
                         bases: *mut u64, out_off: *mut u64, totals: *mut u64) {
        unsafe {
            let (mut g, stride) = up_thread();
            while g < groups {
                let o = *owner.add(g) as usize;
                let r = *rank.add(o) as usize;
                let n = u64::from(*counts.add(r));
                *out_off.add(g) = DeviceAtomicU64::from_ptr(totals).fetch_add(n, Relaxed);
                if g == o { *bases.add(r) = DeviceAtomicU64::from_ptr(totals.add(1)).fetch_add(n, Relaxed); }
                g += stride;
            }
        }
    }

    /// A group's children are already distinct. Replicate coalesced ranges
    /// rather than scanning another mostly-empty bitmap per output group.
    #[inline(always)]
    pub fn up_copy_groups(groups: usize, owner: *const u32, rank: *const u32, counts: *const u32,
                          bases: *const u64, out_off: *const u64, children: *const u32,
                          gdecode: *const u32, p: Projection, out: *mut u64, capacity: u64) {
        unsafe {
            let mut g = thread::blockIdx_x() as usize;
            while g < groups {
                let r = *rank.add(*owner.add(g) as usize) as usize;
                let head = up_value(*gdecode.add(g), p.group_signed);
                let src = children.add(*bases.add(r) as usize);
                let base = *out_off.add(g);
                let mut i = thread::threadIdx_x() as usize;
                let len = u64::from(*counts.add(r)).min(capacity.saturating_sub(base)) as usize;
                while i < len {
                    let c = up_value(*src.add(i), p.member_signed);
                    *out.add(base as usize + i) = up_pack(p, head, c);
                    i += 256;
                }
                g += thread::gridDim_x() as usize;
            }
        }
    }

    /// Decode each set bit to a canonical candidate, respecting the arena capacity.
    #[inline(always)]
    pub fn up_publish(
        bits: *const u32,
        n: usize,
        words: usize,
        gdecode: *const u32,
        wdecode: *const u32,
        p: Projection,
        count: *mut u64,
        out: *mut u64,
        capacity: u64,
        shape: *const u32,
    ) {
        unsafe {
            let (n, words) = if shape.is_null() { (n, words) } else {
                let (g, w) = (*shape as usize, *shape.add(1) as usize);
                if g * w > n { return; }
                (g * w, w)
            };
            let (id, stride) = up_thread();
            let lane = warp::lane_id();
            let mut w = id - lane as usize;
            while w < n {
                let i = w + lane as usize;
                let mut v = if i < n { *bits.add(i) } else { 0 };
                let cnt = v.count_ones();
                let mut sum = cnt;
                let mut s = 1;
                while s < 32 {
                    let a =
                        warp::shuffle_u64_sync(MASK, sum as u64, lane.wrapping_sub(s) & 31) as u32;
                    if lane >= s {
                        sum += a;
                    }
                    s *= 2;
                }
                let rows = warp::shuffle_u64_sync(MASK, sum as u64, 31);
                let mut base = 0;
                if lane == 0 && rows != 0 {
                    base = DeviceAtomicU64::from_ptr(count).fetch_add(rows, Relaxed);
                }
                let mut dest = warp::shuffle_u64_sync(MASK, base, 0) + u64::from(sum - cnt);
                if v != 0 && dest < capacity {
                    let g = up_value(*gdecode.add(i / words), p.group_signed);
                    let page = *wdecode.add(i % words);
                    while v != 0 && dest < capacity {
                        let c = up_value((page << 5) | v.trailing_zeros(), p.member_signed);
                        *out.add(dest as usize) = up_pack(p, g, c);
                        v &= v - 1;
                        dest += 1;
                    }
                }
                w += stride;
            }
        }
    }
}

// These functions are device phases, not individually submitted CUDA kernels.
mod phases {
    use super::*;

    #[inline(always)]
    pub(super) fn phase_choose(w: Work, n: usize, threshold: u64) {
        unsafe {
            if up_thread().0 == 0 && (*w.ctl).sample >= threshold && reserve(w, EDGES, n, 8) {
                (*w.ctl).driver = n;
                (*w.ctl).route = BUILD;
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_edges<WD: Copy + Word>(w: Work, dv: RadixLayoutView<WD, u64>, p: Projection) {
        unsafe {
            if (*w.ctl).route == BUILD {
                workers::up_delta(dv, p, region(w, EDGES), (*w.ctl).maxima.as_mut_ptr(), core::ptr::null(), 0);
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_map_plan(w: Work, n: usize) {
        unsafe {
            if up_thread().0 != 0 || (*w.ctl).route != BUILD { return; }
            let [f,g] = (*w.ctl).maxima;
            let (nf, ng) = (f as usize + 1, g as usize + 1);
            if !(reserve(w, FMAP, nf, 4) && reserve(w, GMAP, ng, 4) && reserve(w, SOURCES, n.min(nf), 4)) {
                (*w.ctl).route = RAW;
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_clear_maps(w: Work) {
        unsafe {
            if (*w.ctl).route == BUILD {
                clear(w, FMAP, (*w.ctl).maxima[0] as usize + 1);
                clear(w, GMAP, (*w.ctl).maxima[1] as usize + 1);
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_source_ids(w: Work, n: usize) {
        unsafe {
            if (*w.ctl).route == BUILD {
                workers::up_sources(region(w, EDGES), n, region(w, FMAP), region(w, SOURCES), &raw mut (*w.ctl).sources);
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_span_plan(w: Work, runs: usize) {
        unsafe {
            if up_thread().0 != 0 || (*w.ctl).route != BUILD { return; }
            let sources = (*w.ctl).sources as usize;
            if !(reserve(w, SPANS, sources.saturating_mul(runs), 16) && reserve(w, OFF, sources, 8)) { (*w.ctl).route = RAW; }
        }
    }

    #[inline(always)]
    pub(super) fn phase_locate<WR: Copy + Word>(w: Work, rv: RadixLayoutView<WR, u64>) {
        unsafe {
            if (*w.ctl).route == BUILD {
                workers::worker_ranges(rv, region(w, SOURCES), (*w.ctl).sources as usize, core::ptr::null(), region(w, FMAP),
                    region(w, SPANS), region(w, OFF), &raw mut (*w.ctl).children, &raw mut (*w.ctl).peak);
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_fragment_plan(w: Work, n: usize) {
        unsafe {
            if up_thread().0 != 0 || (*w.ctl).route != BUILD { return; }
            let c = (*w.ctl).children as usize;
            let nw = (*w.ctl).peak as usize + 1;
            let ng = (*w.ctl).maxima[1] as usize + 1;
            if c == 0 { (*w.ctl).route = EMPTY; }
            else if !(reserve(w, FRAG, c, 8) && reserve(w, LENGTH, (*w.ctl).sources as usize, 4)
                && reserve(w, WMAP, nw, 4) && reserve(w, WDECODE, nw.min(c), 4) && reserve(w, GDECODE, ng.min(n), 4)) {
                (*w.ctl).route = RAW;
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_mark(w: Work, n: usize) {
        unsafe {
            if (*w.ctl).route == BUILD {
                clear(w, LENGTH, (*w.ctl).sources as usize);
                clear(w, WMAP, (*w.ctl).peak as usize + 1);
                workers::up_live_edges(region(w, EDGES), n, region(w, FMAP), region(w, GMAP));
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_encode<WR: Copy + Word>(w: Work, rv: RadixLayoutView<WR, u64>) {
        unsafe {
            if (*w.ctl).route == BUILD {
                workers::worker_fragments(rv, region(w, SPANS), (*w.ctl).sources as usize * rv.keys.run_count as usize,
                    region(w, OFF), region(w, LENGTH), region(w, FRAG), region(w, WMAP));
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_rank_ids(w: Work) {
        unsafe {
            if (*w.ctl).route == BUILD {
                workers::up_rank(region(w, GMAP), (*w.ctl).maxima[1] as usize + 1, region(w, GDECODE), &raw mut (*w.ctl).shape[0]);
                workers::up_rank(region(w, WMAP), (*w.ctl).peak as usize + 1, region(w, WDECODE), &raw mut (*w.ctl).shape[1]);
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_remap(w: Work) {
        unsafe {
            if (*w.ctl).route == BUILD {
                workers::up_remap_fragments(region(w, OFF), region(w, LENGTH), (*w.ctl).sources as usize, region(w, FRAG), region(w, WMAP));
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_representation(w: Work, intern_threshold: u64) {
        unsafe {
            if up_thread().0 != 0 || (*w.ctl).route != BUILD { return; }
            let s = w.ctl;
            let groups = (*s).shape[0] as usize;
            let width = ((*s).sources as usize).div_ceil(32);
            (*s).checkpoint = (*s).used;
            (*s).very_hot = (*s).sample >= intern_threshold;
            if (*s).very_hot {
                let slots = (2 * groups).next_power_of_two();
                if reserve(w, MEMBERS, groups * width, 4) && reserve(w, TABLE, slots, 4) && reserve(w, OWNER, groups, 4)
                    && reserve(w, RANK, groups, 4) && reserve(w, CATALOG, groups, 4) {
                    (*s).table_slots = slots;
                    (*s).route = INTERN;
                    return;
                }
            }
            bitmap_plan(w);
        }
    }

    #[inline(always)]
    pub(super) fn phase_clear_members(w: Work) {
        unsafe {
            if (*w.ctl).route == INTERN {
                clear(w, MEMBERS, (*w.ctl).shape[0] as usize * ((*w.ctl).sources as usize).div_ceil(32));
                clear(w, TABLE, (*w.ctl).table_slots);
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_membership(w: Work, n: usize) {
        unsafe {
            if (*w.ctl).route == INTERN {
                workers::worker_members(region(w, EDGES), n, region(w, GMAP), ((*w.ctl).sources as usize).div_ceil(32), region(w, MEMBERS));
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_representatives(w: Work) {
        unsafe {
            if (*w.ctl).route == INTERN {
                workers::up_intern(region(w, MEMBERS), (*w.ctl).shape[0] as usize, ((*w.ctl).sources as usize).div_ceil(32),
                    region(w, TABLE), (*w.ctl).table_slots - 1, region(w, OWNER), region(w, RANK), region(w, CATALOG), &raw mut (*w.ctl).reps);
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_rep_plan(w: Work, n: usize) {
        unsafe {
            if up_thread().0 != 0 || (*w.ctl).route != INTERN { return; }
            let s = w.ctl;
            let [g,words] = (*s).shape;
            let reps = (*s).reps as usize;
            let tiles = (words as usize).div_ceil(32);
            if reps * 2 <= g as usize && reserve(w, BITS, reps * words as usize, 4) && reserve(w, TILES, reps * tiles, 4)
                && reserve(w, COUNTS, reps, 4) && reserve(w, BASES, reps, 8) && reserve(w, OUT_OFF, g as usize, 8) {
                (*s).route = REP;
                // Each live representative/source pair needs at least one original edge.
                (*s).after_rep_regions = (*s).used;
                (*s).compact = reserve(w, JOBS, n, 8);
            } else { bitmap_plan(w); }
        }
    }

    #[inline(always)]
    pub(super) fn phase_rep_init(w: Work) {
        unsafe {
            if (*w.ctl).route == REP {
                clear(w, COUNTS, (*w.ctl).reps as usize);
                clear(w, BITS, (*w.ctl).reps as usize * (*w.ctl).shape[1] as usize);
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_rep_queue(w: Work) {
        unsafe {
            if (*w.ctl).route == REP && (*w.ctl).compact {
                workers::worker_rep_jobs(region(w, MEMBERS), region(w, CATALOG), (*w.ctl).reps as usize, ((*w.ctl).sources as usize).div_ceil(32), region(w, JOBS), &raw mut (*w.ctl).jobs);
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_rep_fill(w: Work) {
        unsafe {
            if (*w.ctl).route == REP {
                let words = (*w.ctl).shape[1] as usize;
                if (*w.ctl).compact {
                    up_take_jobs(region(w, JOBS), &raw const (*w.ctl).jobs, region(w, OFF), region(w, LENGTH), region(w, FRAG), words, region(w, BITS), 4);
                } else {
                    workers::worker_union_reps(region(w, MEMBERS), region(w, CATALOG), (*w.ctl).reps as usize, ((*w.ctl).sources as usize).div_ceil(32),
                        region(w, OFF), region(w, LENGTH), region(w, FRAG), words, region(w, BITS));
                }
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_children_pass(w: Work, emit: bool) {
        unsafe {
            if (*w.ctl).route == REP {
                let words = (*w.ctl).shape[1] as usize;
                workers::up_rep_children(region(w, BITS), (*w.ctl).reps as usize, words, words.div_ceil(32), region(w, COUNTS), region(w, TILES),
                    region(w, BASES), region(w, WDECODE), if emit { region(w, CHILD) } else { core::ptr::null_mut() });
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_rep_offsets(w: Work) {
        unsafe {
            if (*w.ctl).route == REP {
                workers::up_rep_layout((*w.ctl).shape[0] as usize, region(w, OWNER), region(w, RANK), region(w, COUNTS), region(w, BASES),
                    region(w, OUT_OFF), (*w.ctl).totals.as_mut_ptr());
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_children_plan(w: Work) {
        unsafe {
            if up_thread().0 == 0 && (*w.ctl).route == REP {
                (*w.ctl).used = (*w.ctl).after_rep_regions;
                if !reserve(w, CHILD, (*w.ctl).totals[1] as usize, 4) { bitmap_plan(w); }
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_bitmap_init(w: Work) {
        unsafe {
            if (*w.ctl).route == DENSE { clear(w, BITS, (*w.ctl).shape[0] as usize * (*w.ctl).shape[1] as usize); }
            if (*w.ctl).route == STRIPE { clear(w, HEADS, (*w.ctl).shape[0] as usize); }
        }
    }

    #[inline(always)]
    pub(super) fn phase_bitmap_index(w: Work, n: usize) {
        unsafe {
            let s = w.ctl;
            if (*s).route == DENSE && (*s).compact {
                workers::worker_edge_jobs(region(w, EDGES), n, region(w, GMAP), 0, (*s).shape[0] as usize, region(w, JOBS), &raw mut (*s).jobs);
            } else if (*s).route == STRIPE {
                let mut i = thread::blockIdx_x() as usize * thread::blockDim_x() as usize + thread::threadIdx_x() as usize;
                while i < n {
                    let ptr = region::<u64>(w, EDGES).add(i);
                    let e = *ptr;
                    if e as u32 != 0 {
                        let g = *region::<u32>(w, GMAP).add((e >> 32) as usize) as usize - 1;
                        let head = DeviceAtomicU32::from_ptr(region::<u32>(w, HEADS).add(g));
                        if (*s).compact { head.fetch_add(1, Relaxed); }
                        else {
                            let prev = head.swap(i as u32 + 1, Relaxed);
                            *ptr = (u64::from(prev) << 32) | u64::from(e as u32);
                        }
                    }
                    i += thread::gridDim_x() as usize * thread::blockDim_x() as usize;
                }
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_bitmap_fill(w: Work, n: usize) {
        unsafe {
            let s = w.ctl;
            if (*s).route == DENSE {
                let [g,words] = (*s).shape;
                if (*s).compact {
                    up_take_jobs(region(w, JOBS), &raw const (*s).jobs, region(w, OFF), region(w, LENGTH), region(w, FRAG), words as usize, region(w, BITS), 1);
                } else {
                    workers::worker_union(region(w, EDGES), n, region(w, GMAP), region(w, OFF), region(w, LENGTH), region(w, FRAG), 0,
                        g as usize, words as usize, region(w, BITS), core::ptr::null());
                }
            } else if (*s).route == STRIPE && (*s).compact {
                let (mut g, step) = up_thread();
                while g < (*s).shape[0] as usize {
                    let head = region::<u32>(w, HEADS).add(g);
                    let size = *head;
                    let base = DeviceAtomicU32::from_ptr(&raw mut (*s).jobs).fetch_add(size, Relaxed);
                    *region::<u64>(w, BASES).add(g) = u64::from(size) << 32 | u64::from(base);
                    *head = base;
                    g += step;
                }
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_stripe_refs(w: Work, n: usize) {
        unsafe {
            if (*w.ctl).route == STRIPE && (*w.ctl).compact {
                let (mut i, step) = up_thread();
                while i < n {
                    let e = *region::<u64>(w, EDGES).add(i);
                    if e as u32 != 0 {
                        let g = *region::<u32>(w, GMAP).add((e >> 32) as usize) as usize - 1;
                        let pos = DeviceAtomicU32::from_ptr(region::<u32>(w, HEADS).add(g)).fetch_add(1, Relaxed);
                        *region::<u32>(w, JOBS).add(pos as usize) = e as u32 - 1;
                    }
                    i += step;
                }
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_dir_plan<WR: Copy + Word>(w: Work, rv: RadixLayoutView<WR, u64>, signed: bool) {
        unsafe {
            if up_thread().0 != 0 || (*w.ctl).route != RAW { return; }
            workers::up_limits(rv, &raw mut (*w.ctl).limits);
            let limits = (*w.ctl).limits;
            let low = limits as u32;
            let width = (limits >> 32) as usize + 1 - low as usize;
            (*w.ctl).used = 0;
            let entries = width.saturating_mul(rv.keys.run_count as usize);
            if entries <= 1 << 24 && reserve(w, DIR, entries, 8) {
                (*w.ctl).dir_low = low ^ (u32::from(signed) << 31);
                (*w.ctl).dir_width = width;
            }
        }
    }

    #[inline(always)]
    pub(super) fn phase_dir_init(w: Work, runs: usize) {
        unsafe {
            if (*w.ctl).dir_width != 0 { clear(w, DIR, 2 * runs * (*w.ctl).dir_width); }
        }
    }

    #[inline(always)]
    pub(super) fn phase_dir_build<WR: Copy + Word>(w: Work, rv: RadixLayoutView<WR, u64>) {
        unsafe {
            if (*w.ctl).dir_width != 0 { workers::up_directory(rv, (*w.ctl).dir_low, (*w.ctl).dir_width, region(w, DIR)); }
        }
    }
}

#[cuda_device::cuda_module]
mod union_project_kernels {
    use super::*;
    use cuda_device::{cooperative_launch, kernel, launch_bounds, launch_contract};

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_ranges<W: Copy + Word>(v: RadixLayoutView<W, u64>,
        sources: *const u32,
        n: usize,
        actual: *const u32,
        map: *mut u32,
        spans: *mut u64,
        offset: *mut u64,
        total: *mut u64,
        maxword: *mut u32) {
        workers::worker_ranges(v, sources, n, actual, map, spans, offset, total, maxword);
    }

    #[kernel]
    #[launch_bounds(128)]
    #[launch_contract(domain=1,block=(128,1,1))]
    pub fn up_fragments<W: Copy + Word>(v: RadixLayoutView<W, u64>,
        spans: *const u64,
        n: usize,
        offset: *const u64,
        length: *mut u32,
        frag: *mut u64,
        wmap: *mut u32) {
        workers::worker_fragments(v, spans, n, offset, length, frag, wmap);
    }

    #[kernel]
    #[launch_bounds(128)]
    #[launch_contract(domain=1,block=(128,1,1))]
    pub fn up_edge_jobs(edge: *const u64, n: usize, gmap: *const u32, first: usize,
                        groups: usize, jobs: *mut u64, count: *mut u32) {
        workers::worker_edge_jobs(edge, n, gmap, first, groups, jobs, count);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_take_edge_jobs(jobs: *const u64, count: *const u32, offset: *const u64,
                             length: *const u32, frag: *const u64, words: usize, bits: *mut u32) {
        workers::worker_take_edge_jobs(jobs, count, offset, length, frag, words, bits);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_union(edge: *const u64,
        n: usize,
        gmap: *const u32,
        offset: *const u64,
        length: *const u32,
        frag: *const u64,
        first: usize,
        groups: usize,
        words: usize,
        bits: *mut u32,
        shape: *const u32) {
        workers::worker_union(edge, n, gmap, offset, length, frag, first, groups, words, bits, shape);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_members(edge: *const u64, n: usize, gmap: *const u32, width: usize, members: *mut u32) {
        workers::worker_members(edge, n, gmap, width, members);
    }

    #[kernel]
    #[launch_bounds(128)]
    #[launch_contract(domain=1,block=(128,1,1))]
    pub fn up_rep_jobs(members: *const u32, catalog: *const u32, reps: usize, width: usize,
                       jobs: *mut u64, count: *mut u32) {
        workers::worker_rep_jobs(members, catalog, reps, width, jobs, count);
    }

    #[kernel]
    #[launch_bounds(128)]
    #[launch_contract(domain=1,block=(128,1,1))]
    pub fn up_take_rep_jobs(jobs: *const u64, count: *const u32, offset: *const u64,
                            length: *const u32, frag: *const u64, words: usize, bits: *mut u32) {
        workers::worker_take_rep_jobs(jobs, count, offset, length, frag, words, bits);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_union_reps(members: *const u32, catalog: *const u32, reps: usize, width: usize,
                         offset: *const u64, length: *const u32, frag: *const u64, words: usize, bits: *mut u32) {
        workers::worker_union_reps(members, catalog, reps, width, offset, length, frag, words, bits);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_fanout_bound<W: Copy + Word>(v: RadixLayoutView<W, u64>, pitch: usize, peak: *mut u32) {
        workers::worker_fanout_bound(v, pitch, peak);
    }


    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_direct<WD: Copy + Word, WR: Copy + Word>(delta: RadixLayoutView<WD, u64>,
        rhs: RadixLayoutView<WR, u64>,
        p: Projection,
        n: usize,
        draws: usize,
        count: *mut u64,
        out: *mut u64,
        capacity: u64,
        dir: *const u64,
        low: u32,
        width: usize) {
        workers::worker_direct(delta, rhs, p, n, draws, count, out, capacity, dir, low, width);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_scatter<WD: Copy + Word, WR: Copy + Word>(delta: RadixLayoutView<WD, u64>,
        rhs: RadixLayoutView<WR, u64>,
        p: Projection,
        count: *mut u64,
        out: *mut u64,
        capacity: u64) {
        workers::worker_scatter(delta, rhs, p, count, out, capacity);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_sample<WD: Copy + Word, WR: Copy + Word>(w: Work, dv: RadixLayoutView<WD, u64>, rv: RadixLayoutView<WR, u64>, p: Projection, n: usize, draws: usize, rhs: usize, pitch: usize, bound: *const u32, crossover: u64) {
        unsafe {
            let fanout = rhs.min((2 * pitch).max(*bound as usize).saturating_mul(rv.keys.run_count as usize));
            if n as u64 * (fanout as u64) >= crossover {
                workers::worker_direct(dv, rv, p, n, draws, &raw mut (*w.ctl).sample, core::ptr::null_mut(), 0, core::ptr::null(), 0, 0);
            }
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_choose(w: Work, n: usize, threshold: u64) {
        phases::phase_choose(w,n,threshold);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_map_plan(w: Work, n: usize) {
        phases::phase_map_plan(w,n);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_clear_maps(w: Work) {
        phases::phase_clear_maps(w);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_source_ids(w: Work, n: usize) {
        phases::phase_source_ids(w,n);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_bitmap_init(w: Work) {
        phases::phase_bitmap_init(w);
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_bitmap_fill(w: Work, n: usize) {
        phases::phase_bitmap_fill(w,n);
    }

    // The prior pilot has completed on this stream. Rejected samples and
    // terminal declines leave before any further materialization. Synchronize
    // only between grid-wide producers and their consumers. Every early exit
    // uses a uniform, terminal route (or the immutable sample).
    #[kernel]
    #[cooperative_launch]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_prepare_union<WD: Copy + Word, WR: Copy + Word>(w: Work, dv: RadixLayoutView<WD,u64>, rv: RadixLayoutView<WR,u64>, p: Projection, n: usize, threshold: u64, intern: u64) {
        use phases::*;
        use cuda_device::grid::sync;
        unsafe {
            if (*w.ctl).sample < threshold { return; }
            phase_choose(w, n, threshold); sync();
            if (*w.ctl).route == RAW { return; }
            phase_edges(w, dv, p); sync();
            phase_map_plan(w, n); sync();
            if (*w.ctl).route == RAW { return; }
            phase_clear_maps(w); sync();
            phase_source_ids(w, n); sync();
            phase_span_plan(w, rv.keys.run_count as usize); sync();
            if (*w.ctl).route == RAW { return; }
            phase_locate(w, rv); sync();
            phase_fragment_plan(w, n); sync();
            if (*w.ctl).route != BUILD { return; }
            phase_mark(w, n); sync();
            phase_encode(w, rv); sync();
            phase_rank_ids(w); sync();
            phase_remap(w); sync();
            phase_representation(w, intern); sync();
            if (*w.ctl).route == INTERN {
                phase_clear_members(w); sync();
                phase_membership(w, n); sync();
                phase_representatives(w); sync();
                phase_rep_plan(w, n); sync();
                if (*w.ctl).route == REP {
                    phase_rep_init(w); sync();
                    phase_rep_queue(w); sync();
                    phase_rep_fill(w); sync();
                    phase_children_pass(w, false); sync();
                    phase_rep_offsets(w); sync();
                    phase_children_plan(w); sync();
                    if (*w.ctl).route == REP { phase_children_pass(w, true); return; }
                }
            }
            if (*w.ctl).route == RAW { return; }
            phase_bitmap_init(w); sync();
            phase_bitmap_index(w, n); sync();
            phase_bitmap_fill(w, n); sync();
            phase_stripe_refs(w, n);
        }
    }

    #[kernel]
    #[cooperative_launch]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_prepare_directory<WR: Copy + Word>(w: Work, rv: RadixLayoutView<WR,u64>, signed: bool) {
        unsafe {
            if (*w.ctl).route != RAW { return; }
            phases::phase_dir_plan(w, rv, signed);
            cuda_device::grid::sync();
            if (*w.ctl).dir_width == 0 { return; }
            phases::phase_dir_init(w, rv.keys.run_count as usize);
            cuda_device::grid::sync();
            phases::phase_dir_build(w, rv);
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_emit<WD: Copy + Word, WR: Copy + Word>(w: Work, dv: RadixLayoutView<WD, u64>, rv: RadixLayoutView<WR, u64>, p: Projection, n: usize, count: *mut u64, out: *mut u64, cap: u64) {
        unsafe {
            let s = w.ctl;
            match (*s).route {
                RAW => {
                    if p.witness == 0 && (n < 65536 || (*s).sample > 32 * n.min(1024) as u64) {
                        workers::worker_scatter(dv, rv, p, count, out, cap);
                    } else {
                        let dir = if (*s).dir_width == 0 { core::ptr::null() } else { region(w, DIR) as *const u64 };
                        workers::worker_direct(dv, rv, p, n, n, count, out, cap, dir, (*s).dir_low, (*s).dir_width);
                    }
                }
                DENSE => {
                    let words = (*s).shape[1] as usize;
                    workers::up_publish(region(w, BITS), (*s).shape[0] as usize * words, words, region(w, GDECODE), region(w, WDECODE),
                        p, count, out, cap, core::ptr::null());
                }
                STRIPE => stripe_publish(w, p, count, out, cap),
                REP => {
                    if up_thread().0 == 0 { *count = (*s).totals[0]; }
                    workers::up_copy_groups((*s).shape[0] as usize, region(w, OWNER), region(w, RANK), region(w, COUNTS), region(w, BASES),
                        region(w, OUT_OFF), region(w, CHILD), region(w, GDECODE), p, out, cap);
                }
                EMPTY => {}
                _ => { if up_thread().0 == 0 { *count = u64::MAX; } }
            }
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn up_record(count: *const u64, record: *mut u32) {
        unsafe {
            if up_thread().0 == 0 {
                let n = *count;
                *record = n as u32;
                *record.add(2) = u32::from(n > u32::MAX as u64);
            }
        }
    }
}

struct Cache {
    module: union_project_kernels::LoadedModule,
    fanout: Buffer<u32>,
    fanout_keys: [Option<(u64, usize)>; 32],
    // At most one prepared pair per submitting thread. Pool identity includes
    // the stream: a new lane must never overwrite another lane's scratch.
    scratch: Option<Buffer<u64>>,
    ctl: Buffer<Control>,
    prepared: Option<(u64, usize, u64, usize, bool, bool, usize)>,
    blocks: u32,
    cooperative_blocks: u32,
}
thread_local! { static CACHE: std::cell::RefCell<Option<Cache>> = const { std::cell::RefCell::new(None) }; }

pub enum Outcome { Fallback, Detached(CandidateBatch), Private }

fn scratch_lanes(n: usize, rhs: usize) -> usize {
    // One bounded shared workspace, not the sum of all path high-water marks.
    // A lease is uninitialized: a rejected pilot never clears a dense matrix.
    (16usize << 20).saturating_add(n.saturating_mul(32)).saturating_add(rhs.saturating_mul(16))
        .min(SCRATCH_BYTES).div_ceil(8)
}

/// Execute a checked UnionProject over two binary key-only layouts. The runtime chooses
/// among exact raw, dense, interned, and striped output on the device. Static
/// packing/proof declines are safe for the caller’s original enumeration.
/// Both layouts carry full rows, with the RHS witness in physical column zero.
#[allow(clippy::too_many_arguments)]
pub fn execute<KD: ScalarTuple, WD: Word + 'static, KR: ScalarTuple, WR: Word + 'static>(
    arena: &mut CandidateArena,
    delta: &RadixLayout<KD, (), WD, u64, ()>,
    rhs: &RadixLayout<KR, (), WR, u64, ()>,
    witness_second: bool,
    group_first: bool,
) -> crate::Result<Outcome> {
    execute_budget(arena, delta, rhs, witness_second, group_first, scratch_lanes(delta.len(), rhs.len()))
}

#[allow(clippy::too_many_arguments)]
fn execute_budget<KD: ScalarTuple, WD: Word + 'static, KR: ScalarTuple, WR: Word + 'static>(
    arena: &mut CandidateArena,
    delta: &RadixLayout<KD, (), WD, u64, ()>,
    rhs: &RadixLayout<KR, (), WR, u64, ()>,
    witness_second: bool,
    group_first: bool,
    budget_lanes: usize,
) -> crate::Result<Outcome> {
    use cuda_core::LaunchConfig1D;
    let pool = arena.pool().clone();
    let stream = pool.stream();
    delta.validate(KD::COLUMNS)?;
    rhs.validate(KR::COLUMNS)?;
    let ([d0, d1], [via, member]) = (KD::COLUMNS, KR::COLUMNS) else {
        return Err("UnionProject requires two binary layouts".into());
    };
    let (witness, group) = if witness_second { (d1, d0) } else { (d0, d1) };
    if [witness, group, member].iter().any(|col| col.bits() > 32) { return Ok(Outcome::Fallback); }
    if witness != via {
        return Err("UnionProject coordinate ABI differs from its plan".into());
    }
    let cols = if group_first { [*group, *member] } else { [*member, *group] };
    let pack = Packing::with_columns(&cols)?;
    let sign = |col: crate::Column| if col.is_signed() { 1u64 << (col.bits() - 1) } else { 0 };
    let p = Projection {
        witness: u32::from(witness_second), group_first,
        group_signed: group.is_signed(), member_signed: member.is_signed(),
        low_width: cols[1].bits(), output_mask: u64::MAX >> (64 - pack.bits()),
        sign_bias: (sign(cols[0]) << cols[1].bits()) | sign(cols[1]),
    };
    let owners = || vec![delta.owner(), rhs.owner()];
    let n = delta.len();
    let r = rhs.len();
    if n > u32::MAX as usize || r > u32::MAX as usize { return Ok(Outcome::Fallback); }
    let per_rhs = ((1u64 << rhs.packing().widths().nth(1).unwrap()) * rhs.run_count() as u64).min(r as u64);
    let group_bits = delta.packing().widths().nth(usize::from(!witness_second)).unwrap();
    let per_delta = ((1u64 << group_bits) * delta.run_count() as u64).min(n as u64);
    let raw_bound = (n as u64 * per_rhs).min(r as u64 * per_delta);
    let crossover = 2_000_000 + 4 * n as u64;
    let proven_raw = raw_bound < crossover;
    if proven_raw && arena.has_head_target() { return Ok(Outcome::Fallback); }
    if n == 0 || r == 0 {
        let lease = arena.reserve(pack, 0)?;
        arena.record_count(0);
        return unsafe { lease.finish(0, owners()).map(Outcome::Detached) };
    }
    let _range = cq_gpu_runtime::nvtx::range(c"union_project");
    let dv = delta.view_on(&pool)?;
    let rv = rhs.view_on(&pool)?;
    let need_directory = witness_second && n >= 65536 && r <= n;
    CACHE.with(|slot| -> crate::Result<_> {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_none_or(|c| !std::sync::Arc::ptr_eq(c.ctl.pool(), &pool)) {
            *slot = None;
            let module = unsafe { union_project_kernels::load(pool.context())? };
            let blocks = cq_gpu_runtime::launch_grid_for_kernel(
                module.prepare_up_union(LaunchConfig1D::new(1, 256, 0))?.function(), usize::MAX, 256, 0)?;
            // One 256-thread block per SM is resident for every launchable
            // specialization, including heavily register-limited fused kernels.
            let cooperative_blocks = pool.context().multiprocessor_count()? as u32;
            *slot = Some(Cache { module, fanout: Buffer::zeroed(pool.clone(), 32)?, fanout_keys: [None; 32],
                scratch: None, ctl: Buffer::zeroed(pool.clone(), 1)?, prepared: None, blocks, cooperative_blocks });
        }
        let cache = slot.as_mut().expect("UnionProject cache initialized above");
        let m = &cache.module;
        let blocks = cache.blocks;
        let cfg = |threads: usize| LaunchConfig1D::new(threads.div_ceil(256).clamp(1, blocks as usize) as u32, 256, 0);
        let one = cfg(1);
        let wide = cfg(usize::MAX);
        let cooperative = LaunchConfig1D::new(cache.cooperative_blocks, 256, 0);
        let pilot = !proven_raw;
        let needs_work = pilot || need_directory;
        let abi = |packing: &Packing, a: crate::Column, b: crate::Column| {
            (packing.bits() as usize) << 10 | (packing.widths().nth(1).unwrap() as usize) << 3
                | (usize::from(a.is_signed()) << 1) | usize::from(b.is_signed())
        };
        let key = (delta.snapshot_id(), abi(delta.packing(), *d0, *d1), rhs.snapshot_id(),
            abi(rhs.packing(), *via, *member), witness_second, group_first, budget_lanes);
        let prepare = needs_work && cache.prepared != Some(key);
        if prepare {
            cache.prepared = None;
            let lanes = budget_lanes;
            if lanes != 0 && cache.scratch.as_ref().is_none_or(|b| b.len() < lanes) {
                cache.scratch = None;
                match unsafe { Buffer::<u64>::uninitialized(pool.clone(), lanes) } {
                    Ok(slab) => cache.scratch = Some(slab),
                    Err(e) if e.to_string().starts_with("CQ_GPU_VRAM_EXCEEDED:") => {},
                    Err(e) => return Err(e),
                }
            }
            unsafe { cuda_core::simt::memory::memset_d8_async(cache.ctl.cu_deviceptr(), 0, size_of::<Control>(), stream.cu_stream())?; }
        }
        let work = Work { ctl: cache.ctl.ptr(), slab: cache.scratch.as_ref().map_or(std::ptr::null_mut(), Buffer::ptr),
            lanes: cache.scratch.as_ref().map_or(0, Buffer::len).min(budget_lanes), blocks: blocks as usize };
        if prepare {
            if pilot && work.lanes != 0 {
                let draws = n.min(1024);
                let pitch = r.div_ceil(2048);
                let bound_key = (key.2, key.3);
                let index = key.2 as usize % cache.fanout_keys.len();
                let bound = cache.fanout.ptr().wrapping_add(index);
                if cache.fanout_keys[index] != Some(bound_key) {
                    cache.fanout_keys[index] = None;
                    unsafe { cuda_core::simt::memory::memset_d8_async(bound as u64, 0, 4, stream.cu_stream())?; }
                    m.up_fanout_bound(stream, &m.prepare_up_fanout_bound::<WR>(cfg(r.div_ceil(pitch)))?, rv, pitch, bound)?;
                    cache.fanout_keys[index] = Some(bound_key);
                }
                // Compare sample sums with integer thresholds. The equivalent
                // sum*n/draws can overflow u64 even when the true bag fits.
                let threshold = |cost: u64| (cost * draws as u64).div_ceil(n as u64);
                m.up_sample(stream, &m.prepare_up_sample::<WD, WR>(cfg(draws))?, work, dv, rv, p, n, draws, r, pitch, bound, crossover)?;
                let intern = if raw_bound >= 50_000_000 { threshold(50_000_000) } else { u64::MAX };
                m.up_prepare_union(stream, &m.prepare_up_prepare_union::<WD, WR>(cooperative)?,
                    work, dv, rv, p, n, threshold(crossover), intern)?;
            }
            if need_directory && work.lanes != 0 {
                m.up_prepare_directory(stream, &m.prepare_up_prepare_directory::<WR>(cooperative)?, work, rv, via.is_signed())?;
            }
            cache.prepared = Some(key);
        }
        let emit = |lease: &crate::CandidateLease, cursor| -> crate::Result<()> {
            let (out, cap) = (lease.buffer().ptr(), lease.capacity() as u64);
            if needs_work {
                m.up_emit(stream, &m.prepare_up_emit::<WD, WR>(wide)?, work, dv, rv, p, n, cursor, out, cap)?;
            } else if !witness_second && n < 65536 {
                m.up_scatter(stream, &m.prepare_up_scatter::<WD, WR>(cfg(n * 32))?, dv, rv, p, cursor, out, cap)?;
            } else {
                m.up_direct(stream, &m.prepare_up_direct::<WD, WR>(cfg(n))?, dv, rv, p, n, n, cursor, out, cap, std::ptr::null(), 0, 0)?;
            }
            Ok(())
        };
        let mut lease = arena.reserve(pack.clone(), arena.capacity_hint(&pack).max(if n < 256 { n } else { 0 }))?;
        let record = arena.private_result();
        if let Some(record) = record.filter(|_| !needs_work && raw_bound <= u32::MAX as u64) {
            // Only a private header can be used as aligned u64 count storage.
            if !(record as usize).is_multiple_of(8) { return Err("unaligned private UnionProject cursor".into()); }
            unsafe { cuda_core::simt::memory::memset_d8_async(record as u64, 0, 4 * size_of::<u32>(), stream.cu_stream())?; }
            emit(&lease, record.cast())?;
            unsafe { arena.park_private(lease, owners())?; }
            return Ok(Outcome::Private);
        }
        let count = Buffer::<u64>::zeroed(pool.clone(), 1)?;
        emit(&lease, count.ptr())?;
        if let Some(record) = record {
            m.up_record(stream, &m.prepare_up_record(one)?, count.ptr(), record)?;
            unsafe { arena.park_private(lease, owners())?; }
            return Ok(Outcome::Private);
        }
        // Explicit nonresident publication boundary: detached CandidateBatch
        // requires a host length. This is not a pilot or scratch decision.
        let found = {
            let _range = cq_gpu_runtime::nvtx::range(c"host2/read/union-detached-publication");
            let n = count.to_host()?[0];
            crate::record_readback();
            n
        };
        if found > u32::MAX as u64 { return Ok(Outcome::Fallback); }
        let rows = found as usize;
        if rows > lease.capacity() {
            drop(lease);
            lease = arena.reserve(pack, rows)?;
            unsafe { cuda_core::simt::memory::memset_d8_async(count.cu_deviceptr(), 0, 8, stream.cu_stream())?; }
            emit(&lease, count.ptr())?;
        }
        arena.record_count(rows);
        unsafe { lease.finish(rows, owners()).map(Outcome::Detached) }
    })
}

#[cfg(test)]
mod kernel_tests {
    use super::union_project_kernels;
    use crate::{Buffer, DeviceRadixRun, Pool, RadixLayout, RadixRunParams, Result, SortedBatch};
    use cuda_core::LaunchConfig1D;


    #[test]
    fn a_too_wide_id_declines_even_when_the_total_slab_quota_is_larger() -> Result<()> {
        use super::{Work, Control, BUILD, RAW, REGION_BYTES};
        let pool = Pool::new(0, 0, 0)?;
        // Zero is the initialized invocation ABI; supply the real producer's
        // possible maxima without trying to allocate a 16 GiB sparse domain.
        let mut initial: Control = unsafe { std::mem::zeroed() };
        initial.maxima = [u32::MAX, 7];
        initial.route = BUILD;
        let ctl = Buffer::from_host(pool.clone(), &[initial])?;
        let w = Work { ctl: ctl.ptr(), slab: std::ptr::null_mut(), lanes: 2 * REGION_BYTES / 8, blocks: 1 };
        let m = unsafe { union_project_kernels::load(pool.context())? };
        m.up_map_plan(pool.stream(), &m.prepare_up_map_plan(LaunchConfig1D::new(1, 256, 0))?, w, 16)?;
        let result = ctl.to_host()?[0];
        assert_eq!((result.route, result.used), (RAW, 0));
        Ok(())
    }

    #[test]
    fn budget_declines_and_word_stripes_use_the_original_signed_snapshots() -> Result<()> {
        use super::{CACHE, DENSE, RAW, STRIPE, execute_budget, Outcome};
        type Layout = RadixLayout<(i16, i16), (), u64, u64, ()>;
        let pool = Pool::new(0, 0, 0)?;
        let packing = Layout::derive_packing()?;
        let layout = |pairs: Vec<(i16, i16)>| -> Result<Layout> {
            let mut keys = pairs.iter().map(|&(a,b)| packing.pack::<u64>(&[i128::from(a), i128::from(b)]))
                .collect::<Result<Vec<_>>>()?;
            keys.sort_unstable();
            let params = RadixRunParams { ratio: 2, radix_bits: 0, merge_tile_rows: 32, block_threads: 256 };
            let mut set = DeviceRadixRun::new_set(pool.clone(), params, packing.bits())?;
            let buf = Buffer::from_host(pool.clone(), &keys)?;
            unsafe { set.append_sorted(SortedBatch::from_sorted(buf, keys.len())?)?; }
            Layout::publish(&set, packing.clone())
        };
        let delta = layout((-64..64).flat_map(|g| (-32..32).map(move |f| (g,f))).collect())?;
        let rhs = layout((-32..32).flat_map(|f| (-256..256).map(move |c| (f,c))).collect())?;
        let expected: std::collections::BTreeSet<_> = (-64i16..64).flat_map(|g| (-256i16..256).map(move |c| (g,c)))
            .map(|(g,c)| packing.pack::<u64>(&[i128::from(g),i128::from(c)]))
            .collect::<Result<_>>()?;
        let mut arena = crate::CandidateArena::new(pool.clone());
        let mut budget = 1 << 21;
        for route in [DENSE, STRIPE, RAW] {
            let Outcome::Detached(batch) = execute_budget(&mut arena, &delta, &rhs, true, true, budget)? else { panic!("private slot not offered") };
            let state = CACHE.with(|c| c.borrow().as_ref().unwrap().ctl.to_host())?[0];
            assert_eq!(state.route, route);
            // A publication retry with the exact cursor uses this same selected
            // plan. The raw decline preserves all witnesses, not just support.
            assert_eq!(batch.len(), if route == RAW { 128 * 64 * 512 } else { expected.len() });
            assert_eq!(batch.buffer().to_host()?.into_iter().collect::<std::collections::BTreeSet<_>>(), expected);
            budget = if route == DENSE {
                // One link head per compact group + only two u32 member words:
                // require both group and word stripes, including the last tile.
                state.checkpoint + (state.shape[0] as usize).div_ceil(2) + 1
            } else { 1 };
        }
        // More than 50M projected witnesses with identical source membership
        // across groups: exercise interning, packed representative jobs,
        // child layout, an output-only capacity retry, and exact replication.
        let heavy_rhs = layout((-32..32).flat_map(|f| (-3200..3200).map(move |c| (f,c))).collect())?;
        let mut fresh_arena = crate::CandidateArena::new(pool.clone());
        let Outcome::Detached(batch) = execute_budget(&mut fresh_arena, &delta, &heavy_rhs, true, true, 1 << 21)?
            else { panic!("expected detached representative publication") };
        let state = CACHE.with(|c| c.borrow().as_ref().unwrap().ctl.to_host())?[0];
        assert_eq!((state.route, state.reps, state.compact), (super::REP, 1, true));
        assert_eq!(state.totals, [128 * 6400, 6400]);
        let mut actual = batch.buffer().to_host()?;
        actual.sort_unstable();
        assert_eq!(actual.len(), 128 * 6400);
        for (i, key) in actual.into_iter().enumerate() {
            assert_eq!(key, packing.pack::<u64>(&[(i / 6400) as i128 - 64, (i % 6400) as i128 - 3200])?);
        }
        Ok(())
    }

    #[test]
    fn pilot_decline_does_not_populate_dense_scratch() -> Result<()> {
        use super::{Work, Control, RAW};
        let pool = Pool::new(0, 0, 0)?;
        let marker = 0xbaddecafbaddecafu64;
        let slab = Buffer::from_host(pool.clone(), &[marker; 16])?;
        let ctl = Buffer::<Control>::zeroed(pool.clone(), 1)?;
        let w = Work { slab: slab.ptr(), lanes: 16, ctl: ctl.ptr(), blocks: 1 };
        let m = unsafe { union_project_kernels::load(pool.context())? };
        let grid = LaunchConfig1D::new(1, 256, 0);
        // With sample sum zero the chooser declines. Schedule the downstream
        // nodes anyway: malformed dimensions would dereference this tiny slab.
        m.up_choose(pool.stream(), &m.prepare_up_choose(grid)?, w, 500_000, 1)?;
        m.up_map_plan(pool.stream(), &m.prepare_up_map_plan(grid)?, w, 500_000)?;
        m.up_clear_maps(pool.stream(), &m.prepare_up_clear_maps(grid)?, w)?;
        m.up_source_ids(pool.stream(), &m.prepare_up_source_ids(grid)?, w, 500_000)?;
        m.up_bitmap_init(pool.stream(), &m.prepare_up_bitmap_init(grid)?, w)?;
        m.up_bitmap_fill(pool.stream(), &m.prepare_up_bitmap_fill(grid)?, w, 500_000)?;
        let s = ctl.to_host()?[0];
        assert_eq!((s.route,s.used,s.sources,s.children), (RAW,0,0,0));
        assert_eq!(slab.to_host()?, vec![marker; 16]);
        Ok(())
    }

    #[test]
    fn fragments_match_each_parents_window_multiset() -> Result<()> {
        type Layout = RadixLayout<(u16, u16), (), u64, u64, ()>;
        let pool = Pool::new(0, 0, 0)?;
        let pack = Layout::derive_packing()?;
        let params = RadixRunParams {
            ratio: 2, radix_bits: 0, merge_tile_rows: 32, block_threads: 256,
        };
        let mut set = DeviceRadixRun::new_set(pool.clone(), params, pack.bits())?;
        // Each parent has two disjoint runs. Odd children start at 3 so a
        // raw word straddles window boundaries, including the 16-warp wrap.
        let parents: [[Vec<u16>; 2]; 5] = [
            [(0..1091).map(|k| 3 + 2 * k).collect(), (0..65).map(|k| 2 * k).collect()],
            [vec![], vec![4096]],
            [vec![], vec![]],
            [(8000..8032).collect(), vec![]],
            [(200..233).collect(), (400..431).collect()],
        ];
        for r in 0..2 {
            let mut keys: Vec<u64> = Vec::new();
            for (parent, runs) in parents.iter().enumerate() {
                for &member in &runs[r] {
                    keys.push(pack.pack(&[parent as i128, i128::from(member)])?);
                }
            }
            let buf = Buffer::from_host(pool.clone(), &keys)?;
            // SAFETY: rows above are strictly increasing by (parent, member).
            unsafe { set.append_sorted(SortedBatch::from_sorted(buf, keys.len())?)?; }
        }
        let rhs = Layout::publish(&set, pack)?;
        assert_eq!(rhs.run_count(), 2);
        let view = rhs.view_on(&pool)?;
        let n = parents.len();
        let segments = n * rhs.run_count();
        let sources = Buffer::from_host(pool.clone(), &(0..n as u32).collect::<Vec<_>>())?;
        let offsets = Buffer::<u64>::zeroed(pool.clone(), n)?;
        let spans = Buffer::<u64>::zeroed(pool.clone(), 2 * segments)?;
        let fmap = Buffer::<u32>::zeroed(pool.clone(), n)?;
        let total = Buffer::<u64>::zeroed(pool.clone(), 1)?;
        let maxword = Buffer::<u32>::zeroed(pool.clone(), 1)?;
        let m = unsafe { union_project_kernels::load(pool.context())? };
        let stream = pool.stream();
        m.up_ranges(stream, &m.prepare_up_ranges::<u64>(LaunchConfig1D::new(1, 256, 0))?,
            view, sources.ptr(), n, std::ptr::null(), fmap.ptr(), spans.ptr(), offsets.ptr(), total.ptr(), maxword.ptr())?;
        let lengths = Buffer::<u32>::zeroed(pool.clone(), n)?;
        let fragments = Buffer::<u64>::zeroed(pool.clone(), rhs.len())?;
        let words = usize::from(*parents.iter().flatten().flatten().max().unwrap()) / 32 + 1;
        let marked = Buffer::<u32>::zeroed(pool.clone(), words)?;
        // Two spans in flight, then grid-stride across the remaining parents.
        m.up_fragments(stream, &m.prepare_up_fragments::<u64>(LaunchConfig1D::new(8, 128, 0))?,
            view, spans.ptr(), segments, offsets.ptr(), lengths.ptr(), fragments.ptr(), marked.ptr())?;
        let (lengths, offsets, fragments) = (lengths.to_host()?, offsets.to_host()?, fragments.to_host()?);
        let mut expected_marks = vec![0; words];
        for (parent, runs) in parents.iter().enumerate() {
            let mut expected = Vec::new();
            for window in runs.iter().flat_map(|run| run.chunks(32)) {
                for segment in window.chunk_by(|a, b| a / 32 == b / 32) {
                    let word = segment[0] / 32;
                    let mask = segment.iter().fold(0u32, |bits, member| bits | (1 << (member % 32)));
                    expected.push((u64::from(word) << 32) | u64::from(mask));
                    expected_marks[usize::from(word)] = 1;
                }
            }
            assert_eq!(lengths[parent] as usize, expected.len(), "length of parent {parent}");
            let start = offsets[parent] as usize;
            let mut actual = fragments[start..start + expected.len()].to_vec();
            // Reservations are unordered. Don't dedup or OR across windows.
            expected.sort_unstable();
            actual.sort_unstable();
            assert_eq!(actual, expected, "fragments of parent {parent}");
        }
        assert_eq!(marked.to_host()?, expected_marks);
        Ok(())
    }

    #[test]
    fn compact_and_fallback_unions_match_every_bitmap_word() -> Result<()> {
        const SOURCES: usize = 1057;
        const WIDTH: usize = SOURCES.div_ceil(32);
        const WORDS: usize = 557;
        let pool = Pool::new(0, 0, 0)?;
        let stream = pool.stream();
        let m = unsafe { union_project_kernels::load(pool.context())? };
        let cfg = |n: usize, block: u32| LaunchConfig1D::new(n.div_ceil(block as usize) as u32, block, 0);
        let mut offsets = vec![0u64; SOURCES];
        let mut lengths = vec![0u32; SOURCES];
        let mut fragments = Vec::new();
        // A missing window cannot hide behind another source: each source
        // contributes a different bit, and no word repeats within its list.
        let lists = [(0, 523), (2, 127), (31, 128), (32, 129), (63, 1), (96, 32), (1024, 33), (1056, 31)];
        for (bit, (source, len)) in lists.into_iter().enumerate() {
            offsets[source] = fragments.len() as u64;
            lengths[source] = len as u32;
            for j in 0..len {
                let word = (73 * j + source) % WORDS;
                fragments.push(((word as u64) << 32) | (1 << bit));
            }
        }
        let rows: [&[usize]; 6] = [
            &[0, 31, 1056], &[2, 31, 32, 1024], &[32, 63],
            &[0, 31, 1056], &[63, 96, 1024], &[32, 63],
        ];
        let mut expected = vec![0u32; rows.len() * WORDS];
        for (g, sources) in rows.iter().enumerate() {
            for &f in *sources {
                let first = offsets[f] as usize;
                for &fragment in &fragments[first..first + lengths[f] as usize] {
                    expected[g * WORDS + (fragment >> 32) as usize] |= fragment as u32;
                }
            }
        }
        let offsets = Buffer::from_host(pool.clone(), &offsets)?;
        let lengths = Buffer::from_host(pool.clone(), &lengths)?;
        let fragments = Buffer::from_host(pool.clone(), &fragments)?;
        // Raw group IDs are not compact ranks. Group 6 has only failed lookups.
        let group_map = [4u32, 1, 2, 5, 3, 6, 0];
        let mut edges = Vec::new();
        for f in 0..SOURCES {
            if f % 8 == 0 { edges.push(6u64 << 32); }
            for (raw, &rank) in group_map[..6].iter().enumerate() {
                if rows[(rank - 1) as usize].contains(&f) {
                    edges.push(((raw as u64) << 32) | (f as u64 + 1));
                }
            }
        }
        let n = edges.len();
        let edges = Buffer::from_host(pool.clone(), &edges)?;
        let gmap = Buffer::from_host(pool.clone(), &group_map)?;
        let jobs = Buffer::<u64>::zeroed(pool.clone(), n)?;
        for first in (0..rows.len()).step_by(4) {
            let gs = 4.min(rows.len() - first);
            let count = Buffer::<u32>::zeroed(pool.clone(), 1)?;
            let compact = Buffer::<u32>::zeroed(pool.clone(), gs * WORDS)?;
            let fallback = Buffer::<u32>::zeroed(pool.clone(), gs * WORDS)?;
            m.up_edge_jobs(stream, &m.prepare_up_edge_jobs(cfg(n, 128))?,
                edges.ptr(), n, gmap.ptr(), first, gs, jobs.ptr(), count.ptr())?;
            let refs: usize = rows[first..first + gs].iter().map(|row| row.len()).sum();
            assert_eq!(count.to_host()?[0] as usize, refs);
            m.up_take_edge_jobs(stream, &m.prepare_up_take_edge_jobs(cfg(256, 256))?,
                jobs.ptr(), count.ptr(), offsets.ptr(), lengths.ptr(), fragments.ptr(), WORDS, compact.ptr())?;
            m.up_union(stream, &m.prepare_up_union(cfg(256, 256))?,
                edges.ptr(), n, gmap.ptr(), offsets.ptr(), lengths.ptr(), fragments.ptr(),
                first, gs, WORDS, fallback.ptr(), std::ptr::null())?;
            let stripe = &expected[first * WORDS..(first + gs) * WORDS];
            assert_eq!(compact.to_host()?.as_slice(), stripe, "compact stripe {first}");
            assert_eq!(fallback.to_host()?.as_slice(), stripe, "fallback stripe {first}");
        }

        let members = Buffer::<u32>::zeroed(pool.clone(), rows.len() * WIDTH)?;
        m.up_members(stream, &m.prepare_up_members(cfg(n, 256))?, edges.ptr(), n, gmap.ptr(), WIDTH, members.ptr())?;
        // Each distinct row exactly once, in non-rank order. WIDTH=34 puts
        // sparse membership words on both sides of warp and CTA boundaries.
        let representatives = [4u32, 2, 1, 3];
        let reps = representatives.len();
        let catalog = Buffer::from_host(pool.clone(), &representatives)?;
        let count = Buffer::<u32>::zeroed(pool.clone(), 1)?;
        let compact = Buffer::<u32>::zeroed(pool.clone(), reps * WORDS)?;
        let fallback = Buffer::<u32>::zeroed(pool.clone(), reps * WORDS)?;
        m.up_rep_jobs(stream, &m.prepare_up_rep_jobs(cfg(reps * WIDTH, 128))?,
            members.ptr(), catalog.ptr(), reps, WIDTH, jobs.ptr(), count.ptr())?;
        let refs: usize = representatives.iter().map(|&g| rows[g as usize].len()).sum();
        assert_eq!(count.to_host()?[0] as usize, refs);
        m.up_take_rep_jobs(stream, &m.prepare_up_take_rep_jobs(cfg(128, 128))?,
            jobs.ptr(), count.ptr(), offsets.ptr(), lengths.ptr(), fragments.ptr(), WORDS, compact.ptr())?;
        m.up_union_reps(stream, &m.prepare_up_union_reps(cfg(256, 256))?,
            members.ptr(), catalog.ptr(), reps, WIDTH, offsets.ptr(), lengths.ptr(), fragments.ptr(), WORDS, fallback.ptr())?;
        let (compact, fallback) = (compact.to_host()?, fallback.to_host()?);
        for (r, g) in representatives.into_iter().enumerate() {
            let row = &expected[g as usize * WORDS..(g as usize + 1) * WORDS];
            assert_eq!(&compact[r * WORDS..(r + 1) * WORDS], row, "compact representative {r}");
            assert_eq!(&fallback[r * WORDS..(r + 1) * WORDS], row, "fallback representative {r}");
        }
        Ok(())
    }
}
