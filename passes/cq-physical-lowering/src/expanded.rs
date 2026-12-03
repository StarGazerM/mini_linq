//! Expansion of the checked IX graph for the Physical language, which does
//! not yet have correlated ordered reads. Keep read identities, not inferred
//! Select patterns: a plain comparison never authorizes a range modifier.
use cq_lang_ix::{self as ix, ra, symbol_name};
use ra::Operator as Op;
use ix::syntax::{SupplyKind, rust};
use std::{borrow::Cow, collections::{BTreeMap, BTreeSet}};
use syn::Ident;

type Names = BTreeSet<String>;

pub(super) struct Read {
    pub input: String,
    pub columns: Vec<String>,
    pub supply: SupplyKind,
}

pub(super) struct Expansion<'a> {
    pub ra: Cow<'a, ra::Program>,
    pub info: ra::Analysis,
    pub reads: BTreeMap<String, Read>,
}

/// Witness columns can travel to an existing projection without changing any
/// set observation. Walk backwards to find exactly where widening could expose
/// a witness: grouped valuation, implicit join key, Rust scope, new binding,
/// block schema, or output. Keep right operands exact, so two simultaneously
/// hidden witnesses cannot silently form a new join key.
fn projections(plan: &ra::Plan, info: &ra::Analysis) -> Names {
    let mut witnesses = Names::new();
    for d in &plan.definitions {
        if let Op::Bounded(r) = &d.operator {
            if r.membership {
                witnesses.extend(info[&symbol_name(&r.right)].heading.difference(&info[&symbol_name(&d.result)].heading).cloned());
            }
        }
    }
    let mut project = Names::new();
    if witnesses.is_empty() { return project; }
    let mut observed = BTreeMap::from([(symbol_name(&plan.output.input), witnesses.clone())]);
    for d in plan.definitions.iter().rev() {
        let id = symbol_name(&d.result);
        let mut used = observed.remove(&id).unwrap_or_default();
        let mut need = |r: &Ident, cols: &Names| {
            observed.entry(symbol_name(r)).or_default().extend(cols.intersection(&witnesses).cloned());
        };
        let closed = |used: &mut Names, theta: &ra::Theta| {
            for expr in theta.constraints.iter().flat_map(|c| c.parameters()) {
                used.extend(rust::free_variables(expr).dependencies(&witnesses));
            }
        };
        match &d.operator {
            Op::Bounded(r) => {
                let right = &info[&symbol_name(&r.right)].heading;
                if r.membership && right.difference(&info[&id].heading).any(|c| used.contains(c)) {
                    project.insert(id);
                    used.clear(); // this read emits the exact result heading
                }
                for p in &r.predicates {
                    match &p.test {
                        ra::ReadTest::Select(t) => closed(&mut used,t),
                        ra::ReadTest::Guard(g) if g.environment.is_none() => used.extend(rust::free_variables(&g.condition).dependencies(&witnesses)),
                        _ => (),
                    }
                }
                if let Some(left) = &r.left {
                    used.extend(right.intersection(&witnesses).cloned());
                    need(left, &used);
                }
                need(&r.right, &witnesses);
            }
            Op::NaturalJoin(_) | Op::Semijoin(_) => {
                let (left,right) = match &d.operator {
                    Op::NaturalJoin(j) => (&j.left,&j.right), Op::Semijoin(j) => (&j.left,&j.right), _ => unreachable!(),
                };
                used.extend(info[&symbol_name(right)].heading.intersection(&witnesses).cloned());
                need(left, &used); need(right, &witnesses);
            }
            Op::Anti(a) => { need(&a.left,&used); need(&a.right,&witnesses); }
            Op::Group(g) => need(&g.input,&witnesses),
            Op::Union(u) => {
                for r in &u.operands { need(r,&witnesses); }
                if let Some(o) = &u.origin {
                    if let Some(c) = &o.over { need(&c.prefix,&witnesses); }
                    if let Some(d) = &o.domain { need(&d.input,&witnesses); }
                }
            }
            Op::Guard(g) => {
                if g.environment.is_none() { used.extend(rust::free_variables(&g.condition).dependencies(&witnesses)); }
                need(&g.input,&used);
            }
            Op::Bind(b) => {
                if b.environment.is_none() { used.extend(rust::free_variables(&b.expression).dependencies(&witnesses)); }
                used.extend(rust::bindings(&b.pattern).iter().map(symbol_name));
                need(&b.input,&used);
            }
            Op::Select(s) => { closed(&mut used,&s.condition); need(&s.input,&used); }
            Op::Unit(_) | Op::Rename(_) | Op::Project(_) => (),
        }
    }
    project
}

/// Replace aliases only in relation-result slots, never in logical columns,
/// Rust expressions, declarations, or historical witness names.
fn inputs(op: &mut Op, mut visit: impl FnMut(&mut Ident)) {
    match op {
        Op::Bounded(r) => { if let Some(l) = &mut r.left { visit(l); } visit(&mut r.right); }
        Op::NaturalJoin(j) => { visit(&mut j.left); visit(&mut j.right); }
        Op::Semijoin(j) => { visit(&mut j.left); visit(&mut j.right); }
        Op::Anti(j) => { visit(&mut j.left); visit(&mut j.right); }
        Op::Union(u) => {
            for r in &mut u.operands { visit(r); }
            if let Some(o) = &mut u.origin {
                if let Some(c) = &mut o.over { visit(&mut c.prefix); }
                if let Some(d) = &mut o.domain { visit(&mut d.input); }
            }
        }
        Op::Group(g) => visit(&mut g.input), Op::Project(p) => visit(&mut p.input),
        Op::Select(s) => visit(&mut s.input), Op::Guard(g) => visit(&mut g.input), Op::Bind(b) => visit(&mut b.input),
        Op::Unit(_) | Op::Rename(_) => (),
    }
}

