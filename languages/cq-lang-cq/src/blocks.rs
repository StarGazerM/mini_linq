//! Scoped disjunctions. The interface is the intersection of branch binders;
//! prefix names used inside are free variables. Other branch binders are local.
//! Union projects to the common heading and combines sets; fallback selects the
//! first nonempty branch. Rust expressions in either form are total by premise
//! and may be placed wherever their lexical free variables are available.

use crate::{BodyItem, CommaList, rust, symbol_name};
use quote::{ToTokens, quote};
use std::collections::{BTreeMap, BTreeSet};
use syn::{Ident, Token, token};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Union,
    Fallback,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub brace: token::Brace,
    pub body: CommaList<BodyItem>,
}

impl syn::parse::Parse for Branch {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let contents;
        let brace = syn::braced!(contents in input);
        Ok(Self {
            brace,
            body: CommaList::parse_separated_nonempty(&contents)?,
        })
    }
}
impl ToTokens for Branch {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        self.brace
            .surround(tokens, |tokens| self.body.to_tokens(tokens));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub branches: Vec<Branch>,
}
impl syn::parse::Parse for Block {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let mut branches = vec![input.parse()?];
        let kind = if input.peek(Token![|]) {
            Kind::Union
        } else if input.peek(Token![else]) {
            Kind::Fallback
        } else {
            return Err(
                input.error("a block requires at least two branches joined by `|` or `else`")
            );
        };
        while input.peek(Token![|]) || input.peek(Token![else]) {
            match kind {
                Kind::Union if input.peek(Token![|]) => {
                    input.parse::<Token![|]>()?;
                }
                Kind::Fallback if input.peek(Token![else]) => {
                    input.parse::<Token![else]>()?;
                }
                _ => return Err(input.error("mixing `|` and `else` requires a nested block")),
            }
            branches.push(input.parse()?);
        }
        Ok(Self { kind, branches })
    }
}
impl ToTokens for Block {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        for (j, branch) in self.branches.iter().enumerate() {
            if j != 0 {
                tokens.extend(match self.kind {
                    Kind::Union => quote!(|),
                    Kind::Fallback => quote!(else),
                });
            }
            branch.to_tokens(tokens);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Analysis {
    pub free: BTreeMap<String, Ident>,
    pub interface: BTreeMap<String, Ident>,
    pub locals: Vec<BTreeSet<String>>,
    pub rust: bool,
}

impl Block {
    /// Facts depend on the written context, never on a chosen plan.
    pub fn analyze(&self, prefix: &BTreeSet<String>) -> Analysis {
        let mut result = Analysis::default();
        let mut common: Option<BTreeMap<String, Ident>> = None;
        for branch in &self.branches {
            let bindings = bound(&branch.body);
            common = Some(match common.take() {
                None => bindings.clone(),
                Some(mut names) => {
                    names.retain(|name, _| bindings.contains_key(name));
                    names
                }
            });
            for item in walk(&branch.body) {
                let uses: BTreeMap<String, Ident> = match item {
                    BodyItem::Positive { atom } => atom
                        .variables()
                        .map(|id| (symbol_name(id), id.clone()))
                        .collect(),
                    BodyItem::Negation(negation) => negation
                        .variables(prefix)
                        .map(|id| (symbol_name(id), id.clone()))
                        .collect(),
                    BodyItem::Equality(e) => e
                        .variables()
                        .map(|id| (symbol_name(id), id.clone()))
                        .collect(),
                    BodyItem::Constraint(c) => c
                        .variables()
                        .map(|id| (symbol_name(id), id.clone()))
                        .collect(),
                    _ => BTreeMap::new(),
                };
                result
                    .free
                    .extend(uses.into_iter().filter(|(name, _)| prefix.contains(name)));
                if let Some(step) = item.rust_step() {
                    result.rust = true;
                    for name in step.free_variables.dependencies(prefix) {
                        result
                            .free
                            .entry(name.clone())
                            .or_insert_with(|| Ident::new(&name, proc_macro2::Span::call_site()));
                    }
                }
                if let BodyItem::Positive { atom } = item {
                    for argument in &atom.args {
                        let free = rust::free_variables(argument);
                        for name in free.dependencies(prefix) {
                            result.free.entry(name.clone()).or_insert_with(|| {
                                Ident::new(&name, proc_macro2::Span::call_site())
                            });
                        }
                    }
                }
            }
        }
        result.interface = common
            .unwrap_or_default()
            .into_iter()
            .filter(|(name, _)| !prefix.contains(name))
            .collect();
        result.locals = self
            .branches
            .iter()
            .map(|branch| {
                bound(&branch.body)
                    .into_keys()
                    .filter(|name| !prefix.contains(name) && !result.interface.contains_key(name))
                    .collect()
            })
            .collect();
        result
    }

