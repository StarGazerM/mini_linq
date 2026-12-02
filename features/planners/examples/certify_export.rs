//! Export real planner outputs for `certify ra-validate` (certify/validate.sh).
//!
//! ```text
//! cargo run -p cq-planners --example certify_export -- OUT_DIR [FUZZ_SEEDS]
//! ```
//!
//! Sources: every corpus scenario (`SCENARIOS` + `blocks::SCENARIOS`), every
//! authored case (`CASES` + `blocks::CASES`) and fuzz seeds `0..FUZZ_SEEDS`
//! (default 200) of `fuzz::generate_with(seed, &Profile::quick())`.
//!
//! For each source it writes the CQ_NF (`cq::normal::normalize`) and, for each
//! planner, the RA′ it produces, in `certify/FORMAT.md` syntax:
//!
//! * `prefix`: the default Plan-Prefix (`cq_planning::compile_prefix_with_steps`
//!   with `PlanOptions::default()`: cq-order, cq-reduce, cq-relational-lowering);
//! * every `cq_planners::Planner` (written/hypergraph/transfer/le/prefix*/
//!   elimination × coarse/fine) through `compile_with_steps`;
//! * `<planner>.lowered`: for the planners whose pipeline applies
//!   `cq-ra-rewrites` (hypergraph and transfer: `simplify_reductions`; le:
//!   `simplify_expansions`), the relational-lowering output before the rewrite.
//!   The planner's own entry is then the rewrite output.
//!
//! The Rust verdict is `cq_planners::check(source, target)`: the written-order
//! reference compared with the target by `ra::check_rewrite`.
//!
//! Next to each document it writes the program's token text
//! (`{name}.cq.tokens` for the source CQ, `{name}.{planner}.ra.tokens` for each
//! plan: `ToTokens`, printed by proc-macro2), which validate.sh reads back with
//! `certify ra-text-check` to compare certify's token-text reading with the
//! encoder.
//!
//! `OUT_DIR/manifest.tsv`: `name planner cq_file ra_file rust_verdict rust_detail`.
//! `OUT_DIR/unsupported.tsv`: `name planner reason` for sources or plans that
//! are outside certify's fragment or that the planner refused.
//!
//! The encoding is `cq_testkit::certify`, shared with the corpus exporter and
//! `cargo xtask certify`; it is test plumbing, not part of certify's trusted
//! base for this export.

use cq_planners::Planner;
use cq_testkit::certify::{cq_document, fuzz_inputs, int_database, ra_document};
use cq_testkit::fuzz::{self, Profile};
use cq_testkit::{cq, ra};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

type Result<T, E = String> = std::result::Result<T, E>;

fn main() {
    let mut args = std::env::args().skip(1);
    let out: PathBuf = args.next().unwrap_or_else(|| "target/certify-validate".into()).into();
    let seeds: u64 = args
        .next()
        .map(|s| s.parse().expect("FUZZ_SEEDS is a number"))
        .unwrap_or(200);
    if out.exists() {
        std::fs::remove_dir_all(&out).expect("clear output directory");
    }
    std::fs::create_dir_all(out.join("cases")).expect("create output directory");
    let mut export = Export { out, manifest: String::new(), unsupported: String::new() };
    std::panic::set_hook(Box::new(|_| {}));

    for scenario in cq_testkit::SCENARIOS.iter().chain(cq_testkit::blocks::SCENARIOS) {
        let name = format!("scenario-{}", scenario.name);
        let program = scenario.parse_cq().expect("corpus CQ parses");
        let database = scenario.case().map(|case| int_database(&case.database())).unwrap_or_default();
        export.source(&name, &program, &database, &BTreeMap::new());
    }
    for case in cq_testkit::CASES.iter().chain(cq_testkit::blocks::CASES) {
        let name = format!("case-{}", case.name);
        let program = case.parse_cq().expect("authored CQ parses");
        export.source(&name, &program, &int_database(&case.database()), &BTreeMap::new());
    }
    for seed in 0..seeds {
        let name = format!("fuzz-{seed}");
        let case = fuzz::generate_with(seed, &Profile::quick());
        let program: cq::Program = match syn::parse_str(&case.cq()) {
            Ok(program) => program,
            Err(error) => {
                export.unsupported(&name, "*", &format!("parse: {error}"));
                continue;
            }
        };
        match fuzz_inputs(&case) {
            Ok((database, parameters)) => export.source(&name, &program, &database, &parameters),
            Err(reason) => export.unsupported(&name, "*", &reason),
        }
    }
    std::fs::write(export.out.join("manifest.tsv"), &export.manifest).expect("write manifest");
    std::fs::write(export.out.join("unsupported.tsv"), &export.unsupported).expect("write unsupported");
    println!(
        "certify_export: {} plans, {} unsupported",
        export.manifest.lines().count(),
        export.unsupported.lines().count()
    );
}

