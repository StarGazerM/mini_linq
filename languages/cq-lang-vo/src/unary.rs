//! Closed restrictions run on an occurrence, before projection. Each whole
//! single-column group can therefore be a separate unary ordered read.
use std::collections::BTreeMap;
use cq_syntax::constraint::Term;
use crate::{access::{self, Bound, Field, Inputs}, Analysis, Step, symbol_name};

pub mod kw { syn::custom_keyword!(ordered); }
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct Ordered {
    pub ordered_token: kw::ordered,
    pub search: Field,
}

/// Candidate witnesses keyed by their group's *first restriction step*;
/// only the immutable source identities in the bounds travel in the IR.
/// Group in the full occurrence heading (not the retained subatom columns).
/// A mixed group, e.g. `x > 0` and `x != 3`, is not an exact unary window.
/// Literal equality restrictions are a separate, already keyed group.
pub fn groups(steps: &[Step], facts: &Analysis) -> BTreeMap<usize, Field> {
    let mut by_column = BTreeMap::new();
    for (k, step) in steps.iter().enumerate() {
        let Step::Restrict(r,_) = step else { break };
        if r.predicate.equality().is_some() { continue; }
        let mut vars = r.predicate.variables();
        let Some(v) = vars.next() else { continue };
        if !vars.all(|other| other == v) { continue; }
        let atom = &facts.atoms[&r.clause()];
        let column = atom.args.iter().position(|a| cq_syntax::rust::variable(a) == Some(v)).expect("WF-Restrict: occurrence column");
        let (first, bounds, eligible) = by_column.entry((r.clause(),column)).or_insert_with(|| (k,Vec::new(),true));
        if !*eligible { continue; }
        let source = facts.predicate_source.get(&k).or_else(|| facts.implied_source.get(&k)).copied().expect("WF-Restrict: source");
        let whole = access::comparisons(&r.predicate, &mut |l,op,r| {
            let (op,term) = match (l,r) {
                (Term::Variable(c), e) if c == v && e.constant() => (op,e),
                (e,Term::Variable(c)) if c == v && e.constant() => (access::reverse(op),e),
                _ => { *eligible = false; return; }
            };
            bounds.push(Bound { source,op,term:term.clone(),exact:true });
        });
        *eligible &= whole;
        debug_assert!(*first <= k);
    }
    by_column.into_iter().filter_map(|((_,column),(first,bounds,eligible))| {
        (eligible && !bounds.is_empty()).then_some((first,Field {column, family:cq_syntax::OrderFamily::Identity, bounds}))
    }).collect()
}

/// Formal rule VO-UnaryAccess: prove each recorded decision covers exactly
/// its ordered, admitted, closed restriction group at the group's first step.
pub(crate) fn check(steps: &[Step], facts: &Analysis, inputs: &Inputs<'_>) -> syn::Result<()> {
    let mut selected = steps.iter().enumerate().map_while(|(i,s)| match s { Step::Restrict(r,_) => Some((i,r)), _ => None })
        .filter_map(|(i,r)| r.ordered.as_ref().map(|a| (i,r,&a.search))).peekable();
    if selected.peek().is_none() { return Ok(()); }
    let groups = groups(steps,facts);
    for (i,r,f) in selected {
        let decl = inputs.schema[&symbol_name(&r.relation)];
        if groups.get(&i) != Some(f) || !inputs.ordered(decl,f.column) || !inputs.admitted(decl,&[],f.column) {
            return crate::error(r,"VO-UnaryAccess: not the exact closed, admitted group of this occurrence");
        }
    }
    Ok(())
}
