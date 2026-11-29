//! Caller-owned reusable candidate storage. Publication never downloads rows.
use crate::{Buffer, Packing, Pool, Result, Word};
use std::{any::Any, cell::Cell, collections::VecDeque, sync::Arc};

/// Largest slot an arena keeps for reuse. A larger slot belongs to its batch
/// alone and is freed once admission has consumed the rows: holding a
/// multi-gigabyte candidate bag through publication and into the next round
/// costs more than allocating it again. The hole's count hint is still kept.
const RETAINED_SLOT_BYTES: usize = 1 << 30;

// Cap speculative storage, not the live output: a large historical spike must
// not keep imposing that allocation on every hole in subsequent rounds.
const SPECULATIVE_SLOT_BYTES: usize = 8 << 20;

// Growth slack above the last count: half of it, at most this many bytes. A
// growing hole above the speculative cap otherwise fails whenever it grows
// (jython: 1.65 s of failed attempts); the slack follows the last result, so a
// past spike does not keep imposing it.
const GROWTH_SLACK_BYTES: usize = 256 << 20;

#[derive(Clone, Copy, Default)]
pub(crate) struct HoleCounts {
    last: usize,
    high: usize,
    chunk_replay: bool,
}
impl HoleCounts {
    pub(crate) fn hint(&self, row_bytes: usize) -> usize {
        let budget_rows = SPECULATIVE_SLOT_BYTES / row_bytes;
        let slack = (self.last / 2).min(GROWTH_SLACK_BYTES / row_bytes);
        (self.last + slack).max(self.high.saturating_mul(2).min(budget_rows))
    }
    pub(crate) fn record(&mut self, rows: usize) {
        self.last = rows;
        self.high = self.high.max(rows);
    }
}

/// Grow a validated head count by 50%, but spend at most 64 MiB on speculative
/// rows per head. Don't let slack alone turn a reusable slot into a transient one.
fn head_capacity_hint(rows: usize, packing: &Packing) -> usize {
    const MAX_SLACK_BYTES: usize = 64 << 20;
    let row_bytes = (packing.word_bits() / 8) as usize;
    let retained = RETAINED_SLOT_BYTES / row_bytes;
    let extra = rows.div_ceil(2).min(MAX_SLACK_BYTES / row_bytes);
    let limit = if rows <= retained { retained } else { u32::MAX as usize };
    rows.saturating_add(extra).min(limit)
}

/// Writer lanes of one recursive stratum: split pools on their own streams.
/// Every lane use of an epoch starts after `fork` (all owner-stream work so
/// far, i.e. the previous publications and admissions that consumed and
/// dropped lane-allocated candidates) and is joined into the owner stream
/// by `join` before the epoch's cut is read or any candidate is admitted.
pub struct Lanes {
    owner: Arc<Pool>,
    lanes: Vec<Arc<Pool>>,
    fork: cuda_core::CudaEvent,
    joins: Vec<cuda_core::CudaEvent>,
}
impl Lanes {
    pub fn new(owner: &Arc<Pool>, count: usize) -> Result<Self> {
        let lanes = (0..count).map(|i| owner.split_lane(i)).collect::<Result<Vec<_>>>()?;
        let joins = (0..count).map(|_| owner.context().new_event(None)).collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Self { owner: owner.clone(), lanes, fork: owner.context().new_event(None)?, joins })
    }
    /// The execution pool for lane `index`, or the owner when lanes are off.
    pub fn pool(&self, index: usize) -> Arc<Pool> {
        if self.lanes.is_empty() { self.owner.clone() } else { self.lanes[index % self.lanes.len()].clone() }
    }
    pub fn fork(&self) -> Result<()> {
        if self.lanes.is_empty() { return Ok(()); }
        self.fork.record(self.owner.stream())?;
        for lane in &self.lanes { lane.stream().wait(&self.fork)?; }
        Ok(())
    }
    pub fn join(&self) -> Result<()> {
        for (lane, event) in self.lanes.iter().zip(&self.joins) {
            event.record(lane.stream())?;
            self.owner.stream().wait(event)?;
        }
        Ok(())
    }
}
impl Drop for Lanes {
    fn drop(&mut self) {
        // Error exits need not reach a join; owner snapshots must outlive
        // every lane read. Once per stratum, never on the round hot path.
        for lane in &self.lanes { self.owner.context().record_err(lane.stream().synchronize()); }
    }
}

/// A head's shared [cursor, failure] pair or one Sequence resident header.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EpochMember { Head, Private }

struct Slot {
    member: EpochMember,
    start: usize,
    active: Cell<bool>,
}

/// Formal rule GPU-EpochValidation: validate every active head and private
/// writer at one stream cut, before admitting any candidate to a relation.
pub struct EpochCut {
    words: Arc<Buffer<u32>>,
    slots: Box<[Slot]>,
    private_enabled: bool,
    shared_start: usize,
    small_summary: bool,
}

impl EpochCut {
    pub fn new(pool: Arc<Pool>, members: &[EpochMember]) -> Result<Self> {
        Self::with_shared(pool, members, 0)
    }

    /// Append optional RoundShared u64 counters *after* HEAD's unchanged
    /// head/private layout. Unused counters never enlarge an ordinary read.
    pub fn with_shared(pool: Arc<Pool>, members: &[EpochMember], shared: usize) -> Result<Self> {
        Self::allocate(pool, members, shared, false)
    }

    /// A sole writer and its small admission can finish at the same cut.
    /// Reserve two aligned u64s after the writer record, not in its scratch.
    pub fn with_small_admission(pool: Arc<Pool>, member: EpochMember) -> Result<Self> {
        Self::allocate(pool, &[member], 0, true)
    }

    fn allocate(pool: Arc<Pool>, members: &[EpochMember], shared: usize, small_summary: bool) -> Result<Self> {
        use EpochMember::*;
        // Per-hole diagnostics require immediate counts, even for private writers.
        let private_enabled = std::env::var_os("GPU_DATALOG_TRACE_MEMORY").is_none()
            && !crate::trace_kernels() && !crate::profiling() && !cq_gpu_runtime::arena_timing_enabled();
        let heads = members.iter().filter(|&&m| m == Head).count();
        let mut tail = heads.checked_mul(2).ok_or("epoch metadata too large")?;
        let mut head = 0;
        let slots = members.iter().map(|&member| {
            let start = match member {
                Head => { head += 2; head - 2 }
                Private if private_enabled => {
                    let start = tail.checked_next_multiple_of(8).ok_or("epoch metadata too large")?;
                    tail = start.checked_add(8).ok_or("epoch metadata too large")?;
                    start
                }
                Private => 0,
            };
            Ok(Slot { member, start, active: Cell::new(false) })
        }).collect::<Result<_>>()?;
        let shared_start = tail;
        let shared = if private_enabled { shared } else { 0 };
        let words = shared.checked_mul(2).and_then(|n| tail.checked_add(n)).ok_or("shared metadata too large")?;
        let words = words.checked_add(if small_summary { 4 } else { 0 }).ok_or("epoch summary too large")?;
        Ok(Self { words: Arc::new(Buffer::zeroed(pool, words)?), slots, private_enabled, shared_start, small_summary })
    }

    fn begin(&self, pool: &Arc<Pool>, index: usize, kind: EpochMember) -> Result<usize> {
        let slot = self.slots.get(index).ok_or("invalid epoch slot")?;
        // A writer may run on a split lane of the cut's pool; the printer
        // joins every lane into the cut's stream before reading it.
        if !pool.shares_memory(self.words.pool()) || slot.member != kind || slot.active.replace(true) {
            return Err("invalid or active epoch member".into());
        }
        Ok(slot.start)
    }

    pub fn active(&self, index: usize) -> bool { self.slots[index].active.get() }
    pub fn complete(&self, index: usize) { self.slots[index].active.set(false); }

    pub fn shared_enabled(&self) -> bool { !self.small_summary && self.shared_start < self.words.len() }

