//! Sequence execution primitives over resident columns. Callers supply the
//! recorded key order, selection and payload; this crate makes no plan choices.
pub mod canon;
pub mod device;
pub mod group;
pub mod index_bytes;
mod kernels;
pub mod offsets;
pub mod selected;
pub mod share;
pub use selected::{select, SelectedRows};

pub use cq_gpu_runtime::{Bounds, Buffer, Codec, ColumnView, DeviceColumns, EncodedColumn, Pool};
use cuda_core::{CudaContext, CudaStream, DeviceCopy, LaunchConfig1D};
type DeviceBuffer<T> = rccl_memory::DeviceBuffer<'static, T, &'static MemoryResource>;
use gpu_compress::{Catalog, Domain};
use gpu_compress_host::Kind;
pub use gpu_device_columns::{MemoryResource, OutputCount};
use rccl_cub::DoubleBuffer;
use rccl_thrust::{gather, sort_columns_lexicographic};
use std::{cell::RefCell, sync::Arc};

pub type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

/// Launch geometry of one auxiliary kernel family, printed from the GPU realization record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub block_threads: u32,
    pub shared_bytes: u32,
}

impl Geometry {
    /// The family's launch configuration over `blocks` blocks.
    pub(crate) fn config(self, blocks: u32) -> LaunchConfig1D {
        LaunchConfig1D::new(blocks, self.block_threads, self.shared_bytes)
    }

    /// Resident grid for a grid-stride kernel over `items` elements.
    pub(crate) fn grid(self, function: &cuda_core::CudaFunction, items: usize) -> Result<u32> {
        cq_gpu_runtime::launch_grid_for_kernel(
            function,
            items.div_ceil(self.block_threads as usize),
            self.block_threads,
            self.shared_bytes,
        )
    }

    /// Reject a recorded geometry the family's kernels cannot execute.
    pub(crate) fn check(self, family: &str, supported: Geometry) -> Result<Self> {
        if self == supported {
            Ok(self)
        } else {
            Err(format!(
                "unsupported {family} auxiliary geometry {self:?}; its kernels support only {supported:?}"
            )
            .into())
        }
    }
}

/// Per-family auxiliary kernel geometry (formal rule GPU-Realization auxiliary record).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Auxiliary {
    /// `range_select`: selection predicates of `select` and range builds (GPU-SelectRows).
    pub selection: Geometry,
    /// `offsets::scan` adjacent-prefix check.
    pub offsets: Geometry,
    /// Range-provider key extraction (`keys_and_rows`, `sequence_decode_column`).
    pub range: Geometry,
    /// Canon element kernels (`gather_lane`, `unpack_field`).
    pub canon: Geometry,
    /// Group element kernels, including radix keys and sorted run fragments.
    pub group: Geometry,
    /// Per-block dense keyed partial tables and their combine.
    pub group_reduce: Geometry,
    /// `numeric_bounds` reduction for host adapter uploads.
    pub bounds: Geometry,
}

impl Auxiliary {
    /// Supported-value table. Every auxiliary kernel's launch contract and
    /// `launch_bounds` fix 256-thread blocks, with matching grid strides and
    /// warp reductions. Element kernels use no dynamic shared memory; dense
    /// tables have 4096 B of i64 cells. `numeric_bounds` writes one partial
    /// pair per warp. Callers pass the record; there is no public default.
    pub(crate) const SUPPORTED: Auxiliary = Auxiliary {
        selection: Geometry {
            block_threads: 256,
            shared_bytes: 0,
        },
        offsets: Geometry {
            block_threads: 256,
            shared_bytes: 0,
        },
        range: Geometry {
            block_threads: 256,
            shared_bytes: 0,
        },
        canon: Geometry {
            block_threads: 256,
            shared_bytes: 0,
        },
        group: Geometry {
            block_threads: 256,
            shared_bytes: 0,
        },
        group_reduce: Geometry {
            block_threads: 256,
            shared_bytes: 4096,
        },
        bounds: Geometry {
            block_threads: 256,
            shared_bytes: 0,
        },
    };
    /// `GlobalFold::finish` combine: 256 i64 values, then 256 u32 presence
    /// flags at byte 2048 (3072 B), one block per aggregate.
    pub(crate) const SUPPORTED_COMBINE: Geometry = Geometry {
        block_threads: 256,
        shared_bytes: 3072,
    };

    /// Reject any family geometry its kernels cannot execute; never adjusts.
    pub fn validate(&self) -> Result<()> {
        let supported = Self::SUPPORTED;
        self.selection.check("selection", supported.selection)?;
        self.offsets.check("offsets", supported.offsets)?;
        self.range.check("range", supported.range)?;
        self.canon.check("canon", supported.canon)?;
        self.group.check("group", supported.group)?;
        self.group_reduce
            .check("group_reduce", supported.group_reduce)?;
        self.bounds.check("bounds", supported.bounds)?;
        Ok(())
    }
}

/// How an uploaded column's bounds are established.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadBounds {
    /// One device reduction and one readback over the uploaded column.
    Measure,
    /// The column scalar type's full range, without a readback.
    Scalar,
}

/// Device codec of an uploaded column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadCodec {
    /// Frame-of-reference over the column's established bounds.
    For,
}

/// Recorded representation of one uploaded numeric column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadColumn {
    pub codec: UploadCodec,
    pub bounds: UploadBounds,
}

thread_local! {
    // Scratch capacity only: every invocation repopulates every live lane.
    static NUMERIC_UPLOAD_SCRATCH: RefCell<Vec<Vec<i64>>> = const { RefCell::new(Vec::new()) };
}

thread_local! {
    static QUERY_CLEANUP: RefCell<Option<Vec<fn()>>> = const { RefCell::new(None) };
}

/// Own the lifetime of generated thread-local caches for one complete query.
/// Keep this scope alive across warmup and measured iterations, then drop it
/// after all query outputs and inputs. It must stay on its creating thread.
pub struct QueryScope(std::marker::PhantomData<std::rc::Rc<()>>);

impl QueryScope {
    pub fn new() -> Self {
        QUERY_CLEANUP.with(|cleanup| {
            let mut cleanup = cleanup.borrow_mut();
            assert!(cleanup.is_none(), "GPU query scopes cannot be nested");
            *cleanup = Some(Vec::new());
        });
        Self(std::marker::PhantomData)
    }
}

impl Default for QueryScope {
    fn default() -> Self {
        Self::new()
    }
}

/// Register an emitted cache's release hook once per active query scope.
#[doc(hidden)]
pub fn register_query_cleanup(release: fn()) {
    QUERY_CLEANUP.with(|cleanup| {
        if let Some(cleanup) = cleanup.borrow_mut().as_mut() {
            if !cleanup
                .iter()
                .any(|&existing| std::ptr::fn_addr_eq(existing, release))
            {
                cleanup.push(release);
            }
        }
    });
}

/// Codegen partitioning for generated query bodies.
///
/// Rustc ignores modules nested in functions when assigning codegen units, and
/// LLVM inlines once-called closures into their caller. Each module-level
/// runner keeps its closure out of the generated caller and gives it a distinct
/// codegen-unit home. Callers mark the closure `#[inline]`: a non-inline closure
/// body is homed with its defining function, not with this runner.
#[doc(hidden)]
pub mod __codegen {
    macro_rules! partitions {
        ($($name:ident),* $(,)?) => {$(
            pub mod $name {
                #[inline(never)]
                pub fn run<R>(evaluate: impl FnOnce() -> R) -> R {
                    evaluate()
                }
            }
        )*};
    }
    partitions!(
        partition_0,
        partition_1,
        partition_2,
        partition_3,
        partition_4,
        partition_5,
        partition_6,
        partition_7,
        partition_8,
        partition_9,
        partition_10,
        partition_11,
        partition_12,
        partition_13,
        partition_14,
        partition_15,
    );
}

impl Drop for QueryScope {
    fn drop(&mut self) {
        let cleanup = QUERY_CLEANUP.with(|cleanup| cleanup.borrow_mut().take());
        for release in cleanup.into_iter().flatten() {
            release();
        }
        RADIX_WORKSPACES.with(|cache| cache.borrow_mut().clear());
        TEMP_U32.with(|cache| cache.borrow_mut().clear());
        TEMP_U64.with(|cache| cache.borrow_mut().clear());
        gpu_datalog_runtime::radix_run::release_set_scratch();
        BUILD_MODULE.with(|cache| cache.borrow_mut().take());
        gpu_device_columns::release_cached_kernels();
        NUMERIC_UPLOAD_SCRATCH.with(|cache| cache.borrow_mut().clear());
    }
}

/// Upload scalar numeric lanes emitted by a host Sequence boundary.
/// The translator supplies one i64 lane per declared field, in layout order,
/// and one recorded [`UploadColumn`] per field. Measured columns run one
/// `numeric_bounds` reduction and readback each, with the recorded `bounds`
/// family `geometry`; scalar columns use their type's full range.
/// Scalar codecs retain Decimal coefficients, Date epoch days, and published
/// symbol codes without staging a tuple vector. Scratch capacities are reused,
/// and all realization and upload work remains inside the provider's build timing.
#[doc(hidden)]
pub fn upload_numeric_columns<Row: gpu_datalog_runtime::ScalarTuple, F>(
    pool: Arc<Pool>,
    fill: F,
    columns: &[UploadColumn],
    geometry: Geometry,
) -> Result<DeviceColumns<'static, Row>>
where
    F: FnOnce(&mut [Vec<i64>]) -> Result<()>,
{
    if columns.len() != Row::COLUMNS.len() {
        return Err("numeric upload records must describe every row column".into());
    }
    geometry.check("bounds", Auxiliary::SUPPORTED.bounds)?;
    // Check out the scratch rather than holding a RefCell borrow across host
    // evaluation: an opaque host expression may invoke another query.
    let mut raw = NUMERIC_UPLOAD_SCRATCH.with(|cache| std::mem::take(&mut *cache.borrow_mut()));
    raw.resize_with(Row::COLUMNS.len(), Vec::new);
    let result = (|| {
        fill(&mut raw)?;
        upload_numeric_lanes(pool, &raw, columns, geometry)
    })();
    for column in &mut raw {
        column.clear();
    }
    NUMERIC_UPLOAD_SCRATCH.with(|cache| *cache.borrow_mut() = raw);
    result
}

