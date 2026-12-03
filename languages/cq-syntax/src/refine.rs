//! Declaration refinements: the refinement vocabulary Σ (IF-Refine).
//!
//! ```text
//! ColumnRefinement   ::= "where" ["[" RefinementId "]"] ColumnPredicate ("," ColumnPredicate)*
//! ColumnPredicate    ::= Bound (".." | "..=") Bound | "unordered" | "eq" "(" Path ")"
//! Bound              ::= ["-"] IntegerLiteral
//! RelationRefinement ::= "where" RelationPredicate ("," RelationPredicate)*
//! RelationPredicate  ::= "key" "(" Ident,+ ")" | "degree" "(" Ident,+ ")" "<=" IntegerLiteral
//!                      | "rows" "<=" IntegerLiteral
//! ```
//!
//! A column refinement states the logical value set of the column: a range
//! over the column's integer representation (the integer itself, a `Decimal`
//! coefficient, `Date` days since the epoch), the withdrawal of its semantic
//! order, or a declared equivalence. Relation predicates bound the rows per
//! key value and the relation's cardinality. Both are input contracts that a
//! refined loader establishes; the compiler never checks them against data.
//!
//! Refinements are interned once at the declaration boundary, together with
//! the [`crate::LogicalTypeId`]: the refined logical type of a column is the
//! pair of its logical type id and its [`RefinementId`]. The logical type id
//! keeps identifying the Rust type spelling, so a refinement never changes
//! which columns share a representation. Every IR that carries declarations
//! reprints refinements verbatim; no printer reads them.
use super::*;
use syn::parse::{Parse, ParseStream};

pub mod kw {
    syn::custom_keyword!(unordered);
    syn::custom_keyword!(eq);
    syn::custom_keyword!(key);
    syn::custom_keyword!(degree);
    syn::custom_keyword!(rows);
}

/// Declaration-table identity of a column refinement spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RefinementId(pub u32);

impl Parse for RefinementId {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let content;
        syn::bracketed!(content in input);
        let value: syn::LitInt = content.parse()?;
        let id = Self(value.base10_parse()?);
        if !content.is_empty() {
            return Err(content.error("a refinement identity is one integer"));
        }
        Ok(id)
    }
}

impl quote::ToTokens for RefinementId {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        let value = syn::Index::from(self.0 as usize);
        token::Bracket::default().surround(tokens, |tokens| {
            quote::ToTokens::to_tokens(&value, tokens);
        });
    }
}

/// A signed integer literal endpoint of a range.
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct Bound {
    #[syn(optional, peek = Token![-])]
    pub minus: Option<Token![-]>,
    pub literal: syn::LitInt,
}

impl Bound {
    /// The endpoint's value; the literal's suffix is not interpreted.
    pub fn value(&self) -> syn::Result<i128> {
        let magnitude: u128 = self.literal.base10_parse()?;
        let value = if self.minus.is_some() {
            0i128.checked_sub_unsigned(magnitude)
        } else {
            i128::try_from(magnitude).ok()
        };
        value.ok_or_else(|| syn::Error::new_spanned(self, "range endpoint exceeds i128"))
    }
}

/// One column predicate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnPredicate {
    /// `lo..hi` or `lo..=hi` over the column's integer representation.
    Range {
        lo: Bound,
        limits: syn::RangeLimits,
        hi: Bound,
    },
    /// No semantic order: `<`, `min`, `max` and ranges are not meaningful.
    Unordered(kw::unordered),
    /// A declared equivalence coarser than Leibniz equality.
    Equivalence {
        eq_token: kw::eq,
        paren_token: token::Paren,
        path: syn::Path,
    },
}

impl ColumnPredicate {
    /// Whether the next tokens start a column predicate rather than the next
    /// column declaration (`name: Type`).
    fn peek(input: ParseStream<'_>) -> bool {
        input.peek(syn::LitInt)
            || input.peek(Token![-])
            || (input.peek(kw::unordered) && !input.peek2(Token![:]))
            || (input.peek(kw::eq) && input.peek2(token::Paren))
    }

