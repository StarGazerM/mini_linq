//! GPU-FilterView: the device realization of a filtered
//! DL-Specialize view `R_P = { proj(t) | t ∈ R, t matches P }` (DL-FilterView).
//!
//! A view with a repeated variable cannot be a fixed-prefix subtree of a base
//! layout (GPU-FixedPrefix fixes constants only), so its layouts are
//! maintained from R's fresh admitted rows inside R's publication
//! transaction. One fused kernel flags each row whose constant fields equal
//! their encoded constants and whose repeat fields equal their first
//! occurrences, and projects it to R_P's complete key in R_P relation order;
//! stable flagged selection compacts the projections. All work is ordered on
//! the sorter's pool stream; the selection's count is the only readback, and
//! an empty fresh batch launches nothing. When the projection of sorted
//! matching rows is not itself sorted, the distinct projections are sorted.
//!
//! Comparisons are on packed field ordinals, so signed fields and codec
//! columns need no decoding: a constant is supplied as the ordinal its column
//! stores ([`field_ordinal`]).
use crate::{DeviceRadixRun, OffsetWord, Packing, Result, SortedBatch, Word};
use cuda_core::LaunchConfig1D;
use gpu_device_columns::{Buffer, Pool};
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// The packed field ordinal of a logical value in its declared scalar
/// domain, exactly as [`crate::ScalarTuple::pack_row`] stores it.
pub fn field_ordinal<S: crate::Scalar>(value: &S::Logical) -> u64 {
    let bits = S::COLUMN.bits();
    (S::encode(value) as u64).wrapping_sub(S::MIN as u64) & (u64::MAX >> (64 - bits))
}

/// Kernel test kinds, the first word of each four-word test descriptor.
const CONSTANT: u64 = 0;
const REPEAT: u64 = 1;

/// A view pattern over a source packing, with R_P's projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewFilter {
    /// `[kind, shift, bits, operand]`: the operand is a constant ordinal or
    /// the shift of the repeat's first field.
    tests: Vec<[u64; 4]>,
    /// `[source shift, bits, destination shift]` per R_P column, in R_P order.
    projection: Vec<[u32; 3]>,
    /// R_P's packed width.
    bits: u32,
    /// Whether the projection of sorted matching source rows is already sorted.
    monotone: bool,
}

impl ViewFilter {
    /// `source` is the packing of the batch the filter reads, in its field
    /// order. `constants` are `(field, ordinal)`, `repeats` `(field, first
    /// field)`, and `projection` the source fields of R_P's columns in R_P
    /// order; every source field has exactly one of these roles.
    pub fn new(
        source: &Packing,
        constants: &[(usize, u64)],
        repeats: &[(usize, usize)],
        projection: &[usize],
    ) -> Result<Self> {
        let fields: Vec<_> = source.packed_fields().collect();
        let field = |index: usize| -> Result<crate::PackedField> {
            fields.get(index).copied().ok_or_else(|| "view filter field outside its source packing".into())
        };
        let mut roles = vec![false; fields.len()];
        for index in constants.iter().map(|&(index, _)| index)
            .chain(repeats.iter().map(|&(index, _)| index))
            .chain(projection.iter().copied())
        {
            let role = roles.get_mut(index).ok_or("view filter field outside its source packing")?;
            if std::mem::replace(role, true) {
                return Err("view filter field has two roles".into());
            }
        }
        if roles.contains(&false) {
            return Err("view filter leaves a source field without a role".into());
        }
        let mut tests = Vec::with_capacity(constants.len() + repeats.len());
        for &(index, value) in constants {
            let f = field(index)?;
            if f.bits < 64 && value >> f.bits != 0 {
                return Err("view filter constant exceeds its field".into());
            }
            tests.push([CONSTANT, f.shift as u64, f.bits as u64, value]);
        }
        for &(index, first) in repeats {
            let (f, g) = (field(index)?, field(first)?);
            if f.bits != g.bits || f.signed != g.signed || !projection.contains(&first) {
                return Err("view filter repeat must equal a projected field of the same domain".into());
            }
            tests.push([REPEAT, f.shift as u64, f.bits as u64, g.shift as u64]);
        }
        let bits = projection.iter().map(|&index| fields[index].bits).sum::<u32>();
        let mut destination = bits;
        let triples = projection.iter().map(|&index| {
            let f = fields[index];
            destination -= f.bits;
            [f.shift, f.bits, destination]
        }).collect();
        // Matching rows sort by their source fields in order. Constants are
        // equal and a repeat equals its first, so that order is lexicographic
        // by the first occurrence of each projected field.
        let mut order = Vec::with_capacity(projection.len());
        for index in 0..fields.len() {
            if constants.iter().any(|&(constant, _)| constant == index) {
                continue;
            }
            let index = repeats.iter().find(|&&(repeat, _)| repeat == index).map_or(index, |&(_, first)| first);
            if !order.contains(&index) {
                order.push(index);
            }
        }
        Ok(Self { tests, projection: triples, bits, monotone: order == projection })
    }

