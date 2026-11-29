//! Resident SCC substrate. This is not an alternative execution mode. The
//! descriptors, lease region and exit record are reserved before submitting
//! work; the engine does not use this ABI yet.
mod abi;
pub use abi::{ErrorRecord, Failure, Lease, Relation};
use crate::{Buffer, Pool, Result};
use cuda_core::{DeviceCopy, PinnedHostBuffer};
use std::{mem::size_of, sync::Arc};

// SAFETY: fixed-width plain integers; every bit pattern is valid, no padding.
unsafe impl DeviceCopy for Relation {}
unsafe impl DeviceCopy for ErrorRecord {}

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
