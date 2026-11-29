//! `codeql-ssa ENCODED_DIR`: evaluate the C/C++ dataflow SSA core on the CPU (sequential default
//! pipeline) and compare every output with CodeQL's tuples.
//! `codeql-ssa compare DUMP_DIR ENCODED_DIR`: compare outputs written by
//! `codeql-ssa-gpu --dump DUMP_DIR` with CodeQL's tuples.
//! `codeql-ssa digest DIR REL...`: `digest<TAB>name<TAB>distinct rows<TAB>FNV digest` of the listed
//! relations of an encoded or dump directory (CodeQL's outputs reduced where they were encoded).
use datalog_codeql_ssa as ssa;
use std::{path::PathBuf, time::Instant};

fn main() -> ssa::Result<()> {
    let usage = "usage: codeql-ssa ENCODED_DIR | codeql-ssa compare DUMP_DIR ENCODED_DIR | codeql-ssa digest DIR REL...";
    let mut args = std::env::args_os().skip(1);
    let first = PathBuf::from(args.next().ok_or(usage)?);
    if first.as_os_str() == "compare" {
        let dump = PathBuf::from(args.next().ok_or(usage)?);
        let dir = PathBuf::from(args.next().ok_or(usage)?);
        let relations = ssa::load_dump(&dump)?;
        ssa::print_comparisons(&ssa::compare(&relations, &dir)?);
        return Ok(());
    }
    if first.as_os_str() == "digest" {
        let dir = PathBuf::from(args.next().ok_or(usage)?);
        let manifest = ssa::Manifest::read(&dir)?;
        for rel in args {
            let rel = rel.into_string().map_err(|_| "relation name not UTF-8")?;
            let (arity, flat) = manifest.flat(&dir, &rel)?;
            let (rows, digest) = ssa::canonical(arity, &flat);
            println!("digest\t{rel}\t{}\t{digest:016x}", rows.len());
        }
        return Ok(());
    }
    let dir = first;
    let facts = ssa::Facts::load(&dir)?;
    for (name, rows) in facts.sizes() {
        println!("input\t{name}\t{rows}");
    }
    let start = Instant::now();
    let results = ssa::engine::run_seq(facts);
    println!("cpu_seq_evaluation_seconds\t{:.6}", start.elapsed().as_secs_f64());
    ssa::print_comparisons(&ssa::compare(&results.relations, &dir)?);
    Ok(())
}
