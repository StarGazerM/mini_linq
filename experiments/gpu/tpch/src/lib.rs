#![recursion_limit = "1024"]

pub mod benchmark;
pub mod cache;
pub mod key_domains;
pub mod loader;
pub mod manifest;
#[cfg(feature = "certificates")]
pub mod certificate;
#[cfg(test)]
mod nullable;
#[allow(warnings)]
mod generated {
    include!(concat!(env!("OUT_DIR"), "/queries.rs"));
}

use manifest::{Manifest, Result};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn plans() -> Result<Vec<Value>> {
    Ok(serde_json::from_str(include_str!(concat!(
        env!("OUT_DIR"),
        "/plans.json"
    )))?)
}

pub fn data_root() -> PathBuf {
    PathBuf::from(env!("TPCH_GPU_COMPILED_ROOT"))
}

/// Run `query` once on the GPU and write its per-run result certificate to
/// `directory` (certify/gpu-cert/README.md). Returns, per stage, the
/// `execute` and certificate-writing wall times in milliseconds; `None` when
/// no executor was compiled for the query.
#[cfg(feature = "certificates")]
pub fn certify(query: &str, manifest: &Manifest, mode: &str, directory: &Path) -> Result<Option<Vec<(f64, f64)>>> {
    let _scope = cq_gpu_sequence_runtime::QueryScope::new();
    generated::certify(query, manifest, mode, directory)
}

