//! Cold-path set publication. Each bounded lease is admitted into a private
//! full-key set. The real head stays frozen until every range has succeeded.
use super::{DeviceRadixRun, RadixRunParams};
use crate::{CandidateArena, CandidateLease, Packing, Result, Word};
use std::ops::Range;

pub type Emit<'a> = dyn FnMut(Range<u32>, &CandidateLease) -> Result<(u32, bool)> + 'a;
pub type Collector = unsafe fn(&mut CandidateArena, &Packing, u32, &mut Emit<'_>) -> Result<(CandidateLease, usize)>;

// A failed probe with more than 8 GiB of keys is not a useful lease hint:
// even representing that bag doesn't leave much room for sort and committed
// keys. Only this cold path subdivides the work (256 MiB per lease).
pub(crate) const RAW_LIMIT: usize = 8usize << 30;
const LEASE_BYTES: usize = 256 << 20;

// Failures and over-capacity counts invalidate the entire attempted range.
// Never advance on a failed attempt and never accumulate its partial prefix.
fn visit(roots: u32, capacity: u32, mut attempt: impl FnMut(Range<u32>) -> Result<(u32, bool)>) -> Result<u64> {
    let mut lo = 0u32;
    let mut span = roots;
    let mut total = 0u64;
    while lo < roots {
        let len = span.min(roots - lo);
        let (rows, failed) = attempt(lo..lo + len)?;
        if failed || rows > capacity {
            if len == 1 { return Err("one root exceeds the bounded set lease or its checked expansion count".into()); }
            span = if failed { len / 2 } else {
                ((len as u64 * capacity as u64 / rows as u64).max(1) as u32).min(len - 1)
            };
            continue;
        }
        total = total.checked_add(rows as u64).ok_or("set witness count exceeds u64")?;
        lo += len;
        // Reserve headroom for a nonuniform next interval. A miss merely
        // retries a smaller interval against the same snapshot.
        span = (len as u64 * capacity as u64 / (rows.max(1) as u64 * 2))
            .clamp(1, len.saturating_mul(2) as u64) as u32;
    }
    Ok(total)
}

/// # Safety
/// `emit` must use only this stream and initialize the first `count` complete
/// packed rows when its attempt fits and has no failure. Inputs must remain
/// immutable for all replays. Only a set consumer may use this result.
pub(crate) unsafe fn collect<W: Word>(arena: &mut CandidateArena, packing: &Packing, roots: u32, emit: &mut Emit<'_>) -> Result<(CandidateLease, usize)> {
    collect_with_limit::<W>(arena, packing, roots, (LEASE_BYTES / size_of::<W>()) as u32, emit)
}

fn collect_with_limit<W: Word>(arena: &mut CandidateArena, packing: &Packing, roots: u32, capacity: u32, emit: &mut Emit<'_>) -> Result<(CandidateLease, usize)> {
    if W::BITS != packing.word_bits() { return Err("chunked set word width disagrees with its writer".into()); }
    let pool = arena.pool().clone();
    let mut set = DeviceRadixRun::<W, u32, ()>::new_set(pool.clone(), RadixRunParams {
        ratio: 4, radix_bits: 0, merge_tile_rows: 1024, block_threads: 256,
    }, packing.bits())?;
    let mut chunks = 0;
    let witnesses = visit(roots, capacity, |range| {
        let lease = arena.reserve(packing.clone(), capacity as usize)?;
        let (rows, failed) = emit(range, &lease)?;
        if !failed && rows <= capacity {
            // All successful launches initialized exactly this prefix on the
            // arena stream. The caller retains input owners through completion.
            let batch = unsafe { lease.finish(rows as usize, Vec::new())? };
            let fresh = unsafe { set.fresh_batches(packing, std::slice::from_ref(&batch), None)? };
            unsafe { set.append_sorted(fresh)? };
            chunks += 1;
        }
        Ok((rows, failed))
    })?;
    let rows = set.len();
    let output = arena.reserve(packing.clone(), rows)?;
    let mut offset = 0;
    for run in &set.runs {
        let bytes = run.key_count * size_of::<W>();
        if bytes != 0 {
            // The temporary full-key set uses native immutable segments (no
            // packed layout was requested); these disjoint runs form its union.
            unsafe { cuda_core::simt::memory::memcpy_dtod_async(output.buffer().cu_deviceptr() + offset as u64,
                run.keys.cu_deviceptr(), bytes, pool.stream().cu_stream())?; }
        }
        offset += bytes;
    }
    if offset / size_of::<W>() != rows { return Err("chunked set did not materialize its entire union".into()); }
    if crate::trace_kernels() || crate::trace_memory() {
        eprintln!("gpu_sequence_chunks\troots={roots}\tchunks={chunks}\twitnesses={witnesses}\tunique={rows}");
    }
    Ok((output, rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservations_cross_u32_without_advancing_over_a_failed_range() -> Result<()> {
        let mut next = 0;
        let mut first = true;
        let n = visit(9, 1 << 30, |range| {
            assert_eq!(range.start, next);
            if first { first = false; return Ok((0, true)); } // wrapped low word
            let count = (range.len() as u64) << 29;
            if count <= 1 << 30 { next = range.end; }
            Ok((count as u32, count > u32::MAX as u64))
        })?;
        assert_eq!((next, n), (9, 9u64 << 29));
        assert!(visit(1, 2, |_| Ok((0, true))).is_err());
        Ok(())
    }

    #[test]
    fn bounded_leases_form_the_exact_union_before_publication() -> Result<()> {
        let mut arena = CandidateArena::new(crate::thread_pool()?);
        let packing = Packing::new(&[64, 64])?;
        let (lease, rows) = collect_with_limit::<u128>(&mut arena, &packing, 15, 4, &mut |roots, lease| {
            let count = roots.len();
            let mut data = Vec::new();
            for r in roots.take(4) {
                // Never compare just a fingerprint: both lanes participate.
                data.extend([u64::MAX, (r % 5) as u64]);
            }
            unsafe { lease.buffer().write_async(&data)?; }
            Ok((count as u32, false))
        })?;
        assert_eq!(rows, 5);
        let batch = unsafe { lease.finish(rows, Vec::new())? };
        let mut actual: Vec<_> = batch.buffer().to_host()?.chunks_exact(2).map(|k| [k[0], k[1]]).collect();
        actual.sort();
        assert_eq!(actual, (0..5).map(|i| [u64::MAX, i]).collect::<Vec<_>>());
        Ok(())
    }
}
