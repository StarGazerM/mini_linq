//! Physical consumes a named IX order. Source clauses retained on the read
//! are proofs of discharge or placement, not a second executable filter.
use super::{Analysis, Operator, Row, symbol_name};
use cq_syntax::{algebra::Theta, bounded::{BoundedJoin, ReadPredicate, ReadTest}, constraint::Term};
use quote::{ToTokens, quote};
use std::collections::{BTreeMap, BTreeSet};
use syn::{Ident, Token, parse::{Parse, ParseStream}};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bounded {
    /// Exact covering IX-Ordered descriptor; checked at the IX/Physical seam.
    pub demand: Ident,
    pub read: BoundedJoin,
}

impl Parse for Bounded {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        input.parse::<Token![@]>()?;
        Ok(Self { demand: input.parse()?, read: input.parse()? })
    }
}
impl ToTokens for Bounded {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        let Self { demand, read } = self;
        tokens.extend(quote!(@#demand #read));
    }
}

impl Bounded {
    /// Formal rule PH-Witness: evaluate these tests on the candidate row before accepting it (and before projecting membership to the parent).
    pub fn residuals(&self) -> impl Iterator<Item = &ReadPredicate> {
        self.read.predicates.iter().filter(|p| p.residual && !matches!(p.test, ReadTest::Restrict(..)))
    }

    /// A provider of the existing closed, exact identity window can serve
    /// this read. This chooses no bounds: they are explicit in the read.
    pub fn closed_window(&self) -> bool {
        let r = &self.read;
        r.left.is_none() && !r.membership && r.summary.is_none()
            && r.search.family == cq_syntax::OrderFamily::Identity
            && r.search.bounds.iter().all(|b| b.exact)
            && self.residuals().next().is_none()
    }

    /// Formal rule PH-H-Bounds: validate the recorded key, ordered right fields, parent-only bound terms and complete pre-witness tests against actual inputs.
    pub(super) fn check(
        &self, parent: &Row, right: &Row, logical: &BTreeSet<String>, captures: &cq_syntax::Captures,
        restricted: impl Fn(&Ident, &Theta) -> bool,
    ) -> syn::Result<()> {
        let r = &self.read;
        let h = parent.bindings.keys().cloned().collect();
        let rh = right.bindings.keys().cloned().collect();
        r.check_fields(&h, &rh, logical, captures, restricted)?;
        for f in std::iter::once(&r.search).chain(&r.summary) {
            let field_type = right.logical_type_ids.get(&symbol_name(&f.column));
            for b in &f.bounds {
                if let Term::Variable(v) = &b.term {
                    let name = symbol_name(v);
                    if field_type.zip(parent.logical_type_ids.get(&name)).is_some_and(|(c,v)| c != v) {
                        return Err(syn::Error::new_spanned(v, "PH-H-Bounds: incompatible logical order types"));
                    }
                }
            }
        }
        if r.predicates.iter().any(|p| p.residual && r.discharges(p)) {
            return Err(syn::Error::new_spanned(self, "PH-Bounded: a wholly exact source is not a residual"));
        }
        Ok(())
    }
}

/// A restriction may be hidden by projection but no visible tested column
/// may be reintroduced from the other side of a later join.
pub(super) fn restricted(
    right: &Ident, selection: &Ident, theta: &Theta, definitions: &BTreeMap<String, &Operator>, a: &Analysis,
) -> bool {
    let mut name = symbol_name(right);
    let visible: Vec<_> = theta.columns().into_iter().filter(|c| a.rows[&name].bindings.contains_key(c)).collect();
    let selected = symbol_name(selection);
    let includes = |t: &Theta| theta.equalities.iter().all(|c| t.equalities.iter().any(|v| c == v))
        && theta.constraints.iter().all(|c| t.constraints.iter().any(|v| c == v));
    loop {
        if !visible.iter().all(|c| a.rows[&name].bindings.contains_key(c)) { return false; }
        let op = definitions[&name];
        if name == selected {
            return match op {
                Operator::Select(s) | Operator::Point(_,s) => includes(&s.condition),
                Operator::Bounded(b) if b.read.left.is_none() && !b.read.membership => b.read.stream_predicates()
                    .any(|(_,t)| matches!(t.as_ref(),ReadTest::Select(t) if includes(t))),
                _ => false,
            };
        }
        let input = match op {
            Operator::Select(s) | Operator::Point(_,s) => &s.input,
            Operator::Project(p) => &p.input,
            Operator::Probe(_,k) | Operator::Merge(_,k) | Operator::Semi(_,k) => &k.left,
            Operator::Bounded(b) => b.read.left.as_ref().unwrap_or(&b.read.right),
            _ => return false,
        };
        name = symbol_name(input);
    }
}
