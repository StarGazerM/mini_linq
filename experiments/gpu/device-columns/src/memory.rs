use crate::Result;
use cuda_core::{CudaContext, CudaEvent, CudaStream, DeviceCopy, IntoResult, PinnedHostBuffer};
use rccl_memory::{
    ContiguousDeviceRange, CudaAsyncMemoryResource, CudaMemoryResource, DeviceAllocator,
    DeviceBlock, MemoryError, PoolMemoryResource, StatisticsMemoryResource,
};
use std::{
    alloc::Layout,
    marker::PhantomData,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

pub type MemoryResource = StatisticsMemoryResource<TieredMemoryResource>;

/// Requests of at least this many bytes are the driver's stream-ordered
/// allocations; smaller ones are suballocated from the pool.
const DIRECT_BYTES: usize = 64 << 20;

/// A suballocating pool for small blocks and one driver allocation per large
/// block.
///
/// A pool chunk stays reserved while any block inside it lives, and the pool
/// doubles its chunks. Relation runs of several gigabytes inside such chunks
/// pinned freed scratch between them: the pool held twice the live bytes, its
/// next chunk no longer fit the card, and what it held was invisible to the
/// runtime's own driver-side sort scratch. A large block is therefore its own
/// `cuMemAllocAsync` allocation, freed in stream order to the same driver
/// pool that scratch draws from; nothing larger than the threshold is ever
/// carved from a shared chunk.
pub struct TieredMemoryResource {
    /// This stream's small-block free list: the owner's, or a split lane's.
    pool: Arc<PoolMemoryResource<CudaMemoryResource>>,
    group: Arc<AllocationGroup>,
}
/// State shared by the owner stream and every split lane: the large tier and
/// one exact live/peak counter. Split lanes keep their own small-block free
/// lists, because RCCL orders reuse of a block freed by another stream after
/// that stream's *latest* recorded free, a false dependency between lanes.
struct AllocationGroup {
    owner: Arc<PoolMemoryResource<CudaMemoryResource>>,
    lanes: Mutex<Vec<(Arc<CudaStream>, Arc<PoolMemoryResource<CudaMemoryResource>>)>>,
    maximum: usize,
    direct: CudaAsyncMemoryResource,
    // Optional fixed large-block arena. Its single address range remains
    // reserved until pool teardown; misses still use the ordinary async tier.
    large: Option<(PoolMemoryResource<CudaAsyncMemoryResource>, std::ops::Range<u64>)>,
    /// Requested bytes live in both tiers, and their high-water mark.
    current: AtomicUsize,
    peak: AtomicUsize,
    direct_bytes: AtomicUsize,
}
impl TieredMemoryResource {
    fn new(context: Arc<CudaContext>, initial: usize, maximum: usize) -> Result<Self> {
        // Freed large blocks stay mapped in the device's default driver pool,
        // which this tier and native sort scratch both draw from: unmapping at
        // every synchronization and mapping again on the next request costs
        // more than the memory it returns between two rounds.
        let mut retain = u64::MAX;
        // SAFETY: the pool handle and the attribute value are live locals.
        unsafe {
            cuda_core::sys::cuMemPoolSetAttribute(
                driver_pool(&context)?,
                cuda_core::sys::CUmemPool_attribute_enum_CU_MEMPOOL_ATTR_RELEASE_THRESHOLD,
                (&mut retain as *mut u64).cast(),
            )
            .result()?;
        }
        let gib = std::env::var("GPU_DATALOG_ARENA_GIB").ok().map(|s| s.parse::<usize>()).transpose()?.unwrap_or(0);
        let bytes = gib.checked_mul(1 << 30).ok_or("large arena size overflow")?;
        let large = if bytes != 0 {
            let resource = PoolMemoryResource::new(CudaAsyncMemoryResource::new(context.clone()), bytes, bytes)?;
            let stream = context.default_stream();
            // Lease the only upstream chunk once to identify its address interval.
            let whole = resource.allocate(Layout::from_size_align(bytes, 256)?, &stream)?;
            let start = whole.cu_deviceptr();
            unsafe { resource.deallocate(whole, &stream)? };
            Some((resource, start..start + bytes as u64))
        } else { None };
        let owner = Arc::new(PoolMemoryResource::new(CudaMemoryResource::new(context.clone()), initial, maximum)
            .map_err(allocation_error)?);
        Ok(Self {
            pool: owner.clone(),
            group: Arc::new(AllocationGroup {
                owner,
                lanes: Mutex::new(Vec::new()),
                maximum,
                large,
                direct: CudaAsyncMemoryResource::new(context),
                current: AtomicUsize::new(0),
                peak: AtomicUsize::new(0),
                direct_bytes: AtomicUsize::new(0),
            }),
        })
    }
}

/// The device's default stream-ordered driver pool.
fn driver_pool(context: &Arc<CudaContext>) -> Result<cuda_core::sys::CUmemoryPool> {
    context.bind_to_thread()?;
    let mut pool = std::mem::MaybeUninit::uninit();
    // SAFETY: the out-pointer is a live local and the device handle is the context's.
    unsafe {
        cuda_core::sys::cuDeviceGetDefaultMemPool(pool.as_mut_ptr(), context.cu_device()).result()?;
        Ok(pool.assume_init())
    }
}
// SAFETY: each block is returned to the tier that produced it, selected by
// the same size test on the same requested size; both tiers are allocators.
unsafe impl DeviceAllocator for TieredMemoryResource {
    fn context(&self) -> &Arc<CudaContext> {
        self.pool.context()
    }
    fn allocate(&self, layout: Layout, stream: &CudaStream) -> std::result::Result<DeviceBlock, MemoryError> {
        let group = &self.group;
        let block = if layout.size() >= DIRECT_BYTES {
            if let Some((resource, _)) = &group.large {
                match resource.allocate(layout, stream) {
                    Ok(block) => {
                        let current = group.current.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
                        group.peak.fetch_max(current, Ordering::Relaxed);
                        return Ok(block);
                    }
                    Err(MemoryError::AllocationLimitExceeded { .. }) => (), // no contiguous span fits
                    Err(e) => return Err(e),
                }
            }
            let block = group.direct.allocate(layout, stream)?;
            group.direct_bytes.fetch_add(layout.size(), Ordering::Relaxed);
            block
        } else {
            self.pool.allocate(layout, stream)?
        };
        let current = group.current.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        group.peak.fetch_max(current, Ordering::Relaxed);
        Ok(block)
    }
    unsafe fn deallocate(&self, block: DeviceBlock, stream: &CudaStream) -> std::result::Result<(), MemoryError> {
        let group = &self.group;
        let bytes = block.size();
        group.current.fetch_sub(bytes, Ordering::Relaxed);
        if bytes >= DIRECT_BYTES {
            if let Some((arena, range)) = &group.large {
                if range.contains(&block.cu_deviceptr()) {
                    // SAFETY: no other tier can allocate inside this reserved arena.
                    return unsafe { arena.deallocate(block, stream) };
                }
            }
            group.direct_bytes.fetch_sub(bytes, Ordering::Relaxed);
            // SAFETY: a block of this size came from the direct tier.
            unsafe { group.direct.deallocate(block, stream) }
        } else {
            // SAFETY: a block below the threshold came from this resource's
            // free list: each allocation is released by the resource (pool)
            // that allocated it, never by a sibling lane's.
            unsafe { self.pool.deallocate(block, stream) }
        }
    }
}

/// Host-side accounting for this runtime's allocator, including pooled
/// library scratch. Current and peak are requested bytes in both tiers;
/// reserved is the pool's chunks plus the live large blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolMemoryStats {
    pub current_bytes: usize,
    pub peak_bytes: usize,
    pub reserved_bytes: usize,
    pub cached_bytes: usize,
}