    pub(crate) fn small_record(&self, pool: &Arc<Pool>) -> Result<(*const u32, *const u32, *mut u64)> {
        if !self.small_summary || !self.active(0) || !Arc::ptr_eq(self.words.pool().stream(), pool.stream()) {
            return Err("small admission requires an active record on the cut stream".into());
        }
        let slot = &self.slots[0];
        let record = self.words.ptr().wrapping_add(slot.start);
        let failure = match slot.member { EpochMember::Head => 1, EpochMember::Private => 2 };
        Ok((record, record.wrapping_add(failure), self.words.ptr().wrapping_add(self.shared_start).cast()))
    }

    /// Producer status and the admission pair, in one observation *after*
    /// admission. A failed attempt's output and counts must be discarded.
    pub(crate) fn read_admitted(&self, lease: &CandidateLease) -> Result<Vec<u32>> {
        let pool = self.words.pool();
        let words = self.words.to_host().inspect_err(|_| {
            // The producer lane will recycle its lease independently. If
            // the download failed before establishing completion, finish
            // the owner's read first, or quarantine the lease on CUDA loss.
            if !Arc::ptr_eq(lease.buffer.pool().stream(), pool.stream()) {
                if let Err(sync) = pool.stream().synchronize() {
                    pool.context().record_err::<()>(Err(sync));
                    std::mem::forget(lease.buffer.clone());
                }
            }
        })?;
        crate::record_readback();
        Ok(words)
    }

    pub fn admitted_counts(&self, words: &[u32]) -> Result<(usize, usize)> {
        let [f0, f1, d0, d1] = words.get(self.shared_start..).ok_or("missing small-admission summary")? else {
            return Err("wrong small-admission summary".into());
        };
        Ok((usize::try_from(u64::from(*f0) | (u64::from(*f1) << 32))?,
            usize::try_from(u64::from(*d0) | (u64::from(*d1) << 32))?))
    }

    pub(crate) fn shared_cursor(&self, index: usize, pool: &Arc<Pool>) -> Result<*mut u64> {
        if !self.shared_enabled() || !Arc::ptr_eq(self.words.pool(), pool) || index >= (self.words.len() - self.shared_start) / 2 {
            return Err("invalid RoundShared cursor pool or slot".into());
        }
        Ok(self.words.ptr().wrapping_add(self.shared_start + 2 * index).cast())
    }

    /// Read all active writers and shared counters at a single stream cut.
    /// Reset only the latter: a HEAD head retry still owns its original pair.
    pub fn read_shared(&self) -> Result<Vec<u32>> {
        if self.small_summary { return Err("small admission has no RoundShared counters".into()); }
        let words = self.words.to_host()?;
        crate::record_readback();
        unsafe {
            cuda_core::simt::memory::memset_d8_async(
                self.words.ptr().add(self.shared_start) as u64, 0,
                (words.len() - self.shared_start) * size_of::<u32>(), self.words.pool().stream().cu_stream(),
            )?;
        }
        Ok(words)
    }

    pub fn shared_records<'a>(&self, words: &'a [u32]) -> &'a [u32] { &words[self.shared_start..] }
    /// Exactly one blocking download when at least one member still needs validation.
    pub fn read(&self) -> Result<Vec<u32>> {
        let end = self.slots.iter().filter(|s| s.active.get()).map(|s| {
            s.start + match s.member { EpochMember::Head => 2, EpochMember::Private => 8 }
        }).max().unwrap_or(0);
        if end == 0 { return Ok(Vec::new()); }
        let words = self.words.to_host_prefix(end)?;
        crate::record_readback();
        Ok(words)
    }

    pub fn record(&self, words: &[u32], index: usize) -> (usize, bool) {
        let slot = &self.slots[index];
        let failure = match slot.member { EpochMember::Head => 1, EpochMember::Private => 2 };
        (words[slot.start] as usize, words[slot.start + failure] != 0)
    }

    /// A private writer's result header: count, poison (word 1), failure.
    pub fn private_record(&self, words: &[u32], index: usize) -> PrivateRecord {
        let slot = &self.slots[index];
        debug_assert!(slot.member == EpochMember::Private);
        PrivateRecord {
            rows: words[slot.start] as usize,
            poisoned: words[slot.start + 1] != 0,
            failure: words[slot.start + 2] != 0,
        }
    }
}

/// A parked Sequence terminal's validated result header. `poisoned`: one of
/// the hole's counted intermediate stores missed its capacity (or failed), so
/// the count and failure words describe an attempt over partial inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrivateRecord {
    pub rows: usize,
    pub failure: bool,
    pub poisoned: bool,
}

/// Private writers from one arena finish in the same order they launched.
/// `resume` is the writer's retained device state (counted stores, root
/// selection), handed back to the hole when the cut replays it.
struct PrivateAttempt {
    hole: usize,
    lease: CandidateLease,
    owners: Vec<Arc<dyn Any + Send + Sync>>,
    set_output: bool,
    resume: Option<Box<dyn Any>>,
}

struct HeadAttempt {
    words: Arc<Buffer<u32>>,
    offset: usize,
    phase: usize,
    lease: CandidateLease,
    owners: Vec<Arc<dyn Any + Send + Sync>>,
}
impl HeadAttempt {
    fn cursor(&self) -> *mut u32 {
        self.words.ptr().wrapping_add(self.offset)
    }

    fn reset(&self) -> Result<()> {
        // SAFETY: this attempt owns the pair, after all its appends on this stream.
        unsafe {
            cuda_core::simt::memory::memset_d8_async(
                self.cursor() as u64, 0, size_of::<[u32; 2]>(), self.words.pool().stream().cu_stream(),
            )?;
        }
        Ok(())
    }
}

/// Reusable storage for generated Sequence terminals on one pool stream.
///
/// A lease exclusively reserves a slot. Published batches keep that slot and
/// their input owners alive; subsequent reservations cannot overwrite it until
/// every batch clone and owner token has been dropped. Dropped leases become
/// reusable, including failed capacity-probe attempts, without synchronization.
/// The pool orders both reuse and destruction after preceding device work.
/// Capacity hints are kept per Round hole (GPU-ReservePrevious): the printer
/// selects the recorded hole with [`Self::hole`] before invoking it, so holes
/// sharing a head relation's arena never overwrite each other's hint.
pub struct CandidateArena {
    pool: Arc<Pool>,
    slots: Vec<Arc<Buffer<u64>>>,
    previous_counts: Vec<HoleCounts>,
    hole: usize,
    resident: Option<Arc<Buffer<u32>>>,
    head: Option<HeadAttempt>,
    head_hints: [usize; 2],
    mixed_head: [bool; 2],
    private_target: Option<(Arc<Buffer<u32>>, usize)>,
    private_attempts: VecDeque<PrivateAttempt>,
    /// The state of a shortfall the cut is about to replay: hole, retained
    /// state, and whether the replay must first locate a poisoning store.
    replay: Option<(usize, Box<dyn Any>, bool)>,
    set_collector: Option<crate::radix_run::chunked_set::Collector>,
    counted: Option<CountedTarget>,
}

/// GPU-CountedLaunch (R11Stage6 §3a): the device records a counted hole
/// launch reads instead of host lengths and leases. `bag` is the writer's
/// `resident::Counted` bag (its rows use `packing`), `domain` the device
/// count word of the hole's root (a delta slot's `Relation::live`). Both are
/// stable addresses reserved before SCC entry; the cut may swap the bag's
/// lease between launches, and the hole reads it at run time.
#[derive(Clone)]
pub struct CountedTarget {
    pub bag: *mut crate::resident::Counted,
    pub domain: *const u64,
    pub packing: Packing,
}
// SAFETY: device addresses only; the host never dereferences them.
unsafe impl Send for CountedTarget {}
unsafe impl Sync for CountedTarget {}
impl CandidateArena {
    pub fn new(pool: Arc<Pool>) -> Self {
        Self {
            pool,
            slots: Vec::new(),
            previous_counts: Vec::new(),
            hole: 0,
            resident: None,
            head: None,
            head_hints: [0; 2],
            mixed_head: [false; 2],
            private_target: None,
            set_collector: None,
            private_attempts: VecDeque::new(),
            replay: None,
            counted: None,
        }
    }

