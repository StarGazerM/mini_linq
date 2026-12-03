use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::ext::IdentExt;

use crate::schema::{Declaration, Declarations, check_declarations};

pub(crate) fn expand(input: TokenStream, interned: bool) -> TokenStream {
    syn::parse(input)
        .and_then(|declarations| generate(declarations, interned))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn generate(
    Declarations(declarations): Declarations,
    interned: bool,
) -> syn::Result<proc_macro2::TokenStream> {
    check_declarations(&declarations, false)?;
    let mut output = proc_macro2::TokenStream::new();
    let mut selectors = Vec::new();
    let mut refinements = Vec::new();
    for declaration in declarations {
        let relation = &declaration.name;
        let name = declaration.name.unraw().to_string();
        let marker = format_ident!("__MiniLinqLoad{}", name);
        let loader = format_ident!("{}Loader", name);
        selectors.push(quote!((#relation) => { #loader };));
        let types: Vec<_> = declaration
            .columns
            .iter()
            .map(|column| &column.ty)
            .collect();
        let names: Vec<_> = declaration
            .columns
            .iter()
            .map(|column| column.name.unraw().to_string())
            .collect();
        let refinement = refinement_marker(&declaration, &name, &names)?.map(|(refine, tokens)| {
            refinements.push(quote!((#relation) => { #refine };));
            tokens
        });
        let arity = types.len();
        let indices: Vec<_> = (0..arity).collect();
        let fields: Vec<_> = indices
            .iter()
            .map(|i| format_ident!("column_{i}"))
            .collect();
        let parameters: Vec<_> = indices.iter().map(|i| format_ident!("Column{i}")).collect();
        let generic_parameters = (!parameters.is_empty()).then(|| quote!(<#(#parameters),*>));
        let generic_types = (!types.is_empty()).then(|| quote!(<#(#types),*>));
        let generic_bounds =
            (!parameters.is_empty()).then(|| quote!(<#(#parameters: ::cq_load::Load),*>));
        let decode = if let Some(first) = fields.first() {
            let mut zipped = quote!(#first);
            let mut pattern = quote!(#first);
            for field in &fields[1..] {
                zipped = quote!(#zipped.zip(#field));
                pattern = quote!((#pattern, #field));
            }
            quote!(#zipped.map(|#pattern| (#(#fields,)*)).collect())
        } else {
            quote!(::std::vec![(); batch.len()])
        };
        let interned_impl = interned.then(|| {
            let interned_bounds = (!parameters.is_empty())
                .then(|| quote!(<#(#parameters: ::cq_load::InternedField),*>));
            let source_types = (!parameters.is_empty())
                .then(|| quote!(<#(<#parameters as ::cq_load::InternedField>::Source),*>));
            let tuple_indices: Vec<_> = indices.iter().map(|&i| syn::Index::from(i)).collect();
            quote! {
                impl #interned_bounds ::cq_load::InternedRelation for #marker #generic_parameters {
                    type Row = (#(#parameters,)*);
                    type Source = #marker #source_types;
                    type State = (#(<#parameters as ::cq_load::InternedField>::State,)*);
                    const KEY_COLUMNS: &'static [(&'static str, Option<::cq_load::set_manifest::KeyEncoding>)] =
                        &[#((#names, <#parameters as ::cq_load::InternedField>::KEY_ENCODING),)*];

                    fn state() -> Self::State {
                        (#(<#parameters as ::cq_load::InternedField>::State::default(),)*)
                    }

                    fn intern(
                        rows: ::std::vec::Vec<<Self::Source as ::cq_load::Relation>::Row>,
                        dictionaries: &mut ::cq_load::Dictionaries,
                    ) -> ::std::vec::Vec<Self::Row> {
                        let mut state = Self::state();
                        let mut rows: ::std::vec::Vec<_> = rows.into_iter().map(|row| (
                            #(
                                <#parameters as ::cq_load::InternedField>::encode(
                                    row.#tuple_indices, &mut state.#tuple_indices,
                                ),
                            )*
                        )).collect();
                        Self::finish(&mut rows, state, dictionaries);
                        rows
                    }

                    fn decode(
                        batch: &::cq_load::Batch<'_>,
                        state: &mut Self::State,
                    ) -> ::cq_load::Result<::std::vec::Vec<Self::Row>> {
                        #(
                            let #fields = <#parameters as ::cq_load::InternedField>::column(
                                batch, #indices, &mut state.#tuple_indices,
                            )?.into_iter();
                        )*
                        Ok(#decode)
                    }

                    fn finish(
                        rows: &mut [Self::Row],
                        mut state: Self::State,
                        dictionaries: &mut ::cq_load::Dictionaries,
                    ) {
                        #(
                            <#parameters as ::cq_load::InternedField>::finish(
                                #names, &mut state.#tuple_indices, dictionaries,
                            );
                        )*
                        for row in rows {
                            #(
                                <#parameters as ::cq_load::InternedField>::remap(
                                    &mut row.#tuple_indices, &state.#tuple_indices,
                                );
                            )*
                        }
                    }
                }
            }
        });
        let groups = (0..=arity).map(|prefix| {
            let keys = &parameters[..prefix];
            let values = &parameters[prefix..];
            let key_fields = &fields[..prefix];
            let value_fields = &fields[prefix..];
            quote! {
                impl #generic_bounds ::cq_load::Group<#prefix> for #marker #generic_parameters {
                    type Key = (#(#keys,)*);
                    type Value = (#(#values,)*);
                    fn split(row: Self::Row) -> (Self::Key, Self::Value) {
                        let (#(#fields,)*) = row;
                        ((#(#key_fields,)*), (#(#value_fields,)*))
                    }
                }
            }
        });
        output.extend(quote! {
                #[allow(non_camel_case_types)]
            pub struct #marker #generic_parameters (::core::marker::PhantomData<fn() -> (#(#parameters,)*)>);
            impl #generic_bounds ::cq_load::Relation for #marker #generic_parameters {
                type Row = (#(#parameters,)*);
                const COLUMNS: &'static [&'static str] = &[#(#names,)*];
                const KEY_COLUMNS: &'static [(&'static str, Option<::cq_load::set_manifest::KeyEncoding>)] =
                    &[#((#names, <#parameters as ::cq_load::Load>::KEY_ENCODING),)*];
                fn decode(batch: &::cq_load::Batch<'_>) -> ::cq_load::Result<::std::vec::Vec<Self::Row>> {
                    #(let #fields = batch.column::<#parameters>(#indices)?.into_iter();)*
                    Ok(#decode)
                }
            }
            #(#groups)*
            #interned_impl
            #refinement
            #[doc = "Typed CSV and Parquet readers generated from the authored relation."]
            #[allow(non_camel_case_types, private_interfaces)]
            pub type #loader = ::cq_load::Loader<#marker #generic_types>;
        });
    }
    output.extend(quote! {
        #[allow(unused_macros)]
        macro_rules! relation_loader { #(#selectors)* }
    });
    if !refinements.is_empty() {
        output.extend(quote! {
            #[allow(unused_macros)]
            macro_rules! relation_refinement { #(#refinements)* }
        });
    }
    Ok(output)
}

/// LD-Refine marker for a declaration that states refinements: the
/// `cq_load::Refinement` its refined entry points check, named by
/// `relation_refinement!(Name)`.
fn refinement_marker(
    declaration: &Declaration,
    name: &str,
    names: &[String],
) -> syn::Result<Option<(syn::Ident, proc_macro2::TokenStream)>> {
    let Some(sigma) = declaration.sigma()? else {
        return Ok(None);
    };
    let marker = format_ident!("__MiniLinqRefine{}", name);
    let types = declaration.columns.iter().map(|column| &column.ty);
    let ranges = sigma.ranges.iter().map(|&(column, lo, hi)| {
        let index = syn::Index::from(column);
        let (lo, hi) = (
            proc_macro2::Literal::i128_unsuffixed(lo),
            proc_macro2::Literal::i128_unsuffixed(hi),
        );
        quote! {
            ::cq_load::ColumnRange {
                column: #column, lo: #lo, hi: #hi,
                value: |row| ::cq_load::IntegerView::integer(&row.#index),
            }
        }
    });
    let projection = |columns: &[usize]| {
        let indices: Vec<_> = columns.iter().map(|&column| syn::Index::from(column)).collect();
        quote! {
            ::cq_load::Projection {
                columns: &[#(#columns),*],
                compare: |left, right| (#(&left.#indices,)*).cmp(&(#(&right.#indices,)*)),
            }
        }
    };
    let keys = sigma.keys.iter().map(|key| projection(key));
    let degrees = sigma.degrees.iter().map(|(columns, bound)| {
        let projection = projection(columns);
        quote!((#projection, #bound))
    });
    let rows = match sigma.rows {
        Some(rows) => quote!(::core::option::Option::Some(#rows)),
        None => quote!(::core::option::Option::None),
    };
    let tokens = quote! {
        #[allow(non_camel_case_types)]
        pub struct #marker;
        impl ::cq_load::Refinement for #marker {
            type Row = (#(#types,)*);
            const SIGMA: ::cq_load::Sigma<'static, Self::Row> = ::cq_load::Sigma {
                columns: &[#(#names,)*],
                ranges: &[#(#ranges,)*],
                keys: &[#(#keys,)*],
                degrees: &[#(#degrees,)*],
                rows: #rows,
            };
        }
    };
    Ok(Some((marker, tokens)))
}

#[cfg(test)]
mod tests {
    use super::{Declarations, generate};

    #[test]
    fn malformed_loader_schemas_return_diagnostics() {
        assert!(syn::parse_str::<Declarations>("").is_err());
        for source in [
            "relation R();",
            "relation R(a: i32, a: i64);",
            "relation R(a: i32); relation R(a: i32);",
            "relation R(a: i32 @ plain);",
            "relation R(a: i32) where key(b);",
        ] {
            for interned in [false, true] {
                let declarations = syn::parse_str::<Declarations>(source).unwrap();
                assert!(generate(declarations, interned).is_err(), "{source}");
            }
        }
    }

    #[test]
    fn only_refined_schemas_generate_their_refinement() {
        let source = "relation R(id: i64 where 1..=7, day: Date) where key(id), rows <= 7;
            relation S(id: i64);";
        let output = generate(syn::parse_str(source).unwrap(), true).unwrap();
        let file: syn::File = syn::parse2(output).unwrap();
        let refinements: Vec<_> = file.items.iter().filter_map(|item| match item {
            syn::Item::Impl(implementation)
                if implementation.trait_.as_ref().is_some_and(|(_, path, _)|
                    path.segments.last().is_some_and(|segment| segment.ident == "Refinement")) =>
            {
                let target = &implementation.self_ty;
                Some(quote::quote!(#target).to_string())
            }
            _ => None,
        }).collect();
        assert_eq!(refinements, ["__MiniLinqRefineR"]);
        let selector = file.items.iter().find_map(|item| match item {
            syn::Item::Macro(item) if item.ident.as_ref().is_some_and(|ident| ident == "relation_refinement") => {
                Some(item.mac.tokens.to_string())
            }
            _ => None,
        }).unwrap();
        assert!(selector.contains("(R) => { __MiniLinqRefineR }") && !selector.contains("(S)"), "{selector}");
        let unrefined = generate(syn::parse_str("relation S(id: i64);").unwrap(), false).unwrap().to_string();
        assert!(!unrefined.contains("relation_refinement") && !unrefined.contains("Refinement"));
    }

    #[test]
    fn interned_schema_implementation_requires_explicit_opt_in() {
        let source = "relation R(id: i64, text: String);";
        let plain = generate(syn::parse_str::<Declarations>(source).unwrap(), false).unwrap();
        let interned = generate(syn::parse_str::<Declarations>(source).unwrap(), true).unwrap();
        let plain: syn::File = syn::parse2(plain).unwrap();
        let mut interned: syn::File = syn::parse2(interned).unwrap();
        let before = interned.items.len();
        interned.items.retain(|item| {
            !matches!(
                item,
                syn::Item::Impl(implementation)
                    if implementation.trait_.as_ref().is_some_and(|(_, path, _)|
                        path.segments.last().is_some_and(|segment|
                            segment.ident == "InternedRelation"))
            )
        });
        assert_eq!(before, interned.items.len() + 1);
        assert_eq!(
            quote::quote!(#plain).to_string(),
            quote::quote!(#interned).to_string()
        );
    }

    #[test]
    fn verified_key_metadata_uses_field_traits_and_authored_column_order() {
        let source = "relation R(r#type: UserAlias, value: crate::Custom);";
        let output = generate(syn::parse_str(source).unwrap(), true).unwrap();
        let file: syn::File = syn::parse2(output).unwrap();
        for (relation_trait, field_trait) in [
            ("Relation", quote::quote!(::cq_load::Load)),
            ("InternedRelation", quote::quote!(::cq_load::InternedField)),
        ] {
            let implementation = file.items.iter().find_map(|item| match item {
                syn::Item::Impl(implementation)
                    if implementation.trait_.as_ref().is_some_and(|(_, path, _)|
                        path.segments.last().is_some_and(|segment|
                            segment.ident == relation_trait)) => Some(implementation),
                _ => None,
            }).unwrap();
            let metadata = implementation.items.iter().find_map(|item| match item {
                syn::ImplItem::Const(item) if item.ident == "KEY_COLUMNS" => Some(&item.expr),
                _ => None,
            }).unwrap();
            assert_eq!(
                quote::quote!(#metadata).to_string(),
                quote::quote!(&[
                    ("type", <Column0 as #field_trait>::KEY_ENCODING),
                    ("value", <Column1 as #field_trait>::KEY_ENCODING),
                ]).to_string(),
            );
        }
    }
}