    /// Whether a comma followed by a column predicate comes next.
    fn peek_more(input: ParseStream<'_>) -> bool {
        let fork = input.fork();
        fork.parse::<Token![,]>().is_ok() && Self::peek(&fork)
    }
}

impl Parse for ColumnPredicate {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.peek(kw::unordered) {
            return Ok(Self::Unordered(input.parse()?));
        }
        if input.peek(kw::eq) {
            let content;
            return Ok(Self::Equivalence {
                eq_token: input.parse()?,
                paren_token: syn::parenthesized!(content in input),
                path: {
                    let path = content.parse()?;
                    if !content.is_empty() {
                        return Err(content.error("an equivalence names one path"));
                    }
                    path
                },
            });
        }
        if !(input.peek(syn::LitInt) || input.peek(Token![-])) {
            return Err(input.error("expected a range `lo..=hi`, `unordered` or `eq(Path)`"));
        }
        Ok(Self::Range {
            lo: input.parse()?,
            limits: input.parse()?,
            hi: input.parse()?,
        })
    }
}

impl quote::ToTokens for ColumnPredicate {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        match self {
            Self::Range { lo, limits, hi } => {
                lo.to_tokens(tokens);
                limits.to_tokens(tokens);
                hi.to_tokens(tokens);
            }
            Self::Unordered(keyword) => keyword.to_tokens(tokens),
            Self::Equivalence {
                eq_token,
                paren_token,
                path,
            } => {
                eq_token.to_tokens(tokens);
                paren_token.surround(tokens, |tokens| path.to_tokens(tokens));
            }
        }
    }
}

/// `where [id] p, ..`: the refinement of one declared column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnRefinement {
    pub where_token: Token![where],
    /// Assigned once at the declaration boundary; retained by every later IR.
    pub id: Option<RefinementId>,
    pub predicates: CommaList<ColumnPredicate>,
}

impl Parse for ColumnRefinement {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let where_token = input.parse()?;
        let id = if input.peek(token::Bracket) {
            Some(input.parse()?)
        } else {
            None
        };
        let mut predicates = CommaList::new();
        predicates.push_value(input.parse()?);
        while ColumnPredicate::peek_more(input) {
            predicates.push_punct(input.parse()?);
            predicates.push_value(input.parse()?);
        }
        Ok(Self {
            where_token,
            id,
            predicates,
        })
    }
}

impl quote::ToTokens for ColumnRefinement {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        self.where_token.to_tokens(tokens);
        self.id.to_tokens(tokens);
        self.predicates.to_tokens(tokens);
    }
}

impl ColumnRefinement {
    /// The interning key: the predicate spelling, independent of the id.
    pub(crate) fn spelling(&self) -> String {
        quote::ToTokens::to_token_stream(&self.predicates).to_string()
    }

    /// The value view of this refinement (see [`ColumnSigma`]).
    pub fn sigma(&self) -> syn::Result<ColumnSigma> {
        let mut sigma = ColumnSigma {
            range: None,
            ordered: true,
        };
        for predicate in &self.predicates {
            match predicate {
                ColumnPredicate::Range { lo, limits, hi } => {
                    if sigma.range.is_some() {
                        return Err(syn::Error::new_spanned(
                            predicate,
                            "a column declares one range",
                        ));
                    }
                    let (lo, mut hi) = (lo.value()?, hi.value()?);
                    if let syn::RangeLimits::HalfOpen(_) = limits {
                        hi = hi.checked_sub(1).ok_or_else(|| {
                            syn::Error::new_spanned(predicate, "range endpoint exceeds i128")
                        })?;
                    }
                    if lo > hi {
                        return Err(syn::Error::new_spanned(
                            predicate,
                            "a declared range must not be empty",
                        ));
                    }
                    sigma.range = Some((lo, hi));
                }
                ColumnPredicate::Unordered(_) => sigma.ordered = false,
                ColumnPredicate::Equivalence { .. } => {}
            }
        }
        if sigma.range.is_some() && !sigma.ordered {
            return Err(syn::Error::new_spanned(
                &self.predicates,
                "a range uses the semantic order an `unordered` column withdraws",
            ));
        }
        Ok(sigma)
    }
}

