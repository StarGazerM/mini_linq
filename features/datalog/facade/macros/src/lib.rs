//! Thin Datalog wrappers: each pass compile owns its correspondence check.
use cq_datalog_configuration::DatalogConfiguration;
use proc_macro::TokenStream;
use syn::Token;
use syn::parse::{Parse, ParseStream};

mod kw {
    syn::custom_keyword!(pipeline);
    syn::custom_keyword!(arguments);
    syn::custom_keyword!(hoist_invariants);
    syn::custom_keyword!(factor_roots);
    syn::custom_keyword!(fan_back);
    syn::custom_keyword!(driver);
    syn::custom_keyword!(plan);
    syn::custom_keyword!(context);
}

struct Entry {
    configuration: DatalogConfiguration,
    hoist_invariants: bool,
    source: proc_macro2::TokenStream,
}
impl Parse for Entry {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let mut hoist_invariants = cfg!(feature = "hoist-invariants");
        if input.peek(kw::arguments) {
            input.parse::<kw::arguments>()?;
            let arguments;
            syn::braced!(arguments in input);
            hoist_invariants |= invariant_arguments(&arguments)?;
            input.parse::<Token![;]>()?;
        }
        let configuration = if input.peek(kw::pipeline) {
            let configuration = input.parse()?;
            if input.peek(Token![;]) {
                input.parse::<Token![;]>()?;
            }
            configuration
        } else {
            DatalogConfiguration::default()
        };
        Ok(Self {
            configuration,
            hoist_invariants,
            source: input.parse()?,
        })
    }
}

