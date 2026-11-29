use crate::{Result, Word};
use cuda_core::{DeviceCopy, LaunchConfig1D};
use gpu_device_columns::{Buffer, MemoryResource, Pool};
use rccl_cub::{DeviceSliceRead, DeviceSliceWrite};
use std::sync::Arc;

/// A borrowed kernel ABI. Its owner must outlive all stream-ordered reads.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct RunView<W: Word> {
    pub ptr: *const W,
    pub len: usize,
}
// SAFETY: this C-layout descriptor contains only a device pointer and length.
unsafe impl<W: Word> DeviceCopy for RunView<W> {}

/// Count storage for one epoch's independent, same-stream admissions: two
/// u64 words per publication, observed by a single download after every
/// admission of the epoch was submitted. Observing consumes the group: its
/// slots can never alias a later epoch.
pub struct AdmissionCounts {
    pool: Arc<Pool>,
    slots: usize,
    words: Option<Arc<Native<u64>>>,
    used: usize,
}
pub struct AdmissionSnapshot {
    owner: Option<Arc<Native<u64>>>,
    pairs: Vec<[u64; 2]>,
}
impl AdmissionCounts {
    pub fn new(pool: Arc<Pool>, slots: usize) -> Result<Self> {
        if slots == 0 || slots > u32::MAX as usize { return Err("admission group requires 1..=u32::MAX slots".into()); }
        Ok(Self { pool, slots, words: None, used: 0 })
    }
    /// The epoch's post-admission summary: one download for every slot
    /// used, none if every admission was host-known (empty or bridged).
    pub fn observe(self) -> Result<AdmissionSnapshot> {
        let mut pairs = vec![[0_u64; 2]; self.used];
        if self.used != 0 {
            let words = self.words.as_ref().expect("a submitted slot has backing storage");
            read_words(&self.pool, words.get().cu_deviceptr(), pairs.as_flattened_mut())?;
        }
        Ok(AdmissionSnapshot { owner: self.words, pairs })
    }
    /// Reserve the next slot. Empty rounds need neither storage nor a readback.
    fn ticket(&mut self, pool: &Arc<Pool>) -> Result<CountTicket> {
        if !Arc::ptr_eq(pool, &self.pool) { return Err("admission group stream differs".into()); }
        if self.used == self.slots { return Err("admission count group full".into()); }
        // Each submitted admission writes both words before observation; a
        // counted one accumulates its distinct word, so the group starts zeroed.
        let words = match &mut self.words {
            Some(words) => words,
            slot @ None => slot.insert(Arc::new(Native::new(pool, 2 * self.slots)?)),
        };
        let ticket = CountTicket::Group(words.clone(), self.used);
        self.used += 1;
        Ok(ticket)
    }
}

enum CountTicket {
    Single(Native<u64>),
    Group(Arc<Native<u64>>, usize),
}
impl CountTicket {
    fn ptr(&self) -> *mut u64 {
        match self {
            Self::Single(words) => words.get().cu_deviceptr() as *mut u64,
            Self::Group(words, slot) => (words.get().cu_deviceptr() as *mut u64).wrapping_add(2 * slot),
        }
    }
}

/// A stream-ordered small admission whose logical length is still on device.
/// Only the prefix ending at `counts_ptr()[0]` contains initialized keys.
pub struct PendingAdmission<W: Word> {
    output: Buffer<W>,
    counts: CountTicket,
    /// Codes folded from exactly the fresh keys, when the caller asked.
    extrema: Option<ExtremaCodes>,
}
impl<W: Word> PendingAdmission<W> {
    /// Physical upper bound for launch sizing; not a logical row count.
    pub fn capacity(&self) -> usize { self.output.len() }

    /// Device pointers valid while this owner is alive. Enqueue consumers on
    /// the producing stream; never dereference on the host.
    pub fn counts_ptr(&self) -> *const u64 { self.counts.ptr().cast_const() }
    pub fn keys_ptr(&self) -> *const W { self.output.ptr().cast_const() }

    /// Cross the publication barrier once. Returns (fresh keys, distinct
    /// candidate count before subtraction).
    pub fn resolve(self) -> Result<(SortedBatch<W>, usize)> {
        let mut pair = [0; 2];
        read_words(self.output.pool(), self.counts.ptr() as u64, &mut pair)?;
        self.finish(pair)
    }

    /// Resolve without a transfer, using the snapshot from this ticket's group.
    pub fn resolve_in(self, snapshot: &AdmissionSnapshot) -> Result<(SortedBatch<W>, usize)> {
        let pair = self.counts_in(snapshot)?;
        self.finish(pair)
    }
    /// This ticket's `[fresh, distinct]` words in its group's snapshot.
    pub(crate) fn counts_in(&self, snapshot: &AdmissionSnapshot) -> Result<[u64; 2]> {
        let CountTicket::Group(owner, slot) = &self.counts else {
            return Err("standalone admission has no group ticket".into());
        };
        if !snapshot.owner.as_ref().is_some_and(|group| Arc::ptr_eq(owner, group)) {
            return Err("wrong admission count group".into());
        }
        snapshot.pairs.get(*slot).copied().ok_or_else(|| "admission slot was not observed".into())
    }
    pub(crate) fn finish(self, pair: [u64; 2]) -> Result<(SortedBatch<W>, usize)> {
        self.finish_with_extrema(pair).map(|(fresh, distinct, _)| (fresh, distinct))
    }
    pub(crate) fn finish_with_extrema(self, [fresh, distinct]: [u64; 2])
        -> Result<(SortedBatch<W>, usize, Option<ExtremaCodes>)> {
        if fresh > distinct || fresh > self.output.len() as u64 {
            return Err("invalid admission summary".into());
        }
        // SAFETY: the admission kernels wrote these counts and the sorted absent prefix.
        let batch = unsafe { SortedBatch::from_sorted(self.output, fresh.try_into()?)? };
        Ok((batch, distinct.try_into()?, self.extrema))
    }
}

/// Cheap shared ownership of an immutable sorted, unique initialized prefix.
#[derive(Clone)]
pub struct SortedBatch<W: Word> {
    buffer: Arc<Buffer<W>>,
    rows: usize,
}
impl<W: Word> SortedBatch<W> {
    /// # Safety
    /// The prefix must be initialized, sorted and unique on its pool's stream.
    /// No alias may mutate its words for the lifetime of this run or its clones.
    pub unsafe fn from_sorted(buffer: Buffer<W>, rows: usize) -> Result<Self> {
        if rows > buffer.len() {
            return Err("run length exceeds buffer capacity".into());
        }
        // An empty immutable prefix need not keep its entire rejected candidate
        // allocation alive. Releasing it is stream ordered and copies no rows.
        let buffer = if rows == 0 && !buffer.is_empty() {
            let pool = buffer.pool().clone();
            drop(buffer);
            unsafe { Buffer::uninitialized(pool, 0)? }
        } else {
            buffer
        };
        let buffer = Arc::new(buffer);
        // SAFETY: the caller publishes an immutable initialized prefix.
        let buffer = if rows == buffer.len() {
            buffer
        } else {
            Arc::new(unsafe { Buffer::shared_slice(buffer, 0, rows)? })
        };
        Ok(Self { buffer, rows })
    }
    pub fn len(&self) -> usize {
        self.rows
    }
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }
    /// Initialized packed-row bytes, excluding retained spare capacity.
    pub fn live_bytes(&self) -> usize {
        self.rows * std::mem::size_of::<W>()
    }
    /// Full backing allocation retained by this run, including a sliced suffix.
    /// Clones and layouts may retain the same allocation; do not sum aliases.
    pub fn allocated_bytes(&self) -> usize {
        self.buffer.allocated_bytes()
    }
    pub fn reserved_capacity(&self) -> usize {
        self.allocated_bytes() / std::mem::size_of::<W>()
    }
    pub fn buffer(&self) -> &Buffer<W> {
        &self.buffer
    }
    pub(crate) fn shared_buffer(&self) -> Result<Buffer<W>> {
        // SAFETY: the owner retains this immutable initialized prefix.
        unsafe { Buffer::shared_slice(self.buffer.clone(), 0, self.rows) }
    }
    /// `len` rows from `start` of the same immutable prefix, retaining it.
    pub(crate) fn shared_range(&self, start: usize, len: usize) -> Result<Buffer<W>> {
        if start.checked_add(len).is_none_or(|end| end > self.rows) {
            return Err("run range exceeds its rows".into());
        }
        // SAFETY: the owner retains this immutable initialized prefix.
        unsafe { Buffer::shared_slice(self.buffer.clone(), start, len) }
    }
    pub(crate) fn view(&self) -> RunView<W> {
        RunView {
            ptr: self.buffer.ptr(),
            len: self.rows,
        }
    }
}
// SAFETY: the retained immutable buffer owns the reported initialized prefix.
unsafe impl<W: Word> cuda_host::KernelSliceArg for SortedBatch<W> {
    type Elem = W;
    fn cu_deviceptr(&self) -> cuda_core::sys::CUdeviceptr {
        self.buffer.cu_deviceptr()
    }
    fn len(&self) -> usize {
        self.rows
    }
}

// Only unpublished output storage implements the writable kernel ABI.
struct Output<W: Word>(Buffer<W>);
// SAFETY: this affine wrapper owns the entire allocation.
unsafe impl<W: Word> cuda_host::KernelSliceArg for Output<W> {
    type Elem = W;
    fn cu_deviceptr(&self) -> cuda_core::sys::CUdeviceptr {
        self.0.cu_deviceptr()
    }
    fn len(&self) -> usize {
        self.0.len()
    }
}
// SAFETY: mutable access is exclusive and output is unpublished until launch.
unsafe impl<W: Word> cuda_host::KernelSliceArgMut for Output<W> {}

/// One count word of a live admission ticket, written by a CUB selection.
struct CountWord(cuda_core::sys::CUdeviceptr);
// SAFETY: the ticket owning this word outlives every enqueued writer.
unsafe impl cuda_host::KernelSliceArg for CountWord {
    type Elem = u64;
    fn cu_deviceptr(&self) -> cuda_core::sys::CUdeviceptr {
        self.0
    }
    fn len(&self) -> usize {
        1
    }
}
// SAFETY: one admission writes its ticket's word exactly once.
unsafe impl cuda_host::KernelSliceArgMut for CountWord {}