    /// Bind (or with `None` unbind) the records of the counted holes launched
    /// on this arena next. Binding is setup before capture, never per round.
    pub fn bind_counted(&mut self, target: Option<CountedTarget>) {
        self.counted = target;
    }

    /// The bound counted target of a counted hole with this row packing.
    pub fn counted_target(&self, packing: &Packing) -> Result<(*mut crate::resident::Counted, *const u64)> {
        let target = self.counted.as_ref().ok_or("GPU-CountedLaunch: no counted bag bound to the arena")?;
        if &target.packing != packing {
            return Err("GPU-CountedLaunch: counted bag packing differs from the hole's".into());
        }
        Ok((target.bag, target.domain))
    }

    /// Single-writer cut only. The caller must join its producer lane before
    /// submitting and observe the cut before releasing the parked lease.
    pub(crate) fn admission_lease(&self, cut: &EpochCut, packing: &Packing) -> Result<&CandidateLease> {
        let slot = cut.slots.first().filter(|_| cut.small_summary && cut.active(0)).ok_or("inactive admission writer")?;
        let lease = match slot.member {
            EpochMember::Head => &self.head.as_ref().ok_or("missing head lease")?.lease,
            EpochMember::Private => &self.private_attempts.front().ok_or("missing private lease")?.lease,
        };
        if lease.packing() != packing { return Err("admission writer has different packing".into()); }
        Ok(lease)
    }

    pub fn begin_private(&mut self, cut: &EpochCut, slot: usize) -> Result<()> {
        if self.private_target.is_some() { return Err("private candidate writer already active".into()); }
        // A fresh attempt never resumes an earlier attempt's state.
        self.replay = None;
        if cut.private_enabled {
            let start = cut.begin(&self.pool, slot, EpochMember::Private)?;
            self.private_target = Some((cut.words.clone(), start));
        }
        Ok(())
    }

    pub fn private_result(&self) -> Option<*mut u32> {
        self.private_target.as_ref().map(|(buf, start)| buf.ptr().wrapping_add(*start))
    }

    /// # Safety
    /// The writer targeted this slot and initialized the counted prefix if it fit.
    pub unsafe fn park_private(&mut self, lease: CandidateLease, owners: Vec<Arc<dyn Any + Send + Sync>>,
        resume: Option<Box<dyn Any>>) -> Result<()>
    {
        self.private_target.take().ok_or("no active private candidate writer")?;
        self.private_attempts.push_back(PrivateAttempt {
            hole: self.hole, lease, owners, set_output: self.set_collector.is_some(), resume,
        });
        Ok(())
    }

    /// A gate or an immediate terminal did not use its offered slot.
    pub fn end_private(&mut self, cut: &EpochCut, slot: usize) {
        if self.private_target.take().is_some() { cut.complete(slot); }
    }

    /// `None` asks the caller to replay the writer at its immediate terminal.
    /// A shortfall keeps the attempt's retained state for that replay
    /// ([`Self::take_resume`]): it resumes at the final dispatch, or, when
    /// poisoned, at the first counted store that missed. A poisoned count
    /// describes partial inputs, so it is not recorded as the hole's count.
    ///
    /// # Safety
    /// Supply each parked writer's stream-completed record in launch order.
    pub unsafe fn finish_private(&mut self, record: PrivateRecord) -> Result<Option<CandidateBatch>> {
        let PrivateAttempt { hole, lease, owners, set_output, resume } =
            self.private_attempts.pop_front().ok_or("no parked private writer")?;
        let PrivateRecord { rows, failure, poisoned } = record;
        if poisoned {
            self.replay = resume.map(|resume| (hole, resume, true));
            return Ok(None);
        }
        if failure {
            if !set_output { return Err("Sequence device count or fold overflow".into()); }
            // Retry the unchanged snapshot at the immediate terminal. Its
            // bounded ranges validate independently; irreducible failures
            // still abort before the head is published.
            self.hole(hole).previous_counts[hole].chunk_replay = true;
            return Ok(None);
        }
        self.hole(hole).record_count(rows);
        if rows > lease.capacity() {
            self.replay = resume.map(|resume| (hole, resume, false));
            return Ok(None);
        }
        Ok(Some(unsafe { lease.finish(rows, owners)? }))
    }