/// The full range of a scalar lane, which must be representable in i64.
fn scalar_bounds(column: gpu_datalog_runtime::Column) -> Result<Bounds> {
    let bits = column.bits();
    let (min, max) = if column.is_signed() {
        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
    } else {
        (0, (1i128 << bits) - 1)
    };
    match (i64::try_from(min), i64::try_from(max)) {
        (Ok(min), Ok(max)) => Ok(Bounds::Inclusive { min, max }),
        _ => Err(format!("{column:?} upload lanes have no i64 scalar range").into()),
    }
}

fn upload_numeric_lanes<Row: gpu_datalog_runtime::ScalarTuple>(
    pool: Arc<Pool>,
    raw: &[Vec<i64>],
    records: &[UploadColumn],
    geometry: Geometry,
) -> Result<DeviceColumns<'static, Row>> {
    let rows = raw.first().ok_or("numeric upload needs a column")?.len();
    if raw.len() != Row::COLUMNS.len() || raw.iter().any(|column| column.len() != rows) {
        return Err("numeric upload columns must match the row layout".into());
    }
    if rows > u32::MAX as usize {
        return Err("numeric upload exceeds the u32 row domain".into());
    }
    let metadata = Arc::new(Buffer::from_host(
        pool.clone(),
        &[gpu_device_columns::OutputCount {
            rows: rows as u64,
            error: 0,
            padding: 0,
        }],
    )?);
    let columns = raw
        .iter()
        .zip(records)
        .zip(Row::COLUMNS)
        .map(|((values, record), &column)| {
            let input = Buffer::from_host(pool.clone(), values)?;
            let bounds = match record.bounds {
                UploadBounds::Measure => source_bounds(
                    &pool,
                    ColumnDescriptor::native_source(input.ptr().cast(), rows),
                    rows,
                    geometry,
                )?,
                UploadBounds::Scalar => scalar_bounds(column)?,
            };
            let bounds = if rows == 0 { Bounds::Empty } else { bounds };
            let codec = match record.codec {
                UploadCodec::For => Codec::For,
            };
            // The upload initialized the complete prefix and already measured
            // its source bounds (or supplied a proven scalar range). Reuse that
            // enclosure without another publication reduction or readback.
            unsafe {
                EncodedColumn::from_device_with_bounds(
                    pool.clone(),
                    input.ptr(),
                    rows,
                    metadata.clone(),
                    0,
                    codec,
                    bounds,
                )
                .map(Arc::new)
            }
        })
        .collect::<Result<Vec<_>>>()?;
    let bounds = columns.iter().map(|column| column.bounds()).collect();
    let host_views: Vec<_> = columns
        .iter()
        .map(|column| unsafe { column.view() })
        .collect();
    let views = Arc::new(Buffer::from_host(pool.clone(), &host_views)?);
    // Columns are initialized on this pool's stream; the table retains every
    // owner and its exact row count. Primitive lanes need no dictionary IDs.
    Ok(unsafe {
        DeviceColumns::from_parts(
            gpu_device_columns::Table {
                columns,
                views,
                metadata,
                capacity: rows,
                bounds,
                statuses: Vec::new(),
            },
            Arc::new(cq_gpu_runtime::Dictionary::default()),
            pool,
        )
    })
}

/// Host codec for the catalog's shared, order-preserving dense ID domain.
/// Missing constants stay absent rather than aliasing any stored ID.
#[derive(Clone, Copy)]
pub struct DenseDictionary<'a> {
    domain: &'a Domain,
}
impl<'a> DenseDictionary<'a> {
    pub fn new(domain: &'a Domain) -> Self {
        Self { domain }
    }
    pub fn from_catalog(catalog: &'a Catalog, name: &str) -> Result<Self> {
        Ok(Self::new(catalog.domain(name)?))
    }
    pub fn domain(&self) -> &'a Domain {
        self.domain
    }
    pub fn encode(&self, value: i64) -> Option<u32> {
        self.domain.id(value)
    }
    // DECODE ?: domain ordinal inverse has no local caller read/publication evidence.
    pub fn decode(&self, id: u32) -> Option<i64> {
        // DECODE ?: checked domain lookup reconstructs a source key for an unspecified consumer.
        ((id as usize) < self.len()).then(|| self.domain.value(id))
    }
    pub fn len(&self) -> usize {
        self.domain.len()
    }
    pub fn is_empty(&self) -> bool {
        self.domain.is_empty()
    }
    pub fn bits(&self) -> u32 {
        self.domain.bits()
    }
    pub fn bounds(&self) -> Bounds {
        self.domain.bounds()
    }
}

/// An owning source column and its known live row prefix.
/// Bounds enclose the live values; a subset need not retain either endpoint.
#[derive(Clone)]
pub struct ColumnDescriptor {
    owner: ColumnOwner,
    rows: usize,
    bounds: Bounds,
    source: gpu_device_columns::SourceView,
}
#[derive(Clone)]
enum ColumnOwner {
    Encoded(Arc<EncodedColumn>),
    Rows(Arc<Buffer<i64>>),
    Packed(Arc<Buffer<u64>>),
}
impl ColumnDescriptor {
    pub fn from_catalog(catalog: &Catalog, table: &str, column: &str) -> Result<Self> {
        unsafe {
            Self::new(
                catalog.column(table, column)?.column.clone(),
                catalog.rows(table)?,
            )
        }
    }
    /// Describe an explicit resident column without reading its device count.
    ///
    /// # Safety
    /// `rows` must be the initialized live prefix, ready on the column's pool
    /// stream. Its count must not change during the build.
    pub unsafe fn new(column: Arc<EncodedColumn>, rows: usize) -> Result<Self> {
        if rows > column.capacity() {
            return Err("source rows exceed column capacity".into());
        }
        Ok(Self {
            bounds: column.bounds(),
            source: unsafe { column.view() }.into(),
            owner: ColumnOwner::Encoded(column),
            rows,
        })
    }
    /// Project a field from resident row-major storage without copying.
    ///
    /// # Safety
    /// The first `count` rows must be initialized on the buffer's pool stream,
    /// remain immutable during the build, and have values enclosed by `bounds`.
    pub unsafe fn from_rows(
        rows: Arc<Buffer<i64>>,
        count: usize,
        width: usize,
        slot: usize,
        bounds: Bounds,
    ) -> Result<Self> {
        if slot >= width || count.checked_mul(width).is_none_or(|len| len > rows.len()) {
            return Err("stored row projection exceeds its buffer".into());
        }
        let data = rows
            .ptr()
            .wrapping_add(if count == 0 { 0 } else { slot })
            .cast();
        let mut source = Self::native_source(data, count);
        source.stride = width as u64;
        Ok(Self {
            owner: ColumnOwner::Rows(rows),
            rows: count,
            bounds,
            source,
        })
    }
    /// Project a recorded canonical-key field without unpacking its column.
    ///
    /// # Safety
    /// The first `count` keys must be initialized on the buffer's pool stream
    /// and immutable during the build. Decoded values must fit i64 and `bounds`.
    pub unsafe fn from_packed(
        keys: Arc<Buffer<u64>>,
        count: usize,
        lanes: usize,
        field: canon::PackedField,
        bounds: Bounds,
    ) -> Result<Self> {
        if lanes == 0
            || count > keys.len() / lanes
            || field.bits > 64
            || field.shift as usize > lanes.saturating_mul(64)
            || field.bits as usize > lanes.saturating_mul(64) - field.shift as usize
        {
            return Err("packed source projection exceeds its buffer or key".into());
        }
        let mut source = Self::native_source(keys.ptr(), count);
        source.packed = 1;
        source.stride = lanes as u64;
        source.shift = field.shift;
        source.mask = if field.bits == 64 {
            u64::MAX
        } else {
            (1u64 << field.bits) - 1
        };
        source.base = field.base;
        Ok(Self {
            owner: ColumnOwner::Packed(keys),
            rows: count,
            bounds,
            source,
        })
    }
    fn native_source(data: *const u64, rows: usize) -> gpu_device_columns::SourceView {
        ColumnView {
            headers: std::ptr::null(),
            data,
            len: rows as u64,
            count: std::ptr::null(),
            codec: Codec::Plain as u32,
        }
        .into()
    }
    pub fn pool(&self) -> &Arc<Pool> {
        match &self.owner {
            ColumnOwner::Encoded(column) => column.pool(),
            ColumnOwner::Rows(rows) => rows.pool(),
            ColumnOwner::Packed(keys) => keys.pool(),
        }
    }
    pub fn bounds(&self) -> Bounds {
        self.bounds
    }
    pub fn rows(&self) -> usize {
        self.rows
    }
    fn view(&self) -> gpu_device_columns::SourceView {
        self.source
    }
}

// DECODE ?: source-bound reduction accepts identity and packed sources; caller representation facts decide whether it decodes.
/// `geometry` is the checked `bounds` family geometry.
fn source_bounds(
    pool: &Arc<Pool>,
    source: gpu_device_columns::SourceView,
    rows: usize,
    geometry: Geometry,
) -> Result<Bounds> {
    if rows == 0 {
        return Ok(Bounds::Empty);
    }
    let rows_u32 = u32::try_from(rows).map_err(|_| "numeric bounds exceed the u32 row domain")?;
    let module = build_module(pool)?;
    let shape = module.prepare_numeric_bounds(geometry.config(1))?;
    let blocks = geometry.grid(shape.function(), rows)?;
    // One (min, max) partial per warp of every launched block.
    let partials = blocks as usize * (geometry.block_threads as usize / 32) * 2;
    let partial = unsafe { Buffer::<i64>::uninitialized(pool.clone(), partials)? };
    // DECODE V: bounds discovery launches source reconstruction before index building; P6 consume recorded summaries instead.
    module.numeric_bounds(
        pool.stream(),
        &module.prepare_numeric_bounds(geometry.config(blocks))?,
        source,
        rows_u32,
        partial.ptr(),
    )?;
    let partial = partial.to_host()?;
    let (min, max) = partial
        .chunks_exact(2)
        .fold((i64::MAX, i64::MIN), |(min, max), pair| {
            (min.min(pair[0]), max.max(pair[1]))
        });
    Ok(Bounds::Inclusive { min, max })
}

