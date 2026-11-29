//! GPU tests of the resident SCC substrate: a reachability SCC whose seed,
//! rounds, exact retries, admission, delta install, FULL merges and
//! termination all run inside one graph launch; plus fixed-cost probes.
use super::*;
use crate::{phases::SccRange, thread_pool};
use cuda_core::simt::LaunchConfig;
use std::collections::BTreeSet;

#[cuda_host::cuda_module]
mod test_kernels {
    use crate::resident::{Counted, Relation};
    use cuda_device::{atomic::{AtomicOrdering::Relaxed, DeviceAtomicU64}, kernel, thread};

    #[inline(always)]
    unsafe fn push(bag: *mut Counted, key: u64) {
        unsafe {
            let pos = DeviceAtomicU64::from_ptr(core::ptr::addr_of_mut!((*bag).live)).fetch_add(1, Relaxed);
            if pos < (*bag).lease.capacity {
                *((*bag).lease.base as *mut u64).add(pos as usize) = key;
            }
        }
    }
    #[inline(always)]
    fn start() -> usize { (thread::blockIdx_x() * thread::blockDim_x() + thread::threadIdx_x()) as usize }
    #[inline(always)]
    fn stride() -> usize { thread::gridDim_x() as usize * thread::blockDim_x() as usize }

    /// Reference writer: the seed rule copies a device-counted source list.
    #[kernel]
    pub fn seed(sources: *const u64, n: *const u64, bag: *mut Counted) {
        let mut i = start();
        unsafe {
            while i < *n as usize { push(bag, *sources.add(i)); i += stride(); }
        }
    }

    /// Reference writer: Reach(y) :- Delta(x), Edge(x, y) over a CSR.
    #[kernel]
    pub fn expand(delta: *const Relation, offsets: *const u32, targets: *const u32, bag: *mut Counted) {
        unsafe {
            let n = (*delta).live as usize;
            let keys = (*delta).lease.base as *const u64;
            let mut i = start();
            while i < n {
                let v = *keys.add(i) as usize;
                let mut e = *offsets.add(v);
                while e < *offsets.add(v + 1) { push(bag, *targets.add(e as usize) as u64); e += 1; }
                i += stride();
            }
        }
    }

    #[kernel]
    pub fn tick(counter: *mut u64) {
        if thread::threadIdx_x() == 0 && thread::blockIdx_x() == 0 { unsafe { *counter += 1; } }
    }

    /// One round of a probe loop: decrement the remaining-round word.
    #[kernel]
    pub fn step(remaining: *mut u64) {
        if thread::threadIdx_x() == 0 { unsafe { *remaining -= 1; } }
    }

    /// The same probe loop in one CTA: `phases` block barriers per round.
    #[kernel]
    pub fn persistent(remaining: *mut u64, phases: u32, counter: *mut u64) {
        unsafe {
            loop {
                let mut p = 0;
                while p < phases {
                    if thread::threadIdx_x() == 0 { *counter += 1; }
                    thread::sync_threads();
                    p += 1;
                }
                if thread::threadIdx_x() == 0 { *remaining -= 1; }
                thread::sync_threads();
                if core::ptr::read_volatile(remaining) == 0 { break; }
                thread::sync_threads();
            }
        }
    }
}

const BAG: usize = 0;
const RUN: usize = 1;
const SCRATCH: usize = 2;
// Words: retry flags, merge flag, source count.
const MERGE: usize = 0;
const RETRY: usize = 1;
const SOURCES: usize = 2;

/// Device state of one reachability SCC, at stable addresses.
struct Closure {
    pool: Arc<Pool>,
    slab: Slab,
    records: Buffer<Counted>,
    slot: Buffer<Relation>,
    table: Buffer<RunTable<u64>>,
    words: Buffer<u64>,
    error: Buffer<ErrorRecord>,
    sources: Buffer<u64>,
    bag: Buffer<u64>,
    graph: SccGraph,
    _edges: (Buffer<u32>, Buffer<u32>),
    // The graph's kernels belong to these modules: keep them loaded.
    _modules: (Control, test_kernels::LoadedModule),
}

struct Outcome {
    error: ErrorRecord,
    slot: Relation,
    full: Vec<u64>,
    runs: usize,
    bag_capacity: u64,
    allocations: u64,
}