/// Rows given to one RCCL radix sort. RCCL accepts a single CUB Policy800
/// portion, `2^28 - 1` rounded down to its tile size; this stays below that
/// for every tile of at most `2^20` items.
pub(crate) const SORT_PORTION_ROWS: usize = (1 << 28) - (1 << 20);

/// Largest admission one block sorts, deduplicates and subtracts in shared
/// memory (`run_kernels::small_fresh`): one launch instead of radix passes,
/// compactions and their scans. The block holds the next power of two keys.
pub(crate) const SMALL_ADMISSION_ROWS: usize = 1024;
const SMALL_BLOCK_THREADS: usize = 512;
/// Static dynamic-shared-memory limit; no function attribute opt-in needed.
const SMALL_SHARED_BYTES: usize = 48 << 10;

fn small_block_keys(rows: usize) -> usize {
    rows.next_power_of_two().max(32)
}
fn small_shared_bytes<W: Word>(keys: usize) -> usize {
    keys * (std::mem::size_of::<W>() + 2 * std::mem::size_of::<u32>())
}
pub(crate) fn small_admission_fits<W: Word>(rows: usize) -> bool {
    rows != 0 && rows <= SMALL_ADMISSION_ROWS
        && small_shared_bytes::<W>(small_block_keys(rows)) <= SMALL_SHARED_BYTES
}
/// Largest row bound one admission block can sort for `W` (0 if none).
pub(crate) fn small_admission_rows<W: Word>() -> usize {
    let mut rows = SMALL_ADMISSION_ROWS;
    while rows != 0 && !small_admission_fits::<W>(rows) { rows /= 2; }
    rows
}

/// Inline field permutation for a counted lease. No descriptor upload or
/// intermediate permutation allocation in the small path.
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub(crate) struct FieldMoves {
    count: u32,
    fields: [u32; 8],
}
unsafe impl DeviceCopy for FieldMoves {}
impl FieldMoves {
    pub(crate) fn new(packing: &crate::Packing, columns: Option<&[usize]>) -> Option<Self> {
        let mut moves = Self::default();
        if let Some(columns) = columns {
            if columns.len() != packing.len() || columns.len() > moves.fields.len() || packing.bits() > 256 {
                return None;
            }
            let mut seen = 0u32;
            let mut dst = packing.bits();
            for (i, &j) in columns.iter().enumerate() {
                let f = packing.packed_fields().nth(j)?;
                if seen & (1 << j) != 0 { return None; }
                seen |= 1 << j;
                dst -= f.bits;
                moves.fields[i] = f.shift | dst << 8 | f.bits << 16;
            }
            moves.count = columns.len() as u32;
        }
        Some(moves)
    }
}

/// Relation columns whose logical `(min, max)` an admission summarizes,
/// in the admitted set's key order: `shift | bits << 8 | signed << 16 |
/// column << 24`. `valid` has bit `column` set when the column's logical
/// domain is exactly an i64 (signed, or unsigned below 64 bits); an
/// unsigned 64-bit column carries no summary. More than eight columns, or a
/// key wider than 256 bits, carry none at all (`count == 0`).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct ExtremaFields {
    count: u32,
    valid: u32,
    fields: [u32; 8],
}
unsafe impl DeviceCopy for ExtremaFields {}
impl ExtremaFields {
    /// `columns` permutes relation columns into the set's key order, as for
    /// [`FieldMoves::new`]; `None` keeps relation order.
    pub(crate) fn new(packing: &crate::Packing, columns: Option<&[usize]>) -> Self {
        let mut table = Self::default();
        let n = packing.len();
        if n > table.fields.len() || packing.bits() > 256 || columns.is_some_and(|c| c.len() != n) {
            return table;
        }
        let mut dst = packing.bits();
        for i in 0..n {
            let j = columns.map_or(i, |c| c[i]);
            let Some(field) = packing.packed_fields().nth(j) else { return Self::default() };
            dst -= field.bits;
            let shift = if columns.is_some() { dst } else { field.shift };
            table.fields[i] = shift | field.bits << 8 | field.signed << 16 | (j as u32) << 24;
            if field.signed != 0 || field.bits < 64 { table.valid |= 1 << j; }
        }
        table.count = n as u32;
        table
    }
    /// Relation columns summarized (`2 *` this many codes per admission).
    pub(crate) fn columns(&self) -> u32 { self.count }
    pub(crate) fn valid(&self) -> u32 { self.valid }
}

/// One admission's pending extrema: two zero-initialized order codes per
/// relation column (`[min code, max code]`, see [`warp_extrema`]), folded
/// only from keys that are actually fresh. Zero codes are neutral; an
/// empty admission's codes are meaningless and never published.
pub(crate) struct ExtremaCodes {
    pub(crate) fields: ExtremaFields,
    pub(crate) codes: Option<Buffer<u64>>,
}
impl ExtremaCodes {
    pub(crate) fn new(pool: &Arc<Pool>, fields: ExtremaFields) -> Result<Self> {
        let codes = if fields.valid == 0 { None } else { Some(Buffer::zeroed(pool.clone(), 2 * fields.count as usize)?) };
        Ok(Self { fields, codes })
    }
    /// Kernel arguments: the field table and the code words (null: no summary).
    pub(crate) fn args(&self) -> (ExtremaFields, *mut u64) {
        (self.fields, self.codes.as_ref().map_or(std::ptr::null_mut(), |codes| codes.ptr()))
    }
}

const SIGN: u64 = 1 << 63;
/// Kernel arguments of an admission that keeps no extrema.
pub(crate) const NO_EXTREMA: (ExtremaFields, *mut u64) = (ExtremaFields { count: 0, valid: 0, fields: [0; 8] }, std::ptr::null_mut());

/// Order-preserving u64 code of one field's logical i64 value.
#[inline(always)]
pub(crate) fn extrema_code<W: Word>(key: &W, field: u32) -> u64 {
    let (shift, bits, signed) = (field & 255, field >> 8 & 255, field >> 16 & 1 != 0);
    let raw = key.extract(shift, bits);
    let value = if !signed { raw as i64 }
        else if bits == 64 { (raw ^ SIGN) as i64 }
        else { raw as i64 - (1i64 << (bits - 1)) };
    value as u64 ^ SIGN
}

/// Fold the logical extrema of this warp's fresh keys into `out`: per
/// relation column, `fetch_max` of the complemented code (minimum) and of
/// the code (maximum). All 32 lanes must call it with uniform `fields`/`out`.
/// # Safety
/// `out` is null or holds `2 * fields.count` initialized u64 codes.
#[inline(always)]
pub(crate) unsafe fn warp_extrema<W: Word>(key: &W, fresh: bool, fields: ExtremaFields, out: *mut u64) {
    use cuda_device::{atomic::{AtomicOrdering::Relaxed, DeviceAtomicU64}, warp};
    if fields.count == 0 || out.is_null() || warp::ballot_sync(u32::MAX, fresh) == 0 {
        return;
    }
    let mut i = 0;
    while i < fields.count {
        let field = fields.fields[i as usize];
        let column = field >> 24;
        if fields.valid >> column & 1 != 0 {
            let (mut low, mut high) = (0u64, 0u64);
            if fresh {
                high = extrema_code(key, field);
                low = !high;
            }
            let mut distance = 16;
            while distance != 0 {
                high = high.max(warp::shuffle_xor_u64(high, distance));
                low = low.max(warp::shuffle_xor_u64(low, distance));
                distance /= 2;
            }
            if warp::lane_id() == 0 {
                unsafe {
                    DeviceAtomicU64::from_ptr(out.add(2 * column as usize)).fetch_max(low, Relaxed);
                    DeviceAtomicU64::from_ptr(out.add(2 * column as usize + 1)).fetch_max(high, Relaxed);
                }
            }
        }
        i += 1;
    }
}

