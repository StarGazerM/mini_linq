//! Per-key sweep closure: the evaluation strategy chosen, by program shape, for
//! a stratum whose only member `R` has one recursive rule of the linear form
//!
//! `R(k̄, x) :- R(k̄, y), E(y, x) | E(x, y), G1(k̄, x), …, !N1(k̄, x), …`
//!
//! with `E`, every `Gi` and `Ni` in earlier strata. The least fixpoint is, per
//! key `k̄`, everything reachable from the seed points of `k̄` along the
//! propagation graph `y → x`, entering a point `x` only where every positive
//! guard holds and no negated guard does. Instead of one semi-naive round per
//! graph step (one host round trip, sort, subtract and merge each), it is
//! computed by chaotic iteration in reverse postorder of the propagation graph:
//! one device thread owns 32 keys (one bit each) and sweeps all points in RPO
//! until a pass changes nothing (≤ d+2 passes, d = loop connectedness). Columns
//! converge independently, so the whole closure is one launch.
//!
//! The fresh rows (closure minus seeds) are emitted once, sorted in the
//! relation's canonical packing, for the ordinary publication path.
use crate::{
    Buffer, DeviceRadixRun, PackedField, Pool, RadixLayout, Result, SortedBatch,
    Word,
};
use cuda_core::LaunchConfig1D;
use std::sync::Arc;

mod graph;
pub use graph::prepare_derived;

pub struct PreparedGraph {
    nodes: usize,
    live_nodes: Option<Buffer<u64>>,
    _source: Option<Arc<dyn std::any::Any + Send + Sync>>,
    order: Buffer<u32>,
    offsets: Buffer<u32>,
    predecessors: Buffer<u32>,
    codes: Buffer<u32>,
    edges: usize,
}

/// Called while packing the original EDB, before admission or SCC entry.
/// Do not evaluate the source expression a second time to construct a CFG.
pub fn prepare<W: Word>(pool: &Arc<Pool>, words: &[W], packing: &crate::Packing, from: usize, to: usize)
    -> Result<Option<PreparedGraph>>
{
    let _range = cq_gpu_runtime::nvtx::range(c"sweep/prepare-edb");
    let fields: Vec<_> = packing.packed_fields().collect();
    let (a, b) = (&fields[from], &fields[to]);
    if [a, b].iter().any(|f| f.signed != 0 || f.bits > 32) { return Ok(None); }
    let mut pairs: Vec<_> = words.iter().map(|w| (w.extract(a.shift, a.bits) as u32, w.extract(b.shift, b.bits) as u32)).collect();
    pairs.sort_unstable();
    pairs.dedup();
    build_graph(pool, &pairs)
}

/// A guard on the entered point: `keys[m]` is the field of `rows` holding the
/// closed relation's `m`-th key field, `point` the field holding the point.
pub struct Guard<'a> {
    pub rows: &'a dyn SweepRows,
    pub keys: &'a [usize],
    pub point: usize,
    pub positive: bool,
}

/// Matrices larger than this fall back to semi-naive rounds.
const MAX_MATRIX_BYTES: usize = 6 << 30;


fn trace() -> bool {
    crate::trace_kernels() || std::env::var_os("GPU_DATALOG_TRACE_ROUNDS").is_some()
}

