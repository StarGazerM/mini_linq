//! Executable form of Physical bounded reads at the Structures boundary.
//!
//! Formal rule STR-Executable: a checked Physical bounded read executes as
//! the read family that the existing structures and printers already realize.
//! Correlated reads become `probe first [K] left, right`, followed by each
//! recorded stream test in its historical order and name. A membership read
//! ends with a projection on its parent heading and is recorded as one
//! PH-Witness read: its probe and tests are local to one witness and are never
//! executed as separate terms. A stream test that is a flat comparison whose
//! source clauses are all discharged by constant exact bounds stays a closed
//! unary window (`Bounded` with `closed_window()`), the old range read. The
//! source Physical plan remains the meaning; this graph never chooses access.
use crate::physical::{self, Bounded, Definition, Mode, Operator, symbol_name};
use cq_syntax::{
    algebra::{Guard, Project, Select, Unit},
    bounded::{BoundedJoin, ReadTest},
    constraint::Constraint,
};
use std::{borrow::Cow, collections::{BTreeMap, BTreeSet}};
use syn::Ident;

/// One PH-Witness read: the parent is accepted once iff one row of `right`
/// with the probe key passes every named test on that same row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WitnessRead {
    /// The virtual keyed probe of `right` by `left` on `key`.
    pub probe: String,
    /// The virtual stream tests after the probe, in evaluation order.
    pub predicates: Vec<String>,
    pub left: Ident,
    pub right: Ident,
    /// Probe columns: the parent's bindings of the IX key, in ordinal order.
    pub key: Vec<Ident>,
    /// Virtual Select groups among `predicates` whose source predicates are
    /// all discharged by exact bounds; a route that proves its search covers
    /// a whole group may omit it. Fallbacks still test every predicate.
    pub discharged: BTreeSet<String>,
}

/// The executable graph, owned only when the source has bounded reads to
/// expand, and its witness reads keyed by their final projection.
#[derive(Clone, Debug, Default)]
pub struct Executable {
    pub program: Option<physical::Program>,
    pub bounded_witnesses: BTreeMap<String, WitnessRead>,
}

impl Executable {
    pub fn program<'a>(&'a self, source: &'a physical::Program) -> &'a physical::Program {
        self.program.as_ref().unwrap_or(source)
    }
}

/// The selection a printer realizes: an ordinary Select/Point, or the closed
/// window condition of an executable unary bounded read on its input.
pub fn selection(operator: &Operator) -> Option<Cow<'_, Select>> {
    match operator {
        Operator::Select(s) | Operator::Point(_, s) => Some(Cow::Borrowed(s)),
        Operator::Bounded(b) => window(b).map(|condition| Cow::Owned(Select {
            select_token: Default::default(),
            input: b.read.right.clone(),
            if_token: Default::default(),
            condition_paren: Default::default(),
            condition: condition.into_owned(),
        })),
        _ => None,
    }
}

/// The condition of an executable closed window: one discharged Select group.
fn window(b: &Bounded) -> Option<Cow<'_, cq_syntax::algebra::Theta>> {
    if !b.closed_window() { return None; }
    let mut groups = b.read.stream_predicates();
    let (_, test) = groups.next()?;
    if groups.next().is_some() { return None; }
    match test {
        Cow::Borrowed(ReadTest::Select(t)) => Some(Cow::Borrowed(t)),
        Cow::Owned(ReadTest::Select(t)) => Some(Cow::Owned(t)),
        _ => None,
    }
}

