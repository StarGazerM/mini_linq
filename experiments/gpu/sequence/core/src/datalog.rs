//! The GPU Datalog terminal carries source provenance and already encoded inputs.
//! Neither is part of standalone Sequence grading or planning.
use cq_lang_sequence::gpu::realization::{GroupInput, Realization, SourceOrigin, Step};
use cq_lang_structures::syntax::{Capture, Captures};
use syn::{Expr, Type, parse::{Parse, ParseStream}};

pub struct DatalogRule {
    origin: syn::LitStr,
    encoded: Vec<Encoded>,
}

struct Encoded {
    operand: Expr,
    logical: Type,
    codec: Type,
    code: Expr,
}

impl Parse for DatalogRule {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        mod kw { syn::custom_keyword!(encoded); }
        let origin = input.parse()?;
        input.parse::<syn::Token![,]>()?;
        input.parse::<kw::encoded>()?;
        let entries;
        syn::bracketed!(entries in input);
        let encoded = entries.parse_terminated(|input| {
            let fields;
            syn::parenthesized!(fields in input);
            let operand = fields.parse()?;
            fields.parse::<syn::Token![,]>()?;
            let logical = fields.parse()?;
            fields.parse::<syn::Token![,]>()?;
            let codec = fields.parse()?;
            fields.parse::<syn::Token![,]>()?;
            let code = fields.parse()?;
            if !fields.is_empty() { return Err(fields.error("unexpected encoded operand field")); }
            Ok(Encoded { operand, logical, codec, code })
        }, syn::Token![,])?.into_iter().collect();
        if !input.is_empty() { return Err(input.error("unexpected Datalog provenance field")); }
        Ok(Self { origin, encoded })
    }
}

impl DatalogRule {
    pub fn diagnostic(&self, error: syn::Error) -> syn::Error {
        syn::Error::new(self.origin.span(), format!("GPU Datalog {}: {error}", self.origin.value()))
    }

    /// Only records that actually invoke the host row evaluator are barriers.
    /// `Step::Host` itself emits nothing; a host-scheduled union copies device
    /// buffers, and a HostOutput packs an already available source on device.
    pub(crate) fn check_rows(&self, physical: &cq_lang_structures::physical::Program,
        analysis: &cq_lang_sequence::Analysis,
    ) -> syn::Result<()> {
        use quote::ToTokens;
        let selected: &Realization = &analysis.gpu_bindings.realization;
        let source = selected.sources.iter().find_map(|(name, source)| match &source.origin {
            SourceOrigin::Uploaded { .. } => Some(("source", name)),
            SourceOrigin::Resident { .. } | SourceOrigin::RadixRelation { .. } => None,
        });
        let site = source.or_else(|| selected.steps.iter().find_map(|(name, step)| match step {
            Step::Upload { .. } => Some(("publication", analysis.results.get(name).unwrap_or(name))),
            Step::Group(group) => match &group.input {
                GroupInput::Host { input, upload: Some(_) } => Some(("group input", input)),
                GroupInput::Host { upload: None, .. } | GroupInput::Source { .. }
                    | GroupInput::Stored { .. } | GroupInput::Canonical { .. } => None,
            },
            Step::Host | Step::HostUnion(_) | Step::GroupAlias | Step::Dispatch { .. } => None,
        }));
        if let Some((kind, name)) = site {
            let expression = physical.program.definitions.iter().find(|d|
                cq_lang_structures::physical::symbol_name(&d.name) == *name)
                .map(|d| d.operator.to_token_stream().to_string())
                .unwrap_or_else(|| name.clone());
            return Err(syn::Error::new(self.origin.span(), format!(
                "selected Sequence {kind} `{name}` requires a host row adapter for `{expression}`")));
        }
        Ok(())
    }

    /// Follow generated whole-value query bindings, not the printed spelling of
    /// a capture or its variable name. Bindings are in dependency order.
    /// The query printer binds a plain pattern by reference; either `key` or
    /// `*key` may therefore name the same logical operand. Do not strip a
    /// dereference from arbitrary user expressions (it could call Deref).
    pub(crate) fn code<'a>(&'a self, query: &Captures, operand: &Expr, logical: &Type, codec: &Type) -> syn::Result<&'a Expr> {
        fn ungroup(mut expr: &Expr) -> &Expr {
            loop { match expr {
                Expr::Group(e) => expr = &e.expr,
                Expr::Paren(e) => expr = &e.expr,
                _ => return expr,
            } }
        }
        let mut expr = ungroup(operand);
        for item in query.items.iter().rev() {
            let binder = match expr {
                Expr::Unary(e) if matches!(e.op, syn::UnOp::Deref(_)) => ungroup(&e.expr),
                _ => expr,
            };
            if let Capture::Let(binding) = item
                && let syn::Pat::Ident(pat) = &binding.pattern
                && pat.subpat.is_none() && pat.by_ref.is_none()
                && matches!(binder, Expr::Path(path) if path.qself.is_none() && path.path.is_ident(&pat.ident))
            {
                expr = ungroup(&binding.expression);
            }
        }
        self.encoded.iter().find(|e| ungroup(&e.operand) == expr && e.logical == *logical && e.codec == *codec)
            .map(|e| &e.code).ok_or_else(|| syn::Error::new_spanned(operand,
                "encoded capture lacks a matching pre-entry value at its logical type and codec"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preencoded_operand_traces_aliases_without_changing_codec() {
        let rule: DatalogRule = syn::parse_quote!("Seed@seed", encoded [(inputs.1, Symbol, Codec, saved)]);
        let query = syn::parse_quote!(capture { let key: Symbol = (inputs.1); });
        let operand = syn::parse_quote!((*key));
        assert_eq!(rule.code(&query, &operand, &syn::parse_quote!(Symbol), &syn::parse_quote!(Codec)).unwrap(), &syn::parse_quote!(saved));
        assert!(rule.code(&query, &operand, &syn::parse_quote!(Symbol), &syn::parse_quote!(OtherCodec)).is_err());
    }
}
