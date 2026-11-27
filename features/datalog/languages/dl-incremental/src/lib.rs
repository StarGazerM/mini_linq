//! DL-Incremental records a semi-naive changing-position cover.
//! Delta rounds read frozen lower components and preserve written Rust clauses.
//! Each variant selects one changing positive occurrence; every such occurrence
//! is covered at least once. Repeated variants are admissible for set relations.
//! Only `seminaive_covering` is supported; no naive or exact scheme is implied.
//! An occurrence-order certificate may permute clauses wherever their variables
//! are bound. Delta positions refer to source order; erasure restores that
//! order before comparison. Opaque total Rust imposes no written-order chain.
use cq_datalog_support::{Fresh, ensure};
pub use cq_lang_datalog_strata as strata;
use cq_syntax::symbol_name;
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use source::{BodyItem, Graph, Query, QueryChecker};
use std::collections::{BTreeMap, BTreeSet};
pub use strata::source;
use syn::{
    Ident, Token,
    parse::{Parse, ParseStream},
};

/// Which occurrence a delta variant reads first; recorded upstream input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DriverPolicy {
    #[default]
    WrittenOrder,
    DeltaFirst,
}
impl Parse for DriverPolicy {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let name: Ident = input.parse()?;
        match name.to_string().as_str() {
            "WrittenOrder" => Ok(Self::WrittenOrder),
            "DeltaFirst" => Ok(Self::DeltaFirst),
            _ => Err(syn::Error::new_spanned(name, "expected WrittenOrder or DeltaFirst")),
        }
    }
}
impl ToTokens for DriverPolicy {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        tokens.extend(match self {
            Self::WrittenOrder => quote!(WrittenOrder),
            Self::DeltaFirst => quote!(DeltaFirst),
        });
    }
}
pub mod kw {
    syn::custom_keyword!(incremental);
    syn::custom_keyword!(scheme);
    syn::custom_keyword!(seminaive_covering);
    syn::custom_keyword!(driver);
    syn::custom_keyword!(delta);
    syn::custom_keyword!(variant);
    syn::custom_keyword!(seed);
    syn::custom_keyword!(order);
    syn::custom_keyword!(authored);
    syn::custom_keyword!(steps);
    syn::custom_keyword!(smallest);
    syn::custom_keyword!(known);
    syn::custom_keyword!(admit);
    syn::custom_keyword!(at);
    syn::custom_keyword!(level);
    syn::custom_keyword!(factor);
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub strata: strata::Program,
    pub variants: Vec<Variant>,
    pub deltas: Vec<Delta>,
    /// Upstream driver policy, recorded even when rule advice overrides it.
    pub driver: DriverPolicy,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub rule: usize,
    pub delta: Option<usize>,
    /// Source-body positions in execution order; variable dependencies must hold.
    pub order: Vec<usize>,
    /// The order is authored advice, not a driver policy: the hole's CQ plan
    /// keeps it as an explicit atom order instead of choosing its own.
    pub authored: bool,
    /// Explicit CQ steps, referring to original rule-body occurrences.
    pub steps: Vec<AdviceStep>,
    /// Exact Physical intersection sites, in original occurrence numbering.
    pub smallest: Vec<Vec<usize>>,
    /// Authored admission placement advice for this version (FK-Known in Fork).
    pub known: Option<Known>,
    /// Formal rule DL-FactorRoot: the delta root is read grouped by its key
    /// columns (`factored_root`); recorded only where that split exists.
    pub factor: bool,
    pub query: Query,
}