fn launch_1d(n: u32) -> LaunchConfig { LaunchConfig { grid_dim: (n, 1, 1), block_dim: (128, 1, 1), shared_mem_bytes: 0 } }

impl Closure {
    fn new(nodes: usize, edges: &[(u32, u32)], max_sources: usize, bag_rows: usize, slab_bytes: usize) -> Result<Self> {
        let pool = thread_pool()?;
        let mut offsets = vec![0u32; nodes + 1];
        for &(a, _) in edges { offsets[a as usize + 1] += 1; }
        for v in 0..nodes { offsets[v + 1] += offsets[v]; }
        let mut fill = offsets.clone();
        let mut targets = vec![0u32; edges.len().max(1)];
        for &(a, b) in edges { targets[fill[a as usize] as usize] = b; fill[a as usize] += 1; }
        let offsets = Buffer::from_host(pool.clone(), &offsets)?;
        let targets = Buffer::from_host(pool.clone(), &targets)?;
        let control = Control::load(&pool)?;
        let test = test_kernels::load(pool.context())?;
        let slab = Slab::reserve(&pool, slab_bytes)?;
        let records = Buffer::<Counted>::zeroed(pool.clone(), 3)?;
        let slot = Buffer::<Relation>::zeroed(pool.clone(), 1)?;
        let table = Buffer::from_host(pool.clone(), &[RunTable::<u64>::empty()])?;
        let words = Buffer::<u64>::zeroed(pool.clone(), 3)?;
        // [live error record, exit record]
        let error = Buffer::<ErrorRecord>::zeroed(pool.clone(), 2)?;
        let sources = Buffer::<u64>::zeroed(pool.clone(), max_sources.max(1))?;
        let bag = Buffer::<u64>::zeroed(pool.clone(), bag_rows.max(1))?;
        let r = records.ptr();
        let (bag_rec, w, err) = (r.wrapping_add(BAG), words.ptr(), error.ptr());
        let p = Publication {
            slot: slot.ptr(), table: table.ptr(), run: r.wrapping_add(RUN), scratch: r.wrapping_add(SCRATCH),
            merge: w.wrapping_add(MERGE), ratio: 2, id: 7,
        };
        let live = slot.ptr().cast::<u8>().wrapping_add(std::mem::offset_of!(Relation, live)).cast::<u64>().cast_const();
        let delta = slot.ptr().cast_const();
        let retry = w.wrapping_add(RETRY);
        let row = size_of::<u64>() as u64;
        let (sources_ptr, count) = (sources.ptr().cast_const(), w.wrapping_add(SOURCES).cast_const());
        let (off, tgt) = (offsets.ptr().cast_const(), targets.ptr().cast_const());
        // SAFETY: every captured address is a buffer owned by the returned
        // closure, which keeps the kernel modules and the graph together.
        let graph = SccGraph::build(&pool, 3, |root| unsafe {
            control.bag_reset(root.stream(), bag_rec, 1)?;
            let seed = |s: &Scope<'_>| -> Result<()> { Ok(test.seed(s.stream(), launch_1d(4), sources_ptr, count, bag_rec)?) };
            let expand = |s: &Scope<'_>| -> Result<()> { Ok(test.expand(s.stream(), launch_1d(4), delta, off, tgt, bag_rec)?) };
            // Device writer cut: validate, then replay only on a miss.
            let cut = |s: &Scope<'_>, writer: &dyn Fn(&Scope<'_>) -> Result<()>| -> Result<()> {
                control.bag_validate(s.stream(), bag_rec, &slab, err, retry, row, 7, false)?;
                let missed = s.condition()?;
                s.set(&missed, retry, std::ptr::null(), err)?;
                s.when(&missed, |again| {
                    writer(again)?;
                    control.bag_validate(again.stream(), bag_rec, &slab, err, retry, row, 7, true)
                })
            };
            seed(root)?;
            cut(root, &seed)?;
            control.admit_publish::<u64>(root, bag_rec.cast_const(), &p, &slab, err)?;
            let rounds = root.condition()?;
            root.set(&rounds, live, std::ptr::null(), err)?;
            root.while_loop(&rounds, |body| {
                control.bag_reset(body.stream(), bag_rec, 1)?;
                // GPU-EmptyInputSkip on the device.
                let nonempty = body.condition()?;
                body.set(&nonempty, live, std::ptr::null(), err)?;
                body.when(&nonempty, |s| expand(s))?;
                cut(body, &expand)?;
                control.admit_publish::<u64>(body, bag_rec.cast_const(), &p, &slab, err)?;
                body.set(&rounds, live, std::ptr::null(), err)
            })?;
            control.seal(root.stream(), err, err.wrapping_add(1))
        })?;
        Ok(Self { pool, slab, records, slot, table, words, error, sources, bag, _edges: (offsets, targets), graph, _modules: (control, test) })
    }

    /// Host setup before entry, one launch, then exactly one completion wait.
    fn run(&self, sources: &[u64]) -> Result<Outcome> {
        assert!(sources.len() <= self.sources.len());
        unsafe {
            self.slab.rewind()?;
            let mut bag = Counted::default();
            bag.lease = Lease { base: self.bag.cu_deviceptr(), capacity: self.bag.len() as u64, page_rows: 0, layout: 1 };
            self.records.write_async(&[bag, Counted::default(), Counted::default()])?;
            self.slot.write_async(&[Relation::default()])?;
            self.table.write_async(&[RunTable::empty()])?;
            self.words.write_async(&[0, 0, sources.len() as u64])?;
            self.error.write_async(&[ErrorRecord::default(); 2])?;
            if !sources.is_empty() { self.sources.write_async(sources)?; }
        }
        self.pool.stream().synchronize()?;
        let scc = SccRange::enter(900);
        self.graph.launch(self.pool.stream())?;
        scc.finish();
        let [live_error, error] = self.error.to_host()?[..] else { unreachable!() };
        assert_eq!(live_error, error, "the seal published the final error record");
        let slot = self.slot.to_host()?[0];
        let table = self.table.to_host()?[0];
        let bag = self.records.to_host()?[BAG];
        let allocations = self.slab.state_host()?.allocations;
        let mut full = Vec::new();
        for (base, len) in table.runs() {
            let mut keys = vec![0u64; len];
            unsafe {
                cuda_core::simt::memory::memcpy_dtoh_async(keys.as_mut_ptr(), base, len * 8, self.pool.stream().cu_stream())?;
            }
            self.pool.stream().synchronize()?;
            assert!(keys.windows(2).all(|w| w[0] < w[1]), "each committed run is sorted unique");
            full.extend(keys);
        }
        full.sort_unstable();
        Ok(Outcome { error, slot, full, runs: table.count as usize, bag_capacity: bag.lease.capacity, allocations })
    }
}