/// One dense u32 key level, in lexicographic order. Values are translated by
/// the recorded column minimum before indexing; payload values stay unchanged.
#[derive(Clone)]
pub struct KeyDescriptor {
    pub column: ColumnDescriptor,
    pub domain_size: usize,
}

/// Enclosure certified by a full-key radix input's immutable packing.
pub fn radix_field_bounds(packing: &gpu_datalog_runtime::Packing, index: usize) -> Result<Bounds> {
    let field = packing.packed_fields().nth(index).ok_or("missing radix bounds field")?;
    if !(1..=32).contains(&field.bits) { return Err("invalid radix field width".into()); }
    let span = 1i64 << field.bits;
    let min = if field.signed != 0 { -(span / 2) } else { 0 };
    Ok(Bounds::Inclusive { min, max: min + span - 1 })
}

fn key_base(bounds: Bounds) -> i64 {
    match bounds {
        Bounds::Empty => 0,
        Bounds::Inclusive { min, .. } => min,
    }
}

/// Checked directory extent for a possibly signed, dense integer domain.
pub fn dense_key_domain(bounds: Bounds) -> Result<usize> {
    match bounds {
        Bounds::Empty => Ok(0),
        Bounds::Inclusive { min, max } => {
            let span = max
                .checked_sub(key_base(bounds))
                .and_then(|span| span.checked_add(1))
                .filter(|&span| min <= max && span > 0 && span < u32::MAX as i64)
                .ok_or("dense key domain must leave u32::MAX available as a sentinel")?;
            Ok(usize::try_from(span)?)
        }
    }
}

#[cfg(test)]
mod dense_key_tests {
    use super::{dense_key_domain, key_base, Bounds};

    #[test]
    fn radix_fields_use_recorded_value_bits_not_carrier_widths() {
        use gpu_datalog_runtime::Column;
        assert_eq!(super::radix_source_field(Bounds::Inclusive { min: 3, max: 127 }, Column::U32).unwrap(), (7, false));
        assert_eq!(super::radix_source_field(Bounds::Inclusive { min: -128, max: 127 }, Column::I32).unwrap(), (8, true));
        assert_eq!(super::radix_source_field(Bounds::Inclusive { min: -1, max: 0 }, Column::I32).unwrap(), (1, true));
        assert_eq!(super::radix_source_field(Bounds::Empty, Column::U32).unwrap(), (1, false));
        assert!(super::radix_source_field(Bounds::Inclusive { min: -1, max: 4 }, Column::U32).is_err());
        assert!(super::radix_source_field(Bounds::Inclusive { min: 0, max: 1i64 << 40 }, Column::I64).is_err());
    }

    #[test]
    fn domains_translate_from_their_recorded_minimum() {
        for (min, max, base, size) in [
            (-3, -1, -3, 3),
            (-3, 2, -3, 6),
            (i64::MIN, i64::MIN, i64::MIN, 1),
            (7, 100, 7, 94),
        ] {
            let bounds = Bounds::Inclusive { min, max };
            assert_eq!(key_base(bounds), base);
            assert_eq!(dense_key_domain(bounds).unwrap(), size);
        }
        assert_eq!(key_base(Bounds::Empty), 0);
        assert_eq!(dense_key_domain(Bounds::Empty).unwrap(), 0);
    }

    #[test]
    fn unrepresentable_dense_domains_fail_before_key_normalization() {
        for (min, max) in [
            (i64::MIN, i64::MAX),
            (i64::MIN, 0),
            (0, i64::MAX),
            (-1, u32::MAX as i64 - 2),
            (0, u32::MAX as i64 - 1),
            (2, 1),
        ] {
            assert!(dense_key_domain(Bounds::Inclusive { min, max }).is_err());
        }
        assert_eq!(
            dense_key_domain(Bounds::Inclusive {
                min: -1,
                max: u32::MAX as i64 - 3
            })
            .unwrap(),
            u32::MAX as usize - 1,
        );
    }
}
#[derive(Clone)]
pub struct RangeSelection {
    pub column: ColumnDescriptor,
    pub start: i64,
    pub end: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayloadKind {
    U32,
    I32,
    I64,
}
#[derive(Clone)]
pub struct PayloadDescriptor {
    pub column: ColumnDescriptor,
    pub kind: PayloadKind,
}
#[derive(Clone)]
pub struct RangeDescriptor {
    pub key: Vec<KeyDescriptor>,
    /// Checked allocation size, including the terminal lower-bound entry.
    pub directory_entries: usize,
    /// A half-open predicate applied before sorting, not a post-build filter.
    pub selection: Option<RangeSelection>,
    pub payload: Vec<PayloadDescriptor>,
}

impl RangeDescriptor {
    fn base_rows(&self) -> Result<usize> {
        self.key
            .first()
            .map(|key| &key.column)
            .or_else(|| self.payload.first().map(|payload| &payload.column))
            .or_else(|| self.selection.as_ref().map(|selection| &selection.column))
            .map(|column| column.rows)
            .ok_or_else(|| "range descriptor needs a column establishing its live row count".into())
    }