/// One relation predicate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelationPredicate {
    /// `key(K)`: at most one row per `K` value.
    Key {
        key_token: kw::key,
        paren_token: token::Paren,
        columns: CommaList<Ident>,
    },
    /// `degree(K) <= d`: at most `d` rows per `K` value.
    Degree {
        degree_token: kw::degree,
        paren_token: token::Paren,
        columns: CommaList<Ident>,
        le_token: Token![<=],
        bound: syn::LitInt,
    },
    /// `rows <= n`: at most `n` rows.
    Rows {
        rows_token: kw::rows,
        le_token: Token![<=],
        bound: syn::LitInt,
    },
}

fn parse_columns(input: ParseStream<'_>) -> syn::Result<(token::Paren, CommaList<Ident>)> {
    let content;
    let paren = syn::parenthesized!(content in input);
    let columns = CommaList::parse_terminated(&content)?;
    if columns.is_empty() {
        return Err(content.error("a key or degree names at least one column"));
    }
    Ok((paren, columns))
}

impl Parse for RelationPredicate {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.peek(kw::key) {
            let key_token = input.parse()?;
            let (paren_token, columns) = parse_columns(input)?;
            Ok(Self::Key {
                key_token,
                paren_token,
                columns,
            })
        } else if input.peek(kw::degree) {
            let degree_token = input.parse()?;
            let (paren_token, columns) = parse_columns(input)?;
            Ok(Self::Degree {
                degree_token,
                paren_token,
                columns,
                le_token: input.parse()?,
                bound: input.parse()?,
            })
        } else if input.peek(kw::rows) {
            Ok(Self::Rows {
                rows_token: input.parse()?,
                le_token: input.parse()?,
                bound: input.parse()?,
            })
        } else {
            Err(input.error("expected `key(..)`, `degree(..) <= d` or `rows <= n`"))
        }
    }
}

impl quote::ToTokens for RelationPredicate {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        match self {
            Self::Key {
                key_token,
                paren_token,
                columns,
            } => {
                key_token.to_tokens(tokens);
                paren_token.surround(tokens, |tokens| columns.to_tokens(tokens));
            }
            Self::Degree {
                degree_token,
                paren_token,
                columns,
                le_token,
                bound,
            } => {
                degree_token.to_tokens(tokens);
                paren_token.surround(tokens, |tokens| columns.to_tokens(tokens));
                le_token.to_tokens(tokens);
                bound.to_tokens(tokens);
            }
            Self::Rows {
                rows_token,
                le_token,
                bound,
            } => {
                rows_token.to_tokens(tokens);
                le_token.to_tokens(tokens);
                bound.to_tokens(tokens);
            }
        }
    }
}

/// `where p, ..` after a relation's columns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelationRefinement {
    pub where_token: Token![where],
    pub predicates: CommaList<RelationPredicate>,
}

impl Parse for RelationRefinement {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        Ok(Self {
            where_token: input.parse()?,
            predicates: CommaList::parse_separated_nonempty(input)?,
        })
    }
}

impl quote::ToTokens for RelationRefinement {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        self.where_token.to_tokens(tokens);
        self.predicates.to_tokens(tokens);
    }
}

/// The value view of one column's refinement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnSigma {
    /// Closed `[lo, hi]` over the column's integer representation; `None` is
    /// the range of the column's type.
    pub range: Option<(i128, i128)>,
    /// `false` exactly for `unordered`.
    pub ordered: bool,
}

impl ColumnSigma {
    /// An unrefined column: its type's range and order.
    pub const UNREFINED: Self = Self {
        range: None,
        ordered: true,
    };
}

/// The value view of one relation's refinements (Σ of one declaration).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelationSigma {
    /// One entry per declared column, in declaration order.
    pub columns: Vec<ColumnSigma>,
    /// Declared keys: sorted, deduplicated 0-based column positions.
    pub keys: Vec<Vec<usize>>,
    /// Declared degree bounds `(K, d)`: at most `d` rows per `K` value.
    pub degrees: Vec<(Vec<usize>, u128)>,
    /// The tightest declared cardinality bound.
    pub rows: Option<u128>,
}