    /// R_P's packed width.
    pub fn bits(&self) -> u32 {
        self.bits
    }

    /// Whether matching projections keep the source order (no sort).
    pub fn monotone(&self) -> bool {
        self.monotone
    }

    fn matches<W: Word>(&self, row: &W) -> bool {
        self.tests.iter().all(|&[kind, shift, bits, operand]| {
            let value = row.extract(shift as u32, bits as u32);
            value == if kind == CONSTANT { operand } else { row.extract(operand as u32, bits as u32) }
        })
    }

    fn project<W: Word, V: Word>(&self, row: &W) -> V {
        let mut packed = V::zero();
        for &[source, bits, destination] in &self.projection {
            packed.insert(destination, bits, row.extract(source, bits));
        }
        packed
    }

    /// The host model: R_P's sorted complete keys from source rows.
    pub fn apply_host<W: Word, V: Word>(&self, rows: &[W]) -> Result<Vec<V>> {
        if self.bits > V::BITS {
            return Err("view filter projection exceeds its word".into());
        }
        let mut projected: Vec<V> = rows.iter().filter(|row| self.matches(*row)).map(|row| self.project(row)).collect();
        projected.sort_by(|left, right| left.compare(right));
        Ok(projected)
    }

    /// Formal rule GPU-FilterView: R_P's fresh batch from R's fresh `batch`, sorted in R_P relation order.
    /// `sorter` is any full-key set state of R_P's word and active width; its
    /// stream orders the work and it is not modified.
    /// # Safety
    /// `batch` holds pairwise distinct rows packed with this filter's source
    /// packing, ready on the sorter's stream. Its rows match pairwise
    /// distinct projections (DL-Specialize projections are injective).
    pub unsafe fn filter_project<W: Word, V: Word, O: OffsetWord>(
        &self,
        sorter: &DeviceRadixRun<V, O, ()>,
        batch: &SortedBatch<W>,
    ) -> Result<SortedBatch<V>> {
        const THREADS: u32 = 256;
        let pool = sorter.pool();
        if self.bits > V::BITS || self.bits > sorter.active_bits() {
            return Err("view filter projection exceeds its word".into());
        }
        if !pool.shares_memory(batch.buffer().pool()) {
            return Err("view filter batch memory differs".into());
        }
        let rows = batch.len();
        if rows == 0 {
            // SAFETY: an empty prefix is trivially sorted and unique.
            return unsafe { SortedBatch::from_sorted(Buffer::uninitialized(pool.clone(), 0)?, 0) };
        }
        crate::stats::trace_step(pool, "view-filter", rows, std::mem::size_of::<W>());
        let tests = Buffer::from_host_async(pool.clone(), self.tests.as_flattened())?;
        let projection = Buffer::from_host_async(pool.clone(), self.projection.as_flattened())?;
        // SAFETY: the kernel writes every projection and flag below `rows`.
        let projected = unsafe { Buffer::<V>::uninitialized(pool.clone(), rows)? };
        let flags = unsafe { Buffer::<u32>::uninitialized(pool.clone(), rows)? };
        let module = module(pool)?;
        let initial = module.prepare_filter_project::<W, V>(LaunchConfig1D::new(1, THREADS, 0))?;
        let grid = cq_gpu_runtime::launch_grid_for_kernel(
            initial.function(), rows.div_ceil(THREADS as usize), THREADS, 0,
        )?;
        module.filter_project::<W, V>(
            pool.stream(),
            &module.prepare_filter_project::<W, V>(LaunchConfig1D::new(grid, THREADS, 0))?,
            batch.buffer().ptr().cast(),
            projected.ptr().cast(),
            flags.ptr(),
            rows as u64,
            tests.ptr(),
            self.tests.len() as u32,
            projection.ptr(),
            self.projection.len() as u32,
        )?;
        // SAFETY: the selection initializes the counted prefix.
        let output = unsafe { Buffer::<V>::uninitialized(pool.clone(), rows)? };
        let count = crate::runs::select_flagged_into(pool, &projected, &flags, rows, &output)?;
        drop(projected);
        if self.monotone {
            // SAFETY: stable selection keeps the source order, which the
            // projection preserves; injective projections stay distinct.
            unsafe { SortedBatch::from_sorted(output, count) }
        } else {
            // SAFETY: injective projections of distinct rows are distinct,
            // packed with zero bits above R_P's width.
            unsafe { sorter.sort_known_unique(&output, count) }
        }
    }
}

