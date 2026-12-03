//! Fit report: interval propagation, valuation bounds and the fit rules
//! (backend_ir.tex, Fold semantics), as a checker with the structure of
//! WF-Domain. It reports; it rejects nothing and no printer reads it.
//!
//! The environment Γ holds the declared refinements of the inputs (IF-Refine)
//! and the type ranges of unrefined columns, narrowed by atom joins,
//! equalities and `where` comparisons with literals along the written order.
//! `let`, `if`, `for`, capture and aggregate expressions are typed by
//! interval: arithmetic in the fragment (`+ - * / %`, unary `-`, `as`,
//! lossless `T::from`, `Decimal::scaled`, `Date::days_since_epoch`, integer
//! `min`/`max`/`abs`/`clamp`, `if`) must fit its Rust type (Op-Fit); every
//! other expression is opaque and ranges over its declared type.
//!
//! `N` bounds the distinct valuations of the body by a degree chain over
//! declared facts only: a relation's `rows`, `key` and `degree` refinements
//! and the full-row uniqueness of input sets. Any chain order is sound; the
//! least product over all orders is taken for bodies of at most twelve
//! steps, longer bodies chain greedily by smallest factor. Blocks add their arms.
//! A relation without a `rows` bound reached without a key gives `⊤`.
//!
//! Bounds beyond `i128` are unbounded, and the range of `u128` is
//! under-approximated by `[0, i128::MAX]`: the report may list a fitting
//! site, never omit a failing one.
use crate::blocks::Kind;
use crate::{BodyItem, Program, RelationDecl, rust, symbol_name};
use cq_syntax::algebra::AggregateKind;
use cq_syntax::constraint::{Comparison, Constraint, Term};
use cq_syntax::{CommaList, EqualityValue, RelationSigma};
use quote::ToTokens;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use syn::{BinOp, Expr, UnOp};

/// An interval endpoint; infinities absorb `i128` overflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum End {
    NegInf,
    At(i128),
    PosInf,
}

impl End {
    fn sign(self) -> i8 {
        match self {
            Self::NegInf => -1,
            Self::PosInf => 1,
            Self::At(v) => v.signum() as i8,
        }
    }
    fn overflow(sign: i8) -> Self {
        if sign < 0 { Self::NegInf } else { Self::PosInf }
    }
    fn add(self, other: Self) -> Self {
        match (self, other) {
            (Self::At(a), Self::At(b)) => a
                .checked_add(b)
                .map_or(Self::overflow(a.signum() as i8), Self::At),
            (Self::NegInf, Self::PosInf) | (Self::PosInf, Self::NegInf) => Self::At(0),
            (Self::At(_), infinite) | (infinite, _) => infinite,
        }
    }
    fn neg(self) -> Self {
        match self {
            Self::NegInf => Self::PosInf,
            Self::PosInf => Self::NegInf,
            Self::At(v) => v.checked_neg().map_or(Self::PosInf, Self::At),
        }
    }
    fn mul(self, other: Self) -> Self {
        match (self, other) {
            (Self::At(a), Self::At(b)) => a.checked_mul(b).map_or(
                Self::overflow(a.signum() as i8 * b.signum() as i8),
                Self::At,
            ),
            (a, b) if a.sign() == 0 || b.sign() == 0 => Self::At(0),
            (a, b) => Self::overflow(a.sign() * b.sign()),
        }
    }
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NegInf => f.write_str("-inf"),
            Self::PosInf => f.write_str("+inf"),
            Self::At(v) => write!(f, "{v}"),
        }
    }
}

/// A closed integer interval `[lo, hi]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval {
    pub lo: End,
    pub hi: End,
}

impl Interval {
    pub fn new(lo: i128, hi: i128) -> Self {
        Self {
            lo: End::At(lo),
            hi: End::At(hi),
        }
    }
    fn point(v: i128) -> Self {
        Self::new(v, v)
    }
    fn hull(self, other: Self) -> Self {
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
        }
    }
    fn meet(self, other: Self) -> Self {
        Self {
            lo: self.lo.max(other.lo),
            hi: self.hi.min(other.hi),
        }
    }
    pub fn within(self, outer: Self) -> bool {
        outer.lo <= self.lo && self.hi <= outer.hi
    }
    fn contains(self, v: i128) -> bool {
        self.lo <= End::At(v) && End::At(v) <= self.hi
    }
    fn add(self, other: Self) -> Self {
        Self {
            lo: self.lo.add(other.lo),
            hi: self.hi.add(other.hi),
        }
    }
    fn neg(self) -> Self {
        Self {
            lo: self.hi.neg(),
            hi: self.lo.neg(),
        }
    }
    fn mul(self, other: Self) -> Self {
        let products = [
            self.lo.mul(other.lo),
            self.lo.mul(other.hi),
            self.hi.mul(other.lo),
            self.hi.mul(other.hi),
        ];
        Self {
            lo: *products.iter().min().unwrap(),
            hi: *products.iter().max().unwrap(),
        }
    }
}

impl fmt::Display for Interval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}, {}]", self.lo, self.hi)
    }
}

/// A primitive Rust integer type; `usize`/`isize` are 64-bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Int {
    I8,
    I16,
    I32,
    I64,
    I128,
    Isize,
    U8,
    U16,
    U32,
    U64,
    U128,
    Usize,
}

impl Int {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "i8" => Self::I8,
            "i16" => Self::I16,
            "i32" => Self::I32,
            "i64" => Self::I64,
            "i128" => Self::I128,
            "isize" => Self::Isize,
            "u8" => Self::U8,
            "u16" => Self::U16,
            "u32" => Self::U32,
            "u64" => Self::U64,
            "u128" => Self::U128,
            "usize" => Self::Usize,
            _ => return None,
        })
    }

    pub fn range(self) -> Interval {
        let (lo, hi) = match self {
            Self::I8 => (i8::MIN as i128, i8::MAX as i128),
            Self::I16 => (i16::MIN as i128, i16::MAX as i128),
            Self::I32 => (i32::MIN as i128, i32::MAX as i128),
            Self::I64 | Self::Isize => (i64::MIN as i128, i64::MAX as i128),
            Self::I128 => (i128::MIN, i128::MAX),
            Self::U8 => (0, u8::MAX as i128),
            Self::U16 => (0, u16::MAX as i128),
            Self::U32 => (0, u32::MAX as i128),
            Self::U64 | Self::Usize => (0, u64::MAX as i128),
            Self::U128 => (0, i128::MAX),
        };
        Interval::new(lo, hi)
    }

    fn signed(self) -> bool {
        matches!(
            self,
            Self::I8 | Self::I16 | Self::I32 | Self::I64 | Self::I128 | Self::Isize
        )
    }
}

