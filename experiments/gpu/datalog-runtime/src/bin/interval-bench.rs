//! Exactness check and cost curve of the interval primitives (`interval.rs`)
//! on `(key:32, lo:32, hi:32)` rows in a u128 word, as theory/opbench.cu:
//! keys from a domain, `lo` uniform in `[0, P)`, length `1..=L`.
//!
//! `interval-bench [sizes...]`: per size, coalesce of `n` sorted candidate
//! rows and difference of the coalesced result against a fixed accepted run
//! (16,384 random intervals, coalesced once). Prints a TSV of medians; every
//! size up to 1M is also checked against a host oracle.
use gpu_datalog_runtime::{interval, Buffer, Packing, Pool, Result, SortedBatch};
use std::time::Instant;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

const POINTS: u64 = 1 << 20;
const LENGTH: u64 = 64;

fn rows(rng: &mut Rng, n: usize, keys: u64) -> Vec<u128> {
    let mut rows: Vec<u128> = (0..n)
        .map(|_| {
            let key = rng.next() % keys;
            let lo = rng.next() % POINTS;
            let hi = lo + 1 + rng.next() % LENGTH;
            (key as u128) << 64 | (lo as u128) << 32 | hi as u128
        })
        .collect();
    rows.sort_unstable();
    rows.dedup();
    rows
}

fn split(row: u128) -> (u64, u64, u64) {
    ((row >> 64) as u64, (row >> 32) as u64 & 0xffff_ffff, row as u64 & 0xffff_ffff)
}
fn join(key: u64, lo: u64, hi: u64) -> u128 {
    (key as u128) << 64 | (lo as u128) << 32 | hi as u128
}

fn coalesce_oracle(rows: &[u128]) -> Vec<u128> {
    let mut out: Vec<(u64, u64, u64)> = Vec::new();
    for &row in rows {
        let (key, lo, hi) = split(row);
        match out.last_mut() {
            Some(last) if last.0 == key && lo <= last.2 => last.2 = last.2.max(hi),
            _ => out.push((key, lo, hi)),
        }
    }
    out.into_iter().map(|(k, l, h)| join(k, l, h)).collect()
}

fn difference_oracle(candidates: &[u128], accepted: &[u128]) -> Vec<u128> {
    let mut out = Vec::new();
    for &row in candidates {
        let (key, lo, hi) = split(row);
        let mut cursor = lo;
        for &other in accepted {
            let (k, a, b) = split(other);
            if k != key || b <= cursor || a >= hi {
                continue;
            }
            if a > cursor {
                out.push(join(key, cursor, a));
            }
            cursor = cursor.max(b);
        }
        if cursor < hi {
            out.push(join(key, cursor, hi));
        }
    }
    out
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn main() -> Result<()> {
    let sizes: Vec<usize> = std::env::args().skip(1).map(|arg| arg.parse()).collect::<Result<_, _>>()?;
    let sizes = if sizes.is_empty() { vec![1_000, 10_000, 100_000, 1_000_000, 10_000_000, 30_000_000] } else { sizes };
    let pool = Pool::new(0, 0, 0)?;
    let shape = interval::IntervalShape::of(&Packing::new(&[32, 32, 32])?)?;
    let mut rng = Rng(0x5eed);
    let accepted_host = coalesce_oracle(&rows(&mut rng, 16_384, 4096));
    let accepted_buffer = Buffer::from_host(pool.clone(), &accepted_host)?;
    let accepted = unsafe { SortedBatch::from_sorted(accepted_buffer, accepted_host.len())? };
    println!("op\tbits\tn\taux\tmedian_us\tmin_us\treps\texact");
    for &n in &sizes {
        let host = rows(&mut rng, n, 4096);
        let input = Buffer::from_host(pool.clone(), &host)?;
        let reps = if n <= 1_000_000 { 200 } else { 20 };
        let check = n <= 1_000_000;
        let mut coalesce_times = Vec::new();
        let mut difference_times = Vec::new();
        let mut exact = (true, true);
        for rep in 0..reps {
            pool.stream().synchronize()?;
            let started = Instant::now();
            // SAFETY: host-sorted, well-formed rows uploaded synchronously on this pool.
            let coalesced = unsafe { interval::coalesce(&pool, shape, &input, host.len())? };
            pool.stream().synchronize()?;
            coalesce_times.push(started.elapsed().as_secs_f64() * 1e6);
            let started = Instant::now();
            // SAFETY: both sides coalesced; the accepted run is host-coalesced.
            let fresh = unsafe { interval::difference(&pool, shape, coalesced.clone(), std::slice::from_ref(&accepted))? };
            pool.stream().synchronize()?;
            difference_times.push(started.elapsed().as_secs_f64() * 1e6);
            if check && rep == 0 {
                let expected = coalesce_oracle(&host);
                let actual = coalesced.buffer().to_host_prefix(coalesced.len())?;
                exact.0 = actual == expected;
                let expected = difference_oracle(&expected, &accepted_host);
                let actual = fresh.buffer().to_host_prefix(fresh.len())?;
                exact.1 = actual == expected;
            }
        }
        let report = |op: &str, aux: usize, times: Vec<f64>, ok: bool| {
            let min = times.iter().copied().fold(f64::INFINITY, f64::min);
            let exact = if check { if ok { "yes" } else { "NO" } } else { "-" };
            println!("{op}\t96\t{}\t{aux}\t{:.3}\t{:.3}\t{}\t{exact}", host.len(), median(times), min, reps);
        };
        report("coalesce", 0, coalesce_times, exact.0);
        report("idiff", accepted_host.len(), difference_times, exact.1);
        if check && !(exact.0 && exact.1) {
            return Err(format!("interval primitives differ from the oracle at n = {n}").into());
        }
    }
    Ok(())
}