impl Slab {
    fn state_host(&self) -> Result<SlabState> { Ok(self.state.to_host()?[0]) }
}

/// CPU oracle: reachable set and the number of nonempty-delta rounds.
fn oracle(nodes: usize, edges: &[(u32, u32)], sources: &[u64]) -> (Vec<u64>, u64) {
    let mut full: BTreeSet<u64> = sources.iter().copied().collect();
    let mut delta: Vec<u64> = full.iter().copied().collect();
    let mut rounds = 0;
    while !delta.is_empty() {
        rounds += 1;
        let mut next = BTreeSet::new();
        for &v in &delta {
            for &(a, b) in edges { if a as u64 == v && !full.contains(&(b as u64)) { next.insert(b as u64); } }
        }
        full.extend(next.iter().copied());
        delta = next.into_iter().collect();
        assert!(delta.iter().all(|&v| (v as usize) < nodes));
    }
    (full.into_iter().collect(), rounds)
}

fn check(c: &Closure, nodes: usize, edges: &[(u32, u32)], sources: &[u64]) -> Result<Outcome> {
    let out = c.run(sources)?;
    let (full, rounds) = oracle(nodes, edges, sources);
    assert_eq!(out.error, ErrorRecord::default());
    assert_eq!(out.full, full);
    // Seed install + one install per WHILE pass; the last delta is empty.
    assert_eq!((out.slot.generation, out.slot.live, out.slot.status), (rounds + 1, 0, 0));
    assert!(out.runs <= 64);
    Ok(out)
}

fn chain(n: u32) -> Vec<(u32, u32)> { (0..n - 1).map(|i| (i, i + 1)).collect() }