fn allocation_error(error: rccl_memory::MemoryError) -> Box<dyn std::error::Error> {
    let exhausted = match &error {
        rccl_memory::MemoryError::AllocationLimitExceeded { .. } => true,
        rccl_memory::MemoryError::Driver(error) => {
            error.0 == cuda_core::sys::cudaError_enum_CUDA_ERROR_OUT_OF_MEMORY
        }
        _ => false,
    };
    if exhausted {
        crate::failure("CQ_GPU_VRAM_EXCEEDED", error.to_string())
    } else {
        Box::new(error)
    }
}

/// Shared resources and stream ownership, not a cache of relation data.
///
/// Asynchronous uploads share a pinned staging arena. Completed chunks are
/// reused without waiting; staging is released only when the pool is dropped.
/// Pool teardown waits for outstanding uploads before freeing their sources.
/// [`Pool::lane`] pools share the allocator and context with their own stream
/// and staging; RCCL orders cross-stream reuse of freed blocks by events.
pub struct Pool {
    memory: Arc<MemoryResource>,
    stream: Arc<CudaStream>,
    context: Arc<CudaContext>,
    uploads: Mutex<UploadStaging>,
    zeros: Mutex<Option<(Arc<ZeroSlab>, usize)>>,
    batch_zeros: bool,
    // Cache the largest idle staging buffer across lanes. A download leases
    // it exclusively, without holding a pool lock across user scalar codecs.
    downloads: Arc<Mutex<Option<PinnedHostBuffer<u64>>>>,
}
impl Pool {
    pub fn new(device: usize, initial: usize, maximum: usize) -> Result<Arc<Self>> {
        let context = CudaContext::new(device)?;
        let stream = context.default_stream();
        let memory =
            StatisticsMemoryResource::new(TieredMemoryResource::new(context.clone(), initial, maximum)?);
        Ok(Arc::new(Self {
            memory: Arc::new(memory),
            stream,
            context,
            uploads: Mutex::new(UploadStaging::default()),
            zeros: Mutex::new(None),
            batch_zeros: std::env::var_os("GPU_DATALOG_BATCH_ZEROS").is_some(),
            downloads: Arc::new(Mutex::new(None)),
        }))
    }
    /// A pool on a new non-blocking stream sharing this pool's allocator and
    /// context, with its own upload staging. Work on it is unordered with this
    /// pool's stream except through explicit events and RCCL's ordering of
    /// reused blocks.
    pub fn lane(&self) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            memory: self.memory.clone(),
            stream: self.context.new_stream()?,
            context: self.context.clone(),
            uploads: Mutex::new(UploadStaging::default()),
            zeros: Mutex::new(None),
            batch_zeros: self.batch_zeros,
            downloads: self.downloads.clone(),
        }))
    }
    /// Split lane `index`: a pool on its own non-blocking stream with its own
    /// small-block free list, sharing the large tier and the exact live/peak
    /// counters. Lanes are created once per program pool and reused. A
    /// configured maximum keeps the shared list rather than granting each lane
    /// a second budget.
    pub fn split_lane(&self, index: usize) -> Result<Arc<Self>> {
        let group = &self.memory.upstream().group;
        if group.maximum != 0 { return self.lane(); }
        let (stream, small) = {
            let mut lanes = group.lanes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            while lanes.len() <= index {
                let stream = self.context.new_stream()?;
                let pool = PoolMemoryResource::new(CudaMemoryResource::new(self.context.clone()), 0, 0)
                    .map_err(allocation_error)?;
                lanes.push((stream, Arc::new(pool)));
            }
            lanes[index].clone()
        };
        Ok(Arc::new(Self {
            memory: Arc::new(StatisticsMemoryResource::new(TieredMemoryResource { pool: small, group: group.clone() })),
            stream,
            context: self.context.clone(),
            uploads: Mutex::new(UploadStaging::default()),
            zeros: Mutex::new(None),
            batch_zeros: self.batch_zeros,
            downloads: self.downloads.clone(),
        }))
    }
    /// Whether two pools share one allocation group and context, so buffers
    /// of one may be read under the other's explicit event ordering. Each
    /// allocation is still released by the resource that allocated it.
    pub fn shares_memory(&self, other: &Pool) -> bool {
        Arc::ptr_eq(&self.memory.upstream().group, &other.memory.upstream().group)
    }
    pub fn resource(&self) -> &MemoryResource {
        &self.memory
    }
    /// Snapshot live, peak-live, upstream-reserved and reusable cached bytes.
    ///
    /// This does not synchronize CUDA. A dropped buffer is cached once its
    /// stream dependency is recorded, even if its last device use is pending.
    /// Unlike the statistics adaptor's nested counters, these are pool-wide.
    pub fn memory_stats(&self) -> PoolMemoryStats {
        let group = &self.memory.upstream().group;
        let large = group.large.as_ref().map(|(pool, _)| pool.stats()).unwrap_or_default();
        let mut reserved = group.direct_bytes.load(Ordering::Relaxed) + large.pool_size;
        let mut cached = large.free_bytes;
        let lanes = group.lanes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for stats in std::iter::once(group.owner.stats()).chain(lanes.iter().map(|(_, pool)| pool.stats())) {
            reserved += stats.pool_size;
            cached += stats.free_bytes;
        }
        PoolMemoryStats {
            current_bytes: group.current.load(Ordering::Relaxed),
            peak_bytes: group.peak.load(Ordering::Relaxed),
            reserved_bytes: reserved,
            cached_bytes: cached,
        }
    }
    /// Return wholly unused pool chunks and the driver pool's idle large
    /// blocks, and report the released pool bytes.
    ///
    /// Call after dropping dead owners and cached scratch at a stratum boundary.
    /// RCCL orders frees after their recorded uses on this pool's stream.
    /// Partly live chunks remain reserved; the synchronous CUDA upstream may
    /// block while freeing a chunk, so this is not a hot-path operation.
    pub fn release_unused(&self) -> Result<usize> {
        let group = &self.memory.upstream().group;
        let mut released = group.owner.release_unused(self.stream()).map_err(allocation_error)?;
        let lanes = group.lanes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for (stream, pool) in lanes.iter() {
            released += pool.release_unused(stream).map_err(allocation_error)?;
        }
        drop(lanes);
        // SAFETY: trimming only returns memory no live allocation maps.
        unsafe { cuda_core::sys::cuMemPoolTrimTo(driver_pool(&self.context)?, 0).result()? };
        Ok(released)
    }
    pub fn context(&self) -> &Arc<CudaContext> {
        &self.context
    }
    pub fn stream(&self) -> &Arc<CudaStream> {
        &self.stream
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        let uploads = self
            .uploads
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for chunk in uploads.chunks.drain(..) {
            let completed = if chunk.tracked {
                chunk.ready.synchronize()
            } else {
                // Submission failed before a completion event was recorded.
                // This teardown-only fallback must cover a possibly live DMA.
                self.stream.synchronize()
            };
            if let Err(error) = completed {
                self.context.record_err::<()>(Err(error));
                // Completion is unknown: freeing the source could race DMA.
                // Retain its context too; only a failed CUDA teardown leaks.
                std::mem::forget(chunk);
            }
        }
    }
}

