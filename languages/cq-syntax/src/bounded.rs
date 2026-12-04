//! Shared syntax for named bounded reads and their complete comparison witnesses.
use crate::{OrderFamily, algebra::{Environment, Theta}, constraint::{Comparison, Constraint, Term}, symbol_name};
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use std::collections::BTreeSet;
use syn::{Ident, Token, parse::{Parse, ParseStream}};

pub mod kw {
    pub(super) use crate::algebra::kw::{guard, scope, select, with};
    syn::custom_keyword!(bounded);
    syn::custom_keyword!(key);
    syn::custom_keyword!(ordered);
    syn::custom_keyword!(identity);
    syn::custom_keyword!(summary);
    syn::custom_keyword!(exact);
    syn::custom_keyword!(lossy);
    syn::custom_keyword!(rows);
    syn::custom_keyword!(membership);
    syn::custom_keyword!(discharged);
    syn::custom_keyword!(residual);
    syn::custom_keyword!(restrict);
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundedJoin {
    /// No left operand denotes the singleton empty valuation.
    pub left: Option<Ident>,
    pub right: Ident,
    /// Name of the expanded join, absent for a first read.
    pub input_result: Option<Ident>,
    pub key: Vec<Ident>,
    pub search: BoundField,
    pub summary: Option<BoundField>,
    pub membership: bool,
    pub predicates: Vec<ReadPredicate>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundField {
    pub column: Ident,
    pub family: OrderFamily,
    pub bounds: Vec<ReadBound>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadBound {
    pub source: usize,
    pub op: Comparison,
    pub term: Term,
    pub exact: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadPredicate {
    pub source: usize,
    pub residual: bool,
    /// Name of the expanded stream test. Occurrence restrictions already
    /// have a result in the DAG and do not define another one.
    pub result: Option<Ident>,
    pub test: ReadTest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadTest {
    /// The named right-ancestor Select enforces these conjuncts already.
    Restrict(Ident, Theta),
    Select(Theta),
    Guard(Box<GuardTest>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuardTest {
    pub capture: Option<crate::capture::kw::capture>,
    pub condition: syn::Expr,
    pub environment: Option<Environment>,
}

fn list<T: Parse>(input: ParseStream<'_>) -> syn::Result<Vec<T>> {
    let b;
    syn::bracketed!(b in input);
    Ok(b.parse_terminated(T::parse, Token![,])?.into_iter().collect())
}
fn optional_id(input: ParseStream<'_>) -> syn::Result<Option<Ident>> {
    let b;
    syn::bracketed!(b in input);
    if b.is_empty() { return Ok(None); }
    let id = b.parse()?;
    if !b.is_empty() { return Err(b.error("expected one result name")); }
    Ok(Some(id))
}
fn source(input: ParseStream<'_>) -> syn::Result<usize> { input.parse::<syn::LitInt>()?.base10_parse() }
fn parens<T: Parse>(input: ParseStream<'_>) -> syn::Result<T> {
    let b;
    syn::parenthesized!(b in input);
    let value = b.parse()?;
    if !b.is_empty() { return Err(b.error("unexpected trailing predicate tokens")); }
    Ok(value)
}
impl Parse for BoundedJoin {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        input.parse::<kw::bounded>()?;
        let left = optional_id(input)?;
        input.parse::<kw::with>()?;
        let right = input.parse()?;
        input.parse::<Token![as]>()?;
        let input_result = optional_id(input)?;
        input.parse::<kw::key>()?;
        let key = list(input)?;
        input.parse::<kw::ordered>()?;
        let search = input.parse()?;
        let summary = if input.peek(kw::summary) {
            input.parse::<kw::summary>()?;
            Some(input.parse()?)
        } else { None };
        let membership = if input.peek(kw::membership) {
            input.parse::<kw::membership>()?; true
        } else { input.parse::<kw::rows>()?; false };
        input.parse::<Token![where]>()?;
        Ok(Self {left, right, input_result, key, search, summary, membership, predicates: list(input)?})
    }
}
impl ToTokens for BoundedJoin {
    fn to_tokens(&self, t: &mut TokenStream) {
        let Self {left,right,input_result,key,search,summary,membership,predicates} = self;
        let summary = summary.as_ref().map(|f| quote!(summary #f));
        let protocol = if *membership { quote!(membership) } else { quote!(rows) };
        t.extend(quote!(bounded [#left] with #right as [#input_result] key [#(#key),*]
            ordered #search #summary #protocol where [#(#predicates),*]));
    }
}
impl Parse for BoundField {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let column = input.parse()?;
        input.parse::<kw::identity>()?;
        Ok(Self {column, family: OrderFamily::Identity, bounds: list(input)?})
    }
}
impl ToTokens for BoundField {
    fn to_tokens(&self, t: &mut TokenStream) {
        let Self {column,family,bounds} = self;
        let family = match family {OrderFamily::Identity => quote!(identity)};
        t.extend(quote!(#column #family [#(#bounds),*]));
    }
}
impl Parse for ReadBound {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let source = source(input)?;
        let op = input.parse()?;
        let term = input.parse()?;
        let exact = if input.peek(kw::exact) {input.parse::<kw::exact>()?; true}
            else {input.parse::<kw::lossy>()?; false};
        Ok(Self {source, op, term, exact})
    }
}
impl ToTokens for ReadBound {
    fn to_tokens(&self, t: &mut TokenStream) {
        let Self {source, op, term, exact} = self;
        let n = proc_macro2::Literal::usize_unsuffixed(*source);
        let quality = if *exact { quote!(exact) } else { quote!(lossy) };
        t.extend(quote!(#n #op #term #quality));
    }
}
impl Parse for ReadPredicate {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let source = source(input)?;
        let residual = if input.peek(kw::residual) {input.parse::<kw::residual>()?; true}
            else {input.parse::<kw::discharged>()?; false};
        input.parse::<Token![as]>()?;
        let result = optional_id(input)?;
        let test = if input.peek(kw::select) {
            input.parse::<kw::select>()?;
            ReadTest::Select(parens(input)?)
        } else if input.peek(kw::restrict) {
            input.parse::<kw::restrict>()?;
            ReadTest::Restrict(input.parse()?, parens(input)?)
        } else {
            input.parse::<kw::guard>()?;
            let capture = input.parse()?;
            let condition = parens(input)?;
            let environment = if input.peek(kw::scope) {Some(input.parse()?)} else {None};
            ReadTest::Guard(Box::new(GuardTest {capture, condition, environment}))
        };
        Ok(Self {source,residual,result,test})
    }
}
impl ToTokens for ReadPredicate {
    fn to_tokens(&self, t: &mut TokenStream) {
        let Self {source,residual,result,test} = self;
        let n = proc_macro2::Literal::usize_unsuffixed(*source);
        let flag = if *residual {quote!(residual)} else {quote!(discharged)};
        let test = match test {
            ReadTest::Restrict(id,p) => quote!(restrict #id (#p)),
            ReadTest::Select(p) => quote!(select (#p)),
            ReadTest::Guard(g) => {
                let GuardTest {capture,condition,environment} = &**g;
                quote!(guard #capture (#condition) #environment)
            }
        };
        t.extend(quote!(#n #flag as [#result] #test));
    }
}

/// An individual bound needs one matching implied comparison. Discharging an
/// entire source needs every conjunct (both endpoints of a band). Neither
/// test treats an arm of a real disjunction as a necessary condition.
fn comparisons(
    c: &Constraint,
    all: bool,
    matches: &impl Fn(&Term, Comparison, &Term) -> bool,
) -> bool {
    match c {
        Constraint::Compare { left, comparison, right } if comparison.ordered() => {
            matches(left, *comparison, right)
        }
        Constraint::Between { term, low, high } => {
            let lower = matches(term, Comparison::Ge(Default::default()), low);
            if lower != all { return lower; }
            matches(term, Comparison::Le(Default::default()), high)
        }
        Constraint::Or(arms) if arms.len() == 1 => {
            let mut cs = arms[0].iter();
            if all { cs.all(|c| comparisons(c, all, matches)) }
            else { cs.any(|c| comparisons(c, all, matches)) }
        }
        _ => false,
    }
}
fn matches_bound(field: &BoundField, bound: &ReadBound, l: &Term, op: Comparison, r: &Term) -> bool {
    let column = |t: &Term| matches!(t, Term::Variable(x) if x == &field.column);
    let reverse = match op {
        Comparison::Le(_) => Comparison::Ge(Default::default()), Comparison::Lt(_) => Comparison::Gt(Default::default()),
        Comparison::Ge(_) => Comparison::Le(Default::default()), Comparison::Gt(_) => Comparison::Lt(Default::default()),
        _ => return false,
    };
    (column(l) && bound.op == op && &bound.term == r) || (column(r) && bound.op == reverse && &bound.term == l)
}

impl BoundedJoin {
    /// A combined occurrence selection can discharge several source clauses.
    /// Only consecutive select predicates with the same result form a group.
    fn stream_groups(&self) -> impl Iterator<Item = (&Ident, &[ReadPredicate])> {
        let mut remaining = self.predicates.as_slice();
        std::iter::from_fn(move || loop {
            let (first, tail) = remaining.split_first()?;
            let Some(id) = &first.result else { remaining = tail; continue };
            let count = if matches!(first.test, ReadTest::Select(_)) {
                1 + tail.iter().take_while(|p| p.result.as_ref() == Some(id) && matches!(p.test, ReadTest::Select(_))).count()
            } else { 1 };
            let (group, tail) = remaining.split_at(count);
            remaining = tail;
            return Some((id, group));
        })
    }

    /// Stream tests in their original group and order. Occurrence predicates
    /// were already tested on the right. Each combined Select is a conjunction
    /// of exactly the source predicates recorded against its result.
    pub fn stream_predicates(&self) -> impl Iterator<Item = (&Ident, std::borrow::Cow<'_,ReadTest>)> {
        self.stream_groups().map(|(id, group)| {
            if group.len() == 1 { return (id, std::borrow::Cow::Borrowed(&group[0].test)); }
            let mut combined = Theta::default();
            for p in group {
                let ReadTest::Select(theta) = &p.test else { unreachable!("selection group") };
                combined.equalities.extend(theta.equalities.iter().cloned());
                combined.constraints.extend(theta.constraints.iter().cloned());
            }
            (id, std::borrow::Cow::Owned(ReadTest::Select(combined)))
        })
    }

    /// Whether the exact bounds cover the *whole* predicate, not just one
    /// endpoint or one conjunct. The executable residual may omit only those
    /// stream tests for which this holds.
    pub fn discharges(&self, p: &ReadPredicate) -> bool {
        self.covered(p) && !std::iter::once(&self.search).chain(&self.summary).any(|f| {
            f.bounds.iter().any(|b| b.source == p.source && !b.exact && Self::justifies(p, f, b))
        })
    }

    fn justifies(p: &ReadPredicate, f: &BoundField, b: &ReadBound) -> bool {
        let theta = match &p.test {
            ReadTest::Select(t) | ReadTest::Restrict(_, t) => t,
            ReadTest::Guard(_) => return false,
        };
        theta.constraints.iter().any(|c| comparisons(c, false, &|l,op,r| matches_bound(f,b,l,op,r)))
    }

    fn covered(&self, p: &ReadPredicate) -> bool {
        let theta = match &p.test {
            ReadTest::Select(t) | ReadTest::Restrict(_, t) => t,
            ReadTest::Guard(_) => return false,
        };
        theta.equalities.is_empty() && theta.constraints.iter().all(|c| comparisons(c, true, &|l,op,r| {
            self.search.bounds.iter().any(|b| b.source == p.source && b.exact && matches_bound(&self.search,b,l,op,r))
        }))
    }

    /// Validate the recorded comparison witnesses against actual operand
    /// headings and scopes. The caller supplies its own proof of preselection
    /// along the right operand's lineage; no join order or index is selected.
    pub fn check_fields(
        &self, parent: &BTreeSet<String>, right: &BTreeSet<String>, logical: &BTreeSet<String>,
        captures: &crate::Captures, restricted: impl Fn(&Ident, &Theta) -> bool,
    ) -> syn::Result<BTreeSet<String>> {
        let bad = |message| syn::Error::new_spanned(self, format!("RA-Bounded: {message}"));
        let key: BTreeSet<_> = self.key.iter().map(symbol_name).collect();
        if self.input_result.is_some() != self.left.is_some() || key.len() != self.key.len()
            || !parent.intersection(right).eq(key.iter()) { return Err(bad("incorrect join or equality key")); }
        let joined: BTreeSet<_> = parent.union(right).cloned().collect();
        let fields = || std::iter::once((&self.search,false)).chain(self.summary.iter().map(|f|(f,true)));
        for (f, summary) in fields() {
            let name = symbol_name(&f.column);
            if f.bounds.is_empty() || !right.contains(&name) || parent.contains(&name)
                || summary && name == symbol_name(&self.search.column) { return Err(bad("invalid ordered field")); }
            for b in &f.bounds {
                if !b.op.ordered() || summary && b.exact { return Err(bad("invalid bound operator or quality")); }
                match &b.term {
                    Term::Variable(v) if !parent.contains(&symbol_name(v)) => return Err(bad("probe is not supplied by the parent")),
                    Term::Variable(v) if right.contains(&symbol_name(v)) => return Err(bad("probe term also belongs to right heading")),
                    Term::Closed(e) if !crate::rust::known_uses(e,logical).is_empty() => return Err(bad("closed probe reads a query column")),
                    _ => {}
                }
                if !self.predicates.iter().any(|p| {
                    p.source == b.source && (b.exact || p.residual) && Self::justifies(p, f, b)
                }) { return Err(bad("bound lacks its source comparison or lossy recheck")); }
            }
        }
        for p in &self.predicates {
            if p.result.is_none() != matches!(p.test,ReadTest::Restrict(..)) { return Err(bad("incorrect predicate result")); }
            match &p.test {
                ReadTest::Restrict(id,t) => {
                    t.check()?;
                    if !restricted(id,t) { return Err(bad("restriction not enforced by the right input")); }
                }
                ReadTest::Select(t) => {
                    t.check()?;
                    if !t.columns().is_subset(&joined) { return Err(bad("selection reads unavailable column")); }
                    if t.constraints.iter().flat_map(Constraint::parameters).any(|e| !crate::rust::known_uses(e,logical).is_empty()) {
                        return Err(bad("closed selection operand reads a query column"));
                    }
                }
                ReadTest::Guard(g) => {
                    crate::capture::check_reference(g.capture.as_ref(), &g.condition, captures)?;
                    if let Some(env) = &g.environment { env.check(&joined,&g.condition)?; }
                    else if !crate::rust::known_uses(&g.condition,logical).is_subset(&joined) { return Err(bad("guard reads unavailable column")); }
                    if !p.residual { return Err(bad("cannot discharge an opaque guard")); }
                    continue;
                }
            };
            if !p.residual && !self.covered(p) { return Err(bad("source not wholly discharged by exact bounds")); }
        }
        Ok(if self.membership { parent.clone() } else { joined })
    }
}