#[test]
fn resident_closure_runs_seed_rounds_retries_and_merges_in_one_launch() -> Result<()> {
    // A binary tree plus back edges: wide rounds, duplicates and a cycle.
    let nodes = 600usize;
    let mut edges = Vec::new();
    for v in 0..nodes as u32 {
        for child in [2 * v + 1, 2 * v + 2] { if (child as usize) < nodes { edges.push((v, child)); } }
        if v > 0 { edges.push((v, (v - 1) / 2)); }
    }
    // A one-row bag forces a miss and an exact device retry in most rounds.
    let c = Closure::new(nodes, &edges, 8, 1, 64 << 20)?;
    let out = check(&c, nodes, &edges, &[0])?;
    assert!(out.bag_capacity > 1, "the cut grew the bag lease on device");
    assert!(out.runs < 20, "ratio-law merges keep the run table short: {}", out.runs);
    // Duplicates-only seed, then a seed inside the reached set: same graph exec.
    check(&c, nodes, &edges, &[5, 5, 5])?;
    check(&c, nodes, &edges, &[599, 3, 599])?;
    Ok(())
}

#[test]
fn resident_closure_zero_rounds_and_long_chain() -> Result<()> {
    let edges = chain(300);
    let c = Closure::new(300, &edges, 4, 4, 64 << 20)?;
    // Zero work: the seed admits nothing, the WHILE body never runs.
    let out = check(&c, 300, &edges, &[])?;
    assert_eq!((out.full.len(), out.runs, out.slot.generation), (0, 0, 1));
    // 300 one-row rounds: many publications, merges by the ratio law.
    let out = check(&c, 300, &edges, &[0])?;
    assert!(out.allocations >= 300);
    Ok(())
}

#[test]
fn resident_closure_fatal_slab_exhaustion_keeps_last_committed_generation() -> Result<()> {
    let edges = chain(4000);
    // Tiny slab: an early round cannot reserve its run or retry lease.
    let c = Closure::new(4000, &edges, 1, 1, 16 << 10)?;
    let out = c.run(&[0])?;
    assert_eq!(out.error.code, Failure::NoCapacity as u32);
    assert_eq!(out.error.relation, 7);
    // The WHILE stopped; FULL is a proper chain prefix and the slot still
    // holds its last committed (nonfailed) generation.
    let n = out.full.len() as u64;
    assert!(n > 0 && n < 4000);
    assert_eq!(out.full, (0..n).collect::<Vec<_>>());
    assert_eq!((out.slot.status, out.slot.generation), (0, n));
    // The same exec recovers when the input fits its slab.
    check(&c, 4000, &edges, &[3990])?;
    Ok(())
}

