//! A sealed edge relation gives a host-known edge *extent*, not a node count.
//! Sort its two endpoint records per edge by (code, direction). Each group is
//! now one CSR row: successors first, predecessors second. The sorted position
//! of a predecessor within its half-row is also its final CSR scatter slot;
//! neither CSR construction needs atomics or a host count.
use super::{launch_rows, PreparedGraph, MAX_MATRIX_BYTES};
use crate::{interval::exclusive_scan, runs::Native, Buffer, Pool, RadixLayout, Result, Word};
use cuda_core::LaunchConfig1D;
use std::{cell::RefCell, rc::Rc, sync::Arc};

struct Programs {
    graph: graph_kernels::LoadedModule,
    sort: rccl_cub::cuda::Program<'static>,
    // The borrowed context handle itself has a stable address. Drop it last.
    context: Box<Arc<cuda_core::CudaContext>>,
}

thread_local! {
    static PROGRAMS: RefCell<Option<Rc<Programs>>> = const { RefCell::new(None) };
}

fn programs(pool: &Pool) -> Result<Rc<Programs>> {
    PROGRAMS.with(|cache| {
        if let Some(p) = cache.borrow().as_ref() {
            if Arc::ptr_eq(&p.context, pool.context()) {
                return Ok(p.clone());
            }
        }
        let context = Box::new(pool.context().clone());
        let graph = unsafe { graph_kernels::load(&context)? };
        // SAFETY: the box retains this handle until after `sort` drops. No
        // reference to `sort` is returned independently of its Programs owner.
        let retained = unsafe { &*std::ptr::from_ref(context.as_ref()) };
        let sort = rccl_cub::cuda::Program::load(retained)?;
        let p = Rc::new(Programs { graph, sort, context });
        *cache.borrow_mut() = Some(p.clone());
        Ok(p)
    })
}

pub(super) fn preload(pool: &Pool) -> Result<()> {
    programs(pool).map(drop)
}

fn capacity(edges: usize, bits: u32) -> Option<(usize, usize)> {
    let endpoints = edges.checked_mul(2)?;
    // RCCL uses signed item extents; bit 31 of a slot/rank tags incoming arcs.
    if endpoints > i32::MAX as usize { return None; }
    let nodes = (endpoints as u64).min(1u64 << bits) as usize;
    // Peak row-sized storage is <=24 bytes/endpoint + 28 bytes/node, including
    // the alternate sort buffer, scans, DFS stack and final graph. Leave room
    // for per-tile sort/scan controls as well as their small fixed overhead.
    let bytes = endpoints.checked_mul(32)?.checked_add(nodes.checked_mul(32)?)?;
    (bytes <= MAX_MATRIX_BYTES - (1 << 20)).then_some((endpoints, nodes))
}

