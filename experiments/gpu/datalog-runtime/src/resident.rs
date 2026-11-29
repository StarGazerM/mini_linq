//! Resident SCC substrate: stable device descriptors, a bump slab reserved
//! before entry, counted operator records, device control kernels and the
//! one-graph-per-SCC builder. Not an alternative execution mode: the printer
//! lowers SCCs onto it stage by stage (R11Stage6).
mod abi;
mod control;
mod graph;
#[cfg(test)]
mod tests;
pub use abi::{Counted, ErrorRecord, Failure, Lease, Relation, SlabState};
pub use control::{Control, Publication};
pub use graph::{Condition, SccGraph, Scope};
use crate::{runs::RunView, Buffer, Pool, Result, Word};
use cuda_core::{DeviceCopy, PinnedHostBuffer};
use std::{mem::size_of, sync::Arc};

// SAFETY: fixed-width plain integers; every bit pattern is valid, no padding.
unsafe impl DeviceCopy for Relation {}
unsafe impl DeviceCopy for ErrorRecord {}
unsafe impl DeviceCopy for Counted {}
unsafe impl DeviceCopy for SlabState {}

/// Bound on a FULL relation's committed runs: with every run nonempty and
/// the ratio law `older / ratio >= newer` (ratio >= 2), 64 runs cover 2^64 rows.
pub const MAX_RUNS: usize = 64;

/// A FULL relation's committed sorted runs, oldest first, maintained on the
/// device by the counted publisher. Readers see `runs[..count]`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RunTable<W: Word> {
    pub(crate) count: u32,
    reserved: u32,
    pub(crate) runs: [RunView<W>; MAX_RUNS],
}
// SAFETY: a count and C-layout device run descriptors.
unsafe impl<W: Word> DeviceCopy for RunTable<W> {}
impl<W: Word> RunTable<W> {
    pub fn empty() -> Self {
        Self { count: 0, reserved: 0, runs: [RunView { ptr: std::ptr::null(), len: 0 }; MAX_RUNS] }
    }
    /// Committed runs as `(device address, rows)`, for host-side checks after exit.
    pub fn runs(&self) -> impl Iterator<Item = (u64, usize)> + '_ {
        self.runs[..self.count as usize].iter().map(|run| (run.ptr as u64, run.len))
    }
}

/// The SCC's device bump region. Reserved before entry; device control
/// kernels allocate from it; reclaimed as a whole after exit.
pub struct Slab {
    state: Buffer<SlabState>,
    region: Buffer<u8>,
}
impl Slab {
    pub fn reserve(pool: &Arc<Pool>, bytes: usize) -> Result<Self> {
        // SAFETY: allocations hand out storage only to producers that
        // initialize it before any counted reader.
        let region = unsafe { Buffer::<u8>::uninitialized(pool.clone(), bytes)? };
        let state = Buffer::from_host(pool.clone(), &[SlabState { base: region.cu_deviceptr(), bytes: bytes as u64, cursor: 0, allocations: 0 }])?;
        Ok(Self { state, region })
    }
    pub fn state(&self) -> *mut SlabState { self.state.ptr() }
    /// Forget every allocation. Host setup before an SCC launch only.
    pub fn rewind(&self) -> Result<()> {
        // SAFETY: no launch of a graph using this slab is in flight on another
        // stream; the pool stream orders the write before the next launch.
        unsafe { self.state.write_async(&[SlabState { base: self.region.cu_deviceptr(), bytes: self.region.len() as u64, cursor: 0, allocations: 0 }]) }
    }
    pub fn bytes(&self) -> usize { self.region.len() }
}

/// Owns the stable graph parameters for one SCC. The budget is for these
/// requested device bytes, not a promise about the pool/driver's free memory.
/// The handle must outlive every user; other streams must join the owner
/// stream before `finish`. Graphs must not be relaunched after `finish`.
pub struct Storage {
    slots: Buffer<Relation>,
    leases: Buffer<u8>,
    error: Buffer<ErrorRecord>,
    host: PinnedHostBuffer<ErrorRecord>,
}
impl Storage {
    pub fn reserve(pool: &Arc<Pool>, slots: u32, lease_bytes: usize, budget: usize) -> Result<Self> {
        let bytes = (slots as usize).checked_mul(size_of::<Relation>())
            .and_then(|n| n.checked_add(size_of::<ErrorRecord>()))
            .and_then(|n| n.checked_add(lease_bytes)).ok_or("SCC allocation size overflow")?;
        if bytes > budget { return Err(format!("SCC needs {bytes} device bytes, budget {budget}").into()); }
        Ok(Self {
            slots: Buffer::zeroed(pool.clone(), slots as usize)?,
            // SAFETY: a lease producer initializes its rows before publication;
            // no initialized host view or read of the lease storage is exposed.
            leases: unsafe { Buffer::uninitialized(pool.clone(), lease_bytes)? },
            error: Buffer::zeroed(pool.clone(), 1)?,
            host: PinnedHostBuffer::zeroed(pool.context(), 1)?,
        })
    }
    pub fn descriptors(&self) -> *mut Relation { self.slots.ptr() }
    pub fn lease_base(&self) -> *mut u8 { self.leases.ptr() }
    pub fn error(&self) -> *mut ErrorRecord { self.error.ptr() }

    /// After SCC exit, perform exactly one record copy and completion wait.
    /// Consumes the owner so the same record cannot be read again or polled.
    pub fn finish(mut self) -> Result<ErrorRecord> {
        let stream = self.error.pool().stream();
        // SAFETY: both buffers contain one record and live through completion.
        let copy = unsafe { cuda_core::simt::memory::memcpy_dtoh_async(self.host.as_mut_ptr(),
            self.error.cu_deviceptr(), size_of::<ErrorRecord>(), stream.cu_stream()) };
        if let Err(e) = stream.synchronize() {
            // Completion unknown: do not recycle DMA source/destination or leases.
            std::mem::forget(self);
            return Err(e.into());
        }
        copy?;
        Ok(self.host.as_slice()[0])
    }
}
