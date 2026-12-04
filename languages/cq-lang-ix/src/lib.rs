//! IX records exact index demands over RA results.
//!
//! The complete relational plan is retained unchanged. Index descriptors use
//! sorted logical headings of named RA results and record point, stream and
//! ordered demands; only a bounded RA read requests an order. Rust expressions
//! are opaque and total; index analysis preserves their recorded placement
//! without deriving relational demands from their syntax.
//!
//! Relational equality is Leibniz identity, decided by admissible column `==`.
//! Functional extensionality of shared-reference Rust inputs permits canonical
//! projection whenever free variables remain; see the premises in
//! `cq-syntax`.

//! IX preserves union/anti and block paths.
//! Anti requests membership on its exact F heading, while union streams each operand without adding an index demand.
//! Group retains the complete RA valuation domain and introduces no index demand;
//! its canonical input and key-unique output are realized by Physical.
//!
//! Core blocks denote finite sets (`denotation.tex`; a panic violates the totality premise and aborts, it is not a value): `{ B1 } | { B2 }` unions projected
//! answers; `{ B1 } else { B2 }` selects the first nonempty arm. F is the free
//! heading and I the common new interface; other binders remain branch-local.
//! Join distributes over union; fallback is `B1 union (B2 anti_F B1)`.
//! Union siblings are unordered; fallback retains its relational anti steps.
//! Only fallback construction proves union arms disjoint; literal values prove nothing.
//!
pub use cq_lang_ra as ra;

use std::collections::{BTreeMap, BTreeSet};

pub use cq_syntax::{Column, CommaList, SemicolonList, symbol_name};
mod supply;
pub use supply::{Ordered, Summary, SummaryKind, Supply, SupplyKind};
use syn::{Ident, Token, token};

pub mod kw {
    pub use cq_syntax::kw::indexes;
    syn::custom_keyword!(stream);
    syn::custom_keyword!(ordered);
    syn::custom_keyword!(summary);
    syn::custom_keyword!(min);
    syn::custom_keyword!(max);
    syn::custom_keyword!(minmax);
}

/// IX-Ordered: copy the names of the RA read into the descriptor's ordinal
/// space. No comparison outside this read can create or alter a demand.
fn ordered_supply(join: &ra::BoundedJoin, heading: &BTreeSet<String>) -> SupplyKind {
    let ordinal = |v: &Ident| {
        let v = symbol_name(v);
        heading.iter().position(|c| *c == v).expect("checked bounded field")
    };
    SupplyKind::Ordered {
        column: ordinal(&join.search.column),
        summary: join.summary.as_ref().map(|field| {
            use cq_syntax::constraint::Comparison::*;
            let lower = field.bounds.iter().any(|b| matches!(b.op, Gt(_) | Ge(_)));
            let upper = field.bounds.iter().any(|b| matches!(b.op, Lt(_) | Le(_)));
            let kind = match (lower, upper) {
                (true, true) => SummaryKind::MinMax,
                (true, false) => SummaryKind::Max,
                (false, true) => SummaryKind::Min,
                (false, false) => unreachable!("checked nonempty ordered summary"),
            };
            (ordinal(&field.column), kind)
        }),
    }
}

/// An exact RA result version and its ordered logical column ordinals.
///
/// ```text
/// IndexRequirement ::= "@" Ident "[" [Column ("," Column)* [","]] "]" Supply
/// Supply ::= "stream" | "const" | "ordered" Column ["summary" Column ("min" | "max" | "minmax")]
/// ```
///
/// The empty list denotes indexing by the unit tuple, including a Cartesian
/// join or a semijoin that tests whether its right relation is nonempty.
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct IndexRequirement {
    pub at_token: Token![@],
    pub relation: Ident,
    #[syn(bracketed)]
    pub bracket_token: token::Bracket,
    #[syn(in = bracket_token)]
    #[parse(CommaList::parse_terminated)]
    pub columns: CommaList<Column>,
    pub supply: Supply,
}

/// A named demand, followed by a semicolon.
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct IndexDefinition {
    pub name: Ident,
    pub eq_token: Token![=],
    pub requirement: IndexRequirement,
}

/// Semantic identity of an index demand; index names form a separate namespace.
pub type Signature = (String, Vec<usize>, SupplyKind);

/// The demand of one checked RA read.
#[derive(Clone, Debug)]
pub struct Demand<'a> {
    pub relation: &'a Ident,
    pub signature: Signature,
}