impl RelationSigma {
    /// The tightest declared bound on rows per value of the columns `among`:
    /// a key or degree whose columns are a subset of `among`; `None` if none.
    pub fn degree(&self, among: &BTreeSet<usize>) -> Option<u128> {
        let covered = |columns: &Vec<usize>| columns.iter().all(|column| among.contains(column));
        self.keys
            .iter()
            .filter(|key| covered(key))
            .map(|_| 1)
            .chain(
                self.degrees
                    .iter()
                    .filter(|(key, _)| covered(key))
                    .map(|&(_, d)| d),
            )
            .min()
    }
}

impl RelationDecl {
    /// Formal rule IF-Refine: one nonempty range per column, never with `unordered`; keys and degrees name distinct declared columns.
    /// Returns the checked value view of this declaration's refinements.
    pub fn sigma(&self) -> syn::Result<RelationSigma> {
        let columns = self
            .columns
            .iter()
            .map(|column| {
                column
                    .refinement
                    .as_ref()
                    .map_or(Ok(ColumnSigma::UNREFINED), ColumnRefinement::sigma)
            })
            .collect::<syn::Result<_>>()?;
        let mut sigma = RelationSigma {
            columns,
            keys: Vec::new(),
            degrees: Vec::new(),
            rows: None,
        };
        let positions = |names: &CommaList<Ident>| -> syn::Result<Vec<usize>> {
            let mut positions = BTreeSet::new();
            for name in names {
                let position = self
                    .columns
                    .iter()
                    .position(|column| symbol_name(&column.name) == symbol_name(name))
                    .ok_or_else(|| {
                        syn::Error::new_spanned(
                            name,
                            format!("`{}` declares no column `{name}`", self.name),
                        )
                    })?;
                if !positions.insert(position) {
                    return Err(syn::Error::new_spanned(
                        name,
                        "a key or degree names a column once",
                    ));
                }
            }
            Ok(positions.into_iter().collect())
        };
        for predicate in self
            .refinement
            .iter()
            .flat_map(|refinement| &refinement.predicates)
        {
            match predicate {
                RelationPredicate::Key { columns, .. } => {
                    let key = positions(columns)?;
                    if !sigma.keys.contains(&key) {
                        sigma.keys.push(key);
                    }
                }
                RelationPredicate::Degree { columns, bound, .. } => {
                    sigma
                        .degrees
                        .push((positions(columns)?, bound.base10_parse()?));
                }
                RelationPredicate::Rows { bound, .. } => {
                    let bound: u128 = bound.base10_parse()?;
                    sigma.rows = Some(sigma.rows.map_or(bound, |rows| rows.min(bound)));
                }
            }
        }
        Ok(sigma)
    }
}

/// Intern column refinement spellings once in this declaration table.
/// Printed ids are recorded facts and are preserved.
pub(crate) fn intern_refinements(declarations: &mut [RelationDecl]) -> syn::Result<()> {
    let refinements = || {
        declarations
            .iter()
            .flat_map(|d| &d.columns)
            .filter_map(|c| c.refinement.as_ref())
    };
    if refinements().all(|refinement| refinement.id.is_some()) {
        return Ok(());
    }
    let mut identities = BTreeMap::new();
    let mut next = 0u32;
    for refinement in refinements() {
        if let Some(id) = refinement.id {
            identities.insert(refinement.spelling(), id);
            next = next.max(id.0.checked_add(1).ok_or_else(|| {
                syn::Error::new_spanned(&refinement.predicates, "refinement ids exhausted")
            })?);
        }
    }
    for refinement in declarations
        .iter_mut()
        .flat_map(|declaration| &mut declaration.columns)
        .filter_map(|column| column.refinement.as_mut())
    {
        if refinement.id.is_none() {
            let id = match identities.entry(refinement.spelling()) {
                std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let id = RefinementId(next);
                    next = next.checked_add(1).ok_or_else(|| {
                        syn::Error::new_spanned(&refinement.predicates, "refinement ids exhausted")
                    })?;
                    *entry.insert(id)
                }
            };
            refinement.id = Some(id);
        }
    }
    Ok(())
}
