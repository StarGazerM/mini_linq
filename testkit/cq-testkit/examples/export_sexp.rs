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
//! Its translation of Rust syntax into the fragment of
//! `certify/theories/RustFragment.v` is listed in `certify/FORMAT.md`.

use cq_syntax::algebra::{BlockOrigin, Theta};
use cq_syntax::constraint::{Comparison, Term};
use cq_syntax::{Capture, Captures, Constraint, EqualityValue, symbol_name};
use cq_testkit::fuzz::{self, Profile};
use cq_testkit::values::Value;
use cq_testkit::{cq, cq_semantics, ra, semantics};
use quote::ToTokens;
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
        match cq_document(&program, &int_db(&database), &BTreeMap::new()) {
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
        match ra_document(&plan, &int_db(&database)) {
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
        match cq_document(&program, &int_db(&database), &BTreeMap::new()) {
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
        let database: Result<BTreeMap<String, Vec<Vec<String>>>> = case
            .query
            .schema
            .iter()
            .zip(&case.data)
            .map(|(relation, rows)| {
                Ok((
                    plain_name(&relation.name),
                    rows.iter().map(|row| row.iter().map(typed_value).collect()).collect::<Result<_>>()?,
                ))
            })
            .collect();
        let parameters: Result<BTreeMap<String, String>> = case
            .parameters()
            .into_iter()
            .map(|(name, value)| Ok((plain_name(&name), typed_value(&value)?)))
            .collect();
        let document = database
            .and_then(|database| Ok((database, parameters?)))
            .and_then(|(database, parameters)| cq_document(&program, &database, &parameters));
        match document {
            Ok(text) => {
                let reference: Result<Vec<Vec<String>>> = case
                    .reference()
                    .iter()
                    .map(|row| row.iter().map(typed_value).collect())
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

fn int_db(database: &cq_testkit::Database) -> BTreeMap<String, Vec<Vec<String>>> {
    database.iter().map(|(name, rows)| (name.clone(), int_rows(rows))).collect()
}

fn typed_value(value: &Value) -> Result<String> {
    value
        .as_i128()
        .map(|v| v.to_string())
        .ok_or_else(|| "string-typed value".to_string())
}

fn plain_name(name: &str) -> String {
    name.strip_prefix("r#").unwrap_or(name).to_string()
}

fn name(id: &syn::Ident) -> String {
    symbol_name(id)
}

// ---------------------------------------------------------------------------
// Shared pieces

fn decls<'a>(declarations: impl Iterator<Item = &'a cq_syntax::RelationDecl>) -> String {
    declarations
        .map(|d| {
            let columns: Vec<_> = d.columns.iter().map(|c| name(&c.name)).collect();
            format!("({} {})", name(&d.name), columns.join(" "))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn document(
    kind: &str,
    decls: &str,
    database: &BTreeMap<String, Vec<Vec<String>>>,
    declared: &[String],
    parameters: &BTreeMap<String, String>,
    program: &str,
) -> String {
    let mut text = format!("({kind}\n (decls {decls})\n (params");
    for (name, value) in parameters {
        write!(text, " ({name} {value})").unwrap();
    }
    text.push_str(")\n (db");
    for relation in declared {
        write!(text, "\n  ({relation}").unwrap();
        for row in database.get(relation).into_iter().flatten() {
            write!(text, " ({})", row.join(" ")).unwrap();
        }
        text.push(')');
    }
    writeln!(text, ")\n (program {program}))").unwrap();
    text
}

fn literal(expr: &syn::Expr) -> Result<String> {
    match cq_syntax::rust::unparen(expr) {
        syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(i), .. }) => Ok(i.base10_digits().to_string()),
        syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Bool(b), .. }) => Ok(b.value.to_string()),
        syn::Expr::Unary(syn::ExprUnary { op: syn::UnOp::Neg(_), expr, .. }) => match &**expr {
            syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(i), .. }) => {
                Ok(format!("-{}", i.base10_digits()))
            }
            other => Err(format!("non-integer literal `{}`", other.to_token_stream())),
        },
        other => Err(format!("non-integer literal `{}`", other.to_token_stream())),
    }
}

fn term(t: &Term) -> Result<String> {
    Ok(match t {
        Term::Variable(v) => format!("(var {})", name(v)),
        Term::Literal(l) => format!("(lit {})", literal(l)?),
        Term::Closed(e) => format!("(closed {})", rexpr(e)?),
    })
}

fn comparison(c: &Comparison) -> &'static str {
    match c {
        Comparison::Eq(_) => "=",
        Comparison::Ne(_) => "!=",
        Comparison::Lt(_) => "<",
        Comparison::Le(_) => "<=",
        Comparison::Gt(_) => ">",
        Comparison::Ge(_) => ">=",
    }
}

