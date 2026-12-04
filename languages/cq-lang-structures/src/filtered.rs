//! Column coverage and layouts for explicitly recorded filtered indexes.
use super::*;
use syntax::constraint::{Comparison, Constraint, Term};

/// Columns whose values are read downstream, including relational keys and
/// predicates and the free variables of Rust payloads. Opaque Rust keeps its
/// complete environment. A bind is evaluated even when its outputs are unused.
pub fn required_columns(
    program: &physical::Program,
    facts: &physical::Analysis,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut needed: BTreeMap<_, BTreeSet<String>> = facts
        .headings
        .keys()
        .map(|name| (name.clone(), BTreeSet::new()))
        .collect();
    let uses = |expression: &syn::Expr, result: &str| {
        syntax::rust::free_variables(expression)
            .dependencies(&facts.headings[result].iter().cloned().collect())
    };
    let returned = symbol_name(&program.program.returned);
    for expression in &program.program.head.args {
        needed
            .get_mut(&returned)
            .unwrap()
            .extend(uses(expression, &returned));
    }
    for definition in program.program.definitions.iter().rev() {
        let columns = needed[&symbol_name(&definition.name)].clone();
        let mut require = |input: &Ident, columns: BTreeSet<String>| {
            let name = symbol_name(input);
            needed.get_mut(&name).unwrap().extend(
                columns
                    .into_iter()
                    .filter(|c| facts.headings[&name].contains(c)),
            );
        };
        match &definition.operator {
            Operator::Union(union) => {
                for operand in &union.operands {
                    require(operand, columns.clone());
                }
            }
            Operator::Unit(_) | Operator::Rename(_) => {}
            Operator::Probe(_, keyed) | Operator::Merge(_, keyed) => {
                let mut columns = columns;
                columns.extend(keyed.columns.iter().map(symbol_name));
                require(&keyed.left, columns.clone());
                require(&keyed.right, columns);
            }
            Operator::Semi(_, keyed) | Operator::Anti(_, keyed) => {
                let keys: BTreeSet<_> = keyed.columns.iter().map(symbol_name).collect();
                require(&keyed.left, columns.union(&keys).cloned().collect());
                require(&keyed.right, keys);
            }
            Operator::Select(s) | Operator::Point(_, s) => {
                require(
                    &s.input,
                    columns.union(&s.condition.columns()).cloned().collect(),
                );
            }
            Operator::Bounded(_) => {
                let s = crate::executable::selection(&definition.operator)
                    .expect("STR-Executable: an executable bounded read is a closed window");
                require(&s.input, columns.union(&s.condition.columns()).cloned().collect());
            }
            Operator::Project(p) => require(&p.input, columns),
            Operator::Group(group) => {
                // Multiplicity is over complete valuations, including columns
                // unused by any aggregate argument or output key.
                require(
                    &group.input,
                    facts.headings[&symbol_name(&group.input)]
                        .iter()
                        .cloned()
                        .collect(),
                );
            }
            Operator::Guard(g) => {
                require(
                    &g.input,
                    columns
                        .union(&uses(&g.condition, &symbol_name(&g.input)))
                        .cloned()
                        .collect(),
                );
            }
            Operator::Bind(b) => {
                require(
                    &b.input,
                    columns
                        .union(&uses(&b.expression, &symbol_name(&b.input)))
                        .cloned()
                        .collect(),
                );
            }
        }
    }
    needed
}

/// Singleton equality bindings proved by a selection's conjuncts. Multi-point
/// membership and disjunction do not prove a single value for a column.
pub fn selection_constants(select: &syntax::algebra::Select) -> BTreeMap<String, Term> {
    let mut constants = BTreeMap::new();
    for equality in &select.condition.equalities {
        if let syntax::EqualityValue::Literal(value) = &equality.right {
            constants.insert(
                symbol_name(&equality.left),
                Term::Literal(Box::new(value.clone())),
            );
        }
    }
    for constraint in &select.condition.constraints {
        let binding = match constraint {
            Constraint::Compare {
                left: Term::Variable(column),
                comparison: Comparison::Eq(_),
                right,
            } if right.constant() => Some((column, right.clone())),
            Constraint::Compare {
                left,
                comparison: Comparison::Eq(_),
                right: Term::Variable(column),
            } if left.constant() => Some((column, left.clone())),
            Constraint::In {
                term: Term::Variable(column),
                literals,
            } if literals.len() == 1 => Some((
                column,
                Term::Literal(Box::new(literals.first().unwrap().clone())),
            )),
            _ => None,
        };
        if let Some((column, value)) = binding {
            constants.insert(symbol_name(column), value);
        }
    }
    constants
}

