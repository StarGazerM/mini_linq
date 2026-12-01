//! Formal rule DL-Specialize: explicit filter views `view R_P = R(a₁…aₙ);`.
//!
//! A view names a derived relation `R_P = { proj(t) | t ∈ R, t matches P }`.
//! Its pattern P classifies each argument: a constant (neither a variable nor
//! `_`), a repeat (a later occurrence of a variable within the arguments,
//! equal to its first occurrence), or a column (a first occurrence or `_`).
//! `R_P` keeps exactly R's column declarations at the column positions, in R's
//! order, so the projection is injective on the matching rows. A view is an
//! invariant, not a rule: `R_P` heads no rule and is read only positively.
//! Erasure substitutes each `R_P(b̄)` back to `R(a₁…aₙ)` and removes the views.
use super::*;
use cq_syntax::CommaList;

/// `view NAME = BASE(args);`: `NAME` is the declared view relation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub name: Ident,
    pub base: Ident,
    pub args: CommaList<Expr>,
}

/// One argument position of a view pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slot {
    /// A column of the view: a first variable occurrence or `_`.
    Column,
    /// A fixed value, compared as its expression tokens.
    Constant(Expr),
    /// Equal to the column at the given earlier position (the variable's first occurrence).
    Repeat(usize),
}

impl Parse for View {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        input.parse::<kw::view>()?;
        let name = input.parse()?;
        input.parse::<Token![=]>()?;
        let base = input.parse()?;
        let args;
        syn::parenthesized!(args in input);
        let args = args.parse_terminated(Expr::parse, Token![,])?;
        input.parse::<Token![;]>()?;
        Ok(Self { name, base, args })
    }
}

impl ToTokens for View {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        let Self { name, base, args } = self;
        tokens.extend(quote!(view #name = #base(#args);));
    }
}

fn wildcard(argument: &Expr) -> bool {
    matches!(rust::unparen(argument), Expr::Infer(_))
}

impl View {
    /// The view's own pattern: every non-variable, non-`_` argument is a constant.
    pub fn slots(&self) -> Vec<Slot> {
        classify(&self.args, |_| true)
    }
    /// Base positions that are columns of the view, in base order.
    pub fn columns(&self) -> Vec<usize> {
        columns(&self.slots())
    }
    /// Constant positions with their expressions, in base order.
    pub fn constants(&self) -> Vec<(usize, &Expr)> {
        self.slots()
            .iter()
            .enumerate()
            .filter_map(|(position, slot)| {
                matches!(slot, Slot::Constant(_)).then(|| (position, &self.args[position]))
            })
            .collect()
    }
    /// Repeat positions `(second, first)`, in base order of the second occurrence.
    pub fn repeats(&self) -> Vec<(usize, usize)> {
        self.slots()
            .iter()
            .enumerate()
            .filter_map(|(position, slot)| match slot {
                Slot::Repeat(first) => Some((position, *first)),
                _ => None,
            })
            .collect()
    }
    /// The fixed base positions in pattern order: constants, then repeat seconds.
    pub fn fixed(&self) -> Vec<usize> {
        let mut fixed: Vec<_> = self.constants().iter().map(|(position, _)| *position).collect();
        fixed.extend(self.repeats().iter().map(|(second, _)| *second));
        fixed
    }
    /// Rebuild the base atom's arguments from a view read's arguments.
    pub fn restore(&self, read: &CommaList<Expr>) -> syn::Result<CommaList<Expr>> {
        let slots = self.slots();
        ensure(
            read.len() == columns(&slots).len(),
            read,
            "view read arity mismatch",
        )?;
        let mut read = read.iter();
        let mut restored: Vec<Expr> = Vec::with_capacity(slots.len());
        for slot in &slots {
            let argument = match slot {
                Slot::Column => read.next().expect("checked view read arity").clone(),
                Slot::Constant(constant) => constant.clone(),
                Slot::Repeat(first) => restored[*first].clone(),
            };
            restored.push(argument);
        }
        Ok(restored.into_iter().collect())
    }
}

/// Classify arguments; `constant` decides whether a non-variable, non-`_`
/// argument is fixed (otherwise it stays a column).
fn classify(args: &CommaList<Expr>, constant: impl Fn(&Expr) -> bool) -> Vec<Slot> {
    let mut first = BTreeMap::new();
    args.iter()
        .enumerate()
        .map(|(position, argument)| {
            if let Some(variable) = rust::variable(argument) {
                match first.get(&symbol_name(variable)) {
                    Some(&earlier) => Slot::Repeat(earlier),
                    None => {
                        first.insert(symbol_name(variable), position);
                        Slot::Column
                    }
                }
            } else if wildcard(argument) || !constant(argument) {
                Slot::Column
            } else {
                Slot::Constant(argument.clone())
            }
        })
        .collect()
}

/// Column positions of a pattern.
pub fn columns(slots: &[Slot]) -> Vec<usize> {
    slots
        .iter()
        .enumerate()
        .filter_map(|(position, slot)| matches!(slot, Slot::Column).then_some(position))
        .collect()
}

/// Whether a pattern filters (has a constant or a repeat).
pub fn filters(slots: &[Slot]) -> bool {
    slots.iter().any(|slot| !matches!(slot, Slot::Column))
}

/// The arguments of the view read replacing an atom: those at the column positions.
pub fn project(slots: &[Slot], args: &CommaList<Expr>) -> CommaList<Expr> {
    columns(slots).into_iter().map(|position| args[position].clone()).collect()
}

/// Every name a rule body binds or reads as a variable, in any clause.
pub fn rule_variables(query: &Query) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = cq_lang_cq::blocks::bound(&query.body).into_keys().collect();
    for item in cq_lang_cq::blocks::walk(&query.body) {
        match item {
            BodyItem::Positive { atom } => names.extend(atom.variables().map(symbol_name)),
            BodyItem::Negation(negative) => {
                names.extend(negative.atom.variables().map(symbol_name))
            }
            BodyItem::Let(binding) => {
                names.extend(rust::bindings(&binding.pattern).iter().map(symbol_name))
            }
            BodyItem::For(binding) => {
                names.extend(rust::bindings(&binding.pattern).iter().map(symbol_name))
            }
            _ => {}
        }
    }
    names
}

