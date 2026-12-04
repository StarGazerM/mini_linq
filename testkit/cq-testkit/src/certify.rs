//! Encoding of CQ_NF and RA′ programs into `certify`'s S-expression format
//! (`certify/FORMAT.md`), shared by every producer of certify inputs: the
//! corpus exporter (`examples/export_sexp.rs`), the planner exporter
//! (`cq-planners` `examples/certify_export.rs`) and `cargo xtask certify`.
//!
//! [`cq_document`] normalises its input with `cq::normal::normalize` and checks
//! the result with `cq::normal::check` before encoding, so certify always
//! starts from CQ_NF. [`ra_document`] encodes an RA′ program as written.
//! Both return `Err(reason)` for programs outside certify's fragment
//! (aggregate `agg` clauses, extension clauses, destructuring patterns,
//! Rust syntax outside `certify/theories/RustFragment.v`). A-Domain captures
//! encode as `(let k (domain "KEY" FN OPERAND))` and a literal at a
//! code-domain column of a positive atom as its recorded code capture
//! `(closed (var k))` (FORMAT.md).
//!
//! The translation of Rust syntax into the fragment is syntactic and listed in
//! `certify/FORMAT.md`. This encoder is not verified: a certify verdict is
//! about the encoded documents, so the encoder is part of the trusted base of
//! every verdict (`certify/README.md`).

use crate::fuzz;
use crate::values::Value;
use crate::{cq, ra};
use cq_syntax::algebra::{BlockOrigin, Theta};
use cq_syntax::constraint::{Comparison, Term};
use cq_syntax::{Capture, Captures, Constraint, EqualityValue, symbol_name};
use quote::ToTokens;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

type Result<T, E = String> = std::result::Result<T, E>;

/// Positional tuples per input relation, every value already in certify syntax.
pub type Database = BTreeMap<String, Vec<Vec<String>>>;
/// Closed host parameters (name, value in certify syntax).
pub type Parameters = BTreeMap<String, String>;

/// The `(cq ...)` document of `program`'s normal form.
pub fn cq_document(program: &cq::Program, database: &Database, parameters: &Parameters) -> Result<String> {
    let normal = cq::normal::normalize(program).map_err(|e| format!("normalize: {e}"))?;
    cq::normal::check(&normal).map_err(|e| format!("WF-NF: {e}"))?;
    let query = &normal.query;
    let mut logical = BTreeSet::new();
    binders(&query.body, &mut logical);
    let head = query
        .head
        .args
        .iter()
        .map(|a| cq::rust::variable(a).map(name).ok_or("non-variable head argument"))
        .collect::<Result<Vec<_>, _>>()?;
    let domains: Domains = normal
        .declarations
        .iter()
        .map(|d| (name(&d.name), d.columns.iter().map(|c| c.domain.as_ref().and_then(|d| d.id)).collect()))
        .collect();
    let context = Context { logical: &logical, domains: &domains, captures: &query.captures };
    // Out of the fragment as on the token path (`SurfaceConcrete.normalize_any`):
    // a grouped query whose valuation reads a variable at a code-domain column
    // (min/max fold over codes; certify/README.md "Code domains", finding 2).
    if let Some(group) = &query.group {
        let mut coded = BTreeSet::new();
        coded_variables(&query.body, &domains, &mut coded);
        if group.valuation.iter().any(|v| coded.contains(&name(v))) {
            return Err("a grouped query over code-domain variables".into());
        }
    }
    let body = items(&query.body, &context)?;
    let group = match &query.group {
        Some(group) => format!(
            " (group (valuation {}) (keys {}) (aggs {}))",
            group.valuation.iter().map(name).collect::<Vec<_>>().join(" "),
            group.keys.iter().map(name).collect::<Vec<_>>().join(" "),
            aggregates(&group.aggregates)?
        ),
        None => String::new(),
    };
    let text = format!(
        "(query (head {}) (body {}) {}{group})",
        head.join(" "),
        body,
        captures(&query.captures)?
    );
    let inputs: Vec<_> = normal.inputs().collect();
    let declared: Vec<String> = inputs.iter().map(|d| name(&d.name)).collect();
    Ok(document("cq", &decls(inputs.into_iter()), database, &declared, parameters, &text))
}