/// Expand every bounded read that is not already an executable window.
pub fn expand(source: &physical::Program) -> syn::Result<Executable> {
    let pending = |d: &Definition| match &d.operator {
        Operator::Bounded(b) => window(b).is_none()
            || b.read.stream_predicates().next().is_some_and(|(id, _)| *id != d.name),
        _ => false,
    };
    if !source.program.definitions.iter().any(pending) {
        return Ok(Executable::default());
    }
    let analysis = physical::contract::check(source)?;
    let mut target = source.clone();
    let mut witnesses = BTreeMap::new();
    let mut aliases = BTreeMap::<String, Ident>::new();
    let mut reserved: BTreeSet<String> =
        source.program.definitions.iter().map(|d| symbol_name(&d.name)).collect();
    let mut counter = 0;
    let definitions = std::mem::take(&mut target.program.definitions);
    let mut defs: Vec<Definition> = Vec::with_capacity(definitions.len());
    for mut d in definitions {
        // Source rows describe source names; read them before aliasing.
        let source_left = match &d.operator {
            Operator::Bounded(b) => b.read.left.as_ref().map(symbol_name),
            _ => None,
        };
        inputs(&mut d.operator, |id| {
            if let Some(new) = aliases.get(&symbol_name(id)) { *id = new.clone(); }
        });
        let name = symbol_name(&d.name);
        let Operator::Bounded(b) = &d.operator else { defs.push(d); continue };
        let (b, mode, canon) = (b.clone(), d.mode, d.canon);
        let r = &b.read;
        let start = defs.len();
        // The source result keeps its identity on its final definition;
        // plumbing never takes it, even when a historical test is so named.
        let mut emit = |defs: &mut Vec<Definition>, preferred: &Ident, operator, last: bool| {
            let mut result = if last { d.name.clone() } else { preferred.clone() };
            while !last && !reserved.insert(symbol_name(&result)) {
                result = Ident::new(&format!("__ph_bounded_{counter}"), preferred.span());
                counter += 1;
            }
            defs.push(definition(result.clone(), Mode::Pipe(Default::default()), operator));
            result
        };
        let streams = r.stream_predicates().count();
        let mut cursor = r.right.clone();
        let mut probe = None;
        let fresh = Ident::new("__ph_bounded_0", d.name.span());
        let parent = match &r.left {
            Some(left) => Some(left.clone()),
            None if r.membership => {
                Some(emit(&mut defs, &fresh, Operator::Unit(Unit { unit_token: Default::default() }), false))
            }
            None => None,
        };
        let mut key = Vec::new();
        if let Some(left) = &parent {
            let mut names: Vec<_> = r.key.iter().map(symbol_name).collect();
            names.sort();
            // PH-H-Bounds: the checked key is a subset of the parent heading.
            key = names.iter().map(|n| analysis.rows[source_left.as_ref().expect("keyed parent")].bindings[n].clone()).collect();
            let preferred = r.input_result.clone().unwrap_or_else(|| fresh.clone());
            let last = !r.membership && streams == 0;
            cursor = emit(&mut defs, &preferred, Operator::Probe(Default::default(), physical::Keyed {
                choice: Some(physical::Choice::First(Default::default())),
                bracket: Default::default(),
                columns: key.iter().cloned().collect(),
                left: left.clone(),
                comma: Default::default(),
                right: r.right.clone(),
            }), last);
            probe = Some(symbol_name(&cursor));
            if r.left.is_none() {
                keyed_right(&mut defs, &analysis, &r.right);
            }
        }
        let mut predicates = Vec::new();
        let mut discharged = BTreeSet::new();
        for (position, (historical, test)) in r.stream_predicates().enumerate() {
            let window = (!r.membership).then(|| closed_window(&b, historical, &test, cursor.clone())).flatten();
            let operator = match window {
                // Its group is named by its own result once that is chosen,
                // so expanding an executable graph again changes nothing.
                Some(_) => Operator::Unit(Unit { unit_token: Default::default() }),
                None => stream_operator(&test, cursor.clone()),
            };
            cursor = emit(&mut defs, historical, operator, !r.membership && position + 1 == streams);
            if let Some(mut window) = window {
                for p in &mut window.read.predicates { p.result = Some(cursor.clone()); }
                defs.last_mut().expect("emitted").operator = Operator::Bounded(Box::new(window));
            }
            if matches!(*test, ReadTest::Select(_))
                && r.predicates.iter().filter(|p| p.result.as_ref() == Some(historical)).all(|p| !p.residual)
            {
                discharged.insert(symbol_name(&cursor));
            }
            predicates.push(symbol_name(&cursor));
        }
        // A membership read, or a stored or canonical read whose tests were
        // all enforced on its right input, keeps its heading by projection.
        let identity = defs.len() == start && (!matches!(mode, Mode::Pipe(_)) || canon.is_some());
        if r.membership || identity {
            let attributes = analysis.rows[&name].bindings.values().cloned().collect();
            cursor = emit(&mut defs, &d.name, Operator::Project(Box::new(Project {
                project_token: Default::default(),
                input: cursor,
                keep_token: Default::default(),
                attributes_brace: Default::default(),
                attributes,
            })), true);
        }
        if r.membership {
            witnesses.insert(symbol_name(&cursor), WitnessRead {
                probe: probe.expect("membership reads have a parent"),
                predicates,
                left: parent.expect("membership reads have a parent"),
                right: r.right.clone(),
                key,
                discharged,
            });
        }
        if let Some(last) = defs[start..].last_mut() {
            last.mode = mode;
            last.canon = canon;
        }
        // Only a plain pipe read wholly enforced on its right input is elided.
        if symbol_name(&cursor) != name { aliases.insert(name, cursor); }
    }
    target.program.definitions = defs;
    if let Some(output) = aliases.get(&symbol_name(&target.program.returned)) {
        target.program.returned = output.clone();
    }
    canonical_boundaries(&mut target, &analysis.headings);
    Ok(Executable { program: (target != *source).then_some(target), bounded_witnesses: witnesses })
}

