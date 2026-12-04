//! `cargo xtask certify`: verdicts of the verified RA′ validator
//! (`certify ra-validate`, certify/README.md) for the CQ → RA′ planning of the
//! real compiles of the workload catalog.
//!
//! The inventory is the catalog of `cargo xtask list`: the classic and retail
//! catalog, the extended corpus and the typed corpus. Each case's source holds
//! exactly one literal `compile!` invocation. For every selected pipeline a
//! generated consumer crate (one binary per case and boundary) expands
//!
//! ```text
//! ::mini_linq::compile! {
//!     observe { boundary = cq | relational_plan; stage = certify_payload; }
//!     pipeline { <the case's authored entries> [plan = PATH(ARGS);] }
//!     <the case's query>
//! }
//! ```
//!
//! as `cargo xtask explain` does (formal rule DR-Explain): the payload is an
//! output of the facade's ordinary resolved queue, never of a driver-owned
//! composition. The receiver differs from explain's `::core::stringify`:
//! `certify_payload!` reports `stringify!` of the payload as a compile-time
//! error, read back from `cargo check`'s JSON diagnostics. Surface extensions
//! such as `aggregate!` wrap the compiled query in Rust that consumes its rows;
//! a `&str` payload would not type-check there, an error payload needs no type.
//! `Configuration::resolve_observed` and `resolve` share `resolve_prefix`: the
//! observed queue is the ordinary queue truncated after the selected boundary,
//! so every pass up to it receives the same arguments and input tokens as in
//! the compile, and the receiver gets the checked target of the last pass.
//! `cq` is the checked CQ after surface expansion; `relational_plan` is the
//! plan pass's RA′, the input of index demands.
//!
//! Authored pipeline entries that contain `$` are macro parameters supplied by
//! the executable corpus (the classic and retail catalog sources): they are
//! dropped, which observes the default queue, as `explain` does. `--planner
//! PATH(ARGS)` replaces or adds `plan = PATH(ARGS);`.
//!
//! Every pair of payloads is validated on two paths, each bounded by 60 s:
//!
//! * the token-text path: `certify ra-validate-tokens CQ_TOKENS RA_TOKENS`
//!   reads the two payload texts itself (certify/README.md, "Token text"):
//!   lexer, MenhirLib-validated parser and the CQ normaliser are Rocq code;
//! * the encoder path, kept for comparison: the payloads are re-parsed with
//!   syn, the CQ is normalised by `cq::normal::normalize` (and checked by
//!   `cq::normal::check`) inside `cq_testkit::certify::cq_document`, both are
//!   encoded by `cq_testkit::certify` and validated by `certify ra-validate
//!   CQ RA`.
//!
//! Below RA′, each queue is also validated down to Physical: the
//! `index_requirements` and `physical` boundaries are observed too, and
//! `certify physical-validate-tokens CQ RA IX PHYSICAL` validates RA′ against
//! the CQ, IX against RA′ and Physical (by erasure, with its probe/merge/semi
//! keys checked) against IX's RA′ program (certify/README.md, "Below RA′: IX
//! and Physical").
//!
//! Below Physical, the `grade` boundary (the graded Sequence program the
//! printer receives) is observed as the facade's complete stack
//! `realization { physical { .. } structures { .. } sequence { .. } }`, and
//! `certify sequence-validate-tokens CQ RA IX PHYSICAL GRADE` validates the
//! stack's Physical against the observed `physical` boundary (Structures) and
//! the Sequence program's answers and duplicate-freeness against that
//! Physical (certify/README.md, "Structures and Sequence").
//!
//! Output: `target/mini-linq-certify/summary.tsv` (this run) and
//! `target/mini-linq-certify/<pipeline>/summary.tsv` with one line per case:
//! `case suite pipeline queues verdict reason token_verdict token_reason
//! physical_verdict physical_reason sequence_verdict sequence_reason`
//! (`verdict` is the encoder path's), each
//! verdict one of `accept`, `reject`, `out-of-fragment`,
//! `observation-failure`, `timeout`, `malformed`.
//! The run lists every case whose encoder and token-text verdicts differ.
//! `queues` counts the queues the case's compile runs (a recursion surface
//! runs one per rule); they are paired in expansion order, and the case verdict
//! is the most severe of theirs. A mispairing cannot produce an accept: the
//! validator requires equal declarations and heads.
//! `<pipeline>/<case>/` keeps the payloads (`*.tokens`), the encoded
//! documents (`cq.sexp`, `ra.sexp`), any observer diagnostic, and
//! `stages.tsv` (per queue: the physical verdict and whether IX and Physical
//! were accepted as exact or by normal forms, then the sequence verdict and
//! how the output and its duplicate-freeness were established).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cq_testkit::certify::{Database, Parameters, cq_document, ra_document};
use cq_testkit::{cq, ra};
use proc_macro2::{TokenStream, TokenTree};
use quote::quote;