/// The `(ra ...)` document of `program`.
pub fn ra_document(program: &ra::Program, database: &Database, parameters: &Parameters) -> Result<String> {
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

/// The authored integer database of a corpus scenario or case.
pub fn int_database(database: &crate::Database) -> Database {
    database
        .iter()
        .map(|(name, rows)| (name.clone(), rows.iter().map(|row| row.iter().map(i32::to_string).collect()).collect()))
        .collect()
}

/// A typed fuzz value: integers, and strings as `(str "..")`.
pub fn typed_value(value: &Value) -> Result<String> {
    match value {
        Value::Str(s) => Ok(format!("(str {})", quote_str(s))),
        other => other.as_i128().map(|v| v.to_string()).ok_or_else(|| "untyped value".to_string()),
    }
}

/// A quoted S-expression string: `\` and `"` escaped by `\` (certify/bin/sexp.ml).
fn quote_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// The database and closed host parameters of a fuzz case.
pub fn fuzz_inputs(case: &fuzz::Case) -> Result<(Database, Parameters)> {
    let database: Result<Database> = case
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
    let parameters: Result<Parameters> = case
        .parameters()
        .into_iter()
        .map(|(name, value)| Ok((plain_name(&name), typed_value(&value)?)))
        .collect();
    Ok((database?, parameters?))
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
    database: &Database,
    declared: &[String],
    parameters: &Parameters,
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
        syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Ok(format!("(str {})", quote_str(&s.value()))),
        syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Char(c), .. }) => {
            Ok(format!("(char {})", quote_str(&c.value().to_string())))
        }
        syn::Expr::Unary(syn::ExprUnary { op: syn::UnOp::Neg(_), expr, .. }) => match &**expr {
            syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(i), .. }) => {
                Ok(format!("-{}", i.base10_digits()))
            }
            other => Err(format!("literal `-{}`", other.to_token_stream())),
        },
        other => Err(format!("literal `{}`", other.to_token_stream())),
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
            Capture::Domain(domain) => {
                let function = match domain.function {
                    cq_syntax::capture::DomainFunction::Exact => "exact",
                    cq_syntax::capture::DomainFunction::Lower => "lower",
                    cq_syntax::capture::DomainFunction::Upper => "upper",
                    cq_syntax::capture::DomainFunction::Ordered => {
                        return Err("domain function `ordered`".into());
                    }
                };
                format!(
                    "(let {} (domain {} {function} {}))",
                    name(&domain.name),
                    quote_str(&domain_key(&domain.domain.expression)?),
                    rexpr(&domain.operand)?
                )
            }
        });
    }
    Ok(format!("(captures {})", items.join(" ")))
}

/// The key of a code domain: its expression printed canonically, the same
/// text as certify's `Raw.rx_key` reads from the token text (paths, calls,
/// field accesses, method calls, string and character literals).
fn domain_key(expr: &syn::Expr) -> Result<String> {
    use syn::{Expr, Lit};
    let args = |list: &syn::punctuated::Punctuated<Expr, syn::Token![,]>| -> Result<String> {
        Ok(list.iter().map(domain_key).collect::<Result<Vec<_>>>()?.join(","))
    };
    let escape = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\'', "\\'");
    Ok(match expr {
        Expr::Group(g) => domain_key(&g.expr)?,
        Expr::Paren(p) => format!("({})", domain_key(&p.expr)?),
        Expr::Path(p) if p.qself.is_none() && p.path.segments.iter().all(|s| s.arguments.is_none()) => {
            let segments: Vec<_> = p.path.segments.iter().map(|s| name(&s.ident)).collect();
            format!("{}{}", if p.path.leading_colon.is_some() { "::" } else { "" }, segments.join("::"))
        }
        Expr::Lit(syn::ExprLit { lit: Lit::Str(s), .. }) => format!("\"{}\"", escape(&s.value())),
        Expr::Lit(syn::ExprLit { lit: Lit::Char(c), .. }) => format!("'{}'", escape(&c.value().to_string())),
        Expr::Lit(syn::ExprLit { lit: Lit::Bool(b), .. }) => b.value.to_string(),
        Expr::Field(f) => match &f.member {
            syn::Member::Named(field) => format!("{}.{}", domain_key(&f.base)?, name(field)),
            syn::Member::Unnamed(_) => return Err("code domain expression with a tuple field".into()),
        },
        Expr::MethodCall(m) if m.turbofish.is_none() => {
            format!("{}.{}({})", domain_key(&m.receiver)?, name(&m.method), args(&m.args)?)
        }
        Expr::Call(c) => format!("{}({})", domain_key(&c.func)?, args(&c.args)?),
        Expr::Unary(syn::ExprUnary { op: syn::UnOp::Deref(_), expr, .. }) => format!("*{}", domain_key(expr)?),
        other => return Err(format!("code domain expression of kind `{}`", kind(other))),
    })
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