fn definition(name: Ident, mode: Mode, operator: Operator) -> Definition {
    Definition { name, eq_token: Default::default(), mode, canon: None, operator, semi_token: Default::default() }
}

/// PH-Canon on the executable graph. A membership read yields each parent
/// once, but its executable projection drops the right key, so Physical can
/// no longer prove a downstream boundary unique. Place a canonical boundary
/// exactly where Physical lowering places one for that graph (as M4 did),
/// only where no key is inherited; existing boundaries are kept.
fn canonical_boundaries(target: &mut physical::Program, source: &BTreeMap<String, Vec<String>>) {
    let mut headings: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for d in &target.program.definitions {
        let name = symbol_name(&d.name);
        let heading = source.get(&name).cloned().unwrap_or_else(|| {
            let of = |id: &Ident| headings.get(&symbol_name(id)).cloned().unwrap_or_default();
            match &d.operator {
                Operator::Probe(_, k) => {
                    let mut columns: Vec<String> = of(&k.left).into_iter().chain(of(&k.right)).collect();
                    columns.sort();
                    columns.dedup();
                    columns
                }
                Operator::Project(p) => {
                    let mut columns: Vec<_> = p.attributes.iter().map(symbol_name).collect();
                    columns.sort();
                    columns
                }
                operator => operator.input().map(of).unwrap_or_default(),
            }
        });
        headings.insert(name, heading);
    }
    let program = &target.program;
    let consumer = program.consumer_canonical.is_some();
    let returned = symbol_name(&program.returned);
    let group_inputs: BTreeSet<_> = program.definitions.iter().filter_map(|d| match &d.operator {
        Operator::Group(g) => Some(symbol_name(&g.input)),
        _ => None,
    }).collect();
    let reads = |name: &str| program.definitions.iter()
        .flat_map(|d| d.operator.operands())
        .filter(|operand| symbol_name(operand) == name)
        .count() + usize::from(name == returned);
    let disjoint = physical::disjoint_unions(target, &headings);
    let mut boundaries = BTreeSet::new();
    let unique = physical::uniqueness(target, &headings, &disjoint, |d, inherited| {
        let name = symbol_name(&d.name);
        let needed = inherited.is_none()
            && (group_inputs.contains(&name)
                || name == returned && (!consumer || reads(&name) > 1) && !disjoint.contains(&name)
                || matches!(&d.operator, Operator::Union(u)
                    if !disjoint.contains(&name) && u.origin.as_ref().is_none_or(|o| !o.interface.is_empty())));
        if needed && d.canon.is_none() { boundaries.insert(name); }
        d.canon.is_some() || needed
    });
    let return_canon = !consumer && !unique.contains_key(&returned) && disjoint.contains(&returned);
    for d in &mut target.program.definitions {
        let name = symbol_name(&d.name);
        if boundaries.contains(&name) {
            d.canon = Some(Default::default());
            d.mode = if headings[&name].is_empty() { Mode::Exists(Default::default()) } else { Mode::Let(Default::default()) };
        }
    }
    if return_canon && target.program.return_canon.is_none() {
        target.program.return_canon = Some(Default::default());
        target.program.return_dedup = None;
    }
}