/// Device fixed costs on this toolkit (R11Stage6 §2). Timing hold only:
/// `--ignored --exact resident::tests::resident_fixed_costs --nocapture`.
#[test]
#[ignore]
fn resident_fixed_costs() -> Result<()> {
    let pool = thread_pool()?;
    let test = test_kernels::load(pool.context())?;
    let words = Buffer::<u64>::zeroed(pool.clone(), 8)?;
    let (remaining, counter, yes, no) = (words.ptr(), words.ptr().wrapping_add(1), words.ptr().wrapping_add(2), words.ptr().wrapping_add(3));
    let narrow = LaunchConfig { grid_dim: (1, 1, 1), block_dim: (32, 1, 1), shared_mem_bytes: 0 };
    let wide = LaunchConfig { grid_dim: (284, 1, 1), block_dim: (256, 1, 1), shared_mem_bytes: 0 };
    let context = pool.context();
    let (e0, e1) = (context.new_event(Some(0))?, context.new_event(Some(0))?);
    let stream = pool.stream();
    let reps = 15;
    // Median device microseconds of `submit` with `rounds` remaining.
    let time = |rounds: u64, submit: &dyn Fn() -> Result<()>| -> Result<f64> {
        let mut samples = Vec::new();
        for _ in 0..reps {
            unsafe { words.write_async(&[rounds, 0, 1, 0, 0, 0, 0, 0])?; }
            e0.record(stream)?;
            submit()?;
            e1.record(stream)?;
            stream.synchronize()?;
            samples.push(e0.elapsed_ms(&e1)? as f64 * 1e3);
        }
        samples.sort_by(f64::total_cmp);
        Ok(samples[reps / 2])
    };
    // SAFETY: every launch addresses `words`, alive for the whole test.
    unsafe {
    let slope = |build: &dyn Fn(&Scope<'_>) -> Result<()>| -> Result<(f64, f64)> {
        let graph = SccGraph::build(&pool, 3, |root| {
            let c = root.condition()?;
            root.set(&c, remaining.cast_const(), std::ptr::null(), std::ptr::null())?;
            root.while_loop(&c, |body| {
                build(body)?;
                test.step(body.stream(), narrow, remaining)?;
                body.set(&c, remaining.cast_const(), std::ptr::null(), std::ptr::null())
            })
        })?;
        let (one, many) = (time(1, &|| graph.launch(stream))?, time(1001, &|| graph.launch(stream))?);
        Ok(((many - one) / 1000.0, one))
    };
    println!("COST\tarm\tper_round_us\tone_round_us");
    for k in [0usize, 1, 3, 7, 15] {
        let (per, one) = slope(&|b| { for _ in 0..k { test.tick(b.stream(), narrow, counter)?; } Ok(()) })?;
        println!("COST\twhile_narrow_nodes={}\t{per:.3}\t{one:.3}", k + 2);
    }
    for k in [1usize, 3, 7] {
        let (per, one) = slope(&|b| { for _ in 0..k { test.tick(b.stream(), wide, counter)?; } Ok(()) })?;
        println!("COST\twhile_wide284_nodes={}+2\t{per:.3}\t{one:.3}", k);
    }
    for (taken, m) in [(true, 1usize), (true, 4), (false, 1), (false, 4)] {
        let flag = if taken { yes } else { no }.cast_const();
        let (per, one) = slope(&|b| {
            for _ in 0..m {
                let c = b.condition()?;
                b.set(&c, flag, std::ptr::null(), std::ptr::null())?;
                b.when(&c, |s| Ok(test.tick(s.stream(), narrow, counter)?))?;
            }
            Ok(())
        })?;
        println!("COST\twhile_if_{}_x{m}\t{per:.3}\t{one:.3}", if taken { "taken" } else { "skipped" });
    }
    for phases in [2u32, 4, 8, 16] {
        let run = |rounds| time(rounds, &|| Ok(test.persistent(stream, narrow, remaining, phases, counter)?));
        let (one, many) = (run(1)?, run(1001)?);
        println!("COST\tpersistent_1cta_phases={phases}\t{:.3}\t{one:.3}", (many - one) / 1000.0);
    }
    // The persistent loop as one node of a graph (the narrow-tail path).
    let graph = SccGraph::build(&pool, 1, |root| Ok(test.persistent(root.stream(), narrow, remaining, 4, counter)?))?;
    let (one, many) = (time(1, &|| graph.launch(stream))?, time(1001, &|| graph.launch(stream))?);
    println!("COST\tgraph_persistent_node_phases=4\t{:.3}\t{one:.3}", (many - one) / 1000.0);
    // Today's host round: k launches, an 8-byte D2H and a stream wait per round.
    for k in [1usize, 3, 7] {
        let host = |rounds: u64| time(rounds, &|| {
            loop {
                for _ in 0..k { test.tick(stream, narrow, counter)?; }
                test.step(stream, narrow, remaining)?;
                if words.to_host_prefix(1)?[0] == 0 { return Ok(()); }
            }
        });
        let (one, many) = (host(1)?, host(201)?);
        println!("COST\thost_round_launches={}+d2h\t{:.3}\t{one:.3}", k + 1, (many - one) / 200.0);
    }
    }
    Ok(())
}

/// A body that fails inside a conditional, after joining a second (pool)
/// stream into the capture, must return the capture error, not crash the
/// process in graph destruction (R11Counted4 segv-gdb, counted-launch test).
#[test]
fn failed_nested_capture_reports_instead_of_crashing() -> Result<()> {
    let pool = thread_pool()?;
    let flag = Buffer::from_host(pool.clone(), &[1u64])?;
    let error = SccGraph::build(&pool, 1, |scope| {
        let condition = scope.condition()?;
        scope.set(&condition, flag.ptr(), std::ptr::null(), std::ptr::null())?;
        scope.when(&condition, |body| {
            let fork = pool.context().new_event(None)?;
            fork.record(body.stream())?;
            pool.stream().wait(&fork)?;
            Err("injected body failure".into())
        })
    }).err().ok_or("a failed body must not build")?;
    assert!(error.to_string().contains("capture failed"), "{error}");
    Ok(())
}