/// Prepare once on the publication stream, before entering a consuming SCC.
/// All kernels are submitted here, including the last reader of each local
/// scratch buffer. Their owners deallocate on that same stream. The returned
/// graph pins its immutable source generation and owns every consumer pointer.
/// `nodes` is an allocation bound; only `live_nodes` dictionary entries exist.
pub fn prepare_derived<K: 'static, W: Word + 'static>(
    pool: &Arc<Pool>, rows: &RadixLayout<K, (), W, u64, ()>, from: usize, to: usize,
) -> Result<Option<PreparedGraph>> {
    let _range = cq_gpu_runtime::nvtx::range(c"sweep/prepare-derived");
    let field = |col| rows.packing().packed_fields().nth(col);
    let (Some(a), Some(b)) = (field(from), field(to)) else { return Ok(None) };
    if a.signed != 0 || b.signed != 0 || a.bits > 32 || b.bits > 32 { return Ok(None); }
    let bits = a.bits.max(b.bits);
    let edges = rows.len(); // existing immutable publication metadata, no D2H
    let Some((endpoints, nodes)) = capacity(edges, bits) else { return Ok(None) };
    // Shared storage alone does not order two execution lanes.
    if rows.pool().stream().cu_stream() != pool.stream().cu_stream() { return Ok(None); }
    let view = rows.view_on(pool)?;
    if edges == 0 {
        return Ok(Some(PreparedGraph {
            nodes, edges, live_nodes: None, _source: Some(rows.owner()),
            codes: Buffer::zeroed(pool.clone(), 0)?, order: Buffer::zeroed(pool.clone(), 0)?,
            offsets: Buffer::zeroed(pool.clone(), 1)?, predecessors: Buffer::zeroed(pool.clone(), 0)?,
        }));
    }

    let (edges32, records) = (edges as u32, endpoints as u32);
    let programs = programs(pool)?;
    let m = &programs.graph;
    let stream = pool.stream();
    let all = || launch_rows(endpoints);
    // Each half of `first` is initialized by gather. RCCL writes the portions
    // of the alternate it consumes; the selected output owns the sorted data.
    let mut first = unsafe { Native::<u64>::uninit(pool, endpoints)? };
    m.gather::<W>(stream, &m.prepare_gather::<W>(launch_rows(edges))?, view, from as u32, to as u32,
        edges32, first.get().cu_deviceptr() as *mut u64)?;
    let sorted = {
        let mut alt = unsafe { Native::<u64>::uninit(pool, endpoints)? };
        let launch = programs.sort.on(stream)?;
        let mut scratch = rccl_cub::device_radix_sort_keys_buffer_workspace_in::<u64, _>(
            pool.resource(), &launch, endpoints,
        )?;
        let mut buffers = rccl_cub::DoubleBuffer::new(first.get_mut(), alt.get_mut())
            .ok_or("unequal graph radix buffers")?;
        rccl_cub::device_radix_sort_keys_buffer(&launch, &mut buffers, 31..32 + bits, &mut scratch)?;
        if buffers.current_is_first() { first } else { alt }
    };
    let arcs = sorted.get().cu_deviceptr() as *mut u64;
    // SAFETY: every flag and rank is written; dictionary/row descriptors/order
    // have a possibly unwritten tail, never read beyond the device live count.
    let flags = unsafe { Buffer::<u32>::uninitialized(pool.clone(), endpoints)? };
    m.heads(stream, &m.prepare_heads(all())?, arcs, records, flags.ptr())?;
    let (prefix, live) = exclusive_scan(pool, &flags, endpoints)?;
    let codes = unsafe { Buffer::<u32>::uninitialized(pool.clone(), nodes)? };
    let order = unsafe { Buffer::<u32>::uninitialized(pool.clone(), nodes)? };
    let starts = unsafe { Buffer::<u32>::uninitialized(pool.clone(), nodes + 1)? };
    let split = unsafe { Buffer::<u32>::uninitialized(pool.clone(), nodes)? };
    let ranks = unsafe { Buffer::<u32>::uninitialized(pool.clone(), endpoints)? };
    m.dictionary(stream, &m.prepare_dictionary(all())?, arcs, records, flags.ptr(), prefix.ptr(),
        codes.ptr(), order.ptr(), starts.ptr(), split.ptr(), ranks.ptr())?;
    drop((flags, prefix));
    m.link(stream, &m.prepare_link(all())?, arcs, records, ranks.ptr())?;
    drop(ranks);

    // DFS writes a rank on finish and permutes the incoming degrees into RPO
    // at the same time. Scan padding is zero, not a fabricated graph vertex.
    let stack = unsafe { Buffer::<[u32; 2]>::uninitialized(pool.clone(), nodes)? };
    let degrees = Buffer::<u32>::zeroed(pool.clone(), nodes)?;
    m.dfs(stream, &m.prepare_dfs(LaunchConfig1D::new(1, 1, 0))?, live.ptr(), starts.ptr(),
        split.ptr(), arcs, stack.ptr(), order.ptr(), degrees.ptr())?;
    drop((stack, starts));
    let (wide_offsets, total) = exclusive_scan(pool, &degrees, nodes)?;
    drop((degrees, total));
    let offsets = unsafe { Buffer::<u32>::uninitialized(pool.clone(), nodes + 1)? };
    let predecessors = unsafe { Buffer::<u32>::uninitialized(pool.clone(), edges)? };
    m.publish_offsets(stream, &m.prepare_publish_offsets(launch_rows(nodes + 1))?, live.ptr(),
        edges32, wide_offsets.ptr(), offsets.ptr())?;
    drop(wide_offsets);
    m.predecessors(stream, &m.prepare_predecessors(all())?, arcs, records, split.ptr(), order.ptr(),
        offsets.ptr(), predecessors.ptr())?;
    Ok(Some(PreparedGraph { nodes, live_nodes: Some(live), edges, codes, order, offsets, predecessors,
        _source: Some(rows.owner()) }))
}

#[cuda_host::cuda_module]
mod graph_kernels {
    use crate::{radix_run::{device::{decode_key, locate_key, offset, run}, RadixLayoutView}, Word};
    use cuda_device::{kernel, launch_bounds, launch_contract, thread};