    /// A hoisted arm without a generator for some free column (or with a
    /// negation over one) takes its finite domain from the written prefix.
    pub fn needs_domain(&self, facts: &Analysis) -> bool {
        self.branches.iter().any(|branch| {
            let generated: BTreeSet<_> = walk(&branch.body)
                .into_iter()
                .filter_map(BodyItem::atom)
                .flat_map(cq_syntax::Atom::variables)
                .map(symbol_name)
                .collect();
            facts.free.keys().any(|name| !generated.contains(name))
                || walk(&branch.body).into_iter().any(|item| {
                    matches!(item, BodyItem::Negation(n)
                        if n.atom.variables().any(|v| facts.free.contains_key(&symbol_name(v))))
                })
        })
    }
}

/// Visible binders at the end of a body, respecting nested block interfaces.
pub fn bound(body: &CommaList<BodyItem>) -> BTreeMap<String, Ident> {
    let mut names = BTreeMap::new();
    for item in body {
        match item {
            BodyItem::Positive { atom } => {
                names.extend(atom.variables().map(|id| (symbol_name(id), id.clone())))
            }
            BodyItem::Let(binding) => names.extend(
                rust::bindings(&binding.pattern)
                    .into_iter()
                    .map(|id| (symbol_name(&id), id)),
            ),
            BodyItem::For(binding) => names.extend(
                rust::bindings(&binding.pattern)
                    .into_iter()
                    .map(|id| (symbol_name(&id), id)),
            ),
            BodyItem::Block(block) => {
                names.extend(block.analyze(&names.keys().cloned().collect()).interface)
            }
            _ => (),
        }
    }
    names
}

/// Every query binder (the set Q of WF-Capture), including branch-local
/// atom variables and `let`/`for` binders of nested blocks.
pub fn binders(body: &CommaList<BodyItem>) -> BTreeSet<String> {
    walk(body)
        .into_iter()
        .flat_map(|item| match item {
            BodyItem::Positive { atom } => atom.variables().map(symbol_name).collect(),
            BodyItem::Let(binding) => rust::bindings(&binding.pattern).iter().map(symbol_name).collect(),
            BodyItem::For(binding) => rust::bindings(&binding.pattern).iter().map(symbol_name).collect(),
            _ => Vec::new(),
        })
        .collect()
}

/// Names bound before a clause, including the caller context and block interfaces.
pub fn bound_before(
    body: &CommaList<BodyItem>,
    clause: usize,
    context: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut names = context.clone();
    for item in body.iter().take(clause) {
        match item {
            BodyItem::Positive { atom } => names.extend(atom.variables().map(symbol_name)),
            BodyItem::Let(binding) => {
                names.extend(rust::bindings(&binding.pattern).iter().map(symbol_name))
            }
            BodyItem::For(binding) => {
                names.extend(rust::bindings(&binding.pattern).iter().map(symbol_name))
            }
            BodyItem::Block(block) => names.extend(block.analyze(&names).interface.into_keys()),
            _ => (),
        }
    }
    names
}

/// Preorder over clauses; branch boundaries remain in the returned block items.
pub fn walk(body: &CommaList<BodyItem>) -> Vec<&BodyItem> {
    let mut items = Vec::new();
    for item in body {
        items.push(item);
        if let BodyItem::Block(block) = item {
            for branch in &block.branches {
                items.extend(walk(&branch.body));
            }
        }
    }
    items
}

pub(crate) fn resolve_constraints(
    body: &mut CommaList<BodyItem>,
    logical: &BTreeSet<String>,
    captures: &BTreeSet<String>,
) {
    let mut prefix = BTreeSet::new();
    let mut forbidden = BTreeSet::new();
    let mut resolved = CommaList::new();
    for mut item in std::mem::take(body) {
        // A-Capture: a previously resolved equality can lose its query binder
        // when a closed let is hoisted. Reclassify it without inspecting Rust.
        if let BodyItem::Equality(equality) = &item {
            if equality
                .variables()
                .any(|variable| captures.contains(&symbol_name(variable)))
            {
                item = BodyItem::Constraint(crate::Constraint::from_equality(equality));
            }
        }
        match &mut item {
            BodyItem::Block(block) => {
                let facts = block.analyze(&prefix);
                for branch in &mut block.branches {
                    let branch_logical = logical
                        .iter()
                        .cloned()
                        .chain(bound(&branch.body).into_keys())
                        .collect();
                    resolve_constraints(&mut branch.body, &branch_logical, captures);
                }
                forbidden.extend(facts.locals.into_iter().flatten());
                prefix.extend(facts.interface.into_keys());
            }
            BodyItem::Positive { atom } => prefix.extend(atom.variables().map(symbol_name)),
            BodyItem::Let(binding) => {
                prefix.extend(rust::bindings(&binding.pattern).iter().map(symbol_name))
            }
            BodyItem::For(binding) => {
                prefix.extend(rust::bindings(&binding.pattern).iter().map(symbol_name))
            }
            BodyItem::Constraint(constraint) => {
                constraint.map_terms(&mut |term| {
                    if let crate::syntax::constraint::Term::Variable(variable) = term {
                        if captures.contains(&symbol_name(variable)) {
                            *term = crate::syntax::constraint::Term::Closed(
                                syn::parse_quote!(#variable),
                            );
                        }
                    }
                });
                constraint.resolve(&logical.union(&forbidden).cloned().collect());
            }
            _ => (),
        }
        append_resolved(item, &mut resolved);
    }
    *body = resolved;
}

fn append_resolved(item: BodyItem, body: &mut CommaList<BodyItem>) {
    match item {
        BodyItem::Constraint(crate::Constraint::Or(mut branches)) if branches.len() == 1 => {
            for constraint in branches.pop().unwrap() {
                append_resolved(BodyItem::Constraint(constraint), body);
            }
        }
        BodyItem::Constraint(constraint) => body.push(match constraint.equality() {
            Some(equality) => BodyItem::Equality(equality),
            None => BodyItem::Constraint(constraint),
        }),
        item => body.push(item),
    }
}

/// Infer declared visible types and check each branch's common interface.
/// Inferred let types deliberately remain `_` for rustc.
pub fn types(
    schema: &BTreeMap<String, &crate::RelationDecl>,
    body: &CommaList<BodyItem>,
    prefix: &BTreeMap<String, syn::Type>,
) -> syn::Result<BTreeMap<String, syn::Type>> {
    type_facts(schema, body, prefix, &BTreeMap::new()).map(|(types, _)| types)
}

fn type_facts(
    schema: &BTreeMap<String, &crate::RelationDecl>,
    body: &CommaList<BodyItem>,
    prefix: &BTreeMap<String, syn::Type>,
    inherited_ids: &BTreeMap<String, cq_syntax::LogicalTypeId>,
) -> syn::Result<(
    BTreeMap<String, syn::Type>,
    BTreeMap<String, cq_syntax::LogicalTypeId>,
)> {
    let mut result = prefix.clone();
    let mut logical_type_ids = inherited_ids.clone();
    for item in body {
        match item {
            BodyItem::Positive { atom } => {
                let declaration = crate::check_input_atom(schema, atom)?;
                for (argument, column) in atom.args.iter().zip(&declaration.columns) {
                    if let Some(id) = rust::variable(argument) {
                        let name = symbol_name(id);
                        if result.contains_key(&name) {
                            if logical_type_ids.get(&name).copied() != column.logical_type_id {
                                logical_type_ids.remove(&name);
                            }
                        } else if let Some(logical_id) = column.logical_type_id {
                            logical_type_ids.insert(name.clone(), logical_id);
                        }
                        result.entry(name).or_insert_with(|| column.ty.clone());
                    }
                }
            }
            BodyItem::Let(binding) => result.extend(
                binding
                    .binding_types()
                    .into_iter()
                    .map(|(id, ty)| (symbol_name(&id), ty)),
            ),
            BodyItem::For(binding) => result.extend(
                binding
                    .binding()
                    .binding_types()
                    .into_iter()
                    .map(|(id, ty)| (symbol_name(&id), ty)),
            ),
            BodyItem::Block(block) => {
                let facts = block.analyze(&result.keys().cloned().collect());
                let branches = block
                    .branches
                    .iter()
                    .map(|b| type_facts(schema, &b.body, &result, &logical_type_ids))
                    .collect::<syn::Result<Vec<_>>>()?;
                for (name, id) in &facts.interface {
                    let declared_ids: Vec<_> = branches
                        .iter()
                        .filter_map(|(_, ids)| ids.get(name).copied())
                        .collect();
                    let declared: Vec<_> = branches
                        .iter()
                        .zip(&block.branches)
                        .filter(|(_, branch)| {
                            walk(&branch.body)
                                .into_iter()
                                .filter_map(BodyItem::atom)
                                .flat_map(crate::Atom::variables)
                                .any(|id| symbol_name(id) == *name)
                        })
                        .filter_map(|((types, _), _)| types.get(name))
                        .filter(|ty| !matches!(ty, syn::Type::Infer(_)))
                        .collect();
                    if declared_ids.windows(2).any(|pair| pair[0] != pair[1]) {
                        return Err(syn::Error::new_spanned(
                            id,
                            format!(
                                "block interface variable `{name}` has different declared types across branches"
                            ),
                        ));
                    }
                    if declared_ids.len() == branches.len() {
                        if let Some(logical_id) = declared_ids.first() {
                            logical_type_ids.insert(name.clone(), *logical_id);
                        }
                    }
                    result.insert(
                        name.clone(),
                        declared
                            .first()
                            .map(|ty| (*ty).clone())
                            .or_else(|| {
                                branches
                                    .first()
                                    .and_then(|(types, _)| types.get(name))
                                    .cloned()
                            })
                            .unwrap_or_else(|| syn::parse_quote!(_)),
                    );
                }
            }
            _ => (),
        }
    }
    Ok((result, logical_type_ids))
}
