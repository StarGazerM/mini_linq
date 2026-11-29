//! Physical operators for RoundShared: exact, snapshot-keyed hash ranges and
//! bounded, replayable witness materialization. No host tuple materialization.
use crate::{Buffer, CandidateArena, CandidateBatch, Packing, Pool, RadixLayout, RadixLayoutView, Result, Word};
use crate::radix_run::device::{decode_key, run};
use cuda_device::{atomic::{AtomicOrdering::Relaxed, DeviceAtomicU32}, device, thread};
use std::sync::Arc;

#[repr(C)]
#[derive(Copy, Clone)]
pub struct Directory { pub heads: *mut u32, pub rows: *mut u32, pub mask: u32 }
unsafe impl cuda_core::DeviceCopy for Directory {}

// Hash one to three leading columns. The caller must compare *all* keys in a bucket.
#[device]
pub fn shared_hash(a: u32, b: u32, c: u32, n: u32) -> u32 {
    if n == 1 { a } else { (a.wrapping_mul(0x9e3779b1) ^ b.wrapping_mul(0x85ebca77) ^ c.wrapping_mul(0xc2b2ae3d)).wrapping_mul(0x27d4eb2d) }
}
#[device]
pub fn shared_tid() -> usize { (thread::blockIdx_x() * 256 + thread::threadIdx_x()) as usize }
#[device]
pub fn shared_stride() -> usize { thread::gridDim_x() as usize * 256 }

#[cuda_device::cuda_module]
mod shared_directory_kernels {
    use super::*;
    use cuda_device::{kernel, launch_bounds, launch_contract};
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain=1,block=(256,1,1))]
    pub fn round_shared_build<W: Word + Copy>(view: RadixLayoutView<W,u64>, width: u32, keys: u32, dir: Directory) { unsafe {
        let mut offset = 0;
        let mut r = 0;
        while r < view.keys.run_count {
            let n = run(view.keys,r).keys_len as usize;
            let mut i = shared_tid();
            while i < n {
                let row = dir.rows.add((offset+i)*(width as usize+1));
                let mut col = 0;
                while col < width {
                    *row.add(1+col as usize) = decode_key(view,r,i as u64,col) as u32;
                    col += 1;
                }
                let b = if keys >= 2 { *row.add(2) } else { 0 };
                let c = if keys >= 3 { *row.add(3) } else { 0 };
                let hash = shared_hash(*row.add(1),b,c,keys);
                *row = DeviceAtomicU32::from_ptr(dir.heads.add((hash & dir.mask) as usize)).swap((offset+i+1) as u32, Relaxed);
                i += shared_stride();
            }
            offset += n;
            r += 1;
        }
    }}
}

pub fn grid(n: usize) -> cuda_core::LaunchConfig1D {
    cuda_core::LaunchConfig1D::new(n.div_ceil(256).clamp(1,65535) as u32, 256, 0)
}

/// Descriptor capacity of the split prefix launch pair; ranges beyond it stay
/// inline in the root thread, so the bound affects balance, never results.
pub const SPLIT_DESCRIPTORS: usize = 1 << 16;
/// Grid of the children launch: its size is a device count, so cover the
/// chip (142 SMs x 4 blocks) and stride; an empty launch exits at once.
pub fn spread_grid() -> cuda_core::LaunchConfig1D {
    cuda_core::LaunchConfig1D::new(568, 256, 0)
}

