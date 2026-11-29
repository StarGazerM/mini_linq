//! `codeql-stage1 ENCODED_DIR`: evaluate CodeQL data-flow Stage 1 (all configurations) on the
//! CPU (sequential default pipeline) and compare every output with CodeQL's tuples.
//! `codeql-stage1 compare DUMP_DIR ENCODED_DIR`: compare outputs written by
//! `codeql-stage1-gpu --dump DUMP_DIR` with CodeQL's tuples.
use datalog_codeql_stage1 as s1;
use std::{path::PathBuf, time::Instant};

fn main() -> s1::Result<()> {
    let usage = "usage: codeql-stage1 ENCODED_DIR | codeql-stage1 compare DUMP_DIR ENCODED_DIR";
    let mut args = std::env::args_os().skip(1);
    let first = PathBuf::from(args.next().ok_or(usage)?);
    if first.as_os_str() == "compare" {
        let dump = PathBuf::from(args.next().ok_or(usage)?);
        let dir = PathBuf::from(args.next().ok_or(usage)?);
        let relations = s1::load_dump(&dump)?;
        s1::print_comparisons(&s1::compare(&relations, &dir)?);
        return Ok(());
    }
    let dir = first;
    let facts = s1::Facts::load(&dir)?;
    for (name, rows) in facts.sizes() {
        println!("input\t{name}\t{rows}");
    }
    let start = Instant::now();
    let results = s1::engine::run_seq(facts);
    println!("cpu_seq_evaluation_seconds\t{:.6}", start.elapsed().as_secs_f64());
    s1::print_comparisons(&s1::compare(&results.relations, &dir)?);
    Ok(())
}