/// `Decimal` coefficient precision when none is written (`Decimal<S, 18>`).
const DECIMAL_PRECISION: u32 = 18;
/// `Date` days since the epoch for ISO years 0000-9999 (the loader range).
const DATE_DAYS: (i128, i128) = (-719_528, 2_932_896);

/// The integer view of a value: its Rust type, or a loader scalar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Int(Int),
    /// `Decimal` with its coefficient interval.
    Decimal,
    /// `Date` with its day interval.
    Date,
    Other,
}

/// What Γ knows of one value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Value {
    kind: View,
    /// The integer view's interval; `None` for `Other`.
    interval: Option<Interval>,
}

impl Value {
    const OTHER: Self = Self {
        kind: View::Other,
        interval: None,
    };

    fn int(ty: Int, interval: Interval) -> Self {
        Self {
            kind: View::Int(ty),
            interval: Some(interval),
        }
    }

    /// An opaque value of declared type `ty`.
    fn of_type(ty: &syn::Type) -> Self {
        let ty = match ty {
            syn::Type::Reference(reference) => &*reference.elem,
            syn::Type::Paren(inner) => &*inner.elem,
            syn::Type::Group(inner) => &*inner.elem,
            ty => ty,
        };
        let syn::Type::Path(path) = ty else {
            return Self::OTHER;
        };
        let Some(segment) = path.path.segments.last() else {
            return Self::OTHER;
        };
        let name = segment.ident.to_string();
        if let Some(int) = Int::named(&name) {
            return Self::int(int, int.range());
        }
        match name.as_str() {
            "Decimal" => {
                let precision = match &segment.arguments {
                    syn::PathArguments::AngleBracketed(arguments) => arguments
                        .args
                        .iter()
                        .nth(1)
                        .and_then(|argument| match argument {
                            syn::GenericArgument::Const(Expr::Lit(syn::ExprLit {
                                lit: syn::Lit::Int(v),
                                ..
                            })) => v.base10_parse::<u32>().ok(),
                            _ => None,
                        })
                        .unwrap_or(DECIMAL_PRECISION),
                    _ => DECIMAL_PRECISION,
                };
                let bound = 10i128
                    .checked_pow(precision)
                    .map_or(i64::MAX as i128, |p| (p - 1).min(i64::MAX as i128));
                Self {
                    kind: View::Decimal,
                    interval: Some(Interval::new(-bound, bound)),
                }
            }
            "Date" => Self {
                kind: View::Date,
                interval: Some(Interval::new(DATE_DAYS.0, DATE_DAYS.1)),
            },
            _ => Self::OTHER,
        }
    }

    fn meet(self, other: Interval) -> Self {
        Self {
            interval: self.interval.map(|interval| interval.meet(other)),
            ..self
        }
    }
}

/// The fit rule a site fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    OpFit,
    SumFit,
    CountFit,
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OpFit => "Op-Fit",
            Self::SumFit => "Sum-Fit",
            Self::CountFit => "Count-Fit",
        })
    }
}

/// The semantics an aggregate's type selects (backend_ir.tex, Fold semantics).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Semantics {
    Exact,
    Modular,
    Saturating,
    Checked,
    FloatReassoc,
    /// Min and max: the option lifting of the declared order.
    Extremum,
    /// A carrier with no stated semantics: exact cannot be proved for it.
    Unstated,
}

impl fmt::Display for Semantics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Exact => "exact",
            Self::Modular => "modular",
            Self::Saturating => "saturating",
            Self::Checked => "checked",
            Self::FloatReassoc => "float-reassoc",
            Self::Extremum => "extremum",
            Self::Unstated => "unstated",
        })
    }
}

/// One failing site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub rule: Rule,
    /// The aggregate name or the expression's tokens.
    pub site: String,
    pub detail: String,
}

/// One head aggregate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aggregate {
    /// The result column the aggregate fills.
    pub name: String,
    /// The fold as written, e.g. `sum(price_units)`.
    pub source: String,
    pub kind: &'static str,
    pub ty: String,
    pub semantics: Semantics,
    /// The argument interval (sum); `None` when it is not an integer view.
    pub argument: Option<Interval>,
    /// The derived result interval for exact folds.
    pub result: Option<Interval>,
}

/// The report of one program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// `N`: the bound on distinct body valuations; `None` is `⊤`.
    pub valuations: Option<u128>,
    /// How `N` was derived, one step per atom or block.
    pub derivation: Vec<String>,
    pub aggregates: Vec<Aggregate>,
    pub failures: Vec<Failure>,
}

/// A fold over the program's answer rows computed outside CQ (the
/// `aggregate!` surface: `n = count()`, `s = sum(a)` over head column `a`).
/// Its type is the column's type (`usize` for count) and it folds at most
/// the body's `N` distinct rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Measure {
    pub name: String,
    pub kind: AggregateKind,
    pub column: Option<String>,
}

/// Rules Op-Fit, Sum-Fit and Count-Fit over the normalized program; the
/// program is reported, never rejected or rewritten.
pub fn check(program: &Program) -> syn::Result<Report> {
    check_with_measures(program, &[])
}

