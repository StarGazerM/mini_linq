//! Device control for a resident SCC: exact-retry cut of counted candidate
//! bags, counted run reservation, admission, delta-slot publication and the
//! ratio-law FULL run table. Every decision reads device records; each
//! control kernel is one serialized thread, so records need no atomics.
//! The host only records these launches into a graph before SCC entry.
use super::abi::{Counted, ErrorRecord, Relation};
use super::{RunTable, Slab};
use crate::{runs, Pool, Result, Word};
use cuda_core::simt::{CudaStream, LaunchConfig};
use std::sync::Arc;

/// Grid of the counted merge: grid-stride over device lengths, sized once.
const MERGE_BLOCKS: u32 = 284;
const ONE: LaunchConfig = LaunchConfig { grid_dim: (1, 1, 1), block_dim: (1, 1, 1), shared_mem_bytes: 0 };

/// Loaded control and admission kernels for one context.
pub struct Control {
    module: kernels::LoadedModule,
    runs: runs::run_kernels::LoadedModule,
}

/// Device words one counted publication needs, all at stable addresses.
pub struct Publication<W: Word> {
    pub slot: *mut Relation,
    pub table: *mut RunTable<W>,
    /// The fresh run's record; its lease is reserved from the slab each round.
    pub run: *mut Counted,
    /// Pending ratio-law merge output.
    pub scratch: *mut Counted,
    /// Nonzero while the newest two runs violate the ratio law.
    pub merge: *mut u64,
    pub ratio: u64,
    pub id: u32,
}

impl Control {
    pub fn load(pool: &Arc<Pool>) -> Result<Self> {
        Ok(Self {
            module: kernels::load(pool.context())?,
            // SAFETY: the crate's own embedded generic admission module.
            runs: unsafe { runs::run_kernels::load(pool.context())? },
        })
    }

    /// The SCC's final root node: copy the live error record to the exit
    /// record after every loop has terminated.
    /// # Safety
    /// Both addresses are live records for every launch.
    pub unsafe fn seal(&self, s: &Arc<CudaStream>, error: *const ErrorRecord, exit: *mut ErrorRecord) -> Result<()> {
        // SAFETY: forwarded premise; one thread.
        Ok(unsafe { self.module.scc_seal(s, ONE, error, exit)? })
    }

    /// Clear the cursors of `bags` before their writers run.
    /// # Safety
    /// `bags` addresses `n` live records for the lifetime of every launch.
    pub unsafe fn bag_reset(&self, s: &Arc<CudaStream>, bags: *mut Counted, n: u32) -> Result<()> {
        // SAFETY: forwarded premise; one thread.
        Ok(unsafe { self.module.bag_reset(s, ONE, bags, n)? })
    }

    /// Device writer cut. On a capacity miss within the slab, swap in an
    /// exact (or 1.5x) lease, clear the cursor and set `retry`; on the final
    /// attempt, or when no exact lease fits, record a fatal error instead.
    /// # Safety
    /// Every pointer addresses a live record of its type for every launch;
    /// all writers of `bag` precede this launch on the same stream.
    pub unsafe fn bag_validate(
        &self, s: &Arc<CudaStream>, bag: *mut Counted, slab: &Slab, error: *mut ErrorRecord,
        retry: *mut u64, row_bytes: u64, id: u32, last: bool,
    ) -> Result<()> {
        // SAFETY: forwarded premise; one thread.
        Ok(unsafe { self.module.bag_validate(s, ONE, bag, slab.state(), error, retry, row_bytes, id, last as u32)? })
    }