thread_local! {
    static CACHED_MODULE: RefCell<Option<(Arc<cuda_core::CudaContext>, Rc<view_filter_kernels::LoadedModule>)>> =
        const { RefCell::new(None) };
}

fn module(pool: &Pool) -> Result<Rc<view_filter_kernels::LoadedModule>> {
    CACHED_MODULE.with(|cache| {
        if let Some((context, module)) = cache.borrow().as_ref() {
            if Arc::ptr_eq(context, pool.context()) {
                return Ok(module.clone());
            }
        }
        let module = Rc::new(unsafe { view_filter_kernels::load(pool.context())? });
        *cache.borrow_mut() = Some((pool.context().clone(), module.clone()));
        Ok(module)
    })
}

#[cuda_host::cuda_module]
mod view_filter_kernels {
    use cuda_device::{kernel, launch_bounds, launch_contract, thread};

    /// GPU-FilterView: flag and project each source row in one pass.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn filter_project<W: crate::Word, V: crate::Word>(
        input: *const W,
        output: *mut V,
        flags: *mut u32,
        rows: u64,
        tests: *const u64,
        test_count: u32,
        projection: *const u32,
        columns: u32,
    ) {
        let mut row = thread::index_1d().get() as u64;
        let stride = thread::gridDim_x() as u64 * 256;
        while row < rows {
            let source = unsafe { *input.add(row as usize) };
            let mut keep = 1_u32;
            let mut test = 0;
            while test < test_count as usize {
                let kind = unsafe { *tests.add(test * 4) };
                let shift = unsafe { *tests.add(test * 4 + 1) } as u32;
                let bits = unsafe { *tests.add(test * 4 + 2) } as u32;
                let operand = unsafe { *tests.add(test * 4 + 3) };
                let expected = if kind == 0 { operand } else { source.extract(operand as u32, bits) };
                if source.extract(shift, bits) != expected {
                    keep = 0;
                }
                test += 1;
            }
            let mut packed = V::zero();
            let mut column = 0;
            while column < columns as usize {
                let source_shift = unsafe { *projection.add(column * 3) };
                let width = unsafe { *projection.add(column * 3 + 1) };
                let destination_shift = unsafe { *projection.add(column * 3 + 2) };
                packed.insert(destination_shift, width, source.extract(source_shift, width));
                column += 1;
            }
            unsafe {
                *output.add(row as usize) = packed;
                *flags.add(row as usize) = keep;
            }
            row += stride;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Column;

    /// The logical semantics: decode, test the pattern, project, re-pack.
    fn logical(source: &Packing, target: &Packing, rows: &[u128], constants: &[(usize, i128)],
        repeats: &[(usize, usize)], projection: &[usize]) -> Vec<u128> {
        let mut out: Vec<u128> = rows.iter().filter_map(|&row| {
            let tuple = source.unpack::<u128>(row).unwrap();
            let matches = constants.iter().all(|&(field, value)| tuple[field] == value)
                && repeats.iter().all(|&(field, first)| tuple[field] == tuple[first]);
            matches.then(|| target.pack::<u128>(&projection.iter().map(|&field| tuple[field]).collect::<Vec<_>>()).unwrap())
        }).collect();
        out.sort();
        out
    }

    fn random(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    #[test]
    fn host_model_flags_and_projects_packed_words() {
        // R(a: i16, b: u32 codec, c: i16, d: u8, e: i16): view R(x, consts.k, y, 7u8, x)
        // — a codec constant, an unsigned literal, and a signed repeat.
        let columns = [Column::I16, Column::U32, Column::I16, Column::U8, Column::I16];
        let source = Packing::with_columns(&columns).unwrap();
        let target = Packing::with_columns(&[Column::I16, Column::I16]).unwrap();
        let code = 0x8000_0001_u32;
        let constants = [(1, field_ordinal::<u32>(&code)), (3, field_ordinal::<u8>(&7))];
        let filter = ViewFilter::new(&source, &constants, &[(4, 0)], &[0, 2]).unwrap();
        // Sorted by (a, b, c, d, e): matching rows have e == a, so projections
        // (a, c) keep the source order.
        assert!(filter.monotone());
        let mut state = 0x2545_f491_4f6c_dd1d;
        let mut rows = Vec::new();
        for _ in 0..4096 {
            let small = |state: &mut u64| (random(state) % 5) as i128 - 2;
            let a = small(&mut state);
            let tuple = [
                a,
                if random(&mut state) % 2 == 0 { code as i128 } else { (random(&mut state) % 3) as i128 },
                small(&mut state),
                if random(&mut state) % 2 == 0 { 7 } else { (random(&mut state) % 9) as i128 },
                if random(&mut state) % 2 == 0 { a } else { small(&mut state) },
            ];
            rows.push(source.pack::<u128>(&tuple).unwrap());
        }
        rows.sort();
        rows.dedup();
        let expected = logical(&source, &target, &rows,
            &[(1, code as i128), (3, 7)], &[(4, 0)], &[0, 2]);
        assert!(!expected.is_empty() && expected.len() < rows.len());
        assert_eq!(filter.apply_host::<u128, u128>(&rows).unwrap(), expected);
        // Without the sort the stable selection is already sorted.
        let unsorted: Vec<u128> = rows.iter().filter(|row| filter.matches(*row)).map(|row| filter.project(row)).collect();
        assert_eq!(unsorted, expected);
        // Signed ordinals are sign-flipped: -2i16 is 0x7ffe, not its two's complement.
        assert_eq!(field_ordinal::<i16>(&-2), 0x7ffe);
        assert_eq!(field_ordinal::<crate::Symbol<u32, Identity>>(&5), 5);
    }

    #[test]
    fn non_monotone_projections_are_sorted() {
        // R(y, x, y) projected to R_P(x, y): matching rows sorted by
        // (y, x) are not sorted by (x, y). Projected to (y, x) they are.
        let source = Packing::with_columns(&[Column::U8, Column::U8, Column::U8]).unwrap();
        let target = Packing::with_columns(&[Column::U8, Column::U8]).unwrap();
        let filter = ViewFilter::new(&source, &[], &[(2, 0)], &[1, 0]).unwrap();
        assert!(!filter.monotone());
        let rows: Vec<u64> = (0..64_u64).map(|row| source.pack::<u64>(&[(row % 4) as i128, (row / 16) as i128, (row % 4) as i128]).unwrap()).collect();
        let mut rows = rows;
        rows.sort();
        rows.dedup();
        let expected: Vec<u64> = logical(&source, &target, &rows.iter().map(|&r| r as u128).collect::<Vec<_>>(), &[], &[(2, 0)], &[1, 0])
            .into_iter().map(|row| row as u64).collect();
        assert_eq!(filter.apply_host::<u64, u64>(&rows).unwrap(), expected);
        assert!(ViewFilter::new(&source, &[], &[(2, 0)], &[0, 1]).unwrap().monotone());
    }

    #[test]
    fn malformed_patterns_are_rejected() {
        let source = Packing::with_columns(&[Column::U8, Column::I8, Column::U8]).unwrap();
        // A field without a role, a field with two, a mismatched repeat domain,
        // a constant wider than its field, a repeat of an unprojected field.
        assert!(ViewFilter::new(&source, &[], &[], &[0, 1]).is_err());
        assert!(ViewFilter::new(&source, &[(0, 1)], &[], &[0, 1, 2]).is_err());
        assert!(ViewFilter::new(&source, &[], &[(1, 0)], &[0, 2]).is_err());
        assert!(ViewFilter::new(&source, &[(0, 256)], &[], &[1, 2]).is_err());
        assert!(ViewFilter::new(&source, &[(0, 1)], &[(2, 0)], &[1]).is_err());
    }

    struct Identity;
    impl crate::SymbolCodec<u32> for Identity {
        fn code(value: &u32) -> u32 { *value }
        fn decode(code: u32) -> u32 { code }
    }
}