/// Shared stateless full-key sorting, compaction, subtraction and merge kernels.
/// Accepted state belongs exclusively to DeviceRadixRun.
pub(crate) struct SetOps<'a> {
    pub pool: &'a Arc<Pool>,
    pub module: &'a run_kernels::LoadedModule,
    pub params: crate::RadixRunParams,
    pub active_bits: u32,
}
impl SetOps<'_> {
    /// The slot publishes an index into immutable input, not a partly written
    /// key. Zero denotes an empty *index*, leaving the whole key domain legal.
    /// None means the caller must sort the original bag, not the output prefix.
    pub(crate) fn hash_unique<W: Word>(
        &self, input: &Buffer<W>, slots: u32,
    ) -> Result<Option<(Buffer<W>, usize)>> {
        let (output, status) = self.hash_claims(input, slots)?;
        let Some(status) = status else { return Ok(Some((output, 0))) };
        let mut result = [0u32; 2];
        // SAFETY: both initialized status words and the stack target live through sync.
        unsafe {
            cuda_core::simt::memory::memcpy_dtoh_async(
                result.as_mut_ptr(), status.cu_deviceptr(), size_of::<[u32; 2]>(), self.pool.stream().cu_stream(),
            )?;
        }
        crate::record_readback();
        self.pool.stream().synchronize()?;
        Ok((result[1] == 0).then_some((output, result[0] as usize)))
    }
    /// Submit the hash claim pass without observing it: `capacity` output
    /// slots and `[claims, exhausted]` status words, or no status for an
    /// empty input. Only claims below a zero `exhausted` word are keys.
    pub(crate) fn hash_claims<W: Word>(
        &self, input: &Buffer<W>, slots: u32,
    ) -> Result<(Buffer<W>, Option<Buffer<u32>>)> {
        let rows = u32::try_from(input.len())?;
        debug_assert!(slots >= 2 && slots.is_power_of_two());
        let capacity = (slots / 2).min(rows);
        crate::stats::trace_step(self.pool, "hash/unique", input.len(), size_of::<W>());
        // SAFETY: winning claims write every counted output exactly once.
        let output = unsafe { Buffer::uninitialized(self.pool.clone(), capacity as usize)? };
        if rows == 0 {
            return Ok((output, None));
        }
        let table = Buffer::zeroed(self.pool.clone(), slots as usize)?;
        let status = Buffer::<u32>::zeroed(self.pool.clone(), 2)?;
        let threads = self.params.block_threads;
        let initial = self.module.prepare_hash_insert::<W>(LaunchConfig1D::new(1, threads, 0))?;
        let grid = cq_gpu_runtime::launch_grid_for_kernel(
            initial.function(), (rows as usize).div_ceil(threads as usize), threads, 0,
        )?;
        self.module.hash_insert::<W>(
            self.pool.stream(), &self.module.prepare_hash_insert::<W>(LaunchConfig1D::new(grid, threads, 0))?,
            input.ptr(), rows, table.ptr(), slots - 1, output.ptr(), capacity, status.ptr(),
        )?;
        Ok((output, Some(status)))
    }
    /// Formal rule DL-SortKnownUnique: certified injective full-key permutations
    /// skip unique compaction and count readback, but never skip sorting.
    pub(crate) fn sort<W: Word>(&self, input: &Buffer<W>, rows: usize, known_unique: bool) -> Result<SortedBatch<W>> {
        self.sort_by_portions(input, rows, known_unique, SORT_PORTION_ROWS)
    }
    /// RCCL's radix sort takes one portion, so a longer input is sorted
    /// `portion` rows at a time: each later portion drops the rows already
    /// sorted (unless certified unique) and is merged into the result.
    pub(crate) fn sort_by_portions<W: Word>(
        &self, input: &Buffer<W>, rows: usize, known_unique: bool, portion: usize,
    ) -> Result<SortedBatch<W>> {
        self.check_sort_input(input, rows)?;
        crate::stats::record_sort(
            if known_unique { crate::stats::SortKind::Layout } else { crate::stats::SortKind::Canonical },
            rows, self.active_bits, W::BITS != 64,
        );
        if rows == 0 || self.active_bits == 0 {
            // Zero-bit packing has exactly one possible value. This decision
            // depends only on the recorded width, never the candidate values.
            let rows = rows.min(1);
            return unsafe { SortedBatch::from_sorted(Buffer::zeroed(self.pool.clone(), rows)?, rows) };
        }
        let mut sorted: Option<SortedBatch<W>> = None;
        for start in (0..rows).step_by(portion) {
            // Device address arithmetic; the host never dereferences it.
            let words = input.ptr().wrapping_add(start).cast_const();
            let mut next = self.sort_portion(words, (rows - start).min(portion), known_unique)?;
            sorted = Some(match sorted {
                None => next,
                Some(previous) => {
                    if !known_unique {
                        next = self.subtract(&next, &[previous.view()])?;
                    }
                    // A portion holding only rows already sorted adds nothing.
                    if next.is_empty() { previous } else { self.merge(&previous, &next)? }
                }
            });
        }
        Ok(sorted.expect("a nonempty input has a first portion"))
    }
    fn check_sort_input<W: Word>(&self, input: &Buffer<W>, rows: usize) -> Result<()> {
        if !self.pool.shares_memory(input.pool()) || rows > input.len() || rows > u32::MAX as usize
        {
            return Err("invalid sort input pool or live length".into());
        }
        if self.active_bits > W::BITS {
            return Err("sort active bits exceed the key word".into());
        }
        Ok(())
    }
    fn sort_portion<W: Word>(&self, input: *const W, rows: usize, known_unique: bool) -> Result<SortedBatch<W>> {
        let (output, count) = self.sort_portion_counted(input, rows, known_unique)?;
        let rows = match count {
            Some(count) => read_count(&self.pool, count.get())?,
            None => rows,
        };
        // SAFETY: compaction established uniqueness, or the caller guaranteed it.
        // Both paths initialize the complete sorted prefix before publication.
        unsafe { SortedBatch::from_sorted(output, rows) }
    }
    /// The sorted portion and, unless `known_unique`, its device-resident
    /// distinct count; the output prefix below that count is sorted unique.
    fn sort_portion_counted<W: Word>(
        &self, input: *const W, rows: usize, known_unique: bool,
    ) -> Result<(Buffer<W>, Option<Native<u64>>)> {
        crate::stats::trace_step(self.pool, if known_unique { "sort/portion-known-unique" } else { "sort/portion-unique" }, rows, std::mem::size_of::<W>());
        if small_admission_fits::<W>(rows) {
            // A certified-unique input keeps every row; no count is needed.
            let counts = unsafe { Native::<u64>::uninit(self.pool, 2)? };
            let output = self.small_fresh(input, rows, &[], counts.get().cu_deviceptr() as *mut u64, NO_EXTREMA)?;
            return Ok((output, (!known_unique).then_some(counts)));
        }
        // SAFETY: kernels initialize the returned prefix before publication.
        let cub = rccl_cub::cuda::Program::load(self.pool.context())?;
        let launch = cub.on(self.pool.stream())?;
        let mut compaction = if known_unique {
            None
        } else {
            Some((
                // SAFETY: the compaction scatter always writes its count.
                unsafe { Native::<u64>::uninit(&self.pool, 1)? },
                rccl_cub::thrust_integration::compaction_workspace_in(
                    self.pool.resource(),
                    &launch,
                    rows,
                )?,
            ))
        };
        if W::BITS == 64 {
            let sorted = stable_keys(&self.pool, &launch, input, rows, self.active_bits)?;
            if let Some((count, compact)) = &mut compaction {
                let output = unsafe { Buffer::<W>::uninitialized(self.pool.clone(), rows)? };
                rccl_cub::thrust_integration::device_unique_copy_by(
                    &launch,
                    DeviceSliceRead::new(sorted.ptr().cast::<u64>() as *const u64),
                    DeviceSliceWrite::new(output.ptr().cast::<u64>()),
                    count.get_mut(),
                    |a: u64, b: u64| a == b,
                    rows,
                    compact,
                )?;
                return Ok((output, compaction.map(|(count, _)| count)));
            }
            // Adopt the actual sorted buffer: no post-sort copy or spare output.
            return Ok((sorted, None));
        }
        let output = unsafe { Buffer::<W>::uninitialized(self.pool.clone(), rows)? };
        {
            // The permutation owner lives until this branch has enqueued its consumer.
            let permutation = stable_row_order(
                &self.pool,
                &self.module,
                &launch,
                input.cast(),
                rows,
                self.active_bits,
                W::BITS / 64,
                W::MS_FIRST,
                self.params.block_threads,
            )?;
            let order = permutation.get().cu_deviceptr() as *const u32;
            if let Some((count, compact)) = &mut compaction {
                let source = input;
                let words =
                    rccl_cub::DeviceMap::new(DeviceSliceRead::new(order), move |row: u32| unsafe {
                        *source.add(row as usize)
                    });
                rccl_cub::thrust_integration::device_unique_copy_by(
                    &launch,
                    words,
                    DeviceSliceWrite::new(output.ptr()),
                    count.get_mut(),
                    |a: W, b: W| a.compare(&b).is_eq(),
                    rows,
                    compact,
                )?;
            } else {
                let initial = self.module.prepare_gather_sorted::<W>(LaunchConfig1D::new(
                    1,
                    self.params.block_threads,
                    0,
                ))?;
                let grid = cq_gpu_runtime::launch_grid_for_kernel(
                    initial.function(),
                    rows.div_ceil(self.params.block_threads as usize),
                    self.params.block_threads,
                    0,
                )?;
                let config = LaunchConfig1D::new(grid, self.params.block_threads, 0);
                self.module.gather_sorted::<W>(
                    self.pool.stream(),
                    &self.module.prepare_gather_sorted::<W>(config)?,
                    input,
                    rows as u32,
                    order,
                    output.ptr(),
                )?;
            }
        }
        Ok((output, compaction.map(|(count, _)| count)))
    }
    /// [`Self::sort`] then [`Self::subtract`] over one portion, with one count
    /// readback instead of two: [`Self::pending_counted`], resolved at once.
    /// Returns the fresh rows and the distinct count before subtraction.
    pub(crate) fn sort_subtract<W: Word>(
        &self, input: &Buffer<W>, rows: usize, accepted: &[RunView<W>],
    ) -> Result<(SortedBatch<W>, usize)> {
        let fused = small_admission_fits::<W>(rows) || !accepted.is_empty();
        if rows == 0 || rows > SORT_PORTION_ROWS || self.active_bits == 0 || !fused {
            let unique = self.sort(input, rows, false)?;
            let distinct = unique.len();
            // As `uncommitted`: an empty bag needs no subtraction or count readback.
            let fresh = if accepted.is_empty() || unique.is_empty() { unique } else { self.subtract(&unique, accepted)? };
            return Ok((fresh, distinct));
        }
        self.check_sort_input(input, rows)?;
        self.pending_counted(input.ptr().cast_const(), rows, accepted, None, None, None)?.resolve()
    }

    pub(crate) fn pending_small<W: Word>(
        &self, input: &Buffer<W>, rows: usize, accepted: &[RunView<W>],
        group: Option<&mut AdmissionCounts>, extrema: Option<ExtremaCodes>,
    ) -> Result<PendingAdmission<W>> {
        self.check_sort_input(input, rows)?;
        let counts = match group {
            Some(group) => group.ticket(self.pool)?,
            None => CountTicket::Single(unsafe { Native::uninit(self.pool, 2)? }),
        };
        let args = extrema.as_ref().map_or(NO_EXTREMA, ExtremaCodes::args);
        let output = self.small_fresh(input.ptr().cast_const(), rows, accepted, counts.ptr(), args)?;
        Ok(PendingAdmission { output, counts, extrema })
    }

    /// Counted admission of one sort portion: one block for a small bag;
    /// otherwise a radix sort that keeps duplicates, one flag pass marking
    /// the first occurrence of each key absent from `accepted` (through the
    /// pair `index` when given) while it counts distinct keys on device, and
    /// one stable selection. The kernels write `[fresh, distinct]` into the
    /// ticket themselves: no count is copied, and none reaches the host
    /// before the epoch's summary. Flagging and selection span `rows`, the
    /// extent the exact path spends on its separate deduplicating compaction.
    pub(crate) fn pending_counted<W: Word>(
        &self, input: *const W, rows: usize, accepted: &[RunView<W>],
        index: Option<&crate::pair_bitmap::Index>, group: Option<&mut AdmissionCounts>, extrema: Option<ExtremaCodes>,
    ) -> Result<PendingAdmission<W>> {
        if rows == 0 || rows > SORT_PORTION_ROWS || self.active_bits == 0 || self.active_bits > W::BITS {
            return Err("counted admission needs one nonempty sort portion of active keys".into());
        }
        if index.is_some() && W::BITS != 64 { return Err("pair membership needs a single-lane key".into()); }
        crate::stats::record_sort(crate::stats::SortKind::Canonical, rows, self.active_bits, W::BITS != 64);
        let counts = match group {
            Some(group) => group.ticket(self.pool)?,
            // Zeroed: the flag pass accumulates the distinct word.
            None => CountTicket::Single(Native::new(self.pool, 2)?),
        };
        let args = extrema.as_ref().map_or(NO_EXTREMA, ExtremaCodes::args);
        if small_admission_fits::<W>(rows) {
            let output = self.small_fresh(input, rows, accepted, counts.ptr(), args)?;
            return Ok(PendingAdmission { output, counts, extrema });
        }
        crate::stats::trace_step(self.pool, "sort/portion-counted", rows, std::mem::size_of::<W>());
        let cub = rccl_cub::cuda::Program::load(self.pool.context())?;
        let launch = cub.on(self.pool.stream())?;
        let distinct = counts.ptr().wrapping_add(1);
        // SAFETY: stable select initializes the counted prefix: the first
        // occurrence of each absent key, in sorted order, hence unique.
        let output = unsafe { Buffer::<W>::uninitialized(self.pool.clone(), rows)? };
        let mut fresh = CountWord(counts.ptr() as u64);
        let mut workspace = rccl_cub::thrust_integration::compaction_workspace_in(self.pool.resource(), &launch, rows)?;
        crate::stats::trace_step(self.pool, "subtract", rows, std::mem::size_of::<W>() + 4);
        crate::phases::admission_scope!(c"admit/counted-subtract", rows);
        if W::BITS == 64 {
            let sorted = stable_keys(self.pool, &launch, input, rows, self.active_bits)?;
            let flags = match index {
                Some(index) => {
                    // SAFETY: the pair kernel initializes every flag below `rows`.
                    let flags = unsafe { Buffer::<u32>::uninitialized(self.pool.clone(), rows)? };
                    let runs = Buffer::from_host_async(self.pool.clone(), accepted)?;
                    index.absent(sorted.ptr().cast(), rows, flags.ptr(), runs.ptr().cast(),
                        accepted.len().try_into()?, distinct, args)?;
                    flags
                }
                None => self.absent_flags(sorted.ptr(), std::ptr::null(), rows, accepted, distinct, args)?,
            };
            rccl_cub::thrust_integration::device_select_flagged(
                &launch, DeviceSliceRead::new(sorted.ptr().cast_const()), DeviceSliceRead::new(flags.ptr()),
                DeviceSliceWrite::new(output.ptr()), &mut fresh, rows, &mut workspace,
            )?;
        } else {
            // The permutation owner lives until its consumers are enqueued.
            let permutation = stable_row_order(
                self.pool, &self.module, &launch, input.cast(), rows, self.active_bits,
                W::BITS / 64, W::MS_FIRST, self.params.block_threads,
            )?;
            let order = permutation.get().cu_deviceptr() as *const u32;
            let flags = self.absent_flags(input, order, rows, accepted, distinct, args)?;
            let sorted = rccl_cub::DeviceMap::new(DeviceSliceRead::new(order), move |row: u32| unsafe {
                *input.add(row as usize)
            });
            rccl_cub::thrust_integration::device_select_flagged(
                &launch, sorted, DeviceSliceRead::new(flags.ptr()),
                DeviceSliceWrite::new(output.ptr()), &mut fresh, rows, &mut workspace,
            )?;
        }
        Ok(PendingAdmission { output, counts, extrema })
    }

    /// Make submitted hash claims admissible without observing their status:
    /// pad `[claims, capacity)` with the first claim (a duplicate, never a
    /// first occurrence after the counted sort), or zero every slot of an exhausted pass.
    pub(crate) fn pad_claims<W: Word>(&self, claims: &Buffer<W>, status: &Buffer<u32>) -> Result<()> {
        let threads = self.params.block_threads;
        let initial = self.module.prepare_pad_claims::<W>(LaunchConfig1D::new(1, threads, 0))?;
        let grid = cq_gpu_runtime::launch_grid_for_kernel(
            initial.function(), claims.len().div_ceil(threads as usize).max(1), threads, 0,
        )?;
        self.module.pad_claims::<W>(
            self.pool.stream(), &self.module.prepare_pad_claims::<W>(LaunchConfig1D::new(grid, threads, 0))?,
            claims.ptr(), u32::try_from(claims.len())?, status.ptr().cast_const(),
        )?;
        Ok(())
    }

    /// An exhausted claim pass replaces its ticket's distinct word with
    /// `u64::MAX`: the publication then replays its original bag exactly.
    pub(crate) fn mark_replay<W: Word>(&self, status: &Buffer<u32>, pending: &PendingAdmission<W>) -> Result<()> {
        let config = cuda_core::simt::LaunchConfig { grid_dim: (1, 1, 1), block_dim: (32, 1, 1), shared_mem_bytes: 0 };
        // SAFETY: one warp reads two initialized status words and writes one
        // ticket word on this stream, after the admission that wrote it.
        unsafe {
            self.module.mark_replay(self.pool.stream(), config, status.ptr().cast_const(), pending.counts.ptr())?;
        }
        Ok(())
    }

    /// Admit `rows` keys (`small_admission_fits`) in one block launch: sorted,
    /// deduplicated, and absent from every `accepted` run. The device counts
    /// are `[kept, distinct before subtraction]`.
    fn small_fresh<W: Word>(
        &self, input: *const W, rows: usize, accepted: &[RunView<W>],
        counts: *mut u64, extrema: (ExtremaFields, *mut u64),
    ) -> Result<Buffer<W>> {
        self.small_launch(input, rows, accepted, counts, None, extrema)
    }

    pub(crate) fn small_launch<W: Word>(
        &self, input: *const W, rows: usize, accepted: &[RunView<W>], counts: *mut u64,
        cut: Option<(*const u32, *const u32, FieldMoves)>, (fields, extrema): (ExtremaFields, *mut u64),
    ) -> Result<Buffer<W>> {
        if !small_admission_fits::<W>(rows) {
            return Err("small admission exceeds its block".into());
        }
        crate::stats::trace_step(self.pool, "sort/small-fresh", rows, std::mem::size_of::<W>());
        let descriptors = if accepted.is_empty() {
            None
        } else {
            crate::stats::record_work(|work| {
                work.descriptor_materializations += 1;
                work.descriptor_bytes += std::mem::size_of_val(accepted) as u64;
            });
            Some(Buffer::from_host_async(self.pool.clone(), accepted)?)
        };
        let size = small_block_keys(rows);
        // SAFETY: the block writes the kept prefix and both counts.
        let output = unsafe { Buffer::<W>::uninitialized(self.pool.clone(), rows)? };
        let config = cuda_core::simt::LaunchConfig {
            grid_dim: (1, 1, 1),
            block_dim: (size.min(SMALL_BLOCK_THREADS) as u32, 1, 1),
            shared_mem_bytes: small_shared_bytes::<W>(size) as u32,
        };
        // SAFETY: one block of at most 512 threads within the kernel's launch
        // bounds; `size` keys plus scan words fit the static shared-memory
        // limit; input and descriptors are ready on this stream.
        let views = descriptors.as_ref().map_or(std::ptr::null(), |views| views.ptr().cast_const());
        unsafe {
            if let Some((live, failed, moves)) = cut {
                self.module.small_fresh_cut::<W>(
                    self.pool.stream(), config, input, rows as u32, live, failed, moves,
                    size as u32, views, accepted.len() as u32, output.ptr(), counts, fields, extrema,
                )?;
            } else {
                self.module.small_fresh::<W>(
                    self.pool.stream(), config, input, rows as u32, size as u32, views,
                    accepted.len() as u32, output.ptr(), counts, fields, extrema,
                )?;
            }
        }
        Ok(output)
    }

    /// Fold the extrema of `keys[..n]` into admission codes; `n` is the
    /// device count at a non-null `live`, else `rows`. No-op without codes.
    pub(crate) fn fold_extrema<W: Word>(
        &self, keys: *const W, rows: usize, live: *const u64, (fields, extrema): (ExtremaFields, *mut u64),
    ) -> Result<()> {
        if extrema.is_null() || rows == 0 { return Ok(()); }
        let threads = self.params.block_threads;
        let initial = self.module.prepare_fresh_extrema::<W>(LaunchConfig1D::new(1, threads, 0))?;
        let grid = cq_gpu_runtime::launch_grid_for_kernel(
            initial.function(), rows.div_ceil(threads as usize), threads, 0,
        )?;
        self.module.fresh_extrema::<W>(
            self.pool.stream(), &self.module.prepare_fresh_extrema::<W>(LaunchConfig1D::new(grid, threads, 0))?,
            keys, rows as u64, live, fields, extrema,
        )?;
        Ok(())
    }

    /// One generation's i64 `(min, max)` pairs per relation column, from
    /// an admission of `fresh` keys: the delta's pairs, and their union with
    /// the previous FULL generation's pairs `old`.
    pub(crate) fn finish_extrema(
        &self, codes: &ExtremaCodes, fresh: usize, old: Option<&Buffer<i64>>,
    ) -> Result<Option<(Buffer<i64>, Option<Buffer<i64>>)>> {
        let Some(words) = &codes.codes else { return Ok(None) };
        let columns = codes.fields.columns();
        // SAFETY: the single finishing thread writes every pair below.
        let words_per_result = 2 * columns as usize;
        if old.is_some_and(|old| old.len() != words_per_result) {
            return Err("previous generation extrema differ in columns".into());
        }
        let delta = unsafe { Buffer::<i64>::uninitialized(self.pool.clone(), words_per_result)? };
        let full = if old.is_some() {
            Some(unsafe { Buffer::<i64>::uninitialized(self.pool.clone(), words_per_result)? })
        } else { None };
        let config = cuda_core::simt::LaunchConfig { grid_dim: (1, 1, 1), block_dim: (32, 1, 1), shared_mem_bytes: 0 };
        // SAFETY: one thread reads initialized codes and old pairs, and writes
        // both new immutable generations on this stream.
        unsafe {
            self.module.finish_extrema(
                self.pool.stream(), config, words.ptr().cast_const(), columns, codes.fields.valid(), fresh as u64,
                old.map_or(std::ptr::null(), |old| old.ptr().cast_const()), delta.ptr(),
                full.as_ref().map_or(std::ptr::null_mut(), |f| f.ptr()),
            )?;
        }
        Ok(Some((delta, full)))
    }
    pub(crate) fn subtract<W: Word>(&self, unique: &SortedBatch<W>, accepted: &[RunView<W>]) -> Result<SortedBatch<W>> {
        let rows = unique.len();
        crate::stats::trace_step(self.pool, "subtract", rows, std::mem::size_of::<W>() + 4);
        crate::phases::admission_scope!(c"admit/plain-subtract", rows);
        let flags = self.absent_flags(unique.buffer.ptr(), std::ptr::null(), rows, accepted, std::ptr::null_mut(), NO_EXTREMA)?;
        // SAFETY: the stable select initializes the reported prefix.
        let output = unsafe { Buffer::<W>::uninitialized(self.pool.clone(), rows)? };
        self.select_flagged(unique, &flags, output)
    }

    /// One flag per occurrence `keys[order[i]]` (`keys[i]` for a null
    /// `order`), `i < rows`: absent from every accepted run. A non-null
    /// `heads` word marks the occurrences sorted with duplicates: only the
    /// first of each equal run is flagged, and their number is added to it.
    /// Absent keys fold into `extrema` codes when given.
    fn absent_flags<W: Word>(
        &self, keys: *const W, order: *const u32, rows: usize, accepted: &[RunView<W>], heads: *mut u64,
        (fields, extrema): (ExtremaFields, *mut u64),
    ) -> Result<Buffer<u32>> {
        let descriptors = {
            crate::phases::admission_scope!(c"admit/member-upload");
            Buffer::from_host_async(self.pool.clone(), accepted)?
        };
        crate::stats::record_work(|work| {
            work.descriptor_materializations += 1;
            work.descriptor_bytes += (accepted.len() * std::mem::size_of::<RunView<W>>()) as u64;
        });
        // SAFETY: the flag kernel initializes every flag below `rows`.
        let flags = unsafe { Buffer::<u32>::uninitialized(self.pool.clone(), rows)? };
        let initial = self.module.prepare_absent::<W>(LaunchConfig1D::new(
            1,
            self.params.block_threads,
            0,
        ))?;
        let grid = cq_gpu_runtime::launch_grid_for_kernel(
            initial.function(),
            rows.div_ceil(self.params.block_threads as usize),
            self.params.block_threads,
            0,
        )?;
        let config = LaunchConfig1D::new(grid, self.params.block_threads, 0);
        self.module.absent::<W>(
            self.pool.stream(),
            &self.module.prepare_absent::<W>(config)?,
            keys,
            order,
            rows as u64,
            descriptors.ptr(),
            accepted.len() as u32,
            heads,
            flags.ptr(),
            fields,
            extrema,
        )?;
        Ok(flags)
    }

    pub(crate) fn subtract_indexed<W: Word>(&self, unique: &SortedBatch<W>, index: &crate::pair_bitmap::Index,
        accepted: &[RunView<W>]) -> Result<SortedBatch<W>> {
        let rows = unique.len();
        crate::stats::trace_step(self.pool, "subtract/bitmap", rows, std::mem::size_of::<W>() + 4);
        crate::phases::admission_scope!(c"admit/bitmap-subtract", rows);
        let flags = unsafe { Buffer::<u32>::uninitialized(self.pool.clone(), rows)? };
        let output = unsafe { Buffer::<W>::uninitialized(self.pool.clone(), rows)? };
        if W::BITS != 64 { return Err("pair membership needs a single-lane key".into()); }
        let runs = Buffer::from_host_async(self.pool.clone(), accepted)?;
        index.absent(unique.buffer.ptr().cast(), rows, flags.ptr(), runs.ptr().cast(), accepted.len().try_into()?,
            std::ptr::null_mut(), NO_EXTREMA)?;
        self.select_flagged(unique, &flags, output)
    }

    /// Stable flagged selection of `unique`'s rows into `output`, with one count readback.
    fn select_flagged<W: Word>(&self, unique: &SortedBatch<W>, flags: &Buffer<u32>, output: Buffer<W>) -> Result<SortedBatch<W>> {
        let rows = unique.len();
        let cub = rccl_cub::cuda::Program::load(self.pool.context())?;
        let launch = cub.on(self.pool.stream())?;
        // SAFETY: the select scatter writes its count word.
        let mut count = unsafe { Native::<u64>::uninit(self.pool, 1)? };
        let mut workspace = rccl_cub::thrust_integration::compaction_workspace_in(
            self.pool.resource(),
            &launch,
            rows,
        )?;
        rccl_cub::thrust_integration::device_select_flagged(
            &launch,
            DeviceSliceRead::new(unique.buffer.ptr().cast_const()),
            DeviceSliceRead::new(flags.ptr()),
            DeviceSliceWrite::new(output.ptr()),
            count.get_mut(),
            rows,
            &mut workspace,
        )?;
        let fresh = read_count(self.pool, count.get())?;
        // SAFETY: stable selection preserves sorted uniqueness of the input.
        unsafe { SortedBatch::from_sorted(output, fresh) }
    }
    pub(crate) fn merge<W: Word>(&self, first: &SortedBatch<W>, second: &SortedBatch<W>) -> Result<SortedBatch<W>> {
        let rows = first
            .len()
            .checked_add(second.len())
            .ok_or("merged length overflow")?;
        crate::phases::admission_scope!(c"admit/plain-merge", rows);
        crate::stats::record_work(|work| work.merges += 1);
        crate::stats::trace_step(self.pool, "merge", rows, std::mem::size_of::<W>());
        // SAFETY: merge writes every output element before publication.
        let mut output = Output(unsafe { Buffer::uninitialized(self.pool.clone(), rows)? });
        if W::BITS > 128 {
            let tiles = rows.div_ceil(self.params.merge_tile_rows as usize);
            let initial = self.module.prepare_merge_wide::<W>(LaunchConfig1D::new(
                1,
                self.params.block_threads,
                0,
            ))?;
            let grid = cq_gpu_runtime::launch_grid_for_kernel(
                initial.function(),
                tiles.div_ceil(self.params.block_threads as usize),
                self.params.block_threads,
                0,
            )?;
            let config = LaunchConfig1D::new(grid, self.params.block_threads, 0);
            self.module.merge_wide::<W>(
                self.pool.stream(),
                &self.module.prepare_merge_wide::<W>(config)?,
                first.view(),
                second.view(),
                output.0.ptr(),
                self.params.merge_tile_rows as usize,
            )?;
            // SAFETY: disjoint merge-path tiles initialize the sorted union.
            return unsafe { SortedBatch::from_sorted(output.0, rows) };
        }
        let cub = rccl_cub::cuda::Program::load(self.pool.context())?;
        let launch = cub.on(self.pool.stream())?;
        let partitions = rccl_cub::thrust_integration::device_merge_partition_count::<W>(
            first.len(),
            second.len(),
        )?;
        let mut partitions = Native::<usize>::new(&self.pool, partitions)?;
        let mut workspace = rccl_cub::DeviceMergeWorkspace::__from_partitions(partitions.get_mut());
        rccl_cub::device_merge_keys(
            &launch,
            first,
            second,
            &mut workspace,
            &mut output,
            |a: &W, b: &W| a.compare(b),
        )?;
        // SAFETY: merging disjoint sorted unique runs produces a sorted unique run.
        unsafe { SortedBatch::from_sorted(output.0, rows) }
    }
}

