//! Code domains: A-Domain (translation) and WF-Domain (well-formedness).
//!
//! DESIGN contract7-code-domain
//! A declared column `col: T in (D)` stores codes of the authored domain `D`
//! (a query-closed host value implementing `cq_storage::CodeDomain`). The
//! domain fact, never the column type or an operand's Rust shape, decides that
//! a closed operand compared with the column is translated once on the host:
//! A-Domain records the operation, interned declaration-table domain id, opaque
//! domain payload, and operand as `Capture::Domain`; only printers realize its call.
//! The comparison reads the capture like any closed operand. A read of the code
//! order with no operand to translate (an ordered comparison of two variables of
//! the domain, a `min`/`max` over one) records the domain's `ordered`
//! requirement instead, so an unordered domain fails in rustc as `lower`/`upper`
//! do. Later IRs carry captures and declarations unchanged; printers decide
//! nothing about domains.
//! DO NOT inspect column types, recognize literal kinds, or translate per row.

use super::{BodyItem, CommaList, Program, normal, rust};
use crate::symbol_name;
use cq_syntax::{
    CodeDomain, ColumnDecl, DomainId, EqualityValue,
    algebra::AggregateKind,
    capture::{Capture, Captures, DomainCapture, DomainFunction},
    constraint::{Comparison, Constraint, Term},
};
use quote::ToTokens;
use std::collections::{BTreeMap, BTreeSet};
use syn::Ident;

/// The authored representation of the columns a query variable occupies.
#[derive(Clone)]
struct Column {
    domain: Option<CodeDomain>,
    ty: syn::Type,
}

impl Column {
    fn of(declaration: &ColumnDecl) -> Self {
        Self {
            domain: declaration.domain.clone(),
            ty: declaration.ty.clone(),
        }
    }
    fn key(&self) -> Option<DomainId> {
        self.domain.as_ref().and_then(|domain| domain.id)
    }
}

/// The translation function a comparison needs and the comparison it keeps:
/// `x <= v ⇔ code(x) < upper(v)` and `x > v ⇔ code(x) >= upper(v)`.
fn translation(comparison: Comparison) -> (Comparison, DomainFunction) {
    match comparison {
        Comparison::Eq(_) | Comparison::Ne(_) => (comparison, DomainFunction::Exact),
        Comparison::Lt(_) | Comparison::Ge(_) => (comparison, DomainFunction::Lower),
        Comparison::Le(_) => (Comparison::Lt(Default::default()), DomainFunction::Upper),
        Comparison::Gt(_) => (Comparison::Ge(Default::default()), DomainFunction::Upper),
    }
}

fn flip(comparison: Comparison) -> Comparison {
    match comparison {
        Comparison::Lt(_) => Comparison::Gt(Default::default()),
        Comparison::Le(_) => Comparison::Ge(Default::default()),
        Comparison::Gt(_) => Comparison::Lt(Default::default()),
        Comparison::Ge(_) => Comparison::Le(Default::default()),
        same => same,
    }
}

fn error(tokens: impl ToTokens, message: impl std::fmt::Display) -> syn::Error {
    syn::Error::new_spanned(tokens, format!("WF-Domain: {message}"))
}

/// WF-Domain: every variable occupies columns of one recorded domain (or of
/// none): code equality and joins exist only within one domain.
fn variables(
    body: &CommaList<BodyItem>,
    declarations: &BTreeMap<String, &cq_syntax::RelationDecl>,
) -> syn::Result<BTreeMap<String, Column>> {
    let mut columns: BTreeMap<String, Column> = BTreeMap::new();
    for item in super::blocks::walk(body) {
        let BodyItem::Positive { atom } = item else {
            continue;
        };
        let declaration = declarations[&symbol_name(&atom.relation)];
        for (argument, column) in atom.args.iter().zip(&declaration.columns) {
            let Some(variable) = rust::variable(argument) else {
                continue;
            };
            let column = Column::of(column);
            match columns.get(&symbol_name(variable)) {
                Some(seen) if seen.key() != column.key() => {
                    return Err(error(
                        variable,
                        format!("`{variable}` occupies columns of different code domains"),
                    ));
                }
                Some(_) => {}
                None => {
                    columns.insert(symbol_name(variable), column);
                }
            }
        }
    }
    Ok(columns)
}