    // Input record: code | incoming:1, original edge:31. After link:
    // owner rank | incoming:1, neighbor rank:31. No code is a sentinel.
    const INCOMING: u32 = 1 << 31;

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn gather<W: Word + Copy>(v: RadixLayoutView<W, u64>, from: u32, to: u32, edges: u32, out: *mut u64) {
        let mut edge = thread::index_1d().get() as u32;
        while edge < edges {
            unsafe {
                // `items` counts occurrences. For a full-key set it equals
                // keys_len in every run. A grouped unit-valued layout is also
                // valid: resolve its materialized group offsets, not a key
                // position beyond its distinct-key array.
                let mut r = 0;
                let mut row = edge as u64;
                let mut desc = run(v.keys, r);
                while row >= desc.items {
                    row -= desc.items;
                    r += 1;
                    desc = run(v.keys, r);
                }
                if desc.keys_len != desc.items {
                    let (mut lo, mut hi) = (0, desc.keys_len);
                    while lo < hi {
                        let mid = lo + (hi - lo) / 2;
                        if offset(desc, mid + 1) <= row { lo = mid + 1; } else { hi = mid; }
                    }
                    row = lo;
                }
                let mut one = v.keys;
                one.runs = one.runs.add(r as usize);
                one.run_count = 1;
                let (_, slot) = locate_key(one, row);
                let a = decode_key(v, r, slot, from) as u64;
                let b = decode_key(v, r, slot, to) as u64;
                *out.add(edge as usize) = a << 32 | edge as u64;
                *out.add((edges + edge) as usize) = b << 32 | (INCOMING | edge) as u64;
            }
            edge += thread::gridDim_x() * 256;
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn heads(arcs: *const u64, n: u32, flags: *mut u32) {
        let mut i = thread::index_1d().get() as u32;
        while i < n {
            unsafe { *flags.add(i as usize) = (i == 0 || *arcs.add(i as usize) >> 32 != *arcs.add(i as usize - 1) >> 32) as u32; }
            i += thread::gridDim_x() * 256;
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn dictionary(arcs: *const u64, n: u32, flags: *const u32, prefix: *const u64,
        codes: *mut u32, order: *mut u32, starts: *mut u32, split: *mut u32, ranks: *mut u32) {
        let mut i = thread::index_1d().get() as u32;
        while i < n {
            unsafe {
                let record = *arcs.add(i as usize);
                let head = *flags.add(i as usize);
                let rank = (*prefix.add(i as usize) as u32 + head - 1) as usize;
                let tag = record as u32;
                let incoming = tag & INCOMING != 0;
                let edge = tag & !INCOMING;
                *ranks.add((edge + if incoming { n / 2 } else { 0 }) as usize) = rank as u32;
                if head != 0 {
                    *codes.add(rank) = (record >> 32) as u32;
                    *order.add(rank) = u32::MAX; // unseen
                    *starts.add(rank) = i;
                    if incoming { *split.add(rank) = i; } // no outgoing edges
                }
                // Last outgoing record: the next code or role differs, or EOF.
                if !incoming && (i + 1 == n || *arcs.add(i as usize + 1) >> 31 != record >> 31) {
                    *split.add(rank) = i + 1;
                }
                if i + 1 == n { *starts.add(rank + 1) = n; }
            }
            i += thread::gridDim_x() * 256;
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn link(arcs: *mut u64, n: u32, ranks: *const u32) {
        let mut i = thread::index_1d().get() as u32;
        while i < n {
            unsafe {
                let tag = *arcs.add(i as usize) as u32;
                let edge = tag & !INCOMING;
                let a = *ranks.add(edge as usize);
                let b = *ranks.add((n / 2 + edge) as usize);
                *arcs.add(i as usize) = if tag & INCOMING != 0 {
                    (b as u64) << 32 | (INCOMING | a) as u64
                } else { (a as u64) << 32 | b as u64 };
            }
            i += thread::gridDim_x() * 256;
        }
    }

    #[kernel]
    #[launch_bounds(1)]
    #[launch_contract(domain = 1, block = (1, 1, 1))]
    pub fn dfs(live: *const u64, starts: *const u32, split: *const u32, arcs: *const u64,
        stack: *mut [u32; 2], order: *mut u32, degrees: *mut u32) {
        unsafe {
            let nodes = *live as u32;
            let mut remaining = nodes;
            let mut pass = 0;
            while pass < 2 && remaining != 0 {
                let mut root = 0;
                while root < nodes && remaining != 0 {
                    let r = root as usize;
                    root += 1;
                    if *order.add(r) != u32::MAX || (pass == 0 && *starts.add(r + 1) != *split.add(r)) { continue; }
                    *order.add(r) = 0; // discovered, including while still on stack
                    *stack = [r as u32, *starts.add(r)];
                    let mut depth = 1usize;
                    while depth != 0 {
                        let top = stack.add(depth - 1);
                        let [u, next] = *top;
                        let end = *split.add(u as usize);
                        if next < end {
                            (*top)[1] = next + 1;
                            let v = *arcs.add(next as usize) as u32;
                            if *order.add(v as usize) == u32::MAX {
                                *order.add(v as usize) = 0;
                                *stack.add(depth) = [v, *starts.add(v as usize)];
                                depth += 1;
                            }
                        } else {
                            depth -= 1;
                            remaining -= 1;
                            *order.add(u as usize) = remaining;
                            *degrees.add(remaining as usize) = *starts.add(u as usize + 1) - end;
                        }
                    }
                }
                pass += 1; // visit the remaining rootless components, including cycles
            }
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn publish_offsets(live: *const u64, edges: u32, wide: *const u64, out: *mut u32) {
        let nodes = unsafe { *live } as u32;
        let mut i = thread::index_1d().get() as u32;
        while i <= nodes {
            unsafe { *out.add(i as usize) = if i == nodes { edges } else { *wide.add(i as usize) as u32 }; }
            i += thread::gridDim_x() * 256;
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn predecessors(arcs: *const u64, n: u32, split: *const u32, order: *const u32,
        offsets: *const u32, preds: *mut u32) {
        let mut i = thread::index_1d().get() as u32;
        while i < n {
            unsafe {
                let record = *arcs.add(i as usize);
                let tag = record as u32;
                if tag & INCOMING != 0 {
                    let dest = (record >> 32) as usize;
                    let begin = *offsets.add(*order.add(dest) as usize);
                    let local = i - *split.add(dest);
                    *preds.add((begin + local) as usize) = *order.add((tag & !INCOMING) as usize);
                }
            }
            i += thread::gridDim_x() * 256;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RadixRunParams, SortedBatch};

    #[test]
    fn endpoint_budget_precedes_allocation() {
        assert_eq!(capacity(7, 2), Some((14, 4)));
        assert_eq!(capacity(0, 32), Some((0, 0)));
        assert!(capacity(usize::MAX, 32).is_none());
        assert!(capacity(i32::MAX as usize, 1).is_none());
        assert!(capacity(MAX_MATRIX_BYTES / 32, 32).is_none());
    }

    #[test]
    fn derived_csr_preserves_both_directions_and_rootless_components() -> Result<()> {
        type Layout = RadixLayout<(u32, u32), (), u64, u64, ()>;
        let pool = Pool::new(0, 0, 0)?;
        let params = RadixRunParams { ratio: 4, radix_bits: 0, merge_tile_rows: 32, block_threads: 256 };
        let edges = [(0u32, 7u32), (0, 42), (7, 42), (55, 55), (80, u32::MAX), (u32::MAX, 80)];
        let packed: Vec<_> = edges.iter().map(|&(a, b)| (a as u64) << 32 | b as u64).collect();
        let batch = unsafe { SortedBatch::from_sorted(Buffer::from_host(pool.clone(), &packed)?, packed.len())? };
        let rows = Layout::from_sorted(pool.clone(), Layout::derive_packing()?, params, batch, 64)?;
        for (from, to) in [(0, 1), (1, 0)] {
            let graph = prepare_derived(&pool, &rows, from, to)?.unwrap();
            let n = graph.live_nodes.as_ref().unwrap().to_host()?[0] as usize;
            assert_eq!(n, 6);
            assert!(n <= graph.nodes && graph.nodes <= 2 * edges.len());
            let codes = graph.codes.to_host_prefix(n)?;
            assert_eq!(codes, [0, 7, 42, 55, 80, u32::MAX]);
            let order = graph.order.to_host_prefix(n)?;
            let mut by_rpo = vec![None; n];
            for (&code, &rpo) in codes.iter().zip(&order) {
                assert!(by_rpo[rpo as usize].replace(code).is_none());
            }
            let offsets = graph.offsets.to_host_prefix(n + 1)?;
            assert_eq!((offsets[0], offsets[n]), (0, edges.len() as u32));
            let preds = graph.predecessors.to_host()?;
            let mut got = Vec::new();
            for (dest, span) in offsets.windows(2).enumerate() {
                for &src in &preds[span[0] as usize..span[1] as usize] {
                    got.push((by_rpo[src as usize].unwrap(), by_rpo[dest].unwrap()));
                }
            }
            got.sort_unstable();
            let mut want: Vec<_> = edges.iter().map(|&(a,b)| if from == 0 { (a,b) } else { (b,a) }).collect();
            want.sort_unstable();
            assert_eq!(got, want);
            if from == 0 { assert!(order[0] < order[1] && order[1] < order[2]); }
            else { assert!(order[2] < order[1] && order[1] < order[0]); }
        }
        assert!(prepare_derived(&pool, &rows, 0, 2)?.is_none());
        let empty = Layout::empty(pool.clone(), Layout::derive_packing()?, params, 64)?;
        let g = prepare_derived(&pool, &empty, 0, 1)?.unwrap();
        assert_eq!((g.nodes, g.edges), (0, 0));
        assert!(g.live_nodes.is_none());
        Ok(())
    }
}