    fn directory_entries(&self) -> Option<usize> {
        let valid = match self.key.first() {
            None => self.directory_entries == 0,
            Some(key) => self.directory_entries.checked_sub(1) == Some(key.domain_size),
        };
        valid.then_some(self.directory_entries)
    }
}

/// Catalog names are relative to `table`; dictionary sizes remain explicit.
pub struct CatalogKeyDescriptor {
    pub column: String,
    pub domain_size: usize,
}
pub struct CatalogRangeSelection {
    pub column: String,
    pub start: i64,
    pub end: i64,
}
pub struct CatalogRangeDescriptor {
    pub table: String,
    pub key: Vec<CatalogKeyDescriptor>,
    pub directory_entries: usize,
    pub selection: Option<CatalogRangeSelection>,
    pub payload: Vec<String>,
}
impl RangeDescriptor {
    pub fn from_catalog(catalog: &Catalog, descriptor: &CatalogRangeDescriptor) -> Result<Self> {
        let column = |name: &str| ColumnDescriptor::from_catalog(catalog, &descriptor.table, name);
        let key = descriptor
            .key
            .iter()
            .map(|key| {
                if !matches!(
                    &catalog.column(&descriptor.table, &key.column)?.kind,
                    Kind::Id(_)
                ) {
                    return Err("range keys must be dense domain ID columns".into());
                }
                Ok(KeyDescriptor {
                    column: column(&key.column)?,
                    domain_size: key.domain_size,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let selection = descriptor
            .selection
            .as_ref()
            .map(|selection| -> Result<RangeSelection> {
                Ok(RangeSelection {
                    column: column(&selection.column)?,
                    start: selection.start,
                    end: selection.end,
                })
            })
            .transpose()?;
        let payload = descriptor
            .payload
            .iter()
            .map(|name| {
                let kind = match &catalog.column(&descriptor.table, name)?.kind {
                    Kind::Id(_) => PayloadKind::U32,
                    Kind::I32 => PayloadKind::I32,
                };
                Ok(PayloadDescriptor {
                    column: column(name)?,
                    kind,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            directory_entries: descriptor.directory_entries,
            key,
            selection,
            payload,
        })
    }
}

fn radix_source_field(bounds: Bounds, column: gpu_datalog_runtime::Column) -> Result<(u32, bool)> {
    let signed = column.is_signed();
    let bits = match bounds {
        Bounds::Empty => 1,
        Bounds::Inclusive { min, max } if min <= max => {
            if signed {
                let negative = if min < 0 { (!min) as u64 } else { 0 };
                1 + (64 - negative.max(max.max(0) as u64).leading_zeros())
            } else {
                if min < 0 { return Err("unsigned radix key has negative recorded bounds".into()); }
                (64 - (max as u64).leading_zeros()).max(1)
            }
        }
        _ => return Err("radix key has invalid recorded bounds".into()),
    };
    if bits > 32 || bits > column.bits() {
        return Err("recorded radix key exceeds its <=32-bit code carrier".into());
    }
    Ok((bits, signed))
}

/// Formal rule GPU-RadixSourceBuild over resident CQ sources: one radix
/// publication of the key and value descriptor columns, restricted to the
/// recorded half-open selection when present. Every column shares `pool`
/// and the same live row count; keys and lanes follow the caller's recorded
/// schema (`K`, `C`), checked against the layout's types by the runtime.
/// `selection_geometry` is the recorded `selection` family geometry.
pub fn radix_layout<K, V, W, O, C>(
    pool: &Arc<Pool>,
    params: gpu_datalog_runtime::RadixRunParams,
    keys: &[ColumnDescriptor],
    values: &[ColumnDescriptor],
    selection: Option<&RangeSelection>,
    selection_geometry: Geometry,
) -> Result<gpu_datalog_runtime::RadixLayout<K, V, W, O, C>>
where
    K: gpu_datalog_runtime::ScalarTuple,
    V: gpu_datalog_runtime::ScalarTuple,
    W: gpu_datalog_runtime::Word + 'static,
    O: gpu_datalog_runtime::OffsetWord,
    C: gpu_datalog_runtime::SourceItemColumns,
{
    let rows = keys
        .iter()
        .chain(values)
        .map(|column| column.rows)
        .next()
        .ok_or("radix layout needs a source column")?;
    if keys
        .iter()
        .chain(values)
        .any(|column| column.rows != rows || !Arc::ptr_eq(column.pool(), pool))
    {
        return Err("radix source columns must share the pool and live row count".into());
    }
    let selected = selection
        .map(|selection| select(pool.clone(), selection, selection_geometry))
        .transpose()?;
    let (positions, count) = match &selected {
        Some(selected) => match selected.len()? {
            0 => (std::ptr::null(), 0),
            len => (selected.ptr(), len),
        },
        None => (std::ptr::null(), rows),
    };
    if keys.len() != K::COLUMNS.len() {
        return Err("radix key descriptors differ from the carrier schema".into());
    }
    let fields = keys.iter().zip(K::COLUMNS).map(|(key, &column)| {
        radix_source_field(key.bounds(), column)
    }).collect::<Result<Vec<_>>>()?;
    let packing = gpu_datalog_runtime::RadixLayout::<K, V, W, O, C>::derive_packing_with_fields(&fields)?;
    let keys = keys.iter().map(ColumnDescriptor::view).collect::<Vec<_>>();
    let values = values
        .iter()
        .map(ColumnDescriptor::view)
        .collect::<Vec<_>>();
    // SAFETY: descriptors own their columns, whose live prefixes are ready on
    // `pool`'s stream (ColumnDescriptor contract); selected positions are
    // produced on the same stream and index that prefix.
    unsafe {
        gpu_datalog_runtime::RadixLayout::from_sources_with_packing(
            pool.clone(),
            params,
            packing,
            &keys,
            &values,
            positions,
            count,
        )
    }
}

/// Nonowning generated-kernel ABI. Keep the provider alive and use its stream.
/// Offsets have `domain + 1` entries; payload columns have `len` entries.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RangeView {
    pub offsets: *const u32,
    pub payload: *const device::RangePayloadView,
    pub payload_columns: u32,
    pub domain: u32,
    pub base: i64,
    pub len: u32,
}

/// Kernel ABI of a provider built over a completed publication. Only the
/// device knows whether `index` holds dense offsets or exact sparse keys, and
/// how many rows are live (header word 3, see `device::publication_len`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PublicationView {
    pub index: *const u32,
    pub payload: *const device::RangePayloadView,
}

pub struct PublishedRange(Option<RangeProvider>);
impl PublishedRange {
    /// No index, count upload, or payload-view table for an empty prefix.
    pub const EMPTY: Self = Self(None);
    /// # Safety
    /// Keep this owner alive on its build stream for every user of the view.
    pub unsafe fn view(&self) -> PublicationView {
        let Some(provider) = &self.0 else {
            return PublicationView { index: std::ptr::null(), payload: std::ptr::null() };
        };
        PublicationView { index: provider.offsets.ptr(), payload: provider.payload_views.ptr() }
    }
}

/// The live prefix of a counted publication (R11Counted §3): the producing
/// dispatch's metadata (`meta[0]` demand, `meta[2]` sticky failure), the
/// capacity its rows were allocated for, and the hole's poison word, which a
/// short or failed attempt sets for its final dispatch to report.
#[derive(Clone, Copy)]
pub struct Counted {
    pub meta: *const u32,
    pub capacity: usize,
    pub poison: *mut u32,
}

/// Smallest counted capacity: one single-tile sort (`tight_single_tile`).
pub const COUNTED_MIN_ROWS: usize = 256 * kernels::TIGHT_SINGLE_ITEMS;

/// Capacity of a counted store after a miss with `demand` rows: half again
/// (R11Counted3 capacity simulation, `capacity-sim.txt`), within u32 rows.
pub fn counted_capacity(demand: usize) -> usize {
    demand.saturating_add(demand / 2).clamp(COUNTED_MIN_ROWS, u32::MAX as usize)
}

/// One counted intermediate store of a hole, retained so that a replay can
/// resume after it: its metadata (read only to locate a miss) and providers.
pub struct CountedStore {
    meta: Option<Buffer<u32>>,
    rows: Option<Buffer<i64>>,
    capacity: usize,
    providers: Vec<PublishedRange>,
}
impl CountedStore {
    pub fn new(meta: Buffer<u32>, capacity: usize, providers: Vec<PublishedRange>) -> Self {
        Self { meta: Some(meta), rows: None, capacity, providers }
    }
    /// A single-reader witness cut owns the flat bag, not a sorted provider.
    pub fn witness(meta: Buffer<u32>, rows: Buffer<i64>, capacity: usize) -> Self {
        Self { meta: Some(meta), rows: Some(rows), capacity, providers: Vec::new() }
    }
    pub fn empty_witness() -> Self {
        Self { meta: None, rows: None, capacity: 0, providers: Vec::new() }
    }
    pub fn capacity(&self) -> usize { self.capacity }
    pub fn cut_rows(&self) -> *const i64 {
        self.rows.as_ref().map_or(std::ptr::null(), |rows| rows.ptr())
    }
    pub fn cut_meta(&self) -> *const u32 {
        self.meta.as_ref().map_or(std::ptr::null(), |meta| meta.ptr())
    }
    pub fn provider(&self, index: usize) -> &PublishedRange {
        &self.providers[index]
    }
}

/// Device state of a parked hole that a replay at its epoch cut resumes from
/// instead of re-running the hole: the counted stores and the final
/// dispatch's root selection. Inputs are the same snapshots (the cut validates
/// before any publication), so retained state is still exact.
pub struct Resume {
    pub stores: Vec<Option<CountedStore>>,
    pub select: Option<(Buffer<u32>, Buffer<u32>)>,
}

/// Locate the first counted store whose attempt missed its capacity, with its
/// exact demand; `None` when every store fit. Only a replay path (a poisoned
/// terminal, or a cold chunk retry) reads the stores' metadata. Earlier
/// stores fit, so a sticky failure in the first invalid store is genuine.
pub fn short_store<'a>(stores: impl IntoIterator<Item = &'a CountedStore>) -> Result<Option<(usize, usize)>> {
    for (index, store) in stores.into_iter().enumerate() {
        let Some(meta) = &store.meta else { continue; };
        let meta = meta.to_host_prefix(3)?;
        gpu_datalog_runtime::record_readback();
        if meta[2] != 0 {
            return Err("Sequence device count or fold overflow".into());
        }
        if meta[0] as usize > store.capacity {
            return Ok(Some((index, meta[0] as usize)));
        }
    }
    Ok(None)
}

/// Device-sorted publication keys: `keys` and `values` (source rows) each
/// hold two pairs of `rows` entries; which pair holds the result is known
/// only on the device (`budget_directory` settles it into the first).
struct TightOrder {
    keys: DeviceBuffer<u32>,
    values: DeviceBuffer<u32>,
    /// Lane extrema, then per-lane one-sweep counters and bins.
    control: DeviceBuffer<u64>,
    single: bool,
}
impl TightOrder {
    /// Extrema of the leading key, which was sorted last.
    fn lead(&self) -> *const u32 {
        pointer(&self.control).cast::<u32>()
    }
}

/// One shared base-row map for all immutable payload columns. The pool
/// outlives the RCCL buffer, whose resource and stream it owns.
struct RangeOrder {
    rows: DeviceBuffer<u32>,
    _pool: Arc<Pool>,
}

/// Only projections from build-time storage need their own value buffer.
enum PayloadStorage {
    Resident {
        column: Arc<EncodedColumn>,
        order: Option<std::rc::Rc<RangeOrder>>,
    },
    Snapshot(EncodedColumn),
}

pub struct RangePayload {
    storage: PayloadStorage,
    len: usize,
    bounds: Bounds,
}
impl RangePayload {
    fn view(&self) -> device::RangePayloadView {
        let (column, order) = match &self.storage {
            PayloadStorage::Resident { column, order } => (
                column.as_ref(),
                order.as_ref().map_or(std::ptr::null(), |order| pointer(&order.rows)),
            ),
            PayloadStorage::Snapshot(column) => (column, std::ptr::null()),
        };
        device::RangePayloadView { column: unsafe { column.view() }, order }
    }
    pub fn bounds(&self) -> Bounds { self.bounds }

    /// Download logical values in occurrence order. This is not a build step.
    pub fn to_host(&self) -> Result<Vec<i64>> {
        match &self.storage {
            PayloadStorage::Snapshot(column) => column.to_host(),
            PayloadStorage::Resident { column, .. } => {
                let view = self.view();
                unsafe {
                    EncodedColumn::gather_plain(column.pool().clone(), view.column.into(), view.order, self.len)?
                }.to_host()
            }
        }
    }
}

/// An immutable, duplicate-preserving sorted range index. A keyed lookup is
/// [offsets[key], offsets[key+1]); an empty key denotes [0,len) without a directory.
pub struct RangeProvider {
    offsets: Buffer<u32>,
    payload: Vec<RangePayload>,
    payload_views: Arc<Buffer<device::RangePayloadView>>,
    domain: u32,
    base: i64,
    len: u32,
}
impl RangeProvider {
    /// Construction follows the selected provider, including its reusable workspace ABI.
    pub fn builder<'pool>(pool: &'pool Arc<Pool>, aux: &Auxiliary) -> Result<RangeBuilder<'pool>> {
        RangeBuilder::new(pool, aux)
    }
    pub fn build(pool: Arc<Pool>, descriptor: &RangeDescriptor, aux: &Auxiliary) -> Result<Self> {
        RangeBuilder::new(&pool, aux)?.build(descriptor)
    }
    pub fn from_catalog(
        pool: Arc<Pool>,
        catalog: &Catalog,
        descriptor: &CatalogRangeDescriptor,
        aux: &Auxiliary,
    ) -> Result<Self> {
        Self::build(
            pool,
            &RangeDescriptor::from_catalog(catalog, descriptor)?,
            aux,
        )
    }
    pub fn len(&self) -> usize {
        self.len as usize
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn domain_size(&self) -> usize {
        self.domain as usize
    }
    pub fn pool(&self) -> &Arc<Pool> {
        self.offsets.pool()
    }
    pub fn offsets(&self) -> &Buffer<u32> {
        &self.offsets
    }
    pub fn offset_bounds(&self) -> Bounds {
        if self.offsets.len() == 0 {
            Bounds::Empty
        } else {
            Bounds::Inclusive { min: 0, max: i64::from(self.len) }
        }
    }
    pub fn payload(&self) -> &[RangePayload] {
        &self.payload
    }
    pub fn bytes(&self) -> usize {
        self.offsets.bytes()
            + self.payload_views.bytes()
            + self.payload.iter().find_map(|p| match &p.storage {
                PayloadStorage::Resident { order: Some(order), .. } => Some(order.rows.len() * 4),
                _ => None,
            }).unwrap_or(0)
            + self.payload.iter().map(|p| match &p.storage {
                PayloadStorage::Snapshot(column) => column.bytes(),
                PayloadStorage::Resident { .. } => 0,
            }).sum::<usize>()
    }
    /// # Safety
    /// The returned views may only be read on `self.pool().stream()` while
    /// this provider is alive, within the advertised domain/row/column bounds.
    pub unsafe fn view(&self) -> RangeView {
        RangeView {
            offsets: self.offsets.ptr(),
            payload: self.payload_views.ptr(),
            payload_columns: self.payload.len() as u32,
            domain: self.domain,
            base: self.base,
            len: self.len,
        }
    }
}

thread_local! {
    static BUILD_MODULE: RefCell<Option<(Arc<CudaContext>, kernels::build::LoadedModule)>> =
        const { RefCell::new(None) };
    static RADIX_WORKSPACES: RefCell<Vec<RadixWorkspace>> =
        const { RefCell::new(Vec::new()) };
}

/// Release this thread's idle range-sort and grouped-sort device scratch.
///
/// Call after dropping stratum-local providers, before [`Pool::release_unused`].
/// Published results and checked-out providers retain their own allocations.
/// Frees follow prior uses on the matching pool's stream; this does not wait
/// for completion. Pooled library scratch is included in pool memory stats.
pub fn release_cached_scratch(pool: &Arc<Pool>) {
    RADIX_WORKSPACES.with(|cache| {
        cache.borrow_mut().retain(|scratch| !Arc::ptr_eq(&scratch.pool, pool));
    });
}

/// Keep only the most recently used context's named build module on this thread.
pub(crate) fn build_module(pool: &Pool) -> Result<kernels::build::LoadedModule> {
    BUILD_MODULE.with(|cache| {
        if let Some((context, module)) = cache.borrow().as_ref() {
            if Arc::ptr_eq(context, pool.context()) {
                return Ok(module.clone());
            }
        }
        let module = unsafe { kernels::build::load(pool.context())? };
        *cache.borrow_mut() = Some((pool.context().clone(), module.clone()));
        Ok(module)
    })
}

type PooledRadixWorkspace = rccl_cub::DeviceRadixSortBufferWorkspace<
    rccl_memory::DeviceBuffer<'static, u64, &'static MemoryResource>,
    rccl_memory::DeviceBuffer<'static, i32, &'static MemoryResource>,
    rccl_memory::DeviceBuffer<'static, i32, &'static MemoryResource>,
>;
struct RadixWorkspace {
    rows: usize,
    wide_keys: bool,
    workspace: PooledRadixWorkspace,
    pool: Arc<Pool>,
}

/// Retain grow-only controls for each key width on the active pool.
/// RCCL clears controls before each sort; sharing is stream ordered.
/// Published results never borrow this scratch.
fn with_radix_workspace(
    pool: &Arc<Pool>,
    launch: &rccl_cub::cuda::Launch<'_, '_>,
    rows: usize,
    wide_keys: bool,
    sort: impl FnOnce(&mut PooledRadixWorkspace) -> Result<()>,
) -> Result<()> {
    RADIX_WORKSPACES.with(|cache| {
        let mut cache = cache.borrow_mut();
        let index = match cache.iter().position(|scratch| {
            Arc::ptr_eq(&scratch.pool, pool) && scratch.rows >= rows && scratch.wide_keys == wide_keys
        }) {
            Some(index) => {
                let scratch = cache.remove(index);
                cache.push(scratch);
                cache.len() - 1
            }
            None => {
                // On a new pool only, evict the oldest pool if all eight
                // entries are occupied. Each pool has at most two widths.
                // The hot (reused workspace) path needs no temporary Vec.
                if cache.len() >= POOL_CACHE_ENTRIES && !cache.iter().any(|s| Arc::ptr_eq(&s.pool, pool)) {
                    let pools = cache.iter().enumerate().filter(|(i, s)|
                        !cache[..*i].iter().any(|p| Arc::ptr_eq(&p.pool, &s.pool))
                    ).count();
                    if pools >= POOL_CACHE_ENTRIES {
                        let oldest = Arc::as_ptr(&cache[0].pool);
                        cache.retain(|s| Arc::as_ptr(&s.pool) != oldest);
                    }
                }
                cache.retain(|scratch| !Arc::ptr_eq(&scratch.pool, pool) || scratch.wide_keys != wide_keys);
                pool.context().bind_to_thread()?;
                // SAFETY: workspace drops before its retained stable-address pool.
                let retained: &'static Pool = unsafe { &*Arc::as_ptr(pool) };
                assert!(std::ptr::eq(launch.stream(), retained.stream().as_ref()));
                let launch: rccl_cub::cuda::Launch<'static, '_> =
                    unsafe { std::mem::transmute(*launch) };
                let workspace = if wide_keys {
                    rccl_cub::device_radix_sort_pairs_buffer_workspace_in::<u64, u32, _>(retained.resource(), &launch, rows)?
                } else {
                    rccl_cub::device_radix_sort_pairs_buffer_workspace_in::<u32, u32, _>(retained.resource(), &launch, rows)?
                };
                cache.push(RadixWorkspace {
                    rows,
                    wide_keys,
                    workspace,
                    pool: pool.clone(),
                });
                cache.len() - 1
            }
        };
        sort(&mut cache[index].workspace)
    })
}

/// Per-provider payload count owner and descriptor storage. Construct during program
/// setup; published results retain their owners across later builds.
pub struct RangeWorkspace {
    row_count: Arc<Buffer<u64>>,
    payload_views: Arc<Buffer<device::RangePayloadView>>,
    host_views: Vec<device::RangePayloadView>,
    row_value: usize,
    base_rows: usize,
    entries: usize,
}
impl RangeWorkspace {
    pub fn new(pool: Arc<Pool>, descriptor: &RangeDescriptor) -> Result<Self> {
        let rows = descriptor.base_rows()?;
        let entries = descriptor
            .directory_entries()
            .ok_or("range domain overflow")?;
        Self::for_shape(pool, rows, descriptor.payload.len(), entries)
    }
    fn for_shape(pool: Arc<Pool>, rows: usize, columns: usize, entries: usize) -> Result<Self> {
        let row_count = Arc::new(Buffer::from_host(pool.clone(), &[rows as u64])?);
        Self::with_count(pool, row_count, rows, columns, entries)
    }
    /// `row_count` is the payload snapshots' device count: written from the
    /// host for exact rows, or by the build itself for a counted extent.
    fn with_count(pool: Arc<Pool>, row_count: Arc<Buffer<u64>>, rows: usize, columns: usize, entries: usize)
        -> Result<Self>
    {
        Ok(Self {
            row_count,
            payload_views: Arc::new(unsafe {
                Buffer::uninitialized(pool, columns)?
            }),
            host_views: Vec::with_capacity(columns),
            row_value: rows,
            base_rows: rows,
            entries,
        })
    }
    pub fn matches(&self, pool: &Arc<Pool>, descriptor: &RangeDescriptor) -> bool {
        Arc::ptr_eq(self.row_count.pool(), pool)
            && descriptor.base_rows().ok() == Some(self.base_rows)
            && descriptor.directory_entries() == Some(self.entries)
            && descriptor.payload.len() == self.payload_views.len()
    }
}

/// Reuse loaded build/RCCL programs across providers on the existing pool.
/// Fresh builders also share the named module and radix controls on this thread.
/// Every build launches with the recorded `selection` and `range` geometries.
pub struct RangeBuilder<'pool> {
    pool: &'pool Arc<Pool>,
    module: kernels::build::LoadedModule,
    thrust: rccl_thrust::cuda::Program<'pool>,
    cub: rccl_cub::cuda::Program<'pool>,
    selection: Geometry,
    range: Geometry,
}
impl<'pool> RangeBuilder<'pool> {
    pub fn new(pool: &'pool Arc<Pool>, aux: &Auxiliary) -> Result<Self> {
        aux.validate()?;
        Ok(Self {
            module: build_module(pool)?,
            thrust: rccl_thrust::cuda::Program::load(pool.context())?,
            cub: rccl_cub::cuda::Program::load(pool.context())?,
            pool,
            selection: aux.selection,
            range: aux.range,
        })
    }
    pub fn pool(&self) -> &Arc<Pool> {
        self.pool
    }
    pub fn from_catalog(
        &self,
        catalog: &Catalog,
        descriptor: &CatalogRangeDescriptor,
    ) -> Result<RangeProvider> {
        self.build(&RangeDescriptor::from_catalog(catalog, descriptor)?)
    }
    /// Index a validated publication. The reservation always fits the exact
    /// sparse form; the device writes a dense directory instead whenever the
    /// exact span of the leading key (its sorted first and last occurrence)
    /// fits the reservation, so no extrema cross to the host.
    pub fn build_publication(&self, keys: &[ColumnDescriptor], payload: &[PayloadDescriptor]) -> Result<PublishedRange> {
        self.publish(keys, payload, None)
    }