pub fn run(
    output: &Path,
    queries: &[String],
    scales: &[u32],
    modes: &[String],
    authored: Option<&Path>,
    baseline: Option<&Path>,
) -> Result<bool> {
    loader::check_options()?;
    let mut results = plans()?;
    if modes
        .iter()
        .any(|mode| !matches!(mode.as_str(), "automatic" | "advised"))
    {
        return Err("mode must be automatic or advised".into());
    }
    let authored_results: Option<Vec<Value>> = authored
        .map(|path| -> Result<_> { Ok(serde_json::from_slice(&fs::read(path)?)?) })
        .transpose()?;
    // Capture the previous measurements before replacing the output file.
    let baseline_path = baseline.or_else(|| output.is_file().then_some(output));
    let baseline_results: Vec<Value> = if let Some(path) = baseline_path {
        let document: Value = serde_json::from_slice(&fs::read(path)?)?;
        document["results"]
            .as_array()
            .ok_or("baseline requires a results array")?
            .clone()
    } else {
        Vec::new()
    };
    for query in queries {
        if !results
            .iter()
            .any(|result| result["query"].as_str() == Some(query.as_str()))
        {
            return Err(format!("unknown query: {query}").into());
        }
    }
    if scales.iter().any(|scale| !matches!(scale, 1 | 10)) {
        return Err("scale must be sf1 or sf10".into());
    }
    results.retain(|result| {
        (queries.is_empty()
            || queries
                .iter()
                .any(|query| result["query"].as_str() == Some(query.as_str())))
            && (scales.is_empty()
                || scales
                    .iter()
                    .any(|&scale| result["sf"].as_u64() == Some(u64::from(scale))))
            && (modes.is_empty()
                || modes
                    .iter()
                    .any(|mode| result["mode"].as_str() == Some(mode.as_str())))
    });
    let mut successful = true;
    for result in &mut results {
        let query = result["query"].as_str().unwrap().to_owned();
        let sf = result["sf"].as_u64().unwrap();
        let mode = result["mode"].as_str().unwrap().to_owned();
        let manifest = Manifest::load(&data_root().join(format!("sf{sf}")))?;
        result["duckdb"] = benchmark::duckdb(&manifest, &query)?;
        if result["status"] == "accepted" {
            // A runtime failure is neither a planning rejection nor a passing
            // measurement. Preserve it, continue the inventory, then fail main.
            loader::take_load_report();
            gpu_device_columns::rank::take_host_inverse_report();
            let execution = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                execute_query(&query, &manifest, &mode, false)
            }));
            // Zero columns: this query's inputs did not use the manifest loader.
            result["base_columns"] = loader::take_load_report();
            let (bytes, milliseconds) = gpu_device_columns::rank::take_host_inverse_report();
            result["domain_host_inverse"] = json!({
                "host_mirror_bytes": bytes, "host_mirror_ms": milliseconds,
                "scope": "lazy Rank structural mirror for host Rust reads or final publication; never load-time work; host-island reads remain in query timing, final formatting is outside it",
            });
            let execution = match execution {
                Ok(value) => value,
                Err(payload) => {
                    let error = payload
                        .downcast_ref::<String>()
                        .map(String::as_str)
                        .or_else(|| payload.downcast_ref::<&str>().copied())
                        .unwrap_or("non-string panic");
                    Err(format!("GPU/reference execution panicked: {error}").into())
                }
            };
            match execution {
                Ok(Some(measurement)) => result
                    .as_object_mut()
                    .unwrap()
                    .extend(measurement.as_object().unwrap().clone()),
                Ok(None) => {
                    return Err(
                        format!("accepted query has no compiled executor: {query} SF{sf}").into(),
                    );
                }
                Err(error) => {
                    successful = false;
                    result["status"] = json!("ran");
                    result["exact"] = json!(false);
                    result["validated"] = json!(false);
                    result["error"] = json!(error.to_string());
                }
            }
        } else {
            successful = false;
            result["exact"] = Value::Null;
            result["conformance"] =
                json!({"status": "not run", "reason": result["status"], "error": result["error"]});
        }
        let previous = baseline_results
            .iter()
            .filter(|row| row["query"] == query && row["sf"] == sf && (row["validated"] == true || row["exact"] == true))
            .filter_map(|row| row["median_ms"]["total"].as_f64().map(|total| (row, total)))
            .min_by(|(_, a), (_, b)| a.total_cmp(b));
        if let Some((previous, previous_ms)) = previous {
            result["baseline"] = json!({
                "source": baseline_path,
                "mode": previous["mode"],
                "storage": previous["pipeline"]["storage"],
                "median_ms": previous["median_ms"],
                "samples": previous["samples"],
                "exact": previous["exact"],
                "validation": previous["validation"],
            });
            if let Some(total) = result["median_ms"]["total"].as_f64() {
                result["baseline_comparison"] = json!({
                    "total_ratio": total / previous_ms,
                    "no_slower_than_previous_best": total <= previous_ms,
                });
            }
        }
        if query == "h05" && mode == "advised" && result["validated"] == true {
            if let Some(total) = result["median_ms"]["total"].as_f64() {
                let reference = authored_results.as_ref().and_then(|rows| {
                    rows.iter()
                        .find(|row| row["sf"] == sf && row["plan"] == "R" && row["exact"] == true)
                });
                if authored.is_some() && reference.is_none() {
                    return Err(
                        format!("authored report has no exact H05 R SF{sf} measurement").into(),
                    );
                }
                let authored_ms = reference.and_then(|row| row["total_ms"]["median"].as_f64());
                let within_reference = authored_ms.map(|time| total <= time);
                let within_sf10_ceiling = sf != 10 || total <= 10.35;
                result["authored_comparison"] = json!({
                    "source": authored,
                    "plan": "R",
                    "authored_total_ms": authored_ms,
                    "advised_total_ms": total,
                    "no_slower_than_authored": within_reference,
                    "sf10_ceiling_ms": 10.35,
                    "within_sf10_ceiling": within_sf10_ceiling,
                });
                successful &= within_sf10_ceiling && within_reference.unwrap_or(true);
            }
        }
    }
    if !queries.is_empty() || !scales.is_empty() || !modes.is_empty() {
        println!("{}", serde_json::to_string_pretty(&results)?);
    }
    let table = benchmark::table(&results);
    println!("{table}");
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        output,
        serde_json::to_vec_pretty(&json!({
            "schema_version": 3,
            "data_root": data_root(),
            "warmup_runs": benchmark::WARMUP_RUNS,
            "measured_runs": benchmark::MEASURED_RUNS,
            "timing": results.iter().map(|row| json!({
                "query": row["query"], "mode": row["mode"], "sf": row["sf"],
                "boundary": row["timing_boundary"],
            })).collect::<Vec<_>>(),
            "source": "CPU retail_kernel and standalone compile! CQ ASTs imported with include_str; only manifest storage types, date/decimal encodings and dictionary literals adapted",
            "results": results,
            "table_markdown": table,
        }))?,
    )?;
    Ok(successful)
}