static DECLINES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Closures declined so far in this process (the caller then ran its rounds).
pub fn declines() -> usize {
    DECLINES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Every decline is counted and, under tracing, reported with what the
/// check cost before the caller falls back to its rounds.
fn decline<T>(reason: &str, started: std::time::Instant) -> Result<Option<T>> {
    DECLINES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if trace() {
        eprintln!("gpu_datalog_sweep_decline\treason={reason}\tms={:.3}", started.elapsed().as_secs_f64() * 1e3);
    }
    Ok(None)
}

fn build_graph(pool: &Arc<Pool>, pairs: &[(u32, u32)]) -> Result<Option<PreparedGraph>> {
    if pairs.len() > u32::MAX as usize / 2 { return Ok(None); }
    // A seed outside the edge endpoints can never produce a fresh row.
    // It is already in FULL. Excluding it does not change the closure.
    let mut points: Vec<_> = pairs.iter().flat_map(|&(a, b)| [a, b]).collect();
    points.sort_unstable();
    points.dedup();
    let nodes = points.len();
    let node = |code: u32| points.binary_search(&code).ok().map(|i| i as u32);
    // Reverse postorder of the propagation graph: roots first, then the rest.
    let mut successor_offsets = vec![0u32; nodes + 1];
    let mut indegree = vec![0u32; nodes];
    let edge_nodes: Vec<(u32, u32)> = pairs
        .iter()
        .map(|&(from, to)| (node(from).expect("edge point"), node(to).expect("edge point")))
        .collect();
    for &(from, to) in &edge_nodes {
        successor_offsets[from as usize + 1] += 1;
        indegree[to as usize] += 1;
    }
    for index in 0..nodes {
        successor_offsets[index + 1] += successor_offsets[index];
    }
    let mut successors = vec![0u32; edge_nodes.len()];
    let mut cursor = successor_offsets.clone();
    for &(from, to) in &edge_nodes {
        successors[cursor[from as usize] as usize] = to;
        cursor[from as usize] += 1;
    }
    let mut visited = vec![false; nodes];
    let mut postorder = Vec::with_capacity(nodes);
    let mut stack: Vec<(u32, u32)> = Vec::new();
    let roots = (0..nodes as u32)
        .filter(|&index| indegree[index as usize] == 0)
        .chain(0..nodes as u32);
    for root in roots {
        if visited[root as usize] {
            continue;
        }
        visited[root as usize] = true;
        stack.push((root, successor_offsets[root as usize]));
        while let Some(top) = stack.last_mut() {
            let (current, next) = *top;
            if next < successor_offsets[current as usize + 1] {
                top.1 += 1;
                let child = successors[next as usize];
                if !visited[child as usize] {
                    visited[child as usize] = true;
                    stack.push((child, successor_offsets[child as usize]));
                }
            } else {
                postorder.push(current);
                stack.pop();
            }
        }
    }
    let mut rpo = vec![0u32; nodes];
    for (position, &index) in postorder.iter().rev().enumerate() {
        rpo[index as usize] = position as u32;
    }
    // Predecessors in RPO numbering, CSR.
    let mut predecessor_offsets = vec![0u32; nodes + 1];
    for &(_, to) in &edge_nodes {
        predecessor_offsets[rpo[to as usize] as usize + 1] += 1;
    }
    for index in 0..nodes {
        predecessor_offsets[index + 1] += predecessor_offsets[index];
    }
    let mut predecessors = vec![0u32; edge_nodes.len()];
    let mut cursor = predecessor_offsets.clone();
    for &(from, to) in &edge_nodes {
        let slot = &mut cursor[rpo[to as usize] as usize];
        predecessors[*slot as usize] = rpo[from as usize];
        *slot += 1;
    }
    // Empty pointers are never dereferenced; leave a valid sentinel in
    // each allocation so all parameter bindings remain valid.
    predecessors.push(0);
    Ok(Some(PreparedGraph {
        order: Buffer::from_host_async(pool.clone(), &rpo)?,
        offsets: Buffer::from_host_async(pool.clone(), &predecessor_offsets)?,
        predecessors: Buffer::from_host_async(pool.clone(), &predecessors)?,
        codes: Buffer::from_host_async(pool.clone(), &points)?,
        nodes, live_nodes: None, _source: None, edges: pairs.len(),
    }))
}

/// Compute only fresh closure rows; the committed relation already owns the seeds.
pub fn closure<K: 'static, W: Word + 'static>(
    state: &DeviceRadixRun<W, u64, ()>, relation: &RadixLayout<K, (), W, u64, ()>,
    keys: &[usize], point: usize, graph: Option<&PreparedGraph>, guards: &[Guard<'_>], diagnostics: &mut Option<SweepTrace>,
) -> Result<Option<SortedBatch<W>>> {
    closure_with_budget(state, relation, keys, point, graph, guards, diagnostics, MAX_MATRIX_BYTES)
}

fn closure_with_budget<K: 'static, W: Word + 'static>(
    state: &DeviceRadixRun<W, u64, ()>, relation: &RadixLayout<K, (), W, u64, ()>,
    keys: &[usize], point: usize, graph: Option<&PreparedGraph>, guards: &[Guard<'_>],
    diagnostics: &mut Option<SweepTrace>, matrix_bytes: usize,
) -> Result<Option<SortedBatch<W>>> {
    let started = std::time::Instant::now();
    let fields: Vec<PackedField> = relation.packing().packed_fields().collect();
    if W::BITS != 64 || fields.iter().any(|f| f.signed != 0 || f.bits > 32)
        || keys.len() + 1 != fields.len() || guards.iter().filter(|g| g.positive).count() > 1
    { return decline("packing or guard shape", started); }
    let pool = state.pool().clone();
    let Some(graph) = graph else { return decline("graph bounds", started); };
    let nodes = graph.nodes;
    if nodes == 0 || relation.len() == 0 {
        return Ok(Some(unsafe { SortedBatch::from_sorted(Buffer::uninitialized(pool, 0)?, 0)? }));
    }
    let sorted = fields[point].shift == 0;
    let n = relation.len();
    if n > u32::MAX as usize { return decline("seed positions", started); }
    let module = module(&pool)?;
    let stream = pool.stream();
    let launch = launch_rows(n);
    let p = fields[point];
    // Rotate the point field to the least significant bits, an injective
    // permutation. A single run already sorted in this order needs no radix sort.
    let projected = unsafe { Buffer::<W>::uninitialized(pool.clone(), n)? };
    module.seed_order::<W>(stream, &module.prepare_seed_order::<W>(launch)?,
        relation.view_on(&pool)?, p, n, projected.ptr().cast())?;
    let seeds = if sorted && relation.run_count() == 1 {
        unsafe { SortedBatch::from_sorted(projected, n)? }
    } else {
        unsafe { state.sort_known_unique(&projected, n)? }
    };
    let flags = unsafe { Buffer::<u32>::uninitialized(pool.clone(), n)? };
    module.key_heads(stream, &module.prepare_key_heads(launch)?, seeds.buffer().ptr().cast(), n, p.bits, flags.ptr())?;
    let (ranks, live) = crate::interval::exclusive_scan(&pool, &flags, n)?;
    let key_list = unsafe { Buffer::<u64>::uninitialized(pool.clone(), n)? };
    module.key_dictionary(stream, &module.prepare_key_dictionary(launch)?, seeds.buffer().ptr().cast(),
        flags.ptr(), ranks.ptr(), n, p, key_list.ptr())?;
    drop((flags, ranks));

    // Capacity is not a live length: no matrix or output kernel traverses
    // the padded word columns. Decline only when the actual dictionary misses.
    let words = n.div_ceil(32);
    let cells = nodes.saturating_mul(words).min(matrix_bytes / 12);
    let dims = Dimensions { keys: live.ptr(), nodes: graph.live_nodes.as_ref().map_or(std::ptr::null(), |v| v.ptr()),
        node_cap: nodes as u32, cell_cap: cells as u64 };
    let allowed = unsafe { Buffer::<u32>::uninitialized(pool.clone(), cells)? };
    let seed_matrix = unsafe { Buffer::<u32>::uninitialized(pool.clone(), cells)? };
    let reached = unsafe { Buffer::<u32>::uninitialized(pool.clone(), cells)? };
    let positive = guards.iter().any(|g| g.positive);
    module.init_matrix(stream, &module.prepare_init_matrix(launch_rows(cells))?, dims,
        (!positive) as u32, allowed.ptr(), seed_matrix.ptr(), reached.ptr())?;
    for polarity in [true, false] {
        for guard in guards.iter().filter(|g| g.positive == polarity) {
            let shape = Projection::new(guard.keys, keys, &fields, guard.point)?;
            guard.rows.scatter(&pool, &Scatter { shape, graph, keys: &key_list, dims,
                mode: u32::from(polarity), matrix: &allowed, mirror: None })?;
        }
    }
    let seed_shape = Projection::new(keys, keys, &fields, point)?;
    relation.scatter(&pool, &Scatter {shape: seed_shape, graph, keys: &key_list, dims,
        mode: 1, matrix: &seed_matrix, mirror: Some(&reached)})?;
    let passes = if trace() { Some(Buffer::<u32>::zeroed(pool.clone(), 3)?) } else { None };
    let cfg = LaunchConfig1D::new(words.div_ceil(32).min(142*4) as u32, 32, 0);
    module.sweep(stream, &module.prepare_sweep(cfg)?, allowed.ptr(), reached.ptr(), graph.offsets.ptr(),
        graph.predecessors.ptr(), dims,
        passes.as_ref().map_or(std::ptr::null_mut(), Buffer::ptr))?;
    drop(allowed);

    let chunks = nodes.div_ceil(1024);
    let grid = n.saturating_mul(chunks).clamp(1, 142 * 64) as u32;
    let counts = unsafe { Buffer::<u32>::uninitialized(pool.clone(), grid as usize)? };
    module.emit_count(stream, &module.prepare_emit_count(LaunchConfig1D::new(grid, 256, 4))?,
        reached.ptr(), seed_matrix.ptr(), graph.order.ptr(), dims, counts.ptr())?;
    let (starts, total) = crate::interval::exclusive_scan(&pool, &counts, grid as usize)?;
    // Until the stage-6 counted publisher lands, SortedBatch needs one
    // host size. A declined sweep has no fresh rows and the same bridge
    // selects the exact ordinary rounds; it is not a resident publication.
    if nodes.saturating_mul(words) > cells {
        module.validate_count(stream, &module.prepare_validate_count(LaunchConfig1D::new(1, 1, 0))?,
            dims, total.ptr())?;
    }
    let result = total.to_host()?[0];
    crate::record_readback();
    if result == u64::MAX { return decline("matrix budget", started); }
    let fresh = usize::try_from(result)?;
    // SAFETY: emit_write initializes exactly `fresh` rows.
    let output = unsafe { Buffer::<W>::uninitialized(pool.clone(), fresh.max(1))? };
    if fresh != 0 {
        module.emit_write(
            stream, &module.prepare_emit_write(LaunchConfig1D::new(grid, 256, 64))?,
            reached.ptr(), seed_matrix.ptr(), graph.order.ptr(), dims,
            starts.ptr(), key_list.ptr(), graph.codes.ptr(), p.shift,
            output.ptr().cast::<u64>(),
        )?;
    }
    drop((reached, seed_matrix, counts, starts));
    let batch = if sorted || fresh == 0 {
        // SAFETY: key-major, point-minor emission of distinct cells is the
        // packed order when the point is the least significant field.
        unsafe { SortedBatch::from_sorted(output, fresh)? }
    } else {
        // SAFETY: distinct (key, point) cells pack to distinct words.
        unsafe { state.sort_known_unique(&output, fresh)? }
    };
    if let Some(counters) = passes {
        *diagnostics = Some(SweepTrace { counters, edges: graph.edges, seeds: n, fresh, sorted, started });
    }
    Ok(Some(batch))
}

pub struct SweepTrace {
    counters: Buffer<u32>, edges: usize, seeds: usize,
    fresh: usize, sorted: bool, started: std::time::Instant,
}
impl SweepTrace {
    /// Diagnostic copy, strictly after the generated SCC exit.
    pub fn finish(self) -> Result<()> {
        let h = self.counters.to_host()?;
        eprintln!("gpu_datalog_sweep\tnodes={}\tedges={}\tkeys={}\tseeds={}\tpasses={}\tfresh={}\tsorted={}\tthrough_exit_ms={:.3}",
            h[2], self.edges, h[1], self.seeds, h[0], self.fresh, self.sorted, self.started.elapsed().as_secs_f64()*1e3);
        Ok(())
    }
}

static LINKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Marks that the executable contains a program whose translation runs a
/// stratum by sweep. Not called by hand: the compiler emits an `.init_array`
/// entry pointing here for every swept stratum, so the flag is set before
/// `main` exactly in executables that link such a program.
#[doc(hidden)]
pub extern "C" fn linked() {
    LINKED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Loads the sweep kernels and the scan kernels they use into `pool`'s
/// context when the executable links a swept program ([`linked`]).
/// [`crate::thread_pool`] calls it once when it creates the pool, so the
/// one-time module load is a pool-creation cost like context creation, not a
/// cost of the first swept stratum (it dominated small bodies: mime_guess
/// fixpoint 0.023 → 0.050 s with the load on first use), and executables
/// without a swept program (DOOP, ddisasm) pay nothing.
pub fn preload(pool: &Pool) -> Result<()> {
    if !LINKED.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(());
    }
    let started = std::time::Instant::now();
    module(pool)?;
    graph::preload(pool)?;
    crate::interval::preload(pool)?;
    if trace() {
        eprintln!("gpu_datalog_sweep_preload\tms={:.3}", started.elapsed().as_secs_f64() * 1e3);
    }
    Ok(())
}

thread_local! {
    static MODULE: std::cell::RefCell<Option<(Arc<cuda_core::CudaContext>, std::rc::Rc<sweep_kernels::LoadedModule>)>> =
        const { std::cell::RefCell::new(None) };
}

fn module(pool: &Pool) -> Result<std::rc::Rc<sweep_kernels::LoadedModule>> {
    MODULE.with(|cache| {
        if let Some((context, module)) = cache.borrow().as_ref() {
            if Arc::ptr_eq(context, pool.context()) {
                return Ok(module.clone());
            }
        }
        let module = std::rc::Rc::new(unsafe { sweep_kernels::load(pool.context())? });
        *cache.borrow_mut() = Some((pool.context().clone(), module.clone()));
        Ok(module)
    })
}
fn launch_rows(n: usize) -> LaunchConfig1D {
    LaunchConfig1D::new(n.div_ceil(256).clamp(1, 142*32) as u32, 256, 0)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Dimensions {
    keys: *const u64, nodes: *const u64, node_cap: u32, cell_cap: u64,
}
unsafe impl cuda_core::DeviceCopy for Dimensions {}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Projection {
    n: u32, point: u32, at: [u32; 8], shift: [u32; 8], bits: [u32; 8],
}
unsafe impl cuda_core::DeviceCopy for Projection {}
impl Projection {
    fn new(at: &[usize], keys: &[usize], fields: &[PackedField], point: usize) -> Result<Self> {
        if at.len() != keys.len() || keys.len() > 8 { return Err("invalid sweep projection".into()); }
        let mut p = Self {n: keys.len() as u32, point: point.try_into()?, at: [0;8], shift: [0;8], bits: [0;8]};
        for (i, (&a, &k)) in at.iter().zip(keys).enumerate() {
            p.at[i] = a.try_into()?;
            p.shift[i] = fields[k].shift;
            p.bits[i] = fields[k].bits;
        }
        Ok(p)
    }
}
/// Erases the input word type only at host kernel submission. The device
/// still reads the typed radix view, never serializes the relation into rows.
pub trait SweepRows {
    fn scatter(&self, pool: &Arc<Pool>, spec: &Scatter<'_>) -> Result<()>;
}
pub struct Scatter<'a> {
    shape: Projection, graph: &'a PreparedGraph, keys: &'a Buffer<u64>, dims: Dimensions,
    mode: u32, matrix: &'a Buffer<u32>, mirror: Option<&'a Buffer<u32>>,
}
impl<K: 'static, W: Word + 'static> SweepRows for RadixLayout<K, (), W, u64, ()> {
    fn scatter(&self, pool: &Arc<Pool>, s: &Scatter<'_>) -> Result<()> {
        let module = module(pool)?;
        module.scatter_rows::<W>(pool.stream(), &module.prepare_scatter_rows::<W>(launch_rows(self.len()))?,
            self.view_on(pool)?, self.len(), s.shape, s.keys.ptr(), s.dims, s.graph.codes.ptr(),
            s.graph.order.ptr(), s.mode, s.matrix.ptr(),
            s.mirror.map_or(std::ptr::null_mut(), Buffer::ptr))?;
        Ok(())
    }
}


#[cuda_host::cuda_module]
mod sweep_kernels {
    use super::{Dimensions, PackedField, Projection, Word};
    use crate::radix_run::{RadixLayoutView, device::{locate_key, decode_key}};
    use cuda_device::{
        atomic::{AtomicOrdering::Relaxed, DeviceAtomicU32},
        device, kernel, launch_bounds, launch_contract, thread, warp, DynamicSharedArray,
    };


    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn seed_order<W: Copy + Word>(v: RadixLayoutView<W,u64>, p: PackedField, n: usize, out: *mut u64) {
        let mut i = thread::index_1d().get() as usize;
        while i < n {
            unsafe {
                let (r,slot) = locate_key(v.keys,i as u64);
                let mut field=0; let mut packed=0u64;
                while field<v.field_count {
                    let f=*v.fields.add(field as usize);
                    let shift=if f.shift==p.shift {0} else if f.shift<p.shift {f.shift+p.bits} else {f.shift};
                    packed |= (decode_key(v,r,slot,field) as u64)<<shift;
                    field+=1;
                }
                *out.add(i)=packed;
            }
            i+=thread::gridDim_x() as usize*256;
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn key_heads(input: *const u64, n: usize, bits: u32, flags: *mut u32) {
        let mut i=thread::index_1d().get() as usize;
        while i<n {
            unsafe { *flags.add(i)=(i==0 || (*input.add(i)>>bits)!=(*input.add(i-1)>>bits)) as u32; }
            i+=thread::gridDim_x() as usize*256;
        }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn key_dictionary(input: *const u64, flags: *const u32, ranks: *const u64, n: usize, p: PackedField, keys: *mut u64) {
        let mut i=thread::index_1d().get() as usize;
        while i<n {
            unsafe {
                if *flags.add(i)!=0 {
                    let key=*input.add(i)>>p.bits;
                    let low=(1u64<<p.shift)-1;
                    *keys.add(*ranks.add(i) as usize)=(key&low)|((key&!low)<<p.bits);
                }
            }
            i+=thread::gridDim_x() as usize*256;
        }
    }

    #[device]
    unsafe fn dimensions(d: Dimensions) -> (u32, u32) {
        let nodes = if d.nodes.is_null() { d.node_cap } else { (unsafe { *d.nodes }) as u32 };
        let keys = unsafe { *d.keys } as u32;
        if u64::from(nodes)*u64::from(keys.div_ceil(32)) > d.cell_cap { (0,0) } else { (nodes,keys) }
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn init_matrix(d: Dimensions, open: u32, allowed: *mut u32, seeds: *mut u32, reached: *mut u32) {
        let (nodes, keys) = unsafe { dimensions(d) };
        let words = keys.div_ceil(32);
        let mut i=thread::index_1d().get() as usize;
        while i<(words as usize)*(nodes as usize) {
            unsafe { *allowed.add(i)=0u32.wrapping_sub(open); *seeds.add(i)=0; *reached.add(i)=0; }
            i+=thread::gridDim_x() as usize*256;
        }
    }

    #[device]
    unsafe fn rank<T: Copy+Ord>(xs: *const T, n: u32, x: T) -> u32 {
        let (mut a,mut b)=(0,n);
        while a<b {
            let m=a+(b-a)/2;
            if unsafe {*xs.add(m as usize)}<x {a=m+1;} else {b=m;}
        }
        if a<n && unsafe {*xs.add(a as usize)}==x {a} else {n}
    }

    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1))]
    pub fn scatter_rows<W: Copy+Word>(v: RadixLayoutView<W,u64>, n: usize, p: Projection,
        keys: *const u64, d: Dimensions, codes: *const u32, order: *const u32,
        set: u32, matrix: *mut u32, mirror: *mut u32) {
        let (nodes,count)=unsafe { dimensions(d) };
        if count==0 {return;}
        let mut i=thread::index_1d().get() as usize;
        while i<n {
            unsafe {
                let (r,row)=locate_key(v.keys,i as u64);
                let mut k=0; let mut at=0; let mut valid=true;
                while at<p.n as usize {
                    let val=decode_key(v,r,row,p.at[at]) as u64;
                    valid &= val < (1u64<<p.bits[at]);
                    k |= val << p.shift[at]; at+=1;
                }
                let point=decode_key(v,r,row,p.point) as u64;
                if valid && point<=u32::MAX as u64 {
                    let key=rank(keys,count,k);
                    let node=rank(codes,nodes,point as u32);
                    if key<count && node<nodes {
                        let i=*order.add(node as usize) as usize*count.div_ceil(32) as usize+(key/32) as usize;
                        let bit=1u32<<(key%32);
                        let cell=DeviceAtomicU32::from_ptr(matrix.add(i));
                        if set==0 {cell.fetch_and(!bit,Relaxed);} else {cell.fetch_or(bit,Relaxed);}
                        if !mirror.is_null(){DeviceAtomicU32::from_ptr(mirror.add(i)).fetch_or(bit,Relaxed);}
                    }
                }
            }
            i+=thread::gridDim_x() as usize*256;
        }
    }

    #[kernel]
    #[launch_bounds(1)]
    #[launch_contract(domain = 1, block = (1, 1, 1))]
    pub fn validate_count(d: Dimensions, total: *mut u64) {
        if unsafe {dimensions(d)} == (0,0) { unsafe {*total=u64::MAX}; }
    }

    /// One thread per 32-key column: Gauss-Seidel passes over the points in
    /// reverse postorder until a pass changes nothing. The previous point's
    /// value stays in a register, so straight chains read no predecessor.
    #[kernel]
    #[launch_bounds(32)]
    #[launch_contract(domain = 1, block = (32, 1, 1))]
    pub fn sweep(
        allowed: *const u32,
        reached: *mut u32,
        offsets: *const u32,
        preds: *const u32,
        d: Dimensions,
        passes: *mut u32,
    ) {
        let mut column = thread::index_1d().get() as usize;
        let (nodes,keys)=unsafe { dimensions(d) };
        let words=keys.div_ceil(32);
        while column < words as usize {
        let width = words as usize;
        let count = nodes as usize;
        let mut pass = 0u32;
        loop {
            let mut changed = false;
            let mut carry = 0u32;
            unsafe {
                let mut begin = *offsets;
                // Software pipeline: the next point's loads do not depend on
                // this point's result, so issue them before it is computed.
                let mut next_end = if count > 0 { *offsets.add(1) } else { 0 };
                let mut next_allowed = if count > 0 { *allowed.add(column) } else { 0 };
                let mut next_reached = if count > 0 { *reached.add(column) } else { 0 };
                let mut y = 0usize;
                while y < count {
                    let end = next_end;
                    let gate = next_allowed;
                    let held = next_reached;
                    if y + 1 < count {
                        next_end = *offsets.add(y + 2);
                        next_allowed = *allowed.add((y + 1) * width + column);
                        next_reached = *reached.add((y + 1) * width + column);
                    }
                    let mut incoming = 0u32;
                    let mut edge = begin;
                    while edge < end {
                        let p = *preds.add(edge as usize) as usize;
                        incoming |= if p + 1 == y { carry } else { *reached.add(p * width + column) };
                        edge += 1;
                    }
                    let value = held | (incoming & gate);
                    if value != held {
                        *reached.add(y * width + column) = value;
                        changed = true;
                        // A later point's prefetched value may be stale only
                        // if it is this point; it is not (y + 1 != y).
                    }
                    carry = value;
                    begin = end;
                    y += 1;
                }
            }
            pass += 1;
            if !changed {
                break;
            }
        }
        if !passes.is_null() { unsafe {
            DeviceAtomicU32::from_ptr(passes).fetch_max(pass, Relaxed);
            if column==0 {*passes.add(1)=keys; *passes.add(2)=nodes;}
        }}
        column += thread::gridDim_x() as usize*32;
        }
    }

    #[device]
    fn fresh_bit(
        reached: *const u32, seeds: *const u32, order: *const u32, j: u32, points: u32,
        words: u32, word: usize, bit: u32,
    ) -> bool {
        if j >= points {
            return false;
        }
        unsafe {
            let cell = *order.add(j as usize) as usize * words as usize + word;
            (*reached.add(cell) & !*seeds.add(cell)) & bit != 0
        }
    }

    /// Fresh cells per (key, 1024-point chunk), points in code order.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1), dynamic_shared_range = (4, 4))]
    pub fn emit_count(
        reached: *const u32, seeds: *const u32, order: *const u32, d: Dimensions, counts: *mut u32,
    ) {
        let shared = DynamicSharedArray::<u32>::get();
        let tid = thread::threadIdx_x();
        let (points,keys)=unsafe { dimensions(d) };
        let chunks=points.div_ceil(1024);
        let words=keys.div_ceil(32);
        let total = keys as u64 * chunks as u64;
        let span = total.div_ceil(thread::gridDim_x() as u64);
        let mut block = thread::blockIdx_x() as u64 * span;
        let end = (block + span).min(total);
        let mut sum = 0;
        while block < end {
            let key = (block / chunks as u64) as u32;
            let chunk = (block % chunks as u64) as u32;
            if tid == 0 {
                unsafe { *shared = 0 };
            }
            thread::sync_threads();
            let (word, bit) = ((key / 32) as usize, 1u32 << (key % 32));
            let mut local = 0u32;
            let mut round = 0u32;
            while round < 4 {
                let j = chunk * 1024 + round * 256 + tid;
                local += fresh_bit(reached, seeds, order, j, points, words, word, bit) as u32;
                round += 1;
            }
            if local != 0 {
                unsafe { DeviceAtomicU32::from_ptr(shared) }.fetch_add(local, Relaxed);
            }
            thread::sync_threads();
            if tid == 0 {
                sum += unsafe { *shared };
            }
            thread::sync_threads();
            block += 1;
        }
        if tid == 0 { unsafe { *counts.add(thread::blockIdx_x() as usize) = sum }; }
    }

    /// Write each fresh cell's packed word at its ordered position.
    #[kernel]
    #[launch_bounds(256)]
    #[launch_contract(domain = 1, block = (256, 1, 1), dynamic_shared_range = (64, 64))]
    pub fn emit_write(
        reached: *const u32, seeds: *const u32, order: *const u32, d: Dimensions,
        starts: *const u64, key_words: *const u64,
        point_codes: *const u32, point_shift: u32, output: *mut u64,
    ) {
        let warp_counts = DynamicSharedArray::<u32>::get();
        let tid = thread::threadIdx_x();
        let (warp_id, lane) = (tid / 32, warp::lane_id());
        let (points,keys)=unsafe { dimensions(d) };
        let chunks=points.div_ceil(1024);
        let words=keys.div_ceil(32);
        let total = keys as u64 * chunks as u64;
        let span = total.div_ceil(thread::gridDim_x() as u64);
        let mut block = thread::blockIdx_x() as u64 * span;
        let end = (block + span).min(total);
        let mut position = unsafe { *starts.add(thread::blockIdx_x() as usize) };
        while block < end {
            let key = (block / chunks as u64) as u32;
            let chunk = (block % chunks as u64) as u32;
            let (word, bit) = ((key / 32) as usize, 1u32 << (key % 32));
            let base = unsafe { *key_words.add(key as usize) };
            let mut round = 0u32;
            while round < 4 {
                let j = chunk * 1024 + round * 256 + tid;
                let fresh = fresh_bit(reached, seeds, order, j, points, words, word, bit);
                let ballot = warp::ballot_sync(u32::MAX, fresh);
                if lane == 0 {
                    unsafe { *warp_counts.add(warp_id as usize) = ballot.count_ones() };
                }
                thread::sync_threads();
                let mut before = 0u32;
                let mut all = 0u32;
                let mut w = 0u32;
                while w < 8 {
                    let c = unsafe { *warp_counts.add(w as usize) };
                    if w < warp_id {
                        before += c;
                    }
                    all += c;
                    w += 1;
                }
                if fresh {
                    let at = position + (before + (ballot & warp::lanemask_lt()).count_ones()) as u64;
                    unsafe { *output.add(at as usize) = base | ((*point_codes.add(j as usize) as u64) << point_shift) };
                }
                position += all as u64;
                thread::sync_threads();
                round += 1;
            }
            block += 1;
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    type Layout = RadixLayout<(u32,u32), (), u64, u64, ()>;

    fn layout(pool: &Arc<Pool>, rows: &[(u32,u32)]) -> Result<(DeviceRadixRun<u64,u64,()>,Layout)> {
        let packing = Layout::derive_packing()?;
        let params = crate::RadixRunParams {ratio: 2, radix_bits: 0, merge_tile_rows: 32, block_threads: 256};
        let mut state = DeviceRadixRun::new_set(pool.clone(), params, packing.bits())?;
        let mut words: Vec<_> = rows.iter().map(|&(x,y)| u64::from(x)<<32 | u64::from(y)).collect();
        words.sort_unstable();
        words.dedup();
        let buffer = Buffer::from_host_async(pool.clone(), &words)?;
        unsafe { state.append_sorted(SortedBatch::from_sorted(buffer, words.len())?)?; }
        let view = Layout::publish(&state, packing)?;
        Ok((state, view))
    }

    #[test]
    fn cyclic_sweep_keeps_seeds_and_guards_on_device() -> Result<()> {
        let pool = Pool::new(0,0,0)?;
        let packing = Layout::derive_packing()?;
        let word = |x:u32,y:u32| u64::from(x)<<32 | u64::from(y);
        let arcs = [word(1,2),word(2,3),word(3,2),word(2,4),word(9,9),word(1,2)];
        let graph = prepare(&pool,&arcs,&packing,0,1)?.unwrap();
        let keys: Vec<_> = (20..60u32).chain([u32::MAX]).collect();
        for point in [0,1] {
            let pack = |key,loc| if point==0 {(loc,key)} else {(key,loc)};
            let seeds: Vec<_> = keys.iter().flat_map(|&k| [pack(k,1),pack(k,80)]).collect();
            let (state,view) = layout(&pool,&seeds)?;
            // Different physical column order in guards; kill wins over allow.
            let (_,allow) = layout(&pool,&keys.iter().flat_map(|&k| [(2,k),(3,k),(4,k)]).collect::<Vec<_>>())?;
            let (_,kill) = layout(&pool,&[(3,20),(4,u32::MAX)])?;
            let guards = [Guard {rows:&allow,keys:&[1],point:0,positive:true},
                          Guard {rows:&kill,keys:&[1],point:0,positive:false}];
            let mut diagnostic = None;
            let fresh = closure(&state,&view,&[1-point],point,Some(&graph),&guards,&mut diagnostic)?.unwrap();
            let mut expected = Vec::new();
            for &k in &keys {
                for loc in [2,3,4] {
                    if (k,loc)!=(20,3) && (k,loc)!=(u32::MAX,4) {
                        let (a,b)=pack(k,loc); expected.push(word(a,b));
                    }
                }
            }
            expected.sort_unstable();
            assert_eq!(fresh.buffer().to_host()?,expected);
            // No partial rows are published when the real device dimensions miss.
            assert!(closure_with_budget(&state,&view,&[1-point],point,Some(&graph),&guards,&mut diagnostic,12)?.is_none());
        }
        Ok(())
    }
}