    /// The retained state of the selected hole's parked attempt that the cut
    /// is replaying, and whether that attempt was poisoned. A hole calls this
    /// once on entry; any other call finds nothing.
    pub fn take_resume(&mut self) -> Option<(Box<dyn Any>, bool)> {
        match self.replay.take() {
            Some((hole, resume, poisoned)) if hole == self.hole => Some((resume, poisoned)),
            _ => None,
        }
    }
    /// Scope permission to compact witness duplicates to exactly one Datalog
    /// set writer. Raw callers, observers and later invocations retain bags.
    pub fn with_set_output<W: Word, T>(&mut self, writer: impl FnOnce(&mut Self) -> T) -> T {
        struct Scope<'a>(&'a mut CandidateArena, Option<crate::radix_run::chunked_set::Collector>);
        impl Drop for Scope<'_> {
            fn drop(&mut self) { self.0.set_collector = self.1; }
        }
        let old = self.set_collector.replace(crate::radix_run::chunked_set::collect::<W>);
        let scope = Scope(self, old);
        writer(scope.0)
    }

    /// Cold retry only. An observed failure is not evidence of an output
    /// count: the chunk path must re-check all expansion and terminal scans.
    pub fn chunk_collector(&mut self, packing: &Packing, rows: usize, failed: bool)
        -> Option<crate::radix_run::chunked_set::Collector>
    {
        let collector = self.set_collector?;
        let requested = self.previous_counts.get_mut(self.hole)
            .is_some_and(|counts| std::mem::take(&mut counts.chunk_replay));
        (failed || requested || rows > crate::radix_run::chunked_set::RAW_LIMIT / (packing.word_bits() / 8) as usize)
            .then_some(collector)
    }
    pub fn pool(&self) -> &Arc<Pool> {
        &self.pool
    }
    pub(super) fn has_head_target(&self) -> bool {
        self.head.is_some()
    }
    /// Start the sole active head attempt on this arena. Use a distinct group
    /// slot for each head; finish or retry its attempt before reusing the slot.
    /// Phase 0 (seed) and 1 (step) have independent hints with bounded slack.
    pub fn begin_head(
        &mut self, cut: &EpochCut, slot: usize, packing: Packing, phase: usize,
    ) -> Result<()> {
        if self.head.is_some() {
            return Err("candidate head attempt already active".into());
        }
        let &hint = self.head_hints.get(phase).ok_or("invalid candidate head phase")?;
        let lease = self.reserve_ordered(packing, hint, self.mixed_head[phase])?;
        let offset = cut.begin(&self.pool, slot, EpochMember::Head)?;
        self.head = Some(HeadAttempt {
            words: cut.words.clone(), offset, phase, lease, owners: Vec::new(),
        });
        Ok(())
    }

    /// Output lanes, exact logical row capacity, and `[cursor, failure]` pair.
    /// Dispatches may only write complete reservations within the capacity, on
    /// the arena stream, before the next finish or retry; a probe may have zero
    /// capacity. All writers use the same checked native packing.
    pub fn head_target(&self, packing: &Packing) -> Result<(*mut u64, usize, *mut u32)> {
        let head = self.head.as_ref().ok_or("no active candidate head")?;
        if head.lease.packing() != packing {
            return Err("candidate head packing differs from dispatch".into());
        }
        Ok((head.lease.buffer().ptr(), head.lease.capacity(), head.cursor()))
    }

    /// Keep this dispatch's input dependencies alive through publication.
    pub fn retain_head_owners(&mut self, owners: Vec<Arc<dyn Any + Send + Sync>>) {
        let held = &mut self.head.as_mut().expect("no active candidate head").owners;
        if held.is_empty() {
            *held = owners;
        } else {
            held.extend(owners);
        }
    }

    pub fn head_capacity(&self) -> usize {
        self.head.as_ref().expect("no active candidate head").lease.capacity()
    }

    /// Retry only this head on unchanged inputs. Reserve the observed count
    /// plus bounded headroom, reusing the slot's full capacity if larger.
    pub fn retry_head(&mut self, required: usize) -> Result<()> {
        if required > u32::MAX as usize {
            return Err("candidate row capacity exceeds u32".into());
        }
        let mut head = self.head.take().ok_or("no active candidate head")?;
        head.reset()?;
        let CandidateLease { buffer, packing, .. } = head.lease;
        drop(buffer);
        head.owners.clear();
        let hint = head_capacity_hint(required, &packing);
        head.lease = self.reserve_ordered(packing, hint, self.mixed_head[head.phase])?;
        self.head = Some(head);
        Ok(())
    }

    /// Publish one prefix for every append to this head and remember its count.
    ///
    /// # Safety
    /// The checked group result must have zero failure and `rows` initialized
    /// native packed rows for this slot. All writers must be finished in stream
    /// order and may never write this prefix again. See [`CandidateLease::finish`].
    pub unsafe fn finish_head(&mut self, rows: usize) -> Result<CandidateBatch> {
        let head = self.head.take().ok_or("no active candidate head")?;
        head.reset()?;
        let hint = head_capacity_hint(rows, head.lease.packing());
        // SAFETY: the group check and stream-ordered writers establish the premise.
        let batch = unsafe { head.lease.finish(rows, head.owners)? };
        self.head_hints[head.phase] = hint;
        Ok(batch)
    }

    /// The printer proved every producer empty, without opening a head attempt.
    /// Preserve the capacity feedback of `finish_head(0)` for the next round.
    pub fn skip_empty_head(&mut self, phase: usize) {
        self.head_hints[phase] = 0;
    }

    /// Diagnostic only: read one cumulative cursor, never candidate rows.
    pub fn trace_head_count(&self) -> Result<usize> {
        let head = self.head.as_ref().ok_or("no active candidate head")?;
        let mut count = 0u32;
        // SAFETY: the pair is initialized and alive; the download completes
        // before the destination goes out of scope.
        unsafe {
            cuda_core::simt::memory::memcpy_dtoh_async(
                &mut count as *mut u32, head.cursor() as u64, size_of::<u32>(),
                self.pool.stream().cu_stream(),
            )?;
        }
        self.pool.stream().synchronize()?;
        crate::record_readback();
        Ok(count as usize)
    }

    /// Select the Round hole whose hint the next terminal reads and records.
    pub fn hole(&mut self, hole: usize) -> &mut Self {
        if self.previous_counts.len() <= hole {
            self.previous_counts.resize(hole + 1, HoleCounts::default());
        }
        self.hole = hole;
        self
    }
    /// The selected hole's last validated count (zero before its first run).
    pub fn previous_count(&self) -> usize {
        self.previous_counts.get(self.hole).map_or(0, |counts| counts.last)
    }
    /// Reserve for growth beyond the high-water mark only within a bounded
    /// byte budget, and for growth beyond the last count by at most half of it
    /// within a bounded slack. Always honor the previous result.
    pub fn capacity_hint(&self, packing: &Packing) -> usize {
        let Some(counts) = self.previous_counts.get(self.hole) else { return 0 };
        let word_bytes = packing.word_bits() as usize / 8;
        counts.hint(word_bytes)
    }
    /// Remember the selected hole's fully validated count, including an empty result.
    pub fn record_count(&mut self, rows: usize) {
        // A detached publication contributes no rows to the shared cursor.
        // Its shrinking hint must not evict expensive sibling appends from
        // already-retained capacity. This policy never grows the request.
        if let Some(head) = &self.head {
            self.mixed_head[head.phase] = true;
        }
        let hole = self.hole;
        let counts = &mut self.hole(hole).previous_counts[hole];
        counts.record(rows);
    }
    /// An exact zero needs no lease, and no hint entry if this hole is new.
    /// Keep its high-water mark just as `record_count(0)` would.
    pub fn skip_empty_hole(&mut self, hole: usize) {
        if let Some(counts) = self.previous_counts.get_mut(hole) {
            counts.last = 0;
        }
    }
    /// GPU-ResidentMeta: at least `words` resident metadata words, zero on
    /// entry. Each dispatch that uses them must leave every word zero again in
    /// stream order (its last block re-zeroes them), so attempts neither
    /// allocate nor clear metadata. Only growth allocates and clears, once.
    pub fn resident_words(&mut self, words: usize) -> Result<Arc<Buffer<u32>>> {
        if let Some(resident) = self
            .resident
            .as_ref()
            .filter(|resident| resident.len() >= words)
        {
            return Ok(resident.clone());
        }
        let resident = Arc::new(Buffer::zeroed(
            self.pool.clone(),
            words.next_power_of_two(),
        )?);
        self.resident = Some(resident.clone());
        Ok(resident)
    }

    /// Device bytes retained by all slots, including spare capacity and slots
    /// still owned by published batches. Does not include their input owners.
    pub fn allocated_bytes(&self) -> usize {
        self.slots.iter().map(|slot| slot.allocated_bytes()).sum()
    }
    /// Total lane capacity, including in-use slots, expressed as rows of
    /// `packing`. Slots may have different packings; each slot rounds down.
    pub fn reserved_capacity(&self, packing: &Packing) -> usize {
        let lanes = (packing.word_bits() / 64) as usize;
        self.slots.iter().map(|slot| slot.len() / lanes).sum()
    }
    /// Number of backing buffers retained by this arena, including idle slots.
    pub fn retained_buffers(&self) -> usize {
        self.slots.len()
    }
    /// Backing bytes currently leased or retained by a published batch.
    /// These are capacities, not initialized live-prefix sizes.
    pub fn in_use_bytes(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| Arc::strong_count(slot) > 1)
            .map(|slot| slot.allocated_bytes())
            .sum()
    }
    /// Release idle slots in stream order without disturbing leases or batches.
    pub fn release_unused(&mut self) {
        self.slots.retain(|slot| Arc::strong_count(slot) > 1);
    }
    /// Forget every slot. Outstanding leases and batches remain valid and keep
    /// their own storage alive; subsequent reservations allocate fresh slots.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.previous_counts.clear();
        self.head_hints = [0; 2];
        self.mixed_head = [false; 2];
    }

    /// Reserve the minimum complete u64 lanes for each row. Native u128 words
    /// use low-lane-first storage; words wider than 128 bits use MS-first arrays.
    /// The lease's capacity is the chosen slot's full row capacity (at least the
    /// request, at most `u32::MAX` rows), so an attempt may use spare retained
    /// storage instead of replaying (GPU-ReservePrevious).
    /// The emitter initializes the live prefix before finish.
    /// `GPU_DATALOG_TRACE_MEMORY=1` logs requested and actual backing bytes on
    /// allocation/growth, including failed retries, without device readbacks.
    pub fn reserve(&mut self, packing: Packing, capacity: usize) -> Result<CandidateLease> {
        self.reserve_ordered(packing, capacity, false)
    }

    fn reserve_ordered(&mut self, packing: Packing, capacity: usize, largest: bool) -> Result<CandidateLease> {
        let lanes = lane_count(&packing, capacity)?;
        let fitting = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| Arc::strong_count(slot) == 1 && slot.len() >= lanes)
            .min_by_key(|(_, slot)| if largest { !slot.len() } else { slot.len() })
            .map(|(index, _)| index);
        let index = match fitting {
            Some(index) => index,
            None => {
                let trace =
                    std::env::var_os("GPU_DATALOG_TRACE_MEMORY").is_some_and(|value| value == "1");
                if trace {
                    eprintln!("[gpu-memory] arena-grow request_rows={capacity} word_bits={} request_bytes={} retained_bytes={} in_use_bytes={} buffers={}",
                        packing.word_bits(), lanes * std::mem::size_of::<u64>(),
                        self.allocated_bytes(), self.in_use_bytes(), self.retained_buffers());
                }
                // Every idle slot is too small. Release them before allocating
                // the replacement, rather than doubling the retry growth peak.
                // Pool deallocation/reallocation is ordered on the same stream.
                self.release_unused();
                // SAFETY: this unpublished storage is handed only to a writer;
                // finish requires stream-ordered initialization of the prefix.
                let buffer = Arc::new(unsafe { Buffer::uninitialized(self.pool.clone(), lanes)? });
                if trace {
                    eprintln!("[gpu-memory] arena-grown request_rows={capacity} slot_bytes={} retained_bytes={} buffers={}",
                        buffer.allocated_bytes(), self.allocated_bytes() + buffer.allocated_bytes(),
                        self.retained_buffers() + 1);
                }
                if buffer.allocated_bytes() > RETAINED_SLOT_BYTES {
                    let rows = buffer.len() / (packing.word_bits() / 64) as usize;
                    return Ok(CandidateLease {
                        buffer,
                        packing,
                        capacity: rows.min(u32::MAX as usize).max(capacity),
                        requested: capacity,
                    });
                }
                self.slots.push(buffer);
                self.slots.len() - 1
            }
        };
        let rows = self.slots[index].len() / (packing.word_bits() / 64) as usize;
        Ok(CandidateLease {
            buffer: self.slots[index].clone(),
            packing,
            capacity: rows.min(u32::MAX as usize).max(capacity),
            requested: capacity,
        })
    }
}