/// Formal rule DL-Specialize: the pattern of a positive body atom. A constant
/// is a non-variable, non-`_` argument whose value is the same in every
/// evaluation: transparent Rust naming no variable of its rule (`rule`).
/// Any other expression argument stays a column of the view.
pub fn pattern(atom: &cq_syntax::Atom, rule: &BTreeSet<String>) -> Vec<Slot> {
    classify(&atom.args, |argument| {
        let free = rust::free_variables(argument);
        !free.opaque && free.names.is_disjoint(rule)
    })
}

impl Program {
    /// The view defining a relation, if it is one.
    pub fn view(&self, relation: &Ident) -> Option<&View> {
        let name = symbol_name(relation);
        self.views.iter().find(|view| symbol_name(&view.name) == name)
    }
    /// DL-ViewGuard: whether `relation` is a zero-column view, a
    /// proposition "some base row matches the pattern". Its occurrences never
    /// reach CQ: each becomes a hole guard tested on the host.
    pub fn guard(&self, relation: &Ident) -> bool {
        self.view(relation).is_some_and(|view| view.columns().is_empty())
    }
}

fn declaration<'a>(program: &'a Program, relation: &Ident) -> syn::Result<&'a RelationDecl> {
    let name = symbol_name(relation);
    program
        .declarations
        .iter()
        .find(|declaration| symbol_name(&declaration.name) == name)
        .ok_or_else(|| syn::Error::new_spanned(relation, "undeclared relation"))
}

/// Formal rule DL-Specialize (view well-formedness), checked before the graph.
pub fn check(program: &Program) -> syn::Result<()> {
    let mut names = BTreeSet::new();
    for view in &program.views {
        ensure(
            names.insert(symbol_name(&view.name)),
            &view.name,
            "duplicate view",
        )?;
        let declared = declaration(program, &view.name)?;
        let base = declaration(program, &view.base)?;
        ensure(
            program.view(&view.base).is_none(),
            &view.base,
            "a view's base must be a declared relation, not a view",
        )?;
        ensure(
            view.args.len() == base.arity(),
            &view.base,
            "view arity mismatch",
        )?;
        let slots = view.slots();
        ensure(
            filters(&slots),
            &view.name,
            "a view must fix a constant or a repeated variable",
        )?;
        let variables: BTreeSet<_> = view
            .args
            .iter()
            .filter_map(rust::variable)
            .map(symbol_name)
            .collect();
        for (_, constant) in view.constants() {
            let free = rust::free_variables(constant);
            ensure(
                !free.opaque && free.names.is_disjoint(&variables),
                constant,
                "view constants must be closed and name no view variable",
            )?;
        }
        ensure(
            declared.value.is_none()
                && declared.hosts.is_empty()
                && declared
                    .columns
                    .iter()
                    .eq(columns(&slots).into_iter().map(|position| &base.columns[position])),
            declared,
            "a view declares exactly its base's column declarations at the non-fixed positions, in base order",
        )?;
        ensure(
            !program.outputs.iter().any(|output| symbol_name(output) == symbol_name(&view.name)),
            &view.name,
            "a view is not an output",
        )?;
    }
    for rule in &program.rules {
        ensure(
            program.view(&rule.head.relation).is_none(),
            &rule.head,
            "a view is not the head of any rule",
        )?;
        for item in cq_lang_cq::blocks::walk(&rule.body) {
            if let BodyItem::Negation(negative) = item {
                ensure(
                    program.view(&negative.atom.relation).is_none(),
                    item,
                    "a view is read only by positive atoms",
                )?;
            }
        }
    }
    Ok(())
}

/// Substitute every view read back to its base atom and remove the views.
/// Callers must check the views first; erasure only rejects malformed reads.
pub fn erase(program: &Program) -> syn::Result<Program> {
    let mut original = program.clone();
    if program.views.is_empty() {
        return Ok(original);
    }
    for rule in &mut original.rules {
        for item in rule.body.iter_mut() {
            if let BodyItem::Positive { atom } = item
                && let Some(view) = program.view(&atom.relation)
            {
                atom.args = view.restore(&atom.args)?;
                atom.relation = view.base.clone();
            }
        }
    }
    let views: BTreeSet<_> = program.views.iter().map(|view| symbol_name(&view.name)).collect();
    original
        .declarations
        .retain(|declaration| !views.contains(&symbol_name(&declaration.name)));
    original.models.retain(|name, _| !views.contains(name));
    original.views.clear();
    Ok(original)
}
