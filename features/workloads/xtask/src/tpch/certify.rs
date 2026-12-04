//! `cargo xtask certify --tpch`: verdicts of the verified RA′ validator for the
//! real compiles of the TPC-H-derived kernels (`cq_workloads::tpch::CASES`,
//! the kernels `cargo xtask compile-tpch` builds).
//!
//! A kernel holds no literal `compile!`: its configurations are modules that
//! `src/tpch_runtime.rs` macros (`configuration!`, `standalone_configs!`,
//! kernel-local `runner!`, ...) generate, and every one of their queries
//! reaches the facade at one of the `::mini_linq::compile!` sites of
//! `tpch_runtime.rs` (`evidence_query!`, `standalone_query!`). The observer
//! crate is the measured worker crate (`compile::manifest`,
//! `compile::main_source`: the same manifest, kernel file, comparison and
//! worker sources) with one difference: its `tpch_runtime` module is a copy of
//! `src/tpch_runtime.rs` in which each `::mini_linq::compile!` path is replaced
//! by `crate::tpch_runtime::certify_compile!` (and `#[path]` attributes are made
//! absolute). Every kernel macro thus expands exactly as in the worker, and
//! `certify_compile!` hands the resulting tokens to
//!
//! ```text
//! ::mini_linq::compile! {
//!     observe { boundary = cq | relational_plan; stage = crate::tpch_runtime::certify_payload; }
//!     <the tokens the worker passes to ::mini_linq::compile!>
//! }
//! ```
//!
//! For the authored pipeline these are the worker's tokens unchanged; for a
//! `--planner PATH(ARGS)` pipeline `certify_compile!` removes the authored
//! `plan = ..;` entry, if any, and appends `plan = PATH(ARGS);` (a
//! `macro_rules!` token muncher; every other entry is forwarded token by token).
//! `certify_payload!` reports `module_path!()` and `stringify!` of the payload
//! as a compile-time error, so each payload is attributed to its configuration
//! module (`default`, `transfer`, `le`, `advised`, ...). Nothing in the kernel
//! sources, `tpch_runtime.rs` or the worker build is changed or configured by
//! this observation.
//!
//! The authored pipeline reports every configuration module of each kernel
//! (each module is one of the worker's authored routes); a `--planner` pipeline
//! reports the `default` module with its plan replaced, as the catalog path
//! (`certify.rs`) does for a case's authored pipeline. A module that compiles
//! several queries (staged kernels) or a query whose surface runs several
//! queues yields several payload pairs, paired in expansion order
//! (`certify::certify_case`). The `index_requirements`, `physical` and
//! `grade` boundaries are observed the same way and validated with the RA′
//! pair by `certify::certify_stages` (`certify physical-validate-tokens` and
//! `certify sequence-validate-tokens`).
//!
//! Output: `target/mini-linq-certify/tpch/summary.tsv` (this run) and
//! `target/mini-linq-certify/tpch/<pipeline>/summary.tsv`, one line per kernel
//! and configuration module: `kernel module pipeline queues verdict reason
//! token_verdict token_reason physical_verdict physical_reason
//! sequence_verdict sequence_reason`.
//! `<pipeline>/<kernel>/<module>/` keeps the payloads, documents and per-queue
//! verdicts (`queues.tsv`, `stages.tsv`); a module whose payloads equal an
//! earlier module's is validated once: its directory holds copies of that
//! module's files and `same-as.txt` naming that module's directory.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};

use super::compile;
use crate::Result;
use crate::certify::{self, BOUNDARIES, Pipeline, STAGE_BOUNDARIES, VERDICTS, Verdict};

