//! IO schemas preserve authored column order and opaque Rust field types.
//! They deliberately do not accept CQ programs or compiler annotations. Row
//! schemas may state the input refinements a refined loader establishes
//! (LD-Refine), spelled as in CQ declarations:
//!
//! ```text
//! Column     ::= name ":" Type ["where" Bound (".." | "..=") Bound] ["@" family]
//! Bound      ::= ["-"] IntegerLiteral
//! Relation   ::= "relation" Name "(" Column,* ")" ["where" Fact ("," Fact)*] ";"
//! Fact       ::= "key" "(" name,+ ")" | "degree" "(" name,+ ")" "<=" IntegerLiteral
//!              | "rows" "<=" IntegerLiteral
//! ```
use std::collections::BTreeSet;

use syn::{Token, ext::IdentExt, parse::Parse, punctuated::Punctuated};

mod kw {
    syn::custom_keyword!(relation);
    syn::custom_keyword!(key);
    syn::custom_keyword!(degree);
    syn::custom_keyword!(rows);
}

/// A closed range `[lo, hi]` over the column's `cq_load::IntegerView`.
pub(crate) struct Range {
    pub(crate) lo: i128,
    pub(crate) hi: i128,
}

fn bound(input: syn::parse::ParseStream<'_>) -> syn::Result<i128> {
    let negative = input.parse::<Option<Token![-]>>()?.is_some();
    let literal: syn::LitInt = input.parse()?;
    let magnitude: u128 = literal.base10_parse()?;
    let value = if negative {
        0i128.checked_sub_unsigned(magnitude)
    } else {
        i128::try_from(magnitude).ok()
    };
    value.ok_or_else(|| syn::Error::new_spanned(literal, "range endpoint exceeds i128"))
}

impl Parse for Range {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let start = input.span();
        let lo = bound(input)?;
        let limits: syn::RangeLimits = input.parse()?;
        let mut hi = bound(input)?;
        if let syn::RangeLimits::HalfOpen(_) = limits {
            hi = hi
                .checked_sub(1)
                .ok_or_else(|| syn::Error::new(start, "range endpoint exceeds i128"))?;
        }
        if lo > hi {
            return Err(syn::Error::new(start, "a declared range must not be empty"));
        }
        Ok(Self { lo, hi })
    }
}

pub(crate) struct Column {
    pub(crate) name: syn::Ident,
    pub(crate) ty: syn::Type,
    pub(crate) range: Option<Range>,
    pub(crate) family: Option<syn::Ident>,
}

impl Parse for Column {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let name = input.parse()?;
        input.parse::<Token![:]>()?;
        let ty = input.parse()?;
        let range = if input.peek(Token![where]) {
            input.parse::<Token![where]>()?;
            Some(input.parse()?)
        } else {
            None
        };
        let family = if input.peek(Token![@]) {
            input.parse::<Token![@]>()?;
            let family: syn::Ident = input.parse()?;
            if family != "bytes" && family != "plain" {
                return Err(syn::Error::new_spanned(
                    family,
                    "expected an explicit scan family: `bytes` or `plain`",
                ));
            }
            Some(family)
        } else {
            None
        };
        Ok(Self { name, ty, range, family })
    }
}

/// One relation refinement, over column names.
pub(crate) enum Fact {
    Key(Punctuated<syn::Ident, Token![,]>),
    Degree(Punctuated<syn::Ident, Token![,]>, syn::LitInt),
    Rows(syn::LitInt),
}

impl Parse for Fact {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let columns = |input: syn::parse::ParseStream<'_>| {
            let content;
            syn::parenthesized!(content in input);
            let columns = content.parse_terminated(syn::Ident::parse_any, Token![,])?;
            if columns.is_empty() {
                return Err(content.error("a key or degree names at least one column"));
            }
            Ok(columns)
        };
        if input.peek(kw::key) {
            input.parse::<kw::key>()?;
            Ok(Self::Key(columns(input)?))
        } else if input.peek(kw::degree) {
            input.parse::<kw::degree>()?;
            let columns = columns(input)?;
            input.parse::<Token![<=]>()?;
            Ok(Self::Degree(columns, input.parse()?))
        } else if input.peek(kw::rows) {
            input.parse::<kw::rows>()?;
            input.parse::<Token![<=]>()?;
            Ok(Self::Rows(input.parse()?))
        } else {
            Err(input.error("expected `key(..)`, `degree(..) <= d` or `rows <= n`"))
        }
    }
}

