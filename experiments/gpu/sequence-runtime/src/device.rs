//! Allocation-free device primitives shared by generated Sequence kernels.
//!
//! Cooperative scans use the same 256-thread contract as `gpu_tiles`; range
//! and membership searches are noncooperative and work on resident columns.

use cuda_device::atomic::{AtomicOrdering, DeviceAtomicU32};
use cuda_device::{device, thread};
use gpu_device_columns::ColumnView;
pub use gpu_device_columns::{decode, decode_u32, original_position};

/// A null permutation denotes identity, including projections snapshotted
/// directly into occurrence order.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RangePayloadView {
    pub column: ColumnView,
    pub order: *const u32,
}
unsafe impl cuda_core::DeviceCopy for RangePayloadView {}

/// # Safety
/// `position` is a live range occurrence and both owners are live on this stream.
#[device]
#[inline(always)]
pub unsafe fn range_payload(view: RangePayloadView, position: u64) -> i64 {
    let row = if view.order.is_null() {
        position
    } else {
        unsafe { *view.order.add(position as usize) as u64 }
    };
    // DECODE V: a range probe reconstructs only the demanded occurrence; P6 keeps codes for relational consumers.
    unsafe { decode(view.column, row) }
}

pub use gpu_tiles::{BLOCK_THREADS, SCAN_SCRATCH_WORDS, TILE_ITEMS};

/// Set a sticky overflow word without racing other threads.
///
/// # Safety
/// `overflow` must address an aligned, writable device u32 initialized to zero
/// before the operation. It must not be reset while any producer is running.
#[device]
#[inline(always)]
pub unsafe fn flag_overflow(overflow: *mut u32) {
    unsafe { DeviceAtomicU32::from_ptr(overflow).store(1, AtomicOrdering::Relaxed) };
}

/// Exclusive u32 block scan and aggregate, flagging any mathematical overflow.
///
/// Results wrap modulo 2^32 when the flag is set and must not then be used as
/// allocation sizes or unchecked write offsets. A prefix crossing a multiple
/// of 2^32 has an inclusive sum smaller than its exclusive sum, even if the
/// complete block total crosses that boundary more than once.
///
/// # Safety
/// Exactly `(256, 1, 1)` converged threads must call with the same pointers.
/// `scratch` addresses eight aligned shared-memory u32 words, disjoint from
/// other live data. `overflow` meets `flag_overflow`'s contract. Scratch is
/// reusable and all overflow stores have been issued when the call returns.
#[device]
#[inline(always)]
pub unsafe fn checked_scan(value: u32, scratch: *mut u32, overflow: *mut u32) -> (u32, u32) {
    let (exclusive, aggregate) = gpu_tiles::scan(value, scratch);
    if exclusive.wrapping_add(value) < exclusive {
        unsafe { flag_overflow(overflow) };
    }
    thread::sync_threads();
    (exclusive, aggregate)
}

/// GPU-CountedLaunch (R11Stage6 §3a): a counted hole appends to a stage-6
/// `resident::Counted` bag. `live` is the cursor of requested rows (it may
/// exceed `lease.capacity`); rows at or past the capacity are never written;
/// a failure sets the sticky `status` once (first failure wins).
pub use gpu_datalog_runtime::resident::{Counted, Failure};

/// Record the first failure of a counted bag.
///
/// # Safety
/// `bag` addresses a live `Counted` record on this stream.
#[device]
#[inline(always)]
pub unsafe fn counted_fail(bag: *mut Counted, code: u32) {
    let status = unsafe { core::ptr::addr_of_mut!((*bag).status) };
    let _ = unsafe { DeviceAtomicU32::from_ptr(status) }.compare_exchange_relaxed(0, code);
}

/// The rows a counted root scans: the device count word, read once per block.
/// A count past u32 positions fails the bag and scans nothing.
///
/// # Safety
/// `count` is a live device word that no writer changes during the launch.
#[device]
#[inline(always)]
pub unsafe fn counted_domain(count: *const u64, bag: *mut Counted) -> u32 {
    let rows = unsafe { core::ptr::read_volatile(count) };
    if rows > u32::MAX as u64 {
        if thread::threadIdx_x() == 0 && thread::blockIdx_x() == 0 {
            unsafe { counted_fail(bag, Failure::ArithmeticOverflow as u32) };
        }
        return 0;
    }
    rows as u32
}