    /// Index a counted publication (R11Counted §3): the descriptors' rows are
    /// the store's capacity, and only the device knows its live prefix. Every
    /// allocation, grid and library call is sized by the capacity; every
    /// kernel processes only the live rows. A short or failed attempt
    /// publishes no rows and poisons the hole (see `live_rows`).
    ///
    /// # Safety
    /// `counted.meta` is the producing dispatch's metadata, complete on this
    /// pool's stream before the build and unchanged during it; its live prefix
    /// of the descriptors' storage is initialized. `counted.poison` is a
    /// writable device word that outlives the build's stream work.
    pub unsafe fn build_counted(&self, keys: &[ColumnDescriptor], payload: &[PayloadDescriptor], counted: Counted)
        -> Result<PublishedRange>
    {
        self.publish(keys, payload, Some(counted))
    }

    fn publish(&self, keys: &[ColumnDescriptor], payload: &[PayloadDescriptor], counted: Option<Counted>)
        -> Result<PublishedRange>
    {
        let rows = keys.first().or_else(|| payload.first().map(|p| &p.column))
            .ok_or("range publication has no source column")?.rows;
        u32::try_from(rows)?;
        u32::try_from(payload.len())?;
        for column in keys.iter().chain(payload.iter().map(|p| &p.column)) {
            if column.rows != rows || !Arc::ptr_eq(column.pool(), self.pool) {
                return Err("range publication columns must share a pool and live prefix".into());
            }
        }
        let (count, poison) = match counted {
            None if rows == 0 => return Ok(PublishedRange::EMPTY),
            None => (std::ptr::null(), std::ptr::null_mut()),
            Some(counted) if counted.capacity == rows && rows != 0 && !counted.meta.is_null() =>
                (counted.meta, counted.poison),
            Some(_) => return Err("counted publication extent differs from its capacity".into()),
        };
        validate_payload(payload, rows)?;
        // The payload snapshots' logical count: exact on the host, or written
        // by the directory kernel from the device count.
        let row_count = Arc::new(if count.is_null() {
            Buffer::from_host(self.pool.clone(), &[rows as u64])?
        } else {
            unsafe { Buffer::uninitialized(self.pool.clone(), 1)? }
        });
        let rows_out = if count.is_null() { std::ptr::null_mut() } else { row_count.ptr() };
        let mut workspace = RangeWorkspace::with_count(self.pool.clone(), row_count, rows, payload.len(), 0)?;
        let stream = self.pool.stream();
        let (offsets, order) = match keys.first() {
            Some(first) => {
                let u32_span = |column: &ColumnDescriptor| match column.bounds() {
                    Bounds::Inclusive { min, max } if min <= max && (max.wrapping_sub(min) as u64) <= u32::MAX as u64 =>
                        Some((min, max.wrapping_sub(min) as u64)),
                    _ => None,
                };
                if let (Some((min, span)), true) = (u32_span(first), keys.iter().all(|key| u32_span(key).is_some())) {
                    let sorted = self.tight_order(keys, rows, count, poison)?;
                    let capacity = publication_capacity(rows, span)?;
                    let offsets = unsafe { Buffer::uninitialized(self.pool.clone(),
                        capacity as usize + device::PUBLICATION_HEADER_WORDS)? };
                    let shape = self.module.prepare_budget_directory(self.range.config(1))?;
                    // One warp per directory tile of the largest dense form.
                    let threads = (capacity as usize).div_ceil(kernels::DIRECTORY_TILE).max(rows.div_ceil(32)) * 32;
                    let blocks = self.range.grid(shape.function(), threads)?;
                    let (keys_a, values_a) = (pointer(&sorted.keys), pointer(&sorted.values));
                    // SAFETY: both pairs hold `rows` entries each.
                    let (keys_b, values_b) = unsafe { (keys_a.add(rows), values_a.add(rows)) };
                    self.module.budget_directory(stream,
                        &self.module.prepare_budget_directory(self.range.config(blocks))?,
                        keys_a, keys_b, values_a, values_b, sorted.lead(), sorted.single as u32,
                        rows as u32, count, poison, min, capacity, offsets.ptr(), rows_out)?;
                    release(stream, sorted.keys)?;
                    release(stream, sorted.control)?;
                    (offsets, Some(sorted.values))
                } else {
                    // A key wider than u32 relative to its enclosure: exact i64
                    // keys through the order, two words per row. Padding rows
                    // of a counted extent sort last (`sequence_decode_column`).
                    let (sorted, order) = self.sorted_order(keys.iter(), rows, None, count, poison)?;
                    if let Some(sorted) = sorted { release(stream, sorted)?; }
                    let words = rows.checked_mul(2).ok_or("publication index size overflow")?;
                    let offsets = unsafe { Buffer::uninitialized(self.pool.clone(),
                        words.checked_add(device::PUBLICATION_HEADER_WORDS).ok_or("publication header size overflow")?)? };
                    let shape = self.module.prepare_adaptive_directory(self.range.config(1))?;
                    let blocks = self.range.grid(shape.function(), rows)?;
                    self.module.adaptive_directory(stream,
                        &self.module.prepare_adaptive_directory(self.range.config(blocks))?,
                        first.view(), pointer(&order), rows as u32, count, poison, words as u64, offsets.ptr(), rows_out)?;
                    (offsets, Some(order))
                }
            }
            None => {
                // Payload only: a header carrying the live length.
                let header = if count.is_null() {
                    Buffer::from_host(self.pool.clone(), &[0, 0, 0, rows as u32])?
                } else {
                    let header = unsafe { Buffer::uninitialized(self.pool.clone(), device::PUBLICATION_HEADER_WORDS)? };
                    self.module.publication_header(stream,
                        &self.module.prepare_publication_header(self.range.config(1))?,
                        rows as u32, count, poison, header.ptr(), rows_out)?;
                    header
                };
                (header, None)
            }
        };
        let payload = range_payloads(self.pool, &self.module, self.range, payload, order, rows,
            workspace.row_count.clone(), count)?;
        finish(offsets, payload, 0, 0, rows, &mut workspace).map(|owner| PublishedRange(Some(owner)))
    }
    pub fn build(&self, descriptor: &RangeDescriptor) -> Result<RangeProvider> {
        let mut workspace = RangeWorkspace::new(self.pool.clone(), descriptor)?;
        self.build_with_workspace(descriptor, &mut workspace)
    }
    /// Build on the existing stream, reusing setup-time count and view owners.
    pub fn build_with_workspace(
        &self,
        descriptor: &RangeDescriptor,
        workspace: &mut RangeWorkspace,
    ) -> Result<RangeProvider> {
        if !workspace.matches(self.pool, descriptor) {
            return Err("range workspace does not match the provider descriptor".into());
        }
        let base_rows = descriptor.base_rows()?;
        if base_rows > u32::MAX as usize || descriptor.payload.len() > u32::MAX as usize {
            return Err("range provider exceeds the u32 row/column domain".into());
        }
        let check_column = |column: &ColumnDescriptor| -> Result<()> {
            if column.rows != base_rows || !Arc::ptr_eq(column.pool(), &self.pool) {
                return Err(
                    "range columns must have identical live row counts and share the builder pool"
                        .into(),
                );
            }
            Ok(())
        };
        for key in &descriptor.key {
            check_column(&key.column)?;
            if key.domain_size >= u32::MAX as usize {
                return Err("dense key domain must leave u32::MAX available as a sentinel".into());
            }
            match key.column.bounds() {
                Bounds::Empty if base_rows == 0 => {}
                Bounds::Inclusive { min, max }
                    if max >= min && dense_key_domain(key.column.bounds())? <= key.domain_size => {}
                _ => return Err("key bounds do not fit the declared dense domain".into()),
            }
        }
        if let Some(selection) = &descriptor.selection {
            check_column(&selection.column)?;
        }
        for payload in &descriptor.payload { check_column(&payload.column)?; }
        validate_payload(&descriptor.payload, base_rows)?;
        let pool = self.pool;
        let stream = pool.stream();
        let module = &self.module;
        let (rows, selected) = match &descriptor.selection {
            Some(selection) if base_rows > 0 => {
                let selected = temporary::<u32>(pool, base_rows)?;
                // DECODE V: index selection launch reconstructs values before range comparison; P6 translate predicates to codes.
                let count = selected::launch_select(
                    pool,
                    module,
                    self.selection,
                    selection,
                    base_rows,
                    &selected,
                )?;
                let rows = count.to_host_vec()?[0] as usize;
                release(stream, count)?;
                (rows, Some(selected))
            }
            _ => (base_rows, None),
        };
        if rows != workspace.row_value {
            if Arc::strong_count(&workspace.row_count) != 1 {
                workspace.row_count =
                    Arc::new(Buffer::from_host_async(pool.clone(), &[rows as u64])?);
            } else {
                // The workspace is the only owner; all prior reads on this
                // pool stream precede this asynchronous update.
                unsafe { workspace.row_count.write_async(&[rows as u64])? };
            }
            workspace.row_value = rows;
        }
        let row_count = workspace.row_count.clone();
        if descriptor.key.is_empty() {
            let payload = range_payloads(pool, module, self.range, &descriptor.payload, selected, rows, row_count, std::ptr::null())?;
            let offsets = self.directory(None, workspace.entries)?;
            return finish(offsets, payload, 0, 0, rows, workspace);
        }
        let first = &descriptor.key[0];
        if rows == 0 {
            let offsets = self.directory(None, 0)?;
            let payload = range_payloads(pool, module, self.range, &descriptor.payload, None, 0, row_count, std::ptr::null())?;
            if let Some(selected) = selected {
                release(stream, selected)?;
            }
            return finish(
                offsets,
                payload,
                0,
                0,
                rows,
                workspace,
            );
        }
        let (sorted, order) = self.sorted_order(descriptor.key.iter().map(|k| &k.column), rows, selected.as_ref(),
            std::ptr::null(), std::ptr::null_mut())?;
        let keys = if let Some(keys) = sorted { keys } else {
            let keys = temporary::<u32>(pool, rows)?;
            let shape = module.prepare_sequence_decode_column(self.range.config(1))?;
            let blocks = self.range.grid(shape.function(), rows)?;
            module.sequence_decode_column(stream, &module.prepare_sequence_decode_column(self.range.config(blocks))?,
                first.column.view(), key_base(first.column.bounds()), pointer(&order), rows as u32,
                std::ptr::null(), std::ptr::null_mut(), pointer(&keys), std::ptr::null_mut())?;
            keys
        };
        let offsets = self.directory(Some(&keys), workspace.entries)?;
        let payload = range_payloads(pool, module, self.range, &descriptor.payload, Some(order), rows, row_count, std::ptr::null())?;
        for buffer in std::iter::once(keys).chain(selected) { release(stream, buffer)?; }
        finish(offsets, payload, first.domain_size, key_base(first.column.bounds()), rows, workspace)
    }

