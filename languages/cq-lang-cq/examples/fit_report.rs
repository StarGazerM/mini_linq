//! Fit report over observed CQ payloads (`cargo xtask certify` writes the
//! checked CQ of every case as `cq.tokens`, or `cq.<i>.tokens` per queue).
//!
//! ```text
//! cargo run -p cq-lang-cq --example fit_report -- [--sources DIR] DIRECTORY...
//! ```
//!
//! With `--sources`, a program whose source `<program>.rs` under DIR wraps its
//! query in `aggregate! { by (..); m = f(c); .. }` also reports those measures,
//! which fold the answer rows outside CQ.
//!
//! Prints one TSV line per aggregate and per failing expression:
//! `program queue N site kind semantics verdict rule detail`, then the
//! failing programs. The report is consumed by no printer.
use std::path::{Path, PathBuf};

fn payloads(directory: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            payloads(&path, found);
        } else if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("cq.") && name.ends_with(".tokens"))
        {
            found.push(path);
        }
    }
}

/// The `aggregate!` measures written in `<program>.rs` under `sources`.
fn measures(sources: Option<&Path>, program: &str) -> Vec<cq_lang_cq::fit::Measure> {
    use cq_syntax::algebra::AggregateKind;
    let Some(sources) = sources else {
        return Vec::new();
    };
    let stem = program.split('/').next().unwrap_or(program);
    let mut files = Vec::new();
    fn walk(directory: &Path, name: &str, files: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, name, files);
            } else if path.file_name().is_some_and(|file| file == name) {
                files.push(path);
            }
        }
    }
    walk(sources, &format!("{stem}.rs"), &mut files);
    let Some(text) = files
        .first()
        .and_then(|path| std::fs::read_to_string(path).ok())
    else {
        return Vec::new();
    };
    let Some(start) = text.find("aggregate! {") else {
        return Vec::new();
    };
    let header = &text[start + "aggregate! {".len()..];
    let header = &header[..header.find("struct").unwrap_or(header.len())];
    header
        .split(';')
        .filter_map(|item| {
            let (name, fold) = item.split_once('=')?;
            let (kind, column) = fold.trim().split_once('(')?;
            let kind = match kind.trim() {
                "count" => AggregateKind::Count,
                "sum" => AggregateKind::Sum,
                "min" => AggregateKind::Min,
                "max" => AggregateKind::Max,
                _ => return None,
            };
            let column = column.trim_end().trim_end_matches(')').trim();
            Some(cq_lang_cq::fit::Measure {
                name: name.trim().to_owned(),
                kind,
                column: (!column.is_empty()).then(|| column.to_owned()),
            })
        })
        .collect()
}

fn main() {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let sources = arguments
        .iter()
        .position(|argument| argument == "--sources")
        .map(|index| {
            arguments.remove(index);
            PathBuf::from(arguments.remove(index))
        });
    let roots: Vec<PathBuf> = arguments.into_iter().map(PathBuf::from).collect();
    println!("program\tqueue\tN\tsite\tkind\tsemantics\tverdict\trule\tdetail");
    let mut failing = Vec::new();
    let mut programs = 0;
    for root in &roots {
        let mut found = Vec::new();
        payloads(root, &mut found);
        for path in found {
            programs += 1;
            let program = path
                .parent()
                .unwrap()
                .strip_prefix(root)
                .unwrap_or(path.parent().unwrap())
                .display()
                .to_string();
            let queue = path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .trim_start_matches("cq")
                .trim_matches('.')
                .trim_end_matches("tokens")
                .trim_matches('.')
                .to_owned();
            let queue = if queue.is_empty() {
                "0".to_owned()
            } else {
                queue
            };
            let text = std::fs::read_to_string(&path).unwrap();
            let measures = measures(sources.as_deref(), &program);
            let report = syn::parse_str::<cq_lang_cq::Program>(&text)
                .and_then(|program| cq_lang_cq::fit::check_with_measures(&program, &measures));
            let report = match report {
                Ok(report) => report,
                Err(error) => {
                    println!("{program}\t{queue}\t-\t-\t-\t-\tunchecked\t-\t{error}");
                    failing.push(format!("{program} (unchecked: {error})"));
                    continue;
                }
            };
            let n = report.valuations.map_or("⊤".to_owned(), |n| n.to_string());
            for aggregate in &report.aggregates {
                let failure = report
                    .failures
                    .iter()
                    .find(|failure| failure.site == aggregate.name);
                let (verdict, rule, detail) = match failure {
                    Some(failure) => ("fail", failure.rule.to_string(), failure.detail.clone()),
                    None => (
                        "fit",
                        "-".to_owned(),
                        aggregate
                            .result
                            .map_or(String::new(), |result| format!("result {result}")),
                    ),
                };
                println!(
                    "{program}\t{queue}\t{n}\t{} = {}\t{}: {}\t{}\t{verdict}\t{rule}\t{detail}",
                    aggregate.name,
                    aggregate.source,
                    aggregate.kind,
                    aggregate.ty,
                    aggregate.semantics
                );
            }
            let names: Vec<_> = report
                .aggregates
                .iter()
                .map(|aggregate| aggregate.name.as_str())
                .collect();
            for failure in report
                .failures
                .iter()
                .filter(|failure| !names.contains(&failure.site.as_str()))
            {
                println!(
                    "{program}\t{queue}\t{n}\t{}\texpression\t-\tfail\t{}\t{}",
                    failure.site, failure.rule, failure.detail
                );
            }
            if !report.failures.is_empty() {
                let sites: Vec<_> = report
                    .failures
                    .iter()
                    .map(|failure| format!("{} {}", failure.rule, failure.site))
                    .collect();
                failing.push(format!(
                    "{program}#{queue}: {}; N = {n} via [{}]",
                    sites.join(", "),
                    report.derivation.join("; ")
                ));
            }
        }
    }
    println!();
    println!("{} of {programs} payloads fail a fit rule:", failing.len());
    for line in failing {
        println!("  {line}");
    }
}