// Like the descriptor staging arena, append into disjoint pinned ranges.
// Re-recording a chunk's event covers all its uploads on this one stream.
// Events, rather than host callbacks, permit reuse without a callback barrier
// and keep CUDA frees off the driver's callback thread.
#[derive(Default)]
struct UploadStaging {
    chunks: Vec<UploadChunk>,
}
struct UploadChunk {
    host: PinnedHostBuffer<u8>,
    ready: CudaEvent,
    used: usize,
    // False means a submission may be live but is not covered by `ready`.
    tracked: bool,
}
impl UploadStaging {
    fn upload<T: DeviceCopy>(
        &mut self,
        pool: &Pool,
        destination: cuda_core::sys::CUdeviceptr,
        values: &[T],
    ) -> Result<()> {
        let bytes = std::mem::size_of_val(values);
        pool.context().bind_to_thread()?;
        for chunk in &mut self.chunks {
            if !chunk.tracked || bytes > chunk.host.len() {
                continue;
            }
            if bytes > chunk.host.len() - chunk.used {
                if !chunk.ready.query()? {
                    continue;
                }
                chunk.used = 0;
            }
            return chunk.upload(pool.stream(), destination, values);
        }
        // Keep the same 64-KiB minimum as descriptor staging. Growth happens
        // only when no existing chunk has enough unused or completed storage.
        self.chunks.push(UploadChunk {
            host: PinnedHostBuffer::zeroed(pool.context(), bytes.max(64 * 1024))?,
            ready: pool.context().new_event(None)?,
            used: 0,
            tracked: true,
        });
        self.chunks
            .last_mut()
            .unwrap()
            .upload(pool.stream(), destination, values)
    }
}
impl UploadChunk {
    fn upload<T: DeviceCopy>(
        &mut self,
        stream: &CudaStream,
        destination: cuda_core::sys::CUdeviceptr,
        values: &[T],
    ) -> Result<()> {
        let bytes = std::mem::size_of_val(values);
        // Byte copies need no T alignment in the staging arena. No slice into
        // the arena is exposed, including padding copied from DeviceCopy types.
        let source = unsafe { self.host.as_mut_ptr().add(self.used) };
        unsafe {
            std::ptr::copy_nonoverlapping(values.as_ptr().cast::<u8>(), source, bytes);
        }
        // Reserve before submission, even on failure. Never overwrite or free
        // an uncertain DMA source based on an event from an earlier upload.
        self.used += bytes;
        self.tracked = false;
        unsafe {
            cuda_core::simt::memory::memcpy_htod_async(
                destination,
                source,
                bytes,
                stream.cu_stream(),
            )?;
        }
        self.ready.record(stream)?;
        self.tracked = true;
        Ok(())
    }
}