/// One-argument calls the encoder reads as the identity: `identity(x)`, the
/// fully qualified `Clone::clone(x)` that surface extensions emit (the same
/// reading as `x.clone()`), and the lossless (widening) `From` conversions
/// `i128::from(x)` / `i64::from(x)` (values are exact integers).
fn is_identity_call(func: &syn::Expr) -> bool {
    let syn::Expr::Path(p) = func else { return false };
    let text = p.path.to_token_stream().to_string().replace(' ', "");
    let text = text.strip_prefix("::").unwrap_or(&text);
    matches!(
        text,
        "std::convert::identity"
            | "core::convert::identity"
            | "std::clone::Clone::clone"
            | "core::clone::Clone::clone"
            | "Clone::clone"
            | "i128::from"
            | "i64::from"
    )
}

fn rexpr(expr: &syn::Expr) -> Result<String> {
    use syn::{BinOp, Expr, UnOp};
    Ok(match expr {
        Expr::Paren(p) => rexpr(&p.expr)?,
        Expr::Group(g) => rexpr(&g.expr)?,
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(i), .. }) => format!("(int {})", i.base10_digits()),
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Bool(b), .. }) => format!("(bool {})", b.value),
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => format!("(str {})", quote_str(&s.value())),
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Char(c), .. }) => {
            format!("(char {})", quote_str(&c.value().to_string()))
        }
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
        // Premise StoredCoefficient (certify/theories/RustFragment.v): a
        // `cq_load::Date` / `Decimal<S>` value is its stored integer, so
        // `days_since_epoch()` and `scaled()` denote their receiver.
        Expr::MethodCall(m)
            if m.args.is_empty()
                && m.turbofish.is_none()
                && (m.method == "days_since_epoch" || m.method == "scaled") =>
        {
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

/// The syntax kind of `expr` for a refusal reason, e.g. `Expr::Call`.
fn kind(expr: &syn::Expr) -> String {
    let text = format!("{expr:?}");
    text.split(|c: char| !(c.is_alphanumeric() || c == ':')).next().unwrap_or("?").to_string()
}

// ---------------------------------------------------------------------------
// CQ_NF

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

/// The variables bound at a code-domain column of a positive atom.
fn coded_variables(body: &cq_syntax::CommaList<cq::BodyItem>, domains: &Domains, out: &mut BTreeSet<String>) {
    for item in body {
        match item {
            cq::BodyItem::Positive { atom } => {
                let columns = domains.get(&name(&atom.relation));
                for (position, argument) in atom.args.iter().enumerate() {
                    if columns.and_then(|c| c.get(position).copied().flatten()).is_some() {
                        if let Some(v) = cq::rust::variable(argument) {
                            out.insert(name(v));
                        }
                    }
                }
            }
            cq::BodyItem::Block(b) => b.branches.iter().for_each(|branch| coded_variables(&branch.body, domains, out)),
            _ => (),
        }
    }
}

/// Relation name to the interned code domain of each column.
type Domains = BTreeMap<String, Vec<Option<cq_syntax::DomainId>>>;

/// What the CQ_NF encoding reads besides the item: the logical binders, the
/// code domains of the declared columns, and the A-Domain captures.
struct Context<'a> {
    logical: &'a BTreeSet<String>,
    domains: &'a Domains,
    captures: &'a Captures,
}