fn lane_count(packing: &Packing, rows: usize) -> Result<usize> {
    if rows > u32::MAX as usize {
        return Err("candidate row capacity exceeds u32".into());
    }
    rows.checked_mul((packing.word_bits() / 64) as usize)
        .ok_or_else(|| "candidate lane capacity overflow".into())
}

/// Exclusive unpublished storage for one terminal attempt. Dropping a lease
/// without finishing releases the slot; no candidate data is read back.
pub struct CandidateLease {
    buffer: Arc<Buffer<u64>>,
    packing: Packing,
    capacity: usize,
    /// The attempt's own demand estimate (count hint plus slack), before
    /// rounding up to a reused slot. Never a bound on what writers append.
    requested: usize,
}
impl CandidateLease {
    /// Unpublished output storage; read only the prefix initialized by a kernel.
    pub fn buffer(&self) -> &Buffer<u64> {
        &self.buffer
    }
    pub fn capacity(&self) -> usize {
        self.capacity
    }
    pub(crate) fn requested(&self) -> usize {
        self.requested
    }
    pub fn packing(&self) -> &Packing {
        &self.packing
    }
    /// Full backing allocation, including capacity reused from a larger slot.
    pub fn allocated_bytes(&self) -> usize {
        self.buffer.allocated_bytes()
    }
    /// Actual slot capacity, which may exceed this attempt's requested capacity.
    pub fn reserved_capacity(&self) -> usize {
        self.buffer.len() / (self.packing.word_bits() / 64) as usize
    }

    /// Publish an immutable live prefix and retain the terminal's input owners.
    /// Only the scalar length supplied by the terminal is inspected on the host.
    ///
    /// # Safety
    /// Exactly `live_len` packed words must have been initialized on the pool
    /// stream, with this lease's packing and native lane order: low-first through
    /// 128 bits, most-significant-first above 128 bits. No alias may write that
    /// prefix after publication. All buffers and owners use the same pool stream.
    pub unsafe fn finish(
        self,
        live_len: usize,
        owners: Vec<Arc<dyn Any + Send + Sync>>,
    ) -> Result<CandidateBatch> {
        if live_len > self.capacity {
            return Err("candidate live length exceeds reserved row capacity".into());
        }
        let lanes = lane_count(&self.packing, live_len)?;
        let (live, held) = (lanes * size_of::<u64>(), self.buffer.allocated_bytes());
        // A slot above the retained size is this batch's alone, sized by the
        // hole's previous count. When this result is at most half of it and
        // the rest is more than a retained slot, the rows move to a slot of
        // their own size: the spare capacity would otherwise stay allocated
        // through admission, beside every other batch of the round.
        let buffer = if held > RETAINED_SLOT_BYTES
            && live <= held / 2
            && held - live > RETAINED_SLOT_BYTES
        {
            let pool = self.buffer.pool().clone();
            // SAFETY: the copy below initializes all of it on the stream that
            // wrote the rows, and the oversized slot is freed after the copy
            // on that same stream.
            let exact = unsafe { Buffer::<u64>::uninitialized(pool.clone(), lanes)? };
            if live != 0 {
                unsafe {
                    cuda_core::simt::memory::memcpy_dtod_async(
                        exact.cu_deviceptr(),
                        self.buffer.cu_deviceptr(),
                        live,
                        pool.stream().cu_stream(),
                    )?;
                }
            }
            exact
        } else {
            // SAFETY: the caller initialized this prefix and publishes no writers;
            // the shared slice retains the arena slot until every batch is dropped.
            unsafe { Buffer::shared_slice(self.buffer, 0, lanes)? }
        };
        Ok(CandidateBatch {
            storage: Arc::new(BatchStorage {
                buffer,
                packing: self.packing,
                rows: live_len,
                _owners: owners,
            }),
        })
    }
}

struct BatchStorage {
    buffer: Buffer<u64>,
    packing: Packing,
    rows: usize,
    _owners: Vec<Arc<dyn Any + Send + Sync>>,
}
impl AsRef<Buffer<u64>> for BatchStorage {
    fn as_ref(&self) -> &Buffer<u64> {
        &self.buffer
    }
}

/// An immutable, not necessarily sorted or unique device candidate batch.
/// The buffer exposes exactly the initialized lane prefix, not spare capacity.
/// Cloning or taking an owner token retains both storage and input dependencies.
#[derive(Clone)]
pub struct CandidateBatch {
    storage: Arc<BatchStorage>,
}
impl CandidateBatch {
    pub fn len(&self) -> usize {
        self.storage.rows
    }
    pub fn is_empty(&self) -> bool {
        self.storage.rows == 0
    }
    /// Initialized packed bytes; excludes the spare capacity retained by the slot.
    pub fn live_bytes(&self) -> usize {
        self.storage.buffer.bytes()
    }
    /// Full slot allocation, shared with the arena and any batch clones.
    /// Input dependency allocations are not included.
    pub fn allocated_bytes(&self) -> usize {
        self.storage.buffer.allocated_bytes()
    }
    /// Backing capacity expressed in rows of this batch's packing.
    pub fn reserved_capacity(&self) -> usize {
        self.allocated_bytes() / (self.storage.packing.word_bits() / 8) as usize
    }
    pub fn packing(&self) -> &Packing {
        &self.storage.packing
    }
    pub fn pool(&self) -> &Arc<Pool> {
        self.storage.buffer.pool()
    }
    pub fn buffer(&self) -> &Buffer<u64> {
        &self.storage.buffer
    }
    pub fn owner(&self) -> Arc<dyn Any + Send + Sync> {
        self.storage.clone()
    }
}

/// Concatenate candidate bags on the pool stream without downloading rows.
///
/// `W` must be the packing's narrowest native representation: `u64` through
/// 64 bits, `u128` through 128 bits, then `[u64; L]` with MS-first lanes.
/// Batch order and duplicates are preserved; admission remains separate.
/// The returned allocation is independent of the batches and initialized on
/// `pool`'s stream. Batches on other streams must share its allocator.
pub fn concatenate_batches<W: Word>(
    pool: Arc<Pool>,
    packing: &Packing,
    batches: &[CandidateBatch],
) -> Result<Buffer<W>> {
    gather_ranges(pool, packing, batches.iter().map(|batch| (batch, 0, batch.len())), false)
}

