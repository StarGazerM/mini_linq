//! TPC-H-derived measurements over real dbgen projections. This is deliberately
//! separate from the tiny synthetic workload/golden corpus.
pub(crate) mod certify;
mod comparison;
mod compile;
pub(crate) mod profile;
use comparison::normalize_set;
mod data;
pub(crate) use data::certify_existing;

use crate::Result;
use cq_testkit::duckdb::Connection;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

#[derive(Debug, PartialEq, Eq)]
struct Options {
    sf: String,
    runs: usize,
    query: Option<String>,
    /// Exactly the configurations to run (comma-separated on the command line).
    config: Option<Vec<String>>,
    reduction_comparison: bool,
    index_comparison: bool,
    cap_seconds: Option<u64>,
}
impl Options {
    fn parse(arguments: Vec<String>) -> Result<Self> {
        let mut tpch = false;
        let mut sf = None;
        let mut runs = None;
        let mut query = None;
        let mut config = None;
        let mut reduction_comparison = false;
        let mut index_comparison = false;
        let mut cap_seconds = None;
        let mut args = arguments.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--tpch" if !tpch => tpch = true,
                "--reduction-comparison" if !reduction_comparison => reduction_comparison = true,
                "--index-comparison" if !index_comparison => index_comparison = true,
                "--query" if query.is_none() => {
                    query = Some(args.next().ok_or("--query requires a catalog query")?)
                }
                "--config" if config.is_none() => {
                    let names = args.next().ok_or("--config requires configuration names")?;
                    let names: Vec<String> = names.split(',').map(str::to_owned).collect();
                    if names.iter().any(String::is_empty) {
                        return Err("--config requires comma-separated configuration names".into());
                    }
                    config = Some(names);
                }
                "--sf" if sf.is_none() => {
                    sf = Some(args.next().ok_or("--sf requires 0.1, 1 or 10")?)
                }
                "--cap-seconds" if cap_seconds.is_none() => {
                    let seconds = args
                        .next()
                        .ok_or("--cap-seconds requires a positive integer")?
                        .parse::<u64>()?;
                    if seconds == 0 {
                        return Err("--cap-seconds must be positive".into());
                    }
                    cap_seconds = Some(seconds);
                }
                "--runs" if runs.is_none() => {
                    runs = Some(
                        args.next()
                            .ok_or("--runs requires zero (verify only) or a positive odd integer")?
                            .parse::<usize>()?,
                    )
                }
                _ => {
                    return Err(
                        format!("unknown or repeated TPC-H-derived bench option `{arg}`").into(),
                    );
                }
            }
        }
        let sf = sf.ok_or("TPC-H-derived bench requires --sf 0.1|1|10")?;
        if !tpch || !matches!(sf.as_str(), "0.1" | "1" | "10") {
            return Err("TPC-H-derived bench requires --tpch --sf 0.1|1|10".into());
        }
        let runs = runs.unwrap_or(5);
        if runs != 0 && runs % 2 == 0 {
            return Err("--runs must be zero (verify only) or a positive odd integer".into());
        }
        if config.is_some() && reduction_comparison {
            return Err("--config and --reduction-comparison are mutually exclusive".into());
        }
        if index_comparison && (config.is_some() || reduction_comparison) {
            return Err(
                "--index-comparison is mutually exclusive with --config and --reduction-comparison"
                    .into(),
            );
        }
        Ok(Self {
            sf,
            runs,
            query,
            config,
            reduction_comparison,
            index_comparison,
            cap_seconds,
        })
    }
}

struct Query {
    name: String,
    sql: String,
    configs: Vec<String>,
    exports: Vec<(String, String)>,
    built: compile::Built,
}