fn constraint(c: &Constraint) -> Result<String> {
    Ok(match c {
        Constraint::Compare { left, comparison: op, right } => {
            format!("(cmp {} {} {})", comparison(op), term(left)?, term(right)?)
        }
        Constraint::Between { term: t, low, high } => {
            format!("(between {} {} {})", term(t)?, term(low)?, term(high)?)
        }
        Constraint::In { term: t, literals } => {
            let values = literals.iter().map(literal).collect::<Result<Vec<_>>>()?;
            format!("(in {} {})", term(t)?, values.join(" "))
        }
        Constraint::Or(branches) => {
            let mut text = String::from("(or");
            for branch in branches {
                let items = branch.iter().map(constraint).collect::<Result<Vec<_>>>()?;
                write!(text, " ({})", items.join(" ")).unwrap();
            }
            text.push(')');
            text
        }
    })
}

fn eq_value(value: &EqualityValue) -> Result<String> {
    Ok(match value {
        EqualityValue::Variable(v) => format!("(var {})", name(v)),
        EqualityValue::Literal(l) => format!("(lit {})", literal(l)?),
    })
}

fn single_binder(pattern: &syn::Pat) -> Result<String> {
    match pattern {
        syn::Pat::Ident(p) if p.by_ref.is_none() && p.subpat.is_none() => Ok(name(&p.ident)),
        syn::Pat::Type(t) => single_binder(&t.pat),
        syn::Pat::Wild(_) => Ok("_".into()),
        other => Err(format!("destructuring pattern `{}`", other.to_token_stream())),
    }
}

fn captures(captures: &Captures) -> Result<String> {
    let mut items = Vec::new();
    for capture in &captures.items {
        items.push(match capture {
            Capture::Let(binding) => {
                format!("(let {} {})", single_binder(&binding.pattern)?, rexpr(&binding.expression)?)
            }
            Capture::Guard(guard) => format!("(if {})", rexpr(&guard.condition)?),
            Capture::Domain(_) => return Err("code-domain capture (A-Domain)".into()),
        });
    }
    Ok(format!("(captures {})", items.join(" ")))
}

// ---------------------------------------------------------------------------
// Rust fragment (certify/theories/RustFragment.v)

fn path_constant(path: &syn::Path) -> Option<String> {
    let text = path.to_token_stream().to_string().replace(' ', "");
    Some(match text.as_str() {
        "i32::MAX" => i32::MAX.to_string(),
        "i32::MIN" => i32::MIN.to_string(),
        "i64::MAX" => i64::MAX.to_string(),
        "i64::MIN" => i64::MIN.to_string(),
        "u32::MAX" => u32::MAX.to_string(),
        "u32::MIN" | "usize::MIN" | "u64::MIN" => "0".into(),
        "u64::MAX" | "usize::MAX" => u64::MAX.to_string(),
        _ => return None,
    })
}

fn is_identity_call(func: &syn::Expr) -> bool {
    let syn::Expr::Path(p) = func else { return false };
    let text = p.path.to_token_stream().to_string().replace(' ', "");
    matches!(text.as_str(), "std::convert::identity" | "core::convert::identity" | "::std::convert::identity")
}

