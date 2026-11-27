//! `ddisasm-full FACTS_DIR MEM_FACTS [--out DIR] [--engine par|seq]`
//!
//! Loads the 99 Souffle `.facts` inputs and the memory image, evaluates the
//! full extraction on the CPU and writes the 37 outputs as Souffle TSV.
//! Thread count for `par`: `RAYON_NUM_THREADS`.
use datalog_ddisasm_full as full;
use std::{path::PathBuf, time::Instant};

fn main() -> full::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: ddisasm-full FACTS_DIR MEM_FACTS [--out DIR] [--engine par|seq]";
    let facts_dir = PathBuf::from(args.next().ok_or(usage)?);
    let memory = PathBuf::from(args.next().ok_or(usage)?);
    let (mut out, mut engine) = (None, String::from(if cfg!(feature = "par") { "par" } else { "seq" }));
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--out") => out = Some(PathBuf::from(args.next().ok_or(usage)?)),
            Some("--engine") => engine = args.next().and_then(|e| e.into_string().ok()).ok_or(usage)?,
            _ => return Err(format!("unknown argument {arg:?}; {usage}").into()),
        }
    }
    let mut interner = full::Interner::default();
    let consts = full::Consts::new(&mut interner);
    let start = Instant::now();
    let facts = full::load(&facts_dir, &memory, &mut interner)?;
    println!("load_seconds\t{:.3}", start.elapsed().as_secs_f64());
    println!("symbols\t{}", interner.len());
    println!("mem_rows\t{}", facts.r_mem.len());
    println!("reg_jump_rows\t{}", facts.r_reg_jump.len());
    let start = Instant::now();
    let results = match engine.as_str() {
        #[cfg(feature = "par")]
        "par" => full::engine::run_par(facts, consts),
        #[cfg(feature = "seq")]
        "seq" => full::engine::run_seq(facts, consts),
        other => return Err(format!("engine {other} not compiled in").into()),
    };
    println!("engine\t{engine}");
    println!("evaluation_seconds\t{:.3}", start.elapsed().as_secs_f64());
    for (name, count) in results.counts() {
        println!("count\t{name}\t{count}");
    }
    if let Some(dir) = out {
        let start = Instant::now();
        std::fs::create_dir_all(&dir)?;
        results.write(&dir, &interner)?;
        println!("write_seconds\t{:.3}", start.elapsed().as_secs_f64());
    }
    Ok(())
}