// One stream-ordered memset initializes 256 disjoint, CUDA-aligned control
// records. The chunk does not own the Pool (which caches its current chunk).
// When all its slots retire, the chunk is recyclable on the same stream.
struct ZeroSlab {
    block: Option<DeviceBlock>,
    memory: Arc<MemoryResource>,
    stream: Arc<CudaStream>,
}
impl Drop for ZeroSlab {
    fn drop(&mut self) {
        let block = self.block.take().unwrap();
        if let Err(MemoryError::Driver(e)) = unsafe { self.memory.deallocate(block, &self.stream) } {
            self.stream.context().record_err::<()>(Err(e));
        }
    }
}
impl Pool {
    fn zero_slot(&self) -> Result<(Arc<ZeroSlab>, u64)> {
        const BYTES: usize = 64 * 1024;
        let mut cache = self.zeros.lock().map_err(|_| "control slab lock poisoned")?;
        if cache.as_ref().is_none_or(|(_, next)| *next == BYTES) {
            let slab = match cache.take() {
                Some((slab, _)) if Arc::strong_count(&slab) == 1 => slab,
                _ => {
                    let block = self.memory.allocate(Layout::from_size_align(BYTES, 256)?, self.stream()).map_err(allocation_error)?;
                    Arc::new(ZeroSlab { block: Some(block), memory: self.memory.clone(), stream: self.stream.clone() })
                }
            };
            let base = slab.block.as_ref().unwrap().cu_deviceptr();
            unsafe { cuda_core::simt::memory::memset_d8_async(base, 0, BYTES, self.stream().cu_stream())? };
            *cache = Some((slab, 0));
        }
        let (slab, next) = cache.as_mut().unwrap();
        let ptr = slab.block.as_ref().unwrap().cu_deviceptr() + *next as u64;
        *next += 256;
        Ok((slab.clone(), ptr))
    }
}