type DeviceBuffer<T> = rccl_memory::DeviceBuffer<'static, T, &'static MemoryResource>;
type RadixWorkspace = rccl_cub::DeviceRadixSortBufferWorkspace<
    DeviceBuffer<u64>, DeviceBuffer<i32>, DeviceBuffer<i32>,
>;

// Borrowed RCCL storage drops before its retained, stable-address pool.
pub(crate) struct Native<T: DeviceCopy> {
    buffer: DeviceBuffer<T>,
    _pool: Arc<Pool>,
}
impl<T: DeviceCopy> Native<T> {
    pub(crate) fn new(pool: &Arc<Pool>, rows: usize) -> Result<Self> {
        let owner = pool.clone();
        // SAFETY: the Arc retains both allocator and stream until buffer drops.
        let retained: &'static Pool = unsafe { &*Arc::as_ptr(&owner) };
        Ok(Self {
            buffer: DeviceBuffer::zeroed_in(retained.resource(), retained.stream(), rows)?,
            _pool: owner,
        })
    }
    /// Storage without the zeroing memset of [`Self::new`].
    /// # Safety
    /// Stream-ordered writers must initialize every element a reader reads.
    pub(crate) unsafe fn uninit(pool: &Arc<Pool>, rows: usize) -> Result<Self> {
        let owner = pool.clone();
        // SAFETY: the Arc retains both allocator and stream until buffer drops.
        let retained: &'static Pool = unsafe { &*Arc::as_ptr(&owner) };
        let buffer = rccl_memory::DeviceUninitBuffer::new_in(retained.resource(), retained.stream(), rows)?;
        // SAFETY: forwarded; device words carry no validity invariant of their own.
        Ok(Self { buffer: unsafe { buffer.assume_init() }, _pool: owner })
    }
    pub(crate) fn get(&self) -> &DeviceBuffer<T> {
        &self.buffer
    }
    pub(crate) fn get_mut(&mut self) -> &mut DeviceBuffer<T> {
        &mut self.buffer
    }
}
thread_local! {
    static RADIX_CONTROLS: std::cell::RefCell<Vec<(bool, usize, RadixWorkspace, Arc<Pool>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn release_radix_controls() {
    RADIX_CONTROLS.with(|cache| cache.borrow_mut().clear());
}
struct RadixScratch {
    workspace: Option<RadixWorkspace>,
    rows: usize,
    pairs: bool,
    _pool: Arc<Pool>,
}
impl Drop for RadixScratch {
    fn drop(&mut self) {
        let Some(workspace) = self.workspace.take() else { return };
        let entry = (self.pairs, self.rows, workspace, self._pool.clone());
        let _ = RADIX_CONTROLS.try_with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.retain(|entry| Arc::ptr_eq(&entry.3, &self._pool));
            if let Some(index) = cache.iter().position(|entry| entry.0 == self.pairs) {
                if cache[index].1 >= self.rows { return; }
                cache.remove(index);
            }
            cache.push(entry);
        });
    }
}
impl RadixScratch {
    fn new(pool: &Arc<Pool>, launch: &rccl_cub::cuda::Launch<'_, '_>, rows: usize, pairs: bool) -> Result<Self> {
        if let Some((_, capacity, workspace, owner)) = RADIX_CONTROLS.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.retain(|entry| Arc::ptr_eq(&entry.3, pool));
            cache.iter().position(|entry| entry.0 == pairs && entry.1 >= rows)
                .map(|index| cache.remove(index))
        }) {
            return Ok(Self { workspace: Some(workspace), rows: capacity, pairs, _pool: owner });
        }
        let owner = pool.clone();
        assert!(std::ptr::eq(launch.stream(), pool.stream().as_ref()));
        // SAFETY: the Arc retains the allocator and this exact stream until
        // workspace destruction. The program lifetime is not extended.
        let retained: &'static Pool = unsafe { &*Arc::as_ptr(&owner) };
        let launch: rccl_cub::cuda::Launch<'static, '_> = unsafe { std::mem::transmute(*launch) };
        let workspace = if pairs {
            rccl_cub::device_radix_sort_pairs_buffer_workspace_in::<u64, u32, _>(
                retained.resource(), &launch, rows,
            )?
        } else {
            rccl_cub::device_radix_sort_keys_buffer_workspace_in::<u64, _>(
                retained.resource(), &launch, rows,
            )?
        };
        Ok(Self { workspace: Some(workspace), rows, pairs, _pool: owner })
    }
}

