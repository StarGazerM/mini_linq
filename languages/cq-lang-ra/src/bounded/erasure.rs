use crate::{Definition, NaturalJoin, Operator, Program, Project, symbol_name};
use std::{borrow::Cow, collections::BTreeSet};
use syn::Ident;

/// Expand bounded reads to their set-algebra meaning. Every stream source
/// is evaluated exactly once, including lossy rechecks, before membership
/// projects away the witness. No copy or new names for unbounded programs.
/// Expansion result names are private, not historical physical plan names.
pub fn erase_bounded(program: &Program) -> syn::Result<Cow<'_, Program>> {
    if !program.plan.definitions.iter().any(|d| matches!(d.operator, Operator::Bounded(_))) {
        return Ok(Cow::Borrowed(program));
    }
    let facts = crate::contract::check(program)?;
    let names: BTreeSet<_> = program.plan.definitions.iter().map(|d| symbol_name(&d.result)).collect();
    let mut n = 0;
    let mut fresh = || loop {
        let name = format!("__bounded_{}", n);
        n += 1;
        if !names.contains(&name) { break Ident::new(&name, proc_macro2::Span::call_site()); }
    };
    let mut defs = Vec::with_capacity(program.plan.definitions.len());
    for definition in &program.plan.definitions {
        let Operator::Bounded(read) = &definition.operator else { defs.push(definition.clone()); continue; };
        let start = defs.len();
        let mut emit = |op| {
            let result = fresh();
            defs.push(Definition {result:result.clone(), eq_token: Default::default(), operator:op, semi_token: Default::default()});
            result
        };
        let mut cursor = if let Some(left) = read.left.as_ref() {
            emit(Operator::NaturalJoin(Box::new(NaturalJoin {natural_join_token:Default::default(), left:left.clone(), with_token:Default::default(),right:read.right.clone()})))
        } else { read.right.clone() };
        for (_, test) in read.stream_predicates() {
            cursor = emit(match test.into_owned() {
                crate::ReadTest::Restrict(..) => unreachable!("preselection is not a stream test"),
                crate::ReadTest::Select(condition) => Operator::Select(Box::new(crate::Select {
                    select_token: Default::default(), input:cursor, if_token: Default::default(),
                    condition_paren: Default::default(), condition,
                })),
                crate::ReadTest::Guard(g) => Operator::Guard(Box::new(crate::Guard {
                    guard_token: Default::default(), input:cursor, if_token: Default::default(),
                    capture: g.capture, condition_paren: Default::default(),
                    condition: g.condition, environment: g.environment,
                })),
            });
        }
        // A restriction-only first read still needs a named alias. A full
        // heading projection is exactly that alias under RA's set semantics.
        if read.membership || defs.len() == start {
            let columns = facts[&symbol_name(&definition.result)].bindings.values().cloned().collect();
            defs.push(Definition { result:definition.result.clone(), eq_token:definition.eq_token, semi_token:definition.semi_token,
                operator:Operator::Project(Box::new(Project {project_token:Default::default(),input:cursor,keep_token:Default::default(),
                    attributes_brace:Default::default(), attributes:columns})) });
        } else {
            defs.last_mut().unwrap().result = definition.result.clone();
        }
    }
    Ok(Cow::Owned(Program {relational_token:program.relational_token, relational_brace:program.relational_brace,
        plan:crate::Plan {declarations:program.plan.declarations.clone(), captures:program.plan.captures.clone(),
            definitions:defs, output:program.plan.output.clone()}}))
}
