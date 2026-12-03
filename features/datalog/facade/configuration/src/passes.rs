//! The bodies of the default Datalog passes. The `cq_datalog::passes` proc
//! macros and [`crate::compile_round`] both call these, so each pass has one
//! body whether it runs through macro expansion or in process.
use cq_lang_datalog_incremental as incremental;
use cq_lang_datalog_source as source;
use cq_lang_datalog_strata as strata;
use proc_macro2::TokenStream;
use syn::Token;
use syn::parse::ParseStream;

mod kw {
    syn::custom_keyword!(hoist_invariants);
    syn::custom_keyword!(factor_roots);
    syn::custom_keyword!(fan_back);
    syn::custom_keyword!(driver);
    syn::custom_keyword!(plan);
}

pub fn no_arguments(arguments: TokenStream) -> syn::Result<()> {
    if arguments.is_empty() {
        Ok(())
    } else {
        Err(syn::Error::new_spanned(
            arguments,
            "this default Datalog pass accepts no arguments",
        ))
    }
}

/// The `datalog!` entry packet `arguments { hoist_invariants; }`.
pub fn invariant_arguments(input: ParseStream<'_>) -> syn::Result<bool> {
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

pub struct IncrementalArguments {
    pub hoist: bool,
    /// DL-FactorRoot: record every key-factored delta root (`factor_roots;`);
    /// `factor_roots(fan_back);` also applies DL-FanBack.
    pub factor: bool,
    pub fan_back: bool,
    pub driver: cq_datalog_incremental::DriverPolicy,
    pub plans: Vec<cq_datalog_incremental::RulePlan>,
}

pub fn incremental_arguments(input: ParseStream<'_>) -> syn::Result<IncrementalArguments> {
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

/// The `driver(..); plan(..);…` incremental packet that [`incremental_arguments`] reads back.
pub fn incremental_packet(driver: cq_datalog_incremental::DriverPolicy, plans: &[cq_datalog_incremental::RulePlan]) -> TokenStream {
    let driver = match driver {
        cq_datalog_incremental::DriverPolicy::WrittenOrder => quote::quote!(written_order),
        cq_datalog_incremental::DriverPolicy::DeltaFirst => quote::quote!(delta_first),
    };
    quote::quote!(driver(#driver); #(plan(#plans);)*)
}

/// Surface tokens → Source tokens, expanding refutable bindings explicitly.
pub fn surface_if_let(source: &TokenStream, arguments: TokenStream) -> syn::Result<TokenStream> {
    no_arguments(arguments)?;
    cq_datalog_surface_if_let::compile(source)
}

/// Source → checked ordered components.
pub fn stratify(source: &source::Program, arguments: TokenStream) -> syn::Result<strata::Program> {
    no_arguments(arguments)?;
    cq_datalog_stratify::compile(source)
}

/// Strata → Strata: DL-Specialize filtered atoms into checked views.
pub fn specialize(source: &strata::Program, arguments: TokenStream) -> syn::Result<strata::Program> {
    no_arguments(arguments)?;
    cq_datalog_specialize::compile(source)
}

/// Hoisting precedes DL-Specialize: hoist on the strata with their views
/// erased, then specialize the hoisted strata again.
pub fn hoist_invariants(source: &strata::Program) -> syn::Result<strata::Program> {
    if !source.source.specialized() {
        return cq_datalog_stratify::invariants::compile(source);
    }
    let unspecialized = strata::views::erase(source)?;
    let hoisted = cq_datalog_stratify::invariants::compile(&unspecialized)?;
    cq_datalog_specialize::compile(&hoisted)
}

/// Strata → explicit covering variants and delta declarations.
pub fn incremental(source: &strata::Program, arguments: TokenStream) -> syn::Result<incremental::Program> {
    use syn::parse::Parser;
    let arguments = incremental_arguments.parse2(arguments)?;
    let hoist = arguments.hoist || cfg!(feature = "hoist-invariants");
    let mut program = if hoist && source.source.invariants.is_empty() {
        let source = hoist_invariants(source)?;
        cq_datalog_incremental::compile_with_advice(&source, arguments.driver, &arguments.plans)?
    } else {
        cq_datalog_incremental::compile_with_advice(source, arguments.driver, &arguments.plans)?
    };
    if arguments.factor {
        incremental::factor_roots(&mut program, arguments.fan_back);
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
}
