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
//! `OUT_DIR/manifest.tsv`: `name planner cq_file ra_file rust_verdict rust_detail`.
//! `OUT_DIR/unsupported.tsv`: `name planner reason` for sources or plans that
//! are outside certify's fragment or that the planner refused.
//!
//! The Rust-to-fragment translation duplicates
//! `testkit/cq-testkit/examples/export_sexp.rs` (an example cannot be imported);
//! it is test plumbing, not part of certify's trusted base.

use cq_planners::Planner;
use cq_planners::ra::syntax as cq_syntax;
use cq_syntax::algebra::{BlockOrigin, Theta};
use cq_syntax::constraint::{Comparison, Term};
use cq_syntax::{Capture, Captures, Constraint, EqualityValue, symbol_name};
use cq_testkit::fuzz::{self, Profile};
use cq_testkit::values::Value;
use cq_testkit::{cq, ra};
use quote::ToTokens;
use std::collections::{BTreeMap, BTreeSet};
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
        let database = scenario.case().map(|case| int_db(&case.database())).unwrap_or_default();
        export.source(&name, &program, &database, &BTreeMap::new());
    }
    for case in cq_testkit::CASES.iter().chain(cq_testkit::blocks::CASES) {
        let name = format!("case-{}", case.name);
        let program = case.parse_cq().expect("authored CQ parses");
        export.source(&name, &program, &int_db(&case.database()), &BTreeMap::new());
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
        match database.and_then(|d| Ok((d, parameters?))) {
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
                    writeln!(self.manifest, "{name}\t{planner}\t{cq_file}\t{ra_file}\t{verdict}\t{detail}").unwrap();
                }
                Err(reason) => self.unsupported(name, &planner, &format!("RA': {reason}")),
            }
        }
    }
}

fn int_db(database: &cq_testkit::Database) -> BTreeMap<String, Vec<Vec<String>>> {
    database
        .iter()
        .map(|(name, rows)| (name.clone(), rows.iter().map(|row| row.iter().map(i32::to_string).collect()).collect()))
        .collect()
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

fn ra_document(
    program: &ra::Program,
    database: &BTreeMap<String, Vec<Vec<String>>>,
    parameters: &BTreeMap<String, String>,
) -> Result<String> {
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
    Ok(document("ra", &decls(inputs.into_iter()), database, &declared, parameters, &text))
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