/// Whether `captures` records the A-Domain order requirement of domain id `domain`.
fn ordered(captures: &Captures, domain: DomainId) -> bool {
    captures.items.iter().any(|capture| {
        matches!(capture, Capture::Domain(capture)
            if capture.function == DomainFunction::Ordered && capture.domain.id == Some(domain))
    })
}

/// What a head aggregate over code-domain variable `variable` needs. The
/// argument denotes the logical value, but the fold runs over stored codes:
/// `count` reads no code, `min`/`max` read the code order (the domain's
/// `ordered` requirement), and `sum` is rejected: a code domain maps values to
/// codes only (`cq_storage::CodeDomain` has no decode), and a sum of codes is
/// not the code or the value of the sum.
fn coded_aggregate(kind: AggregateKind, variable: &Ident) -> syn::Result<bool> {
    match kind {
        AggregateKind::Count => Ok(false),
        AggregateKind::Min | AggregateKind::Max => Ok(true),
        AggregateKind::Sum => Err(error(
            variable,
            format!(
                "`sum({variable})` would add the codes of code-domain variable `{variable}`; \
                 a code domain has no decode (`cq_storage::CodeDomain` maps values to codes \
                 only), so the sum of its values cannot be computed"
            ),
        )),
    }
}

/// The domain function of a recorded A-Domain capture named by `term`.
fn domain_function(term: &Term, domain: DomainId, captures: &Captures) -> Option<DomainFunction> {
    let Term::Closed(syn::Expr::Path(path)) = term else {
        return None;
    };
    let name = path.path.get_ident()?;
    captures.items.iter().find_map(|capture| {
        let Capture::Domain(capture) = capture else {
            return None;
        };
        (symbol_name(&capture.name) == symbol_name(name) && capture.domain.id == Some(domain))
            .then_some(capture.function)
    })
}

/// Formal rule A-DomainLiteral: A positive-atom literal at a code-domain column stays in its atom; its code is one exact capture per domain id and literal value.
/// The recorded exact capture translating literal `value` at a column of
/// domain id `domain`. Identified by the domain id and literal value only.
pub fn literal_code<'a>(
    captures: &'a Captures,
    domain: DomainId,
    value: &syn::Expr,
) -> Option<&'a Ident> {
    captures.items.iter().find_map(|capture| {
        let Capture::Domain(capture) = capture else {
            return None;
        };
        (capture.domain.id == Some(domain)
            && capture.function == DomainFunction::Exact
            && capture.operand == *value)
            .then_some(&capture.name)
    })
}

/// A-Domain: translate every closed operand compared with a code-domain column
/// once on the host. Already translated operands (A-Domain captures of the
/// same domain) are kept, so normalization stays idempotent. An ordered
/// comparison between two variables of one domain, and a `min`/`max`
/// (`aggregates`) over a variable of a domain, read the code order: each such
/// domain gets one `ordered` requirement capture. A `sum` over a variable of a
/// domain is rejected (WF-Domain).
pub(super) fn translate(
    body: &mut CommaList<BodyItem>,
    declarations: &BTreeMap<String, &cq_syntax::RelationDecl>,
    captures: &mut Captures,
    names: &mut BTreeSet<String>,
    aggregates: &[(AggregateKind, Option<&syn::Expr>)],
) -> syn::Result<()> {
    let logical = super::blocks::bound(body).into_keys().collect();
    let mut translation = Translation {
        variables: variables(body, declarations)?,
        declarations,
        logical,
        captures,
        names,
    };
    translation.body(body)?;
    for (kind, argument) in aggregates {
        let Some(variable) = argument.and_then(rust::variable) else {
            continue;
        };
        let Some(column) = translation
            .variables
            .get(&symbol_name(variable))
            .filter(|column| column.key().is_some())
            .cloned()
        else {
            continue;
        };
        if coded_aggregate(*kind, variable)? {
            translation.require_order(&column);
        }
    }
    Ok(())
}