/// A live prefix of exclusively borrowed scratch. Capacity is not sort length.
struct SortPrefix<'a, T: DeviceCopy> {
    buffer: &'a mut DeviceBuffer<T>,
    rows: usize,
}
impl<'a, T: DeviceCopy> SortPrefix<'a, T> {
    fn new(buffer: &'a mut Native<T>, rows: usize) -> Self {
        assert!(rows <= buffer.get().len());
        Self {
            buffer: buffer.get_mut(),
            rows,
        }
    }
    fn ptr(&self) -> u64 {
        self.buffer.cu_deviceptr()
    }
}
impl<T: DeviceCopy> rccl_cub::DeviceRange for SortPrefix<'_, T> {
    fn len(&self) -> usize {
        self.rows
    }
}
// SAFETY: the checked prefix retains an exclusive borrow of its live owner.
unsafe impl<T: DeviceCopy> cuda_host::KernelSliceArg for SortPrefix<'_, T> {
    type Elem = T;
    fn cu_deviceptr(&self) -> u64 {
        self.ptr()
    }
    fn len(&self) -> usize {
        self.rows
    }
}
unsafe impl<T: DeviceCopy> cuda_host::KernelSliceArgMut for SortPrefix<'_, T> {}

pub(crate) struct KeySortScratch {
    first: Native<u64>,
    alternate: Native<u64>,
    controls: RadixScratch,
}
impl KeySortScratch {
    pub(crate) fn new(
        pool: &Arc<Pool>,
        launch: &rccl_cub::cuda::Launch<'_, '_>,
        rows: usize,
    ) -> Result<Self> {
        // SAFETY: sort reads only the prefix its copy and radix passes write.
        Ok(Self {
            first: unsafe { Native::uninit(pool, rows)? },
            alternate: unsafe { Native::uninit(pool, rows)? },
            controls: RadixScratch::new(pool, launch, rows, false)?,
        })
    }
    pub(crate) fn capacity(&self) -> usize {
        self.first.get().len()
    }