struct Export {
    out: PathBuf,
    manifest: String,
    unsupported: String,
}

fn guarded<T>(f: impl FnOnce() -> syn::Result<T>) -> Result<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(one_line(&error.to_string())),
        Err(payload) => Err(format!(
            "panic: {}",
            payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_default()
        )),
    }
}

fn one_line(text: &str) -> String {
    text.replace(['\n', '\t'], " ")
}

impl Export {
    fn write(&self, file: &str, contents: &str) -> String {
        let path = Path::new("cases").join(file);
        std::fs::write(self.out.join(&path), contents).expect("write case file");
        path.display().to_string()
    }

    fn unsupported(&mut self, name: &str, planner: &str, reason: &str) {
        writeln!(self.unsupported, "{name}\t{planner}\t{}", one_line(reason)).unwrap();
    }

    fn source(
        &mut self,
        name: &str,
        program: &cq::Program,
        database: &BTreeMap<String, Vec<Vec<String>>>,
        parameters: &BTreeMap<String, String>,
    ) {
        self.write(&format!("{name}.cq.tokens"), &quote::ToTokens::to_token_stream(program).to_string());
        let cq_file = match cq_document(program, database, parameters) {
            Ok(text) => self.write(&format!("{name}.cq.sexp"), &text),
            Err(reason) => return self.unsupported(name, "*", &format!("CQ_NF: {reason}")),
        };
        let mut plans: Vec<(String, Result<ra::Program>)> = Vec::new();
        match guarded(|| cq_planning::compile_prefix_with_steps(program, &cq_planning::PlanOptions::default())) {
            Ok((target, ..)) => plans.push(("prefix".into(), Ok(target))),
            Err(reason) => plans.push(("prefix".into(), Err(reason))),
        }
        for planner in Planner::ALL {
            match guarded(|| cq_planners::compile_with_steps(program, planner)) {
                Ok((target, _, _, lowered, _)) => {
                    if matches!(planner, Planner::Hypergraph | Planner::Transfer | Planner::Le) {
                        plans.push((format!("{}.lowered", planner.name()), Ok(lowered)));
                    }
                    plans.push((planner.name().into(), Ok(target)));
                }
                Err(reason) => plans.push((planner.name().into(), Err(reason))),
            }
        }
        for (planner, plan) in plans {
            let plan = match plan {
                Ok(plan) => plan,
                Err(reason) => {
                    self.unsupported(name, &planner, &format!("planner: {reason}"));
                    continue;
                }
            };
            let (verdict, detail) = match guarded(|| cq_planners::check(program, &plan)) {
                Ok(()) => ("accept", String::new()),
                Err(reason) => ("reject", reason),
            };
            match ra_document(&plan, database, parameters) {
                Ok(text) => {
                    let ra_file = self.write(&format!("{name}.{planner}.ra.sexp"), &text);
                    self.write(
                        &format!("{name}.{planner}.ra.tokens"),
                        &quote::ToTokens::to_token_stream(&plan).to_string(),
                    );
                    writeln!(self.manifest, "{name}\t{planner}\t{cq_file}\t{ra_file}\t{verdict}\t{detail}").unwrap();
                }
                Err(reason) => self.unsupported(name, &planner, &format!("RA': {reason}")),
            }
        }
    }
}