/// An owned device allocation retaining its allocator, context and stream.
/// Deallocation is ordered on that stream; there is no host-runtime lifetime.
/// An immutable range may retain an allocation through its owner instead of
/// owning its affine token. Range construction is unsafe: the unique writer
/// must never overwrite a published range, even when the backing buffer grows.
pub struct Buffer<T: DeviceCopy> {
    storage: Storage<T>,
    pool: Arc<Pool>,
    len: usize,
    marker: PhantomData<T>,
}
enum Storage<T: DeviceCopy> {
    Owned(Option<DeviceBlock>),
    Slice(Arc<Buffer<T>>, usize),
    Cast {
        owner: Arc<dyn std::any::Any + Send + Sync>,
        ptr: cuda_core::sys::CUdeviceptr,
        allocation_bytes: usize,
    },
}
impl<T: DeviceCopy> Buffer<T> {
    pub fn zeroed(pool: Arc<Pool>, len: usize) -> Result<Self> {
        if pool.batch_zeros && len != 0 && size_of::<T>() != 0 && len <= 256 / size_of::<T>() && align_of::<T>() <= 256 {
            let (owner, ptr) = pool.zero_slot()?;
            let allocation_bytes = owner.block.as_ref().unwrap().size();
            return Ok(Self { pool, len, storage: Storage::Cast { owner, ptr, allocation_bytes }, marker: PhantomData });
        }
        let buffer = unsafe { Self::uninitialized(pool, len)? };
        if buffer.bytes() != 0 {
            unsafe {
                cuda_core::simt::memory::memset_d8_async(
                    buffer.cu_deviceptr(),
                    0,
                    buffer.bytes(),
                    buffer.pool.stream().cu_stream(),
                )?;
            }
        }
        Ok(buffer)
    }
    /// Allocate pooled storage without clearing it.
    ///
    /// # Safety
    /// Every element must be initialized on this pool's stream before it is
    /// read, downloaded, or exposed to an operation that may read it. Unwritten
    /// capacity may only be passed to operations gated by an initialized count.
    pub unsafe fn uninitialized(pool: Arc<Pool>, len: usize) -> Result<Self> {
        let layout = Layout::array::<T>(len)?;
        if std::mem::size_of::<T>() == 0 {
            return Err("zero-sized device elements".into());
        }
        let block = pool.memory.allocate(layout, pool.stream()).map_err(|error| {
            // Opt-in diagnostic: which request the pool or the driver refused.
            if std::env::var_os("GPU_DATALOG_TRACE_MEMORY").is_some() {
                let stats = pool.memory_stats();
                eprintln!(
                    "[gpu-memory] allocation-failed request_bytes={} current_bytes={} reserved_bytes={} cached_bytes={}",
                    layout.size(), stats.current_bytes, stats.reserved_bytes, stats.cached_bytes,
                );
            }
            allocation_error(error)
        })?;
        Ok(Self {
            storage: Storage::Owned(Some(block)),
            pool,
            len,
            marker: PhantomData,
        })
    }
    /// Upload host values and wait for this pool's stream to complete.
    ///
    /// Use [`Self::from_host_async`] when only subsequent stream-ordered work
    /// needs the values; that method also accepts short-lived host slices.
    pub fn from_host(pool: Arc<Pool>, values: &[T]) -> Result<Self> {
        let buffer = unsafe { Self::uninitialized(pool, values.len())? };
        if !values.is_empty() {
            unsafe {
                cuda_core::simt::memory::memcpy_htod_async(
                    buffer.cu_deviceptr(),
                    values.as_ptr(),
                    buffer.bytes(),
                    buffer.pool.stream().cu_stream(),
                )?;
            }
            buffer.pool.stream().synchronize()?;
        }
        Ok(buffer)
    }
    /// Allocate and enqueue an upload without synchronizing the stream.
    ///
    /// Values are copied into pool-owned pinned staging before returning, so
    /// the host slice may immediately be changed or dropped. Reads must be
    /// ordered after this upload on the pool's stream. Dropping the buffer
    /// does not wait for or free its staging; the pool retains and reuses it.
    /// First use or growth of the staging arena may allocate pinned memory.
    pub fn from_host_async(pool: Arc<Pool>, values: &[T]) -> Result<Self> {
        let buffer = unsafe { Self::uninitialized(pool, values.len())? };
        // This new allocation has no published aliases, and upload initializes
        // every element before any subsequent operation on the pool's stream.
        unsafe { buffer.write_async(values)? };
        Ok(buffer)
    }
    /// Enqueue a prefix overwrite, retaining no borrow of the host slice.
    ///
    /// The suffix is unchanged. An empty slice is a no-op; a slice longer than
    /// the buffer is rejected before submission. Reusable pool-owned pinned
    /// staging keeps the copied bytes alive and immutable through the transfer,
    /// including when this buffer is dropped immediately afterwards. No stream
    /// synchronization is performed; arena growth may allocate pinned memory.
    ///
    /// # Safety
    /// The caller must own the right to overwrite this prefix: neither this
    /// buffer nor an alias may publish it as immutable while it is overwritten.
    /// All earlier reads/writes and later consumers of the prefix must be
    /// ordered around this upload on the pool's stream. A shared reference or
    /// an `Arc` alone does not establish exclusive access to device contents.
    pub unsafe fn write_async(&self, values: &[T]) -> Result<()> {
        if values.len() > self.len {
            return Err("host upload exceeds buffer capacity".into());
        }
        if values.is_empty() {
            return Ok(());
        }
        self.pool
            .uploads
            .lock()
            .map_err(|_| "host upload staging lock poisoned")?
            .upload(&self.pool, self.cu_deviceptr(), values)
    }
    /// Retain a range without copying its initialized elements.
    ///
    /// # Safety
    /// All reads must be stream ordered after initialization. Neither the
    /// caller nor any alias may mutate this range while it is published.
    /// Writers may append outside the range. This does not permit slicing
    /// encoded payloads: offsets here are native element offsets only.
    pub unsafe fn shared_slice(owner: Arc<Self>, offset: usize, len: usize) -> Result<Self> {
        if offset.checked_add(len).is_none_or(|end| end > owner.len()) {
            return Err("shared device range exceeds allocation".into());
        }
        Ok(Self {
            pool: owner.pool.clone(),
            storage: Storage::Slice(owner, offset),
            len,
            marker: PhantomData,
        })
    }
    /// View initialized native bytes as `T` without copying. `first` and `len`
    /// count destination elements. Retains the source's entire owner (including
    /// dependencies) and uses the source's stream for all reads.
    ///
    /// # Safety
    /// The owner's buffer must remain fixed and immutable for this view's
    /// lifetime. Its selected bytes must be initialized, valid `T` values in
    /// native order, ready on its pool stream. This is not a data conversion.
    pub unsafe fn shared_cast_slice<S: DeviceCopy, O>(
        owner: Arc<O>, first: usize, len: usize,
    ) -> Result<Self>
    where
        O: AsRef<Buffer<S>> + Send + Sync + 'static,
    {
        let source = owner.as_ref().as_ref();
        let width = size_of::<T>();
        if width == 0 || first.checked_add(len).is_none_or(|end| end > source.bytes() / width) {
            return Err("typed device range exceeds source".into());
        }
        let ptr = source.cu_deviceptr() + (first * width) as u64;
        if len != 0 && !ptr.is_multiple_of(align_of::<T>() as u64) {
            return Err("misaligned typed device range".into());
        }
        Ok(Self {
            pool: source.pool.clone(),
            storage: Storage::Cast { ptr, allocation_bytes: source.allocated_bytes(), owner },
            len,
            marker: PhantomData,
        })
    }
    /// Borrow part of an already shared, immutable range, retaining its
    /// backing allocation directly. An owning buffer returns `None`: a
    /// borrowed `&Buffer` cannot extend an unshared allocation's lifetime.
    ///
    /// # Safety
    /// As for [`Self::shared_slice`], the range must be initialized and
    /// remain immutable until all stream-ordered reads of the result finish.
    pub unsafe fn shared_subrange(&self, offset: usize, len: usize) -> Result<Option<Self>> {
        if offset.checked_add(len).is_none_or(|end| end > self.len) {
            return Err("shared subrange exceeds initialized range".into());
        }
        // The parent already validated its extent. Compose offsets without
        // retaining the intermediate view, including for a typed owner.
        let storage = match &self.storage {
            Storage::Owned(_) => return Ok(None),
            Storage::Slice(owner, start) => Storage::Slice(owner.clone(), *start + offset),
            Storage::Cast { owner, ptr, allocation_bytes } => Storage::Cast {
                owner: owner.clone(),
                ptr: *ptr + (offset * size_of::<T>()) as u64,
                allocation_bytes: *allocation_bytes,
            },
        };
        Ok(Some(Self { storage, pool: self.pool.clone(), len, marker: PhantomData }))
    }
    pub fn ptr(&self) -> *mut T {
        self.cu_deviceptr() as *mut T
    }
    pub fn cu_deviceptr(&self) -> cuda_core::sys::CUdeviceptr {
        match &self.storage {
            Storage::Owned(block) => block.as_ref().unwrap().cu_deviceptr(),
            Storage::Slice(owner, offset) => owner.cu_deviceptr() + (offset * size_of::<T>()) as u64,
            Storage::Cast { ptr, .. } => *ptr,
        }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn bytes(&self) -> usize {
        self.len * std::mem::size_of::<T>()
    }
    /// Requested bytes in the full allocation retained by this buffer.
    ///
    /// A shared slice retains its owner's whole allocation, not just its own
    /// range. Aliases report the same backing bytes and must not be summed
    /// without deduplicating owners. Pool alignment is not included.
    pub fn allocated_bytes(&self) -> usize {
        match &self.storage {
            Storage::Owned(block) => block.as_ref().unwrap().size(),
            Storage::Slice(owner, _) => owner.allocated_bytes(),
            Storage::Cast { allocation_bytes, .. } => *allocation_bytes,
        }
    }
    pub fn num_bytes(&self) -> usize {
        self.bytes()
    }
    pub fn pool(&self) -> &Arc<Pool> {
        &self.pool
    }
    pub fn to_host(&self) -> Result<Vec<T>> {
        self.to_host_prefix(self.len)
    }
    pub fn to_host_vec(&self) -> Result<Vec<T>> {
        self.to_host()
    }
    pub fn to_host_prefix(&self, len: usize) -> Result<Vec<T>> {
        if len > self.len {
            return Err("device download exceeds buffer capacity".into());
        }
        let mut values = Vec::<T>::with_capacity(len);
        if len != 0 {
            unsafe {
                cuda_core::simt::memory::memcpy_dtoh_async(
                    values.as_mut_ptr(),
                    self.cu_deviceptr(),
                    len * std::mem::size_of::<T>(),
                    self.pool.stream().cu_stream(),
                )?;
            }
            self.pool.stream().synchronize()?;
            // The completed transfer initialized exactly this prefix.
            unsafe {
                values.set_len(len);
            }
        }
        Ok(values)
    }
}
impl Buffer<u64> {
    /// Transfer one completed answer batch. Neither a slice into the staging
    /// area nor a live DMA can escape this call.
    pub(crate) fn read_answer<R>(&self, consume: impl FnOnce(&[u64]) -> Result<R>) -> Result<R> {
        let cached = self.pool.downloads.lock().map_err(|_| "download staging lock poisoned")?.take();
        let mut host = match cached {
            Some(host) if host.len() >= self.len => host,
            _ => PinnedHostBuffer::zeroed(self.pool.context(), self.len)?,
        };
        let submitted = unsafe {
            cuda_core::simt::memory::memcpy_dtoh_async(
                host.as_mut_ptr(), self.cu_deviceptr(), self.bytes(),
                self.pool.stream().cu_stream(),
            )
        };
        if let Err(error) = self.pool.stream().synchronize() {
            // Do not free or recycle storage whose DMA completion is unknown.
            std::mem::forget(host);
            return Err(error.into());
        }
        let result = submitted.map_err(Into::into).and_then(|()| consume(&host.as_slice()[..self.len]));
        let mut cached = self.pool.downloads.lock().map_err(|_| "download staging lock poisoned")?;
        if cached.as_ref().is_none_or(|other| other.len() < host.len()) {
            *cached = Some(host);
        }
        result
    }
}
impl<T: DeviceCopy> Drop for Buffer<T> {
    fn drop(&mut self) {
        if let Storage::Owned(block) = &mut self.storage {
            let block = block.take().expect("owned device allocation");
            // This owner is the unique holder of the affine allocation token.
            // All library uses are ordered on the retained stream.
            if let Err(rccl_memory::MemoryError::Driver(error)) =
                unsafe { self.pool.memory.deallocate(block, self.pool.stream()) }
            {
                self.pool.context().record_err::<()>(Err(error));
            }
        }
    }
}
// SAFETY: the owner retains the pool/context/stream and exposes exactly the
// allocated extent; uninitialized allocation requires initialization before reads.
unsafe impl<T: DeviceCopy> ContiguousDeviceRange<T> for Buffer<T> {
    fn len(&self) -> usize {
        self.len
    }
    fn cu_deviceptr(&self) -> cuda_core::sys::CUdeviceptr {
        self.cu_deviceptr()
    }
    fn context(&self) -> &Arc<CudaContext> {
        self.pool.context()
    }
    fn ensure_usable_on(
        &self,
        stream: &CudaStream,
    ) -> std::result::Result<(), rccl_memory::MemoryError> {
        if self.pool.context().as_ref() != stream.context().as_ref() {
            return Err(rccl_memory::MemoryError::ContextMismatch);
        }
        if stream.cu_stream() != self.pool.stream().cu_stream() {
            return Err(rccl_memory::MemoryError::StreamMismatch);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_subrange_respects_the_published_extent() -> Result<()> {
        let pool = Pool::new(0, 0, 0)?;
        let owner = Arc::new(Buffer::from_host(pool, &[2u64, 3, 5, 7, 11])?);
        // SAFETY: no more writes to any of the initialized elements.
        let tail = unsafe {
            assert!(owner.shared_subrange(0, 5)?.is_none());
            let view = Buffer::shared_slice(owner.clone(), 1, 3)?;
            assert!(view.shared_subrange(2, 2).is_err());
            assert!(view.shared_subrange(usize::MAX, 1).is_err());
            assert!(view.shared_subrange(3, 0)?.unwrap().is_empty());
            view.shared_subrange(1, 2)?.unwrap()
        };
        assert_eq!(tail.cu_deviceptr(), owner.cu_deviceptr() + 2 * size_of::<u64>() as u64);
        assert_eq!(tail.allocated_bytes(), owner.allocated_bytes());
        drop(owner);
        assert_eq!(tail.to_host()?, [5, 7]);
        Ok(())
    }
}