    /// Stable lexicographic order of a publication whose key fields each fit
    /// u32 relative to their enclosure minimum. Least significant field
    /// first, each lane is gathered by its first consumer, which also reduces
    /// the lane's exact extrema on the device; the radix passes then cover
    /// exactly those significant bits (passes beyond return at entry). Buffers
    /// and grids follow the extent `rows`; with a device `count` every kernel
    /// sorts only the live prefix. No count, width, extremum or pass count
    /// crosses to the host.
    fn tight_order(&self, fields: &[ColumnDescriptor], rows: usize, count: *const u32, poison: *mut u32)
        -> Result<TightOrder>
    {
        use cuda_core::simt::memory::memset_d8_async;
        let pool = self.pool;
        let stream = pool.stream();
        let module = &self.module;
        let lanes = fields.len();
        let single = rows <= 256 * kernels::TIGHT_SINGLE_ITEMS;
        // Both pairs of each buffer: first [0, rows), second [rows, 2 rows).
        let keys = temporary::<u32>(pool, 2 * rows)?;
        let values = temporary::<u32>(pool, 2 * rows)?;
        // `lanes` extrema words, then per lane four i32 tile counters (two
        // words), four 256-bucket histograms, and their constant-digit mask.
        const LANE_WORDS: usize = 2 + kernels::TIGHT_PASSES * 256 + 1;
        let control_words = lanes + if single { 0 } else { lanes * LANE_WORDS };
        let control = temporary::<u64>(pool, control_words)?;
        unsafe {
            memset_d8_async(control.cu_deviceptr(), 0xff, lanes * 8, stream.cu_stream())?;
            if !single {
                memset_d8_async(control.cu_deviceptr() + lanes as u64 * 8, 0,
                    (control_words - lanes) * 8, stream.cu_stream())?;
            }
        }
        let extrema = |lane: usize| unsafe { pointer(&control).add(lane).cast::<u32>() };
        let (keys_a, values_a) = (pointer(&keys), pointer(&values));
        // SAFETY: both buffers hold two pairs of `rows` entries.
        let (keys_b, values_b) = unsafe { (keys_a.add(rows), values_a.add(rows)) };
        let lane_shape = module.prepare_tight_lane(self.range.config(1))?;
        let lane_launch = module.prepare_tight_lane(self.range.config(self.range.grid(lane_shape.function(), rows)?))?;
        let tiles = rows.div_ceil(kernels::TIGHT_THREADS * kernels::TIGHT_ITEMS);
        let lookback = (!single).then(|| temporary::<u32>(pool, tiles * 256)).transpose()?;
        for lane in (0..lanes).rev() {
            let field = &fields[lane];
            let Bounds::Inclusive { min, .. } = field.bounds() else {
                return Err("nonempty range sort lacks a valid enclosure".into());
            };
            let previous = if lane + 1 < lanes { extrema(lane + 1) as *const u32 } else { std::ptr::null() };
            module.tight_lane(stream, &lane_launch, field.view(), min, values_a, values_b, previous,
                single as u32, rows as u32, count, poison, single as u32, keys_a, values_a, extrema(lane))?;
            if single {
                module.tight_single_tile(stream, &module.prepare_tight_single_tile(LaunchConfig1D::new(1, 256, 0))?,
                    keys_b, values_b, keys_a, values_a, rows as u32, count, extrema(lane))?;
                continue;
            }
            // SAFETY: lane control words follow the extrema of every lane.
            let (counters, bins) = unsafe {
                let base = pointer(&control).add(lanes + lane * LANE_WORDS);
                (base.cast::<i32>(), base.add(2))
            };
            let histogram = module.prepare_tight_histogram(LaunchConfig1D::new(1, 128, 0))?;
            let resident = cq_gpu_runtime::launch_grid_for_kernel(histogram.function(), usize::MAX, 128, 0)?;
            module.tight_histogram(stream, &module.prepare_tight_histogram(LaunchConfig1D::new(resident, 128, 0))?,
                keys_a, rows as u32, count, extrema(lane), bins)?;
            module.tight_exclusive_sum(stream,
                &module.prepare_tight_exclusive_sum(LaunchConfig1D::new(kernels::TIGHT_PASSES as u32, 256, 0))?,
                bins, rows as u32, count, extrema(lane))?;
            let lookback = lookback.as_ref().ok_or("radix lookback missing")?;
            let onesweep = module.prepare_tight_onesweep(LaunchConfig1D::new(tiles as u32, kernels::TIGHT_THREADS as u32, 0))?;
            for pass in 0..kernels::TIGHT_PASSES {
                unsafe { memset_d8_async(lookback.cu_deviceptr(), 0, tiles * 256 * 4, stream.cu_stream())? };
                let (keys_in, values_in, keys_out, values_out) = if pass % 2 == 0 {
                    (keys_a, values_a, keys_b, values_b)
                } else {
                    (keys_b, values_b, keys_a, values_a)
                };
                module.tight_onesweep(stream, &onesweep, pointer(lookback).cast::<i32>(), counters, bins,
                    keys_in, values_in, keys_out, values_out, rows as u32, count, pass as u32, extrema(lane))?;
            }
        }
        if let Some(lookback) = lookback { release(stream, lookback)?; }
        Ok(TightOrder { keys, values, control, single })
    }