    /// Admit a validated bag of at most `small_admission_rows::<W>()` keys
    /// into a fresh run reserved from the slab, then publish it as the delta
    /// and append it to FULL. Within the caller's scope; the ratio-law merge
    /// loop is its own WHILE node.
    /// # Safety
    /// As [`Self::bag_validate`] for `bag` and every record of `p`; the bag
    /// holds packed `W` keys in the FULL relation's column order.
    pub unsafe fn admit_publish<W: Word>(
        &self, scope: &super::Scope<'_>, bag: *const Counted, p: &Publication<W>, slab: &Slab,
        error: *mut ErrorRecord,
    ) -> Result<()> {
        let s = scope.stream();
        let bound = runs::small_admission_rows::<W>();
        let keys = runs::small_block_keys(bound);
        let config = LaunchConfig {
            grid_dim: (1, 1, 1),
            block_dim: (keys.min(runs::SMALL_BLOCK_THREADS) as u32, 1, 1),
            shared_mem_bytes: runs::small_shared_bytes::<W>(keys) as u32,
        };
        let grid = LaunchConfig { grid_dim: (MERGE_BLOCKS, 1, 1), block_dim: (256, 1, 1), shared_mem_bytes: 0 };
        // SAFETY: forwarded record premises. The admission is one block
        // within its launch bounds, and its shared size fits the static limit
        // for this word (`small_admission_rows`).
        unsafe {
            self.module.run_reserve(s, ONE, p.run, bag, slab.state(), error, size_of::<W>() as u64, p.id, bound as u64)?;
            self.runs.small_fresh_counted::<W>(s, config, bag, p.table.cast_const(), p.run, keys as u32)?;
            self.module.slot_publish(s, ONE, p.slot, p.run.cast_const(), error, p.id)?;
            self.module.table_append::<W>(s, ONE, p.table, p.run.cast_const(), p.merge, p.ratio, error, p.id)?;
        }
        let merge = scope.condition()?;
        scope.set(&merge, p.merge, std::ptr::null(), error)?;
        scope.while_loop(&merge, |body| {
            let s = body.stream();
            // SAFETY: as above.
            unsafe {
                self.module.merge_reserve::<W>(s, ONE, p.table.cast_const(), p.scratch, slab.state(), error, p.id)?;
                self.module.table_merge::<W>(s, grid, p.table.cast_const(), p.scratch.cast_const())?;
                self.module.merge_commit::<W>(s, ONE, p.table, p.scratch.cast_const(), p.merge, p.ratio, error)?;
            }
            body.set(&merge, p.merge, std::ptr::null(), error)
        })
    }
}

#[cuda_host::cuda_module]
pub(crate) mod kernels {
    use super::super::abi::{Counted, ErrorRecord, Failure, Relation, SlabState};
    use super::super::{RunTable, MAX_RUNS};
    use crate::{runs::RunView, Word};
    use cuda_device::{kernel, thread};

    const ALIGN: u64 = 256;

    #[inline(always)]
    unsafe fn fail(error: *mut ErrorRecord, code: u32, relation: u32, required: u64, available: u64) {
        unsafe {
            if (*error).code == 0 {
                *error = ErrorRecord { code, relation, required, available };
            }
        }
    }

    /// Serialized bump allocation; 0 when the request does not fit.
    #[inline(always)]
    unsafe fn alloc(slab: *mut SlabState, bytes: u64) -> u64 {
        unsafe {
            let s = &mut *slab;
            let start = (s.cursor + (ALIGN - 1)) / ALIGN * ALIGN;
            if bytes > s.bytes || start > s.bytes - bytes { return 0; }
            s.cursor = start + bytes;
            s.allocations += 1;
            s.base + start
        }
    }

    #[inline(always)]
    unsafe fn remaining(slab: *const SlabState) -> u64 {
        unsafe {
            let s = &*slab;
            let start = (s.cursor + (ALIGN - 1)) / ALIGN * ALIGN;
            if start > s.bytes { 0 } else { s.bytes - start }
        }
    }

    #[inline(always)]
    unsafe fn needs_merge<W: Word>(table: *const RunTable<W>, ratio: u64) -> bool {
        unsafe {
            let count = (*table).count as usize;
            let runs = core::ptr::addr_of!((*table).runs).cast::<RunView<W>>();
            count >= 2 && ((*runs.add(count - 2)).len as u64) / ratio < (*runs.add(count - 1)).len as u64
        }
    }