type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

const VALIDATE_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const BOUNDARIES: [&str; 2] = ["cq", "relational_plan"];
/// The boundaries below RA′ that `certify physical-validate-tokens` and
/// `certify sequence-validate-tokens` read together with [`BOUNDARIES`]: IX
/// (the index pass's output), Physical (the lowering's output after the
/// authored `physical = [..]` rewrites) and the graded Sequence stack (the
/// printer's input, with the Physical and Structures programs it is checked
/// against).
pub(crate) const STAGE_BOUNDARIES: [&str; 3] = ["index_requirements", "physical", "grade"];
pub(crate) const VERDICTS: [&str; 6] = [
    "accept",
    "reject",
    "out-of-fragment",
    "observation-failure",
    "timeout",
    "malformed",
];

struct Options {
    cases: Vec<String>,
    planners: Vec<String>,
}

impl Options {
    fn parse(arguments: Vec<String>) -> Result<Self> {
        let mut all = false;
        let mut cases = Vec::new();
        let mut planners = Vec::new();
        let mut arguments = arguments.into_iter();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--all" if !all => all = true,
                "--planner" => planners.push(
                    arguments
                        .next()
                        .ok_or("`--planner` requires a pass, e.g. `cq_planners::order(le)`")?,
                ),
                option if option.starts_with('-') => {
                    return Err(format!("unknown or repeated certify option `{option}`").into());
                }
                case => cases.push(case.to_owned()),
            }
        }
        if all == !cases.is_empty() {
            return Err("`cargo xtask certify` requires catalog case names or `--all`".into());
        }
        Ok(Self { cases, planners })
    }
}

/// One case of the catalog listed by `cargo xtask list`.
struct Source {
    name: &'static str,
    suite: &'static str,
    path: PathBuf,
}

fn inventory(root: &Path) -> Vec<Source> {
    let catalog = cq_workloads::catalog::all().map(|case| Source {
        name: case.name,
        suite: case.suite.as_str(),
        path: root.join(case.rust_path),
    });
    let extended = cq_workloads::extended::CASES.iter().map(|case| Source {
        name: case.name,
        suite: "extended",
        path: root.join(case.rust_path),
    });
    let typed = cq_workloads::typed::CASES.iter().map(|case| Source {
        name: case.name,
        suite: "typed",
        path: root.join(case.rust_path),
    });
    catalog.chain(extended).chain(typed).collect()
}

/// A pipeline under certification: the authored one, or with `plan` replaced.
pub(crate) struct Pipeline {
    pub(crate) label: String,
    pub(crate) directory: String,
    pub(crate) plan: Option<TokenStream>,
}

impl Pipeline {
    pub(crate) fn parse(planner: Option<&str>) -> Result<Self> {
        let Some(planner) = planner else {
            return Ok(Self { label: "default".into(), directory: "default".into(), plan: None });
        };
        let plan: TokenStream = planner
            .parse()
            .map_err(|error| format!("`--planner {planner}` is not a token stream: {error}"))?;
        let label = planner.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut directory = String::new();
        for c in label.chars() {
            if c.is_ascii_alphanumeric() || c == '_' {
                directory.push(c);
            } else if !directory.ends_with('-') {
                directory.push('-');
            }
        }
        let directory = directory.trim_matches('-').to_owned();
        Ok(Self { label, directory, plan: Some(plan) })
    }