/// Gather one sort portion. Admission can borrow a single initialized range;
/// public concatenation always returns an independent allocation.
pub(crate) fn gather_ranges<'a, W: Word>(
    pool: Arc<Pool>,
    packing: &Packing,
    ranges: impl Iterator<Item = (&'a CandidateBatch, usize, usize)> + Clone,
    allow_view: bool,
) -> Result<Buffer<W>> {
    if W::BITS != packing.word_bits() {
        return Err("candidate concatenation word width differs from packing".into());
    }
    if W::BITS == 128 && W::MS_FIRST {
        return Err("candidate concatenation requires native u128 lane order".into());
    }
    let mut rows = 0usize;
    let mut single = None;
    for (batch, first, count) in ranges.clone() {
        if !pool.shares_memory(batch.pool()) {
            return Err("candidate concatenation pool differs from batch".into());
        }
        if batch.packing() != packing {
            return Err("candidate concatenation packing differs from batch".into());
        }
        if first.checked_add(count).is_none_or(|end| end > batch.len()) {
            return Err("candidate concatenation range exceeds its batch".into());
        }
        if count != 0 {
            single = Some((batch, first, count));
        }
        rows = rows
            .checked_add(count)
            .filter(|&rows| rows <= u32::MAX as usize)
            .ok_or("candidate concatenation exceeds u32 positions")?;
    }
    let bytes_per_word = std::mem::size_of::<W>();
    rows.checked_mul(bytes_per_word)
        .ok_or("candidate concatenation byte count overflow")?;
    if let Some((batch, first, count)) = single.filter(|&(batch, _, count)| {
        // A suballocator need only align a lane allocation as u64. If this
        // particular slot cannot be viewed as a native W, gather as usual.
        allow_view && count == rows && Arc::ptr_eq(pool.stream(), batch.pool().stream())
            && batch.buffer().cu_deviceptr().is_multiple_of(align_of::<W>() as u64)
    }) {
        // SAFETY: CandidateBatch publishes immutable checked native lanes.
        // The typed view retains both the lease and all input dependencies.
        return unsafe { Buffer::shared_cast_slice(batch.storage.clone(), first, count) };
    }
    crate::stats::trace_step(&pool, "admit/concatenate", rows, bytes_per_word);
    // SAFETY: the disjoint copies below initialize exactly the allocated prefix
    // before any subsequent operation on the same stream can consume it.
    let output = unsafe { Buffer::<W>::uninitialized(pool.clone(), rows)? };
    let mut offset = 0usize;
    let mut handoff = None;
    for (batch, first, count) in ranges {
        let bytes = count * bytes_per_word;
        if bytes != 0 {
            // Other allocator lanes can be producing this batch and will
            // reclaim its storage on their own stream. Order both edges.
            let event = if Arc::ptr_eq(pool.stream(), batch.pool().stream()) {
                None
            } else {
                if handoff.is_none() {
                    handoff = Some(pool.context().new_event(None)?);
                }
                let event = handoff.as_ref().unwrap();
                event.record(batch.pool().stream())?;
                pool.stream().wait(event)?;
                Some(event)
            };
            // SAFETY: exact packing/word widths and lane order make the lanes
            // byte-identical to W on CUDA. Both buffers are ordered on this
            // pool's stream; slices are initialized and disjoint.
            unsafe {
                cuda_core::simt::memory::memcpy_dtod_async(
                    output.cu_deviceptr() + offset as u64,
                    batch.buffer().cu_deviceptr() + (first * bytes_per_word) as u64,
                    bytes,
                    pool.stream().cu_stream(),
                )?;
            }
            if let Some(event) = event {
                if let Err(error) = event.record(pool.stream()).and_then(|()| batch.pool().stream().wait(event)) {
                    // A submitted copy may still read the source. On a failed
                    // handoff, wait here or keep the source if CUDA is lost.
                    if let Err(sync) = pool.stream().synchronize() {
                        pool.context().record_err::<()>(Err(sync));
                        std::mem::forget(batch.owner());
                    }
                    return Err(error.into());
                }
            }
        }
        offset += bytes;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_subrange_retains_slot_but_public_concatenation_is_owned() -> Result<()> {
        let pool = Pool::new(0, 0, 0)?;
        let packing = Packing::new(&[64])?;
        let mut arena = CandidateArena::new(pool.clone());
        let lease = arena.reserve(packing.clone(), 8)?;
        let base = lease.buffer().cu_deviceptr();
        // SAFETY: the sole writer initializes four lanes on the pool stream.
        let batch = unsafe {
            lease.buffer().write_async(&[2, 3, 5, 7])?;
            lease.finish(4, vec![])?
        };
        let view = gather_ranges::<u64>(pool.clone(), &packing, std::iter::once((&batch, 1, 2)), true)?;
        assert_eq!(view.cu_deviceptr(), base + 8);
        assert!(unsafe { view.shared_subrange(2, 1) }.is_err());
        let owned = concatenate_batches::<u64>(pool, &packing, std::slice::from_ref(&batch))?;
        assert_ne!(owned.cu_deviceptr(), base);
        drop(batch);
        let next = arena.reserve(packing, 8)?;
        assert_ne!(next.buffer().cu_deviceptr(), base);
        drop(arena);
        assert_eq!(view.to_host()?, [3, 5]);
        assert_eq!(owned.to_host()?, [2, 3, 5, 7]);
        Ok(())
    }

    #[test]
    fn row_capacity_uses_native_lanes() {
        assert_eq!(lane_count(&Packing::new(&[]).unwrap(), 7).unwrap(), 7);
        assert_eq!(lane_count(&Packing::new(&[64]).unwrap(), 7).unwrap(), 7);
        assert_eq!(lane_count(&Packing::new(&[64, 1]).unwrap(), 7).unwrap(), 14);
        assert_eq!(lane_count(&Packing::new(&[64, 64]).unwrap(), 0).unwrap(), 0);
        assert_eq!(
            lane_count(&Packing::new(&[64, 64, 1]).unwrap(), 7).unwrap(),
            21
        );
        assert_eq!(lane_count(&Packing::new(&[64; 4]).unwrap(), 7).unwrap(), 28);
        if usize::BITS > 32 {
            assert!(lane_count(&Packing::new(&[8]).unwrap(), u32::MAX as usize + 1).is_err());
        }
    }

    #[test]
    fn per_hole_hints_preserve_high_water_and_bound_growth_slack() -> Result<()> {
        let mut arena = CandidateArena::new(Pool::new(0, 0, 0)?);
        let packing = Packing::new(&[64; 3])?;
        let row_bytes = size_of::<[u64; 3]>();
        let spike = 1 << 26;
        arena.hole(0).record_count(spike);
        assert_eq!(arena.capacity_hint(&packing), spike + GROWTH_SLACK_BYTES / row_bytes);
        arena.record_count(1);
        assert_eq!(arena.capacity_hint(&packing), SPECULATIVE_SLOT_BYTES / row_bytes);
        arena.hole(1).record_count(3);
        assert_eq!(arena.capacity_hint(&packing), 6);
        assert_eq!(arena.hole(0).previous_count(), 1);
        Ok(())
    }

    #[test]
    fn head_hint_bounds_slack_in_native_bytes() -> Result<()> {
        let narrow = Packing::new(&[32])?;
        let wide = Packing::new(&[64; 3])?;
        assert_eq!(head_capacity_hint(0, &narrow), 0);
        assert_eq!(head_capacity_hint(3, &narrow), 5);
        let rows = 1 << 26;
        assert_eq!(head_capacity_hint(rows, &narrow) - rows, (64 << 20) / 8);
        assert_eq!(head_capacity_hint(rows, &wide) - rows, (64 << 20) / 24);
        let retained = RETAINED_SLOT_BYTES / 8;
        assert_eq!(head_capacity_hint(retained - 1, &narrow), retained);
        assert_eq!(head_capacity_hint(u32::MAX as usize, &narrow), u32::MAX as usize);
        Ok(())
    }

    #[test]
    fn detached_writers_validate_at_one_cut_with_grouped_heads() -> Result<()> {
        let pool = Pool::new(0, 0, 0)?;
        use EpochMember::{Head, Private};
        let group = EpochCut::new(pool.clone(), &[Private, Head, Private])?;
        let mut arena = CandidateArena::new(pool);
        let packing = Packing::new(&[64])?;
        let mut words = [0u32; 24];
        words[0] = 5;
        arena.begin_head(&group, 1, packing.clone(), 0)?;
        assert!(arena.begin_private(&group, 1).is_err());
        arena.begin_private(&group, 0)?;
        assert_eq!(arena.private_result(), Some(group.words.ptr().wrapping_add(8)));
        assert!(arena.begin_private(&group, 2).is_err());
        let lease = arena.hole(0).reserve(packing.clone(), 2)?;
        words[8] = 2;
        // SAFETY: the first writer initializes both counted rows before validation.
        unsafe {
            lease.buffer().write_async(&[11, 13])?;
            arena.park_private(lease, vec![], None)?;
        }
        arena.end_private(&group, 0);
        arena.begin_private(&group, 2)?;
        let lease = arena.hole(1).reserve(packing, 0)?;
        words[16] = u32::try_from(lease.capacity() + 1)?;
        // SAFETY: the second writer overflows, and its candidate is never published.
        unsafe { arena.park_private(lease, vec![], None)?; }
        arena.end_private(&group, 2);
        assert!(arena.begin_private(&group, 3).is_err());
        unsafe { group.words.write_async(&words)?; }
        let before = crate::readback_count();
        let result = group.read()?;
        assert_eq!(group.record(&result, 1), (5, false));
        assert_eq!(crate::readback_count(), before + 1);
        let ready = unsafe { arena.finish_private(group.private_record(&result, 0))? }.unwrap();
        assert!(unsafe { arena.finish_private(group.private_record(&result, 2))? }.is_none());
        group.complete(0);
        group.complete(2);
        assert_eq!(group.read()?, [5, 0]); // head-only retry, no private headers
        group.complete(1);
        assert!(group.read()?.is_empty());
        assert_eq!(crate::readback_count(), before + 2);
        assert_eq!(ready.buffer().to_host()?, [11, 13]);
        assert_eq!(arena.previous_count(), words[16] as usize);
        Ok(())
    }

    #[test]
    fn admission_reads_only_a_successful_device_prefix_at_the_writer_cut() -> Result<()> {
        use crate::{DeviceRadixRun, RadixRunParams};
        let pool = Pool::new(0, 0, 0)?;
        let packing = Packing::new(&[8, 8])?;
        let params = RadixRunParams { ratio: 4, radix_bits: 0, merge_tile_rows: 32, block_threads: 256 };
        let mut full = DeviceRadixRun::<u64, u32, ()>::new_set(pool.clone(), params, 16)?;
        let committed = Buffer::from_host(pool.clone(), &[0x0201u64])?;
        let run = unsafe { full.sort_known_unique(&committed, 1)? };
        unsafe { full.append_sorted(run)?; }
        let old = full.snapshot()?;
        let lanes = Lanes::new(&pool, 1)?;
        for (rows, failed, expected, distinct) in [
            (5, false, &[0x0403, 0xffff][..], 3), (0, false, &[], 0),
            (513, false, &[], 0), (3, true, &[], 0),
        ] {
            let cut = EpochCut::with_small_admission(pool.clone(), EpochMember::Head)?;
            let mut arena = CandidateArena::new(lanes.pool(0));
            drop(arena.reserve(packing.clone(), 512)?);
            arena.begin_head(&cut, 0, packing.clone(), 1)?;
            assert_eq!(arena.head_capacity(), 512);
            let mut record = [rows, u32::from(failed), 0, 0, 0, 0];
            // A failed writer need not initialize any key; even on success
            // only five of the 512 slots are initialized. Swapping bytes
            // changes both the committed membership and sorted output.
            unsafe {
                if !failed && rows == 5 {
                    arena.head.as_ref().unwrap().lease.buffer().write_async(&[0x0102, 0x0304, 0xffff, 0x0304, 0x0102])?;
                }
                cut.words.write_async(&record)?;
            }
            lanes.join()?;
            let before = crate::readback_count();
            let (out, summary) = unsafe { full.try_admit_writer(&cut, &arena, &packing, Some(&[1,0]))? }.unwrap();
            assert_eq!(crate::readback_count(), before + 1);
            assert_eq!(cut.record(&summary, 0), (rows as usize, failed));
            assert_eq!(cut.admitted_counts(&summary)?, (expected.len(), distinct));
            assert_eq!(out.to_host_prefix(expected.len())?, expected);
            // Test the high half of the summary ABI without a >32GiB lease.
            record[3] = 1;
            record[5] = 2;
            assert_eq!(cut.admitted_counts(&record)?, (1usize << 32, 2usize << 32));
        }
        // Private Sequence headers put failure at word 2, not word 1 as in
        // HEAD. Poison scratch and padding; on sticky failure no input row
        // is initialized. The parking API must retain the original lease.
        for failed in [false, true] {
            let cut = EpochCut::with_small_admission(pool.clone(), EpochMember::Private)?;
            let mut arena = CandidateArena::new(lanes.pool(0));
            arena.begin_private(&cut, 0)?;
            let lease = arena.reserve(packing.clone(), 32)?;
            unsafe {
                if !failed { lease.buffer().write_async(&[0x0304, 0x0304])?; }
                arena.park_private(lease, vec![], None)?;
                cut.words.write_async(&[2, u32::MAX, failed as u32, 99, 99, 99, 99, 99])?;
            }
            arena.end_private(&cut, 0);
            lanes.join()?;
            let before = crate::readback_count();
            let (out, summary) = unsafe { full.try_admit_writer(&cut, &arena, &packing, Some(&[1,0]))? }.unwrap();
            assert_eq!(crate::readback_count(), before + 1);
            let n = usize::from(!failed);
            assert_eq!(cut.record(&summary, 0), (2, failed));
            assert_eq!(cut.admitted_counts(&summary)?, (n, n));
            assert_eq!(out.to_host_prefix(n)?, [0x0403u64][..n]);
        }
        let probes = Buffer::from_host(pool.clone(), &[0x0201u64, 0x0403])?;
        let result = old.probe_keys(&pool, &probes, 2)?.to_host()?;
        assert_eq!((result[0].count, result[1].count), (1, 0));
        Ok(())
    }

    #[test]
    fn admission_bridge_is_gated_by_requested_rows_and_declines_above_its_block() -> Result<()> {
        use crate::{DeviceRadixRun, RadixRunParams};
        let pool = Pool::new(0, 0, 0)?;
        let packing = Packing::new(&[8, 8])?;
        let params = RadixRunParams { ratio: 4, radix_bits: 0, merge_tile_rows: 32, block_threads: 256 };
        let full = DeviceRadixRun::<u64, u32, ()>::new_set(pool.clone(), params, 16)?;
        // A cold head (hint 0) reuses a 4096-row slot: the slot does not decide
        // eligibility, the device count does. 1500 validated rows exceed the
        // 1024-key block: no keys are admitted and the caller must fall back.
        let cut = EpochCut::with_small_admission(pool.clone(), EpochMember::Head)?;
        let mut arena = CandidateArena::new(pool.clone());
        drop(arena.reserve(packing.clone(), 4096)?);
        arena.begin_head(&cut, 0, packing.clone(), 1)?;
        assert_eq!(arena.head_capacity(), 4096);
        let keys: Vec<u64> = (0..1500u64).rev().collect();
        unsafe {
            arena.head.as_ref().unwrap().lease.buffer().write_async(&keys)?;
            cut.words.write_async(&[1500, 0, 0, 0, 0, 0])?;
        }
        let before = crate::readback_count();
        let (out, summary) = unsafe { full.try_admit_writer(&cut, &arena, &packing, None)? }.unwrap();
        assert_eq!(crate::readback_count(), before + 1);
        assert_eq!(out.len(), crate::runs::small_admission_rows::<u64>());
        assert_eq!(cut.record(&summary, 0), (1500, false));
        assert!(1500 > out.len());
        assert_eq!(cut.admitted_counts(&summary)?, (0, 0));
        // The same writer validated below the block bound is admitted exactly.
        unsafe { cut.words.write_async(&[700, 0, 0, 0, 0, 0])?; }
        let (out, summary) = unsafe { full.try_admit_writer(&cut, &arena, &packing, None)? }.unwrap();
        assert_eq!(cut.admitted_counts(&summary)?, (700, 700));
        let mut expected: Vec<u64> = keys[..700].to_vec();
        expected.sort_unstable();
        assert_eq!(out.to_host_prefix(700)?, expected);
        // A hint above the block bound never launches or reads.
        let cut = EpochCut::with_small_admission(pool.clone(), EpochMember::Head)?;
        arena.head = None;
        arena.head_hints[1] = 2000;
        arena.begin_head(&cut, 0, packing.clone(), 1)?;
        let before = crate::readback_count();
        assert!(unsafe { full.try_admit_writer(&cut, &arena, &packing, None)? }.is_none());
        assert_eq!(crate::readback_count(), before);
        Ok(())
    }

    #[test]
    fn grouped_heads_retry_and_publish_exact_prefixes() -> Result<()> {
        let pool = Pool::new(0, 0, 0)?;
        let packing = Packing::new(&[64])?;
        let group = EpochCut::new(pool.clone(), &[EpochMember::Head; 2])?;
        let mut a = CandidateArena::new(pool.clone());
        let mut b = CandidateArena::new(pool);
        let retained = a.reserve(packing.clone(), 19)?.capacity();
        a.begin_head(&group, 0, packing.clone(), 0)?;
        b.begin_head(&group, 1, packing.clone(), 0)?;
        let (probe, cap, cursor) = a.head_target(&packing)?;
        assert_eq!(cap, retained); // capacity already paid for, even on a cold head
        assert_eq!(b.head_target(&packing)?.2, cursor.wrapping_add(2));
        assert!(a.head_target(&Packing::new(&[32])?).is_err());
        // A retry resets both words for A without touching B's independent pair.
        unsafe { group.words.write_async(&[3, 1, 1, 0])? };
        let baseline = crate::readback_count();
        assert_eq!(group.read()?, [3, 1, 1, 0]);
        assert_eq!(crate::readback_count(), baseline + 1);
        assert_eq!(a.trace_head_count()?, 3);
        assert_eq!(crate::readback_count(), baseline + 2);
        a.retry_head(3)?;
        assert_eq!(a.head_target(&packing)?, (probe, retained, cursor));
        assert_eq!(group.read()?, [0, 0, 1, 0]);
        b.retry_head(1)?;
        let input = Arc::new(7);
        let weak = Arc::downgrade(&input);
        a.retain_head_owners(vec![input]);
        unsafe {
            a.head.as_ref().unwrap().lease.buffer().write_async(&[41, 42, 43])?;
            b.head.as_ref().unwrap().lease.buffer().write_async(&[99])?;
            group.words.write_async(&[3, 0, 1, 0])?;
        }
        let result = group.read()?;
        // SAFETY: each lease initialized exactly the prefix reported above.
        let full = unsafe { a.finish_head(group.record(&result, 0).0)? };
        let peer = unsafe { b.finish_head(group.record(&result, 1).0)? };
        assert!(a.head_target(&packing).is_err());
        assert_eq!(full.buffer().to_host()?, [41, 42, 43]);
        assert_eq!(peer.buffer().to_host()?, [99]);
        assert!(weak.upgrade().is_some());
        drop(full);
        assert!(weak.upgrade().is_none());
        assert_eq!(group.read()?, [0; 4]);
        group.complete(0);
        group.complete(1);
        a.release_unused(); // Test phase hints without masking them with recycled space.
        a.begin_head(&group, 0, packing.clone(), 1)?;
        assert_eq!(a.head_hints[1], 0);
        // SAFETY: no appends in this step; its zero hint is independent of seed.
        assert!(unsafe { a.finish_head(0)? }.buffer().is_empty());
        group.complete(0);
        a.begin_head(&group, 0, packing, 0)?;
        assert_eq!(a.head_hints[0], 5);
        assert!(a.head_capacity() >= 5);
        // SAFETY: an empty prefix requires no initialized rows.
        unsafe { a.finish_head(0)? };
        Ok(())
    }

    #[test]
    fn admission_range_borrows_native_words_and_retains_inputs() -> Result<()> {
        let pool = Pool::new(0, 0, 0)?;
        let packing = Packing::new(&[64, 64])?;
        let mut arena = CandidateArena::new(pool.clone());
        let lease = arena.reserve(packing.clone(), 3)?;
        let ptr = lease.buffer().cu_deviceptr();
        let input = Arc::new(11);
        let weak = Arc::downgrade(&input);
        // SAFETY: each u128 has both native lanes initialized, low first.
        let batch = unsafe {
            lease.buffer().write_async(&[1, 2, 3, 4, 5, 6])?;
            lease.finish(3, vec![input])?
        };
        let range = std::iter::once((&batch, 1, 2));
        assert!(gather_ranges::<[u64; 2]>(pool.clone(), &packing, range.clone(), true).is_err());
        assert!(gather_ranges::<u128>(pool.clone(), &Packing::new(&[63, 64])?, range.clone(), true).is_err());
        assert!(gather_ranges::<u128>(pool.clone(), &packing, std::iter::once((&batch, 2, 2)), true).is_err());
        let lane = pool.lane()?;
        let copy = gather_ranges::<u128>(lane.clone(), &packing, range.clone(), true)?;
        assert!(Arc::ptr_eq(copy.pool(), &lane));
        assert_ne!(copy.cu_deviceptr(), ptr + 16);
        let view = gather_ranges::<u128>(pool, &packing, range, true)?;
        assert_eq!(view.cu_deviceptr(), ptr + 16);
        // SAFETY: both levels borrow immutable initialized native words.
        let tail = unsafe { view.shared_subrange(1, 1)? }.unwrap();
        assert_eq!(tail.cu_deviceptr(), ptr + 32);
        assert_eq!(tail.allocated_bytes(), batch.allocated_bytes());
        drop(batch);
        let expected = [(4u128 << 64) | 3, (6u128 << 64) | 5];
        assert_eq!(copy.to_host()?, expected);
        assert_eq!(view.to_host()?, expected);
        assert!(weak.upgrade().is_some());
        assert_ne!(arena.reserve(packing.clone(), 3)?.buffer().cu_deviceptr(), ptr);
        drop(view);
        assert!(weak.upgrade().is_some());
        assert_eq!(tail.to_host()?, [expected[1]]);
        drop(tail);
        assert!(weak.upgrade().is_none());
        assert_eq!(arena.reserve(packing, 3)?.buffer().cu_deviceptr(), ptr);
        Ok(())
    }

    #[test]
    fn admission_range_preserves_wide_native_lane_order() -> Result<()> {
        let pool = Pool::new(0, 0, 0)?;
        let packing = Packing::new(&[64; 3])?;
        let mut arena = CandidateArena::new(pool.clone());
        let lease = arena.reserve(packing.clone(), 2)?;
        // SAFETY: both complete rows are initialized in MS-first order.
        let batch = unsafe {
            lease.buffer().write_async(&[1, 2, 3, 4, 5, 6])?;
            lease.finish(2, vec![])?
        };
        let range = std::iter::once((&batch, 1, 1));
        let view = gather_ranges::<[u64; 3]>(pool, &packing, range, true)?;
        assert_eq!(view.cu_deviceptr(), batch.buffer().cu_deviceptr() + 24);
        drop(batch);
        assert_eq!(view.to_host()?, [[4, 5, 6]]);
        Ok(())
    }
}
