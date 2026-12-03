//! A bounded read names its conjuncts by immutable NF clause number within
//! the read's occurrence scope, never by their offset in a mutable schedule.
use std::collections::{BTreeMap, BTreeSet};
use cq_syntax::constraint::{Comparison, Constraint, Term};
use quote::{quote, ToTokens};
use syn::{Ident, Token, parse::{Parse, ParseStream}};
use crate::{Analysis, Step, Subatom, symbol_name};

pub mod kw {
    syn::custom_keyword!(access);
    syn::custom_keyword!(identity);
    syn::custom_keyword!(exact);
    syn::custom_keyword!(lossy);
    syn::custom_keyword!(membership);
    syn::custom_keyword!(payload);
    syn::custom_keyword!(summary);
    syn::custom_keyword!(new_recursive_layout_without_evidence);
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bound {
    pub source: usize,
    pub op: Comparison,
    pub term: Term,
    pub exact: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    pub column: usize,
    pub family: cq_syntax::OrderFamily,
    pub bounds: Vec<Bound>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Access {
    pub key: Vec<usize>,
    pub search: Field,
    pub summary: Option<Field>,
    pub residual: Vec<usize>,
    pub membership: bool,
    /// Candidate only: its comparison was not attached under D4.
    pub refused: bool,
}
fn number(input: ParseStream<'_>) -> syn::Result<usize> { input.parse::<syn::LitInt>()?.base10_parse() }
fn indices(input: ParseStream<'_>) -> syn::Result<Vec<usize>> {
    let b; syn::bracketed!(b in input);
    Ok(b.parse_terminated(number, Token![,])?.into_iter().collect())
}
impl Parse for Bound {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let source = number(input)?;
        let op = input.parse()?;
        let term = input.parse()?;
        let exact = if input.peek(kw::exact) { input.parse::<kw::exact>()?; true }
            else { input.parse::<kw::lossy>()?; false };
        Ok(Self { source, op, term, exact })
    }
}
impl Parse for Field {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let column = number(input)?;
        input.parse::<kw::identity>()?;
        let bounds; syn::bracketed!(bounds in input);
        Ok(Self { column, family: cq_syntax::OrderFamily::Identity,
            bounds: bounds.parse_terminated(Bound::parse, Token![,])?.into_iter().collect() })
    }
}
impl Parse for Access {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        input.parse::<kw::access>()?;
        let key = indices(input)?;
        let search = input.parse()?;
        let summary = if input.peek(kw::summary) { input.parse::<kw::summary>()?; Some(input.parse()?) } else { None };
        let residual = indices(input)?;
        let membership = if input.peek(kw::membership) { input.parse::<kw::membership>()?; true }
            else { input.parse::<kw::payload>()?; false };
        let refused = input.peek(kw::new_recursive_layout_without_evidence);
        if refused { input.parse::<kw::new_recursive_layout_without_evidence>()?; }
        Ok(Self { key, search, summary, residual, membership, refused })
    }
}
impl ToTokens for Bound {
    fn to_tokens(&self, t: &mut proc_macro2::TokenStream) {
        let Self { source, op, term, exact } = self;
        let source = syn::Index::from(*source);
        let quality = if *exact { quote!(exact) } else { quote!(lossy) };
        t.extend(quote!(#source #op #term #quality));
    }
}
impl ToTokens for Field {
    fn to_tokens(&self, t: &mut proc_macro2::TokenStream) {
        let column = syn::Index::from(self.column);
        let family = match self.family { cq_syntax::OrderFamily::Identity => quote!(identity) };
        let bounds = &self.bounds;
        t.extend(quote!(#column #family [#(#bounds),*]));
    }
}
impl ToTokens for Access {
    fn to_tokens(&self, t: &mut proc_macro2::TokenStream) {
        let key = self.key.iter().copied().map(syn::Index::from);
        let search = &self.search;
        let summary = self.summary.as_ref().map(|d| quote!(summary #d));
        let residual = self.residual.iter().copied().map(syn::Index::from);
        let protocol = if self.membership { quote!(membership) } else { quote!(payload) };
        let refusal = self.refused.then(|| quote!(new_recursive_layout_without_evidence));
        t.extend(quote!(access [#(#key),*] #search #summary [#(#residual),*] #protocol #refusal));
    }
}

/// Visit conjunctive inequalities without inspecting Rust or distributing OR.
/// Return true iff the emitted tests together are equivalent to the source.
pub fn comparisons(c: &Constraint, visit: &mut impl FnMut(&Term, Comparison, &Term)) -> bool {
    match c {
        Constraint::Compare { left, comparison, right } if comparison.ordered() => {
            visit(left, *comparison, right); true
        }
        Constraint::Between { term, low, high } => {
            visit(term, Comparison::Ge(Default::default()), low);
            visit(term, Comparison::Le(Default::default()), high); true
        }
        Constraint::Or(branches) if branches.len() == 1 => {
            let mut complete = true;
            for c in &branches[0] { complete &= comparisons(c, visit); }
            complete
        }
        _ => false,
    }
}
pub fn reverse(op: Comparison) -> Comparison {
    match op {
        Comparison::Lt(_) => Comparison::Gt(Default::default()), Comparison::Le(_) => Comparison::Ge(Default::default()),
        Comparison::Gt(_) => Comparison::Lt(Default::default()), Comparison::Ge(_) => Comparison::Le(Default::default()),
        other => other,
    }
}
/// Scope-local predicate placements. A prefix predicate belongs to the read
/// introducing its operands only until another stream operation intervenes.
/// A restriction instead carries its exact occurrence identity explicitly.
pub fn placed<'a>(steps: &'a [Step], facts: &'a Analysis, k: usize) -> impl Iterator<Item = (usize, usize, Option<&'a Constraint>)> {
    let Step::Atom(atom, _) = &steps[k] else { unreachable!() };
    let unary: BTreeSet<_> = steps[..k].iter().map_while(|s| match s { Step::Restrict(r,_) => Some(r), _ => None })
        .filter(|r| r.clause == atom.clause)
        .filter_map(|r| r.ordered.as_ref().and_then(|u| facts.atoms[&atom.clause()].args.get(u.search.column))
            .and_then(cq_syntax::rust::variable)).collect();
    let restrictions = steps[..k].iter().enumerate().filter_map(move |(j, step)| {
        if let Step::Restrict(r, _) = step {
            if r.clause == atom.clause {
                if !unary.is_empty() && r.predicate.equality().is_none() {
                    let mut vars = r.predicate.variables();
                    if vars.next().is_some_and(|v| unary.contains(v) && vars.all(|other| other == v)) {
                        return None; // already enforced on the occurrence, before projection
                    }
                }
                return facts.predicate_source.get(&j).map(|&source| (j, source, Some(&r.predicate)));
            }
        }
        None
    });
    restrictions.chain(steps.iter().enumerate().skip(k+1)
        .take_while(|(_,step)| matches!(step, Step::Constraint(..) | Step::Guard(..) | Step::Equality(..)))
        .filter_map(move |(j, step)| {
            if facts.order[j].required.is_disjoint(&facts.order[k].provides) { return None; }
            facts.predicate_source.get(&j).map(|&source| (j, source, match step { Step::Constraint(c, _) => Some(c), _ => None }))
        }))
}
/// Subatoms omit literal arguments; access ordinals always name declared
/// columns, including those following a literal in the source occurrence.
pub fn columns<'a>(facts: &Analysis, atom: &'a Subatom) -> Vec<(usize, &'a Ident)> {
    facts.atoms[&atom.clause()].args.iter().enumerate()
        .filter(|(_, e)| cq_syntax::rust::variable(e).is_some()).zip(&atom.columns)
        .filter_map(|((i,_), c)| match c { crate::Column::Variable(v) => Some((i,v)), _ => None }).collect()
}
/// A closed domain's lower/upper capture is an OrderedCodeDomain witness.
/// Equality codes alone promise no order. A native codec may likewise
/// explicitly withhold an order family.
pub struct Inputs<'a> {
    pub schema: BTreeMap<String, &'a crate::cq::RelationDecl>,
    pub ordering: Option<&'a crate::ordering::OrderingFacts>,
    captures: &'a cq_syntax::Captures,
}
impl<'a> Inputs<'a> {
    pub fn new(cq: &'a crate::cq::Program, ordering: Option<&'a crate::ordering::OrderingFacts>) -> Self {
        Self { schema: cq.inputs().map(|d| (symbol_name(&d.name),d)).collect(), ordering, captures: &cq.query.captures }
    }
    pub fn ordered(&self, relation: &crate::cq::RelationDecl, i: usize) -> bool {
        let column = &relation.columns[i];
        if let Some(o) = self.ordering.and_then(|o| o.origin(&relation.name)) {
            if !o.columns.iter().position(|v| v == &column.name).is_some_and(|n| !o.unordered.contains(&n)) { return false; }
        }
        use cq_syntax::{Capture, capture::DomainFunction};
        column.domain.as_ref().is_none_or(|domain| self.captures.items.iter().any(|c|
            matches!(c, Capture::Domain(d) if d.domain.id == domain.id
                && matches!(d.function, DomainFunction::Lower | DomainFunction::Upper))))
    }
    pub fn admitted(&self, declaration: &crate::cq::RelationDecl, key: &[usize], i: usize) -> bool {
        self.ordering.is_none_or(|o| o.admits(declaration, key, i))
    }
}
pub(crate) fn check_scope(cq: &crate::cq::Program, program: &crate::Program, facts: &Analysis) -> syn::Result<()> {
    fn visit(inputs: &Inputs<'_>, steps: &[Step], facts: &Analysis) -> syn::Result<()> {
        crate::unary::check(steps, facts, inputs)?;
        for (k, step) in steps.iter().enumerate() {
            match step {
                Step::Atom(atom, _) => if let Some(a) = &atom.access {
                    check(steps, facts, k, atom, a, inputs)?;
                },
                Step::Block(b, _) => {
                    if b.source.access.is_some() { return crate::error(b, "VO-Access: block is not a base read"); }
                    for (arm, f) in b.branches.iter().zip(&facts.branches[&b.source.clause()]) {
                        visit(inputs, &arm.steps, f)?;
                    }
                }
                Step::Reduce(r, _) => {
                    let crate::Reduction::With(_, support) = &r.reduction;
                    if support.access.is_some() { return crate::error(r, "VO-Access: reduction support is not a stream read"); }
                }
                _ => {}
            }
        }
        Ok(())
    }
    visit(&Inputs::new(cq, program.valuation.ordering.as_ref()), &program.valuation.steps, facts)
}
/// Exactly the variables retained beyond this read and its attached tests.
pub fn membership(steps: &[Step], facts: &Analysis, k: usize, output: &BTreeSet<String>, attached: &BTreeSet<usize>) -> bool {
    facts.introduces[k].iter().all(|v| !output.contains(v) && !steps.iter().enumerate().skip(k+1).any(|(j, _)| {
        let next = &facts.order[j];
        !attached.contains(&j) && (next.required.contains(v) || next.atom && next.provides.contains(v))
    }))
}

/// Formal rule VO-Access: verify the recorded operand, occurrence, prefix,
/// source and residual implication witnesses; never replay field selection.
fn check(steps: &[Step], facts: &Analysis, k: usize, atom: &Subatom, a: &Access, inputs: &Inputs<'_>) -> syn::Result<()> {
    let bad = |s| syn::Error::new_spanned(atom, format!("VO-Access: {s}"));
    let parent = &facts.provided_before[k];
    let visible = columns(facts, atom);
    if !visible.iter().filter(|(_,v)| parent.contains(&symbol_name(v))).map(|(i,_)| *i).eq(a.key.iter().copied()) {
        return Err(bad("incorrect equality key"));
    }
    let sources: BTreeMap<_, _> = placed(steps, facts, k).map(|(j, s, c)| (s, (j, c))).collect();
    let mut discharged: BTreeMap<usize, Vec<(&Ident, &Bound)>> = BTreeMap::new();
    for (field, summary) in std::iter::once((&a.search, false)).chain(a.summary.iter().map(|f| (f, true))) {
        let Some(&(_, v)) = visible.iter().find(|(i,_)| *i == field.column) else { return Err(bad("missing retained field")) };
        if field.bounds.is_empty() || parent.contains(&symbol_name(v)) || summary && field.column == a.search.column { return Err(bad("invalid bound field")); }
        let declaration = inputs.schema[&symbol_name(&atom.relation)];
        if !inputs.ordered(declaration, field.column) { return Err(bad("column has no order realization")); }
        if !summary && a.refused == inputs.admitted(declaration, &a.key, field.column) {
            return Err(bad("new recursive order requires evidence"));
        }
        if a.refused && summary { return Err(bad("refused read requests a summary")); }
        for b in &field.bounds {
            let Some((_, Some(c))) = sources.get(&b.source) else { return Err(bad("bound source is not placed at this read")) };
            if let Term::Variable(probe) = &b.term {
                if !parent.contains(&symbol_name(probe)) || visible.iter().any(|(_, rhs)| *rhs == probe) {
                    return Err(bad("probe term must be supplied by the prefix and absent from the right heading"));
                }
            }
            let mut matches = false;
            comparisons(c, &mut |l, op, r| matches |= equivalent(v, b, l, op, r));
            if !matches || b.exact == summary { return Err(bad("source comparison or quality mismatch")); }
            if b.exact && !a.refused { discharged.entry(b.source).or_default().push((v, b)); }
        }
    }
    let mut residual = BTreeSet::new();
    for (&source, &(_, c)) in &sources {
        let exact = c.is_some_and(|c| {
            let mut covered = true;
            comparisons(c, &mut |l, op, r| covered &= discharged.get(&source).is_some_and(|bounds|
                bounds.iter().any(|(v,b)| equivalent(v,b,l,op,r)))) && covered
        });
        if !exact { residual.insert(source); }
    }
    if !a.residual.iter().copied().eq(residual) { return Err(bad("residual does not cover precisely the undischarged sources")); }
    let attached = if a.refused { BTreeSet::new() } else { sources.values().map(|(j,_)| *j).collect() };
    if a.membership != membership(steps, facts, k, &facts.output, &attached) { return Err(bad("read protocol violates suffix liveness")); }
    Ok(())
}
fn equivalent(v: &Ident, b: &Bound, left: &Term, op: Comparison, right: &Term) -> bool {
    (matches!(left, Term::Variable(x) if x == v) && b.op == op && &b.term == right) ||
    (matches!(right, Term::Variable(x) if x == v) && b.op == reverse(op) && &b.term == left)
}