    /// Sort the exact mathematical tuple, preserving duplicate occurrences.
    /// A wide coordinate uses two u32 lanes for (value - enclosing minimum).
    /// With a device `count`, the padding rows beyond the live prefix sort
    /// after every live row (multi-lane path only, which publications take).
    fn sorted_order<'a>(&self, fields: impl ExactSizeIterator<Item = &'a ColumnDescriptor> + Clone,
        rows: usize, selected: Option<&DeviceBuffer<u32>>, count: *const u32, poison: *mut u32)
        -> Result<(Option<DeviceBuffer<u32>>, DeviceBuffer<u32>)>
    {
        let pool = self.pool;
        let stream = pool.stream();
        let module = &self.module;
        let source = selected.map_or(std::ptr::null(), |s| pointer(s) as *const u32);
        let first = fields.clone().next().ok_or("range sort needs a key")?;
        let width = |column: &ColumnDescriptor| -> Result<u32> {
            match column.bounds() {
                Bounds::Inclusive { min, max } if min <= max =>
                    Ok(u64::BITS - (max.wrapping_sub(min) as u64).leading_zeros()),
                _ => Err("nonempty range sort lacks a valid enclosure".into()),
            }
        };
        if fields.len() > 1 || width(first)? > 32 {
            let exec = self.thrust.par_in(stream, pool.resource())?;
            let shape = module.prepare_sequence_decode_column(self.range.config(1))?;
            let blocks = self.range.grid(shape.function(), rows)?;
            let decode_prepared =
                module.prepare_sequence_decode_column(self.range.config(blocks))?;
            let mut plain = Vec::with_capacity(fields.len());
            let mut widths = Vec::with_capacity(fields.len());
            for column in fields {
                let bits = width(column)?;
                let lo = temporary::<u32>(pool, rows)?;
                let hi = (bits > 32).then(|| temporary::<u32>(pool, rows)).transpose()?;
                module.sequence_decode_column(stream, &decode_prepared, column.view(),
                    key_base(column.bounds()), source, rows as u32, count, poison, pointer(&lo),
                    hi.as_ref().map_or(std::ptr::null_mut(), pointer))?;
                if let Some(hi) = hi { plain.push(hi); widths.push(bits - 32); }
                plain.push(lo);
                widths.push(bits.min(32));
            }
            let mut permutation = temporary::<u32>(pool, rows)?;
            // RCCL's tuple sorter handles a bounded number of lanes. Preserve
            // wide tuples by stably composing sorted chunks, least significant
            // first (never dropping high lanes to satisfy its arity limit).
            let chunk = rccl_thrust::MAX_LEXICOGRAPHIC_COLUMNS;
            let mut end = plain.len();
            let start = end.saturating_sub(chunk);
            sort_columns_lexicographic(&exec, &plain[start..end].iter().collect::<Vec<_>>(),
                &widths[start..end], &mut permutation, None)?;
            end = start;
            while end != 0 {
                let start = end.saturating_sub(chunk);
                let mut scratch = temporary::<u32>(pool, rows)?;
                for column in &mut plain[start..end] {
                    gather(&exec, &*column, &permutation, &mut scratch)?;
                    std::mem::swap(column, &mut scratch);
                }
                sort_columns_lexicographic(&exec, &plain[start..end].iter().collect::<Vec<_>>(),
                    &widths[start..end], &mut scratch, None)?;
                let mut merged = temporary::<u32>(pool, rows)?;
                gather(&exec, &permutation, &scratch, &mut merged)?;
                release(stream, scratch)?;
                release(stream, std::mem::replace(&mut permutation, merged))?;
                end = start;
            }
            let base_order = match selected {
                Some(selected) => {
                    let mut mapped = temporary::<u32>(pool, rows)?;
                    gather(
                        &exec,
                        selected,
                        &permutation,
                        &mut mapped,
                    )?;
                    release(stream, permutation)?;
                    mapped
                }
                None => permutation,
            };
            for buffer in plain { release(stream, buffer)?; }
            Ok((None, base_order))
        } else {
            if !count.is_null() {
                return Err("a counted publication sorts on the padded multi-lane path".into());
            }
            let mut keys = temporary::<u32>(pool, rows)?;
            let mut order = temporary::<u32>(pool, rows)?;
            let shape = module.prepare_keys_and_rows(self.range.config(1))?;
            let blocks = self.range.grid(shape.function(), rows)?;
            let keys_prepared = module.prepare_keys_and_rows(self.range.config(blocks))?;
            // DECODE V: single-key reconstruction precedes radix sort; P6 sort recorded codes or use plain indexes.
            module.keys_and_rows(
                stream,
                &keys_prepared,
                first.view(),
                key_base(first.bounds()),
                source,
                rows as u32,
                pointer(&keys),
                pointer(&order),
            )?;
            let bits = width(first)?;
            if rows > 1 && bits > 0 {
                let mut alternate_keys = temporary::<u32>(pool, rows)?;
                let mut alternate_order = temporary::<u32>(pool, rows)?;
                let mut pairs = DoubleBuffer::paired(
                    (&mut keys, &mut order),
                    (&mut alternate_keys, &mut alternate_order),
                )
                .ok_or("radix double buffer extents differ")?;
                let launch = self.cub.on(stream)?;
                with_radix_workspace(pool, &launch, rows, false, |workspace| {
                    rccl_cub::device_radix_sort_pairs_buffer(
                        &launch,
                        &mut pairs,
                        0..bits,
                        workspace,
                    )?;
                    Ok(())
                })?;
                let swapped = !pairs.current_is_first();
                drop(pairs);
                if swapped {
                    std::mem::swap(&mut keys, &mut alternate_keys);
                    std::mem::swap(&mut order, &mut alternate_order);
                }
                release(stream, alternate_keys)?;
                release(stream, alternate_order)?;
            }
            Ok((Some(keys), order))
        }
    }