fn execute_query(
    query: &str,
    manifest: &Manifest,
    mode: &str,
    conformance_only: bool,
) -> Result<Option<Value>> {
    // Reuse generated and runtime caches for every iteration, then release
    // their owning references before loading the next query, including errors
    // and unwinding. Stay on this thread to preserve host allocator behavior.
    let _scope = cq_gpu_sequence_runtime::QueryScope::new();
    generated::execute(query, manifest, mode, conformance_only)
}

#[cfg(test)]
fn device_free_memory(context: &cuda_core::CudaContext) -> Result<usize> {
    use cuda_core::IntoResult;
    context.synchronize()?;
    let mut free = 0;
    let mut total = 0;
    unsafe { cuda_core::sys::cuMemGetInfo_v2(&mut free, &mut total).result()? };
    Ok(free)
}

#[cfg(test)]
#[path = "source.rs"]
mod source;
#[cfg(test)]
mod stages;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_device_stages_retain_recorded_nullable_publications() -> Result<()> {
        for report in plans()?
            .iter()
            .filter(|report| report["status"] == "accepted")
        {
            let Some(stages) = report["stages"].as_array() else {
                continue;
            };
            if !stages.iter().all(|s| s["pipeline"]["target"] == "device") {
                continue;
            }
            for stage in stages {
                let facts = &stage["publication_facts"];
                let nullable = facts["nullable"].as_array().unwrap();
                // One-stage terminals have explicit host publication; staged
                // all-device pipelines keep both payload and presence resident.
                let expected = if stages.len() > 1 { "device" } else { "host" };
                let presence: Vec<_> = nullable.iter().enumerate()
                    .filter_map(|(i, flag)| (expected == "device" && flag.as_bool().unwrap()).then_some(i))
                    .collect();
                assert_eq!(facts["presence"], json!(presence));
                assert_eq!(
                    stage["publication"], expected,
                    "{} stage {}: publication must follow consumer targets",
                    report["query"], stage["stage"]
                );
                assert_eq!(stage["pipeline"]["publication"], expected);
            }
        }
        Ok(())
    }

    fn assert_conformant(query: &str) -> Result<()> {
        let reports = plans()?;
        for report in reports
            .iter()
            .filter(|report| report["query"] == query && report["sf"] == 1)
        {
            let mode = report["mode"].as_str().unwrap();
            if report["status"] != "accepted" {
                let error = report["error"].as_str().unwrap();
                panic!("{query} {mode}: {error}; term: {}", report["term"]);
            }
            let manifest = Manifest::load(&data_root().join("sf1"))?;
            let measurement = execute_query(query, &manifest, mode, true)?
                .ok_or("accepted conformance executor missing")?;
            assert_eq!(measurement["conformance"]["status"], "passed");
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires SF10 fixtures, all advised executors, and an idle GPU"]
    fn sequential_sf10_queries_release_device_memory() -> Result<()> {
        const ALLOWANCE: usize = 64 * 1024 * 1024;
        let manifest = Manifest::load(&data_root().join("sf10"))?;
        let context = cuda_core::CudaContext::new(0)?;
        let baseline = device_free_memory(&context)?;
        for query in ["h09", "d85"] {
            let before = device_free_memory(&context)?;
            let measurement = execute_query(query, &manifest, "advised", false)?
                .ok_or("regression requires H09 and D85 advised executors")?;
            assert_eq!(measurement["exact"], true, "{query}: {measurement}");
            let after = device_free_memory(&context)?;
            eprintln!(
                "{query} SF10 device free bytes: baseline={baseline}, before={before}, after={after}, delta={}",
                after as i64 - before as i64,
            );
            assert!(
                after.saturating_add(ALLOWANCE) >= before
                    && after.saturating_add(ALLOWANCE) >= baseline,
                "{query} retained device memory: baseline={baseline}, before={before}, after={after}, allowance={ALLOWANCE}",
            );
        }
        Ok(())
    }

    macro_rules! conformance {
        ($($query:ident),* $(,)?) => { $(
            #[test]
            fn $query() -> Result<()> { assert_conformant(stringify!($query)) }
        )* };
    }
    conformance!(
        h01,
        h02,
        h11,
        h13,
        h15,
        h18,
        h20,
        h06,
        h10,
        h12,
        h19,
        h03,
        h04,
        h04_not_exists,
        h05,
        h07,
        h07_block,
        h08,
        h09,
        h16,
        h22,
        h21_positive,
        d19,
        d27,
        d72_inner,
        d85
    );

    #[test]
    fn accepted_schedule_artifacts_replay_exactly() -> Result<()> {
        let reports = plans()?;
        let mut artifacts = Vec::new();
        for report in reports
            .iter()
            .filter(|report| report["status"] == "accepted")
        {
            if let Some(stages) = report["stages"].as_array() {
                artifacts.extend(stages);
            } else {
                artifacts.push(report);
            }
        }
        for report in artifacts {
            let mut physical: cq_lang_sequence::structures::physical::Program =
                syn::parse_str(report["physical_input"].as_str().unwrap())?;
            let mut structures = syn::parse::Parser::parse_str(
                |input: syn::parse::ParseStream<'_>| cq_lang_sequence::structures::Program::parse(input, &physical),
                report["structures_input"].as_str().unwrap(),
            )?;
            let mut current: cq_lang_sequence::Program =
                syn::parse_str(report["sequence_input"].as_str().unwrap())?;
            for invocation in report["pipeline"]["sequence"].as_array().unwrap() {
                let advice: cq_sequence_plan::Advice =
                    syn::parse_str(invocation.as_str().unwrap())?;
                (physical, structures, current) = advice.apply(&physical, &structures, &current)?;
            }
            let expected_physical: cq_lang_sequence::structures::physical::Program =
                syn::parse_str(report["physical_planned"].as_str().unwrap())?;
            let expected_structures = syn::parse::Parser::parse_str(
                |input: syn::parse::ParseStream<'_>| cq_lang_sequence::structures::Program::parse(input, &expected_physical),
                report["structures_planned"].as_str().unwrap(),
            )?;
            let expected: cq_lang_sequence::Program =
                syn::parse_str(report["sequence_planned"].as_str().unwrap())?;
            assert_eq!(
                (physical, structures, current), (expected_physical, expected_structures, expected),
                "{} SF{} {}",
                report["query"], report["sf"], report["mode"]
            );
        }
        Ok(())
    }

    #[test]
    fn advised_h05_records_the_reference_boundaries() -> Result<()> {
        // Like conformance, inspect only executors selected at build time.
        let reports = plans()?;
        for report in reports
            .iter()
            .filter(|row| row["query"] == "h05" && row["mode"] == "advised")
        {
            assert_eq!(report["status"], "accepted", "{}", report["error"]);
            let stages = report["stages"].as_array().unwrap();
            assert_eq!(stages.len(), 1);
            let stage = &stages[0];
            let advice = stage["pipeline"]["sequence"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| syn::parse_str::<cq_sequence_plan::Advice>(value.as_str().unwrap()))
                .collect::<syn::Result<Vec<_>>>()?;
            assert_eq!(
                advice
                    .iter()
                    .filter(|step| matches!(
                        step,
                        cq_sequence_plan::Advice::Segment {
                            n: 1024,
                            items: Some(4),
                            ..
                        }
                    ))
                    .count(),
                2
            );
            assert_eq!(
                advice
                    .iter()
                    .filter(|step| matches!(
                        step,
                        cq_sequence_plan::Advice::Partition {
                            n: 256,
                            items: None,
                            ..
                        }
                    ))
                    .count(),
                1
            );
            assert!(
                stage["pipeline"]["physical"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|value| value.as_str().unwrap().starts_with("retain_streams"))
            );
        }
        Ok(())
    }
}