fn items(body: &cq_syntax::CommaList<cq::BodyItem>, context: &Context) -> Result<String> {
    Ok(body
        .iter()
        .map(|item| body_item(item, context))
        .collect::<Result<Vec<_>>>()?
        .join(" "))
}

fn body_item(item: &cq::BodyItem, context: &Context) -> Result<String> {
    use cq::BodyItem;
    let logical = context.logical;
    Ok(match item {
        BodyItem::Positive { atom } => {
            let relation = name(&atom.relation);
            let columns = context.domains.get(&relation);
            let mut text = format!("(atom {relation}");
            for (position, argument) in atom.args.iter().enumerate() {
                let domain = columns.and_then(|c| c.get(position).copied().flatten());
                match (cq::rust::variable(argument), domain) {
                    (Some(v), _) => write!(text, " (var {})", name(v)).unwrap(),
                    // A-DomainLiteral: the literal's recorded exact code.
                    (None, Some(domain)) => {
                        let code = cq::literal_code(context.captures, domain, argument)
                            .ok_or("a code-domain literal without its code capture")?;
                        write!(text, " (closed (var {}))", name(code)).unwrap()
                    }
                    (None, None) => write!(text, " (lit {})", literal(argument)?).unwrap(),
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
                .map(|branch| Ok(format!("({})", items(&branch.body, context)?)))
                .collect::<Result<Vec<_>>>()?;
            format!("({kind} {})", branches.join(" "))
        }
        BodyItem::Aggregate(_) => return Err("aggregate clause".into()),
        BodyItem::Extension { .. } => return Err("unexpanded extension clause".into()),
    })
}

// ---------------------------------------------------------------------------
// RA′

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
        // Certify reads the submitted RA, not an erased stand-in. Its verified
        // grammar does not yet express a bounded read or its witness protocol.
        Operator::Bounded(_) => return Err("bounded read outside the certified RA fragment".into()),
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
        Operator::Group(g) => format!(
            "(group {} ({}) ({}))",
            name(&g.input),
            g.keys.iter().map(name).collect::<Vec<_>>().join(" "),
            aggregates(&g.aggregates)?
        ),
    })
}

/// `(name kind)` / `(name kind arg)` per fold; the declared type is dropped.
fn aggregates(bindings: &[cq_syntax::algebra::AggregateBinding]) -> Result<String> {
    use cq_syntax::algebra::AggregateKind;
    bindings
        .iter()
        .map(|a| {
            let kind = match a.kind {
                AggregateKind::Count => "count",
                AggregateKind::Sum => "sum",
                AggregateKind::Min => "min",
                AggregateKind::Max => "max",
            };
            Ok(match &a.expression {
                None => format!("({} {kind})", name(&a.name)),
                Some(e) => {
                    let v = cq::rust::variable(e).ok_or("aggregate argument is not a variable")?;
                    format!("({} {kind} {})", name(&a.name), name(v))
                }
            })
        })
        .collect::<Result<Vec<_>>>()
        .map(|v| v.join(" "))
}

// ---------------------------------------------------------------------------
// Surface CQ (certify/FORMAT.md "Surface CQ"): the program as parsed, before
// `cq::normal::normalize`. Test tooling for `certify ra-validate-surface`;
// the trusted reading of real payloads is certify's own token-text parser.

/// The `(surface ...)` document of `program` (not normalised).
pub fn surface_document(program: &cq::Program) -> Result<String> {
    let query = &program.query;
    if query.group.is_some() {
        return Err("aggregation (group)".into());
    }
    let decls = decls(program.declarations.iter());
    let head = query
        .head
        .args
        .iter()
        .map(|a| match cq::rust::variable(a) {
            Some(v) => Ok(format!("(name {})", name(v))),
            None => Ok(format!("(expr {})", rexpr(a)?)),
        })
        .collect::<Result<Vec<_>>>()?;
    let body = query.body.iter().map(surface_item).collect::<Result<Vec<_>>>()?;
    Ok(format!(
        "(surface\n (decls {decls})\n (program (squery (rel {}) (head {}) (body {}) {})))\n",
        name(&query.head.relation),
        head.join(" "),
        body.join(" "),
        captures(&query.captures)?
    ))
}