/// Read descriptor in the exact right result's logical coordinates.
pub fn read_demand<'a>(op: &'a ra::Operator, info: &ra::Analysis) -> Option<Demand<'a>> {
    use std::borrow::Cow;
    let (right, keys, supply) = match op {
        ra::Operator::Bounded(join) => (
            &join.right, Cow::Owned(join.key.iter().map(symbol_name).collect()),
            ordered_supply(join, &info[&symbol_name(&join.right)].heading),
        ),
        // IX-Join: increasing logical ordinals in the right heading.
        ra::Operator::NaturalJoin(join) => (
            &join.right, Cow::Borrowed(&info[&symbol_name(&join.left)].heading), SupplyKind::Stream,
        ),
        ra::Operator::Semijoin(join) => (
            &join.right, Cow::Borrowed(&info[&symbol_name(&join.left)].heading), SupplyKind::Stream,
        ),
        ra::Operator::Anti(anti) => (
            &anti.right, Cow::Owned(anti.columns.iter().map(symbol_name).collect()), SupplyKind::Stream,
        ),
        // IX-Const: column equalities and membership supply constant keys.
        ra::Operator::Select(s) => (&s.input, Cow::Owned(s.condition.point_columns()?), SupplyKind::Const),
        // IX-Other: no demand is introduced by other operators.
        _ => return None,
    };
    let columns = info[&symbol_name(right)].heading.iter().enumerate()
        .filter_map(|(i, c)| keys.contains(c).then_some(i)).collect();
    Some(Demand { relation: right, signature: (symbol_name(right), columns, supply) })
}

/// Derive exact demands in first-use order from the checked RA program.
pub fn demands<'a>(program: &'a ra::Program, info: &ra::Analysis) -> Vec<Demand<'a>> {
    let mut seen = BTreeSet::new();
    // IX-Reuse: only the first occurrence contributes a demand.
    program.plan.definitions.iter()
        .filter_map(|d| read_demand(&d.operator, info))
        .filter(|d| seen.insert(d.signature.clone()))
        .collect()
}

pub fn signature(index: &IndexRequirement) -> Signature {
    (
        symbol_name(&index.relation),
        index
            .columns
            .iter()
            .map(|column| column.index as usize)
            .collect(),
        index.supply.kind(),
    )
}

/// Associate each keyed RA read with its recorded IX requirement.
/// This checks coverage against the read itself, not the producer's first-use
/// demand traversal. The returned entries borrow the recorded supply and keys.
/// Missing requirements are an error; non-keyed reads have no entry.
pub fn read_requirements<'a>(
    program: &'a Program,
    info: &ra::Analysis,
) -> syn::Result<BTreeMap<String, &'a IndexDefinition>> {
    check_read_requirements(program, info, true)
}

/// Check in the opposite direction to demand construction: the recorded
/// ordinals must name the actual RA fields and their requested extrema.
fn matches_order(order: &Ordered, read: &ra::BoundedJoin, heading: &BTreeSet<String>) -> bool {
    use cq_syntax::constraint::Comparison::{Ge, Gt, Le, Lt};
    let names = |ordinal: &Column, field: &Ident| {
        heading.iter().nth(ordinal.index as usize).is_some_and(|name| *name == symbol_name(field))
    };
    names(&order.column, &read.search.column) && match (&order.summary, &read.summary) {
        (None, None) => true,
        (Some(s), Some(field)) => {
            let min = matches!(s.kind, SummaryKind::Min | SummaryKind::MinMax);
            let max = matches!(s.kind, SummaryKind::Max | SummaryKind::MinMax);
            names(&s.column, &field.column)
                && min == field.bounds.iter().any(|b| matches!(b.op, Lt(_) | Le(_)))
                && max == field.bounds.iter().any(|b| matches!(b.op, Gt(_) | Ge(_)))
        }
        _ => false,
    }
}

