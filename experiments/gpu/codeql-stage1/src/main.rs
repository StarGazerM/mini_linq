//! `codeql-stage1-gpu ENCODED_DIR [--reps N] [--no-compare]`: evaluate CodeQL data-flow Stage 1
//! for every configuration on the GPU, `N` times in one process (default 1), and compare the
//! first evaluation's outputs with CodeQL's tuples. Set `GPU_DATALOG_PHASES=1` for the
//! synchronized `phase setup|fixpoint|output` records (fixpoint = resident device time).
use datalog_codeql_stage1 as s1;
use std::{path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: codeql-stage1-gpu ENCODED_DIR [--reps N] [--no-compare]";
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(args.next().ok_or(usage)?);
    let (mut reps, mut compare) = (1usize, true);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--reps") => reps = args.next().and_then(|a| a.into_string().ok()).ok_or(usage)?.parse()?,
            Some("--no-compare") => compare = false,
            _ => return Err(format!("unknown argument {arg:?}; {usage}").into()),
        }
    }
    let start = Instant::now();
    let facts = s1::Facts::load(&dir).map_err(|e| e.to_string())?;
    println!("load_seconds\t{:.3}", start.elapsed().as_secs_f64());
    let total: usize = facts.sizes().iter().map(|(_, n)| n).sum();
    println!("input_rows\t{total}");
    let _pool = gpu_datalog_runtime::thread_pool()?;
    for rep in 0..reps {
        let input = facts.clone();
        let start = Instant::now();
        let results = codeql_stage1_gpu::engine::evaluate(input);
        println!("rep\t{rep}\tgpu_evaluation_seconds\t{:.6}", start.elapsed().as_secs_f64());
        if rep == 0 {
            let rows: usize = results.relations.iter().map(|(_, a, f)| f.len() / a).sum();
            println!("output_rows\t{rows}");
            if compare {
                let comparisons = s1::compare(&results, &dir).map_err(|e| e.to_string())?;
                let mut exact = 0;
                for c in &comparisons {
                    exact += usize::from(c.exact());
                    println!("compare\t{}\t{}\t{}\t{:016x}\t{:016x}\tmissing={}\textra={}\t{}", c.name, c.ours,
                        c.codeql, c.ours_digest, c.codeql_digest, c.missing, c.extra,
                        if c.exact() { "EXACT" } else { "DIFF" });
                }
                println!("exact\t{exact}/{}", comparisons.len());
            }
        }
    }
    Ok(())
}
