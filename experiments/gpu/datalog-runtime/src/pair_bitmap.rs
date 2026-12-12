//! Exact membership cache for a large monotone set of packed pairs. The
//! committed runs remain authoritative; this index can always be discarded.
use crate::{Buffer, Packing, Pool, Result};
use cuda_core::{DeviceCopy, IntoResult, LaunchConfig1D};
use std::sync::{Arc, OnceLock, atomic::{AtomicBool, AtomicU32, Ordering}};

// Only contend for this extra memory once a large *admission* actually occurs.
const MIN_COMMITTED: usize = 1 << 24;
const MIN_QUERY: usize = 1 << 19;
const MAX_RANKS: u32 = 1 << 16;
const LEAF: u32 = 2048;
const MAX_BYTES: usize = 2 << 30;
const EXHAUSTED: u32 = 1;
const OUT_OF_RANGE: u32 = 2;
static IN_USE: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
thread_local! { pub(crate) static UPDATE_BATCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
#[cfg(test)]
pub(crate) static TEST_LEASE: std::sync::Mutex<()> = std::sync::Mutex::new(());
struct Lease;
impl Drop for Lease {
    fn drop(&mut self) { IN_USE.store(false, Ordering::Release); }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Shape { shift: u32, major: u32, minor: u32, ranks: u32, pages: u32 }
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct View {
    s: Shape,
    rank: *mut u32, // major code -> dense rank + 1
    dir: *mut u32,  // (rank / LEAF, minor code) -> bitmap page + 1
    bits: *mut u32,
    meta: *mut u32, // next rank, next page, overflow
}
// SAFETY: all pointers refer to same-stream buffers owned by Index.
unsafe impl DeviceCopy for View {}

#[derive(Default)]
pub(crate) struct Cache {
    // Most-significant and least-significant packed widths, in index order.
    plan: OnceLock<Option<(u32, u32)>>,
    attempted: bool,
    pub(crate) index: Option<Box<Index>>,
}
impl Cache {
    pub(crate) fn consider(&self, committed: impl FnOnce() -> usize, query: usize, packing: &Packing, order: Option<&[usize]>) {
        if query < MIN_QUERY || self.plan.get().is_some() || committed() < MIN_COMMITTED {
            return;
        }
        self.plan.get_or_init(|| {
            let mut widths = packing.widths();
            if widths.len() != 2 {
                return None;
            }
            let (a, b) = (widths.next()?, widths.next()?);
            let (a, b) = match order {
                None | Some([0, 1]) => (a, b),
                Some([1, 0]) => (b, a),
                _ => return None,
            };
            if a > 32 || b > 32 { return None; }
            Some((a, b))
        });
    }
    pub(crate) fn update_needed(&self) -> bool {
        self.index.is_some() || !self.attempted && self.plan.get().is_some_and(Option::is_some)
    }
    pub(crate) fn build<I>(&mut self, pool: &Arc<Pool>, runs: I) -> Result<Option<Box<Index>>>
    where I: Iterator<Item = (*const u64, usize)> + Clone {
        self.attempted = true;
        let Some((high, shift)) = self.plan.get().copied().flatten() else { return Ok(None); };
        if IN_USE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return Ok(None);
        }
        let lease = Lease;
        pool.context().bind_to_thread()?;
        let (mut free, mut total) = (0, 0);
        unsafe { cuda_core::sys::cuMemGetInfo_v2(&mut free, &mut total).result()?; }
        // Leave at least 3/4 of currently free VRAM and 15/16 of the card for
        // relation data and scratch. A process-wide lease caps simultaneous caches.
        let budget = MAX_BYTES.min(total / 16).min(free / 4);
        let module = unsafe { kernels::load(pool.context())? };
        let bounds = Buffer::<u32>::zeroed(pool.clone(), 2)?;
        for (keys, len) in runs.clone() {
            if len == 0 { continue; }
            let cfg = LaunchConfig1D::new(len.div_ceil(256).min(1024) as u32, 256, 0);
            module.code_maxima(pool.stream(), &module.prepare_code_maxima(cfg)?, keys, len, shift, bounds.ptr())?;
        }
        let max = bounds.to_host()?;
        let Some(s) = Shape::for_codes(high, shift, [max[0], max[1]], budget) else { return Ok(None); };
        let index = Box::new(Index::new(pool, s, Some(lease), module)?);
        for (keys, len) in runs {
            index.insert(keys, len)?;
        }
        Ok(Some(index))
    }
}

impl Shape {
    fn for_codes(high: u32, shift: u32, max: [u32; 2], budget: usize) -> Option<Self> {
        // Leave geometric room for a growing domain. If even that headroom
        // would disqualify the cache, try just the measured extent.
        let extent = |last: u32, bits: u32, grow: bool| {
            let n = last as u64 + 1;
            (n + if grow { n / 8 } else { 0 }).min(1u64 << bits).min(u32::MAX as u64) as u32
        };
        if max.contains(&u32::MAX) { return None; } // raw-code table alone would exceed MAX_BYTES
        for grow in [true, false] {
            let major = extent(max[0], high, grow);
            let minor = extent(max[1], shift, grow);
            let ranks = major.min(MAX_RANKS);
            let entries = ranks.div_ceil(LEAF) as usize * minor as usize;
            let fixed = 4 * (major as usize + entries + 3);
            let pages = (budget.saturating_sub(fixed) / (LEAF as usize / 8)).min(entries);
            if pages >= entries.min(1 << 19) {
                return Some(Self { shift, major, minor, ranks, pages: pages as u32 });
            }
        }
        None
    }
}

pub(crate) struct Index {
    shape: Shape,
    rank: Buffer<u32>,
    dir: Buffer<u32>,
    bits: Buffer<u32>,
    meta: Buffer<u32>,
    // Updated only from a status word sampled along with an existing admission
    // count. A pending count group can retain this word, never the device index.
    pub(crate) observed: Arc<AtomicU32>,
    module: kernels::LoadedModule,
    _lease: Option<Lease>,
}
impl Index {
    #[cfg(test)]
    pub(crate) fn tiny(pool: &Arc<Pool>) -> Result<Box<Self>> {
        Ok(Box::new(Self::new(pool, Shape { shift: 8, major: 8, minor: 8, ranks: 2, pages: 2 }, None, unsafe { kernels::load(pool.context())? })?))
    }
    fn new(pool: &Arc<Pool>, s: Shape, lease: Option<Lease>, module: kernels::LoadedModule) -> Result<Self> {
        Ok(Self {
            shape: s,
            rank: Buffer::zeroed(pool.clone(), s.major as usize)?,
            dir: Buffer::zeroed(pool.clone(), s.ranks.div_ceil(LEAF) as usize * s.minor as usize)?,
            bits: Buffer::zeroed(pool.clone(), s.pages as usize * (LEAF / 32) as usize)?,
            meta: Buffer::zeroed(pool.clone(), 3)?,
            observed: Arc::new(AtomicU32::new(0)),
            module,
            _lease: lease,
        })
    }
    fn view(&self) -> View {
        View { s: self.shape, rank: self.rank.ptr(), dir: self.dir.ptr(), bits: self.bits.ptr(), meta: self.meta.ptr() }
    }
    pub(crate) fn bytes(&self) -> usize {
        self.rank.bytes() + self.dir.bytes() + self.bits.bytes() + self.meta.bytes()
    }
    pub(crate) fn insert(&self, keys: *const u64, n: usize) -> Result<()> {
        for off in (0..n).step_by(u32::MAX as usize) {
            #[cfg(test)]
            UPDATE_BATCHES.set(UPDATE_BATCHES.get() + 1);
            let count = (n - off).min(u32::MAX as usize) as u32;
            let keys = keys.wrapping_add(off);
            let cfg = || LaunchConfig1D::new(count.div_ceil(256), 256, 0);
            let stream = self.meta.pool().stream();
            self.module.pair_ranks(stream, &self.module.prepare_pair_ranks(cfg())?, keys, count, self.view())?;
            self.module.pair_pages(stream, &self.module.prepare_pair_pages(cfg())?, keys, count, self.view())?;
            self.module.pair_insert(stream, &self.module.prepare_pair_insert(cfg())?, keys, count, self.view())?;
        }
        Ok(())
    }
    pub(crate) fn status(&self) -> u32 { self.observed.load(Ordering::Relaxed) }
    pub(crate) fn outgrew_domain(status: u32) -> bool { status == OUT_OF_RANGE }

    /// Until the next count observation the host may not know of an overflow.
    /// The stream-ordered device flag is authoritative: search the runs if set.
    /// A non-null `heads` word marks `keys` sorted with duplicates: only the
    /// first of each equal run is flagged, and their number is added to it.
    pub(crate) fn absent(&self, keys: *const u64, n: usize, flags: *mut u32,
        runs: *const crate::runs::RunView<u64>, count_runs: u32, heads: *mut u64, status: *mut u64) -> Result<()> {
        for off in (0..n).step_by(u32::MAX as usize) {
            let count = (n - off).min(u32::MAX as usize) as u32;
            let cfg = LaunchConfig1D::new(count.div_ceil(256), 256, 0);
            self.module.pair_absent(self.meta.pool().stream(), &self.module.prepare_pair_absent(cfg)?,
                keys.wrapping_add(off), count, off as u64, heads, self.view(), runs, count_runs, flags.wrapping_add(off), status)?;
        }
        Ok(())
    }
}

#[cuda_device::cuda_module]
pub mod kernels {
    use super::*;
    use cuda_device::{atomic::{AtomicOrdering::Relaxed, DeviceAtomicU32, DeviceAtomicU64}, device, kernel, launch_bounds, launch_contract, thread, warp};

    #[device]
    fn tid() -> usize { (thread::blockIdx_x() * 256 + thread::threadIdx_x()) as usize }

    #[device]
    unsafe fn overflow(t: View, reason: u32) {
        unsafe { DeviceAtomicU32::from_ptr(t.meta.add(2)) }.fetch_or(reason, Relaxed);
    }

    // Once per cache build, not once per query. Runs are sorted by major;
    // only the minor maximum requires scanning them.
    #[kernel] #[launch_bounds(256)] #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn code_maxima(keys: *const u64, n: usize, shift: u32, max: *mut u32) {
        let mut i = tid();
        let stride = (thread::gridDim_x() * 256) as usize;
        let mask = (1u64 << shift) - 1;
        unsafe {
            if i == 0 {
                DeviceAtomicU32::from_ptr(max).fetch_max((*keys.add(n - 1) >> shift) as u32, Relaxed);
            }
            let mut low = 0u32;
            while i < n {
                low = low.max((*keys.add(i) & mask) as u32);
                i += stride;
            }
            let mut step = 16;
            while step != 0 {
                low = low.max(warp::shuffle_xor_u64(low as u64, step) as u32);
                step /= 2;
            }
            if warp::lane_id() == 0 { DeviceAtomicU32::from_ptr(max.add(1)).fetch_max(low, Relaxed); }
        }
    }

    #[device]
    unsafe fn location(key: u64, t: View) -> Option<(usize, u32)> {
        let hi = key >> t.s.shift;
        let lo = key & ((1u64 << t.s.shift) - 1);
        if hi >= t.s.major as u64 || lo >= t.s.minor as u64 { return None; }
        let rank = unsafe { *t.rank.add(hi as usize) };
        if rank == 0 { return None; }
        let bit = rank - 1;
        Some(((bit / LEAF * t.s.minor + lo as u32) as usize, bit % LEAF))
    }
    #[kernel] #[launch_bounds(256)] #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn pair_ranks(keys: *const u64, n: u32, t: View) {
        let i = tid();
        if i >= n as usize { return; }
        // Sorted input: only the start of each high-code group assigns a rank.
        unsafe {
            // A plain load: after overflow this only skips useless work, and
            // an atomic load of one word per thread serializes in L2.
            if *t.meta.add(2) != 0 { return; }
            let hi = *keys.add(i) >> t.s.shift;
            if i != 0 && *keys.add(i - 1) >> t.s.shift == hi { return; }
            if hi >= t.s.major as u64 { overflow(t, OUT_OF_RANGE); return; }
            let p = t.rank.add(hi as usize);
            if *p == 0 {
                let rank = DeviceAtomicU32::from_ptr(t.meta).fetch_add(1, Relaxed);
                if rank < t.s.ranks { *p = rank + 1; } else { overflow(t, EXHAUSTED); }
            }
        }
    }
    #[kernel] #[launch_bounds(256)] #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn pair_pages(keys: *const u64, n: u32, t: View) {
        let i = tid();
        if i >= n as usize { return; }
        unsafe {
            if *t.meta.add(2) != 0 { return; }
            let Some((slot, _)) = location(*keys.add(i), t) else { overflow(t, OUT_OF_RANGE); return; };
            let p = DeviceAtomicU32::from_ptr(t.dir.add(slot));
            // The winner allocates. No other thread waits for it: the next
            // stream-ordered kernel sees all completed page assignments.
            if p.load(Relaxed) == 0 && p.compare_exchange(0, u32::MAX, Relaxed, Relaxed).is_ok() {
                let page = DeviceAtomicU32::from_ptr(t.meta.add(1)).fetch_add(1, Relaxed);
                if page < t.s.pages { p.store(page + 1, Relaxed); } else { overflow(t, EXHAUSTED); }
            }
        }
    }
    #[device]
    unsafe fn word(key: u64, t: View) -> Option<(*mut u32, u32)> {
        let (slot, bit) = unsafe { location(key, t) }?;
        let page = unsafe { *t.dir.add(slot) };
        if page == 0 || page > t.s.pages { return None; }
        Some((unsafe { t.bits.add(((page - 1) * (LEAF / 32) + bit / 32) as usize) }, 1 << (bit % 32)))
    }
    #[kernel] #[launch_bounds(256)] #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn pair_insert(keys: *const u64, n: u32, t: View) {
        let i = tid();
        if i < n as usize {
            unsafe {
                if *t.meta.add(2) != 0 { return; }
                if let Some((p, mask)) = word(*keys.add(i), t) {
                    DeviceAtomicU32::from_ptr(p).fetch_or(mask, Relaxed);
                }
            }
        }
    }
    #[kernel] #[launch_bounds(256)] #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn pair_absent(keys: *const u64, n: u32, first: u64, heads: *mut u64, t: View,
        runs: *const crate::runs::RunView<u64>, count: u32, flags: *mut u32, status: *mut u64) {
        let i = tid();
        let mut head = false;
        if i < n as usize {
            unsafe {
                let overflow = *t.meta.add(2);
                if i == 0 && !status.is_null() { *status = overflow as u64; }
                let key = *keys.add(i);
                // Sorted occurrences: only the first of an equal run is a key.
                head = heads.is_null() || first + i as u64 == 0 || *keys.add(i).wrapping_sub(1) != key;
                // A repeated occurrence is never flagged; only a key is looked up.
                let mut found = !head;
                if head && overflow == 0 {
                    if let Some((p, mask)) = word(key, t) { found = *p & mask != 0; }
                } else if head {
                    for r in 0..count as usize {
                        let view = &*runs.add(r);
                        let mut lo = 0;
                        let mut hi = view.len;
                        while lo < hi {
                            let mid = lo + (hi - lo) / 2;
                            if *view.ptr.add(mid) < key { lo = mid + 1; } else { hi = mid; }
                        }
                        if lo < view.len && *view.ptr.add(lo) == key { found = true; break; }
                    }
                }
                *flags.add(i) = (!found) as u32;
            }
        }
        // Every lane of the block reaches here: one atomic per warp.
        if !heads.is_null() {
            let distinct = warp::ballot_sync(u32::MAX, head).count_ones();
            if warp::lane_id() == 0 && distinct != 0 {
                unsafe { DeviceAtomicU64::from_ptr(heads) }.fetch_add(distinct as u64, Relaxed);
            }
        }
    }
}