/// The bag's current lease, read at run time so that a cut may swap it before
/// a replay of the same captured launch: contiguous row base and capacity in
/// u32 positions. A paged lease is invalid for a writer and has no capacity.
///
/// # Safety
/// `bag` addresses a live `Counted` record on this stream.
#[device]
#[inline(always)]
pub unsafe fn counted_lease(bag: *mut Counted) -> (*mut u64, u32) {
    let lease = unsafe { core::ptr::read_volatile(core::ptr::addr_of!((*bag).lease)) };
    if lease.page_rows != 0 || (lease.capacity != 0 && lease.base == 0) {
        if thread::threadIdx_x() == 0 && thread::blockIdx_x() == 0 {
            unsafe { counted_fail(bag, Failure::InvalidLease as u32) };
        }
        return (core::ptr::null_mut(), 0);
    }
    (lease.base as *mut u64, lease.capacity.min(u32::MAX as u64) as u32)
}

/// Reserve `rows` positions at the bag's u64 cursor. A reservation that ends
/// past u32 positions fails the bag (sticky, so the attempt is never
/// published) and sets `overflow`, the dispatch's failure word, which stops
/// its work; the returned base is `u32::MAX - rows`, past any smaller lease.
///
/// # Safety
/// `bag` addresses a live `Counted` record; `overflow` meets `flag_overflow`'s contract.
#[device]
#[inline(always)]
pub unsafe fn counted_reserve(bag: *mut Counted, rows: u32, overflow: *mut u32) -> u32 {
    let live = unsafe { core::ptr::addr_of_mut!((*bag).live) };
    let base = unsafe { cuda_device::atomic::DeviceAtomicU64::from_ptr(live) }
        .fetch_add(rows as u64, AtomicOrdering::Relaxed);
    if base + rows as u64 > u32::MAX as u64 {
        unsafe {
            counted_fail(bag, Failure::ArithmeticOverflow as u32);
            flag_overflow(overflow);
        }
        return u32::MAX - rows;
    }
    base as u32
}

pub use gpu_tiles::owner;

/// Read adjacent native endpoints of the half-open range for a dense key.
///
/// # Safety
/// `offsets[key..=key+1]` must be live and initialized.
#[device]
#[inline(always)]
pub unsafe fn range(offsets: *const u32, key: u32) -> (u32, u32) {
    unsafe { (*offsets.add(key as usize), *offsets.add(key as usize + 1)) }
}

pub(crate) const PUBLICATION_HEADER_WORDS: usize = 4;

/// Live occurrences of a publication: header word 3, written on the device by
/// the build (a counted build may publish fewer rows than its extent). A null
/// index is the empty publication.
///
/// # Safety
/// A non-null `index` is a completed publication index on this stream.
#[device]
#[inline(always)]
pub unsafe fn publication_len(index: *const u32) -> u32 {
    if index.is_null() { 0 } else { unsafe { *index.add(3) } }
}

/// Return the half-open occurrence interval for an exact signed key.
///
/// # Safety
/// A non-null `offsets` is an i64-aligned adaptive directory whose header
/// carries its live length, and publication is complete before the lookup.
#[device]
#[inline(always)]
pub unsafe fn publication_range(offsets: *const u32, key: i64) -> (u32, u32) {
    let len = unsafe { publication_len(offsets) };
    if len == 0 {
        return (0, 0);
    }
    unsafe {
        let domain = *offsets.add(2);
        let data = offsets.add(PUBLICATION_HEADER_WORDS);
        if domain != 0 {
            let base = *offsets.cast::<i64>();
            if key < base {
                return (0, 0);
            }
            let index = key.wrapping_sub(base) as u64;
            if index >= domain as u64 {
                return (len, len);
            }
            return range(data, index as u32);
        }

        // Upper-bound comparison is inclusive rather than searching for key+1,
        // which would wrap at i64::MAX.
        let keys = data.cast::<i64>();
        let mut lo = 0;
        let mut hi = len;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if *keys.add(mid as usize) < key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let first = lo;
        if first == len || *keys.add(first as usize) != key {
            return (first, first);
        }
        lo += 1;
        hi = len;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if *keys.add(mid as usize) <= key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        (first, lo)
    }
}