/// Formal rule DL-FactorRoot: a delta variant whose first read is its changing
/// occurrence splits that read's columns into J, whose arguments anything else
/// in the query constrains or reads, then P, distinct bare variables read only
/// as whole head arguments. Every row of a J group reaches the same suffix, so
/// the suffix may run once per group and the head take each row's P. Returns
/// the columns J ++ P (each in column order), or `None` unless both are nonempty.
pub fn factored_root(variant: &Variant) -> Option<Vec<usize>> {
    let delta = variant.delta?;
    if variant.order.first() != Some(&delta) || variant.query.group.is_some() {
        return None;
    }
    let Some(BodyItem::Positive { atom }) = variant.query.body.first() else {
        return None;
    };
    fn count(tokens: TokenStream, counts: &mut BTreeMap<String, usize>) {
        for token in tokens {
            match token {
                proc_macro2::TokenTree::Ident(id) => *counts.entry(symbol_name(&id)).or_default() += 1,
                proc_macro2::TokenTree::Group(group) => count(group.stream(), counts),
                _ => {}
            }
        }
    }
    let mut counts = BTreeMap::new();
    count(variant.query.to_token_stream(), &mut counts);
    let mut head = BTreeMap::<String, usize>::new();
    for argument in variant.query.head.args.iter() {
        if let Some(id) = cq_syntax::rust::variable(argument) {
            *head.entry(symbol_name(id)).or_default() += 1;
        }
    }
    let (mut keys, mut payload) = (Vec::new(), Vec::new());
    for (column, argument) in atom.args.iter().enumerate() {
        let head_only = cq_syntax::rust::variable(argument).is_some_and(|id| {
            let name = symbol_name(id);
            let reads = head.get(&name).copied().unwrap_or(0);
            reads > 0 && counts.get(&name) == Some(&(reads + 1))
        });
        if head_only { payload.push(column) } else { keys.push(column) }
    }
    (!keys.is_empty() && !payload.is_empty()).then(|| {
        keys.extend(payload);
        keys
    })
}

/// Record DL-FactorRoot on every delta variant that admits it.
pub fn factor_roots(program: &mut Program) {
    for variant in &mut program.variants {
        variant.factor = factored_root(variant).is_some();
    }
}

