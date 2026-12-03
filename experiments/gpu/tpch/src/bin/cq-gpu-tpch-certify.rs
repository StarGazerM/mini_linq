//! `cq-gpu-tpch-certify OUT [--query NAME]... [--scale sf1|sf10]`
//!
//! The certified-run driver (feature `certificates`, certify/gpu-cert/README.md):
//! runs each accepted advised query once on the GPU with its unchanged
//! production executor and writes the run's certificate to `OUT/<query>/`.
//! `gpucert check OUT/<query>` (certify/gpu-cert) checks it. Writes
//! `OUT/timings.tsv`: per stage, the `execute` and certificate-writing wall
//! times in milliseconds.

use std::fmt::Write as _;
use std::path::PathBuf;

fn main() -> cq_gpu_tpch::manifest::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let mut output = None;
    let mut queries = Vec::new();
    let mut scale = 1;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--query" => queries.push(arguments.next().ok_or("--query requires a name")?),
            "--scale" => {
                scale = match arguments.next().as_deref() {
                    Some("sf1") => 1,
                    Some("sf10") => 10,
                    _ => return Err("--scale requires sf1 or sf10".into()),
                }
            }
            value if value.starts_with('-') => return Err(format!("unknown option: {value}").into()),
            _ if output.is_none() => output = Some(PathBuf::from(argument)),
            _ => return Err("usage: cq-gpu-tpch-certify OUT [--query NAME]... [--scale sf1|sf10]".into()),
        }
    }
    let output = output.ok_or("usage: cq-gpu-tpch-certify OUT [--query NAME]... [--scale sf1|sf10]")?;
    let manifest = cq_gpu_tpch::manifest::Manifest::load(&cq_gpu_tpch::data_root().join(format!("sf{scale}")))?;
    let plans = cq_gpu_tpch::plans()?;
    let mut timings = String::from("query\tstage\texecute_ms\tcertificate_ms\n");
    let mut failed = false;
    for plan in &plans {
        let query = plan["query"].as_str().unwrap();
        if plan["sf"] != scale || plan["mode"] != "advised" || plan["status"] != "accepted" {
            continue;
        }
        if !queries.is_empty() && !queries.iter().any(|name| name == query) {
            continue;
        }
        cq_gpu_tpch::loader::take_load_report();
        match cq_gpu_tpch::certify(query, &manifest, "advised", &output.join(query)) {
            Ok(Some(stages)) => {
                for (stage, (execute, certificate)) in stages.iter().enumerate() {
                    writeln!(timings, "{query}\t{stage}\t{execute:.3}\t{certificate:.3}").unwrap();
                }
                eprintln!("{query}: certificate written ({} stages)", stages.len());
            }
            Ok(None) => return Err(format!("accepted query has no compiled executor: {query}").into()),
            Err(error) => {
                failed = true;
                eprintln!("{query}: certified run failed: {error}");
            }
        }
    }
    std::fs::write(output.join("timings.tsv"), timings)?;
    if failed {
        return Err("a certified run failed; see stderr".into());
    }
    Ok(())
}