const PAYLOAD: &str = "certify-payload:";
/// The facade entry point the runtime's compile sites name.
const COMPILE: &str = "::mini_linq::compile!";
/// The observer's replacement for [`COMPILE`] in the runtime copy.
const OBSERVED_COMPILE: &str = "crate::tpch_runtime::certify_compile!";
/// The configuration module a `--planner` pipeline replaces the plan of.
const DEFAULT_MODULE: &str = "default";
/// Every observed boundary, in `certify::certify_stages`'s order.
const OBSERVED: [&str; 5] =
    [BOUNDARIES[0], BOUNDARIES[1], STAGE_BOUNDARIES[0], STAGE_BOUNDARIES[1], STAGE_BOUNDARIES[2]];
/// Separates the runtime text from the observer macros appended to its copy.
const MARKER: &str = "\n// `cargo xtask certify --tpch` observer (xtask/src/tpch/certify.rs).\n";

struct Options {
    kernels: Vec<String>,
    planners: Vec<String>,
}

impl Options {
    fn parse(arguments: Vec<String>) -> Result<Self> {
        let mut kernels = Vec::new();
        let mut planners = Vec::new();
        let mut arguments = arguments.into_iter();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--planner" => planners.push(
                    arguments
                        .next()
                        .ok_or("`--planner` requires a pass, e.g. `cq_planners::order(le)`")?,
                ),
                option if option.starts_with('-') => {
                    return Err(format!("unknown certify --tpch option `{option}`").into());
                }
                kernel => kernels.push(kernel.to_owned()),
            }
        }
        Ok(Self { kernels, planners })
    }
}

/// What one observer binary reported: per configuration module, its distinct
/// payloads in expansion order, and every other diagnostic.
#[derive(Default)]
struct Observation {
    modules: BTreeMap<String, Vec<String>>,
    diagnostics: String,
}

