//! Relational erasure and preselection-lineage proof for bounded reads.
mod erasure;
pub use erasure::erase_bounded;

use crate::{BoundedJoin, Operator, ReadTest, Theta, symbol_name};
use std::collections::{BTreeMap, BTreeSet};
use syn::Ident;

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

/// Formal rule RA-Bounded: check the key, field and source witnesses, including the complete pre-witness residual.
pub(super) fn check(read: &BoundedJoin, info: &crate::Analysis, definitions: &BTreeMap<String, &Operator>, logical: &BTreeSet<String>, captures: &cq_syntax::Captures) -> syn::Result<(crate::Heading,Vec<String>)> {
    let empty = BTreeSet::new();
    let left = read.left.as_ref().map(|id| crate::earlier_relation(id,info)).transpose()?;
    let (right_name, right) = crate::earlier_relation(&read.right,info)?;
    let parent = left.as_ref().map_or(&empty, |(_,r)| &r.heading);
    let heading = read.check_fields(parent, &right.heading, logical, captures, |id,t| {
        restriction(&read.right,id,t,definitions,info)
    })?;
    let operands = left.into_iter().map(|(name,_)|name).chain([right_name]).collect();
    Ok((heading,operands))
}