    /// Formal rule GPU-DenseDirectory: publish lower-bound ranks in their final storage.
    fn directory(
        &self,
        sorted: Option<&DeviceBuffer<u32>>,
        entries: usize,
    ) -> Result<Buffer<u32>> {
        match sorted {
            Some(keys) => {
                // Every entry, including the end sentinel, has exactly one writer.
                let values = unsafe { Buffer::uninitialized(self.pool.clone(), entries)? };
                let shape = self.module.prepare_dense_directory(self.range.config(1))?;
                let threads = entries.div_ceil(kernels::DIRECTORY_TILE) * 32;
                let blocks = self.range.grid(shape.function(), threads)?;
                self.module.dense_directory(
                    self.pool.stream(),
                    &self.module.prepare_dense_directory(self.range.config(blocks))?,
                    pointer(keys),
                    keys.len() as u32,
                    entries as u32,
                    values.ptr(),
                )?;
                Ok(values)
            }
            None => Buffer::zeroed(self.pool.clone(), entries),
        }
    }
}

/// Index words any nonempty publication may reserve for a dense directory,
/// independent of its row count (4 MiB). Reserved, not written: the device
/// writes only the exact span. On full cvc5 the largest base directory was
/// 541,846 entries, so every directory the host-measured base kept dense
/// stays dense; a wider span takes the exact sparse form.
const DENSE_DIRECTORY_RESERVE: u64 = 1 << 20;

/// Data words of a publication index: the exact sparse form (two words per
/// row) always fits; a dense directory of `span + 2` entries fits when it is
/// within this reservation, which never exceeds the enclosure's own dense form.
fn publication_capacity(rows: usize, enclosure_span: u64) -> Result<u32> {
    let sparse = (rows as u64).checked_mul(2).ok_or("publication index size overflow")?;
    let dense = enclosure_span.saturating_add(2).min(DENSE_DIRECTORY_RESERVE);
    Ok(u32::try_from(sparse.max(dense))?)
}

fn validate_payload(payload: &[PayloadDescriptor], rows: usize) -> Result<()> {
    for payload in payload {
        let (low, high) = match payload.kind {
            PayloadKind::U32 => (0, u32::MAX as i64),
            PayloadKind::I32 => (i32::MIN as i64, i32::MAX as i64),
            PayloadKind::I64 => (i64::MIN, i64::MAX),
        };
        match payload.column.bounds() {
            Bounds::Empty if rows == 0 => {}
            Bounds::Inclusive { min, max } if min >= low && min <= max && max <= high => {}
            _ => return Err("payload bounds do not fit the declared lane type".into()),
        }
    }
    Ok(())
}

fn finish(
    offsets: Buffer<u32>,
    payload: Vec<RangePayload>,
    domain: usize,
    base: i64,
    len: usize,
    workspace: &mut RangeWorkspace,
) -> Result<RangeProvider> {
    workspace.host_views.clear();
    workspace
        .host_views
        .extend(payload.iter().map(RangePayload::view));
    let views = &workspace.host_views;
    if Arc::strong_count(&workspace.payload_views) != 1 {
        workspace.payload_views = Arc::new(Buffer::from_host_async(offsets.pool().clone(), views)?);
    } else {
        unsafe { workspace.payload_views.write_async(views)? };
    }
    let payload_views = workspace.payload_views.clone();
    let provider = RangeProvider {
        offsets,
        payload,
        payload_views,
        domain: domain as u32,
        base,
        len: len as u32,
    };
    if index_bytes::enabled() {
        let bytes = provider.bytes();
        index_bytes::record("range", bytes, bytes);
    }
    Ok(provider)
}

// Formal rule GPU-RangePayload: source ownership determines the only lawful
// representation; build-time borrows must become immutable snapshots. A
// counted publication (`live` non-null) snapshots only its live prefix; its
// logical `count` is the device word the directory kernel wrote.
#[allow(clippy::too_many_arguments)]
fn range_payloads(
    pool: &Arc<Pool>, module: &kernels::build::LoadedModule, range: Geometry,
    descriptors: &[PayloadDescriptor], order: Option<DeviceBuffer<u32>>,
    rows: usize, count: Arc<Buffer<u64>>, live: *const u32,
) -> Result<Vec<RangePayload>> {
    if descriptors.is_empty() {
        if let Some(order) = order { release(pool.stream(), order)?; }
        return Ok(Vec::new());
    }
    let order = order.map(|rows| std::rc::Rc::new(RangeOrder { rows, _pool: pool.clone() }));
    descriptors.iter().map(|payload| {
        let bounds = if rows == 0 { Bounds::Empty } else { payload.column.bounds() };
        let storage = match &payload.column.owner {
            ColumnOwner::Encoded(column) => PayloadStorage::Resident {
                column: column.clone(), order: order.clone(),
            },
            ColumnOwner::Rows(_) | ColumnOwner::Packed(_) => {
                let positions = order.as_ref().map_or(std::ptr::null(), |order| pointer(&order.rows));
                let values = if live.is_null() {
                    unsafe { EncodedColumn::gather_plain(pool.clone(), payload.column.view(), positions, rows)? }
                } else {
                    let values = unsafe { Buffer::<i64>::uninitialized(pool.clone(), rows)? };
                    let shape = module.prepare_counted_gather(range.config(1))?;
                    let blocks = range.grid(shape.function(), rows)?;
                    module.counted_gather(pool.stream(), &module.prepare_counted_gather(range.config(blocks))?,
                        payload.column.view(), positions, rows as u32, live, values.ptr())?;
                    values
                };
                PayloadStorage::Snapshot(EncodedColumn::from_plain_buffer(values, count.clone(), 0, bounds)?)
            }
        };
        Ok(RangePayload { storage, len: rows, bounds })
    }).collect()
}
/// Reuse released scratch buffers of matching length. Evicting the oldest
/// release bounds the number of idle buffers when row counts change each round.
struct TemporaryCache<T: DeviceCopy> {
    buffers: Vec<DeviceBuffer<T>>,
    pool: Arc<Pool>,
}
const TEMPORARY_BUFFERS: usize = 16;
// One entry per execution pool (the owner and each split lane), so writers
// alternating between lanes neither drop nor rebuild each other's scratch.
thread_local! {
    static TEMP_U32: RefCell<Vec<TemporaryCache<u32>>> = const { RefCell::new(Vec::new()) };
    static TEMP_U64: RefCell<Vec<TemporaryCache<u64>>> = const { RefCell::new(Vec::new()) };
}
/// Most execution pools retained per thread by a per-pool scratch cache.
pub(crate) const POOL_CACHE_ENTRIES: usize = 8;
trait TemporaryElement: DeviceCopy + 'static {
    fn cache() -> &'static std::thread::LocalKey<RefCell<Vec<TemporaryCache<Self>>>>;
}
impl TemporaryElement for u32 {
    fn cache() -> &'static std::thread::LocalKey<RefCell<Vec<TemporaryCache<Self>>>> {
        &TEMP_U32
    }
}
impl TemporaryElement for u64 {
    fn cache() -> &'static std::thread::LocalKey<RefCell<Vec<TemporaryCache<Self>>>> {
        &TEMP_U64
    }
}
fn temporary<T: TemporaryElement>(pool: &Arc<Pool>, len: usize) -> Result<DeviceBuffer<T>> {
    T::cache().with(|cache| {
        let mut cache = cache.borrow_mut();
        let index = match cache.iter().position(|cache| Arc::ptr_eq(&cache.pool, pool)) {
            Some(index) => index,
            None => {
                if cache.len() >= POOL_CACHE_ENTRIES {
                    cache.remove(0);
                }
                cache.push(TemporaryCache {
                    pool: pool.clone(),
                    buffers: Vec::new(),
                });
                pool.context().bind_to_thread()?;
                cache.len() - 1
            }
        };
        let buffers = &mut cache[index].buffers;
        if let Some(index) = buffers.iter().position(|buffer| buffer.len() == len) {
            return Ok(buffers.remove(index));
        }
        // SAFETY: all private callers retain this pool until returned scratch
        // drops or is returned to this cache. Published SelectedRows retains it.
        let retained: &'static Pool = unsafe { &*Arc::as_ptr(pool) };
        Ok(DeviceBuffer::zeroed_in(retained.resource(), retained.stream(), len)?)
    })
}
fn pointer<T: DeviceCopy>(buffer: &DeviceBuffer<T>) -> *mut T {
    buffer.cu_deviceptr() as *mut T
}
fn release<T: TemporaryElement>(stream: &CudaStream, buffer: DeviceBuffer<T>) -> Result<()> {
    T::cache().with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(cache) = cache.iter_mut().find(|cache| {
            cache.pool.stream().cu_stream() == stream.cu_stream()
                && Arc::ptr_eq(cache.pool.context(), stream.context())
        }) {
            cache.buffers.push(buffer);
            if cache.buffers.len() > TEMPORARY_BUFFERS {
                // Stream-ordered free of the least recently released buffer in this pool.
                drop(cache.buffers.remove(0));
            }
            return Ok(());
        }
        drop(buffer);
        Ok(())
    })
}

#[cfg(test)]
mod temporary_cache_tests {
    use super::*;

    #[test]
    fn changing_lengths_do_not_retain_every_round() -> Result<()> {
        let pool = Pool::new(0, 1 << 20, 8 << 20)?;
        let scope = QueryScope::new();
        let end = TEMPORARY_BUFFERS * 3;
        for len in 1..=end {
            let buffer = temporary::<u32>(&pool, len)?;
            release(pool.stream(), buffer)?;
        }
        // Check actual live allocator bytes, not reserved chunks or cache metadata.
        let retained: usize = (end + 1 - TEMPORARY_BUFFERS..=end).sum();
        assert_eq!(pool.memory_stats().current_bytes, retained * size_of::<u32>());
        drop(scope);
        assert_eq!(pool.memory_stats().current_bytes, 0);
        Ok(())
    }
}