pub(crate) struct Declaration {
    pub(crate) name: syn::Ident,
    pub(crate) columns: Punctuated<Column, Token![,]>,
    pub(crate) facts: Punctuated<Fact, Token![,]>,
}

impl Parse for Declaration {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        input.parse::<kw::relation>()?;
        let name = input.parse()?;
        let columns;
        syn::parenthesized!(columns in input);
        let columns = columns.parse_terminated(Column::parse, Token![,])?;
        let facts = if input.peek(Token![where]) {
            input.parse::<Token![where]>()?;
            Punctuated::parse_separated_nonempty(input)?
        } else {
            Punctuated::new()
        };
        input.parse::<Token![;]>()?;
        Ok(Self { name, columns, facts })
    }
}

/// The checked refinement `Σ` of one declaration, over 0-based column
/// positions (the value view of `cq_load::Sigma`).
pub(crate) struct Sigma {
    pub(crate) ranges: Vec<(usize, i128, i128)>,
    /// Sorted, deduplicated key column positions.
    pub(crate) keys: Vec<Vec<usize>>,
    pub(crate) degrees: Vec<(Vec<usize>, u128)>,
    pub(crate) rows: Option<u128>,
}

impl Declaration {
    /// The declaration's refinement, `None` when it states none.
    pub(crate) fn sigma(&self) -> syn::Result<Option<Sigma>> {
        let ranges: Vec<_> = self
            .columns
            .iter()
            .enumerate()
            .filter_map(|(position, column)| {
                column.range.as_ref().map(|range| (position, range.lo, range.hi))
            })
            .collect();
        if ranges.is_empty() && self.facts.is_empty() {
            return Ok(None);
        }
        let positions = |names: &Punctuated<syn::Ident, Token![,]>| -> syn::Result<Vec<usize>> {
            let mut positions = BTreeSet::new();
            for name in names {
                let position = self
                    .columns
                    .iter()
                    .position(|column| column.name.unraw() == name.unraw())
                    .ok_or_else(|| {
                        syn::Error::new_spanned(
                            name,
                            format!("`{}` declares no column `{name}`", self.name),
                        )
                    })?;
                if !positions.insert(position) {
                    return Err(syn::Error::new_spanned(name, "a key or degree names a column once"));
                }
            }
            Ok(positions.into_iter().collect())
        };
        let mut sigma = Sigma { ranges, keys: Vec::new(), degrees: Vec::new(), rows: None };
        for fact in &self.facts {
            match fact {
                Fact::Key(columns) => {
                    let key = positions(columns)?;
                    if !sigma.keys.contains(&key) {
                        sigma.keys.push(key);
                    }
                }
                Fact::Degree(columns, bound) => {
                    sigma.degrees.push((positions(columns)?, bound.base10_parse()?));
                }
                Fact::Rows(bound) => {
                    let bound: u128 = bound.base10_parse()?;
                    sigma.rows = Some(sigma.rows.map_or(bound, |rows| rows.min(bound)));
                }
            }
        }
        Ok(Some(sigma))
    }
}

pub(crate) struct Declarations(pub(crate) Vec<Declaration>);

impl Parse for Declarations {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        if input.is_empty() {
            return Err(input.error("expected an IO relation declaration"));
        }
        let mut declarations = Vec::new();
        while !input.is_empty() {
            declarations.push(input.parse()?);
        }
        Ok(Self(declarations))
    }
}