/// A key-read result must be stored; reusable host renames are read in place.
fn keyed_right(defs: &mut [Definition], analysis: &physical::Analysis, right: &Ident) {
    let name = symbol_name(right);
    if analysis.hosts.contains_key(&name) && !analysis.canon.contains(&name) { return; }
    if let Some(d) = defs.iter_mut().find(|d| d.name == *right)
        && matches!(d.mode, Mode::Pipe(_))
    {
        d.mode = Mode::Let(Default::default());
    }
}

fn stream_operator(test: &ReadTest, input: Ident) -> Operator {
    match test {
        ReadTest::Select(condition) => Operator::Select(Box::new(Select {
            select_token: Default::default(),
            input,
            if_token: Default::default(),
            condition_paren: Default::default(),
            condition: condition.clone(),
        })),
        ReadTest::Guard(g) => Operator::Guard(Box::new(Guard {
            guard_token: Default::default(),
            input,
            if_token: Default::default(),
            capture: g.capture,
            condition_paren: Default::default(),
            condition: g.condition.clone(),
            environment: g.environment.clone(),
        })),
        ReadTest::Restrict(..) => unreachable!("occurrence restrictions are not stream tests"),
    }
}

/// The old closed range read: a flat comparison group whose source clauses
/// are all discharged by constant exact bounds becomes a unary window over
/// the stream cursor, carrying exactly that group and its bounds.
fn closed_window(b: &Bounded, historical: &Ident, test: &ReadTest, cursor: Ident) -> Option<Bounded> {
    let r = &b.read;
    let ReadTest::Select(theta) = test else { return None };
    if !theta.constraints.iter().all(|c| matches!(c, Constraint::Compare { .. } | Constraint::Between { .. })) {
        return None;
    }
    let group: Vec<_> = r.predicates.iter().filter(|p| p.result.as_ref() == Some(historical)).cloned().collect();
    let sources: BTreeSet<_> = group.iter().map(|p| p.source).collect();
    let bounds: Vec<_> = r.search.bounds.iter().filter(|b| sources.contains(&b.source)).cloned().collect();
    if group.iter().any(|p| p.residual) || bounds.is_empty() || !bounds.iter().all(|b| b.term.constant()) {
        return None;
    }
    let window = Bounded {
        demand: b.demand.clone(),
        read: BoundedJoin {
            left: None,
            right: cursor,
            input_result: None,
            key: Vec::new(),
            search: cq_syntax::bounded::BoundField { bounds, ..r.search.clone() },
            summary: None,
            membership: false,
            predicates: group,
        },
    };
    window.closed_window().then_some(window)
}

/// Replace aliases only in result operand slots.
fn inputs(op: &mut Operator, mut visit: impl FnMut(&mut Ident)) {
    match op {
        Operator::Bounded(b) => {
            if let Some(l) = &mut b.read.left { visit(l); }
            visit(&mut b.read.right);
        }
        Operator::Probe(_, k) | Operator::Merge(_, k) | Operator::Semi(_, k) | Operator::Anti(_, k) => {
            visit(&mut k.left);
            visit(&mut k.right);
        }
        Operator::Union(u) => {
            for r in &mut u.operands { visit(r); }
            if let Some(o) = &mut u.origin {
                if let Some(c) = &mut o.over { visit(&mut c.prefix); }
                if let Some(d) = &mut o.domain { visit(&mut d.input); }
            }
        }
        Operator::Select(s) | Operator::Point(_, s) => visit(&mut s.input),
        Operator::Bind(b) => visit(&mut b.input),
        Operator::Guard(g) => visit(&mut g.input),
        Operator::Project(p) => visit(&mut p.input),
        Operator::Group(g) => visit(&mut g.input),
        Operator::Unit(_) | Operator::Rename(_) => (),
    }
}