    /// The case's `pipeline { .. }` block for this pipeline.
    fn block(&self, query: &Query) -> TokenStream {
        let mut entries: Vec<TokenStream> = query
            .pipeline
            .iter()
            .filter(|entry| self.plan.is_none() || !is_plan(entry))
            .cloned()
            .collect();
        if let Some(plan) = &self.plan {
            entries.push(quote!(plan = #plan));
        }
        quote!(pipeline { #(#entries;)* })
    }
}

fn is_plan(entry: &TokenStream) -> bool {
    matches!(entry.clone().into_iter().next(), Some(TokenTree::Ident(name)) if name == "plan")
}

/// The case's literal `compile!` invocation: its concrete pipeline entries and
/// its query tokens.
struct Query {
    pipeline: Vec<TokenStream>,
    program: TokenStream,
}

fn query(path: &Path) -> Result<Query> {
    let source = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let tokens: TokenStream = source
        .parse()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    fn visit(tokens: TokenStream, bodies: &mut Vec<TokenStream>) {
        let tokens: Vec<_> = tokens.into_iter().collect();
        let mut i = 0;
        while i < tokens.len() {
            if let [TokenTree::Ident(name), TokenTree::Punct(bang), TokenTree::Group(body), ..] = &tokens[i..]
                && name == "compile"
                && bang.as_char() == '!'
            {
                bodies.push(body.stream());
                i += 3;
                continue;
            }
            if let TokenTree::Group(group) = &tokens[i] {
                visit(group.stream(), bodies);
            }
            i += 1;
        }
    }
    let mut bodies = Vec::new();
    visit(tokens, &mut bodies);
    if bodies.len() != 1 {
        return Err(format!(
            "{} must contain exactly one literal compile! query; found {}",
            path.display(),
            bodies.len()
        )
        .into());
    }
    let mut tokens: Vec<_> = bodies.remove(0).into_iter().collect();
    let mut pipeline = Vec::new();
    if matches!(tokens.first(), Some(TokenTree::Ident(name)) if name == "pipeline") {
        let Some(TokenTree::Group(block)) = tokens.get(1) else {
            return Err(format!("{}: expected a pipeline block", path.display()).into());
        };
        // The executable corpus splices its own entries into the catalog
        // sources with `$( .. )*`; those repetitions and every entry that
        // still mentions `$` are its parameters, not part of the case.
        let block: Vec<_> = block.stream().into_iter().collect();
        let punct = |i: usize, chars: &str| {
            matches!(block.get(i), Some(TokenTree::Punct(p)) if chars.contains(p.as_char()))
        };
        let mut entry = Vec::new();
        let mut i = 0;
        while i < block.len() {
            if punct(i, "$") && matches!(block.get(i + 1), Some(TokenTree::Group(_))) {
                i += 2;
                if punct(i, "*+?") {
                    i += 1;
                } else if punct(i + 1, "*+") {
                    i += 2;
                }
                continue;
            }
            if punct(i, ";") {
                pipeline.push(entry.drain(..).collect::<TokenStream>());
            } else {
                entry.push(block[i].clone());
            }
            i += 1;
        }
        if !entry.is_empty() {
            pipeline.push(entry.into_iter().collect());
        }
        pipeline.retain(|entry| !entry.is_empty() && !mentions_dollar(entry.clone()));
        tokens.drain(..2);
    }
    Ok(Query { pipeline, program: tokens.into_iter().collect() })
}

fn mentions_dollar(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Punct(p) => p.as_char() == '$',
        TokenTree::Group(group) => mentions_dollar(group.stream()),
        _ => false,
    })
}

/// First segments of the paths in `tokens`: the crates a pipeline names.
fn crate_roots(tokens: TokenStream, roots: &mut BTreeSet<String>) {
    let tokens: Vec<_> = tokens.into_iter().collect();
    let separator = |i: usize| {
        matches!((tokens.get(i), tokens.get(i + 1)),
            (Some(TokenTree::Punct(a)), Some(TokenTree::Punct(b))) if a.as_char() == ':' && b.as_char() == ':')
    };
    for (i, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => crate_roots(group.stream(), roots),
            TokenTree::Ident(ident) if separator(i + 1) => {
                let inner = i >= 3 && separator(i - 2) && matches!(tokens[i - 3], TokenTree::Ident(_));
                let name = ident.to_string();
                if !inner && !matches!(name.as_str(), "core" | "std" | "crate" | "self" | "super") {
                    roots.insert(name.replace('_', "-"));
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone)]
pub(crate) enum Verdict {
    Accept,
    Reject(String),
    OutOfFragment(String),
    Observation(String),
    Timeout,
    Malformed(String),
}

impl Verdict {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Reject(_) => "reject",
            Self::OutOfFragment(_) => "out-of-fragment",
            Self::Observation(_) => "observation-failure",
            Self::Timeout => "timeout",
            Self::Malformed(_) => "malformed",
        }
    }

    pub(crate) fn reason(&self) -> String {
        match self {
            Self::Accept => String::new(),
            Self::Timeout => format!("timeout after {}s", VALIDATE_TIMEOUT.as_secs()),
            Self::Reject(reason)
            | Self::OutOfFragment(reason)
            | Self::Observation(reason)
            | Self::Malformed(reason) => one_line(reason),
        }
    }

    /// Severity when a case compiles several queues: a rejection dominates.
    fn rank(&self) -> u8 {
        match self {
            Self::Accept => 0,
            Self::OutOfFragment(_) => 1,
            Self::Observation(_) => 2,
            Self::Malformed(_) => 3,
            Self::Timeout => 4,
            Self::Reject(_) => 5,
        }
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn run(arguments: Vec<String>, repository_root: &Path) -> Result<()> {
    if arguments.first().is_some_and(|argument| argument == "--tpch") {
        #[cfg(feature = "oracle")]
        return crate::tpch::certify::run(arguments[1..].to_vec(), repository_root);
        #[cfg(not(feature = "oracle"))]
        return crate::rerun_with_oracle("certify", &arguments);
    }
    let options = Options::parse(arguments)?;
    let inventory = inventory(repository_root);
    let sources: Vec<&Source> = if options.cases.is_empty() {
        inventory.iter().collect()
    } else {
        options
            .cases
            .iter()
            .map(|name| {
                inventory
                    .iter()
                    .find(|source| source.name == name)
                    .ok_or_else(|| format!("unknown catalog case `{name}`; see `cargo xtask list`"))
            })
            .collect::<Result<_, _>>()?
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
    let git_root = repository_root
        .parent()
        .and_then(Path::parent)
        .ok_or("the workload feature has no repository parent")?;
    let certify = certify_binary(git_root)?;
    let out = repository_root.join("target/mini-linq-certify");
    fs::create_dir_all(&out)?;

    let queries: Vec<Result<Query, String>> = sources
        .iter()
        .map(|source| query(&source.path).map_err(|error| error.to_string()))
        .collect();
    let mut roots = BTreeSet::from(["mini-linq".to_owned()]);
    let mut bins = BTreeMap::new();
    for (p, pipeline) in pipelines.iter().enumerate() {
        for (source, query) in sources.iter().zip(&queries) {
            let Ok(query) = query else { continue };
            let block = pipeline.block(query);
            crate_roots(block.clone(), &mut roots);
            for boundary in BOUNDARIES.iter().chain(&STAGE_BOUNDARIES) {
                let main = observer_source(boundary, &block, &query.program);
                bins.insert(bin_name(source.name, p, boundary), main);
            }
        }
    }
    let observed = observe(&out, &roots, &bins)?;

    let mut summary =
        String::from("case\tsuite\tpipeline\tqueues\tverdict\treason\ttoken_verdict\ttoken_reason\tphysical_verdict\tphysical_reason\tsequence_verdict\tsequence_reason\n");
    let mut counts: Vec<BTreeMap<&'static str, usize>> = vec![BTreeMap::new(); pipelines.len()];
    let mut token_counts: Vec<BTreeMap<&'static str, usize>> = vec![BTreeMap::new(); pipelines.len()];
    let mut physical_counts: Vec<BTreeMap<&'static str, usize>> = vec![BTreeMap::new(); pipelines.len()];
    let mut sequence_counts: Vec<BTreeMap<&'static str, usize>> = vec![BTreeMap::new(); pipelines.len()];
    let mut disagreements = Vec::new();
    for (p, pipeline) in pipelines.iter().enumerate() {
        let directory = out.join(&pipeline.directory);
        if directory.exists() {
            fs::remove_dir_all(&directory)?;
        }
        let mut lines = String::new();
        for (source, query) in sources.iter().zip(&queries) {
            let case_directory = directory.join(source.name);
            fs::create_dir_all(&case_directory)?;
            let observed = |boundary: &str| &observed[&bin_name(source.name, p, boundary)];
            let (queues, verdict, token_verdict, physical_verdict, sequence_verdict) = match query {
                Err(error) => {
                    let failure = Verdict::Observation(format!("catalog source: {error}"));
                    (0, failure.clone(), failure.clone(), failure.clone(), failure)
                }
                Ok(_) => {
                    let (queues, verdict, token_verdict) =
                        certify_case(&certify, &case_directory, observed)?;
                    let (physical_verdict, sequence_verdict) =
                        certify_stages(&certify, &case_directory, observed)?;
                    (queues, verdict, token_verdict, physical_verdict, sequence_verdict)
                }
            };
            *counts[p].entry(verdict.name()).or_default() += 1;
            *token_counts[p].entry(token_verdict.name()).or_default() += 1;
            *physical_counts[p].entry(physical_verdict.name()).or_default() += 1;
            *sequence_counts[p].entry(sequence_verdict.name()).or_default() += 1;
            if verdict.name() != token_verdict.name() {
                disagreements.push(format!(
                    "{}\t{}\tencoder {}\ttoken text {}\t{}",
                    pipeline.label,
                    source.name,
                    verdict.name(),
                    token_verdict.name(),
                    token_verdict.reason()
                ));
            }
            let line = format!(
                "{}\t{}\t{}\t{queues}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                source.name,
                source.suite,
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
        fs::write(directory.join("summary.tsv"), &lines)?;
        summary.push_str(&lines);
    }
    fs::write(out.join("summary.tsv"), &summary)?;

    for (title, counts) in [
        ("token text", &token_counts),
        ("encoder (comparison)", &counts),
        ("physical (RA′, IX, Physical)", &physical_counts),
        ("sequence (Structures, Sequence)", &sequence_counts),
    ] {
        println!();
        print!("{:<48}", format!("pipeline: {title}"));
        for verdict in VERDICTS {
            print!(" {verdict:>19}");
        }
        println!();
        for (pipeline, counts) in pipelines.iter().zip(counts) {
            print!("{:<48}", pipeline.label);
            for verdict in VERDICTS {
                print!(" {:>19}", counts.get(verdict).copied().unwrap_or(0));
            }
            println!();
        }
    }
    println!();
    if disagreements.is_empty() {
        println!("token-text and encoder verdicts agree on every case");
    } else {
        println!("token-text and encoder verdicts differ on {} cases:", disagreements.len());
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

pub(crate) fn bin_name(case: &str, pipeline: usize, boundary: &str) -> String {
    format!("{case}--p{pipeline}--{boundary}")
}

/// Validate each pair of observed payloads on both paths: `certify
/// ra-validate-tokens` on the token text, and the encoder path (normalise and
/// encode the CQ, encode the RA′, `certify ra-validate`). A surface extension
/// (recursion) may compile several queues; they are paired in expansion
/// order. Returns the number of queues and the case verdicts of the encoder
/// and the token-text path: per path, the most severe verdict of its queues.
pub(crate) fn certify_case<'a>(
    certify: &Path,
    directory: &Path,
    observed: impl Fn(&str) -> &'a Result<Vec<String>, String>,
) -> Result<(usize, Verdict, Verdict)> {
    let mut observations = Vec::new();
    for boundary in BOUNDARIES {
        match observed(boundary) {
            Ok(payloads) => {
                for (i, payload) in payloads.iter().enumerate() {
                    fs::write(directory.join(file_name(boundary, i, payloads.len(), "tokens")), payload)?;
                }
                observations.push(payloads);
            }
            Err(diagnostic) => {
                fs::write(directory.join(format!("{boundary}.error.txt")), diagnostic)?;
                let first = diagnostic.lines().next().unwrap_or_default();
                let failure = format!("{boundary}: {first}");
                return Ok((0, Verdict::Observation(failure.clone()), Verdict::Observation(failure)));
            }
        }
    }
    let (sources, plans) = (observations[0], observations[1]);
    if sources.len() != plans.len() {
        let failure = format!("{} CQ payloads but {} RA′ payloads", sources.len(), plans.len());
        return Ok((0, Verdict::Observation(failure.clone()), Verdict::Observation(failure)));
    }
    let count = sources.len();
    let (mut verdict, mut token_verdict) = (Verdict::Accept, Verdict::Accept);
    // Every queue's two verdicts; the case verdict keeps only the most severe.
    let mut queues = String::from("queue\tverdict\treason\ttoken_verdict\ttoken_reason\n");
    for (i, (source, plan)) in sources.iter().zip(plans).enumerate() {
        let next = certify_query(certify, directory, i, count, source, plan)?;
        let token_next = validate(
            certify,
            "ra-validate-tokens",
            &directory.join(file_name("cq", i, count, "tokens")),
            &directory.join(file_name("relational_plan", i, count, "tokens")),
        )?;
        queues.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\n",
            i + 1,
            next.name(),
            next.reason(),
            token_next.name(),
            token_next.reason()
        ));
        verdict = most_severe(verdict, next, i, count);
        token_verdict = most_severe(token_verdict, token_next, i, count);
    }
    fs::write(directory.join("queues.tsv"), queues)?;
    Ok((count, verdict, token_verdict))
}

/// Validate each queue down to Physical and then to the graded Sequence:
/// `certify physical-validate-tokens CQ RA IX PHYSICAL` on the first four
/// payload texts of the queue (certify/README.md, "Below RA′: IX and
/// Physical"): RA′ against the surface CQ, IX against RA′, Physical (by
/// erasure) against IX's RA′ program; and `certify sequence-validate-tokens
/// CQ RA IX PHYSICAL GRADE`, which repeats those stages and validates the
/// `grade` stack (certify/README.md, "Structures and Sequence"). Queues are
/// paired in expansion order, as in [`certify_case`]. Writes the payloads and
/// `stages.tsv` (per queue: verdicts, reasons, and for an accept which path
/// each stage took); returns the two case verdicts, each the most severe of
/// its queues'.
pub(crate) fn certify_stages<'a>(
    certify: &Path,
    directory: &Path,
    observed: impl Fn(&str) -> &'a Result<Vec<String>, String>,
) -> Result<(Verdict, Verdict)> {
    let boundaries = [BOUNDARIES[0], BOUNDARIES[1], STAGE_BOUNDARIES[0], STAGE_BOUNDARIES[1], STAGE_BOUNDARIES[2]];
    // A failure at one of the first four boundaries fails both verdicts; a
    // failure at `grade` only the sequence verdict.
    let mut counts = Vec::new();
    let mut grade_failure = None;
    for boundary in boundaries {
        match observed(boundary) {
            Ok(payloads) => {
                for (i, payload) in payloads.iter().enumerate() {
                    fs::write(directory.join(file_name(boundary, i, payloads.len(), "tokens")), payload)?;
                }
                counts.push(payloads.len());
            }
            Err(diagnostic) => {
                fs::write(directory.join(format!("{boundary}.error.txt")), diagnostic)?;
                let first = diagnostic.lines().next().unwrap_or_default();
                let failure = Verdict::Observation(format!("{boundary}: {first}"));
                if boundary != STAGE_BOUNDARIES[2] {
                    return Ok((failure.clone(), failure));
                }
                grade_failure = Some(failure);
            }
        }
    }
    if counts[..4].iter().any(|&n| n != counts[0]) {
        let failure = Verdict::Observation(format!("payloads per boundary differ: {counts:?}"));
        return Ok((failure.clone(), failure));
    }
    if grade_failure.is_none() && counts[4] != counts[0] {
        grade_failure = Some(Verdict::Observation(format!("payloads per boundary differ: {counts:?}")));
    }
    let count = counts[0];
    let (mut verdict, mut sequence_verdict) = (Verdict::Accept, Verdict::Accept);
    let mut queues = String::from("queue\tverdict\treason\tpath\tsequence_verdict\tsequence_reason\tsequence_path\n");
    for i in 0..count {
        let files = boundaries.map(|boundary| directory.join(file_name(boundary, i, count, "tokens")));
        let (next, stdout) = run_certify(certify, "physical-validate-tokens", &files[..4])?;
        let path = stdout.trim().strip_prefix("accepted: ").unwrap_or_default().to_owned();
        let (sequence_next, sequence_path) = match &grade_failure {
            Some(failure) => (failure.clone(), String::new()),
            None => {
                let (sequence_next, stdout) = run_certify(certify, "sequence-validate-tokens", &files)?;
                (sequence_next, stdout.trim().strip_prefix("accepted: ").unwrap_or_default().to_owned())
            }
        };
        queues.push_str(&format!(
            "{}\t{}\t{}\t{path}\t{}\t{}\t{sequence_path}\n",
            i + 1,
            next.name(),
            next.reason(),
            sequence_next.name(),
            sequence_next.reason()
        ));
        verdict = most_severe(verdict, next, i, count);
        sequence_verdict = most_severe(sequence_verdict, sequence_next, i, count);
    }
    fs::write(directory.join("stages.tsv"), queues)?;
    Ok((verdict, sequence_verdict))
}

/// The case verdict so far and queue `index`'s verdict: the more severe,
/// labelled with its queue when the case has several.
fn most_severe(verdict: Verdict, next: Verdict, index: usize, count: usize) -> Verdict {
    if next.rank() <= verdict.rank() {
        return verdict;
    }
    let queue = |reason: String| format!("queue {}/{count}: {reason}", index + 1);
    match next {
        _ if count == 1 => next,
        Verdict::Reject(reason) => Verdict::Reject(queue(reason)),
        Verdict::OutOfFragment(reason) => Verdict::OutOfFragment(queue(reason)),
        Verdict::Observation(reason) => Verdict::Observation(queue(reason)),
        Verdict::Malformed(reason) => Verdict::Malformed(queue(reason)),
        other => other,
    }
}

fn file_name(stem: &str, index: usize, count: usize, extension: &str) -> String {
    if count == 1 { format!("{stem}.{extension}") } else { format!("{stem}.{}.{extension}", index + 1) }
}

fn certify_query(
    certify: &Path,
    directory: &Path,
    index: usize,
    count: usize,
    source: &str,
    plan: &str,
) -> Result<Verdict> {
    let source: cq::Program = match syn::parse_str(source) {
        Ok(program) => program,
        Err(error) => return Ok(Verdict::Observation(format!("cq payload does not parse: {error}"))),
    };
    let plan: ra::Program = match syn::parse_str(plan) {
        Ok(program) => program,
        Err(error) => {
            return Ok(Verdict::Observation(format!(
                "relational_plan payload does not parse: {error}"
            )));
        }
    };
    // Validation is syntactic: no data or host parameter values are needed.
    let (database, parameters) = (Database::new(), Parameters::new());
    let cq_text = match cq_document(&source, &database, &parameters) {
        Ok(text) => text,
        Err(reason) => return Ok(Verdict::OutOfFragment(format!("CQ_NF: {reason}"))),
    };
    let ra_text = match ra_document(&plan, &database, &parameters) {
        Ok(text) => text,
        Err(reason) => return Ok(Verdict::OutOfFragment(format!("RA': {reason}"))),
    };
    let cq_file = directory.join(file_name("cq", index, count, "sexp"));
    let ra_file = directory.join(file_name("ra", index, count, "sexp"));
    fs::write(&cq_file, cq_text)?;
    fs::write(&ra_file, ra_text)?;
    validate(certify, "ra-validate", &cq_file, &ra_file)
}

/// `certify ra-validate CQ RA` or `certify ra-validate-tokens CQ RA`,
/// bounded: a timeout is never an accept. Exit 3 of a token-text command
/// is an out-of-fragment payload.
fn validate(certify: &Path, command: &str, cq_file: &Path, ra_file: &Path) -> Result<Verdict> {
    Ok(run_certify(certify, command, &[cq_file, ra_file])?.0)
}

/// `certify COMMAND FILES..`, bounded by [`VALIDATE_TIMEOUT`]: its verdict
/// and its standard output.
fn run_certify(certify: &Path, command: &str, files: &[impl AsRef<Path>]) -> Result<(Verdict, String)> {
    let mut child = Command::new(certify)
        .arg(command)
        .args(files.iter().map(AsRef::as_ref))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stderr = child.stderr.take().expect("piped stderr");
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let mut stdout = child.stdout.take().expect("piped stdout");
    let out_reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if start.elapsed() >= VALIDATE_TIMEOUT {
            child.kill()?;
            child.wait()?;
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let diagnostic = reader.join().unwrap_or_default();
    let output = out_reader.join().unwrap_or_default();
    let reason = diagnostic.trim();
    let reason = reason.strip_prefix("certify: ").unwrap_or(reason);
    let reason = reason.strip_prefix("rejected: ").unwrap_or(reason).to_owned();
    let verdict = match status.map(|status| status.code()) {
        None => Verdict::Timeout,
        Some(Some(0)) => Verdict::Accept,
        Some(Some(1)) => Verdict::Reject(reason),
        Some(Some(3)) if command.ends_with("-tokens") => Verdict::OutOfFragment(reason),
        Some(code) => Verdict::Malformed(format!("exit {code:?}: {reason}")),
    };
    Ok((verdict, output))
}

/// `CERTIFY`, or the dune build of `certify/` (opam switch `mini-linq`).
pub(crate) fn certify_binary(git_root: &Path) -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("CERTIFY") {
        return Ok(path.into());
    }
    let directory = git_root.join("certify");
    let mut path = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".opam/default/bin").into_os_string())
        .unwrap_or_default();
    if let Some(inherited) = std::env::var_os("PATH") {
        path.push(":");
        path.push(inherited);
    }
    let output = Command::new("opam")
        .args(["exec", "--switch=mini-linq", "--", "dune", "build", "-j", "4", "./bin/certify.exe"])
        .current_dir(&directory)
        .env("PATH", path)
        .output()
        .map_err(|error| {
            format!("cannot run opam to build {} ({error}); build it or set CERTIFY", directory.display())
        })?;
    if !output.status.success() {
        return Err(format!(
            "building certify failed: {}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(directory.join("_build/default/bin/certify.exe"))
}

const PAYLOAD: &str = "certify-payload:";

/// One observer binary: the case's compile with `observe { boundary }`.
fn observer_source(boundary: &str, pipeline: &TokenStream, program: &TokenStream) -> String {
    format!(
        "#![recursion_limit = \"512\"]\n\
         macro_rules! certify_payload {{ ($($payload:tt)*) => {{ ::core::compile_error!(::core::concat!({PAYLOAD:?}, ::core::stringify!($($payload)*))) }}; }}\n\
         fn main() {{\n    let _ = ::mini_linq::compile! {{\n        observe {{ boundary = {boundary}; stage = certify_payload; }}\n        {pipeline}\n        {program}\n    }};\n}}\n"
    )
}

/// Expand every observer binary of one generated consumer crate (`cargo
/// check`; nothing is linked or run). Returns, per binary, its distinct
/// payloads in expansion order or the observer's diagnostics.
fn observe(
    out: &Path,
    roots: &BTreeSet<String>,
    bins: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Result<Vec<String>, String>>> {
    let directory = out.join("observer");
    let sources = directory.join("src/bin");
    if sources.exists() {
        fs::remove_dir_all(&sources)?;
    }
    fs::create_dir_all(&sources)?;
    let names: Vec<&str> = roots.iter().map(String::as_str).collect();
    fs::write(
        directory.join("Cargo.toml"),
        format!(
            "[package]\nname = \"mini-linq-certify-observer\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dependencies]\n{}",
            crate::cargo::dependencies(&names)?
        ),
    )?;
    fs::copy(crate::cargo::lockfile()?, directory.join("Cargo.lock"))?;
    for (name, main) in bins {
        fs::write(sources.join(format!("{name}.rs")), main)?;
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(|path| PathBuf::from(path).join("certify-observers"))
        .unwrap_or_else(|| out.join("observer-target"));
    eprintln!("expanding {} facade observers in {}", bins.len(), directory.display());
    let output = crate::cargo::command()
        .current_dir(&directory)
        .args(["check", "--offline", "--keep-going", "--bins", "--message-format=json"])
        .env("CARGO_TARGET_DIR", &target)
        .output()?;
    let mut payloads: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut diagnostics: BTreeMap<String, String> = BTreeMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let Some(target) = message["target"]["name"].as_str() else { continue };
        if message["reason"] != "compiler-message" || message["message"]["level"] != "error" {
            continue;
        }
        let text = message["message"]["message"].as_str().unwrap_or_default();
        if let Some(payload) = text.strip_prefix(PAYLOAD) {
            let payloads = payloads.entry(target.to_owned()).or_default();
            if !payloads.iter().any(|seen| seen == payload) {
                payloads.push(payload.to_owned());
            }
        } else {
            let rendered = message["message"]["rendered"].as_str().unwrap_or(text);
            diagnostics.entry(target.to_owned()).or_default().push_str(rendered);
        }
    }
    let cargo_error = String::from_utf8_lossy(&output.stderr);
    let mut observed = BTreeMap::new();
    for name in bins.keys() {
        let result = payloads.remove(name).ok_or_else(|| {
            diagnostics.remove(name).unwrap_or_else(|| {
                format!("observer crate failed before expansion:\n{cargo_error}")
            })
        });
        observed.insert(name.clone(), result);
    }
    Ok(observed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planner_replaces_the_authored_plan_and_corpus_parameters_are_dropped() {
        let directory = std::env::temp_dir().join(format!("mini-linq-certify-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("case.rs");
        fs::write(
            &path,
            "macro_rules! q { ($($p:tt)*) => { mini_linq::compile! {
                pipeline { $($p)* surface = [cq_ext_x::x]; plan = mini_linq::passes::plan(no_reduce); }
                struct Q; relation R(x: i32); answer(x) :- R(x);
            } } }",
        )
        .unwrap();
        let query = query(&path).unwrap();
        fs::remove_dir_all(&directory).unwrap();
        assert_eq!(query.pipeline.len(), 2);
        let planner = Pipeline::parse(Some("::cq_planners::order(written, fine)")).unwrap();
        assert_eq!(planner.directory, "cq_planners-order-written-fine");
        let block = planner.block(&query).to_string().replace(' ', "");
        assert_eq!(
            block,
            "pipeline{surface=[cq_ext_x::x];plan=::cq_planners::order(written,fine);}"
        );
        let mut roots = BTreeSet::new();
        crate_roots(planner.block(&query), &mut roots);
        assert_eq!(roots, BTreeSet::from(["cq-ext-x".to_owned(), "cq-planners".to_owned()]));
        let default = Pipeline::parse(None).unwrap().block(&query).to_string().replace(' ', "");
        assert!(default.contains("plan=mini_linq::passes::plan(no_reduce)"));
    }

    #[test]
    fn options_require_cases_or_all() {
        assert!(Options::parse(vec![]).is_err());
        assert!(Options::parse(vec!["--all".into(), "triangle".into()]).is_err());
        assert!(Options::parse(vec!["--planner".into()]).is_err());
        let options =
            Options::parse(vec!["--all".into(), "--planner".into(), "cq_planners::order(le)".into()])
                .unwrap();
        assert!(options.cases.is_empty());
        assert_eq!(options.planners, ["cq_planners::order(le)"]);
    }
}
