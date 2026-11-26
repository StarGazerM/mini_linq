//! `polonius-gpu DATA [--gpu-only] [--digests REFERENCE.tsv] [--write-digests OUT.tsv]`
//!
//! Default mode also evaluates `polonius-mini` and compares all 22 complete
//! IDB tuple sets. `--gpu-only` skips it, so a timeout bounds the GPU run
//! alone; `--digests` checks the GPU results against a reference digest file.
use polonius_shared::{Facts, check_digests, read_digests, write_digests};
use std::{path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let directory = PathBuf::from(args.next().ok_or(
        "usage: polonius-gpu DATA [--gpu-only] [--digests REFERENCE.tsv] [--write-digests OUT.tsv]",
    )?);
    let mut gpu_only = false;
    let mut reference = None;
    let mut output = None;
    while let Some(arg) = args.next() {
        if arg == "--gpu-only" {
            gpu_only = true;
        } else if arg == "--digests" {
            reference = Some(PathBuf::from(args.next().ok_or("missing --digests path")?));
        } else if arg == "--write-digests" {
            output = Some(PathBuf::from(args.next().ok_or("missing --write-digests path")?));
        } else {
            return Err(format!("unknown argument {arg:?}").into());
        }
    }
    let start = Instant::now();
    let facts = Facts::load(&directory)?;
    println!("dataset\t{}", directory.display());
    println!("load_seconds\t{:.6}", start.elapsed().as_secs_f64());
    println!("edb_rows\t{}", facts.rows());
    let mini_facts = (!gpu_only).then(|| facts.clone());
    // CUDA context creation is outside the evaluation time; upload, layout
    // construction, fixpoint, download and output collection are inside.
    let _pool = gpu_datalog_runtime::thread_pool()?;
    let start = Instant::now();
    let mut actual = polonius_gpu::run(facts);
    let gpu_elapsed = start.elapsed();
    println!("gpu_evaluation_seconds\t{:.6}", gpu_elapsed.as_secs_f64());
    println!(
        "timing_scope\tGPU includes upload, layout construction, fixpoint, download; excludes fact loading, CUDA context creation and checks; GPU_DATALOG_PHASES=1 splits setup/fixpoint/output"
    );
    let duplicates = actual.normalize();
    if !duplicates.is_empty() {
        return Err(format!("GPU output relations with duplicate rows: {duplicates:?}").into());
    }
    let digests = actual.digests();
    for digest in &digests {
        println!("{}\t{}\t{}", digest.relation, digest.count, digest.sha256);
    }
    if let Some(path) = output {
        write_digests(&path, &digests)?;
    }
    if let Some(path) = reference {
        let compared = check_digests(&digests, &read_digests(&path)?)
            .map_err(|error| format!("GPU digest mismatch against {}:\n{error}", path.display()))?;
        println!("digest_comparison\texact: {compared} relations equal {}", path.display());
    }
    if let Some(facts) = mini_facts {
        let start = Instant::now();
        let mut expected = polonius_mini::run(facts);
        println!("mini_evaluation_seconds\t{:.6}", start.elapsed().as_secs_f64());
        expected
            .compare(&mut actual)
            .map_err(|error| format!("GPU versus mini exact comparison failed:\n{error}"))?;
        println!("comparison\texact full-tuple sets, all 22 outputs versus polonius-mini");
    } else {
        println!("comparison\tmini skipped (--gpu-only)");
    }
    Ok(())
}