/// Constants whose reconstructed references can outlive the host evaluation
/// scope. Closed Rust values remain in the stored payload: unlike literals,
/// their backing storage may be a temporary created for this query.
pub fn reconstructible_constants(select: &syntax::algebra::Select) -> BTreeMap<String, Term> {
    selection_constants(select)
        .into_iter()
        .filter(|(_, value)| matches!(value, Term::Literal(_)))
        .collect()
}

/// Formal rule STR-Existential: A projected full-key index can replace payload
/// enumeration with membership when every observed column is a key or constant.
pub(super) fn check(physical: &crate::physical::Program, program: &Program, analysis: &Analysis) -> syn::Result<()> {
    // Formal rule STR-E-Filtered: Check shared projections, permitted readers, proven constants and downstream coverage.
    let required = required_columns(physical, &analysis.physical);
    for (name, filtered) in &analysis.filtered {
        let definition = physical
            .program
            .definitions
            .iter()
            .find(|d| symbol_name(&d.name) == *name)
            .unwrap();
        let select = match &definition.operator {
            Operator::Select(_) | Operator::Point(..) | Operator::Bounded(_) => crate::executable::selection(&definition.operator),
            Operator::Union(_) => None,
            Operator::Rename(rename) if rename.constants.is_none() => None,
            _ => {
                return error(
                    &definition.name,
                    "filtered storage requires a rename, selection or union",
                );
            }
        };
        let multiple = matches!(&definition.operator,Operator::Union(union) if union.origin.as_ref().is_none_or(|origin|origin.over.is_none()));
        let built = analysis
            .built
            .get(name)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if analysis.physical.modes[name] != ModeKind::Let
            || (analysis.physical.scanned.contains(name)
                // Only a canon result's rows record (its canonical index) may
                // accompany filtered storage, and only while it is not held.
                || analysis.retained.contains_key(name)
                    && (analysis.rows_held(name) || !analysis.physical.canon.contains(name)))
                && !multiple
            || built.len() != 1 && !multiple
            || built
                .iter()
                .any(|(levels, _)| levels.len() != 1 && !multiple)
        {
            return error(
                &definition.name,
                "filtered storage requires a shared index or non-correlated union indices, without row scans or retained rows",
            );
        }
        for entry in &program.structures.entries {
            if symbol_name(&entry.name) == *name {
                if let Structure::Built { keyed, .. } = &entry.structure {
                    if keyed.filtered.as_ref() != Some(filtered) {
                        return error(
                            entry,
                            "every direct union index must record the same filtered projection",
                        );
                    }
                }
            }
        }
        for (reader, columns, supply) in analysis
            .physical
            .keyed_reads
            .get(name)
            .into_iter()
            .flatten()
        {
            let reader = physical
                .program
                .definitions
                .iter()
                .find(|d| symbol_name(&d.name) == *reader)
                .unwrap();
            if *supply != SupplyKind::Stream
                || !built
                    .iter()
                    .any(|(levels, _)| prefix_depth(levels, columns).is_some())
                || !matches!(&reader.operator,Operator::Probe(_,key) if matches!(key.choice,Some(physical::Choice::First(_))))
                    && !matches!(&reader.operator, Operator::Semi(..) | Operator::Anti(..))
            {
                return error(
                    &reader.name,
                    "filtered index readers must use one of their recorded probe or membership keys",
                );
            }
        }
        let expected = select
            .map(|select| reconstructible_constants(&select))
            .unwrap_or_default();
        let mut constants = BTreeMap::new();
        for binding in &filtered.constants {
            let column = symbol_name(&binding.column);
            if constants
                .insert(column.clone(), binding.value.clone())
                .is_some()
            {
                return error(binding, "duplicate constant binding");
            }
            if expected.get(&column) != Some(&binding.value) {
                return error(binding, "constant binding is not proved by the selection");
            }
        }
        if constants != expected {
            return error(
                filtered,
                "filtered storage must record every constant binding of the selection",
            );
        }
        let mut coverage: BTreeSet<_> = constants.keys().cloned().collect();
        let mut seen = BTreeSet::new();
        for column in &filtered.payload.columns {
            let column_name = symbol_name(column);
            if !analysis.physical.headings[name].contains(&column_name)
                || constants.contains_key(&column_name)
                || !seen.insert(column_name.clone())
            {
                return error(
                    column,
                    "filtered payload must contain distinct non-constant columns of the selected result",
                );
            }
            coverage.insert(column_name);
        }
        if let Some(column) = required[name].difference(&coverage).next() {
            return error(
                filtered,
                format!(
                    "filtered payload and constant bindings do not cover downstream column `{column}`"
                ),
            );
        }
        // No downstream value distinguishes witnesses sharing this key.
        for (_, key) in analysis
            .membership
            .iter()
            .filter(|(result, _)| result == name)
        {
            if filtered
                .payload
                .columns
                .iter()
                .any(|column| !key.contains(&symbol_name(column)))
                || analysis
                    .physical
                    .keyed_reads
                    .get(name)
                    .into_iter()
                    .flatten()
                    .any(|(_, columns, supply)| columns != key || *supply != SupplyKind::Stream)
                || analysis
                    .physical
                    .merge_reads
                    .get(name)
                    .is_some_and(|reads| !reads.is_empty())
            {
                return error(
                    filtered,
                    "membership projection must observe only its complete key and proven constants",
                );
            }
        }
    }
    Ok(())
}