fn rexpr(expr: &syn::Expr) -> Result<String> {
    use syn::{BinOp, Expr, UnOp};
    Ok(match expr {
        Expr::Paren(p) => rexpr(&p.expr)?,
        Expr::Group(g) => rexpr(&g.expr)?,
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(i), .. }) => format!("(int {})", i.base10_digits()),
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Bool(b), .. }) => format!("(bool {})", b.value),
        Expr::Path(p) if p.qself.is_none() => match p.path.get_ident() {
            Some(id) => format!("(var {})", name(id)),
            None => format!(
                "(int {})",
                path_constant(&p.path).ok_or_else(|| format!("Rust path `{}`", p.to_token_stream()))?
            ),
        },
        Expr::Unary(u) => match u.op {
            UnOp::Neg(_) => format!("(neg {})", rexpr(&u.expr)?),
            UnOp::Not(_) => format!("(not {})", rexpr(&u.expr)?),
            UnOp::Deref(_) => rexpr(&u.expr)?,
            _ => return Err(format!("Rust unary operator in `{}`", u.to_token_stream())),
        },
        Expr::Binary(b) => {
            let op = match b.op {
                BinOp::Add(_) => "+",
                BinOp::Sub(_) => "-",
                BinOp::Mul(_) => "*",
                BinOp::Div(_) => "/",
                BinOp::Rem(_) => "%",
                BinOp::Eq(_) => "==",
                BinOp::Ne(_) => "!=",
                BinOp::Lt(_) => "<",
                BinOp::Le(_) => "<=",
                BinOp::Gt(_) => ">",
                BinOp::Ge(_) => ">=",
                BinOp::And(_) => "&&",
                BinOp::Or(_) => "||",
                _ => return Err(format!("Rust binary operator in `{}`", b.to_token_stream())),
            };
            format!("({op} {} {})", rexpr(&b.left)?, rexpr(&b.right)?)
        }
        // Identity conversions: `x.to_owned()`, `x.clone()`, `Some(x).unwrap()`.
        Expr::MethodCall(m) if m.args.is_empty() && (m.method == "to_owned" || m.method == "clone") => {
            rexpr(&m.receiver)?
        }
        Expr::MethodCall(m) if m.args.is_empty() && m.method == "unwrap" => match &*m.receiver {
            Expr::Call(c) if c.args.len() == 1 && c.func.to_token_stream().to_string() == "Some" => {
                rexpr(&c.args[0])?
            }
            _ => return Err(format!("Rust method call `{}`", m.to_token_stream())),
        },
        Expr::Call(c) if c.args.len() == 1 && is_identity_call(&c.func) => rexpr(&c.args[0])?,
        Expr::Block(b) if b.label.is_none() => block(&b.block, rexpr)?,
        other => return Err(format!("Rust expression kind `{}`", kind(other))),
    })
}

fn block(block: &syn::Block, tail: fn(&syn::Expr) -> Result<String>) -> Result<String> {
    let mut lets = Vec::new();
    let mut result = None;
    for (index, statement) in block.stmts.iter().enumerate() {
        match statement {
            syn::Stmt::Local(local) if local.init.as_ref().is_some_and(|i| i.diverge.is_none()) => {
                let init = local.init.as_ref().unwrap();
                lets.push((single_binder(&local.pat)?, rexpr(&init.expr)?));
            }
            syn::Stmt::Expr(expr, None) if index + 1 == block.stmts.len() => result = Some(tail(expr)?),
            other => return Err(format!("Rust block statement `{}`", other.to_token_stream())),
        }
    }
    let mut text = result.ok_or("Rust block without a tail expression")?;
    for (binder, value) in lets.into_iter().rev() {
        text = format!("(let {binder} {value} {text})");
    }
    Ok(text)
}

fn rgen(expr: &syn::Expr) -> Result<String> {
    use syn::Expr;
    Ok(match expr {
        Expr::Paren(p) => rgen(&p.expr)?,
        Expr::Group(g) => rgen(&g.expr)?,
        Expr::Range(r) => {
            let (Some(lo), Some(hi)) = (&r.start, &r.end) else {
                return Err("unbounded Rust range".into());
            };
            let kind = match r.limits {
                syn::RangeLimits::HalfOpen(_) => "range",
                syn::RangeLimits::Closed(_) => "range=",
            };
            format!("({kind} {} {})", rexpr(lo)?, rexpr(hi)?)
        }
        Expr::Array(a) => {
            let items = a.elems.iter().map(rexpr).collect::<Result<Vec<_>>>()?;
            format!("(vec {})", items.join(" "))
        }
        Expr::Macro(m) if m.mac.path.is_ident("vec") => {
            let items = m
                .mac
                .parse_body_with(syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated)
                .map_err(|e| format!("vec! body: {e}"))?;
            let items = items.iter().map(rexpr).collect::<Result<Vec<_>>>()?;
            format!("(vec {})", items.join(" "))
        }
        Expr::Call(c)
            if c.args.is_empty()
                && matches!(&*c.func, Expr::Path(p)
                    if p.path.segments.last().is_some_and(|s| s.ident == "empty")) =>
        {
            "(vec)".into()
        }
        Expr::MethodCall(m) if m.method == "map" && m.args.len() == 1 => {
            let Expr::Closure(closure) = &m.args[0] else {
                return Err("Rust map without a closure".into());
            };
            if closure.inputs.len() != 1 {
                return Err("Rust closure arity".into());
            }
            format!(
                "(map {} {} {})",
                single_binder(&closure.inputs[0])?,
                rgen(&m.receiver)?,
                rexpr(&closure.body)?
            )
        }
        Expr::Block(b) if b.label.is_none() => block(&b.block, rgen)?,
        other => return Err(format!("Rust iterable kind `{}`", kind(other))),
    })
}

fn kind(expr: &syn::Expr) -> String {
    let text = format!("{expr:?}");
    text.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("?").to_string()
}

