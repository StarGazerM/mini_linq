//! Export the testkit corpus to `certify`'s S-expression format
//! (`certify/FORMAT.md`) together with the answers of the Rust oracles.
//!
//! ```text
//! cargo run -p cq-testkit --example export_sexp -- OUT_DIR [FUZZ_SEEDS]
//! ```
//!
//! Sources:
//! * every corpus scenario (`SCENARIOS` and `blocks::SCENARIOS`): its CQ
//!   normalised by `cq::normal::normalize` (CQ_NF) and its authored RA′ plan,
//!   with the scenario's authored case data;
//! * every authored case (`CASES` and `blocks::CASES`): its CQ_NF;
//! * fuzz seeds `0..FUZZ_SEEDS` (default 1000) of `fuzz::generate_with(seed,
//!   &Profile::quick())`: CQ_NF, typed data and closed host parameters.
//!
//! Expected answers come from the authored case answers, `cq_semantics`
//! (written CQ), `semantics` (RA′ DAG) and the fuzz G3 reference
//! (`Case::reference`).  `OUT_DIR/manifest.tsv` lists one comparison per line:
//! `mode  name  input  expected  oracle`.  Cases outside the supported
//! fragment are listed with their reason in `OUT_DIR/unsupported.tsv`.
//!
//! This exporter is test plumbing; it is not part of certify's trusted base.
//! The encoding is `cq_testkit::certify`; its translation of Rust syntax into
//! the fragment of `certify/theories/RustFragment.v` is listed in
//! `certify/FORMAT.md`.

use cq_testkit::certify::{cq_document, fuzz_inputs, int_database, ra_document, typed_value};
use cq_testkit::fuzz::{self, Profile};
use cq_testkit::{cq, cq_semantics, semantics};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

type Result<T, E = String> = std::result::Result<T, E>;

fn main() {
    let mut args = std::env::args().skip(1);
    let out: PathBuf = args.next().unwrap_or_else(|| "target/certify-export".into()).into();
    let seeds: u64 = args
        .next()
        .map(|s| s.parse().expect("FUZZ_SEEDS is a number"))
        .unwrap_or(1000);
    if out.exists() {
        std::fs::remove_dir_all(&out).expect("clear output directory");
    }
    std::fs::create_dir_all(out.join("cases")).expect("create output directory");
    let mut export = Export {
        out,
        manifest: String::new(),
        unsupported: String::new(),
        reasons: BTreeMap::new(),
        exported: BTreeMap::new(),
        rejected: BTreeMap::new(),
        oracle_disagreements: Vec::new(),
    };

    // A panicking oracle is reported as "oracle unavailable", not printed.
    std::panic::set_hook(Box::new(|_| {}));

    for scenario in cq_testkit::SCENARIOS.iter().chain(cq_testkit::blocks::SCENARIOS) {
        export.scenario(scenario);
    }
    for case in cq_testkit::CASES.iter().chain(cq_testkit::blocks::CASES) {
        export.case(case);
    }
    for seed in 0..seeds {
        export.fuzz(seed);
    }
    export.finish();
}

struct Export {
    out: PathBuf,
    manifest: String,
    unsupported: String,
    reasons: BTreeMap<String, usize>,
    exported: BTreeMap<&'static str, usize>,
    rejected: BTreeMap<&'static str, usize>,
    oracle_disagreements: Vec<String>,
}

impl Export {
    fn write(&self, file: &str, contents: &str) -> String {
        let path = Path::new("cases").join(file);
        std::fs::write(self.out.join(&path), contents).expect("write case file");
        path.display().to_string()
    }

    fn reject(&mut self, source: &'static str, name: &str, mode: &str, reason: String) {
        *self.rejected.entry(source).or_default() += 1;
        *self.reasons.entry(format!("{source}: {reason}")).or_default() += 1;
        writeln!(self.unsupported, "{source}\t{name}\t{mode}\t{reason}").unwrap();
    }

    fn expect(&mut self, mode: &str, name: &str, input: &str, oracle: &str, rows: &[Vec<String>]) {
        let mut lines: Vec<String> = rows.iter().map(|row| format!("({})", row.join(" "))).collect();
        lines.sort();
        lines.dedup();
        let mut text = lines.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        let expected = self.write(&format!("{name}.{mode}.{oracle}.expected"), &text);
        writeln!(self.manifest, "{mode}\t{name}\t{input}\t{expected}\t{oracle}").unwrap();
    }