pub(crate) fn check_declarations(
    declarations: &[Declaration],
    columnar: bool,
) -> syn::Result<()> {
    let mut relation_names = BTreeSet::new();
    for declaration in declarations {
        if declaration.columns.is_empty() {
            return Err(syn::Error::new_spanned(
                &declaration.name,
                format!("input relation `{}` must have positive arity", declaration.name),
            ));
        }
        let mut column_names = BTreeSet::new();
        for column in &declaration.columns {
            let name = column.name.unraw().to_string();
            if !column_names.insert(name.clone()) {
                return Err(syn::Error::new_spanned(
                    &column.name,
                    format!(
                        "input relation `{}` declares column `{name}` more than once",
                        declaration.name,
                    ),
                ));
            }
            if columnar != column.family.is_some() {
                return Err(syn::Error::new_spanned(
                    &column.name,
                    if columnar {
                        "expected an explicit scan family: `@ bytes` or `@ plain`"
                    } else {
                        "scan family annotations require a columnar loader"
                    },
                ));
            }
        }
        if columnar && (!declaration.facts.is_empty()
            || declaration.columns.iter().any(|column| column.range.is_some()))
        {
            return Err(syn::Error::new_spanned(
                &declaration.name,
                "scan tables have no refined entry point; declare refinements on a row loader",
            ));
        }
        if !relation_names.insert(declaration.name.unraw().to_string()) {
            return Err(syn::Error::new_spanned(
                &declaration.name,
                format!("input relation `{}` is declared more than once", declaration.name),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Declarations, check_declarations};
    use quote::quote;
    use syn::ext::IdentExt;

    #[test]
    fn preserves_order_raw_names_and_opaque_rust_types() {
        let declarations = syn::parse_str::<Declarations>(
            "relation r#type(z: crate::Alias, r#match: std::vec::Vec<(i64, String)>, a: [u8; 8],);",
        ).unwrap();
        check_declarations(&declarations.0, false).unwrap();
        let declaration = &declarations.0[0];
        assert_eq!(declaration.name.unraw().to_string(), "type");
        let names: Vec<_> = declaration.columns.iter()
            .map(|column| column.name.unraw().to_string()).collect();
        assert_eq!(names, ["z", "match", "a"]);
        let types: Vec<_> = declaration.columns.iter().map(|column| {
            let ty = &column.ty;
            quote!(#ty).to_string()
        }).collect();
        assert_eq!(types, ["crate :: Alias", "std :: vec :: Vec < (i64 , String) >", "[u8 ; 8]"]);
    }

    #[test]
    fn refuses_full_cq_programs_and_non_schema_syntax() {
        for source in [
            "",
            "struct Query; relation R(x: i64); relation answer(x: i64); answer(x) :- R(x);",
            "relation R(x: i64); relation answer(x: i64); answer(x) :- R(x);",
            "relation R(x: i64); struct Query;",
            "relation R(x:);",
            "relation R(x: i64)",
            "relation R(x i64);",
            "relation R(x: i64 @ packed);",
            "relation R(x: i64 where 1..=);",
            "relation R(x: i64 where unordered);",
            "relation R(x: i64) where key x;",
            "relation R(x: i64) where key();",
            "relation R(x: i64) where degree(x) < 3;",
            "relation R(x: i64) where;",
            "relation R(x: i64 where 3..=1);",
            "relation R(x: i64 where 1..1);",
        ] {
            assert!(syn::parse_str::<Declarations>(source).is_err(), "{source}");
        }
    }

    #[test]
    fn rejects_empty_duplicate_and_wrong_family_schemas() {
        for (source, columnar) in [
            ("relation R();", false),
            ("relation R(x: i64, r#x: i32);", false),
            ("relation R(x: i64); relation r#R(y: i32);", false),
            ("relation R(x: i64 @ bytes);", false),
            ("relation R(x: i64);", true),
        ] {
            let declarations = syn::parse_str::<Declarations>(source).unwrap();
            assert!(check_declarations(&declarations.0, columnar).is_err(), "{source}");
        }
    }

    #[test]
    fn refinements_resolve_to_checked_positions() {
        let declarations = syn::parse_str::<Declarations>(
            "relation R(a: i64 where -5..=5, r#b: Decimal where 0..11, c: Date)
                where key(c, r#b), degree(a) <= 7, rows <= 9, rows <= 30, key(b, c);
             relation S(x: i64);",
        ).unwrap();
        check_declarations(&declarations.0, false).unwrap();
        let sigma = declarations.0[0].sigma().unwrap().unwrap();
        assert_eq!(sigma.ranges, [(0, -5, 5), (1, 0, 10)]);
        assert_eq!(sigma.keys, [vec![1, 2]]);
        assert_eq!(sigma.degrees, [(vec![0], 7)]);
        assert_eq!(sigma.rows, Some(9));
        assert!(declarations.0[1].sigma().unwrap().is_none());
    }

    #[test]
    fn rejects_unresolved_refinements_and_refined_scan_tables() {
        for source in [
            "relation R(a: i64) where key(b);",
            "relation R(a: i64) where degree(a, r#a) <= 2;",
            "relation R(a: i64) where rows <= -1;",
        ] {
            let declarations = syn::parse_str::<Declarations>(source).unwrap();
            assert!(declarations.0[0].sigma().is_err(), "{source}");
        }
        for source in ["relation R(a: i64 where 0..=1 @ plain);", "relation R(a: i64 @ plain) where rows <= 1;"] {
            let declarations = syn::parse_str::<Declarations>(source).unwrap();
            assert!(check_declarations(&declarations.0, true).is_err(), "{source}");
        }
    }
}