fn describe(root: &Path, source: &Path, counting: bool) -> Result<Query> {
    describe_with(source, |name| compile::build(root, source, name, counting))
}
fn describe_in(root: &Path, source: &Path, cache: &Path) -> Result<Query> {
    describe_with(source, |name| {
        compile::build_in(root, source, name, cache, true, true)
    })
}
fn describe_with(
    source: &Path,
    build: impl FnOnce(&str) -> Result<compile::Built>,
) -> Result<Query> {
    let name = source
        .file_stem()
        .unwrap()
        .to_str()
        .ok_or("non-UTF8 query filename")?;
    eprintln!("building TPC-H-derived query {name} in release...");
    let built = build(name)?;
    let output = std::process::Command::new(&built.binary)
        .arg("describe")
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "query description failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let value: Value = serde_json::from_slice(&output.stdout)?;
    let declared = value["name"].as_str().ok_or("query has no name")?;
    if declared != name {
        return Err(format!("query {name} declares mismatching name {declared}").into());
    }
    let sql = value["sql"].as_str().ok_or("query has no SQL")?.to_owned();
    let configs = value["configs"]
        .as_array()
        .ok_or("query has no configurations")?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "invalid configuration".into())
        })
        .collect::<Result<Vec<_>>>()?;
    if !configs.iter().any(|v| v == "default") {
        return Err(format!("{name} requires a default configuration").into());
    }
    let exports = value["exports"]
        .as_array()
        .ok_or("query has no exports")?
        .iter()
        .map(|v| {
            Ok((
                v[0].as_str().ok_or("invalid export table")?.to_owned(),
                v[1].as_str().ok_or("invalid export columns")?.to_owned(),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Query {
        name: name.to_owned(),
        sql,
        configs,
        exports,
        built,
    })
}

/// Compile the complete CPU catalog before any data preparation or query execution.
/// Each ordinary timing worker contains every authored configuration, so this
/// covers default and Tasks/par without a second, compile-only query shell.
pub(super) fn compile_all(arguments: Vec<String>) -> Result<()> {
    if !arguments.is_empty() {
        return Err("compile-tpch accepts no options; it builds every catalog kernel".into());
    }
    let root = crate::repository_root();
    for case in cq_workloads::tpch::CASES {
        let source = root.join(
            case.rust_path
                .strip_prefix("workloads/")
                .unwrap_or(case.rust_path),
        );
        // `describe` only reads the compiled worker's metadata; it never loads
        // projections, calls dbgen, or executes any query configuration.
        let query = describe(&root, &source, false)?;
        require_compile_routes(&query.name, &query.configs)?;
        println!("compiled {}: default,par (all authored routes)", query.name);
    }
    println!(
        "compiled all {} CPU TPC-H-derived kernels; no data loaded or queries executed",
        cq_workloads::tpch::CASES.len()
    );
    Ok(())
}

fn require_compile_routes(name: &str, configs: &[String]) -> Result<()> {
    for required in ["default", "par"] {
        if !configs.iter().any(|config| config == required) {
            return Err(format!("{name} requires a {required} configuration for compile-tpch").into());
        }
    }
    Ok(())
}

pub(super) fn run(arguments: Vec<String>) -> Result<()> {
    let options = Options::parse(arguments)?;
    let root = crate::repository_root();
    let bench = root.join("target/bench");
    std::fs::create_dir_all(&bench)?;
    let coverage = cq_workloads::tpch::COVERAGE;
    std::fs::write(bench.join("tpch-coverage.tsv"), coverage)?;
    eprintln!(
        "TPC-H-derived full-query coverage: Q6 and Q19 implemented; exact exclusions for the other 20 are in target/bench/tpch-coverage.tsv"
    );
    let database = data::dbgen(&root, &options.sf)?;
    // Compile all queries before measuring any of them. Build activity must not
    // overlap query timings or change the comparison's CPU contention.
    if let Some(name) = &options.query {
        if !cq_workloads::tpch::CASES
            .iter()
            .any(|case| case.name == name)
        {
            return Err(format!("unknown TPC query {name}").into());
        }
    }
    // Verification only needs the timing worker; measurement adds counters.
    let verify_only = options.runs == 0;
    let mut queries = cq_workloads::tpch::CASES
        .iter()
        .filter(|case| options.query.as_ref().is_none_or(|name| case.name == name))
        .map(|case| {
            describe(
                &root,
                &root.join(
                    case.rust_path
                        .strip_prefix("workloads/")
                        .unwrap_or(case.rust_path),
                ),
                !verify_only,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    if let Some(configs) = &options.config {
        for query in &mut queries {
            if let Some(missing) = configs
                .iter()
                .find(|config| !query.configs.contains(config))
            {
                return Err(format!("{} has no configuration {missing}", query.name).into());
            }
            query.configs.retain(|name| configs.contains(name));
        }
    } else if options.reduction_comparison {
        for query in &mut queries {
            query
                .configs
                .retain(|config| matches!(config.as_str(), "default" | "no-reduce"));
        }
    } else if options.index_comparison {
        for query in &mut queries {
            let mut configs = vec!["default", "radix", "radix_retained"];
            // Host fallbacks are not retyped by radix advice. Where authored,
            // compare explicit materialization under the same Physical plan too.
            if query
                .configs
                .iter()
                .any(|name| matches!(name.as_str(), "built_hash" | "built_radix"))
            {
                configs.extend(["built_hash", "built_radix"]);
            }
            for &config in &configs {
                if !query.configs.iter().any(|name| name == config) {
                    return Err(format!(
                        "{} requires configuration {config} for --index-comparison",
                        query.name
                    )
                    .into());
                }
            }
            query.configs = configs.into_iter().map(str::to_owned).collect();
        }
    } else {
        for query in &mut queries {
            query.configs.retain(|config| config != "no-reduce");
        }
    }
    if verify_only {
        let timeouts = verify_all(
            &bench,
            &database,
            &options.sf,
            &queries,
            options.cap_seconds,
        )?;
        if !timeouts.is_empty() {
            return Err(format!("unverified within --cap-seconds: {timeouts:?}").into());
        }
        println!(
            "all selected configurations matched DuckDB exactly at SF {}",
            options.sf
        );
        return Ok(());
    }
    // Gate every query/configuration on SF 0.1 before timing a larger scale.
    // At SF 0.1 the timed workers check exact answers before any sample.
    let gate_timeouts = match options.sf.as_str() {
        "0.1" => BTreeSet::new(),
        _ => verify_all(
            &bench,
            &data::dbgen(&root, "0.1")?,
            "0.1",
            &queries,
            options.cap_seconds,
        )?,
    };
    let mut suffix = options
        .query
        .as_ref()
        .map_or(String::new(), |name| format!("-{name}"));
    if let Some(configs) = &options.config {
        suffix.push_str(&format!("-config-{}", configs.join(",")));
    }
    if options.reduction_comparison {
        suffix.push_str("-reduction-comparison");
    }
    if options.index_comparison {
        suffix.push_str("-index-comparison");
    }
    let path = bench.join(format!("tpch-{}{suffix}.tsv", options.sf));
    let pending = path.with_extension("tsv.partial");
    let mut table = String::from(
        "suite\tsf\tquery\tconfiguration\truns\tanswer_rows\tload_ms\tquery_median_ms\tduckdb_load_ms\tduckdb_1_median_ms\tduckdb_default_median_ms\tduckdb_default_threads\tcompile_unit_ms\tpeak_rss_kib\tblocks_considered\tblocks_visited\tblocks_skipped\tblocks_skipped_metadata\tblocks_skipped_empty_selection\trows_tested\trows_copied\tbytes_retained_current\tbytes_retained_peak\tkeyset_staging_bytes_peak\thash_computations\tindex_builds\tlookups\tcursor_steps\trows_enumerated\tdistinct_insertions\tcorrectness\tjoin_filter_tested\tjoin_filter_passed\tduckdb_1_execute_median_ms\tquery_minor_faults\tquery_major_faults\tquery_peak_rss_kib\n",
    );
    println!(
        "TPC-H-derived; SF {}; release; one warm run + median of {}; DuckDB {} default threads={}",
        options.sf, options.runs, database.version, database.default_threads
    );
    println!(
        "{:24} {:20} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10}",
        "query",
        "configuration",
        "rows",
        "load ms",
        "query ms",
        "DB 1 ms",
        "DB 1 ex ms",
        "DB def ms"
    );
    let mut details = Vec::new();
    for query in &queries {
        let directory = data::export(&database, &query.name, &query.exports)?;
        let (oracle, duck_load_ms) = data::preload(&directory, &query.exports)?;
        oracle.execute_batch("SET threads=1")?;
        let expected = answer_set(&oracle, &query.sql)?;
        let duck_one = duck_time(&oracle, &query.sql, options.runs)?;
        let duck_one_execute = duck_execute_time(&oracle, &query.sql, options.runs)?;
        oracle.execute_batch(&format!("SET threads={}", database.default_threads))?;
        let default_expected = answer_set(&oracle, &query.sql)?;
        if default_expected != expected {
            return Err(format!("DuckDB thread modes disagree for {}", query.name).into());
        }
        let duck_default = duck_time(&oracle, &query.sql, options.runs)?;
        let mut configs = Vec::new();
        let unit_ms = query
            .built
            .unit_ms
            .map_or_else(|| "NA".to_owned(), |ms| format!("{ms:.6}"));
        let count_binary = query
            .built
            .count_binary
            .as_ref()
            .ok_or("missing counting worker")?;
        for config in &query.configs {
            let artifact = bench
                .join("runs")
                .join(format!("sf-{}", options.sf))
                .join(&query.name)
                .join(config);
            eprintln!(
                "measuring TPC-H-derived {}/{} SF {}...",
                query.name, config, options.sf
            );
            let deadline = options
                .cap_seconds
                .map(|s| Instant::now() + std::time::Duration::from_secs(s));
            let results = (|| -> Result<Option<(Value, Value, Value)>> {
                if gate_timeouts.contains(&(query.name.clone(), config.clone())) {
                    return Ok(None);
                }
                let Some(measured) = execute_worker_limited(
                    query,
                    &query.built.binary,
                    &directory,
                    config,
                    options.runs,
                    &artifact,
                    &expected,
                    deadline,
                )?
                else {
                    return Ok(None);
                };
                let Some(counted) = execute_worker_limited(
                    query,
                    count_binary,
                    &directory,
                    config,
                    0,
                    &artifact.with_extension("counts"),
                    &expected,
                    deadline,
                )?
                else {
                    return Ok(None);
                };
                let Some(repeated) = execute_worker_limited(
                    query,
                    count_binary,
                    &directory,
                    config,
                    0,
                    &artifact.with_extension("counts-repeat"),
                    &expected,
                    deadline,
                )?
                else {
                    return Ok(None);
                };
                Ok(Some((measured, counted, repeated)))
            })()?;
            let Some((mut measured, counted, repeated)) = results else {
                let mut row = vec!["NA".to_owned(); 37];
                row[0] = "TPC-H-derived".into();
                row[1] = options.sf.clone();
                row[2] = query.name.clone();
                row[3] = config.clone();
                row[4] = options.runs.to_string();
                row[8] = format!("{duck_load_ms:.6}");
                row[9] = format!("{:.6}", duck_one.0);
                row[10] = format!("{:.6}", duck_default.0);
                row[11] = database.default_threads.to_string();
                row[12] = unit_ms.clone();
                row[30] = "timeout".into();
                row[33] = format!("{:.6}", duck_one_execute.0);
                table.push_str(&row.join("\t"));
                table.push('\n');
                std::fs::write(&pending, &table)?;
                eprintln!("{} / {config}: timeout", query.name);
                configs.push(serde_json::json!({"configuration":config,"status":"timeout"}));
                continue;
            };
            // Parallel task lifetimes overlap according to the scheduler, so
            // retained-memory high water is an observation, not a work count.
            // All primitive work and final retained bytes must still agree.
            if counted
                .as_object()
                .zip(repeated.as_object())
                .is_none_or(|(left, right)| {
                    left.len() != right.len()
                        || left.iter().any(|(name, value)| {
                            name != "bytes_retained_peak" && right.get(name) != Some(value)
                        })
                })
            {
                return Err("separate deterministic counting runs disagree".into());
            }
            if measured["instrumented"].as_bool() != Some(false)
                || counted["instrumented"].as_bool() != Some(true)
            {
                return Err("TPC timing/counting build separation failed".into());
            }
            for name in [
                "blocks_considered",
                "blocks_visited",
                "blocks_skipped",
                "blocks_skipped_metadata",
                "blocks_skipped_empty_selection",
                "rows_tested",
                "rows_copied",
                "bytes_retained_current",
                "bytes_retained_peak",
                "keyset_staging_bytes_peak",
                "hash_computations",
                "index_builds",
                "lookups",
                "cursor_steps",
                "rows_enumerated",
                "distinct_insertions",
                "join_filter_tested",
                "join_filter_passed",
            ] {
                measured[name] = counted[name].clone();
            }
            let load = number(&measured, "load_ms")?;
            let median = number(&measured, "median_ms")?;
            println!(
                "{:24} {:20} {:>10} {:>10.3} {:>10.3} {:>10.3} {:>10.3} {:>10.3}",
                query.name,
                config,
                expected.rows.len(),
                load,
                median,
                duck_one.0,
                duck_one_execute.0,
                duck_default.0
            );
            let counters = [
                "peak_rss_kib",
                "blocks_considered",
                "blocks_visited",
                "blocks_skipped",
                "blocks_skipped_metadata",
                "blocks_skipped_empty_selection",
                "rows_tested",
                "rows_copied",
                "bytes_retained_current",
                "bytes_retained_peak",
                "keyset_staging_bytes_peak",
                "hash_computations",
                "index_builds",
                "lookups",
                "cursor_steps",
                "rows_enumerated",
                "distinct_insertions",
            ]
            .iter()
            .map(|k| {
                measured[k]
                    .as_u64()
                    .map_or_else(|| "NA".to_owned(), |n| n.to_string())
            })
            .collect::<Vec<_>>()
            .join("\t");
            let tested = measured["join_filter_tested"]
                .as_u64()
                .ok_or("missing join_filter_tested counter")?;
            let passed = measured["join_filter_passed"]
                .as_u64()
                .ok_or("missing join_filter_passed counter")?;
            let resources = ["query_minor_faults", "query_major_faults", "query_peak_rss_kib"]
                .iter()
                .map(|name| measured[name].as_u64().map_or_else(|| "NA".to_owned(), |n| n.to_string()))
                .collect::<Vec<_>>()
                .join("\t");
            table.push_str(&format!("TPC-H-derived\t{}\t{}\t{config}\t{}\t{}\t{load:.6}\t{median:.6}\t{duck_load_ms:.6}\t{:.6}\t{:.6}\t{}\t{unit_ms}\t{counters}\tpass\t{tested}\t{passed}\t{:.6}\t{resources}\n", options.sf, query.name, options.runs, expected.rows.len(), duck_one.0, duck_default.0, database.default_threads, duck_one_execute.0));
            std::fs::write(&pending, &table)?;
            configs.push(serde_json::json!({"configuration":config,"metrics":measured}));
        }
        let best = configs
            .iter()
            .filter(|v| v["metrics"]["median_ms"].is_number())
            .min_by(|a, b| {
                a["metrics"]["median_ms"]
                    .as_f64()
                    .unwrap()
                    .total_cmp(&b["metrics"]["median_ms"].as_f64().unwrap())
            })
            .map(|v| v["configuration"].clone());
        details.push(serde_json::json!({"query":query.name,"sql":query.sql,"exports":query.exports,
            "compile_unit_ms":query.built.unit_ms,"cargo_timing_report":query.built.timing_report,
            "best_measured_configuration":best,"duckdb_load_ms":duck_load_ms,"duckdb_1_samples_ms":duck_one.1,"duckdb_1_execute_samples_ms":duck_one_execute.1,"duckdb_default_samples_ms":duck_default.1,"configs":configs}));
    }
    std::fs::rename(&pending, &path)?;
    let rustc = std::process::Command::new("rustc")
        .arg("--version")
        .output()?;
    let metadata = serde_json::json!({
        "label":"TPC-H-derived", "selection":options.query, "sf":options.sf,"runs":options.runs,"warm_runs":1,
        "config":options.config,"reduction_comparison":options.reduction_comparison,"index_comparison":options.index_comparison,
        "cap_seconds":options.cap_seconds,
        "duckdb_version":database.version,"duckdb_default_threads":database.default_threads,
        "rustc":String::from_utf8_lossy(&rustc.stdout).trim(),
        "compile_method":"Cargo --release --timings per-query binary unit (all authored configurations; proc macros at opt-level 3); macro expansion + optimization + linking; dependency units excluded; not isolated proc-macro CPU time; null/NA when Cargo reused an up-to-date worker",
        "query_boundary":"fresh query initialization, index construction, full typed result materialization; excludes load, serialization, typed deduplication, answer validation and result drop for MiniLinq; DuckDB CLI timings include query execution, CSV serialization, file transfer and parsing; duckdb_1_median_ms also includes prepare/optimization; duckdb_1_execute_median_ms prepares once untimed; CLI process startup and table loading are excluded",
        "sf_0_1_gate":"SF 1/10: every query/configuration worker checked fully at SF 0.1 before timing; all warmups and each binary/configuration's first measured sample checked fully, then exact logical counts plus up to 1000 seeded actual-row membership checks",
        "memory_method":"getrusage(RUSAGE_SELF) ru_maxrss in KiB (Darwin bytes converted); process lifetime high water includes load, warmup, answers and correctness; not incremental query-only memory; NA on non-Unix",
        "fault_method":"getrusage(RUSAGE_SELF) ru_minflt/ru_majflt deltas immediately around each query, outside its wall timer; excludes load, result canonicalization/comparison and drop; query_* TSV fields are paired with the median-time sample, samples_* JSON arrays share timing order; warm_* records first-touch warm execution separately; RSS is process lifetime high water at the end of that query",
        "counter_scope":"cq-storage instrumentation disabled in timed binary; counters collected in a separately compiled binary and untimed execution; extension aggregate folds and uninstrumented host work are not counted; DuckDB lacks equivalent instrumentation",
        "cpu_model":std::fs::read_to_string("/proc/cpuinfo").ok().and_then(|text| text.lines().find_map(|line| line.strip_prefix("model name").and_then(|v|v.split_once(':').map(|(_,v)|v.trim().to_owned())))),
        "coverage":coverage,"queries":details,
    });
    std::fs::write(
        path.with_extension("json"),
        serde_json::to_vec_pretty(&metadata)?,
    )?;
    println!(
        "completed configurations passed full-first/count-and-sample DuckDB validation; see status rows for timeouts; wrote {}",
        path.display()
    );
    Ok(())
}

/// Check every selected worker once, untimed, against DuckDB at one scale.
/// Returns the query/configuration pairs that exceeded the cap.
fn verify_all(
    bench: &Path,
    database: &data::Database,
    sf: &str,
    queries: &[Query],
    cap_seconds: Option<u64>,
) -> Result<BTreeSet<(String, String)>> {
    let mut timeouts = BTreeSet::new();
    for query in queries {
        let directory = data::export(database, &query.name, &query.exports)?;
        let (oracle, _) = data::preload(&directory, &query.exports)?;
        oracle.execute_batch("SET threads=1")?;
        let expected = answer_set(&oracle, &query.sql)?;
        for config in &query.configs {
            let artifact = bench
                .join(format!("verification/sf-{sf}"))
                .join(&query.name)
                .join(config);
            let deadline = cap_seconds.map(|s| Instant::now() + std::time::Duration::from_secs(s));
            if execute_worker_limited(
                query,
                &query.built.binary,
                &directory,
                config,
                0,
                &artifact,
                &expected,
                deadline,
            )?
            .is_none()
            {
                eprintln!("{} / {config}: SF {sf} verification timeout", query.name);
                timeouts.insert((query.name.clone(), config.clone()));
                continue;
            }
            eprintln!(
                "verified TPC-H-derived {}/{} SF {sf}: {} rows",
                query.name,
                config,
                expected.rows.len()
            );
        }
    }
    Ok(timeouts)
}

fn execute_worker(
    query: &Query,
    directory: &Path,
    config: &str,
    runs: usize,
    artifact: &Path,
    expected: &Answers,
) -> Result<Value> {
    execute_worker_binary(
        query,
        &query.built.binary,
        directory,
        config,
        runs,
        artifact,
        expected,
    )
}

fn worker_command(binary: &Path) -> std::process::Command {
    if let Some(cpu) = std::env::var_os("CQ_PROFILE_CPU") {
        let mut command = std::process::Command::new("taskset");
        command.arg("--cpu-list").arg(cpu).arg(binary);
        command
    } else {
        std::process::Command::new(binary)
    }
}

fn execute_worker_binary(
    query: &Query,
    binary: &Path,
    directory: &Path,
    config: &str,
    runs: usize,
    artifact: &Path,
    expected: &Answers,
) -> Result<Value> {
    execute_worker_limited(
        query, binary, directory, config, runs, artifact, expected, None,
    )?
    .ok_or_else(|| "uncapped worker unexpectedly timed out".into())
}

fn execute_worker_limited(
    query: &Query,
    binary: &Path,
    directory: &Path,
    config: &str,
    runs: usize,
    artifact: &Path,
    expected: &Answers,
    deadline: Option<Instant>,
) -> Result<Option<Value>> {
    std::fs::create_dir_all(artifact)?;
    let answers = artifact.join("answers.json");
    let metrics = artifact.join("metrics.json");
    let witness = artifact.join("oracle.json");
    std::fs::write(
        &witness,
        serde_json::to_vec(
            &serde_json::json!({"rows":expected.rows,"decimal_columns":expected.decimal_columns}),
        )?,
    )?;
    let mut child = worker_command(binary)
        .arg(directory)
        .arg(config)
        .arg(runs.to_string())
        .arg(&answers)
        .arg(&metrics)
        .arg(&witness)
        .spawn()?;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            child.kill()?;
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    if !status.success() {
        return Err(format!("{} / {config} failed: {status}", query.name).into());
    }
    let measured: Value = serde_json::from_slice(&std::fs::read(&metrics)?)?;
    if runs == 0 {
        let actual: Vec<Vec<String>> = serde_json::from_slice(&std::fs::read(&answers)?)?;
        let actual = normalize_set(actual, &expected.decimal_columns);
        if actual != expected.rows {
            return Err(format!(
                "{} / {config} worker answer differs from DuckDB",
                query.name
            )
            .into());
        }
    } else {
        validate_checks(&measured, expected.rows.len(), runs, bench_check::Policy::from_env(0)?)?;
    }
    Ok(Some(measured))
}

fn validate_checks(
    metrics: &Value,
    expected_count: usize,
    runs: usize,
    policy: bench_check::Policy,
) -> Result<()> {
    let recorded: bench_check::Policy = serde_json::from_value(metrics["check_policy"].clone())?;
    if recorded.mode != policy.mode || recorded.sample_size != policy.sample_size || recorded.seed != policy.seed {
        return Err("worker check policy differs from requested policy".into());
    }
    let check = |value: &Value, mode: bench_check::Mode| -> Result<()> {
        let relations: std::collections::BTreeMap<String, bench_check::RelationEvidence> =
            serde_json::from_value(value.clone())?;
        let evidence = relations.get("answer").ok_or("missing answer check evidence")?;
        let selected = if evidence.mode == bench_check::Mode::Full {
            expected_count
        } else {
            expected_count.min(policy.sample_size)
        };
        if relations.len() != 1
            || evidence.expected_count != expected_count
            || evidence.actual_count != expected_count
            || evidence.sampled_count != selected
            || evidence.mode != mode
            || !evidence.validation_seconds.is_finite()
            || evidence.validation_seconds < 0.
        {
            return Err("invalid native answer check evidence".into());
        }
        Ok(())
    };
    check(&metrics["warm_check"], bench_check::Mode::Full)?;
    let samples = metrics["samples_checks"].as_array().ok_or("missing measured checks")?;
    if samples.len() != runs {
        return Err("measured check count differs from timing count".into());
    }
    for (ordinal, evidence) in samples.iter().enumerate() {
        check(evidence, if ordinal == 0 { policy.mode } else { bench_check::Mode::Sampled })?;
    }
    Ok(())
}

fn number(value: &Value, key: &str) -> Result<f64> {
    value[key]
        .as_f64()
        .ok_or_else(|| format!("missing numeric metric {key}").into())
}

fn duck_time(connection: &Connection, sql: &str, runs: usize) -> Result<(f64, Vec<f64>)> {
    let mut samples = Vec::new();
    for index in 0..=runs {
        let started = Instant::now();
        let result = connection.query(sql)?;
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(&result);
        if index > 0 {
            samples.push(elapsed);
        }
    }
    samples.sort_by(f64::total_cmp);
    Ok((samples[runs / 2], samples))
}

/// Prepare once outside sampling; CLI CSV serialization and transfer are included.
fn duck_execute_time(connection: &Connection, sql: &str, runs: usize) -> Result<(f64, Vec<f64>)> {
    connection.execute_batch(&format!("PREPARE cq_benchmark AS {}", sql.trim().trim_end_matches(';')))?;
    let mut samples = Vec::new();
    for index in 0..=runs {
        let started = Instant::now();
        let result = connection.query("EXECUTE cq_benchmark")?;
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(&result);
        if index > 0 {
            samples.push(elapsed);
        }
    }
    connection.execute_batch("DEALLOCATE cq_benchmark")?;
    samples.sort_by(f64::total_cmp);
    Ok((samples[runs / 2], samples))
}

#[derive(PartialEq, Eq)]
struct Answers {
    rows: BTreeSet<Vec<String>>,
    decimal_columns: BTreeSet<usize>,
}

fn answer_set(connection: &Connection, sql: &str) -> Result<Answers> {
    let schema = connection.query(&format!("DESCRIBE {}", sql.trim().trim_end_matches(';')))?;
    let rows = connection.query(sql)?;
    let mut decimal_columns = BTreeSet::new();
    for (column, description) in schema.iter().enumerate() {
        let ty = &description[1];
        if ty.starts_with("DECIMAL(") {
            // Preserve the previous witness convention for empty result sets.
            if !rows.is_empty() {
                decimal_columns.insert(column);
            }
        } else if !matches!(ty.as_str(), "INTEGER" | "BIGINT" | "HUGEINT" | "VARCHAR") {
            return Err(format!("oracle output type requires explicit exact comparison support: {ty}").into());
        }
    }
    Ok(Answers {
        rows: normalize_set(rows, &decimal_columns),
        decimal_columns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_evidence_requires_measured_full_independently_of_warmup() {
        let policy = bench_check::Policy::full();
        let evidence = |mode, sampled_count| serde_json::json!({"answer": {
            "mode": mode, "expected_count": 1200, "actual_count": 1200,
            "sampled_count": sampled_count, "seed": policy.seed, "validation_seconds": 0.01,
        }});
        let full = evidence("full", 1200);
        let sampled = evidence("sampled", 1000);
        let mut metrics = serde_json::json!({
            "check_policy": policy, "warm_check": full,
            "samples_checks": [full, sampled],
        });
        assert!(validate_checks(&metrics, 1200, 2, policy).is_ok());
        metrics["samples_checks"][0] = sampled.clone();
        assert!(validate_checks(&metrics, 1200, 2, policy).is_err());
        let outer_policy = bench_check::Policy { mode: bench_check::Mode::Sampled, ..policy };
        metrics["check_policy"] = serde_json::to_value(outer_policy).unwrap();
        assert!(validate_checks(&metrics, 1200, 2, outer_policy).is_ok());
        metrics["samples_checks"][1]["answer"]["actual_count"] = serde_json::json!(1199);
        assert!(validate_checks(&metrics, 1200, 2, outer_policy).is_err());
        metrics["samples_checks"][1] = sampled;
        assert!(validate_checks(&metrics, 1200, 3, outer_policy).is_err());
        metrics["warm_check"]["answer"]["mode"] = serde_json::json!("sampled");
        assert!(validate_checks(&metrics, 1200, 2, outer_policy).is_err());
    }
    #[test]
    fn compile_gate_requires_both_cpu_routes() {
        for configs in [vec![], vec!["default"], vec!["par"], vec!["transfer"]] {
            let configs = configs.into_iter().map(str::to_owned).collect::<Vec<_>>();
            assert!(require_compile_routes("kernel", &configs).is_err());
        }
        let configs = ["default", "par", "transfer"].map(str::to_owned);
        assert!(require_compile_routes("kernel", &configs).is_ok());
    }

    #[test]
    fn compile_gate_rejects_data_and_subset_options_before_building() {
        for args in [
            vec!["--sf", "1"],
            vec!["--query", "retail_h07_block"],
            vec!["--config", "default"],
            vec!["--runs", "0"],
        ] {
            assert!(compile_all(args.into_iter().map(str::to_owned).collect()).is_err());
        }
    }

    #[test]
    fn strict_scale_and_sampling_options() {
        let parse = |args: &[&str]| Options::parse(args.iter().map(|s| (*s).to_owned()).collect());
        assert_eq!(
            parse(&["--tpch", "--sf", "0.1"]).unwrap(),
            Options {
                sf: "0.1".into(),
                runs: 5,
                query: None,
                config: None,
                reduction_comparison: false,
                index_comparison: false,
                cap_seconds: None,
            }
        );
        assert_eq!(
            parse(&[
                "--tpch",
                "--sf",
                "1",
                "--runs",
                "5",
                "--config",
                "default,le"
            ])
            .unwrap()
            .config,
            Some(vec!["default".to_owned(), "le".to_owned()]),
        );
        assert_eq!(
            parse(&["--tpch", "--sf", "1", "--runs", "0"]).unwrap().runs,
            0
        );
        assert_eq!(
            parse(&["--tpch", "--sf", "10", "--runs", "1", "--cap-seconds", "2"])
                .unwrap()
                .cap_seconds,
            Some(2)
        );
        for args in [
            vec!["--tpch"],
            vec!["--tpch", "--sf", "2"],
            vec!["--tpch", "--sf", "1", "--runs", "2"],
            vec!["--tpch", "--sf", "1", "--config", "default,"],
            vec!["--tpch", "--sf", "1", "--cap-seconds", "0"],
            vec!["--tpch", "--sf", "1", "--cap-seconds"],
            vec!["--tpch", "--sf", "1", "--sf", "1"],
            vec!["--tpch", "--sf", "1", "--config"],
            vec![
                "--tpch", "--sf", "1", "--config", "le", "--config", "le_runs",
            ],
            vec![
                "--tpch",
                "--sf",
                "1",
                "--config",
                "le",
                "--reduction-comparison",
            ],
            vec![
                "--tpch",
                "--sf",
                "1",
                "--reduction-comparison",
                "--reduction-comparison",
            ],
        ] {
            assert!(parse(&args).is_err());
        }
    }

    #[test]
    fn index_comparison_option_boundaries() {
        let parse = |args: &[&str]| Options::parse(args.iter().map(|s| (*s).to_owned()).collect());
        assert_eq!(
            parse(&[
                "--tpch",
                "--sf",
                "1",
                "--runs",
                "5",
                "--query",
                "tpch_q06",
                "--index-comparison",
            ])
            .unwrap(),
            Options {
                sf: "1".into(),
                runs: 5,
                query: Some("tpch_q06".into()),
                config: None,
                reduction_comparison: false,
                index_comparison: true,
                cap_seconds: None,
            }
        );
        let capped = parse(&[
            "--tpch",
            "--sf",
            "10",
            "--runs",
            "0",
            "--index-comparison",
            "--cap-seconds",
            "2",
        ])
        .unwrap();
        assert!(capped.index_comparison);
        assert_eq!(capped.cap_seconds, Some(2));
        for conflicting in [
            vec!["--index-comparison"],
            vec!["--config", "default"],
            vec!["--reduction-comparison"],
        ] {
            for comparison_first in [true, false] {
                let mut args = vec!["--tpch", "--sf", "0.1"];
                if comparison_first {
                    args.push("--index-comparison");
                    args.extend_from_slice(&conflicting);
                } else {
                    args.extend_from_slice(&conflicting);
                    args.push("--index-comparison");
                }
                assert!(parse(&args).is_err());
            }
        }
    }
}