    fn scenario(&mut self, scenario: &cq_testkit::Scenario) {
        let name = format!("scenario-{}", scenario.name);
        let case = scenario.case().expect("built-in scenarios have a case");
        let database = case.database();
        let authored = int_rows(&case.expected_rows());
        let program = scenario.parse_cq().expect("corpus CQ parses");
        let oracle = run_oracle(|| cq_semantics::evaluate_cq(&program, &database)).map(|rows| int_rows(&rows));
        self.note_oracle(&name, "cq-oracle", &oracle, &authored);
        match cq_document(&program, &int_database(&database), &BTreeMap::new()) {
            Ok(text) => {
                let input = self.write(&format!("{name}.cq.sexp"), &text);
                *self.exported.entry("scenario CQ_NF").or_default() += 1;
                self.expect("cq", &name, &input, "authored", &authored);
                if let Ok(rows) = &oracle {
                    self.expect("cq", &name, &input, "cq-oracle", rows);
                }
            }
            Err(reason) => self.reject("scenario CQ_NF", &name, "cq", reason),
        }
        let plan = scenario.parse_ra().expect("corpus RA parses");
        let ra_oracle =
            run_oracle(|| semantics::evaluate_ra(&plan, &database).output).map(|rows| int_rows(&rows));
        self.note_oracle(&name, "ra-oracle", &ra_oracle, &authored);
        match ra_document(&plan, &int_database(&database), &BTreeMap::new()) {
            Ok(text) => {
                let input = self.write(&format!("{name}.ra.sexp"), &text);
                *self.exported.entry("scenario RA'").or_default() += 1;
                self.expect("ra", &name, &input, "authored", &authored);
                if let Ok(rows) = &ra_oracle {
                    self.expect("ra", &name, &input, "ra-oracle", rows);
                }
            }
            Err(reason) => self.reject("scenario RA'", &name, "ra", reason),
        }
    }

    fn case(&mut self, case: &cq_testkit::Case) {
        let name = format!("case-{}", case.name);
        let database = case.database();
        let authored = int_rows(&case.expected_rows());
        let program = case.parse_cq().expect("authored CQ parses");
        let oracle = run_oracle(|| cq_semantics::evaluate_cq(&program, &database)).map(|rows| int_rows(&rows));
        self.note_oracle(&name, "cq-oracle", &oracle, &authored);
        match cq_document(&program, &int_database(&database), &BTreeMap::new()) {
            Ok(text) => {
                let input = self.write(&format!("{name}.cq.sexp"), &text);
                *self.exported.entry("authored case CQ_NF").or_default() += 1;
                self.expect("cq", &name, &input, "authored", &authored);
                if let Ok(rows) = &oracle {
                    self.expect("cq", &name, &input, "cq-oracle", rows);
                }
            }
            Err(reason) => self.reject("authored case CQ_NF", &name, "cq", reason),
        }
    }

    fn fuzz(&mut self, seed: u64) {
        let name = format!("fuzz-{seed}");
        let case = fuzz::generate_with(seed, &Profile::quick());
        let program: cq::Program = match syn::parse_str(&case.cq()) {
            Ok(program) => program,
            Err(error) => return self.reject("fuzz CQ_NF", &name, "cq", format!("parse: {error}")),
        };
        let document = fuzz_inputs(&case)
            .and_then(|(database, parameters)| cq_document(&program, &database, &parameters));
        match document {
            Ok(text) => {
                // A min/max fold is `Option<T>`; the reference holds the
                // inner value of a (nonempty) group, certify writes `(some v)`.
                let types = case.output_types();
                let reference: Result<Vec<Vec<String>>> = case
                    .reference()
                    .iter()
                    .map(|row| {
                        row.iter()
                            .zip(&types)
                            .map(|(value, ty)| {
                                typed_value(value).map(|v| if ty.optional { format!("(some {v})") } else { v })
                            })
                            .collect()
                    })
                    .collect();
                match reference {
                    Ok(rows) => {
                        let input = self.write(&format!("{name}.cq.sexp"), &text);
                        *self.exported.entry("fuzz CQ_NF").or_default() += 1;
                        self.expect("cq", &name, &input, "fuzz-reference", &rows);
                    }
                    Err(reason) => self.reject("fuzz CQ_NF", &name, "cq", reason),
                }
            }
            Err(reason) => self.reject("fuzz CQ_NF", &name, "cq", reason),
        }
    }

    fn note_oracle(&mut self, name: &str, oracle: &str, rows: &Result<Vec<Vec<String>>>, authored: &[Vec<String>]) {
        match rows {
            Ok(rows) => {
                let a: BTreeSet<_> = rows.iter().collect();
                let b: BTreeSet<_> = authored.iter().collect();
                if a != b {
                    self.oracle_disagreements.push(format!("{name}: {oracle} differs from the authored answer"));
                }
            }
            Err(reason) => {
                *self.reasons.entry(format!("{oracle} unavailable: {reason}")).or_default() += 1;
            }
        }
    }

    fn finish(self) {
        std::fs::write(self.out.join("manifest.tsv"), &self.manifest).expect("write manifest");
        std::fs::write(self.out.join("unsupported.tsv"), &self.unsupported).expect("write unsupported");
        let mut summary = String::new();
        for (source, count) in &self.exported {
            writeln!(summary, "exported\t{source}\t{count}").unwrap();
        }
        for (source, count) in &self.rejected {
            writeln!(summary, "out-of-fragment\t{source}\t{count}").unwrap();
        }
        for (reason, count) in &self.reasons {
            writeln!(summary, "reason\t{count}\t{reason}").unwrap();
        }
        for line in &self.oracle_disagreements {
            writeln!(summary, "oracle-disagreement\t{line}").unwrap();
        }
        writeln!(summary, "comparisons\t{}", self.manifest.lines().count()).unwrap();
        std::fs::write(self.out.join("summary.tsv"), &summary).expect("write summary");
        print!("{summary}");
    }
}

fn run_oracle<T>(f: impl FnOnce() -> T) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|payload| {
        payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into())
    })
}

fn int_rows(rows: &cq_testkit::Rows) -> Vec<Vec<String>> {
    rows.iter().map(|row| row.iter().map(i32::to_string).collect()).collect()
}