/// [`check`], also reporting `measures` folded over the answer rows.
pub fn check_with_measures(program: &Program, measures: &[Measure]) -> syn::Result<Report> {
    let normal = crate::normal::normalize(program)?;
    let mut sigma = BTreeMap::new();
    for declaration in normal.inputs() {
        sigma.insert(
            symbol_name(&declaration.name),
            (declaration, declaration.sigma()?),
        );
    }
    let mut checker = Checker {
        sigma,
        failures: Vec::new(),
    };
    let mut gamma = BTreeMap::new();
    let mut constants = BTreeSet::new();
    for capture in &normal.query.captures.items {
        if let cq_syntax::Capture::Let(binding) = capture {
            checker.bind(&mut gamma, binding);
            constants.extend(rust::bindings(&binding.pattern).iter().map(symbol_name));
        } else {
            for expression in capture.expressions() {
                checker.expr(&gamma, expression, None);
            }
        }
    }
    checker.environment(&mut gamma, &normal.query.body);
    let mut derivation = Vec::new();
    let valuations = checker.card(&normal.query.body, &mut constants, &mut derivation);
    let mut aggregates = Vec::new();
    for argument in &normal.query.head.args {
        checker.expr(&gamma, argument, None);
    }
    for binding in normal
        .query
        .group
        .iter()
        .flat_map(|group| &group.aggregates)
    {
        // Name the aggregate by its result column, as written.
        let column = normal
            .query
            .head
            .args
            .iter()
            .position(|argument| rust::variable(argument) == Some(&binding.name))
            .and_then(|position| normal.output()?.columns.iter().nth(position))
            .map(|column| symbol_name(&column.name));
        let name = column.unwrap_or_else(|| symbol_name(&binding.name));
        aggregates.push(checker.aggregate(&gamma, binding, name, valuations));
    }
    if !measures.is_empty() {
        let schema = normal.inputs().map(|d| (symbol_name(&d.name), d)).collect();
        let types = crate::blocks::types(&schema, &normal.query.body, &Default::default())?;
        for measure in measures {
            let declared = measure.column.as_ref().and_then(|column| types.get(column));
            let (carrier, ty) = match (measure.kind, declared) {
                (AggregateKind::Count, _) => (
                    Value::int(Int::Usize, Int::Usize.range()),
                    "usize".to_owned(),
                ),
                (_, Some(ty)) => (Value::of_type(ty), tokens(ty)),
                (_, None) => (Value::OTHER, "_".to_owned()),
            };
            let semantics = match (measure.kind, carrier.kind) {
                (AggregateKind::Min | AggregateKind::Max, _) => Semantics::Extremum,
                (_, View::Int(_) | View::Decimal) => Semantics::Exact,
                _ => Semantics::Unstated,
            };
            let argument = measure
                .column
                .as_ref()
                .map(|column| gamma.get(column).copied().unwrap_or(Value::OTHER));
            aggregates.push(checker.fold(
                measure.name.clone(),
                measure.column.clone().unwrap_or_default(),
                measure.kind,
                ty,
                carrier,
                semantics,
                argument,
                valuations,
            ));
        }
    }
    Ok(Report {
        valuations,
        derivation,
        aggregates,
        failures: checker.failures,
    })
}

struct Checker<'a> {
    sigma: BTreeMap<String, (&'a RelationDecl, RelationSigma)>,
    failures: Vec<Failure>,
}

/// The most chain steps whose orders are searched exhaustively (`2^k`
/// consumed-step sets); TPC-H bodies have at most eight atoms.
const CHAIN_SEARCH: usize = 12;

/// A body's items and its logical variables, for chain derivations.
struct Body<'a> {
    items: Vec<&'a BodyItem>,
    logical: BTreeSet<String>,
}