pub(crate) fn run(arguments: Vec<String>, root: &Path) -> Result<()> {
    let options = Options::parse(arguments)?;
    let cases: Vec<&cq_workloads::tpch::Case> = if options.kernels.is_empty() {
        cq_workloads::tpch::CASES.iter().collect()
    } else {
        options
            .kernels
            .iter()
            .map(|name| {
                cq_workloads::tpch::CASES
                    .iter()
                    .find(|case| case.name == name)
                    .ok_or_else(|| format!("unknown TPC-H kernel `{name}`; see cq_workloads::tpch::CASES"))
            })
            .collect::<std::result::Result<_, _>>()?
    };
    let pipelines = if options.planners.is_empty() {
        vec![Pipeline::parse(None)?]
    } else {
        options
            .planners
            .iter()
            .map(|planner| Pipeline::parse(Some(planner)))
            .collect::<Result<Vec<_>>>()?
    };
    let git_root = root
        .parent()
        .and_then(Path::parent)
        .ok_or("the workload feature has no repository parent")?;
    let certify = certify::certify_binary(git_root)?;
    let out = root.join("target/mini-linq-certify/tpch");
    let crate_directory = out.join("observer");
    fs::create_dir_all(crate_directory.join("runtime"))?;

    let runtime = root.join("src/tpch_runtime.rs");
    let runtime_text =
        fs::read_to_string(&runtime).map_err(|error| format!("{}: {error}", runtime.display()))?;
    let sources: Vec<PathBuf> = cases
        .iter()
        .map(|case| root.join(case.rust_path.strip_prefix("workloads/").unwrap_or(case.rust_path)))
        .collect();
    for source in &sources {
        let text = fs::read_to_string(source).map_err(|error| format!("{}: {error}", source.display()))?;
        let tokens: TokenStream =
            text.parse().map_err(|error| format!("{}: {error}", source.display()))?;
        if compile_sites(tokens) != 0 {
            return Err(format!(
                "{} invokes compile! itself; only the tpch_runtime.rs compile sites are observed",
                source.display()
            )
            .into());
        }
    }
    let mut bins = BTreeMap::new();
    for (p, pipeline) in pipelines.iter().enumerate() {
        for boundary in OBSERVED {
            let copy = crate_directory.join("runtime").join(format!("p{p}--{boundary}.rs"));
            let text = observed_runtime(
                &runtime_text,
                runtime.parent().expect("a file has a parent"),
                boundary,
                pipeline.plan.as_ref(),
            )
            .map_err(|error| format!("{}: {error}", runtime.display()))?;
            write_if_changed(&copy, &text)?;
            for (case, source) in cases.iter().zip(&sources) {
                bins.insert(
                    certify::bin_name(case.name, p, boundary),
                    compile::main_source(root, &copy, source),
                );
            }
        }
    }
    let mut observed = observe(&crate_directory, &bins)?;

    let mut summary = String::from(
        "kernel\tmodule\tpipeline\tqueues\tverdict\treason\ttoken_verdict\ttoken_reason\tphysical_verdict\tphysical_reason\tsequence_verdict\tsequence_reason\n",
    );
    // Counts of the `default` module per pipeline, and of every authored
    // configuration module (authored pipeline only), per path: token text,
    // encoder, physical and sequence (`certify::certify_stages`).
    let mut counts: Vec<[BTreeMap<&'static str, usize>; 4]> = vec![Default::default(); pipelines.len()];
    let mut authored: BTreeMap<String, [BTreeMap<&'static str, usize>; 4]> = BTreeMap::new();
    let mut disagreements = Vec::new();
    let mut validated: BTreeMap<Vec<Vec<String>>, ([Verdict; 4], usize, PathBuf)> = BTreeMap::new();
    for (p, pipeline) in pipelines.iter().enumerate() {
        let directory = out.join(&pipeline.directory);
        if directory.exists() {
            fs::remove_dir_all(&directory)?;
        }
        let mut lines = String::new();
        for case in &cases {
            let observations = OBSERVED.map(|boundary| {
                observed.remove(&certify::bin_name(case.name, p, boundary)).unwrap_or_default()
            });
            let modules: BTreeSet<&str> = if pipeline.plan.is_none() {
                observations
                    .iter()
                    .flat_map(|observation| observation.modules.keys())
                    .map(String::as_str)
                    .collect()
            } else {
                BTreeSet::new()
            };
            let mut modules: Vec<&str> = modules.into_iter().filter(|m| *m != DEFAULT_MODULE).collect();
            modules.insert(0, DEFAULT_MODULE);
            for module in modules {
                let module_directory = directory.join(case.name).join(module.replace("::", "-"));
                fs::create_dir_all(&module_directory)?;
                let mut results = Vec::new();
                for (boundary, observation) in OBSERVED.iter().zip(&observations) {
                    if !observation.diagnostics.is_empty() {
                        fs::write(
                            module_directory.join(format!("{boundary}.diagnostics.txt")),
                            &observation.diagnostics,
                        )?;
                    }
                    results.push(observation.modules.get(module).cloned().ok_or_else(|| {
                        format!(
                            "no {boundary} payload for configuration module `{module}`\n{}",
                            observation.diagnostics
                        )
                    }));
                }
                let observed = |boundary: &str| {
                    &results[OBSERVED.iter().position(|b| *b == boundary).expect("an observed boundary")]
                };
                let key: Option<Vec<Vec<String>>> =
                    results.iter().map(|result| result.as_ref().ok().cloned()).collect();
                let ([verdict, token_verdict, physical_verdict, sequence_verdict], queues) =
                    match key.as_ref().and_then(|key| validated.get(key)) {
                        Some((verdicts, queues, first)) => {
                            // The same payloads, documents and per-queue verdicts
                            // (diagnostics stay this observer's own).
                            for entry in fs::read_dir(first)? {
                                let path = entry?.path();
                                let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
                                if path.is_file() && name != "same-as.txt" && !name.ends_with(".diagnostics.txt") {
                                    fs::copy(&path, module_directory.join(name))?;
                                }
                            }
                            let first = first.strip_prefix(&out).unwrap_or(first);
                            fs::write(module_directory.join("same-as.txt"), format!("{}\n", first.display()))?;
                            (verdicts.clone(), *queues)
                        }
                        None => {
                            let (queues, verdict, token_verdict) =
                                certify::certify_case(&certify, &module_directory, observed)?;
                            let (physical_verdict, sequence_verdict) =
                                certify::certify_stages(&certify, &module_directory, observed)?;
                            let verdicts = [verdict, token_verdict, physical_verdict, sequence_verdict];
                            if let Some(key) = key {
                                validated.insert(key, (verdicts.clone(), queues, module_directory.clone()));
                            }
                            (verdicts, queues)
                        }
                    };
                let paths = [&token_verdict, &verdict, &physical_verdict, &sequence_verdict];
                if module == DEFAULT_MODULE {
                    for (counts, verdict) in counts[p].iter_mut().zip(paths) {
                        *counts.entry(verdict.name()).or_default() += 1;
                    }
                }
                if pipeline.plan.is_none() {
                    for (counts, verdict) in authored.entry(module.to_owned()).or_default().iter_mut().zip(paths) {
                        *counts.entry(verdict.name()).or_default() += 1;
                    }
                }
                if verdict.name() != token_verdict.name() {
                    disagreements.push(format!(
                        "{}\t{}\t{module}\tencoder {}\ttoken text {}\t{}",
                        pipeline.label,
                        case.name,
                        verdict.name(),
                        token_verdict.name(),
                        token_verdict.reason()
                    ));
                }
                let line = format!(
                    "{}\t{module}\t{}\t{queues}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                    case.name,
                    pipeline.label,
                    verdict.name(),
                    verdict.reason(),
                    token_verdict.name(),
                    token_verdict.reason(),
                    physical_verdict.name(),
                    physical_verdict.reason(),
                    sequence_verdict.name(),
                    sequence_verdict.reason()
                );
                lines.push_str(&line);
                print!("{line}");
            }
        }
        fs::write(directory.join("summary.tsv"), &lines)?;
        summary.push_str(&lines);
    }
    fs::write(out.join("summary.tsv"), &summary)?;

    let table = |title: &str, rows: Vec<(&str, &BTreeMap<&'static str, usize>)>| {
        println!();
        print!("{:<48}", title);
        for verdict in VERDICTS {
            print!(" {verdict:>19}");
        }
        println!();
        for (label, counts) in rows {
            print!("{label:<48}");
            for verdict in VERDICTS {
                print!(" {:>19}", counts.get(verdict).copied().unwrap_or(0));
            }
            println!();
        }
    };
    for (path, title) in ["token text", "encoder (comparison)", "physical (RA′, IX, Physical)", "sequence (Structures, Sequence)"].into_iter().enumerate() {
        table(
            &format!("module default, {title}"),
            pipelines.iter().zip(&counts).map(|(pipeline, counts)| (pipeline.label.as_str(), &counts[path])).collect(),
        );
        if !authored.is_empty() {
            table(
                &format!("authored modules, {title}"),
                authored.iter().map(|(module, counts)| (module.as_str(), &counts[path])).collect(),
            );
        }
    }
    println!();
    if disagreements.is_empty() {
        println!("token-text and encoder verdicts agree on every kernel configuration");
    } else {
        println!("token-text and encoder verdicts differ on {} kernel configurations:", disagreements.len());
        for line in &disagreements {
            println!("  {line}");
        }
    }
    println!("summary: {}", out.join("summary.tsv").display());
    if !disagreements.is_empty() {
        return Err("token-text and encoder verdicts differ".into());
    }
    Ok(())
}

/// The number of `compile!` invocations in `tokens`, at any depth.
fn compile_sites(tokens: TokenStream) -> usize {
    let tokens: Vec<_> = tokens.into_iter().collect();
    let mut count = 0;
    for (i, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => count += compile_sites(group.stream()),
            TokenTree::Ident(name)
                if name == "compile"
                    && matches!(tokens.get(i + 1), Some(TokenTree::Punct(bang)) if bang.as_char() == '!') =>
            {
                count += 1
            }
            _ => {}
        }
    }
    count
}

/// The observer's copy of `tpch_runtime.rs` (`text`, read from `directory`):
/// each `::mini_linq::compile!` path replaced by [`OBSERVED_COMPILE`],
/// `#[path]` attributes made absolute, and the observer macros appended.
fn observed_runtime(
    text: &str,
    directory: &Path,
    boundary: &str,
    plan: Option<&TokenStream>,
) -> Result<String> {
    let tokens: TokenStream = text.parse()?;
    let sites = compile_sites(tokens);
    let written = text.matches(COMPILE).count();
    if sites == 0 || sites != written {
        return Err(format!(
            "expected every compile! invocation to be spelled `{COMPILE}`: {sites} invocations, {written} spelled so"
        )
        .into());
    }
    let text = text.replace(COMPILE, OBSERVED_COMPILE);
    let mut copy = String::new();
    let mut rest = text.as_str();
    const PATH: &str = "#[path = \"";
    while let Some(start) = rest.find(PATH) {
        copy.push_str(&rest[..start + PATH.len() - 1]);
        rest = &rest[start + PATH.len()..];
        let end = rest.find('"').ok_or("unterminated #[path] attribute")?;
        copy.push_str(&format!("{:?}", directory.join(&rest[..end])));
        rest = &rest[end + 1..];
    }
    copy.push_str(rest);
    copy.push_str(&observer_macros(boundary, plan));
    Ok(copy)
}

fn observer_macros(boundary: &str, plan: Option<&TokenStream>) -> String {
    let observe =
        format!("observe {{ boundary = {boundary}; stage = crate::tpch_runtime::certify_payload; }}");
    let compile = match plan {
        None => format!(
            "macro_rules! certify_compile {{\n    ($($tokens:tt)*) => {{ ::mini_linq::compile! {{ {observe} $($tokens)* }} }};\n}}\n"
        ),
        Some(plan) => format!(
            "macro_rules! certify_compile {{
    (pipeline {{ $($entries:tt)* }} $($query:tt)*) => {{
        crate::tpch_runtime::certify_compile! {{ @entries [] [$($entries)*] $($query)* }}
    }};
    (@entries [$($kept:tt)*] [plan = $($rest:tt)*] $($query:tt)*) => {{
        crate::tpch_runtime::certify_compile! {{ @skip [$($kept)*] [$($rest)*] $($query)* }}
    }};
    (@entries [$($kept:tt)*] [$token:tt $($rest:tt)*] $($query:tt)*) => {{
        crate::tpch_runtime::certify_compile! {{ @entries [$($kept)* $token] [$($rest)*] $($query)* }}
    }};
    (@entries [$($kept:tt)*] [] $($query:tt)*) => {{
        ::mini_linq::compile! {{ {observe} pipeline {{ $($kept)* plan = {plan}; }} $($query)* }}
    }};
    (@skip [$($kept:tt)*] [; $($rest:tt)*] $($query:tt)*) => {{
        crate::tpch_runtime::certify_compile! {{ @entries [$($kept)*] [$($rest)*] $($query)* }}
    }};
    (@skip [$($kept:tt)*] [$token:tt $($rest:tt)*] $($query:tt)*) => {{
        crate::tpch_runtime::certify_compile! {{ @skip [$($kept)*] [$($rest)*] $($query)* }}
    }};
}}
"
        ),
    };
    format!(
        "{MARKER}{compile}pub(crate) use certify_compile;\nmacro_rules! certify_payload {{\n    ($($payload:tt)*) => {{ ::core::compile_error!(::core::concat!({PAYLOAD:?}, ::core::module_path!(), \"\\n\", ::core::stringify!($($payload)*))) }};\n}}\npub(crate) use certify_payload;\n"
    )
}

