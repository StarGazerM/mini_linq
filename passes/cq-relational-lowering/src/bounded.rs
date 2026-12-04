//! RL-Bounded: a selected VO read and its placed tests are one RA operation.
//! Names on stream tests identify their ordinary Select/Guard results on
//! erasure. Occurrence restrictions instead name the already selected right
//! relation, which other reads and reductions may share.
use super::*;
use valuation::{Analysis, Step, Subatom, access::{self, Access}};

fn column(facts: &Analysis, atom: &Subatom, ordinal: usize) -> Ident {
    // The checked ordinal is in the declaration, not the literal-free subatom.
    cq::rust::variable(&facts.atoms[&atom.clause()].args[ordinal]).unwrap().clone()
}
fn field(facts: &Analysis, atom: &Subatom, f: &access::Field) -> ra::BoundField {
    field_at(facts,atom.clause(),f)
}
pub(super) fn field_at(facts: &Analysis, clause: usize, f: &access::Field) -> ra::BoundField {
    let v = cq::rust::variable(&facts.atoms[&clause].args[f.column]).expect("VO-Access: variable field");
    ra::BoundField {
        column: v.clone(),
        family: f.family,
        bounds: f.bounds.iter().map(|b| ra::ReadBound {
            source: b.source, op: b.op, term: b.term.clone(), exact: b.exact,
        }).collect(),
    }
}
pub(super) fn theta(c: &cq::Constraint) -> ra::Theta {
    let mut t = ra::Theta::default(); t.push_constraint(c.clone()); t
}
/// Include intervening parent-only tests in their original order, too: they
/// commute semantically, but erasure preserves the authored predicate chain.
fn end(steps: &[Step], facts: &Analysis, k: usize) -> usize {
    access::placed(steps, facts, k).map(|(j,_,_)| j).filter(|&j| j > k).last().unwrap_or(k) + 1
}

impl State<'_> {
    pub(super) fn restricted_group(&mut self, clause: usize, right: Ident, members: &[usize]) -> Ident {
        let k = self.restrictions[members[0]].step;
        let Step::Restrict(r,_) = &self.steps[k] else { unreachable!() };
        let Some(a) = &r.ordered else {
            return self.select_constraints(right, members.iter().map(|&i| self.restrictions[i].predicate.clone()).collect());
        };
        let result = self.next_name();
        let predicates = members.iter().map(|&i| {
            let r = &self.restrictions[i];
            let source = self.analysis.predicate_source.get(&r.step).unwrap_or_else(|| &self.analysis.implied_source[&r.step]);
            ra::ReadPredicate { source: *source, result: Some(result.clone()), residual: false,
                test: ra::ReadTest::Select(theta(&r.predicate)) }
        }).collect();
        let join = ra::BoundedJoin { left:None, right, input_result:None, key:Vec::new(),
            search:field_at(self.analysis,clause,&a.search), summary:None, membership:false, predicates };
        self.definitions.push(ra::Definition { result:result.clone(), eq_token:Default::default(),
            operator:ra::Operator::Bounded(Box::new(join)), semi_token:Default::default() });
        self.table.insert(symbol_name(&result), self.scope.iter().copied().chain([k]).collect());
        result
    }
    /// Formal rule RL-Bounded: Copy the checked access and project membership only after its complete predicate chain.
    pub(super) fn bounded_read(&mut self, atom: &Subatom, k: usize, a: &Access) -> usize {
        let left = self.prefix.take();
        let mut right = self.relation(atom.clause());
        if atom.variables().count() != atom.columns.len() {
            right = self.project(right, atom.variables().map(|(_,v)| v.clone()).collect());
        }
        // Reserve exactly the erased result names without constructing and
        // discarding a NaturalJoin or a string of Select/Guard operators.
        let input_result = left.as_ref().map(|_| self.next_name());
        let mut stop = k + 1;
        let mut predicates = Vec::new();
        for (idx,source,_) in access::placed(self.steps,self.analysis,k) {
            if idx > k { stop = idx + 1; continue; }
            let r = self.restrictions.iter().find(|r| r.step == idx).expect("placed restriction");
            predicates.push(ra::ReadPredicate { source, residual: a.residual.contains(&source), result: None,
                test: ra::ReadTest::Restrict(r.result.as_ref().expect("selected occurrence").clone(), theta(&r.predicate)) });
        }
        let steps = self.steps;
        for j in k+1..stop {
            let source = self.analysis.predicate_source[&j];
            let test = match &steps[j] {
                Step::Constraint(c,_) => ra::ReadTest::Select(theta(c)),
                Step::Equality(e,_) => ra::ReadTest::Select(theta(&cq::Constraint::from_equality(e))),
                Step::Guard(g,_) => ra::ReadTest::Guard(Box::new(ra::GuardTest {
                    capture: g.capture, condition: g.condition.clone(), environment: self.environment(Some(g),None,None),
                })),
                _ => unreachable!("VO-Access: contiguous predicate chain"),
            };
            if matches!(&test, ra::ReadTest::Select(t) if t.constraints.is_empty() && t.equalities.len()==1 &&
                matches!(&t.equalities[0].right,ra::EqualityValue::Variable(v) if v == &t.equalities[0].left)) { continue; }
            let residual = a.residual.contains(&source) || !a.search.bounds.iter().any(|b| b.source == source);
            predicates.push(ra::ReadPredicate { source, residual, result: Some(self.next_name()), test });
        }
        let result = predicates.last().and_then(|p| p.result.clone()).or_else(|| input_result.clone()).unwrap_or_else(|| {
            // A root bounded only by an occurrence restriction has no ordinary
            // result of its own. Give it a separate namespace so rN names on
            // every subsequent erased definition remain unchanged.
            let mut n = self.definitions.len();
            loop { let name = format!("__cq_read{n}"); n += 1; if self.reserved.insert(name.clone()) { break format_ident!("{name}"); } }
        });
        let join = ra::BoundedJoin {
            left, right, input_result, key: a.key.iter().map(|&i| column(self.analysis,atom,i)).collect(),
            search: field(self.analysis,atom,&a.search), summary: a.summary.as_ref().map(|f| field(self.analysis,atom,f)),
            predicates, membership: a.membership,
        };
        self.definitions.push(ra::Definition { result: result.clone(), operator: ra::Operator::Bounded(Box::new(join)),
            eq_token: Default::default(), semi_token: Default::default() });
        self.table.insert(symbol_name(&result), self.step.clone());
        self.prefix = Some(result);
        stop
    }
}