impl Body<'_> {
    /// Functional steps: a `let` whose expression reads only bound logical
    /// variables binds its names; a variable equality binds both sides once
    /// one side is bound.
    fn close(&self, consumed: &mut [bool], bound: &mut BTreeSet<String>) {
        let mut changed = true;
        while changed {
            changed = false;
            for (index, item) in self.items.iter().enumerate() {
                if consumed[index] {
                    continue;
                }
                match item {
                    BodyItem::Let(binding) => {
                        let free = rust::free_variables(&binding.expression);
                        if !free.opaque
                            && free
                                .names
                                .iter()
                                .all(|name| !self.logical.contains(name) || bound.contains(name))
                        {
                            bound.extend(rust::bindings(&binding.pattern).iter().map(symbol_name));
                            consumed[index] = true;
                            changed = true;
                        }
                    }
                    BodyItem::Equality(equality) => {
                        if let EqualityValue::Variable(right) = &equality.right {
                            let (l, r) = (symbol_name(&equality.left), symbol_name(right));
                            if bound.contains(&l) != bound.contains(&r) {
                                bound.insert(l);
                                bound.insert(r);
                                changed = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// A chain derivation of `N`: its bound, steps, and the variables bound after it.
#[derive(Clone)]
struct Chain {
    n: Option<u128>,
    steps: Vec<String>,
    bound: BTreeSet<String>,
}

/// Whether bound `a` is strictly tighter than `b` (`None` is `⊤`).
fn tighter(a: Option<u128>, b: Option<u128>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a < b,
        (Some(_), None) => true,
        _ => false,
    }
}

type Gamma = BTreeMap<String, Value>;

fn tokens(tokens: &impl ToTokens) -> String {
    tokens.to_token_stream().to_string()
}

fn integer(expression: &Expr) -> Option<i128> {
    match rust::unparen(expression) {
        Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Int(value),
            ..
        }) => value.base10_parse().ok(),
        Expr::Unary(syn::ExprUnary {
            op: UnOp::Neg(_),
            expr,
            ..
        }) => integer(expr).and_then(i128::checked_neg),
        _ => None,
    }
}

fn literal_type(expression: &Expr) -> Option<Int> {
    match rust::unparen(expression) {
        Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Int(value),
            ..
        }) => Int::named(value.suffix()),
        Expr::Unary(unary) => literal_type(&unary.expr),
        _ => None,
    }
}

impl Checker<'_> {
    fn fail(&mut self, rule: Rule, site: String, detail: String) {
        self.failures.push(Failure { rule, site, detail });
    }

    /// Formal rule Op-Fit: an in-fragment arithmetic result's interval lies in its Rust type; out-of-fragment expressions range over their declared type.
    fn expr(&mut self, gamma: &Gamma, expression: &Expr, expected: Option<Int>) -> Value {
        let opaque = || expected.map_or(Value::OTHER, |ty| Value::int(ty, ty.range()));
        match expression {
            Expr::Paren(inner) => self.expr(gamma, &inner.expr, expected),
            Expr::Group(inner) => self.expr(gamma, &inner.expr, expected),
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(_),
                ..
            }) => {
                let ty = literal_type(expression).or(expected).unwrap_or(Int::I32);
                integer(expression).map_or(opaque(), |v| Value::int(ty, Interval::point(v)))
            }
            Expr::Path(_) => {
                match rust::variable(expression).and_then(|v| gamma.get(&symbol_name(v))) {
                    Some(value) => *value,
                    None => opaque(),
                }
            }
            Expr::Unary(syn::ExprUnary {
                op: UnOp::Deref(_),
                expr,
                ..
            }) => self.expr(gamma, expr, expected),
            Expr::Reference(reference) => self.expr(gamma, &reference.expr, expected),
            Expr::Unary(syn::ExprUnary {
                op: UnOp::Neg(_),
                expr,
                ..
            }) => {
                if let Some(v) = integer(expression) {
                    let ty = literal_type(expression).or(expected).unwrap_or(Int::I32);
                    return Value::int(ty, Interval::point(v));
                }
                let value = self.expr(gamma, expr, expected);
                match (value.kind, value.interval) {
                    (View::Int(ty), Some(interval)) => self.arith(expression, ty, interval.neg()),
                    _ => opaque(),
                }
            }
            Expr::Binary(binary) => self.binary(gamma, expression, binary, expected),
            Expr::Cast(cast) => {
                let target = Value::of_type(&cast.ty);
                let value = self.expr(gamma, &cast.expr, None);
                match (target.kind, value.interval) {
                    (View::Int(ty), Some(interval)) if value.kind != View::Other => {
                        if !interval.within(ty.range()) {
                            self.fail(
                                Rule::OpFit,
                                tokens(expression),
                                format!("`as {}` narrows {interval}", tokens(&cast.ty)),
                            );
                            return Value::int(ty, ty.range());
                        }
                        Value::int(ty, interval)
                    }
                    _ => target,
                }
            }
            Expr::Call(call) => {
                let widening = match &*call.func {
                    Expr::Path(path)
                        if path.path.segments.len() == 2
                            && path.path.segments[1].ident == "from" =>
                    {
                        Int::named(&path.path.segments[0].ident.to_string())
                    }
                    _ => None,
                };
                for argument in &call.args {
                    self.expr(gamma, argument, None);
                }
                match (widening, call.args.first().map(|a| self.peek(gamma, a))) {
                    (
                        Some(ty),
                        Some(Value {
                            kind: View::Int(from),
                            interval: Some(interval),
                        }),
                    ) if call.args.len() == 1 && from.range().within(ty.range()) => {
                        Value::int(ty, interval)
                    }
                    (Some(ty), _) => Value::int(ty, ty.range()),
                    _ => opaque(),
                }
            }
            Expr::MethodCall(call) => self.method(gamma, call, expected),
            Expr::If(branch) => {
                self.expr(gamma, &branch.cond, None);
                let then = branch
                    .then_branch
                    .stmts
                    .last()
                    .and_then(|statement| match statement {
                        syn::Stmt::Expr(expression, None)
                            if branch.then_branch.stmts.len() == 1 =>
                        {
                            Some(expression)
                        }
                        _ => None,
                    });
                let otherwise = branch
                    .else_branch
                    .as_ref()
                    .map(|(_, expression)| &**expression);
                match (then, otherwise) {
                    (Some(then), Some(otherwise)) => {
                        let (a, b) = (
                            self.expr(gamma, then, expected),
                            self.expr(gamma, otherwise, expected),
                        );
                        match (a.kind, a.interval, b.interval) {
                            (View::Int(ty), Some(x), Some(y)) if a.kind == b.kind => {
                                Value::int(ty, x.hull(y))
                            }
                            _ => opaque(),
                        }
                    }
                    _ => opaque(),
                }
            }
            Expr::Block(block) if block.block.stmts.len() == 1 => match &block.block.stmts[0] {
                syn::Stmt::Expr(inner, None) => self.expr(gamma, inner, expected),
                _ => opaque(),
            },
            _ => opaque(),
        }
    }

    /// The value of a side-effect-free re-analysis (no failures recorded).
    fn peek(&mut self, gamma: &Gamma, expression: &Expr) -> Value {
        let recorded = self.failures.len();
        let value = self.expr(gamma, expression, None);
        self.failures.truncate(recorded);
        value
    }

    fn arith(&mut self, expression: &Expr, ty: Int, interval: Interval) -> Value {
        if interval.within(ty.range()) {
            Value::int(ty, interval)
        } else {
            self.fail(
                Rule::OpFit,
                tokens(expression),
                format!("{interval} exceeds {ty:?} {}", ty.range()),
            );
            Value::int(ty, ty.range())
        }
    }

    fn binary(
        &mut self,
        gamma: &Gamma,
        expression: &Expr,
        binary: &syn::ExprBinary,
        expected: Option<Int>,
    ) -> Value {
        let arithmetic = matches!(
            binary.op,
            BinOp::Add(_) | BinOp::Sub(_) | BinOp::Mul(_) | BinOp::Div(_) | BinOp::Rem(_)
        );
        let shift = matches!(binary.op, BinOp::Shl(_) | BinOp::Shr(_));
        let bitwise = matches!(
            binary.op,
            BinOp::BitAnd(_) | BinOp::BitOr(_) | BinOp::BitXor(_)
        );
        if !(arithmetic || shift || bitwise) {
            // Comparisons and boolean connectives: operands share a type.
            let left = self.expr(gamma, &binary.left, None);
            let hint = match left.kind {
                View::Int(ty) => Some(ty),
                _ => None,
            };
            self.expr(gamma, &binary.right, hint);
            return Value::OTHER;
        }
        // Type the non-literal operand first: a literal takes its type.
        let (left, right) =
            if integer(&binary.left).is_some() && literal_type(&binary.left).is_none() {
                let right = self.expr(gamma, &binary.right, expected);
                let hint = match right.kind {
                    View::Int(ty) => Some(ty),
                    _ => expected,
                };
                (self.expr(gamma, &binary.left, hint), right)
            } else {
                let left = self.expr(gamma, &binary.left, expected);
                let hint = match left.kind {
                    View::Int(ty) if !shift => Some(ty),
                    _ if shift => None,
                    _ => expected,
                };
                (left, self.expr(gamma, &binary.right, hint))
            };
        let (View::Int(ty), Some(a), Some(b)) = (left.kind, left.interval, right.interval) else {
            return expected.map_or(Value::OTHER, |ty| Value::int(ty, ty.range()));
        };
        if right.kind == View::Other {
            return Value::int(ty, ty.range());
        }
        match binary.op {
            BinOp::Add(_) => self.arith(expression, ty, a.add(b)),
            BinOp::Sub(_) => self.arith(expression, ty, a.add(b.neg())),
            BinOp::Mul(_) => self.arith(expression, ty, a.mul(b)),
            BinOp::Div(_) | BinOp::Rem(_) => {
                let rem = matches!(binary.op, BinOp::Rem(_));
                if b.contains(0) {
                    self.fail(
                        Rule::OpFit,
                        tokens(expression),
                        format!("divisor {b} contains 0"),
                    );
                    return Value::int(ty, ty.range());
                }
                if ty.signed()
                    && b.contains(-1)
                    && a.contains(match ty.range().lo {
                        End::At(min) => min,
                        _ => i128::MIN,
                    })
                {
                    self.fail(
                        Rule::OpFit,
                        tokens(expression),
                        format!("{ty:?}::MIN / -1 with {a} / {b}"),
                    );
                    return Value::int(ty, ty.range());
                }
                if rem {
                    // |a % b| < max |b| and has a's sign.
                    let magnitude = b.lo.neg().max(b.hi).add(End::At(-1));
                    let lo = if a.lo < End::At(0) {
                        magnitude.neg().max(a.lo)
                    } else {
                        End::At(0)
                    };
                    let hi = if a.hi > End::At(0) {
                        magnitude.min(a.hi)
                    } else {
                        End::At(0)
                    };
                    return Value::int(ty, Interval { lo, hi });
                }
                // Sign-definite divisor: the quotient's extremes are at endpoints.
                let quotient = |x: End, y: End| match (x, y) {
                    (End::At(x), End::At(y)) => x.checked_div(y).map_or(End::PosInf, End::At),
                    (x, y) if y == End::NegInf || y == End::PosInf => {
                        if x == End::NegInf || x == End::PosInf {
                            End::overflow(x.sign() * y.sign())
                        } else {
                            End::At(0)
                        }
                    }
                    (x, y) => End::overflow(x.sign() * y.sign()),
                };
                let candidates = [
                    quotient(a.lo, b.lo),
                    quotient(a.lo, b.hi),
                    quotient(a.hi, b.lo),
                    quotient(a.hi, b.hi),
                ];
                let interval = Interval {
                    lo: *candidates.iter().min().unwrap(),
                    hi: *candidates.iter().max().unwrap(),
                };
                self.arith(expression, ty, interval)
            }
            BinOp::Shl(_) | BinOp::Shr(_) => {
                let bits = match ty {
                    Int::I8 | Int::U8 => 8,
                    Int::I16 | Int::U16 => 16,
                    Int::I32 | Int::U32 => 32,
                    Int::I64 | Int::U64 | Int::Isize | Int::Usize => 64,
                    Int::I128 | Int::U128 => 128,
                };
                if !b.within(Interval::new(0, bits - 1)) {
                    self.fail(
                        Rule::OpFit,
                        tokens(expression),
                        format!("shift amount {b} outside [0, {}]", bits - 1),
                    );
                }
                Value::int(ty, ty.range())
            }
            _ => Value::int(ty, ty.range()),
        }
    }

    fn method(
        &mut self,
        gamma: &Gamma,
        call: &syn::ExprMethodCall,
        expected: Option<Int>,
    ) -> Value {
        let receiver = self.expr(gamma, &call.receiver, None);
        let arguments: Vec<_> = call
            .args
            .iter()
            .map(|argument| {
                let hint = match receiver.kind {
                    View::Int(ty) => Some(ty),
                    _ => None,
                };
                self.expr(gamma, argument, hint)
            })
            .collect();
        let name = call.method.to_string();
        match (receiver.kind, receiver.interval, name.as_str()) {
            (View::Decimal, Some(interval), "scaled") if arguments.is_empty() => {
                Value::int(Int::I64, interval)
            }
            (View::Date, Some(interval), "days_since_epoch") if arguments.is_empty() => {
                Value::int(Int::I32, interval)
            }
            (View::Int(ty), Some(a), "min" | "max") if arguments.len() == 1 => {
                match arguments[0].interval {
                    Some(b) if arguments[0].kind == receiver.kind => {
                        let pick = |x: End, y: End| if name == "min" { x.min(y) } else { x.max(y) };
                        Value::int(
                            ty,
                            Interval {
                                lo: pick(a.lo, b.lo),
                                hi: pick(a.hi, b.hi),
                            },
                        )
                    }
                    _ => Value::int(ty, ty.range()),
                }
            }
            (View::Int(ty), Some(a), "abs") if arguments.is_empty() => {
                if ty.signed()
                    && a.contains(match ty.range().lo {
                        End::At(min) => min,
                        _ => i128::MIN,
                    })
                {
                    self.fail(
                        Rule::OpFit,
                        tokens(call),
                        format!("abs of {a} contains {ty:?}::MIN"),
                    );
                    return Value::int(ty, ty.range());
                }
                let top = a.lo.neg().max(a.hi);
                let bottom = if a.contains(0) {
                    End::At(0)
                } else {
                    a.lo.max(a.hi.neg()).min(a.lo.neg().max(a.hi)).min(top)
                };
                Value::int(
                    ty,
                    Interval {
                        lo: bottom.max(End::At(0)),
                        hi: top,
                    },
                )
            }
            (View::Int(ty), Some(a), "clamp") if arguments.len() == 2 => {
                match (arguments[0].interval, arguments[1].interval) {
                    (Some(low), Some(high)) => Value::int(
                        ty,
                        Interval {
                            lo: a.lo.max(low.lo).min(high.hi),
                            hi: a.hi.min(high.hi).max(low.lo),
                        },
                    ),
                    _ => Value::int(ty, ty.range()),
                }
            }
            (View::Int(ty), _, method)
                if method.starts_with("wrapping_") || method.starts_with("saturating_") =>
            {
                Value::int(ty, ty.range())
            }
            _ => expected.map_or(Value::OTHER, |ty| Value::int(ty, ty.range())),
        }
    }

    fn bind(&mut self, gamma: &mut Gamma, binding: &cq_syntax::Let) {
        let declared = binding
            .annotation
            .as_ref()
            .map(|annotation| Value::of_type(&annotation.ty));
        let expected = match declared.map(|value| value.kind) {
            Some(View::Int(ty)) => Some(ty),
            _ => None,
        };
        let mut value = self.expr(gamma, &binding.expression, expected);
        if let Some(declared) = declared {
            if declared.kind != value.kind {
                value = declared;
            }
        }
        match &binding.pattern {
            syn::Pat::Ident(pattern) => {
                gamma.insert(symbol_name(&pattern.ident), value);
            }
            pattern => {
                for name in rust::bindings(pattern) {
                    gamma.insert(symbol_name(&name), Value::OTHER);
                }
            }
        }
    }

    fn narrow(gamma: &mut Gamma, name: &str, interval: Interval) {
        if let Some(value) = gamma.get_mut(name) {
            *value = value.meet(interval);
        }
    }

    /// Γ along the written order.
    fn environment(&mut self, gamma: &mut Gamma, body: &CommaList<BodyItem>) {
        for item in body {
            match item {
                BodyItem::Positive { atom } => {
                    let Some((declaration, sigma)) = self.sigma.get(&symbol_name(&atom.relation))
                    else {
                        continue;
                    };
                    let columns: Vec<_> = declaration
                        .columns
                        .iter()
                        .zip(&sigma.columns)
                        .map(|(column, refined)| {
                            let value = Value::of_type(&column.ty);
                            refined
                                .range
                                .map_or(value, |(lo, hi)| value.meet(Interval::new(lo, hi)))
                        })
                        .collect();
                    for (argument, column) in atom.args.iter().zip(columns) {
                        if let Some(variable) = rust::variable(argument) {
                            let name = symbol_name(variable);
                            match gamma.get(&name) {
                                Some(bound) if bound.kind == column.kind => {
                                    if let Some(interval) = column.interval {
                                        Self::narrow(gamma, &name, interval);
                                    }
                                }
                                Some(_) => {}
                                None => {
                                    gamma.insert(name, column);
                                }
                            }
                        }
                    }
                }
                BodyItem::Equality(equality) => {
                    let left = symbol_name(&equality.left);
                    match &equality.right {
                        EqualityValue::Variable(right) => {
                            let right = symbol_name(right);
                            if let (Some(a), Some(b)) =
                                (gamma.get(&left).copied(), gamma.get(&right).copied())
                            {
                                if let (Some(x), Some(y)) = (a.interval, b.interval) {
                                    if a.kind == b.kind {
                                        Self::narrow(gamma, &left, y);
                                        Self::narrow(gamma, &right, x);
                                    }
                                }
                            }
                        }
                        EqualityValue::Literal(literal) => {
                            if let Some(v) = integer(literal) {
                                Self::narrow(gamma, &left, Interval::point(v));
                            }
                        }
                    }
                }
                BodyItem::Constraint(constraint) => Self::constrain(gamma, constraint),
                BodyItem::Filter(filter) => {
                    self.expr(gamma, &filter.condition, None);
                }
                BodyItem::Let(binding) => self.bind(gamma, binding),
                BodyItem::For(generator) => {
                    let declared = generator
                        .annotation
                        .as_ref()
                        .map(|annotation| Value::of_type(&annotation.ty));
                    let value = match rust::unparen(&generator.expression) {
                        Expr::Range(range) => {
                            let hint = match declared.map(|value| value.kind) {
                                Some(View::Int(ty)) => Some(ty),
                                _ => None,
                            };
                            let low = range.start.as_ref().map(|e| self.expr(gamma, e, hint));
                            let high = range.end.as_ref().map(|e| self.expr(gamma, e, hint));
                            match (low, high) {
                                (Some(low), Some(high)) => {
                                    match (low.kind, low.interval, high.interval) {
                                        (View::Int(ty), Some(a), Some(b)) => {
                                            let top = match range.limits {
                                                syn::RangeLimits::HalfOpen(_) => {
                                                    b.hi.add(End::At(-1))
                                                }
                                                syn::RangeLimits::Closed(_) => b.hi,
                                            };
                                            Value::int(ty, Interval { lo: a.lo, hi: top })
                                        }
                                        _ => declared.unwrap_or(Value::OTHER),
                                    }
                                }
                                _ => declared.unwrap_or(Value::OTHER),
                            }
                        }
                        expression => {
                            self.expr(gamma, expression, None);
                            declared.unwrap_or(Value::OTHER)
                        }
                    };
                    for name in rust::bindings(&generator.pattern) {
                        let single = matches!(generator.pattern, syn::Pat::Ident(_));
                        gamma.insert(
                            symbol_name(&name),
                            if single { value } else { Value::OTHER },
                        );
                    }
                }
                BodyItem::Block(block) => {
                    let arms: Vec<Gamma> = block
                        .branches
                        .iter()
                        .map(|branch| {
                            let mut arm = gamma.clone();
                            self.environment(&mut arm, &branch.body);
                            arm
                        })
                        .collect();
                    let names: BTreeSet<String> =
                        arms.iter().flat_map(|arm| arm.keys().cloned()).collect();
                    for name in names {
                        if gamma.contains_key(&name) {
                            continue;
                        }
                        let values: Vec<_> = arms.iter().filter_map(|arm| arm.get(&name)).collect();
                        let joined = values.iter().skip(1).try_fold(*values[0], |joined, value| {
                            match (joined.interval, value.interval) {
                                (Some(a), Some(b)) if joined.kind == value.kind => Some(Value {
                                    interval: Some(a.hull(b)),
                                    ..joined
                                }),
                                _ if joined == **value => Some(joined),
                                _ => None,
                            }
                        });
                        gamma.insert(name, joined.unwrap_or(Value::OTHER));
                    }
                }
                BodyItem::Negation(_) => {}
                BodyItem::Aggregate(aggregate) => {
                    for name in rust::bindings(&aggregate.pattern) {
                        gamma.insert(symbol_name(&name), Value::OTHER);
                    }
                }
                BodyItem::Extension { .. } => {}
            }
        }
    }

    fn constrain(gamma: &mut Gamma, constraint: &Constraint) {
        let literal = |term: &Term| match term {
            Term::Literal(expression) => integer(expression),
            Term::Closed(expression) => integer(expression),
            Term::Variable(_) => None,
        };
        match constraint {
            Constraint::Compare {
                left,
                comparison,
                right,
            } => {
                // `x op v`, or `v op x` read as `x op' v`.
                let (variable, value, flipped) = match (left, right) {
                    (Term::Variable(x), other) => match literal(other) {
                        Some(v) => (x, v, false),
                        None => return,
                    },
                    (other, Term::Variable(x)) => match literal(other) {
                        Some(v) => (x, v, true),
                        None => return,
                    },
                    _ => return,
                };
                let at = End::At(value);
                let interval = match (comparison, flipped) {
                    (Comparison::Eq(_), _) => Interval::point(value),
                    (Comparison::Lt(_), false) | (Comparison::Gt(_), true) => Interval {
                        lo: End::NegInf,
                        hi: at.add(End::At(-1)),
                    },
                    (Comparison::Le(_), false) | (Comparison::Ge(_), true) => Interval {
                        lo: End::NegInf,
                        hi: at,
                    },
                    (Comparison::Gt(_), false) | (Comparison::Lt(_), true) => Interval {
                        lo: at.add(End::At(1)),
                        hi: End::PosInf,
                    },
                    (Comparison::Ge(_), false) | (Comparison::Le(_), true) => Interval {
                        lo: at,
                        hi: End::PosInf,
                    },
                    (Comparison::Ne(_), _) => return,
                };
                Self::narrow(gamma, &symbol_name(variable), interval);
            }
            Constraint::Between {
                term: Term::Variable(variable),
                low,
                high,
            } => {
                let interval = Interval {
                    lo: literal(low).map_or(End::NegInf, End::At),
                    hi: literal(high).map_or(End::PosInf, End::At),
                };
                Self::narrow(gamma, &symbol_name(variable), interval);
            }
            Constraint::In {
                term: Term::Variable(variable),
                literals,
            } => {
                let values: Option<Vec<i128>> = literals.iter().map(integer).collect();
                if let Some(values) = values {
                    if let (Some(lo), Some(hi)) = (values.iter().min(), values.iter().max()) {
                        Self::narrow(gamma, &symbol_name(variable), Interval::new(*lo, *hi));
                    }
                }
            }
            Constraint::Or(branches) if branches.len() == 1 => {
                for constraint in &branches[0] {
                    Self::constrain(gamma, constraint);
                }
            }
            _ => {}
        }
    }

    /// The degree of `atom` given the bound variables: `Some(1)` when every
    /// column is bound (input sets), a declared key or degree on bound
    /// columns, else the declared rows; `None` is `⊤`.
    fn factor(&self, atom: &cq_syntax::Atom, bound: &BTreeSet<String>) -> (Option<u128>, String) {
        let relation = symbol_name(&atom.relation);
        let Some((_, sigma)) = self.sigma.get(&relation) else {
            return (None, format!("{relation}: undeclared"));
        };
        let positions: BTreeSet<usize> = atom
            .args
            .iter()
            .enumerate()
            .filter(|(_, argument)| {
                rust::variable(argument).is_none_or(|v| bound.contains(&symbol_name(v)))
            })
            .map(|(position, _)| position)
            .collect();
        if positions.len() == atom.args.len() {
            return (
                Some(1),
                format!("{relation}: all columns bound (input set)"),
            );
        }
        let degree = sigma.degree(&positions);
        match (degree, sigma.rows) {
            (Some(d), rows) => {
                let d = rows.map_or(d, |rows| d.min(rows));
                (
                    Some(d),
                    format!("{relation}: degree {d} on bound columns {positions:?}"),
                )
            }
            (None, Some(rows)) => (Some(rows), format!("{relation}: rows <= {rows}")),
            (None, None) => (
                None,
                format!(
                    "{relation}: no rows bound and no key or degree on bound columns {positions:?}"
                ),
            ),
        }
    }

    /// `N` for `body` given `bound`; extends `bound` with the body's binders.
    /// Every chain order is sound, so the least product over all orders is
    /// taken when the body has at most [`CHAIN_SEARCH`] chain steps; longer
    /// bodies chain greedily, smallest factor first.
    fn card(
        &self,
        body: &CommaList<BodyItem>,
        bound: &mut BTreeSet<String>,
        derivation: &mut Vec<String>,
    ) -> Option<u128> {
        // Variables equal to a literal or a closed value are determined.
        for item in body {
            match item {
                BodyItem::Equality(equality)
                    if matches!(equality.right, EqualityValue::Literal(_)) =>
                {
                    bound.insert(symbol_name(&equality.left));
                }
                BodyItem::Constraint(Constraint::Compare {
                    left: Term::Variable(v),
                    comparison: Comparison::Eq(_),
                    right: Term::Literal(_) | Term::Closed(_),
                })
                | BodyItem::Constraint(Constraint::Compare {
                    left: Term::Literal(_) | Term::Closed(_),
                    comparison: Comparison::Eq(_),
                    right: Term::Variable(v),
                }) => {
                    bound.insert(symbol_name(v));
                }
                _ => {}
            }
        }
        let body = Body {
            items: body.iter().collect(),
            logical: crate::blocks::bound(body).into_keys().collect(),
        };
        let steps = body
            .items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    BodyItem::Positive { .. }
                        | BodyItem::For(_)
                        | BodyItem::Block(_)
                        | BodyItem::Aggregate(_)
                        | BodyItem::Let(_)
                )
            })
            .count();
        let consumed = vec![false; body.items.len()];
        let chain = if steps <= CHAIN_SEARCH {
            self.least_chain(&body, consumed, bound.clone(), &mut BTreeMap::new())
        } else {
            self.greedy_chain(&body, consumed, bound.clone())
        };
        derivation.extend(chain.steps);
        *bound = chain.bound;
        chain.n
    }

    /// The least-`N` chain over the remaining steps of `body`.
    fn least_chain(
        &self,
        body: &Body<'_>,
        mut consumed: Vec<bool>,
        mut bound: BTreeSet<String>,
        memo: &mut BTreeMap<Vec<bool>, Chain>,
    ) -> Chain {
        body.close(&mut consumed, &mut bound);
        if let Some(chain) = memo.get(&consumed) {
            return chain.clone();
        }
        let mut best: Option<Chain> = None;
        for (index, item) in body.items.iter().enumerate() {
            if consumed[index] {
                continue;
            }
            let Some((factor, step, names)) = self.step(item, &bound) else {
                continue;
            };
            let mut next = consumed.clone();
            next[index] = true;
            let mut after = bound.clone();
            after.extend(names);
            let rest = self.least_chain(body, next, after, memo);
            let n = factor.zip(rest.n).and_then(|(a, b)| a.checked_mul(b));
            if best.as_ref().is_none_or(|current| tighter(n, current.n)) {
                let mut steps = vec![step];
                steps.extend(rest.steps);
                best = Some(Chain {
                    n,
                    steps,
                    bound: rest.bound,
                });
            }
        }
        let chain = best.unwrap_or(Chain {
            n: Some(1),
            steps: Vec::new(),
            bound,
        });
        memo.insert(consumed, chain.clone());
        chain
    }

    /// The chain that takes the smallest factor first at every step.
    fn greedy_chain(
        &self,
        body: &Body<'_>,
        mut consumed: Vec<bool>,
        mut bound: BTreeSet<String>,
    ) -> Chain {
        let mut n = Some(1u128);
        let mut steps = Vec::new();
        loop {
            body.close(&mut consumed, &mut bound);
            let mut best: Option<(usize, Option<u128>, String, Vec<String>)> = None;
            for (index, item) in body.items.iter().enumerate() {
                if consumed[index] {
                    continue;
                }
                let Some((factor, step, names)) = self.step(item, &bound) else {
                    continue;
                };
                if best
                    .as_ref()
                    .is_none_or(|current| tighter(factor, current.1))
                {
                    best = Some((index, factor, step, names));
                }
            }
            let Some((index, factor, step, names)) = best else {
                break;
            };
            consumed[index] = true;
            n = n.zip(factor).and_then(|(a, b)| a.checked_mul(b));
            steps.push(step);
            bound.extend(names);
        }
        Chain { n, steps, bound }
    }

    /// One relational or generating step of a chain given the bound
    /// variables: its factor (`None` is `⊤`), its derivation step and the
    /// names it binds. `None` for items that are not chain steps.
    fn step(
        &self,
        item: &BodyItem,
        bound: &BTreeSet<String>,
    ) -> Option<(Option<u128>, String, Vec<String>)> {
        Some(match item {
            BodyItem::Positive { atom } => {
                let (factor, step) = self.factor(atom, bound);
                (factor, step, atom.variables().map(symbol_name).collect())
            }
            BodyItem::For(generator) => {
                let length = match rust::unparen(&generator.expression) {
                    Expr::Range(syn::ExprRange {
                        start: Some(start),
                        end: Some(end),
                        limits,
                        ..
                    }) => integer(start).zip(integer(end)).map(|(a, b)| {
                        let b = if matches!(limits, syn::RangeLimits::Closed(_)) {
                            b + 1
                        } else {
                            b
                        };
                        u128::try_from((b - a).max(0)).unwrap_or(0)
                    }),
                    _ => None,
                };
                let step = match length {
                    Some(length) => {
                        format!("for {}: length {length}", tokens(&generator.pattern))
                    }
                    None => format!(
                        "for {}: generator length unbounded",
                        tokens(&generator.pattern)
                    ),
                };
                (
                    length,
                    step,
                    rust::bindings(&generator.pattern)
                        .iter()
                        .map(symbol_name)
                        .collect(),
                )
            }
            BodyItem::Block(block) => {
                let mut total = Some(0u128);
                let mut names = Vec::new();
                let mut steps = Vec::new();
                for branch in &block.branches {
                    let mut inner = bound.clone();
                    let mut branch_steps = Vec::new();
                    let arm = self.card(&branch.body, &mut inner, &mut branch_steps);
                    total = total.zip(arm).and_then(|(a, b)| a.checked_add(b));
                    names.extend(inner.difference(bound).cloned());
                    steps.push(branch_steps.join("; "));
                }
                let kind = match block.kind {
                    Kind::Union => "union",
                    Kind::Fallback => "fallback",
                };
                (
                    total,
                    format!("{kind} block: sum of arms [{}]", steps.join(" | ")),
                    names,
                )
            }
            BodyItem::Aggregate(aggregate) => (
                Some(1),
                "agg binding: one value".to_owned(),
                rust::bindings(&aggregate.pattern)
                    .iter()
                    .map(symbol_name)
                    .collect(),
            ),
            BodyItem::Let(binding) => (
                Some(1),
                "let: functional".to_owned(),
                rust::bindings(&binding.pattern)
                    .iter()
                    .map(symbol_name)
                    .collect(),
            ),
            _ => return None,
        })
    }

    /// Formal rule Sum-Fit: an exact sum's N times its argument interval, with 0, lies in the result type.
    /// Formal rule Count-Fit: an exact count's N lies in the result type.
    fn aggregate(
        &mut self,
        gamma: &Gamma,
        binding: &cq_syntax::algebra::AggregateBinding,
        name: String,
        valuations: Option<u128>,
    ) -> Aggregate {
        let carrier = Value::of_type(&binding.ty);
        let wrapper = match &binding.ty {
            syn::Type::Path(path) => path
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string()),
            _ => None,
        };
        let semantics = match (binding.kind, wrapper.as_deref(), carrier.kind) {
            (AggregateKind::Min | AggregateKind::Max, _, _) => Semantics::Extremum,
            (_, Some("Wrapping"), _) => Semantics::Modular,
            (_, Some("Saturating"), _) => Semantics::Saturating,
            (_, Some("Checked"), _) => Semantics::Checked,
            (_, Some("f32" | "f64"), _) => Semantics::FloatReassoc,
            (_, _, View::Int(_) | View::Decimal) => Semantics::Exact,
            _ => Semantics::Unstated,
        };
        let expected = match carrier.kind {
            View::Int(ty) => Some(ty),
            _ => None,
        };
        let argument = binding
            .expression
            .as_ref()
            .map(|expression| self.expr(gamma, expression, expected));
        let source = binding.expression.as_ref().map(tokens).unwrap_or_default();
        self.fold(
            name,
            source,
            binding.kind,
            tokens(&binding.ty),
            carrier,
            semantics,
            argument,
            valuations,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn fold(
        &mut self,
        name: String,
        source: String,
        fold: AggregateKind,
        ty: String,
        carrier: Value,
        semantics: Semantics,
        argument: Option<Value>,
        valuations: Option<u128>,
    ) -> Aggregate {
        let kind = match fold {
            AggregateKind::Count => "count",
            AggregateKind::Sum => "sum",
            AggregateKind::Min => "min",
            AggregateKind::Max => "max",
        };
        let n = valuations.map_or(End::PosInf, |n| {
            i128::try_from(n).map_or(End::PosInf, End::At)
        });
        let n_text = valuations.map_or("⊤".to_owned(), |n| n.to_string());
        let mut result = None;
        let range = carrier.interval;
        match (fold, semantics) {
            (AggregateKind::Count, Semantics::Exact) => {
                let interval = Interval {
                    lo: End::At(0),
                    hi: n,
                };
                result = Some(interval);
                if !range.is_some_and(|range| interval.within(range)) {
                    self.fail(
                        Rule::CountFit,
                        name.clone(),
                        format!("N = {n_text} exceeds {ty}"),
                    );
                }
            }
            (AggregateKind::Sum, Semantics::Exact) => match argument
                .and_then(|value| value.interval)
            {
                Some(interval) => {
                    let total = Interval {
                        lo: n.mul(interval.lo.min(End::At(0))),
                        hi: n.mul(interval.hi.max(End::At(0))),
                    };
                    result = Some(total);
                    if !range.is_some_and(|range| total.within(range)) {
                        self.fail(
                            Rule::SumFit,
                            name.clone(),
                            format!("N = {n_text}, argument {interval}, sum {total} exceeds {ty}"),
                        );
                    }
                }
                None => self.fail(
                    Rule::SumFit,
                    name.clone(),
                    "the argument has no integer interval".to_owned(),
                ),
            },
            (AggregateKind::Count | AggregateKind::Sum, Semantics::Unstated) => {
                self.fail(
                    if fold == AggregateKind::Count {
                        Rule::CountFit
                    } else {
                        Rule::SumFit
                    },
                    name.clone(),
                    format!("`{ty}` names no stated semantics"),
                );
            }
            _ => {}
        }
        Aggregate {
            name,
            source: format!("{kind}({source})"),
            kind,
            ty,
            semantics,
            argument: argument.and_then(|value| value.interval),
            result,
        }
    }
}
