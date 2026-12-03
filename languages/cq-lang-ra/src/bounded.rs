//! Named bounded reads. A source predicate is retained verbatim as a witness of
//! what a bound discharges; a residual is tested before accepting a row.
mod erasure;
pub use erasure::erase_bounded;

use crate::{Environment, Operator, Theta, kw, symbol_name};
use cq_syntax::{OrderFamily, constraint::{Comparison, Constraint, Term}};
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use std::collections::{BTreeMap, BTreeSet};
use syn::{Ident, Token, parse::{Parse, ParseStream}};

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

impl ReadTest {
    /// Materialize a predicate at the stream cursor, never duplicating a
    /// restriction already enforced by the right operand.
    pub fn operator(&self, input: Ident) -> Option<Operator> {
        if matches!(self, Self::Restrict(..)) { return None; }
        self.clone().into_operator(input)
    }

    fn into_operator(self, input: Ident) -> Option<Operator> {
        match self {
            Self::Restrict(..) => None,
            Self::Select(condition) => Some(Operator::Select(Box::new(crate::Select {
                select_token: Default::default(), input, if_token: Default::default(),
                condition_paren: Default::default(), condition,
            }))),
            Self::Guard(g) => Some(Operator::Guard(Box::new(crate::Guard {
                guard_token: Default::default(), input, if_token: Default::default(),
                capture: g.capture, condition_paren: Default::default(),
                condition: g.condition, environment: g.environment,
            }))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuardTest {
    pub capture: Option<cq_syntax::capture::kw::capture>,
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

/// Look only along the subset-preserving spine of an occurrence. A projection
/// can hide a restriction column, but a join must not subsequently reintroduce
/// a tested column from an unrelated row and claim it was preselected.
fn restriction(right: &Ident, selection: &Ident, theta: &Theta, definitions: &BTreeMap<String, &Operator>, info: &crate::Analysis) -> bool {
    let visible: BTreeSet<_> = theta.columns().intersection(&info[&symbol_name(right)].heading).cloned().collect();
    let selection = symbol_name(selection);
    let includes = |s: &Theta| theta.equalities.iter().all(|c| s.equalities.iter().any(|e| e == c))
        && theta.constraints.iter().all(|c| s.constraints.iter().any(|e| e == c));
    let mut name = symbol_name(right);
    loop {
        if !visible.is_subset(&info[&name].heading) { return false; }
        if name == selection {
            return match definitions.get(&name) {
                Some(Operator::Select(s)) => includes(&s.condition),
                Some(Operator::Bounded(b)) if b.left.is_none() && !b.membership => b.stream_predicates()
                    .any(|(_, t)| matches!(t.as_ref(), ReadTest::Select(s) if includes(s))),
                _ => false,
            };
        }
        let input = match definitions.get(&name) {
            Some(Operator::Select(s)) => &s.input,
            Some(Operator::Bounded(b)) if b.left.is_none() && !b.membership => &b.right,
            Some(Operator::Project(p)) => &p.input,
            Some(Operator::Semijoin(s)) => &s.left,
            Some(Operator::NaturalJoin(j)) => &j.left,
            _ => return false,
        };
        name = symbol_name(input);
    }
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

    /// Formal rule RA-Bounded: check the key, field and source witnesses, including the complete pre-witness residual.
    pub(crate) fn check(&self, info: &crate::Analysis, definitions: &BTreeMap<String, &Operator>, logical: &BTreeSet<String>, captures: &cq_syntax::Captures) -> syn::Result<(crate::Heading,Vec<String>)> {
        let bad = |message| syn::Error::new_spanned(self, format!("RA-Bounded: {message}"));
        let empty = BTreeSet::new();
        let left = self.left.as_ref().map(|id| crate::earlier_relation(id,info)).transpose()?;
        let (right_name, right) = crate::earlier_relation(&self.right,info)?;
        let parent = left.as_ref().map_or(&empty, |(_,r)| &r.heading);
        let key: BTreeSet<_> = self.key.iter().map(symbol_name).collect();
        if self.input_result.is_some() != self.left.is_some() || key.len() != self.key.len()
            || !parent.intersection(&right.heading).eq(key.iter()) { return Err(bad("incorrect join or equality key")); }
        let joined: BTreeSet<_> = parent.union(&right.heading).cloned().collect();
        let fields = || std::iter::once((&self.search,false)).chain(self.summary.iter().map(|f|(f,true)));
        for (f, summary) in fields() {
            let name = symbol_name(&f.column);
            if f.bounds.is_empty() || !right.heading.contains(&name) || parent.contains(&name)
                || summary && name == symbol_name(&self.search.column) { return Err(bad("invalid ordered field")); }
            for b in &f.bounds {
                if !b.op.ordered() || summary && b.exact { return Err(bad("invalid bound operator or quality")); }
                match &b.term {
                    Term::Variable(v) if !parent.contains(&symbol_name(v)) => return Err(bad("probe is not supplied by the parent")),
                    Term::Closed(e) if !cq_syntax::rust::known_uses(e,logical).is_empty() => return Err(bad("closed probe reads a query column")),
                    _ => {}
                }
                if !self.predicates.iter().any(|p| {
                    if p.source != b.source || !b.exact && !p.residual { return false; }
                    let theta = match &p.test {ReadTest::Select(t)|ReadTest::Restrict(_,t) => t, _ => return false};
                    theta.constraints.iter().any(|c| comparisons(c, false, &|l,op,r| matches_bound(f,b,l,op,r)))
                }) { return Err(bad("bound lacks its source comparison or lossy recheck")); }
            }
        }
        for p in &self.predicates {
            if p.result.is_none() != matches!(p.test,ReadTest::Restrict(..)) { return Err(bad("incorrect predicate result")); }
            let theta = match &p.test {
                ReadTest::Restrict(id,t) => {
                    t.check()?;
                    if !restriction(&self.right,id,t,definitions,info) { return Err(bad("restriction not enforced by the right input")); }
                    t
                }
                ReadTest::Select(t) => {
                    t.check()?;
                    if !t.columns().is_subset(&joined) { return Err(bad("selection reads unavailable column")); }
                    if t.constraints.iter().flat_map(Constraint::parameters).any(|e| !cq_syntax::rust::known_uses(e,logical).is_empty()) {
                        return Err(bad("closed selection operand reads a query column"));
                    }
                    t
                }
                ReadTest::Guard(g) => {
                    cq_syntax::capture::check_reference(g.capture.as_ref(), &g.condition, captures)?;
                    if let Some(env) = &g.environment { env.check(&joined,&g.condition)?; }
                    else if !cq_syntax::rust::known_uses(&g.condition,logical).is_subset(&joined) { return Err(bad("guard reads unavailable column")); }
                    if !p.residual { return Err(bad("cannot discharge an opaque guard")); }
                    continue;
                }
            };
            if !p.residual && (!theta.equalities.is_empty() || !theta.constraints.iter().all(|c| comparisons(c, true, &|l,op,r| {
                fields().any(|(f,_)| f.bounds.iter().any(|b| b.source == p.source && b.exact && matches_bound(f,b,l,op,r)))
            }))) { return Err(bad("source not wholly discharged by exact bounds")); }
        }
        let heading = if self.membership { parent.clone() } else { joined };
        let operands = left.into_iter().map(|(name,_)|name).chain([right_name]).collect();
        Ok((heading,operands))
    }
}
