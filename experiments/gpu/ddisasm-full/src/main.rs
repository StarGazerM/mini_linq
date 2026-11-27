//! `ddisasm-full-gpu FACTS_DIR MEM_FACTS [--out DIR]`: evaluate the full
//! extraction with the GPU pipeline and write the 37 outputs as Souffle TSV
//! (compare with `features/datalog/ddisasm-full/compare.py`).
use datalog_ddisasm_full as full;
use std::{path::PathBuf, time::Instant};

fn main() -> full::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: ddisasm-full-gpu FACTS_DIR MEM_FACTS [--out DIR]";
    let facts_dir = PathBuf::from(args.next().ok_or(usage)?);
    let memory = PathBuf::from(args.next().ok_or(usage)?);
    let mut out = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--out") => out = Some(PathBuf::from(args.next().ok_or(usage)?)),
            _ => return Err(format!("unknown argument {arg:?}; {usage}").into()),
        }
    }
    let mut interner = full::Interner::default();
    let consts = full::Consts::new(&mut interner);
    let start = Instant::now();
    let facts = full::load(&facts_dir, &memory, &mut interner)?;
    println!("load_seconds\t{:.3}", start.elapsed().as_secs_f64());
    let _pool = gpu_datalog_runtime::thread_pool().map_err(|e| format!("{e:?}"))?;
    let start = Instant::now();
    let results = ddisasm_full_gpu::engine::evaluate(facts, consts);
    println!("gpu_evaluation_seconds\t{:.3}", start.elapsed().as_secs_f64());
    for (name, count) in results.counts() {
        println!("count\t{name}\t{count}");
    }
    if let Some(dir) = out {
        std::fs::create_dir_all(&dir)?;
        results.write(&dir, &interner)?;
    }
    Ok(())
}
