//! `codeql-stage1 ENCODED_DIR`: evaluate CodeQL data-flow Stage 1 (all configurations) on the
//! CPU (sequential default pipeline) and compare every output with CodeQL's tuples.
use datalog_codeql_stage1 as s1;
use std::{path::PathBuf, time::Instant};

fn main() -> s1::Result<()> {
    let dir = PathBuf::from(std::env::args_os().nth(1).ok_or("usage: codeql-stage1 ENCODED_DIR")?);
    let facts = s1::Facts::load(&dir)?;
    for (name, rows) in facts.sizes() {
        println!("input\t{name}\t{rows}");
    }
    let start = Instant::now();
    let results = s1::engine::run_seq(facts);
    println!("cpu_seq_evaluation_seconds\t{:.6}", start.elapsed().as_secs_f64());
    let mut exact = 0;
    let comparisons = s1::compare(&results, &dir)?;
    for c in &comparisons {
        exact += usize::from(c.exact());
        println!("compare\t{}\t{}\t{}\t{:016x}\t{:016x}\tmissing={}\textra={}\t{}", c.name, c.ours, c.codeql,
            c.ours_digest, c.codeql_digest, c.missing, c.extra, if c.exact() { "EXACT" } else { "DIFF" });
    }
    println!("exact\t{exact}/{}", comparisons.len());
    Ok(())
}