struct Index { snapshot: u64, packing: Packing, keys: u32, heads: Buffer<u32>, rows: Buffer<u32> }
pub struct Directories(shared_directory_kernels::LoadedModule);
impl Directories {
    pub fn new(pool: &Pool) -> Result<Self> { Ok(Self(unsafe { shared_directory_kernels::load(pool.context())? })) }
}
/// One checked source/layout/key shape, scoped to the component and its stream.
#[derive(Default)]
pub struct IndexSlot(Option<Index>);
impl IndexSlot {
    pub fn get<K,W: Word + Copy + 'static>(&mut self, directories: &Directories, pool: &Arc<Pool>, src: &RadixLayout<K,(),W,u64,()>, keys: u32) -> Result<Directory> {
        let width = u32::try_from(src.packing().len())?;
        if keys == 0 || keys > width.min(3) { return Err("invalid shared directory key".into()); }
        let view = src.view_on(pool)?;
        if self.0.as_ref().is_none_or(|i| i.snapshot != src.snapshot_id() || i.keys != keys
            || &i.packing != src.packing() || !Arc::ptr_eq(i.heads.pool(), pool)) {
            let n = u32::try_from(src.len()).map_err(|_| "shared directory position overflow")? as usize;
            let heads = Buffer::zeroed(pool.clone(), n.max(1).next_power_of_two())?;
            let rows = unsafe { Buffer::uninitialized(pool.clone(), n.checked_mul(width as usize+1).ok_or("shared directory size overflow")?)? };
            if n != 0 {
                let dir = Directory {heads: heads.ptr(), rows: rows.ptr(), mask: (heads.len()-1) as u32};
                let module = &directories.0;
                module.round_shared_build(pool.stream(), &module.prepare_round_shared_build::<W>(grid(n))?, view, width, keys, dir)?;
            }
            self.0 = Some(Index {snapshot:src.snapshot_id(), packing:src.packing().clone(), keys, heads, rows});
        }
        let i = self.0.as_ref().unwrap();
        Ok(Directory {heads:i.heads.ptr(), rows:i.rows.ptr(), mask:(i.heads.len()-1) as u32})
    }
}

// The immediate printer ABI requires a host length. Keep its boundary
// explicit: grouped projections use their cut's device cursor instead.
fn publication_count(counter: &Buffer<u64>) -> Result<usize> {
    let n = counter.to_host()?[0];
    crate::record_readback();
    Ok(u32::try_from(n).map_err(|_| "shared candidate position overflow")? as usize)
}

pub struct Witnesses { rows: Buffer<u32>, pub len: usize }
impl Witnesses {
    /// Device pointer; only `len` witness tuples are initialized.
    pub fn ptr(&self) -> *const u32 { self.rows.ptr() }
}
/// The same byte-budgeted last/high-water policy as a candidate arena. A
/// large round followed by an empty one must not forget *all* useful history.
#[derive(Default)]
pub struct WitnessHint(crate::arena::HoleCounts);
/// # Safety
/// The launcher must use `pool`'s stream, count all witnesses, and initialize
/// every in-capacity witness (exactly `width` words) without writing past it.
/// Replay enumerates the same immutable input snapshots and multiplicities.
pub unsafe fn materialize(pool: &Arc<Pool>, width: usize, hint: &mut WitnessHint, empty: bool, mut launch: impl FnMut(*mut u32, u64, *mut u64) -> Result<()>) -> Result<Witnesses> {
    let row_bytes = width.max(1).checked_mul(4).ok_or("shared witness width overflow")?;
    let capacity = if empty { 0 } else { hint.0.hint(row_bytes) };
    let allocate = |n: usize| unsafe { Buffer::uninitialized(pool.clone(),
        n.checked_mul(width).ok_or("shared witness size overflow")?) };
    let mut rows = allocate(capacity)?;
    let n = if empty { 0 } else {
        let cursor = Buffer::zeroed(pool.clone(), 1)?;
        launch(rows.ptr(), capacity as u64, cursor.ptr())?;
        let n = publication_count(&cursor)?;
        if n > capacity {
            drop(rows);
            rows = allocate(n)?;
            let replay = Buffer::zeroed(pool.clone(), 1)?;
            launch(rows.ptr(), n as u64, replay.ptr())?;
        }
        n
    };
    hint.0.record(n);
    Ok(Witnesses { rows, len: n })
}