struct Translation<'a> {
    variables: BTreeMap<String, Column>,
    declarations: &'a BTreeMap<String, &'a cq_syntax::RelationDecl>,
    logical: BTreeSet<String>,
    captures: &'a mut Captures,
    names: &'a mut BTreeSet<String>,
}

impl Translation<'_> {
    /// Record the translation as typed A-Domain data, not generated Rust.
    fn code(&mut self, column: &Column, operand: &syn::Expr, function: DomainFunction) -> Term {
        let name = normal::fresh_capture(self.names);
        self.captures
            .items
            .push(Capture::Domain(Box::new(DomainCapture {
                domain_token: Default::default(),
                name: name.clone(),
                colon_token: Default::default(),
                ty: column.ty.clone(),
                domain: column.domain.clone().expect("a code-domain column"),
                eq_token: Default::default(),
                function,
                paren_token: Default::default(),
                operand: operand.clone(),
            })));
        Term::Closed(normal::path(&name))
    }

    /// Formal rule A-DomainOrder: An ordered comparison of two variables of one code domain, or a `min`/`max` over one, records the domain's `ordered` requirement once.
    /// Record, once per domain id, that compiled code reads the code order of
    /// `column`'s domain: realized as an `OrderedCodeDomain` witness, so rustc
    /// rejects an unordered domain. Columns without a domain need nothing.
    fn require_order(&mut self, column: &Column) {
        let Some(domain) = column.key() else {
            return;
        };
        if ordered(self.captures, domain) {
            return;
        }
        let name = normal::fresh_capture(self.names);
        self.captures
            .items
            .push(Capture::Domain(Box::new(DomainCapture {
                domain_token: Default::default(),
                name,
                colon_token: Default::default(),
                ty: syn::parse_quote!(::cq_storage::domain::Ordered),
                domain: column.domain.clone().expect("a code-domain column"),
                eq_token: Default::default(),
                function: DomainFunction::Ordered,
                paren_token: Default::default(),
                operand: syn::parse_quote!(_),
            })));
    }

    fn operand(&mut self, column: &Column, term: Term, function: DomainFunction) -> Term {
        let domain = column.key().expect("a recorded code-domain column");
        if domain_function(&term, domain, self.captures).is_some() {
            return term;
        }
        let expression = match term {
            Term::Literal(value) => *value,
            Term::Closed(value) => value,
            Term::Variable(name) => normal::path(&name),
        };
        self.code(column, &expression, function)
    }

    fn column(&self, term: &Term) -> Option<Column> {
        let Term::Variable(name) = term else {
            return None;
        };
        self.variables.get(&symbol_name(name)).cloned()
    }

    fn same_domain(&self, left: &Ident, right: &Ident) -> syn::Result<()> {
        let key = |name: &Ident| self.variables.get(&symbol_name(name)).and_then(Column::key);
        if key(left) != key(right) {
            return Err(error(
                left,
                format!("`{left}` and `{right}` are compared across code domains"),
            ));
        }
        Ok(())
    }

    fn constraint(&mut self, constraint: Constraint) -> syn::Result<Vec<Constraint>> {
        Ok(match constraint {
            Constraint::Compare {
                left,
                comparison,
                right,
            } => {
                let (variable, comparison, operand) = match (left, right) {
                    (Term::Variable(left), Term::Variable(right))
                        if self.logical.contains(&symbol_name(&left))
                            && self.logical.contains(&symbol_name(&right)) =>
                    {
                        self.same_domain(&left, &right)?;
                        if comparison.ordered() {
                            if let Some(column) = self.column(&Term::Variable(left.clone())) {
                                self.require_order(&column);
                            }
                        }
                        return Ok(vec![Constraint::Compare {
                            left: Term::Variable(left),
                            comparison,
                            right: Term::Variable(right),
                        }]);
                    }
                    (Term::Variable(left), right) if self.logical.contains(&symbol_name(&left)) => {
                        (left, comparison, right)
                    }
                    (left, Term::Variable(right))
                        if self.logical.contains(&symbol_name(&right)) =>
                    {
                        (right, flip(comparison), left)
                    }
                    (left, right) => {
                        return Ok(vec![Constraint::Compare {
                            left,
                            comparison,
                            right,
                        }]);
                    }
                };
                let Some(column) = self
                    .column(&Term::Variable(variable.clone()))
                    .filter(|c| c.domain.is_some())
                else {
                    return Ok(vec![Constraint::Compare {
                        left: Term::Variable(variable),
                        comparison,
                        right: operand,
                    }]);
                };
                let (comparison, function) = translation(comparison);
                vec![Constraint::Compare {
                    left: Term::Variable(variable),
                    comparison,
                    right: self.operand(&column, operand, function),
                }]
            }
            Constraint::Between { term, low, high } => {
                let Some(column) = self.column(&term).filter(|c| c.domain.is_some()) else {
                    return Ok(vec![Constraint::Between { term, low, high }]);
                };
                vec![
                    Constraint::Compare {
                        left: term.clone(),
                        comparison: Comparison::Ge(Default::default()),
                        right: self.operand(&column, low, DomainFunction::Lower),
                    },
                    Constraint::Compare {
                        left: term,
                        comparison: Comparison::Lt(Default::default()),
                        right: self.operand(&column, high, DomainFunction::Upper),
                    },
                ]
            }
            Constraint::In { term, literals } => {
                let Some(column) = self.column(&term).filter(|c| c.domain.is_some()) else {
                    return Ok(vec![Constraint::In { term, literals }]);
                };
                let mut branches: Vec<Vec<Constraint>> = literals
                    .into_iter()
                    .map(|literal| {
                        vec![Constraint::Compare {
                            left: term.clone(),
                            comparison: Comparison::Eq(Default::default()),
                            right: self.code(&column, &literal, DomainFunction::Exact),
                        }]
                    })
                    .collect();
                if branches.len() == 1 {
                    branches.remove(0)
                } else {
                    vec![Constraint::Or(branches)]
                }
            }
            Constraint::Or(branches) => vec![Constraint::Or(
                branches
                    .into_iter()
                    .map(|branch| {
                        let mut conjunction = Vec::new();
                        for constraint in branch {
                            conjunction.extend(self.constraint(constraint)?);
                        }
                        Ok(conjunction)
                    })
                    .collect::<syn::Result<_>>()?,
            )],
        })
    }

    fn body(&mut self, body: &mut CommaList<BodyItem>) -> syn::Result<()> {
        let mut translated = CommaList::new();
        for (clause, item) in std::mem::take(body).into_iter().enumerate() {
            match item {
                BodyItem::Block(mut block) => {
                    // A branch sees the enclosing query binders and its own
                    // (branch-local and interface) binders, as constraint
                    // resolution does (blocks.rs `resolve_constraints`).
                    for branch in &mut block.branches {
                        let enclosing = self.logical.clone();
                        self.logical
                            .extend(super::blocks::bound(&branch.body).into_keys());
                        self.body(&mut branch.body)?;
                        self.logical = enclosing;
                    }
                    translated.push(BodyItem::Block(block));
                }
                BodyItem::Positive { mut atom } => {
                    let declaration = self.declarations[&symbol_name(&atom.relation)];
                    let mut after = Vec::new();
                    for (position, (argument, column)) in
                        atom.args.iter_mut().zip(&declaration.columns).enumerate()
                    {
                        let column = Column::of(column);
                        if column.domain.is_none()
                            || rust::variable(argument).is_some()
                            || matches!(argument, syn::Expr::Infer(_))
                        {
                            continue;
                        }
                        if cq_syntax::equality::literal(argument) {
                            // A-DomainLiteral: the literal stays an occurrence
                            // restriction; only its code is recorded.
                            let domain = column.key().expect("a recorded code-domain column");
                            if literal_code(self.captures, domain, argument).is_none() {
                                self.code(&column, argument, DomainFunction::Exact);
                            }
                            continue;
                        }
                        // A-Closed form: a fresh column variable restricted by
                        // the translated closed operand.
                        let key = normal::fresh(self.names, clause, position);
                        let right = self.code(&column, argument, DomainFunction::Exact);
                        after.push(BodyItem::Constraint(Constraint::Compare {
                            left: Term::Variable(key.clone()),
                            comparison: Comparison::Eq(Default::default()),
                            right,
                        }));
                        self.variables.insert(symbol_name(&key), column);
                        self.logical.insert(symbol_name(&key));
                        *argument = normal::path(&key);
                    }
                    translated.push(BodyItem::Positive { atom });
                    translated.extend(after);
                }
                BodyItem::Negation(mut negation) => {
                    let declaration = self.declarations[&symbol_name(&negation.atom.relation)];
                    for (argument, column) in
                        negation.atom.args.iter_mut().zip(&declaration.columns)
                    {
                        let column = Column::of(column);
                        if matches!(argument, syn::Expr::Infer(_)) {
                            continue;
                        }
                        if let Some(variable) = rust::variable(argument) {
                            if self.logical.contains(&symbol_name(variable)) {
                                let seen = self
                                    .variables
                                    .get(&symbol_name(variable))
                                    .and_then(Column::key);
                                if seen != column.key() {
                                    return Err(error(
                                        &*argument,
                                        format!(
                                            "`{variable}` occupies columns of different code domains"
                                        ),
                                    ));
                                }
                                continue;
                            }
                        }
                        let Some(domain) = column.key() else {
                            continue;
                        };
                        let term = Term::Closed(argument.clone());
                        if domain_function(&term, domain, self.captures).is_some() {
                            continue;
                        }
                        let Term::Closed(code) =
                            self.code(&column, argument, DomainFunction::Exact)
                        else {
                            unreachable!("codes are closed terms")
                        };
                        *argument = code;
                    }
                    translated.push(BodyItem::Negation(negation));
                }
                BodyItem::Constraint(constraint) => {
                    let mut conjunction = self.constraint(constraint)?;
                    translated.push(BodyItem::Constraint(if conjunction.len() == 1 {
                        conjunction.remove(0)
                    } else {
                        Constraint::Or(vec![conjunction])
                    }));
                }
                BodyItem::Equality(equality) => match &equality.right {
                    EqualityValue::Variable(right) => {
                        self.same_domain(&equality.left, right)?;
                        translated.push(BodyItem::Equality(equality));
                    }
                    EqualityValue::Literal(value) => {
                        match self
                            .column(&Term::Variable(equality.left.clone()))
                            .filter(|c| c.domain.is_some())
                        {
                            Some(column) => {
                                let right = self.code(&column, value, DomainFunction::Exact);
                                translated.push(BodyItem::Constraint(Constraint::Compare {
                                    left: Term::Variable(equality.left.clone()),
                                    comparison: Comparison::Eq(Default::default()),
                                    right,
                                }));
                            }
                            None => translated.push(BodyItem::Equality(equality)),
                        }
                    }
                },
                item => translated.push(item),
            }
        }
        *body = translated;
        Ok(())
    }
}

