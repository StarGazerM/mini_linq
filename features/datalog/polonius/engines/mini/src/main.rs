//! `polonius-mini DATA [--driver written|delta-first] [--digests REFERENCE.tsv] [--write-digests OUT.tsv]`
//!
//! Evaluates the corrected Naive program on one body directory and checks
//! every IDB relation against a reference digest file.
use polonius_shared::{Facts, check_digests, read_digests, write_digests};
use std::{path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let directory = PathBuf::from(
        args.next().ok_or(
            "usage: polonius-mini DATA [--driver written|delta-first] [--digests REFERENCE.tsv] [--write-digests OUT.tsv]",
        )?,
    );
    let mut reference = None;
    let mut output = None;
    let mut delta_first = false;
    while let Some(arg) = args.next() {
        if arg == "--digests" {
            reference = Some(PathBuf::from(args.next().ok_or("missing --digests path")?));
        } else if arg == "--write-digests" {
            output = Some(PathBuf::from(args.next().ok_or("missing --write-digests path")?));
        } else if arg == "--driver" {
            delta_first = match args.next().ok_or("missing --driver value")?.to_str() {
                Some("written") => false,
                Some("delta-first") => true,
                other => return Err(format!("unknown driver {other:?}").into()),
            };
        } else {
            return Err(format!("unknown argument {arg:?}").into());
        }
    }
    let start = Instant::now();
    let facts = Facts::load(&directory)?;
    println!("dataset\t{}", directory.display());
    println!("load_seconds\t{:.6}", start.elapsed().as_secs_f64());
    println!("edb_rows\t{}", facts.rows());
    println!("driver\t{}", if delta_first { "delta-first" } else { "written" });
    let start = Instant::now();
    let mut results = if delta_first { polonius_mini::run_delta_first(facts) } else { polonius_mini::run(facts) };
    let elapsed = start.elapsed();
    println!("mini_evaluation_seconds\t{:.6}", elapsed.as_secs_f64());
    println!("vm_hwm_kib\t{}", vm_hwm_kib());
    println!(
        "timing_scope\tinput binding, fixpoint and output collection; excludes fact parsing and digests"
    );
    let duplicates = results.normalize();
    if !duplicates.is_empty() {
        return Err(format!("output relations with duplicate rows: {duplicates:?}").into());
    }
    let digests = results.digests();
    for digest in &digests {
        println!("{}\t{}\t{}", digest.relation, digest.count, digest.sha256);
    }
    if let Some(path) = output {
        write_digests(&path, &digests)?;
    }
    if let Some(path) = reference {
        let compared = check_digests(&digests, &read_digests(&path)?)
            .map_err(|error| format!("digest mismatch against {}:\n{error}", path.display()))?;
        println!("comparison\texact: {compared} relations equal {}", path.display());
    }
    Ok(())
}

fn vm_hwm_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("VmHWM:"))
                .and_then(|value| value.trim().trim_end_matches("kB").trim().parse().ok())
        })
        .unwrap_or(0)
}
