//! Select a single searched field (two-sided before one-sided, start before
//! end), and optionally a second field for monotone block pruning. This is
//! a VO choice: neither stored column order nor textual conjunct order ranks
//! two eligible fields. RA still erases the annotation at this boundary.
use std::collections::{BTreeMap, BTreeSet};
use cq_lang_cq as cq;
use cq_lang_vo::{self as vo, Analysis, Step, Subatom, access::{self, Access, Bound, Field}};
use cq_syntax::{constraint::{Comparison, Term}, symbol_name};

fn candidates(steps: &[Step]) -> bool {
    steps.iter().any(|s| match s {
        Step::Constraint(c, _) | Step::Restrict(vo::Restrict { predicate: c, .. }, _) => {
            let mut found = false;
            access::comparisons(c, &mut |_,_,_| found = true);
            found
        }
        Step::Block(b, _) => b.branches.iter().any(|arm| candidates(&arm.steps)),
        _ => false,
    })
}
/// A resolved, authored schedule may still violate binding dependencies;
/// like drainage, selection is defined only on established binding facts.
/// The VO checker independently rejects that unchanged invalid schedule.
pub(super) fn finish(cq: &cq::Program, plan: &mut vo::Program) {
    if candidates(&plan.valuation.steps) {
        if let Ok(facts) = vo::order::analyze(cq, plan) {
            let inputs = access::Inputs::new(cq, plan.valuation.ordering.as_ref());
            scope(&mut plan.valuation.steps, &facts, &inputs);
        }
    }
}
pub fn attach(cq: &cq::Program, plan: &mut vo::Program) -> syn::Result<()> {
    if !candidates(&plan.valuation.steps) { return Ok(()); }
    let facts = vo::order::analyze(cq, plan)?;
    let inputs = access::Inputs::new(cq, plan.valuation.ordering.as_ref());
    scope(&mut plan.valuation.steps, &facts, &inputs);
    Ok(())
}
fn scope(steps: &mut [Step], facts: &Analysis, inputs: &access::Inputs<'_>) {
    let mut groups = vo::unary::groups(steps, facts);
    for (k, step) in steps.iter_mut().enumerate() {
        let Step::Restrict(r, _) = step else { break };
        r.ordered = groups.remove(&k).and_then(|search| {
            let decl = inputs.schema[&symbol_name(&r.relation)];
            (inputs.ordered(decl, search.column) && inputs.admitted(decl, &[], search.column))
                .then(|| Box::new(vo::unary::Ordered { ordered_token: Default::default(), search }))
        });
    }
    for k in 0..steps.len() {
        match &steps[k] {
            Step::Atom(atom, _) => {
                let decision = choose(steps, facts, k, atom, inputs);
                let Step::Atom(atom, _) = &mut steps[k] else { unreachable!() };
                atom.access = decision.map(Box::new);
            }
            Step::Block(_, _) => {
                let Step::Block(b, _) = &mut steps[k] else { unreachable!() };
                for (branch, analysis) in b.branches.iter_mut().zip(&facts.branches[&b.source.clause()]) {
                    scope(&mut branch.steps, analysis, inputs);
                }
            }
            _ => {}
        }
    }
}
fn choose(steps: &[Step], facts: &Analysis, k: usize, atom: &Subatom, inputs: &access::Inputs<'_>) -> Option<Access> {
    let parent = &facts.provided_before[k];
    let declaration = inputs.schema[&symbol_name(&atom.relation)];
    let mut by_field: BTreeMap<usize, Vec<Bound>> = BTreeMap::new();
    let mut sources = BTreeMap::new();
    let mut attached = BTreeSet::new();
    let visible = access::columns(facts, atom);
    let key: Vec<_> = visible.iter().filter(|(_,v)| parent.contains(&symbol_name(v))).map(|(i,_)| *i).collect();
    for (j, source, c) in access::placed(steps, facts, k) {
        attached.insert(j);
        let mut count = 0;
        let complete = c.is_some_and(|c| access::comparisons(c, &mut |l, op, r| {
            count += 1;
            for (x, op, e) in [(l,op,r), (r,access::reverse(op),l)] {
                let Term::Variable(v) = x else { continue };
                if parent.contains(&symbol_name(v)) || matches!(e, Term::Variable(probe)
                    if !parent.contains(&symbol_name(probe)) || visible.iter().any(|(_, rhs)| *rhs == probe))
                {
                    continue;
                }
                let Some(&(i,_)) = visible.iter().find(|(_,name)| *name == v) else { continue };
                if !inputs.ordered(declaration, i) { continue; }
                by_field.entry(i).or_default().push(Bound { source, op, term: e.clone(), exact: true });
            }
        }));
        sources.insert(source, complete.then_some(count));
    }
    let rank = |(i,b): &(&usize,&Vec<Bound>)| {
        let start = b.iter().any(|b| matches!(b.op,Comparison::Lt(_) | Comparison::Le(_)));
        let end = b.iter().any(|b| matches!(b.op,Comparison::Gt(_) | Comparison::Ge(_)));
        (!(start && end), !start, **i)
    };
    let admitted = by_field.iter().filter(|(c,_)| inputs.admitted(declaration, &key, **c)).min_by_key(rank);
    let refused = admitted.is_none();
    let (&c, _) = admitted.or_else(|| by_field.iter().min_by_key(rank))?;
    let field = |column, mut bounds: Vec<Bound>, exact| {
        bounds.sort_by_key(|b| b.source);
        for b in &mut bounds { b.exact = exact; }
        Field { column, bounds, family: cq_syntax::OrderFamily::Identity }
    };
    let search = field(c, by_field.remove(&c).unwrap(), true);
    let d = (!refused).then(|| by_field.iter().min_by_key(rank).map(|(&i,_)| i)).flatten();
    let summary = d.map(|d| field(d, by_field.remove(&d).unwrap(), false));
    let residual = sources.into_iter().filter_map(|(s,count)| {
        (refused || count != Some(search.bounds.iter().filter(|b| b.source == s).count())).then_some(s)
    }).collect();
    if refused { attached.clear(); }
    let membership = access::membership(steps, facts, k, &facts.output, &attached);
    Some(Access { key, search, summary, residual, membership, refused })
}