    /// The SCC's last root node: publish the exit record once, after every
    /// loop. The host reads only `exit`, after its single completion wait.
    #[kernel]
    pub fn scc_seal(error: *const ErrorRecord, exit: *mut ErrorRecord) {
        unsafe { *exit = *error; }
    }

    #[kernel]
    pub fn bag_reset(bags: *mut Counted, n: u32) {
        let mut i = 0;
        while i < n as usize {
            unsafe {
                let bag = &mut *bags.add(i);
                bag.live = 0;
                bag.aux = 0;
                bag.attempt = 0;
            }
            i += 1;
        }
    }

    #[kernel]
    pub fn bag_validate(
        bag: *mut Counted, slab: *mut SlabState, error: *mut ErrorRecord, retry: *mut u64,
        row_bytes: u64, id: u32, last: u32,
    ) {
        unsafe {
            *retry = 0;
            if (*error).code != 0 { return; }
            let b = &mut *bag;
            if b.status != 0 { fail(error, b.status, id, b.live, b.lease.capacity); return; }
            if b.live <= b.lease.capacity { return; }
            let required = b.live;
            if last != 0 { fail(error, Failure::NoCapacity as u32, id, required, b.lease.capacity); return; }
            // Slack only when it fits; an exact lease is the last resort.
            let mut rows = required + required / 2;
            let mut base = 0;
            if rows <= u64::MAX / row_bytes { base = alloc(slab, rows * row_bytes); }
            if base == 0 {
                rows = required;
                if rows <= u64::MAX / row_bytes { base = alloc(slab, rows * row_bytes); }
            }
            if base == 0 {
                fail(error, Failure::NoCapacity as u32, id, required, remaining(slab) / row_bytes);
                return;
            }
            b.lease.base = base;
            b.lease.capacity = rows;
            b.live = 0;
            b.attempt += 1;
            *retry = 1;
        }
    }

    /// Reserve the fresh run of a validated bag: `bag.live` rows, at most `bound`.
    #[kernel]
    pub fn run_reserve(
        run: *mut Counted, bag: *const Counted, slab: *mut SlabState, error: *mut ErrorRecord,
        row_bytes: u64, id: u32, bound: u64,
    ) {
        unsafe {
            let r = &mut *run;
            r.lease.base = 0;
            r.lease.capacity = 0;
            r.live = 0;
            r.aux = 0;
            r.status = 0;
            let n = (*bag).live;
            if (*error).code != 0 || n == 0 { return; }
            if n > bound { fail(error, Failure::BlockBound as u32, id, n, bound); return; }
            let base = alloc(slab, n * row_bytes);
            if base == 0 { fail(error, Failure::NoCapacity as u32, id, n, remaining(slab) / row_bytes); return; }
            r.lease.base = base;
            r.lease.capacity = n;
        }
    }

    /// Install the run as the relation's delta generation (stage-0 ABI).
    #[kernel]
    pub fn slot_publish(slot: *mut Relation, run: *const Counted, error: *mut ErrorRecord, id: u32) {
        unsafe {
            let s = &mut *slot;
            if (*error).code != 0 || s.status != 0 { return; }
            let r = &*run;
            if r.status != 0 { s.status = r.status; fail(error, r.status, id, r.live, r.lease.capacity); return; }
            if r.live > r.lease.capacity {
                s.status = Failure::NoCapacity as u32;
                fail(error, s.status, id, r.live, r.lease.capacity);
                return;
            }
            if s.generation == u64::MAX {
                s.status = Failure::ArithmeticOverflow as u32;
                fail(error, s.status, id, s.generation, u64::MAX);
                return;
            }
            s.lease = r.lease;
            s.live = r.live;
            s.generation += 1;
        }
    }