// ---------------------------------------------------------------------------
// CQ_NF

fn cq_document(
    program: &cq::Program,
    database: &BTreeMap<String, Vec<Vec<String>>>,
    parameters: &BTreeMap<String, String>,
) -> Result<String> {
    let normal = cq::normal::normalize(program).map_err(|e| format!("normalize: {e}"))?;
    cq::normal::check(&normal).map_err(|e| format!("WF-NF: {e}"))?;
    let query = &normal.query;
    if query.group.is_some() {
        return Err("aggregation (group)".into());
    }
    let mut logical = BTreeSet::new();
    binders(&query.body, &mut logical);
    let head = query
        .head
        .args
        .iter()
        .map(|a| cq::rust::variable(a).map(name).ok_or("non-variable head argument"))
        .collect::<Result<Vec<_>, _>>()?;
    let body = items(&query.body, &logical)?;
    let text = format!(
        "(query (head {}) (body {}) {})",
        head.join(" "),
        body,
        captures(&query.captures)?
    );
    let inputs: Vec<_> = normal.inputs().collect();
    let declared: Vec<String> = inputs.iter().map(|d| name(&d.name)).collect();
    Ok(document("cq", &decls(inputs.into_iter()), database, &declared, parameters, &text))
}

fn binders(body: &cq_syntax::CommaList<cq::BodyItem>, out: &mut BTreeSet<String>) {
    for item in body {
        match item {
            cq::BodyItem::Positive { atom } => out.extend(atom.variables().map(name)),
            cq::BodyItem::Let(l) => out.extend(cq::rust::bindings(&l.pattern).iter().map(name)),
            cq::BodyItem::For(f) => out.extend(cq::rust::bindings(&f.pattern).iter().map(name)),
            cq::BodyItem::Block(b) => b.branches.iter().for_each(|branch| binders(&branch.body, out)),
            _ => (),
        }
    }
}

fn items(body: &cq_syntax::CommaList<cq::BodyItem>, logical: &BTreeSet<String>) -> Result<String> {
    Ok(body
        .iter()
        .map(|item| body_item(item, logical))
        .collect::<Result<Vec<_>>>()?
        .join(" "))
}

fn body_item(item: &cq::BodyItem, logical: &BTreeSet<String>) -> Result<String> {
    use cq::BodyItem;
    Ok(match item {
        BodyItem::Positive { atom } => {
            let mut text = format!("(atom {}", name(&atom.relation));
            for argument in &atom.args {
                match cq::rust::variable(argument) {
                    Some(v) => write!(text, " (var {})", name(v)).unwrap(),
                    None => write!(text, " (lit {})", literal(argument)?).unwrap(),
                }
            }
            text + ")"
        }
        BodyItem::Negation(negation) => {
            let mut text = format!("(not {}", name(&negation.atom.relation));
            for argument in &negation.atom.args {
                let argument = cq::rust::unparen(argument);
                if matches!(argument, syn::Expr::Infer(_)) {
                    text.push_str(" _");
                } else if let Some(v) = cq::rust::variable(argument).filter(|v| logical.contains(&name(v))) {
                    write!(text, " (var {})", name(v)).unwrap();
                } else if cq_syntax::equality::literal(argument) {
                    write!(text, " (lit {})", literal(argument)?).unwrap();
                } else {
                    write!(text, " (closed {})", rexpr(argument)?).unwrap();
                }
            }
            text + ")"
        }
        BodyItem::Equality(e) => format!("(identity {} {})", name(&e.left), eq_value(&e.right)?),
        BodyItem::Constraint(c) => format!("(where {})", constraint(c)?),
        BodyItem::Filter(f) => format!("(if {})", rexpr(&f.condition)?),
        BodyItem::Let(l) => format!("(let {} {})", single_binder(&l.pattern)?, rexpr(&l.expression)?),
        BodyItem::For(f) => format!("(for {} {})", single_binder(&f.pattern)?, rgen(&f.expression)?),
        BodyItem::Block(b) => {
            let kind = match b.kind {
                cq::blocks::Kind::Union => "union",
                cq::blocks::Kind::Fallback => "fallback",
            };
            let branches = b
                .branches
                .iter()
                .map(|branch| Ok(format!("({})", items(&branch.body, logical)?)))
                .collect::<Result<Vec<_>>>()?;
            format!("({kind} {})", branches.join(" "))
        }
        BodyItem::Aggregate(_) => return Err("aggregate clause".into()),
        BodyItem::Extension { .. } => return Err("unexpanded extension clause".into()),
    })
}

// ---------------------------------------------------------------------------
// RA′