/// Formal rule WF-Domain: variables occupy columns of one code domain; every
/// operand compared with a code-domain column is an A-Domain capture of that
/// domain (`exact` for equality, `lower`/`upper` for `<`/`>=`, no `<=`/`>`,
/// ranges or literal membership), a positive-atom literal at a code-domain
/// column has its exact capture (A-DomainLiteral), an ordered comparison of two
/// variables of a domain and a `min`/`max` over one have the domain's
/// `ordered` capture, no `sum` reads a variable of a domain, and a declared
/// output domain is its head variable's domain. Variables are the query
/// binders visible at each clause.
pub(super) fn check(module: &Program) -> syn::Result<()> {
    let declarations: BTreeMap<_, _> = module
        .declarations
        .iter()
        .map(|d| (symbol_name(&d.name), d))
        .collect();
    for declaration in &module.declarations {
        for column in &declaration.columns {
            if let Some(domain) = &column.domain {
                if domain.id.is_none() {
                    return Err(error(
                        domain,
                        "a declared code domain has no recorded identity",
                    ));
                }
            }
        }
    }
    let body = &module.query.body;
    let columns = variables(body, &declarations)?;
    let captures = &module.query.captures;
    let key = |name: &Ident| columns.get(&symbol_name(name)).and_then(Column::key);
    // A read of a domain's code order carries the domain's `ordered` requirement.
    let order = |variable: &Ident| -> syn::Result<()> {
        match key(variable) {
            Some(domain) if !ordered(captures, domain) => Err(error(
                variable,
                format!(
                    "the code order of `{variable}` is read without its domain's `ordered` requirement"
                ),
            )),
            _ => Ok(()),
        }
    };
    let operand = |logical: &BTreeSet<String>,
                   variable: &Ident,
                   comparison: Comparison,
                   term: &Term|
     -> syn::Result<()> {
        if let Term::Variable(other) = term {
            if logical.contains(&symbol_name(other)) {
                if key(variable) != key(other) {
                    return Err(error(
                        variable,
                        format!("`{variable}` and `{other}` are compared across code domains"),
                    ));
                }
                return if comparison.ordered() {
                    order(variable)
                } else {
                    Ok(())
                };
            }
        }
        let Some(domain) = key(variable) else {
            return Ok(());
        };
        let function = domain_function(term, domain, captures);
        let allowed: &[DomainFunction] = match comparison {
            Comparison::Eq(_) | Comparison::Ne(_) => &[DomainFunction::Exact],
            Comparison::Lt(_) | Comparison::Ge(_) => {
                &[DomainFunction::Lower, DomainFunction::Upper]
            }
            Comparison::Le(_) | Comparison::Gt(_) => &[],
        };
        if function.is_some_and(|f| allowed.contains(&f)) {
            Ok(())
        } else {
            Err(error(
                variable,
                format!(
                    "the operand compared with code-domain variable `{variable}` is not its A-Domain translation"
                ),
            ))
        }
    };
    fn constraints(
        constraint: &Constraint,
        domain: &dyn Fn(&Ident) -> Option<DomainId>,
        operand: &dyn Fn(&Ident, Comparison, &Term) -> syn::Result<()>,
    ) -> syn::Result<()> {
        match constraint {
            Constraint::Compare {
                left: Term::Variable(variable),
                comparison,
                right,
            } => operand(variable, *comparison, right),
            Constraint::Compare {
                left,
                comparison,
                right: Term::Variable(variable),
            } => operand(variable, flip(*comparison), left),
            Constraint::Compare { .. } => Ok(()),
            Constraint::Between {
                term: Term::Variable(variable),
                ..
            }
            | Constraint::In {
                term: Term::Variable(variable),
                ..
            } if domain(variable).is_some() => Err(error(
                variable,
                "a code-domain range or literal membership is translated into comparisons",
            )),
            Constraint::Between { .. } | Constraint::In { .. } => Ok(()),
            Constraint::Or(branches) => branches
                .iter()
                .flatten()
                .try_for_each(|constraint| constraints(constraint, domain, operand)),
        }
    }
    /// Visit every clause with the query binders visible at it: the enclosing
    /// binders plus, inside a branch, the branch's own (A-Domain's scope).
    fn scoped(
        body: &CommaList<BodyItem>,
        logical: &BTreeSet<String>,
        visit: &mut dyn FnMut(&BodyItem, &BTreeSet<String>) -> syn::Result<()>,
    ) -> syn::Result<()> {
        for item in body {
            visit(item, logical)?;
            if let BodyItem::Block(block) = item {
                for branch in &block.branches {
                    let mut inner = logical.clone();
                    inner.extend(super::blocks::bound(&branch.body).into_keys());
                    scoped(&branch.body, &inner, visit)?;
                }
            }
        }
        Ok(())
    }
    let logical: BTreeSet<String> = super::blocks::bound(body).into_keys().collect();
    scoped(body, &logical, &mut |item, logical| {
        match item {
            BodyItem::Positive { atom } => {
                let declaration = declarations[&symbol_name(&atom.relation)];
                for (argument, column) in atom.args.iter().zip(&declaration.columns) {
                    let translated_literal = cq_syntax::equality::literal(argument)
                        && column
                            .domain
                            .as_ref()
                            .and_then(|domain| domain.id)
                            .is_some_and(|domain| literal_code(captures, domain, argument).is_some());
                    if column.domain.is_some()
                        && rust::variable(argument).is_none()
                        && !translated_literal
                    {
                        return Err(error(
                            argument,
                            format!(
                                "the closed operand at code-domain column `{}` is not translated",
                                column.name
                            ),
                        ));
                    }
                }
            }
            BodyItem::Negation(negation) => {
                let declaration = declarations[&symbol_name(&negation.atom.relation)];
                for (argument, column) in negation.atom.args.iter().zip(&declaration.columns) {
                    if matches!(argument, syn::Expr::Infer(_)) {
                        continue;
                    }
                    if let Some(variable) =
                        rust::variable(argument).filter(|v| logical.contains(&symbol_name(v)))
                    {
                        if key(variable) != column.domain.as_ref().and_then(|domain| domain.id) {
                            return Err(error(
                                argument,
                                format!("`{variable}` occupies columns of different code domains"),
                            ));
                        }
                        continue;
                    }
                    if let Some(domain) = column.domain.as_ref().and_then(|domain| domain.id) {
                        if domain_function(&Term::Closed(argument.clone()), domain, captures)
                            != Some(DomainFunction::Exact)
                        {
                            return Err(error(
                                argument,
                                format!(
                                    "the closed operand at code-domain column `{}` is not translated",
                                    column.name
                                ),
                            ));
                        }
                    }
                }
            }
            BodyItem::Constraint(constraint) => {
                constraints(constraint, &key, &|variable, comparison, term| {
                    operand(logical, variable, comparison, term)
                })?
            }
            BodyItem::Equality(equality) => match &equality.right {
                EqualityValue::Variable(right) => {
                    if key(&equality.left) != key(right) {
                        return Err(error(
                            &equality.left,
                            format!(
                                "`{}` and `{right}` are compared across code domains",
                                equality.left
                            ),
                        ));
                    }
                }
                EqualityValue::Literal(_) if key(&equality.left).is_some() => {
                    return Err(error(
                        &equality.left,
                        "a literal equality on a code-domain variable is translated",
                    ));
                }
                EqualityValue::Literal(_) => {}
            },
            _ => {}
        }
        Ok(())
    })?;
    if let Some(group) = &module.query.group {
        for aggregate in &group.aggregates {
            let Some(variable) = aggregate.expression.as_ref().and_then(rust::variable) else {
                continue;
            };
            if key(variable).is_some() && coded_aggregate(aggregate.kind, variable)? {
                order(variable)?;
            }
        }
    }
    if let Some(output) = module.output() {
        for (argument, column) in module.query.head.args.iter().zip(&output.columns) {
            let (Some(declared), Some(variable)) = (&column.domain, rust::variable(argument))
            else {
                continue;
            };
            if key(variable).is_some_and(|key| Some(key) != declared.id) {
                return Err(error(
                    argument,
                    format!(
                        "output column `{}` declares a different code domain",
                        column.name
                    ),
                ));
            }
        }
    }
    Ok(())
}