    pub(crate) fn sort(
        &mut self,
        pool: &Arc<Pool>,
        launch: &rccl_cub::cuda::Launch<'_, '_>,
        input: *const u64,
        rows: usize,
        bits: u32,
    ) -> Result<*const u64> {
        unsafe {
            cuda_core::simt::memory::memcpy_dtod_async(
                self.first.get().cu_deviceptr(),
                input as u64,
                rows * 8,
                pool.stream().cu_stream(),
            )?;
        }
        let mut first = SortPrefix::new(&mut self.first, rows);
        let mut alternate = SortPrefix::new(&mut self.alternate, rows);
        let mut buffers = rccl_cub::DoubleBuffer::new(&mut first, &mut alternate)
            .ok_or("unequal scalar radix buffers")?;
        rccl_cub::device_radix_sort_keys_buffer(
            launch,
            &mut buffers,
            0..bits,
            self.controls.workspace.as_mut().unwrap(),
        )?;
        Ok(buffers.current().ptr() as *const u64)
    }
}

pub(crate) struct RowSortScratch {
    first: Native<u64>,
    alternate: Native<u64>,
    indices: Native<u32>,
    alternate_indices: Native<u32>,
    controls: RadixScratch,
}
impl RowSortScratch {
    pub(crate) fn new(
        pool: &Arc<Pool>,
        launch: &rccl_cub::cuda::Launch<'_, '_>,
        rows: usize,
    ) -> Result<Self> {
        // SAFETY: lane 0's gather writes every value and order slot of the
        // sorted prefix; later passes read only slots earlier passes wrote.
        Ok(Self {
            first: unsafe { Native::uninit(pool, rows)? },
            alternate: unsafe { Native::uninit(pool, rows)? },
            indices: unsafe { Native::uninit(pool, rows)? },
            alternate_indices: unsafe { Native::uninit(pool, rows)? },
            controls: RadixScratch::new(pool, launch, rows, true)?,
        })
    }
    pub(crate) fn capacity(&self) -> usize {
        self.first.get().len()
    }

    pub(crate) fn sort(
        &mut self,
        pool: &Arc<Pool>,
        module: &run_kernels::LoadedModule,
        launch: &rccl_cub::cuda::Launch<'_, '_>,
        input: *const u64,
        rows: usize,
        bits: u32,
        physical_lanes: u32,
        ms_first: bool,
        block_threads: u32,
    ) -> Result<*const u32> {
        if rows > u32::MAX as usize || bits == 0 || bits.div_ceil(64) > physical_lanes
            || block_threads != 256
        {
            return Err("invalid stable row sort dimensions or launch width".into());
        }
        let lanes = bits.div_ceil(64);
        let mut first = SortPrefix::new(&mut self.first, rows);
        let mut alternate = SortPrefix::new(&mut self.alternate, rows);
        let mut indices = SortPrefix::new(&mut self.indices, rows);
        let mut alternate_indices = SortPrefix::new(&mut self.alternate_indices, rows);
        let mut buffers = rccl_cub::DoubleBuffer::paired(
            (&mut first, &mut indices),
            (&mut alternate, &mut alternate_indices),
        )
        .ok_or("unequal lane radix buffers")?;
        let initial = module.prepare_gather_lane(LaunchConfig1D::new(1, block_threads, 0))?;
        let grid = cq_gpu_runtime::launch_grid_for_kernel(
            initial.function(),
            rows.div_ceil(block_threads as usize),
            block_threads,
            0,
        )?;
        let prepared = module.prepare_gather_lane(LaunchConfig1D::new(grid, block_threads, 0))?;
        // Stable least-significant-lane passes retain full-row order.
        for lane in 0..lanes {
            let (values, order) = buffers.current_mut();
            module.gather_lane(
                pool.stream(),
                &prepared,
                input,
                rows as u32,
                lane,
                physical_lanes,
                ms_first,
                values.ptr() as *mut u64,
                order.ptr() as *mut u32,
            )?;
            rccl_cub::device_radix_sort_pairs_buffer(
                launch,
                &mut buffers,
                0..(bits - lane * 64).min(64),
                self.controls.workspace.as_mut().unwrap(),
            )?;
        }
        Ok(buffers.current().1.ptr() as *const u32)
    }
}
pub(crate) fn read_count(pool: &Pool, buffer: &DeviceBuffer<u64>) -> Result<usize> {
    read_counts::<1>(pool, buffer).map(|[count]| count)
}

/// The first `N` initialized device counts of `buffer`, in one readback.
pub(crate) fn read_counts<const N: usize>(pool: &Pool, buffer: &DeviceBuffer<u64>) -> Result<[usize; N]> {
    crate::phases::admission_scope!(c"admit/count-readback");
    if buffer.len() < N {
        return Err("count readback exceeds its buffer".into());
    }
    let mut counts = [0_u64; N];
    read_words(pool, buffer.cu_deviceptr(), &mut counts)?;
    let mut result = [0; N];
    for (slot, count) in result.iter_mut().zip(counts) { *slot = usize::try_from(count)?; }
    Ok(result)
}

pub(super) fn read_words(pool: &Pool, src: u64, counts: &mut [u64]) -> Result<()> {
    // SAFETY: callers pass initialized stream-local u64s; the destination
    // remains borrowed until the same stream is synchronized.
    unsafe {
        cuda_core::simt::memory::memcpy_dtoh_async(
            counts.as_mut_ptr(),
            src,
            std::mem::size_of_val(counts),
            pool.stream().cu_stream(),
        )?;
    }
    crate::record_readback();
    pool.stream().synchronize()?;
    Ok(())
}

/// The stable sorting permutation of an initialized packed-word prefix.
///
/// Least-significant-lane-first stable radix passes over row indices keep
/// equal words in input order, so the permutation also orders occurrences.
/// Shared by full-key set canonicalization and occurrence-preserving grouped radix runs.
pub(crate) fn stable_order<W: Word>(
    pool: &Arc<Pool>,
    module: &run_kernels::LoadedModule,
    launch: &rccl_cub::cuda::Launch<'_, '_>,
    input: &Buffer<W>,
    rows: usize,
    block_threads: u32,
    active_bits: u32,
) -> Result<Native<u32>> {
    stable_row_order(
        pool,
        module,
        launch,
        input.ptr().cast(),
        rows,
        active_bits,
        W::BITS / 64,
        W::MS_FIRST,
        block_threads,
    )
}

/// Stable row ordering shared by typed words and runtime-sized encoded rows.
/// `bits` records significant bits; padding above it must be zero.
/// `physical_lanes` is the row stride, independent of the active lane count.
pub(crate) fn stable_row_order(
    pool: &Arc<Pool>,
    module: &run_kernels::LoadedModule,
    launch: &rccl_cub::cuda::Launch<'_, '_>,
    input: *const u64,
    rows: usize,
    bits: u32,
    physical_lanes: u32,
    ms_first: bool,
    block_threads: u32,
) -> Result<Native<u32>> {
    let mut scratch = RowSortScratch::new(pool, launch, rows)?;
    let current = scratch.sort(
        pool,
        module,
        launch,
        input,
        rows,
        bits,
        physical_lanes,
        ms_first,
        block_threads,
    )?;
    Ok(if current as u64 == scratch.indices.get().cu_deviceptr() {
        scratch.indices
    } else {
        scratch.alternate_indices
    })
}