/// Authored ADM-InPlan advice: `known(admit)` pins admission-time discharge of
/// the committed anti-join; `known(at(level k))` pins it in the hole plan,
/// immediately after the k-th positive read (1-based).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known {
    Admit,
    At(usize),
}
impl Parse for Known {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.peek(kw::admit) {
            input.parse::<kw::admit>()?;
            return Ok(Self::Admit);
        }
        input.parse::<kw::at>()?;
        let content;
        syn::parenthesized!(content in input);
        content.parse::<kw::level>()?;
        let level = number(&content)?;
        if !content.is_empty() {
            return Err(content.error("expected at(level k)"));
        }
        if level == 0 {
            return Err(input.error("known(at(level k)) counts positive reads from 1"));
        }
        Ok(Self::At(level))
    }
}
impl ToTokens for Known {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        tokens.extend(match self {
            Self::Admit => quote!(admit),
            Self::At(level) => {
                let level = syn::Index::from(*level);
                quote!(at(level #level))
            }
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdviceStep {
    pub occurrence: usize,
    pub columns: Option<Vec<Ident>>,
}
impl Parse for AdviceStep {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let occurrence = number(input)?;
        let columns = if input.peek(syn::token::Paren) {
            let columns;
            syn::parenthesized!(columns in input);
            Some(
                columns
                    .parse_terminated(Ident::parse, Token![,])?
                    .into_iter()
                    .collect(),
            )
        } else {
            None
        };
        Ok(Self {
            occurrence,
            columns,
        })
    }
}
impl ToTokens for AdviceStep {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        let occurrence = syn::Index::from(self.occurrence);
        let columns = self.columns.as_ref().map(|columns| quote!((#(#columns),*)));
        tokens.extend(quote!(#occurrence #columns));
    }
}
/// A fresh delta relation inheriting the named IDB's ordered columns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delta {
    pub relation: Ident,
    pub name: Ident,
}
fn number(input: ParseStream<'_>) -> syn::Result<usize> {
    input.parse::<syn::LitInt>()?.base10_parse()
}
impl Parse for Program {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let strata: strata::Program = input.parse()?;
        input.parse::<kw::incremental>()?;
        let body;
        syn::braced!(body in input);
        body.parse::<kw::scheme>()?;
        body.parse::<kw::seminaive_covering>()?;
        body.parse::<Token![;]>()?;
        let driver = if body.peek(kw::driver) {
            body.parse::<kw::driver>()?;
            let driver = body.parse()?;
            body.parse::<Token![;]>()?;
            driver
        } else {
            DriverPolicy::WrittenOrder
        };
        let mut deltas = Vec::new();
        while body.peek(kw::delta) {
            body.parse::<kw::delta>()?;
            let relation = body.parse()?;
            body.parse::<Token![=]>()?;
            let name = body.parse()?;
            body.parse::<Token![;]>()?;
            deltas.push(Delta { relation, name });
        }
        let mut variants = Vec::new();
        while !body.is_empty() {
            body.parse::<kw::variant>()?;
            let rule = number(&body)?;
            let delta = if body.peek(kw::seed) {
                body.parse::<kw::seed>()?;
                None
            } else {
                body.parse::<kw::delta>()?;
                Some(number(&body)?)
            };
            let order = if body.peek(kw::order) {
                body.parse::<kw::order>()?;
                let positions;
                syn::bracketed!(positions in body);
                positions
                    .parse_terminated(syn::LitInt::parse, Token![,])?
                    .iter()
                    .map(syn::LitInt::base10_parse)
                    .collect::<syn::Result<Vec<_>>>()?
            } else {
                (0..strata
                    .source
                    .rules
                    .get(rule)
                    .map_or(0, |query| query.body.len()))
                    .collect()
            };
            let authored = body.peek(kw::authored);
            if authored {
                body.parse::<kw::authored>()?;
            }
            let steps = if body.peek(kw::steps) {
                body.parse::<kw::steps>()?;
                let steps;
                syn::bracketed!(steps in body);
                steps
                    .parse_terminated(AdviceStep::parse, Token![,])?
                    .into_iter()
                    .collect()
            } else {
                Vec::new()
            };
            let mut smallest = Vec::new();
            while body.peek(kw::smallest) {
                body.parse::<kw::smallest>()?;
                let site;
                syn::parenthesized!(site in body);
                smallest.push(
                    site.parse_terminated(number, Token![,])?
                        .into_iter()
                        .collect(),
                );
            }
            let known = if body.peek(kw::known) {
                body.parse::<kw::known>()?;
                let known;
                syn::parenthesized!(known in body);
                let parsed = known.parse()?;
                if !known.is_empty() {
                    return Err(known.error("expected known(admit) or known(at(level k))"));
                }
                Some(parsed)
            } else {
                None
            };
            let factor = body.peek(kw::factor);
            if factor {
                body.parse::<kw::factor>()?;
            }
            let query;
            syn::braced!(query in body);
            variants.push(Variant {
                rule,
                delta,
                order,
                authored,
                steps,
                smallest,
                known,
                factor,
                query: query.parse()?,
            });
            if !query.is_empty() {
                return Err(query.error("unexpected variant text"));
            }
        }
        Ok(Self {
            strata,
            variants,
            deltas,
            driver,
        })
    }
}
impl ToTokens for Program {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        let strata = &self.strata;
        let variants = &self.variants;
        let deltas = &self.deltas;
        let driver = self.driver;
        let variants = variants.iter().map(|v| {
            let rule = syn::LitInt::new(&v.rule.to_string(), proc_macro2::Span::call_site());
            let query = &v.query;
            let kind = v
                .delta
                .map(|p| {
                    let p = syn::LitInt::new(&p.to_string(), proc_macro2::Span::call_site());
                    quote!(delta #p)
                })
                .unwrap_or(quote!(seed));
            let order = v.order.iter().map(|position| {
                syn::LitInt::new(&position.to_string(), proc_macro2::Span::call_site())
            });
            let authored = v.authored.then(|| quote!(authored));
            let steps = (!v.steps.is_empty()).then(|| {
                let steps = &v.steps;
                quote!(steps [#(#steps),*])
            });
            let smallest = v.smallest.iter().map(|site| {
                let site = site.iter().map(|&i| syn::Index::from(i));
                quote!(smallest(#(#site),*))
            });
            let known = v.known.map(|known| quote!(known(#known)));
            let factor = v.factor.then(|| quote!(factor));
            quote!(variant #rule #kind order [#(#order),*] #authored #steps #(#smallest)* #known #factor { #query })
        });
        let deltas = deltas.iter().map(|d| {
            let Delta { relation, name } = d;
            quote!(delta #relation = #name;)
        });
        tokens.extend(
            quote!(#strata incremental { scheme seminaive_covering; driver #driver; #(#deltas)* #(#variants)* }),
        );
    }
}
/// Check the permutation; `QueryChecker` separately checks its body's dependencies.
pub fn variant_order<'a>(query: &Query, order: &'a [usize]) -> syn::Result<&'a [usize]> {
    let length = query.body.len();
    ensure(
        order.len() == length
            && order.iter().copied().collect::<BTreeSet<_>>() == (0..length).collect(),
        query,
        "variant order must cover every source occurrence exactly once",
    )?;
    Ok(order)
}
/// Formal rule DL-Delta: check variant erasure and coverage of changing positions.
fn check_variants(program: &Program, analysis: &Analysis) -> syn::Result<()> {
    let p = &program.strata.source;
    let variants = &program.variants;
    let mut seen = BTreeSet::new();
    let mut declarations = p.declarations.clone();
    for delta in &program.deltas {
        let mut declaration =
            p.declarations[analysis.positions[&symbol_name(&delta.relation)]].clone();
        declaration.name = delta.name.clone();
        declarations.push(declaration);
    }
    let mut checker = QueryChecker::new(p, &declarations);
    for v in variants {
        ensure(v.rule < p.rules.len(), p, "invalid variant rule index")?;
        seen.insert((v.rule, v.delta));
        let positions = &analysis.changing_positions[v.rule];
        ensure(
            match v.delta {
                Some(i) => positions.contains(&i),
                None => positions.is_empty(),
            },
            p,
            "incorrect seed/delta classification",
        )?;
        // Check complete declared schemas and CQ scope independently of erasure.
        checker.check(&v.query)?;
        let order = variant_order(&p.rules[v.rule], &v.order)?;
        // Formal rule DL-StepAdvice: advice is occurrence metadata, never a
        // replacement for the checked semi-naive cover or its erased query.
        ensure(
            v.authored || (v.steps.is_empty() && v.smallest.is_empty()),
            p,
            "step advice requires an authored variant",
        )?;
        for occurrence in v
            .steps
            .iter()
            .map(|step| step.occurrence)
            .chain(v.smallest.iter().flatten().copied())
        {
            ensure(
                matches!(
                    p.rules[v.rule].body.get(occurrence),
                    Some(BodyItem::Positive { .. })
                ),
                p,
                "step advice names no source positive occurrence",
            )?;
        }
        for site in &v.smallest {
            ensure(
                site.len() >= 2 && site.iter().collect::<BTreeSet<_>>().len() == site.len(),
                p,
                "smallest requires distinct positive occurrences",
            )?;
        }
        if let Some(Known::At(level)) = v.known {
            let reads = p.rules[v.rule]
                .body
                .iter()
                .filter(|item| matches!(item, BodyItem::Positive { .. }))
                .count();
            ensure(
                (1..=reads).contains(&level),
                p,
                "known(at(level k)) names no positive read of the rule",
            )?;
        }
        ensure(
            !v.factor || factored_root(v).is_some(),
            &v.query,
            "factor names a variant without a key-factored delta root",
        )?;
        ensure(
            v.query.body.len() == order.len(),
            &v.query,
            "variant changed body coverage",
        )?;
        let mut erased = v.query.clone();
        if let Some(i) = v.delta {
            let original = &p.rules[v.rule].body[i];
            let BodyItem::Positive { atom: original } = original else {
                unreachable!()
            };
            let position = order
                .iter()
                .position(|&position| position == i)
                .expect("complete order");
            let Some(BodyItem::Positive { atom }) = erased.body.iter_mut().nth(position) else {
                return Err(syn::Error::new_spanned(p, "missing delta atom"));
            };
            ensure(
                atom.relation == analysis.deltas[&symbol_name(&original.relation)],
                atom.clone(),
                "delta read name changed",
            )?;
            atom.relation = original.relation.clone();
        }
        let mut body: Vec<_> = erased.body.into_iter().collect();
        let mut positions = order.to_vec();
        for target in 0..positions.len() {
            while positions[target] != target {
                let source = positions[target];
                body.swap(target, source);
                positions.swap(target, source);
            }
        }
        erased.body = body.into_iter().collect();
        let expected = &p.rules[v.rule];
        ensure(
            &erased == expected,
            &v.query,
            "variant erasure differs from the rule",
        )?;
    }
    for i in 0..p.rules.len() {
        let positions = &analysis.changing_positions[i];
        if positions.is_empty() {
            ensure(seen.contains(&(i, None)), p, "missing seed variant")?;
        }
        for position in positions {
            ensure(
                seen.contains(&(i, Some(*position))),
                p,
                "missing changing-position variant",
            )?;
        }
    }
    Ok(())
}
#[derive(Clone, Debug)]
pub struct Analysis {
    pub graph: Graph,
    pub positions: BTreeMap<String, usize>,
    pub dependencies: Vec<(usize, usize, bool)>,
    pub components: Vec<Vec<usize>>,
    pub component: Vec<Option<usize>>,
    pub changing_positions: Vec<Vec<usize>>,
    pub deltas: BTreeMap<String, Ident>,
}
pub mod contract {
    use super::*;
    pub fn check(program: &Program) -> syn::Result<Analysis> {
        let strata::Analysis {
            graph,
            positions,
            dependencies,
            components,
            component,
            changing_positions,
        } = strata::contract::check(&program.strata)?;
        let p = &program.strata.source;
        let mut deltas = BTreeMap::new();
        let mut fresh = Fresh::new(p);
        for delta in &program.deltas {
            let index = graph.index(&delta.relation)?;
            ensure(
                p.declarations[index].value.is_none(),
                &delta.relation,
                "delta declarations must name IDB relations",
            )?;
            ensure(
                deltas
                    .insert(symbol_name(&delta.relation), delta.name.clone())
                    .is_none(),
                &delta.relation,
                "duplicate delta declaration for relation",
            )?;
            ensure(
                fresh.reserve(&delta.name),
                &delta.name,
                "delta relation name must be fresh in the complete source",
            )?;
        }
        for declaration in &p.declarations {
            ensure(
                declaration.value.is_some() || deltas.contains_key(&symbol_name(&declaration.name)),
                declaration,
                "missing IDB delta declaration",
            )?;
        }
        let analysis = Analysis {
            graph,
            positions,
            dependencies,
            components,
            component,
            changing_positions,
            deltas,
        };
        check_variants(program, &analysis)?;
        Ok(analysis)
    }
}
/// Preserve the immediate Strata program while independently admitting decisions.
pub fn check_rewrite(source: &Program, target: &Program) -> syn::Result<()> {
    contract::check(source)?;
    contract::check(target)?;
    check_rewrite_admitted(source, target)
}
// The stage runner has already checked both language contracts.
fn check_rewrite_admitted(source: &Program, target: &Program) -> syn::Result<()> {
    ensure(
        source.strata == target.strata,
        target,
        "incremental rewrite changed the strata program",
    )
}
/// The rewrite callback assumes `cq_stage::run` checked both contracts.
/// Standalone callers must use the public free [`check_rewrite`] function.
impl cq_stage::Language for Program {
    fn check(&self) -> syn::Result<()> {
        contract::check(self).map(|_| ())
    }
    fn check_rewrite(source: &Self, target: &Self) -> syn::Result<()> {
        check_rewrite_admitted(source, target)
    }
}