/// Check decision correspondence (not just relational equivalence: for
/// example, removing the optional summary does not change the erasure).
/// WF-RA separately validates selected lineage, predicate dependencies and
/// the exact/lossy implication obligations for every recorded RA witness.
pub(super) fn check(steps: &[Step], facts: &Analysis, k: usize, j: &ra::BoundedJoin, result: &str) -> bool {
    if let Step::Restrict(r,_) = &steps[k] {
        let Some(a) = &r.ordered else { return false };
        if j.left.is_some() || j.membership || j.summary.is_some() || !j.key.is_empty()
            || field_at(facts,r.clause(),&a.search) != j.search { return false; }
        let mut ps = j.predicates.iter();
        for (i,step) in steps.iter().enumerate() {
            let Step::Restrict(s,_) = step else { break };
            if s.clause != r.clause || s.predicate.equality().is_some() ||
                !s.predicate.variables().all(|v| *v == j.search.column) { continue; }
            let source = facts.predicate_source.get(&i).or_else(|| facts.implied_source.get(&i));
            if !ps.next().is_some_and(|p| Some(&p.source) == source && !p.residual
                && p.result.as_ref().is_some_and(|id| symbol_name(id) == result) &&
                matches!(&p.test,ra::ReadTest::Select(t) if *t == theta(&s.predicate))) { return false; }
        }
        return ps.next().is_none();
    }
    let Step::Atom(atom,_) = &steps[k] else { return false };
    let Some(a) = atom.access.as_deref().filter(|a| !a.refused) else { return false };
    if a.membership != j.membership || !a.key.iter().map(|&i| column(facts,atom,i)).eq(j.key.iter().cloned()) ||
        field(facts,atom,&a.search) != j.search || a.summary.as_ref().map(|s| field(facts,atom,s)) != j.summary { return false; }
    let placed = access::placed(steps,facts,k);
    let mut predicates = j.predicates.iter();
    for (idx,source,c) in placed.take_while(|(idx,_,_)| *idx < k) {
        let Some(p) = predicates.next() else { return false };
        if p.source != source || p.residual != a.residual.contains(&source) || p.result.is_some() ||
            !matches!(&p.test, ra::ReadTest::Restrict(_,t) if Some(t) == c.map(theta).as_ref()) { return false; }
        debug_assert!(matches!(steps[idx],Step::Restrict(..)));
    }
    for idx in k+1..end(steps,facts,k) {
        let step = &steps[idx];
        let equality = match step { Step::Equality(e,_) => Some(e.clone()), Step::Constraint(c,_) => c.equality(), _ => None };
        if equality.is_some_and(|e| matches!(e.right,ra::EqualityValue::Variable(v) if v == e.left)) { continue; }
        let Some(p) = predicates.next() else { return false };
        let source = facts.predicate_source[&idx];
        let residual = a.residual.contains(&source) || !a.search.bounds.iter().any(|b| b.source == source);
        if p.source != source || p.residual != residual || p.result.is_none() { return false; }
        match (&p.test, step) {
            (ra::ReadTest::Guard(g), Step::Guard(v,_)) if g.condition == v.condition && g.capture == v.capture => (),
            (ra::ReadTest::Select(t), Step::Constraint(c,_)) if *t == theta(c) => (),
            (ra::ReadTest::Select(t), Step::Equality(e,_)) if *t == theta(&cq::Constraint::from_equality(e)) => (),
            _ => return false,
        }
    }
    predicates.next().is_none()
}