/// Expand the domain-specific literal before CQ classifies closed operands.
/// Preserve ordinary Rust literals (including explicitly suffixed f32/f64).
fn ql_literals(source: proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    use proc_macro2::{Group, TokenTree};
    fn rewrite(tokens: proc_macro2::TokenStream) -> Option<proc_macro2::TokenStream> {
        let mut out: Option<proc_macro2::TokenStream> = None;
        for (i, token) in tokens.clone().into_iter().enumerate() {
            let replacement = match &token {
                TokenTree::Literal(lit) if lit.to_string().ends_with("ql") => {
                    match syn::Lit::new(lit.clone()) {
                        syn::Lit::Float(n) if n.suffix() == "ql" => {
                            let value = syn::LitFloat::new(n.base10_digits(), n.span());
                            Some(quote::quote_spanned!(lit.span()=> ::cq_datalog::QlFloat::from_f64(#value)))
                        }
                        _ => None,
                    }
                }
                TokenTree::Group(g) => rewrite(g.stream()).map(|stream| {
                    let mut new = Group::new(g.delimiter(), stream);
                    new.set_span(g.span());
                    TokenTree::Group(new).into()
                }),
                _ => None,
            };
            if let Some(replacement) = replacement {
                out.get_or_insert_with(|| tokens.clone().into_iter().take(i).collect())
                    .extend(replacement);
            } else if let Some(out) = &mut out {
                out.extend([token]);
            }
        }
        out
    }
    rewrite(source.clone()).unwrap_or(source)
}

fn expand(input: proc_macro2::TokenStream) -> syn::Result<proc_macro2::TokenStream> {
    let mut entry: Entry = syn::parse2(input)?;
    if entry.hoist_invariants {
        let incremental = entry
            .configuration
            .incremental
            .get_or_insert_with(|| syn::parse_quote!(::cq_datalog::passes::incremental));
        incremental
            .arguments
            .extend(quote::quote!(hoist_invariants;));
    }
    let defaults = DatalogConfiguration::defaults();
    let pipeline = entry.configuration.resolve(defaults)?;
    pipeline.start(ql_literals(entry.source))
}

/// Expand surface syntax and run the named checked Datalog pipeline.
#[proc_macro]
pub fn datalog(input: TokenStream) -> TokenStream {
    expand(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn no_arguments(arguments: proc_macro2::TokenStream) -> syn::Result<()> {
    if arguments.is_empty() {
        Ok(())
    } else {
        Err(syn::Error::new_spanned(
            arguments,
            "this default Datalog pass accepts no arguments",
        ))
    }
}

fn invariant_arguments(input: ParseStream<'_>) -> syn::Result<bool> {
    let enabled = input.peek(kw::hoist_invariants);
    if enabled {
        input.parse::<kw::hoist_invariants>()?;
        input.parse::<Token![;]>()?;
    }
    if !input.is_empty() {
        return Err(input.error("expected hoist_invariants;"));
    }
    Ok(enabled)
}

struct IncrementalArguments {
    hoist: bool,
    /// DL-FactorRoot: record every key-factored delta root (`factor_roots;`);
    /// `factor_roots(fan_back);` also applies DL-FanBack.
    factor: bool,
    fan_back: bool,
    driver: cq_datalog_incremental::DriverPolicy,
    plans: Vec<cq_datalog_incremental::RulePlan>,
}


fn incremental_arguments(input: ParseStream<'_>) -> syn::Result<IncrementalArguments> {
    let mut hoist = false;
    let mut factor = false;
    let mut fan_back = false;
    let mut driver = None;
    let mut plans = Vec::new();
    while !input.is_empty() {
        if input.peek(kw::hoist_invariants) {
            input.parse::<kw::hoist_invariants>()?;
            if hoist {
                return Err(input.error("duplicate hoist_invariants"));
            }
            hoist = true;
        } else if input.peek(kw::factor_roots) {
            input.parse::<kw::factor_roots>()?;
            if factor {
                return Err(input.error("duplicate factor_roots"));
            }
            factor = true;
            if input.peek(syn::token::Paren) {
                let argument;
                syn::parenthesized!(argument in input);
                argument.parse::<kw::fan_back>()?;
                fan_back = true;
            }
        } else if input.peek(kw::driver) {
            input.parse::<kw::driver>()?;
            let argument;
            syn::parenthesized!(argument in input);
            let name: syn::Ident = argument.parse()?;
            let policy = match name.to_string().as_str() {
                "written_order" => cq_datalog_incremental::DriverPolicy::WrittenOrder,
                "delta_first" => cq_datalog_incremental::DriverPolicy::DeltaFirst,
                _ => {
                    return Err(syn::Error::new_spanned(
                        name,
                        "expected written_order or delta_first",
                    ));
                }
            };
            if !argument.is_empty() {
                return Err(argument.error("expected one driver policy"));
            }
            if driver.replace(policy).is_some() {
                return Err(input.error("duplicate driver policy"));
            }
        } else if input.peek(kw::plan) {
            input.parse::<kw::plan>()?;
            let argument;
            syn::parenthesized!(argument in input);
            plans.push(argument.parse::<cq_datalog_incremental::RulePlan>()?);
        } else {
            return Err(
                input.error("expected hoist_invariants;, factor_roots[(fan_back)];, driver(delta_first); or plan(..);")
            );
        }
        input.parse::<Token![;]>()?;
    }
    Ok(IncrementalArguments {
        hoist,
        factor,
        fan_back,
        driver: driver.unwrap_or_default(),
        plans,
    })
}

/// Surface tokens → Source tokens, expanding refutable bindings explicitly.
#[proc_macro]
pub fn surface_if_let(input: TokenStream) -> TokenStream {
    cq_stage::pass::<proc_macro2::TokenStream, proc_macro2::TokenStream>(
        input.into(),
        |source, args| {
            no_arguments(args)?;
            cq_datalog_surface_if_let::compile(source)
        },
    )
    .into()
}

/// Source → checked ordered components.
#[proc_macro]
pub fn stratify(input: TokenStream) -> TokenStream {
    cq_stage::pass::<cq_lang_datalog_source::Program, cq_lang_datalog_strata::Program>(
        input.into(),
        |source, args| {
            no_arguments(args)?;
            cq_datalog_stratify::compile(source)
        },
    )
    .into()
}

/// Strata → explicit covering variants and delta declarations.
#[proc_macro]
pub fn incremental(input: TokenStream) -> TokenStream {
    cq_stage::pass::<cq_lang_datalog_strata::Program, cq_lang_datalog_incremental::Program>(
        input.into(),
        |source, args| {
            use syn::parse::Parser;
            let arguments = incremental_arguments.parse2(args)?;
            let hoist = arguments.hoist || cfg!(feature = "hoist-invariants");
            let mut program = if hoist && source.source.invariants.is_empty() {
                let source = cq_datalog_stratify::invariants::compile(source)?;
                cq_datalog_incremental::compile_with_advice(
                    &source,
                    arguments.driver,
                    &arguments.plans,
                )?
            } else {
                cq_datalog_incremental::compile_with_advice(
                    source,
                    arguments.driver,
                    &arguments.plans,
                )?
            };
            if arguments.factor {
                cq_lang_datalog_incremental::factor_roots(&mut program, arguments.fan_back);
                // Diagnostic record of each DL-FactorRoot / DL-FanBack variant (build time).
                if let Some(path) = std::env::var_os("CQ_FACTOR_ROOTS_LOG") {
                    use quote::ToTokens;
                    use std::io::Write;
                    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                        for variant in program.variants.iter().filter(|variant| variant.factor) {
                            let label = program.strata.source.labels[variant.rule]
                                .as_ref()
                                .map_or_else(String::new, ToString::to_string);
                            let _ = writeln!(
                                file,
                                "incremental\trule={}{label}\tdelta={:?}\tfanback={}\torder={:?}\t{}",
                                variant.rule,
                                variant.delta,
                                variant.fanback,
                                variant.order,
                                variant.query.to_token_stream(),
                            );
                        }
                    }
                }
            }
            Ok(program)
        },
    )
    .into()
}

/// Incremental → explicit storage and read bindings.
#[proc_macro]
pub fn storage(input: TokenStream) -> TokenStream {
    cq_stage::pass::<cq_lang_datalog_incremental::Program, cq_lang_datalog_storage::Program>(
        input.into(),
        |source, args| {
            no_arguments(args)?;
            cq_datalog_storage::compile(source)
        },
    )
    .into()
}

/// Storage → rounds with checked CQ holes and recorded continuations.
#[proc_macro]
pub fn fork(input: TokenStream) -> TokenStream {
    cq_stage::pass::<cq_lang_datalog_storage::Program, cq_lang_datalog_round::Program>(
        input.into(),
        cq_datalog_fork::compile_with,
    )
    .into()
}

/// Checked Round → sequential Rust expression, expanding holes afterwards.
#[proc_macro]
pub fn print_rounds(input: TokenStream) -> TokenStream {
    cq_stage::pass::<cq_lang_datalog_round::Program, syn::Expr>(input.into(), |source, args| {
        no_arguments(args)?;
        cq_datalog_print_rounds::compile(source)
    })
    .into()
}

#[cfg(test)]
mod tests;

/// Resolve this invocation's selectors from carried planning tables, preserving
/// queue ordinals without reconstructing CQ occurrences from Physical.
#[proc_macro]
pub fn smallest_before(input: TokenStream) -> TokenStream {
    use quote::quote;
    use syn::parse::Parser;
    let parser = |input: ParseStream<'_>| -> syn::Result<proc_macro2::TokenStream> {
        input.parse::<kw::arguments>()?;
        let arguments;
        syn::braced!(arguments in input);
        let next: cq_stage::Invocation = arguments.parse()?;
        arguments.parse::<Token![;]>()?;
        let sites: proc_macro2::TokenStream = arguments.parse()?;
        input.parse::<Token![;]>()?;
        let context = if input.peek(kw::context) {
            input.parse::<kw::context>()?;
            let body;
            syn::braced!(body in input);
            let body: proc_macro2::TokenStream = body.parse()?;
            input.parse::<Token![;]>()?;
            quote!(context { #body };)
        } else {
            proc_macro2::TokenStream::new()
        };
        let mut pipeline: cq_stage::Pipeline = input.parse()?;
        let sites = cq_stage::planning::resolve_smallest(sites, pipeline.planning.as_ref())?;
        input.parse::<Token![;]>()?;
        let program: proc_macro2::TokenStream = input.parse()?;
        pipeline.passes.insert(0, next);
        Ok(cq_stage::rewrite::<cq_lang_physical::Program>(
            quote!(arguments { #sites }; #context #pipeline; #program),
            cq_rewrite_passes::smallest_intersections,
        ))
    };
    parser
        .parse2(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
