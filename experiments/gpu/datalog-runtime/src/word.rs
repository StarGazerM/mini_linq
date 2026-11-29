//! Device residence of the W31B word codec (`cq_word`).
//!
//! [`DeviceDictionary`] uploads a host [`cq_word::Dictionary`] (both bands and
//! event counters) once per evaluation; [`DeviceWords`] is its `Copy` handle,
//! captured by generated device callables as a query-closed value. Its typed
//! methods run the same `cq_word` functions as the host: the window path is
//! pure arithmetic, and only band codes or out-of-window results read the
//! bands (binary search over static words, then linear probing). Interning
//! claims a slot with one compare-and-swap; the slot is the code, so equal
//! words get one code without locks. [`DeviceDictionary::download`] returns
//! the dynamic words and counters to the host dictionary for output decoding.
use crate::{Buffer, Pool, Result};
use cq_word::{Event, Side, Slots, EVENTS};
use std::sync::Arc;

/// Resident bands and counters of one evaluation's word dictionary.
pub struct DeviceDictionary {
    positive: Buffer<u64>,
    negative: Buffer<u64>,
    events: Buffer<u64>,
    statics: [u32; 2],
}

/// Device handle of a [`DeviceDictionary`]: raw device pointers, valid while
/// the dictionary lives. Its methods must run in device code only.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct DeviceWords {
    positive: *mut u64,
    negative: *mut u64,
    events: *mut u64,
    positive_statics: u32,
    negative_statics: u32,
    band_width: u32,
}
// SAFETY: the handle is a set of device addresses; host code only copies it
// into kernel parameters, and every device access is atomic or read-only.
unsafe impl Send for DeviceWords {}
unsafe impl Sync for DeviceWords {}

impl DeviceDictionary {
    pub fn upload(pool: Arc<Pool>, words: &cq_word::Dictionary) -> Result<Self> {
        Ok(Self {
            positive: Buffer::from_host(pool.clone(), &words.band(Side::Positive))?,
            negative: Buffer::from_host(pool.clone(), &words.band(Side::Negative))?,
            events: Buffer::zeroed(pool, EVENTS)?,
            statics: words.static_words(),
        })
    }

    pub fn handle(&self) -> DeviceWords {
        DeviceWords {
            positive: self.positive.ptr(),
            negative: self.negative.ptr(),
            events: self.events.ptr(),
            positive_statics: self.statics[0],
            negative_statics: self.statics[1],
            band_width: self.positive.len() as u32,
        }
    }

    /// Adopt the device's dynamic words and add its event counts into `words`
    /// (the dictionary this one was uploaded from). Synchronizes.
    pub fn download(&self, words: &cq_word::Dictionary) -> Result<()> {
        words.adopt(Side::Positive, &self.positive.to_host()?)?;
        words.adopt(Side::Negative, &self.negative.to_host()?)?;
        words.record(&self.events.to_host()?);
        Ok(())
    }
}

impl DeviceWords {
    cq_word::typed_words!();

    #[inline(always)]
    fn band(&self, side: Side) -> *mut u64 {
        match side {
            Side::Positive => self.positive,
            Side::Negative => self.negative,
        }
    }
}

impl Slots for DeviceWords {
    #[inline(always)]
    fn band_width(&self) -> u32 {
        self.band_width
    }
    #[inline(always)]
    fn word(&self, side: Side, slot: u32) -> u64 {
        // Other lanes may be interning into this slot. The word itself is
        // the complete publication, so relaxed device-scope access suffices.
        use cuda_device::atomic::{AtomicOrdering, DeviceAtomicU64};
        unsafe { DeviceAtomicU64::from_ptr(self.band(side).add(slot as usize)) }
            .load(AtomicOrdering::Relaxed)
    }
    #[inline(always)]
    fn claim(&self, side: Side, slot: u32, word: u64) -> u64 {
        use cuda_device::atomic::DeviceAtomicU64;
        let cell = unsafe { DeviceAtomicU64::from_ptr(self.band(side).add(slot as usize)) };
        match cell.compare_exchange_relaxed(cq_word::EMPTY, word) {
            Ok(previous) | Err(previous) => previous,
        }
    }
    #[inline(always)]
    fn statics(&self, side: Side) -> u32 {
        match side {
            Side::Positive => self.positive_statics,
            Side::Negative => self.negative_statics,
        }
    }
    #[inline(always)]
    fn count(&self, event: Event) {
        use cuda_device::atomic::{AtomicOrdering, DeviceAtomicU64};
        unsafe { DeviceAtomicU64::from_ptr(self.events.add(event as usize)) }
            .fetch_add(1, AtomicOrdering::Relaxed);
    }
}