pub(super) fn layouts(physical: &crate::physical::Program, _program: &Program, analysis: &Analysis) -> BTreeMap<String, Vec<String>> {
    let required = required_columns(physical, &analysis.physical);
    let mut layouts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for definition in &physical.program.definitions {
        let name = symbol_name(&definition.name);
        let input_layout = |input: &Ident| layouts[&symbol_name(input)].clone();
        let mut columns = match &definition.operator {
            Operator::Probe(_, k) | Operator::Merge(_, k) => {
                let mut columns = input_layout(&k.left);
                let right = symbol_name(&k.right);
                if let Some(filtered) = analysis.filtered.get(&right) {
                    columns.extend(filtered.payload.columns.iter().map(symbol_name));
                    columns.extend(
                        filtered
                            .constants
                            .iter()
                            .map(|b| symbol_name(&b.column))
                            .filter(|c| required[&right].contains(c)),
                    );
                } else {
                    columns.extend(input_layout(&k.right));
                }
                columns
            }
            Operator::Semi(_, k) | Operator::Anti(_, k) => input_layout(&k.left),
            Operator::Select(s) | Operator::Point(_, s) => input_layout(&s.input),
            Operator::Bounded(b) => input_layout(&b.read.right),
            Operator::Guard(g) => input_layout(&g.input),
            Operator::Project(p) => input_layout(&p.input),
            Operator::Bind(b) => {
                let mut columns = input_layout(&b.input);
                columns.extend(syntax::rust::bindings(&b.pattern).iter().map(symbol_name));
                columns
            }
            _ => analysis.physical.headings[&name].clone(),
        };
        columns.retain(|c| analysis.physical.headings[&name].contains(c));
        // Opaque predicates observe their complete required input, but dead
        // columns need not cross their output boundary. This is carrier
        // projection after evaluation, not predicate motion or a totality fact.
        if matches!(definition.operator, Operator::Guard(_)) {
            columns.retain(|column| required[&name].contains(column));
        }
        if let Some(filtered) = analysis.filtered.get(&name) {
            columns.retain(|column| {
                filtered
                    .payload
                    .columns
                    .iter()
                    .any(|kept| symbol_name(kept) == *column)
                    || required[&name].contains(column)
                        && filtered
                            .constants
                            .iter()
                            .any(|binding| symbol_name(&binding.column) == *column)
            });
        }
        columns.sort();
        columns.dedup();
        layouts.insert(name, columns);
    }
    layouts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_output_drops_dead_columns_without_changing_its_input_domain() {
        let physical: physical::Program = syn::parse_quote! {
            physical {
                relation R(a:i32, label:StringCode);
                r = pipe rename R { a -> a, label -> label };
                selected = let guard r if (accept(label));
                projected = let canon project selected keep {a};
                return projected as answer(a);
            }
        };
        let source = syn::parse::Parser::parse2(
            |input: syn::parse::ParseStream<'_>| Program::parse(input, &physical),
            quote::quote! {
            structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; rows = Rows { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                r host scan = @reader as Reader [];
                selected rows = @rows as Rows;
                projected rows = @sort as ::cq_storage::dedup::Sort; projected canon = rows;
            }
            },
        ).unwrap();
        let facts = crate::contract::check(&physical, &source).unwrap();
        assert_eq!(facts.layouts["r"], ["a", "label"]);
        assert_eq!(facts.layouts["selected"], ["a"]);
        assert_eq!(facts.physical.headings["selected"], ["a", "label"]);
        let needed = required_columns(&physical, &facts.physical);
        assert!(needed["r"].contains("label"));
        assert!(!needed["selected"].contains("label"));
    }
}
