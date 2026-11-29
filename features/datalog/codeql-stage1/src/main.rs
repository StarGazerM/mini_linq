//! `codeql-stage1 ENCODED_DIR`: evaluate CodeQL data-flow Stage 1 (all configurations) on the
//! CPU (sequential default pipeline) and compare every output with CodeQL's tuples.
//! `codeql-stage1 compare DUMP_DIR ENCODED_DIR`: compare outputs written by
//! `codeql-stage1-gpu --dump DUMP_DIR` with CodeQL's tuples.
//! `codeql-stage1 digest DIR CONFIGS|- REL...`: `digest<TAB>name<TAB>distinct rows<TAB>FNV digest` of the
//! listed relations of an encoded or dump directory; with a CONFIGS file (configuration names, one
//! per line) rows of per-configuration relations (column 0 = configuration) are restricted to those
//! configurations first (`out_notExpectsContent` is configuration-independent). Lets CodeQL's
//! outputs be reduced to digests where they were encoded (CHPC) and compared with a local dump.
use datalog_codeql_stage1 as s1;
use std::{path::PathBuf, time::Instant};

fn main() -> s1::Result<()> {
    let usage = "usage: codeql-stage1 ENCODED_DIR | codeql-stage1 compare DUMP_DIR ENCODED_DIR | codeql-stage1 digest DIR CONFIGS|- REL...";
    let mut args = std::env::args_os().skip(1);
    let first = PathBuf::from(args.next().ok_or(usage)?);
    if first.as_os_str() == "compare" {
        let dump = PathBuf::from(args.next().ok_or(usage)?);
        let dir = PathBuf::from(args.next().ok_or(usage)?);
        let relations = s1::load_dump(&dump)?;
        s1::print_comparisons(&s1::compare(&relations, &dir)?);
        return Ok(());
    }
    if first.as_os_str() == "digest" {
        let dir = PathBuf::from(args.next().ok_or(usage)?);
        let configs = args.next().ok_or(usage)?;
        let keep: Option<std::collections::HashSet<u32>> = if configs == "-" {
            None
        } else {
            let names: std::collections::HashSet<String> =
                std::fs::read_to_string(&configs)?.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect();
            let strings = std::fs::read_to_string(dir.join("strings.tsv"))?;
            Some(strings.lines().filter_map(|l| l.split_once('\t'))
                .filter(|(_, s)| names.contains(*s)).map(|(c, _)| c.parse()).collect::<Result<_, _>>()?)
        };
        let manifest = s1::Manifest::read(&dir)?;
        for rel in args {
            let rel = rel.into_string().map_err(|_| "relation name not UTF-8")?;
            let (arity, mut flat) = manifest.flat(&dir, &rel)?;
            if let Some(keep) = &keep {
                if rel != "out_notExpectsContent" {
                    flat = flat.chunks_exact(arity).filter(|r| keep.contains(&r[0])).flatten().copied().collect();
                }
            }
            let (rows, digest) = s1::canonical(arity, &flat);
            println!("digest\t{rel}\t{}\t{digest:016x}", rows.len());
        }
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