/// A projection without joins has one output per witness; only a variable
/// cardinality suffix needs a cursor/readback. Short leases are never published.
/// # Safety
/// The launcher must write `packing` on the arena stream, respect `cap`,
/// and initialize the entire validated prefix: exactly `n` rows when direct,
/// otherwise as many as its complete cursor reports (up to capacity). A
/// capacity replay reads the exact same validated witnesses and suffix inputs.
pub unsafe fn project(arena: &mut CandidateArena, packing: &Packing, n: usize, direct: bool, mut launch: impl FnMut(*mut u64, u64, *mut u64) -> Result<()>) -> Result<CandidateBatch> {
    let cap = if direct || n == 0 { n } else { arena.capacity_hint(packing) };
    let mut lease = arena.reserve(packing.clone(), cap)?;
    let rows = if n == 0 { 0 } else if direct {
        launch(lease.buffer().ptr(), lease.capacity() as u64, std::ptr::null_mut())?;
        n
    } else {
        let cursor = Buffer::zeroed(arena.pool().clone(), 1)?;
        launch(lease.buffer().ptr(), lease.capacity() as u64, cursor.ptr())?;
        let rows = publication_count(&cursor)?;
        if rows > lease.capacity() {
            drop(lease);
            lease = arena.reserve(packing.clone(), rows)?;
            let replay = Buffer::zeroed(arena.pool().clone(), 1)?;
            launch(lease.buffer().ptr(), lease.capacity() as u64, replay.ptr())?;
        }
        rows
    };
    arena.record_count(rows);
    unsafe { lease.finish(rows, vec![]) }
}

// The first attempt may use the current driver extent as a small bootstrap
// hint, never as an output bound. Beyond this, only observed counts determine
// growth. The full count survives every bounded write.
const BOOTSTRAP_BYTES: usize = 64 << 10;

fn shared_position(words: &[u32], slot: usize) -> Result<usize> {
    // CUDA writes a native little-endian u64. A nonzero upper word cannot
    // address a candidate; it is an error, not a request for a partial bag.
    if words[2 * slot + 1] != 0 { return Err("shared candidate position overflow".into()); }
    Ok(words[2 * slot] as usize)
}

/// One epoch's unpublished prefix. On an output-only retry the validated
/// witnesses stay leased; the retired device cursor may already be cleared.
#[derive(Default)]
pub struct WitnessAttempt {
    rows: Option<Buffer<u32>>,
    capacity: usize,
    live: Option<usize>,
}

impl WitnessAttempt {
    /// # Safety
    /// As in `materialize`: on this pool stream the producer counts all rows
    /// in the dedicated zeroed slot, writing every in-capacity tuple.
    pub unsafe fn launch(&mut self, pool: &Arc<Pool>, group: &crate::EpochCut, slot: usize,
        width: usize, roots: usize, hint: &mut WitnessHint,
        launch: impl FnOnce(*mut u32, u64, *mut u64) -> Result<()>,
    ) -> Result<()> {
        if self.rows.is_some() { return Ok(()); }
        let row_bytes = width.max(1).checked_mul(4).ok_or("shared witness width overflow")?;
        if roots == 0 {
            self.live = Some(0);
            hint.0.record(0);
        } else if self.capacity == 0 {
            self.capacity = hint.0.hint(row_bytes).min(u32::MAX as usize)
                .max(roots.min(BOOTSTRAP_BYTES / row_bytes));
        }
        let rows = unsafe { Buffer::uninitialized(pool.clone(),
            self.capacity.checked_mul(width).ok_or("shared witness size overflow")?)? };
        if roots != 0 { launch(rows.ptr(), self.capacity as u64, group.shared_cursor(slot, pool)?)?; }
        self.rows = Some(rows);
        Ok(())
    }

    /// Called before checking any of this prefix's projections.
    pub fn observe(&mut self, words: &[u32], slot: usize, hint: &mut WitnessHint) -> Result<()> {
        if self.live.is_none() {
            let n = shared_position(words, slot)?;
            if n > self.capacity {
                self.rows = None;
                self.capacity = n;
            } else {
                self.live = Some(n);
                hint.0.record(n);
            }
        }
        Ok(())
    }
}

/// An unpublished independent output lease. Direct projections share their
/// witness count; variable-cardinality suffixes own a separate cursor pair.
#[derive(Default)]
pub struct ProjectionAttempt {
    lease: Option<crate::CandidateLease>,
    required: usize,
    live: Option<usize>,
}