/// Affine pooled output reinterpreted as scalar lanes only after checking that
/// the sealed Word type occupies exactly one u64 (u64 or [u64; 1]).
struct ScalarOutput<W: Word>(Buffer<W>);
impl<W: Word> rccl_cub::DeviceRange for ScalarOutput<W> {
    fn len(&self) -> usize { self.0.len() }
}
// SAFETY: only stable_keys constructs this wrapper, after checking its layout.
unsafe impl<W: Word> cuda_host::KernelSliceArg for ScalarOutput<W> {
    type Elem = u64;
    fn cu_deviceptr(&self) -> u64 { self.0.cu_deviceptr() }
    fn len(&self) -> usize { self.0.len() }
}
unsafe impl<W: Word> cuda_host::KernelSliceArgMut for ScalarOutput<W> {}

/// Direct stable scalar sort with a pooled output that can be adopted whole.
fn stable_keys<W: Word>(
    pool: &Arc<Pool>,
    launch: &rccl_cub::cuda::Launch<'_, '_>,
    input: *const W,
    rows: usize,
    bits: u32,
) -> Result<Buffer<W>> {
    if W::BITS != 64 || bits > 64 {
        return Err("scalar radix sort requires one physical lane".into());
    }
    let mut first = ScalarOutput(unsafe { Buffer::<W>::uninitialized(pool.clone(), rows)? });
    let mut alternate = ScalarOutput(unsafe { Buffer::<W>::uninitialized(pool.clone(), rows)? });
    unsafe {
        cuda_core::simt::memory::memcpy_dtod_async(
            first.0.cu_deviceptr(), input as u64, rows * 8,
            pool.stream().cu_stream(),
        )?;
    }
    let mut controls = RadixScratch::new(pool, launch, rows, false)?;
    let first_is_current = {
        let mut buffers = rccl_cub::DoubleBuffer::new(&mut first, &mut alternate)
            .ok_or("unequal scalar radix buffers")?;
        rccl_cub::device_radix_sort_keys_buffer(
            launch, &mut buffers, 0..bits, controls.workspace.as_mut().unwrap(),
        )?;
        buffers.current_is_first()
    };
    Ok(if first_is_current { first.0 } else { alternate.0 })
}

/// Stable merge-path co-rank: how many `first` rows precede output `diagonal`
/// when equal words take the first run before the second.
/// # Safety
/// Both pointers must address initialized sorted words of the given lengths.
#[inline(always)]
pub(crate) unsafe fn corank<W: Word>(
    first: *const W,
    first_len: usize,
    second: *const W,
    second_len: usize,
    diagonal: usize,
) -> usize {
    let mut lo = diagonal.saturating_sub(second_len);
    let mut hi = diagonal.min(first_len);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let other = diagonal - mid;
        if other > 0
            && mid < first_len
            && !unsafe { &*first.add(mid) }
                .compare(unsafe { &*second.add(other - 1) })
                .is_gt()
        {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

// FNV fold on complete lanes, then avalanche before splitting bucket/fingerprint.
#[inline(always)]
fn row_hash<W: Word>(key: &W) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let mut lane = 0;
    while lane < W::BITS / 64 {
        h = (h ^ key.lane(lane)).wrapping_mul(0x100000001b3);
        lane += 1;
    }
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d049bb133111eb);
    h ^ (h >> 31)
}

#[cuda_host::cuda_module]
pub(crate) mod run_kernels {
    use crate::{runs::RunView, Word};
    use cuda_device::{kernel, launch_bounds, launch_contract, thread, DynamicSharedArray};

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn hash_insert<W: Word>(
        input: *const W, rows: u32, table: *mut u64, mask: u32,
        output: *mut W, capacity: u32, status: *mut u32,
    ) {
        use cuda_device::{atomic::{AtomicOrdering::Relaxed, DeviceAtomicU32, DeviceAtomicU64}, warp};
        let lane = warp::lane_id();
        let stride = thread::gridDim_x() as usize * 256;
        let mut start = thread::index_1d().get() as usize - lane as usize;
        let failed = unsafe { DeviceAtomicU32::from_ptr(status.add(1)) };
        while start < rows as usize {
            // Bail out of a mispredicted admission as soon as another warp
            // exhausts the table. All lanes must still agree on the ballot.
            if warp::ballot_sync(u32::MAX, lane == 0 && failed.load(Relaxed) != 0) != 0 {
                break;
            }
            let row = start + lane as usize;
            let mut won = false;
            let mut key = W::zero();
            if row < rows as usize {
                key = unsafe { *input.add(row) };
                let hash = super::row_hash(&key);
                let tag = hash & 0xffff_ffff_0000_0000;
                let entry = tag | (row as u64 + 1);
                let mut i = hash as u32;
                let mut probes = 0;
                loop {
                    let slot = unsafe { DeviceAtomicU64::from_ptr(table.add((i & mask) as usize)) };
                    let mut other = slot.load(Relaxed);
                    if other == 0 {
                        match slot.compare_exchange(0, entry, Relaxed, Relaxed) {
                            Ok(_) => { won = true; break; }
                            Err(observed) => other = observed,
                        }
                    }
                    if other >> 32 == tag >> 32 {
                        let representative = unsafe { &*input.add((other as u32 - 1) as usize) };
                        if key.compare(representative).is_eq() { break; }
                    }
                    probes += 1;
                    if probes == 128 { failed.store(1, Relaxed); break; }
                    i = i.wrapping_add(1);
                }
            }
            let winners = warp::ballot_sync(u32::MAX, won);
            if winners != 0 {
                let base = if lane == 0 {
                    unsafe { DeviceAtomicU32::from_ptr(status) }.fetch_add(winners.count_ones(), Relaxed)
                } else { 0 };
                let base = warp::shuffle_u64_sync(u32::MAX, base as u64, 0) as u32;
                if won {
                    let pos = base + (winners & warp::lanemask_lt()).count_ones();
                    if pos < capacity { unsafe { *output.add(pos as usize) = key; } }
                    else { failed.store(1, Relaxed); }
                }
            }
            start += stride;
        }
    }