fn write_if_changed(path: &Path, contents: &str) -> Result<()> {
    if fs::read_to_string(path).ok().as_deref() != Some(contents) {
        fs::write(path, contents)?;
    }
    Ok(())
}

/// Check every observer binary of the generated crate (`cargo check`; nothing
/// is linked or run) and collect its payloads per configuration module.
fn observe(directory: &Path, bins: &BTreeMap<String, String>) -> Result<BTreeMap<String, Observation>> {
    let sources = directory.join("src/bin");
    if sources.exists() {
        fs::remove_dir_all(&sources)?;
    }
    fs::create_dir_all(&sources)?;
    write_if_changed(&directory.join("Cargo.toml"), &compile::manifest("mini-linq-certify-tpch-observer")?)?;
    write_if_changed(
        &directory.join("Cargo.lock"),
        &fs::read_to_string(crate::cargo::lockfile()?)?,
    )?;
    for (name, main) in bins {
        fs::write(sources.join(format!("{name}.rs")), main)?;
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(|path| PathBuf::from(path).join("certify-tpch-observers"))
        .unwrap_or_else(|| directory.join("../observer-target"));
    eprintln!("expanding {} TPC-H kernel observers in {}", bins.len(), directory.display());
    let output = crate::cargo::command()
        .current_dir(directory)
        .args(["check", "--offline", "--keep-going", "--bins", "--message-format=json"])
        .env("CARGO_TARGET_DIR", &target)
        .output()?;
    let mut observed: BTreeMap<String, Observation> = BTreeMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let Some(target) = message["target"]["name"].as_str() else { continue };
        if message["reason"] != "compiler-message" || message["message"]["level"] != "error" {
            continue;
        }
        let observation = observed.entry(target.to_owned()).or_default();
        let text = message["message"]["message"].as_str().unwrap_or_default();
        if let Some((module, payload)) = text.strip_prefix(PAYLOAD).and_then(|text| text.split_once('\n')) {
            // `module_path!()` of the configuration module: `<bin>::query::<module>`.
            let module = module.split_once("::query::").map_or(module, |(_, module)| module);
            let payloads = observation.modules.entry(module.to_owned()).or_default();
            if !payloads.iter().any(|seen| seen == payload) {
                payloads.push(payload.to_owned());
            }
        } else {
            let rendered = message["message"]["rendered"].as_str().unwrap_or(text);
            observation.diagnostics.push_str(rendered);
        }
    }
    let cargo_error = String::from_utf8_lossy(&output.stderr);
    for name in bins.keys() {
        let observation = observed.entry(name.clone()).or_default();
        if observation.modules.is_empty() && observation.diagnostics.is_empty() {
            observation.diagnostics = format!("observer crate failed before expansion:\n{cargo_error}");
        }
    }
    Ok(observed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_copy_replaces_every_compile_site_and_nothing_else() {
        let runtime = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/tpch_runtime.rs");
        let text = fs::read_to_string(&runtime).unwrap();
        let directory = runtime.parent().unwrap();
        let plan: TokenStream = "::cq_planners::order(le)".parse().unwrap();
        for plan in [None, Some(&plan)] {
            let copy = observed_runtime(&text, directory, "cq", plan).unwrap();
            let (body, macros) = copy.split_at(copy.find(MARKER).unwrap());
            assert!(!body.contains("mini_linq::compile!"));
            assert!(macros.contains("::mini_linq::compile! { observe { boundary = cq;"));
            // Apart from the replaced compile paths and the absolute `#[path]`,
            // the copy is the runtime file.
            let restored = body.replace(OBSERVED_COMPILE, COMPILE).replace(
                &format!("{:?}", directory.join("../xtask/src/fuzz/routes.rs")),
                "\"../xtask/src/fuzz/routes.rs\"",
            );
            assert_eq!(restored, text);
        }
    }
}