impl ProjectionAttempt {
    /// # Safety
    /// On the arena stream the projector must read the witness cursor before
    /// touching rows (or use `extent` when null), reject a count above extent,
    /// and never write beyond the output capacity. Direct projections write
    /// one row per witness; suffixes count all matches in their own slot.
    pub unsafe fn launch(&mut self, arena: &mut CandidateArena, packing: &Packing,
        group: &crate::EpochCut, witnesses: &WitnessAttempt, prefix_slot: usize,
        suffix_slot: Option<usize>,
        launch: impl FnOnce(*const u32, usize, *const u64, *mut u64, u64, *mut u64) -> Result<()>,
    ) -> Result<()> {
        if self.live.is_some() { return Ok(()); }
        let extent = witnesses.live.unwrap_or(witnesses.capacity);
        let cap = if suffix_slot.is_none() { extent } else if self.required != 0 {
            self.required
        } else if extent == 0 { 0 } else {
            arena.capacity_hint(packing).min(u32::MAX as usize)
                .max(extent.min(BOOTSTRAP_BYTES / size_of::<u64>()))
        };
        if self.lease.as_ref().is_none_or(|l| l.capacity() < cap) {
            self.lease = None; // allow the pool to reuse/discard a failed lease
            self.lease = Some(arena.reserve(packing.clone(), cap)?);
        }
        if witnesses.live == Some(0) {
            self.live = Some(0);
        } else if extent != 0 {
            let read = if witnesses.live.is_some() { std::ptr::null() }
                else { group.shared_cursor(prefix_slot, arena.pool())? as *const u64 };
            let write = match suffix_slot {
                Some(slot) => group.shared_cursor(slot, arena.pool())?,
                None => std::ptr::null_mut(),
            };
            let rows = witnesses.rows.as_ref().ok_or("missing shared witness lease")?;
            let lease = self.lease.as_ref().unwrap();
            launch(rows.ptr(), extent, read, lease.buffer().ptr(), lease.capacity() as u64, write)?;
        }
        Ok(())
    }

    pub fn pending(&self) -> bool { self.live.is_none() }

    pub fn observe(&mut self, words: &[u32], witnesses: &WitnessAttempt, suffix_slot: Option<usize>) -> Result<()> {
        // A failed prefix gated *every* downstream projection. None of their
        // apparently empty cursors can validate a batch on this attempt.
        let Some(n) = witnesses.live else { return Ok(()) };
        if self.live.is_none() {
            let n = if let Some(slot) = suffix_slot { shared_position(words, slot)? } else { n };
            let lease = self.lease.as_ref().ok_or("missing shared projection lease")?;
            if n > lease.capacity() {
                self.lease = None;
                self.required = n;
            } else {
                self.live = Some(n);
            }
        }
        Ok(())
    }

    /// # Safety
    /// `observe` used the snapshot after this producer and its particular
    /// prefix, on the same stream. No outstanding writer may use the lease.
    pub unsafe fn finish(self, arena: &mut CandidateArena) -> Result<CandidateBatch> {
        let n = self.live.ok_or("unchecked shared projection")?;
        let lease = self.lease.ok_or("missing shared projection lease")?;
        arena.record_count(n);
        unsafe { lease.finish(n, vec![]) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_witness_prefix_cannot_validate_an_empty_suffix() -> Result<()> {
        let mut hint = WitnessHint::default();
        let mut witnesses = WitnessAttempt { rows: None, capacity: 7, live: None };
        let mut projection = ProjectionAttempt::default();
        let words = [8, 0, 0, 0];
        witnesses.observe(&words, 0, &mut hint)?;
        projection.observe(&words, &witnesses, Some(1))?;
        assert!(projection.pending());
        assert_eq!((witnesses.capacity, witnesses.live), (8, None));
        Ok(())
    }

    #[test]
    fn accepted_witnesses_ignore_retired_cursor_on_suffix_retry() -> Result<()> {
        let mut hint = WitnessHint::default();
        let mut witnesses = WitnessAttempt { rows: None, capacity: 8, live: None };
        witnesses.observe(&[7,0], 0, &mut hint)?;
        witnesses.observe(&[0,0], 0, &mut hint)?;
        assert_eq!(witnesses.live, Some(7));
        assert!(shared_position(&[0,1], 0).is_err());
        Ok(())
    }
}