    /// Pad `[claims, capacity)` with the first claim so a deduplicating sort
    /// of all `capacity` slots yields exactly the claimed keys. An exhausted
    /// pass (or an impossible claim count) zeroes every slot: its counts are
    /// discarded by `mark_replay`, but no uninitialized word is ever sorted.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn pad_claims<W: Word>(output: *mut W, capacity: u32, status: *const u32) {
        let claims = unsafe { *status };
        let failed = unsafe { *status.add(1) } != 0 || claims == 0 || claims > capacity;
        let mut row = thread::index_1d().get() as usize;
        let stride = thread::gridDim_x() as usize * 256;
        while row < capacity as usize {
            unsafe {
                if failed {
                    *output.add(row) = W::zero();
                } else if row >= claims as usize {
                    *output.add(row) = *output;
                }
            }
            row += stride;
        }
    }

    /// An exhausted (or claimless) pass marks its admission summary for
    /// exact replay, matching `pad_claims`' failure test on a nonempty bag.
    #[kernel]
    pub fn mark_replay(status: *const u32, counts: *mut u64) {
        if thread::threadIdx_x() == 0 && unsafe { *status.add(1) != 0 || *status == 0 } {
            unsafe { *counts.add(1) = u64::MAX; }
        }
    }

    /// Each thread finds one merge-path diagonal, then merges a bounded tile.
    /// Tiles partition the output, so rows need neither atomics nor scratch.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn merge_wide<W: Word>(
        first: RunView<W>,
        second: RunView<W>,
        output: *mut W,
        merge_tile_rows: usize,
    ) {
        let rows = first.len + second.len;
        let mut tile = thread::index_1d().get() as usize;
        let stride = thread::gridDim_x() as usize * 256;
        let tiles = rows.div_ceil(merge_tile_rows);
        while tile < tiles {
            let start = tile * merge_tile_rows;
            let end = start + (rows - start).min(merge_tile_rows);
            // Find how many first-run rows precede this output diagonal.
            // Equal keys prefer the first run, matching the merge below.
            let lo =
                unsafe { crate::runs::corank(first.ptr, first.len, second.ptr, second.len, start) };
            let mut a = lo;
            let mut b = start - lo;
            let mut row = start;
            while row < end {
                let take_first = a < first.len
                    && (b == second.len
                        || !unsafe { &*first.ptr.add(a) }
                            .compare(unsafe { &*second.ptr.add(b) })
                            .is_gt());
                unsafe {
                    if take_first {
                        *output.add(row) = *first.ptr.add(a);
                        a += 1;
                    } else {
                        *output.add(row) = *second.ptr.add(b);
                        b += 1;
                    }
                }
                row += 1;
            }
            tile += stride;
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn gather_sorted<W: Word>(input: *const W, rows: u32, order: *const u32, output: *mut W) {
        let mut row = thread::index_1d().get() as usize;
        let stride = thread::gridDim_x() as usize * 256;
        while row < rows as usize {
            unsafe {
                *output.add(row) = *input.add(*order.add(row) as usize);
            }
            row += stride;
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn gather_lane(
        input: *const u64,
        rows: u32,
        lane: u32,
        lanes: u32,
        ms_first: bool,
        values: *mut u64,
        order: *mut u32,
    ) {
        let mut row = thread::index_1d().get() as usize;
        let stride = thread::gridDim_x() as usize * 256;
        let physical = if ms_first { lanes - 1 - lane } else { lane };
        while row < rows as usize {
            let source = if lane == 0 {
                row as u32
            } else {
                unsafe { *order.add(row) }
            };
            unsafe {
                *order.add(row) = source;
                *values.add(row) = *input.add(source as usize * lanes as usize + physical as usize);
            }
            row += stride;
        }
    }
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn absent<W: Word>(
        input: *const W,
        order: *const u32,
        rows: u64,
        runs: *const RunView<W>,
        count: u32,
        heads: *mut u64,
        flags: *mut u32,
        fields: super::ExtremaFields,
        extrema: *mut u64,
    ) {
        use cuda_device::{atomic::{AtomicOrdering::Relaxed, DeviceAtomicU64}, warp};
        let lane = warp::lane_id() as usize;
        // Warp-uniform trip count: every lane reaches the warp-wide folds.
        let mut base = thread::index_1d().get() as usize - lane;
        let stride = thread::gridDim_x() as usize * 256;
        let mut distinct = 0u32;
        while base < rows as usize {
            let row = base + lane;
            let mut absent = false;
            let mut value = W::zero();
            if row < rows as usize {
                value = unsafe { occurrence(input, order, row) };
                // Sorted occurrences: only the first of an equal run is a key.
                absent = heads.is_null() || row == 0
                    || !unsafe { occurrence(input, order, row - 1) }.compare(&value).is_eq();
                distinct += absent as u32;
                let mut run = 0;
                while run < count as usize && absent {
                    let view = unsafe { &*runs.add(run) };
                    let mut begin = 0;
                    let mut end = view.len;
                    while begin < end {
                        let mid = begin + (end - begin) / 2;
                        if unsafe { &*view.ptr.add(mid) }.compare(&value).is_lt() {
                            begin = mid + 1;
                        } else {
                            end = mid;
                        }
                    }
                    absent = begin == view.len
                        || !unsafe { &*view.ptr.add(begin) }.compare(&value).is_eq();
                    run += 1;
                }
                unsafe { *flags.add(row) = absent as u32; }
            }
            unsafe { super::warp_extrema(&value, absent, fields, extrema); }
            base += stride;
        }
        if !heads.is_null() {
            // One atomic per warp.
            let mut distance = 16;
            while distance != 0 {
                distinct += warp::shuffle_xor_sync(u32::MAX, distinct, distance);
                distance /= 2;
            }
            if lane == 0 && distinct != 0 {
                unsafe { DeviceAtomicU64::from_ptr(heads) }.fetch_add(distinct as u64, Relaxed);
            }
        }
    }

    /// Fold the extrema of `keys[..n]`, `n` the device count at a non-null
    /// `live` (else `rows`), into an admission's codes.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn fresh_extrema<W: Word>(
        keys: *const W, rows: u64, live: *const u64, fields: super::ExtremaFields, extrema: *mut u64,
    ) {
        let lane = cuda_device::warp::lane_id() as usize;
        let mut base = thread::index_1d().get() as usize - lane;
        let stride = thread::gridDim_x() as usize * 256;
        let n = if live.is_null() { rows } else { unsafe { *live }.min(rows) };
        while base < n as usize {
            let row = base + lane;
            let fresh = row < n as usize;
            let key = if fresh { unsafe { *keys.add(row) } } else { W::zero() };
            unsafe { super::warp_extrema(&key, fresh, fields, extrema); }
            base += stride;
        }
    }

    /// Publish one generation's i64 `(min, max)` per relation column from an
    /// admission's codes (`min > max`: empty), and the union with the
    /// previous FULL generation's pairs (`old`, nullable). Columns outside
    /// `valid` are written `(0, 0)` and carry no summary.
    #[kernel]
    pub fn finish_extrema(
        codes: *const u64, columns: u32, valid: u32, fresh: u64, old: *const i64, delta: *mut i64, full: *mut i64,
    ) {
        if thread::threadIdx_x() != 0 { return; }
        let mut j = 0;
        while j < columns as usize {
            unsafe {
                let (mut low, mut high) = (i64::MAX, i64::MIN);
                if fresh != 0 {
                    low = (!*codes.add(2 * j) ^ super::SIGN) as i64;
                    high = (*codes.add(2 * j + 1) ^ super::SIGN) as i64;
                }
                let (mut all_low, mut all_high) = (low, high);
                if !old.is_null() {
                    all_low = all_low.min(*old.add(2 * j));
                    all_high = all_high.max(*old.add(2 * j + 1));
                }
                if valid >> j & 1 == 0 {
                    (low, high, all_low, all_high) = (0, 0, 0, 0);
                }
                *delta.add(2 * j) = low;
                *delta.add(2 * j + 1) = high;
                if !full.is_null() {
                    *full.add(2 * j) = all_low;
                    *full.add(2 * j + 1) = all_high;
                }
            }
            j += 1;
        }
    }

    /// `input[order[row]]`, or `input[row]` for a null `order`.
    #[inline(always)]
    unsafe fn occurrence<W: Word>(input: *const W, order: *const u32, row: usize) -> W {
        unsafe { *input.add(if order.is_null() { row } else { *order.add(row) as usize }) }
    }

    /// One block admits `rows <= size` keys, `size` a power of two: a bitonic
    /// shared-memory sort with all-ones padding (sorting after every key, so
    /// the first `rows` slots hold exactly the input), then each first equal
    /// key absent from every accepted run is compacted in order. `counts`
    /// receives `[kept, distinct]`. Dynamic shared memory: `size` keys, then
    /// `2 * size` u32 scan words. Kept and distinct share one scan word as
    /// `distinct << 16 | kept`, exact while `size <= 1 << 15`.
    #[kernel]
    #[launch_bounds(512)]
    pub fn small_fresh<W: Word>(
        input: *const W,
        rows: u32,
        size: u32,
        runs: *const RunView<W>,
        count: u32,
        output: *mut W,
        counts: *mut u64,
        fields: super::ExtremaFields,
        extrema: *mut u64,
    ) {
        unsafe { admit_block(input, rows, size, runs, count, output, counts, None, fields, extrema); }
    }

    #[kernel]
    #[launch_bounds(512)]
    pub fn small_fresh_cut<W: Word>(
        input: *const W, capacity: u32, live: *const u32, failed: *const u32,
        moves: super::FieldMoves, size: u32, runs: *const RunView<W>, count: u32,
        output: *mut W, counts: *mut u64, fields: super::ExtremaFields, extrema: *mut u64,
    ) {
        let n = unsafe { *live };
        // A truncated producer need not initialize even the in-bounds prefix.
        if n > capacity || unsafe { *failed != 0 } || n == 0 {
            if thread::threadIdx_x() == 0 {
                unsafe { *counts = 0; *counts.add(1) = 0; }
            }
            return;
        }
        let active_size = n.next_power_of_two().max(32);
        unsafe {
            admit_block(input, n, active_size.min(size), runs, count, output, counts, Some(moves), fields, extrema);
        }
    }

    /// `blockDim` is a multiple of 32 (a power of two of at least 32).
    #[inline(always)]
    unsafe fn admit_block<W: Word>(
        input: *const W, rows: u32, size: u32, runs: *const RunView<W>, count: u32,
        output: *mut W, counts: *mut u64, moves: Option<super::FieldMoves>,
        fields: super::ExtremaFields, extrema: *mut u64,
    ) {
        let keys = DynamicSharedArray::<W>::get();
        let threads = thread::blockDim_x();
        let tid = thread::threadIdx_x();
        unsafe {
            let mut from = keys.add(size as usize).cast::<u32>();
            let mut to = from.add(size as usize);
            let mut i = tid;
            while i < size {
                let mut key = W::zero();
                if i < rows {
                    key = *input.add(i as usize);
                    if let Some(m) = moves {
                        if m.count != 0 {
                            let source = key;
                            key = W::zero();
                            let mut field = 0;
                            while field < m.count {
                                let f = *m.fields.as_ptr().add(field as usize);
                                key.insert((f >> 8) & 255, f >> 16, source.extract(f & 255, f >> 16));
                                field += 1;
                            }
                        }
                    }
                } else {
                    let mut lane = 0;
                    while lane < W::BITS / 64 {
                        key.set_lane(lane, u64::MAX);
                        lane += 1;
                    }
                }
                *keys.add(i as usize) = key;
                i += threads;
            }
            thread::sync_threads();
            let mut width = 2;
            while width <= size {
                let mut stride = width / 2;
                while stride != 0 {
                    i = tid;
                    while i < size {
                        let other = i ^ stride;
                        if other > i {
                            let a = *keys.add(i as usize);
                            let b = *keys.add(other as usize);
                            let swap = if i & width == 0 { a.compare(&b).is_gt() } else { a.compare(&b).is_lt() };
                            if swap {
                                *keys.add(i as usize) = b;
                                *keys.add(other as usize) = a;
                            }
                        }
                        i += threads;
                    }
                    thread::sync_threads();
                    stride /= 2;
                }
                width *= 2;
            }
            i = tid;
            while i < size {
                let mut word = 0u32;
                if i < rows {
                    let key = *keys.add(i as usize);
                    let first = i == 0 || !key.compare(&*keys.add(i as usize - 1)).is_eq();
                    let mut keep = first;
                    let mut run = 0;
                    while keep && run < count {
                        let view = &*runs.add(run as usize);
                        let mut begin = 0;
                        let mut end = view.len;
                        while begin < end {
                            let mid = begin + (end - begin) / 2;
                            if (*view.ptr.add(mid)).compare(&key).is_lt() {
                                begin = mid + 1;
                            } else {
                                end = mid;
                            }
                        }
                        keep = begin == view.len || !(*view.ptr.add(begin)).compare(&key).is_eq();
                        run += 1;
                    }
                    word = (first as u32) << 16 | keep as u32;
                }
                *from.add(i as usize) = word;
                i += threads;
            }
            thread::sync_threads();
            // Inclusive Hillis-Steele scan, alternating between the two halves.
            let mut offset = 1;
            while offset < size {
                i = tid;
                while i < size {
                    let mut sum = *from.add(i as usize);
                    if i >= offset {
                        sum += *from.add((i - offset) as usize);
                    }
                    *to.add(i as usize) = sum;
                    i += threads;
                }
                thread::sync_threads();
                let done = from;
                from = to;
                to = done;
                offset *= 2;
            }
            // Warp-uniform trip count: every lane reaches the extrema fold.
            let lane = cuda_device::warp::lane_id();
            let mut base = tid - lane;
            while base < rows {
                i = base + lane;
                let mut kept = false;
                let mut key = W::zero();
                if i < rows {
                    let through = *from.add(i as usize);
                    let before = if i == 0 { 0 } else { *from.add(i as usize - 1) };
                    key = *keys.add(i as usize);
                    kept = (through - before) & 0xffff != 0;
                    if kept {
                        *output.add(((through & 0xffff) - 1) as usize) = key;
                    }
                }
                super::warp_extrema(&key, kept, fields, extrema);
                base += threads;
            }
            if tid == 0 {
                let total = *from.add(size as usize - 1);
                *counts = (total & 0xffff) as u64;
                *counts.add(1) = (total >> 16) as u64;
            }
        }
    }
}