fn surface_arg(argument: &syn::Expr) -> Result<String> {
    if matches!(argument, syn::Expr::Infer(_)) {
        Ok("_".into())
    } else if let Some(v) = cq::rust::variable(argument) {
        Ok(format!("(name {})", name(v)))
    } else if cq_syntax::equality::literal(argument) {
        Ok(format!("(lit {})", literal(argument)?))
    } else {
        Ok(format!("(expr {})", rexpr(argument)?))
    }
}

fn surface_term(t: &Term) -> Result<String> {
    Ok(match t {
        Term::Variable(v) => format!("(name {})", name(v)),
        Term::Literal(l) => format!("(lit {})", literal(l)?),
        Term::Closed(e) => match cq::rust::variable(cq_syntax::rust::unparen(e)) {
            Some(v) => format!("(name {})", name(v)),
            None => format!("(expr {})", rexpr(e)?),
        },
    })
}

fn surface_pred(c: &Constraint) -> Result<String> {
    Ok(match c {
        Constraint::Compare { left, comparison: op, right } => {
            format!("(cmp {} {} {})", comparison(op), surface_term(left)?, surface_term(right)?)
        }
        Constraint::Between { term, low, high } => {
            format!("(range= {} {} {})", surface_term(term)?, surface_term(low)?, surface_term(high)?)
        }
        Constraint::In { term, literals } => {
            let values = literals.iter().map(|l| Ok(format!("(lit {})", literal(l)?))).collect::<Result<Vec<_>>>()?;
            format!("(in {} {})", surface_term(term)?, values.join(" "))
        }
        Constraint::Or(branches) => {
            let conj = |branch: &Vec<Constraint>| -> Result<String> {
                let mut parts = branch.iter().map(surface_pred).collect::<Result<Vec<_>>>()?.into_iter();
                let first = parts.next().ok_or("empty conjunction")?;
                Ok(parts.fold(first, |acc, p| format!("(and {acc} {p})")))
            };
            let mut parts = branches.iter().map(conj).collect::<Result<Vec<_>>>()?.into_iter();
            let first = parts.next().ok_or("empty disjunction")?;
            parts.fold(first, |acc, p| format!("(or {acc} {p})"))
        }
    })
}

fn surface_item(item: &cq::BodyItem) -> Result<String> {
    use cq::BodyItem;
    Ok(match item {
        BodyItem::Positive { atom } => {
            let args = atom.args.iter().map(surface_arg).collect::<Result<Vec<_>>>()?;
            format!("(atom {} {})", name(&atom.relation), args.join(" "))
        }
        BodyItem::Negation(negation) => {
            let args = negation.atom.args.iter().map(surface_arg).collect::<Result<Vec<_>>>()?;
            format!("(not {} {})", name(&negation.atom.relation), args.join(" "))
        }
        BodyItem::Equality(e) => surface_item(&BodyItem::Constraint(Constraint::from_equality(e)))?,
        BodyItem::Constraint(c) => format!("(where {})", surface_pred(c)?),
        BodyItem::Filter(f) if f.capture.is_none() => format!("(if {})", rexpr(&f.condition)?),
        BodyItem::Let(l) if l.capture.is_none() => {
            format!("(let {} {})", single_binder(&l.pattern)?, rexpr(&l.expression)?)
        }
        BodyItem::For(f) => format!("(for {} {})", single_binder(&f.pattern)?, rgen(&f.expression)?),
        BodyItem::Filter(_) | BodyItem::Let(_) => return Err("capture reference".into()),
        BodyItem::Block(b) => {
            let kind = match b.kind {
                cq::blocks::Kind::Union => "union",
                cq::blocks::Kind::Fallback => "fallback",
            };
            let branches = b
                .branches
                .iter()
                .map(|branch| {
                    Ok(format!(
                        "({})",
                        branch.body.iter().map(surface_item).collect::<Result<Vec<_>>>()?.join(" ")
                    ))
                })
                .collect::<Result<Vec<_>>>()?;
            format!("({kind} {})", branches.join(" "))
        }
        BodyItem::Aggregate(_) => return Err("aggregate clause".into()),
        BodyItem::Extension { .. } => return Err("unexpanded extension clause".into()),
    })
}