impl<'a> Expansion<'a> {
    pub fn new(source: &'a ix::Program) -> syn::Result<Self> {
        let info = ra::contract::check(&source.ra)?;
        let ix_reads = ix::read_requirements(source, &info)?;
        let mut reads = BTreeMap::new();
        let mut ordered = BTreeMap::new();
        for (reader, index) in ix_reads {
            let req = &index.requirement;
            let input = symbol_name(&req.relation);
            let heading = &info[&input].heading;
            let columns = req.columns.iter().map(|c| heading.iter().nth(c.index as usize).unwrap().clone()).collect();
            let supply = match req.supply.kind() {
                ix::SupplyKind::Const => SupplyKind::Const,
                ix::SupplyKind::Stream => SupplyKind::Stream,
                ix::SupplyKind::Ordered { column, .. } => {
                    ordered.insert(reader.clone(), heading.iter().nth(column).unwrap().clone());
                    SupplyKind::Stream // correlated range becomes a probe + tests
                }
            };
            reads.insert(reader,Read {input,columns,supply});
        }
        if ordered.is_empty() {
            return Ok(Self {ra: Cow::Borrowed(&source.ra), info, reads});
        }
        let mut ra = source.ra.clone();
        let project = projections(&ra.plan,&info);
        let mut aliases = BTreeMap::<String,Ident>::new();
        let mut reserved: Names = ra.plan.definitions.iter().map(|d|symbol_name(&d.result)).collect();
        let mut counter = 0;
        let logical = std::mem::take(&mut ra.plan.definitions);
        let mut defs = Vec::with_capacity(logical.len());
        for mut d in logical {
            let name = symbol_name(&d.result);
            inputs(&mut d.operator,|id| { if let Some(new) = aliases.get(&symbol_name(id)) { *id = new.clone(); } });
            if let Some(r) = reads.get_mut(&name) {
                if let Some(input) = aliases.get(&r.input) { r.input = symbol_name(input); }
            }
            let Op::Bounded(r) = d.operator else { defs.push(d); continue };
            // Historical ids are hints for a serialization, not a freshness
            // restriction on authored RA. Other logical definitions keep theirs.
            reserved.remove(&name);
            let mut emit = |preferred: &Ident, op| {
                let mut result = preferred.clone();
                while !reserved.insert(symbol_name(&result)) {
                    result = Ident::new(&format!("__ph_bounded_{counter}"), preferred.span()); counter += 1;
                }
                defs.push(ra::Definition{result:result.clone(),operator:op,eq_token:Default::default(),semi_token:Default::default()});
                result
            };
            let read = reads.remove(&name).expect("bounded read has ordered demand");
            let mut cursor = r.right.clone();
            if let Some(left) = &r.left {
                cursor = emit(r.input_result.as_ref().unwrap(),Op::NaturalJoin(Box::new(ra::NaturalJoin {
                    natural_join_token:Default::default(),left:left.clone(),with_token:Default::default(),right:cursor,
                })));
                reads.insert(symbol_name(&cursor),read);
            }
            for (historical, test) in r.stream_predicates() {
                // PH-Range can print a flat comma-list of comparisons/BETWEEN,
                // not a nested boolean expression. An IX ordered read already
                // exists: this test limits its realization, never creates one.
                use ix::syntax::constraint::Constraint;
                let closed_search = matches!(&*test, ra::ReadTest::Select(t)
                    if t.constraints.iter().all(|c| matches!(c, Constraint::Compare { .. } | Constraint::Between { .. })))
                    && r.predicates.iter().filter(|p| p.result.as_ref() == Some(historical)).all(|p| {
                        !p.residual && r.search.bounds.iter()
                            .filter(|b| b.source == p.source)
                            .all(|b| b.term.constant())
                    });
                let next = emit(historical,test.operator(cursor.clone()).expect("stream predicate"));
                if closed_search {
                    reads.insert(symbol_name(&next),Read { input:symbol_name(&cursor), columns:vec![ordered[&name].clone()],supply:SupplyKind::Range });
                }
                cursor = next;
            }
            if project.contains(&name) {
                cursor = emit(&d.result,Op::Project(Box::new(ra::Project {
                    project_token:Default::default(),input:cursor,keep_token:Default::default(),attributes_brace:Default::default(),
                    attributes:info[&name].bindings.values().cloned().collect(),
                })));
            }
            if cursor != d.result { aliases.insert(name,cursor); }
        }
        ra.plan.definitions = defs;
        if let Some(output) = aliases.get(&symbol_name(&ra.plan.output.input)) { ra.plan.output.input = output.clone(); }
        let info = ra::contract::check(&ra)?;
        Ok(Self {ra: Cow::Owned(ra), info, reads})
    }
}