fn ra_document(program: &ra::Program, database: &BTreeMap<String, Vec<Vec<String>>>) -> Result<String> {
    let plan = &program.plan;
    let output_relation = name(&plan.output.head.relation);
    let inputs: Vec<_> = plan
        .declarations
        .iter()
        .filter(|d| name(&d.name) != output_relation)
        .collect();
    let declared: Vec<String> = inputs.iter().map(|d| name(&d.name)).collect();
    let mut defs = Vec::new();
    for definition in &plan.definitions {
        defs.push(format!("({} {})", name(&definition.result), operator(&definition.operator)?));
    }
    let head = plan
        .output
        .head
        .args
        .iter()
        .map(|a| cq::rust::variable(a).map(name).ok_or("non-variable output argument"))
        .collect::<Result<Vec<_>, _>>()?;
    let text = format!(
        "(plan {} (defs {}) (output {} ({})))",
        captures(&plan.captures)?,
        defs.join(" "),
        name(&plan.output.input),
        head.join(" ")
    );
    Ok(document("ra", &decls(inputs.into_iter()), database, &declared, &BTreeMap::new(), &text))
}

fn names<'a>(ids: impl IntoIterator<Item = &'a syn::Ident>) -> String {
    format!("({})", ids.into_iter().map(name).collect::<Vec<_>>().join(" "))
}

fn scope(environment: &Option<cq_syntax::algebra::Environment>) -> String {
    environment.as_ref().map_or_else(|| "none".into(), |e| names(&e.variables))
}

fn theta(condition: &Theta) -> Result<String> {
    let equalities = condition
        .equalities
        .iter()
        .map(|e| Ok(format!("({} {})", name(&e.left), eq_value(&e.right)?)))
        .collect::<Result<Vec<_>>>()?;
    let constraints = condition.constraints.iter().map(constraint).collect::<Result<Vec<_>>>()?;
    Ok(format!("({}) ({})", equalities.join(" "), constraints.join(" ")))
}

fn origin(origin: &Option<BlockOrigin>) -> String {
    let Some(o) = origin else { return "none".into() };
    format!(
        "(block (free {}) (interface {}) (fallback {}) (over {}) (domain {}))",
        o.free.iter().map(name).collect::<Vec<_>>().join(" "),
        o.interface.iter().map(name).collect::<Vec<_>>().join(" "),
        o.fallback.is_some(),
        o.over.as_ref().map_or_else(|| "none".into(), |c| name(&c.prefix)),
        o.domain.as_ref().map_or_else(|| "none".into(), |d| name(&d.input)),
    )
}

fn operator(op: &ra::Operator) -> Result<String> {
    use ra::Operator;
    Ok(match op {
        Operator::Unit(_) => "(unit)".into(),
        Operator::Rename(r) => {
            let mapping: Vec<_> = r
                .mapping
                .iter()
                .map(|m| format!("({} {})", name(&m.source), name(&m.target)))
                .collect();
            let mut constants = Vec::new();
            for c in r.constants.iter().flat_map(|c| c.bindings.iter()) {
                if matches!(c.value, Term::Variable(_)) {
                    return Err("occurrence constant naming a variable".into());
                }
                constants.push(format!("({} {})", name(&c.column), term(&c.value)?));
            }
            format!("(rename {} ({}) ({}))", name(&r.relation), mapping.join(" "), constants.join(" "))
        }
        Operator::NaturalJoin(j) => format!("(join {} {})", name(&j.left), name(&j.right)),
        Operator::Semijoin(j) => format!("(semijoin {} {})", name(&j.left), name(&j.right)),
        Operator::Project(p) => format!("(project {} {})", name(&p.input), names(&p.attributes)),
        Operator::Select(s) => format!("(select {} {})", name(&s.input), theta(&s.condition)?),
        Operator::Guard(g) => format!(
            "(guard {} {} {})",
            name(&g.input),
            rexpr(&g.condition)?,
            scope(&g.environment)
        ),
        Operator::Bind(b) => {
            let binder = single_binder(&b.pattern)?;
            if b.for_token.is_some() {
                format!("(bind-for {} {binder} {} {})", name(&b.input), rgen(&b.expression)?, scope(&b.environment))
            } else {
                format!("(bind {} {binder} {} {})", name(&b.input), rexpr(&b.expression)?, scope(&b.environment))
            }
        }
        Operator::Union(u) => format!("(union {} {})", names(&u.operands), origin(&u.origin)),
        Operator::Anti(a) => format!("(anti {} {} {})", names(&a.columns), name(&a.left), name(&a.right)),
        Operator::Group(_) => return Err("aggregation (group)".into()),
    })
}