    #[kernel]
    pub fn table_append<W: Word>(
        table: *mut RunTable<W>, run: *const Counted, merge: *mut u64, ratio: u64,
        error: *mut ErrorRecord, id: u32,
    ) {
        unsafe {
            *merge = 0;
            let r = &*run;
            if (*error).code != 0 || r.live == 0 { return; }
            let count = (*table).count as usize;
            if count == MAX_RUNS { fail(error, Failure::RunTableFull as u32, id, count as u64 + 1, MAX_RUNS as u64); return; }
            let runs = core::ptr::addr_of_mut!((*table).runs).cast::<RunView<W>>();
            *runs.add(count) = RunView { ptr: r.lease.base as *const W, len: r.live as usize };
            (*table).count = count as u32 + 1;
            *merge = needs_merge(table, ratio) as u64;
        }
    }

    /// Reserve the merge of the newest two runs; `scratch.live` = merged rows.
    #[kernel]
    pub fn merge_reserve<W: Word>(
        table: *const RunTable<W>, scratch: *mut Counted, slab: *mut SlabState, error: *mut ErrorRecord, id: u32,
    ) {
        unsafe {
            let s = &mut *scratch;
            s.live = 0;
            s.lease.capacity = 0;
            if (*error).code != 0 { return; }
            let count = (*table).count as usize;
            let runs = core::ptr::addr_of!((*table).runs).cast::<RunView<W>>();
            let rows = ((*runs.add(count - 2)).len + (*runs.add(count - 1)).len) as u64;
            let row_bytes = core::mem::size_of::<W>() as u64;
            let base = alloc(slab, rows * row_bytes);
            if base == 0 { fail(error, Failure::NoCapacity as u32, id, rows, remaining(slab) / row_bytes); return; }
            s.lease.base = base;
            s.lease.capacity = rows;
            s.live = rows;
        }
    }

    #[inline(always)]
    unsafe fn rank<W: Word>(run: RunView<W>, key: W) -> usize {
        let (mut lo, mut hi) = (0, run.len);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if unsafe { (*run.ptr.add(mid)).compare(&key).is_lt() } { lo = mid + 1; } else { hi = mid; }
        }
        lo
    }

    /// Merge two disjoint sorted runs by rank; lengths come from the table.
    #[kernel]
    pub fn table_merge<W: Word>(table: *const RunTable<W>, scratch: *const Counted) {
        unsafe {
            let total = (*scratch).live as usize;
            if total == 0 { return; }
            let count = (*table).count as usize;
            let runs = core::ptr::addr_of!((*table).runs).cast::<RunView<W>>();
            let (a, b) = (*runs.add(count - 2), *runs.add(count - 1));
            let out = (*scratch).lease.base as *mut W;
            let stride = thread::gridDim_x() as usize * thread::blockDim_x() as usize;
            let mut i = (thread::blockIdx_x() * thread::blockDim_x() + thread::threadIdx_x()) as usize;
            while i < total {
                if i < a.len {
                    let key = *a.ptr.add(i);
                    *out.add(i + rank(b, key)) = key;
                } else {
                    let key = *b.ptr.add(i - a.len);
                    *out.add(i - a.len + rank(a, key)) = key;
                }
                i += stride;
            }
        }
    }

    #[kernel]
    pub fn merge_commit<W: Word>(
        table: *mut RunTable<W>, scratch: *const Counted, merge: *mut u64, ratio: u64, error: *mut ErrorRecord,
    ) {
        unsafe {
            *merge = 0;
            let s = &*scratch;
            if (*error).code != 0 || s.live == 0 { return; }
            let count = (*table).count as usize;
            let runs = core::ptr::addr_of_mut!((*table).runs).cast::<RunView<W>>();
            *runs.add(count - 2) = RunView { ptr: s.lease.base as *const W, len: s.live as usize };
            (*table).count = count as u32 - 1;
            *merge = needs_merge(table, ratio) as u64;
        }
    }
}