fn check_read_requirements<'a>(
    program: &'a Program,
    info: &ra::Analysis,
    complete: bool,
) -> syn::Result<BTreeMap<String, &'a IndexDefinition>> {
    use std::borrow::Cow;
    let mut reads = BTreeMap::new();
    let mut used = BTreeSet::new();
    for definition in &program.ra.plan.definitions {
        let (relation, stream_keys, condition, bounded) = match &definition.operator {
            ra::Operator::Bounded(join) => (
                &join.right,
                Some(Cow::Owned(join.key.iter().map(symbol_name).collect())),
                None,
                Some(join.as_ref()),
            ),
            ra::Operator::NaturalJoin(join) => (
                &join.right,
                Some(Cow::Borrowed(&info[&symbol_name(&join.left)].heading)),
                None,
                None,
            ),
            ra::Operator::Semijoin(join) => (
                &join.right,
                Some(Cow::Borrowed(&info[&symbol_name(&join.left)].heading)),
                None,
                None,
            ),
            ra::Operator::Anti(anti) => (
                &anti.right,
                Some(Cow::Owned(anti.columns.iter().map(symbol_name).collect())),
                None,
                None,
            ),
            ra::Operator::Select(selection) => (&selection.input, None, Some(&selection.condition), None),
            _ => continue,
        };
        let point_columns = condition.and_then(|condition| condition.point_columns());
        if stream_keys.is_none() && point_columns.is_none() {
            continue;
        }
        let heading = &info[&symbol_name(relation)].heading;
        let requirement = program.indexes.iter().find(|index| {
            let requirement = &index.requirement;
            if requirement.relation != *relation {
                return false;
            }
            let exact_key = || stream_keys.as_ref().is_some_and(|keys| {
                requirement.columns.iter().map(|column| column.index as usize)
                    .eq(heading.iter().enumerate().filter_map(|(ordinal, column)| {
                        keys.contains(column).then_some(ordinal)
                    }))
            });
            match &requirement.supply {
                Supply::Stream(_) => bounded.is_none() && exact_key(),
                Supply::Ordered(order) => exact_key() && bounded.is_some_and(|r| matches_order(order, r, heading)),
                Supply::Const(_) => point_columns.as_ref().is_some_and(|keys| {
                    requirement.columns.iter().all(|column| {
                        heading
                            .iter()
                            .nth(column.index as usize)
                            .is_some_and(|name| keys.contains(name))
                    })
                }),
            }
        });
        if let Some(index) = requirement {
            used.insert(symbol_name(&index.name));
            reads.insert(symbol_name(&definition.result), index);
        } else if complete {
            return Err(syn::Error::new_spanned(
                &definition.result,
                format!(
                    "definition `{}`: missing legal index requirement for `{relation}`",
                    definition.result
                ),
            ));
        }
    }
    for index in &program.indexes {
        if !used.contains(&symbol_name(&index.name)) {
            return Err(syn::Error::new_spanned(
                &index.name,
                format!(
                    "index `{}` is demanded by no read with this key and supply",
                    index.name
                ),
            ));
        }
    }
    Ok(reads)
}

/// A complete RA program followed by named index demands.
///
/// ```text
/// Program ::= ra::Program "indexes" "{" [IndexDefinition (";" IndexDefinition)* [";"]] "}"
/// ```
///
/// This is the parser grammar. The contract requires every definition,
/// including the last, to end with a semicolon.
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct Program {
    pub ra: ra::Program,
    pub indexes_token: crate::kw::indexes,
    #[syn(braced)]
    pub indexes_brace: token::Brace,
    #[syn(in = indexes_brace)]
    #[parse(SemicolonList::parse_terminated)]
    pub indexes: SemicolonList<IndexDefinition>,
}

pub mod contract {
    pub fn check(program: &super::Program) -> syn::Result<()> {
        super::check_indexes(program)
    }
}

/// Formal rule WF-IX: Check valid unique used descriptors; complete coverage is a pass obligation.
fn check_indexes(module: &Program) -> syn::Result<()> {
    let info = ra::contract::check(&module.ra)?;
    if !module.indexes.is_empty() && !module.indexes.trailing_punct() {
        return Err(syn::Error::new_spanned(
            module.indexes.last().unwrap(),
            format!(
                "index `{}` must end with a semicolon",
                module.indexes.last().unwrap().name
            ),
        ));
    }
    let mut indexes = BTreeMap::new();
    let mut descriptors = BTreeSet::new();
    for index in &module.indexes {
        let requirement = &index.requirement;
        let (relation, columns, supply) = signature(requirement);
        let Some(info) = info.get(&relation).map(|i| &i.heading) else {
            return Err(syn::Error::new_spanned(
                requirement,
                format!("index source `@{relation}` must name an exact RA result"),
            ));
        };
        if let Some(column) = columns.iter().find(|&&column| column >= info.len()) {
            return Err(syn::Error::new_spanned(
                requirement,
                format!(
                    "index column {column} exceeds heading arity {} of `@{relation}`",
                    info.len()
                ),
            ));
        }
        if columns.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(syn::Error::new_spanned(
                requirement,
                format!(
                    "index `{}` on `{relation}` columns must be strictly increasing logical heading ordinals",
                    index.name
                ),
            ));
        }
        if indexes.insert(symbol_name(&index.name), index).is_some() {
            return Err(syn::Error::new_spanned(
                &index.name,
                format!("duplicate index identity `{}`", index.name),
            ));
        }
        if !descriptors.insert((relation, columns, supply)) {
            return Err(syn::Error::new_spanned(
                requirement,
                format!(
                    "duplicate index descriptor `{}` for `{}`",
                    index.name, index.requirement.relation
                ),
            ));
        }
    }

    check_read_requirements(module, &info, false)?;
    Ok(())
}

/// Shared syntax used by this language.
pub use cq_syntax as syntax;

pub fn check_rewrite(source: &Program, target: &Program) -> syn::Result<()> {
    contract::check(source)?;
    contract::check(target)?;
    if source.ra != target.ra {
        return Err(syn::Error::new_spanned(&target.ra, "IX rewrite changes RA"));
    }
    Ok(())
}
impl cq_stage::Language for Program {
    fn check(&self) -> syn::Result<()> {
        contract::check(self).map(|_| ())
    }
    fn check_rewrite(source: &Self, target: &Self) -> syn::Result<()> {
        check_rewrite(source, target)
    }
}
