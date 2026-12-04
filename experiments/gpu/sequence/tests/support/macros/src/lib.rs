use proc_macro::TokenStream;
use quote::ToTokens;

include!("../../stack.rs");

/// Expand an authored checked Sequence fixture without planning decisions.
/// Authored fixtures skip the `stage` pass, so bind target Structures here.
#[proc_macro]
pub fn sequence(input: TokenStream) -> TokenStream {
    authored(input, false)
}

/// Exercise a private epoch writer over the same authored fixture, with
/// wide windows offered in one launch and resumed by other CTAs in the next.
#[proc_macro]
pub fn frontier_private(input: TokenStream) -> TokenStream {
    authored(input, true)
}

fn authored(input: TokenStream, frontier: bool) -> TokenStream {
    use syn::parse::Parser;
    let parse = |tokens: syn::parse::ParseStream<'_>| {
        let arena = if frontier {
            let arg;
            syn::parenthesized!(arg in tokens);
            Some(arg.parse::<syn::Expr>()?)
        } else { None };
        Ok((arena, tokens.parse::<Stack>()?))
    };
    let (arena, Stack { physical, structures, program }) = match parse.parse(input) {
        Ok(parsed) => parsed,
        Err(error) => return error.into_compile_error().into(),
    };
    let result = cq_gpu_sequence_core::bind_structures(&physical, &structures)
        .and_then(|structures| {
            let mut program = cq_gpu_sequence_core::runs::record_representation(&physical, &structures, &program)?;
            let mut refinement = cq_lang_gpu::Program::default();
            if frontier {
                program.sequence.output = Some(cq_lang_sequence::OutputProtocol::Reserve);
                refinement = cq_lang_gpu::Program { previous: true, roots: cq_lang_gpu::Roots::Spread };
            }
            let mut analysis = cq_gpu_sequence::check_grading(&physical, &structures, &program, &refinement)?;
            if let Some(arena) = arena {
                cq_lang_gpu::request_frontier(&program, &mut analysis, 3)?;
                return cq_gpu_sequence_core::translate_arena_private(
                    &physical, &structures, &program, &analysis, &arena);
            }
            cq_gpu_sequence::translate(&physical, &structures, &program, &analysis)
        });
    match result {
        Ok(expression) => expression.into_token_stream().into(),
        Err(error) => error.into_compile_error().into(),
    }
}

/// `sequence!` that also returns the run's graded Sequence stack as the
/// `grade` observation prints it (`realization { physical { .. } structures
/// { .. } sequence { .. } }`, facade/cq-stage/src/realization.rs), for the
/// per-run result certificates of tests/certificates.rs
/// (certify/gpu-cert/README.md). The executed expression is `sequence!`'s.
#[proc_macro]
pub fn certified_sequence(input: TokenStream) -> TokenStream {
    let Stack { physical, structures, program } = syn::parse_macro_input!(input as Stack);
    let result = cq_gpu_sequence_core::bind_structures(&physical, &structures)
        .and_then(|structures| {
            let program = cq_gpu_sequence_core::runs::record_representation(&physical, &structures, &program)?;
            let analysis = cq_gpu_sequence::check_grading(&physical, &structures, &program, &Default::default())?;
            let expression = cq_gpu_sequence::translate(&physical, &structures, &program, &analysis)?;
            let grade = quote::quote!(realization {
                physical { #physical } structures { #structures } sequence { #program }
            })
            .to_string();
            Ok(quote::quote!((#expression, #grade)))
        });
    match result {
        Ok(expression) => expression.into(),
        Err(error) => error.into_compile_error().into(),
    }
}

#[allow(dead_code)]
#[path = "../../h05_program.rs"]
mod h05_program;

#[allow(dead_code)]
#[path = "../../h05_plans.rs"]
mod h05_plans;

fn fixture(name: syn::Ident) -> syn::Result<Stack> {
    match name.to_string().as_str() {
        "A" => Ok(h05_plans::a()),
        "B" => Ok(h05_plans::b()),
        "R" => Ok(h05_plans::r()),
        _ => Err(syn::Error::new_spanned(
            name,
            "expected H05 plan A, B, or R",
        )),
    }
}

/// Lower the authored Structures choices, then use only generated scheduling.
#[proc_macro]
pub fn planned_h05(input: TokenStream) -> TokenStream {
    let name = syn::parse_macro_input!(input as syn::Ident);
    let result = (|| {
        let Stack { physical, structures, program: _ } = fixture(name)?;
        let source = cq_sequence_lowering::compile(&physical, &structures)?;
        let source = cq_gpu_sequence_core::runs::record_representation(&physical, &structures, &source)?;
        let machine = cq_gpu_sequence::machine();
        let planned = cq_gpu_sequence::plan::decompose(&physical, &structures, &source, &machine, &cq_gpu_sequence::catalog())?;
        let analysis = cq_gpu_sequence::check_grading(&planned.physical, &planned.structures, &planned.program, &Default::default())?;
        cq_gpu_sequence::translate(&planned.physical, &planned.structures, &planned.program, &analysis)
    })();
    match result {
        Ok(expression) => expression.into_token_stream().into(),
        Err(error) => error.into_compile_error().into(),
    }
}

/// Compile the same selected Physical program independently through Sequential.
#[proc_macro]
pub fn h05_physical_reference(input: TokenStream) -> TokenStream {
    let name = syn::parse_macro_input!(input as syn::Ident);
    let result = (|| {
        let authored = fixture(name)?;
        let physical = authored.physical;
        let structures = cq_structure_selection::compile(&physical)?;
        let program = cq_sequence_lowering::compile(&physical, &structures)?;
        let machine = cq_sequence_pull::machine();
        let analysis = cq_lang_sequence::check_grading(&physical, &structures, &program, &machine)?;
        cq_sequence_pull::translate(&physical, &structures, &program, &analysis)
    })();
    match result {
        Ok(expression) => expression.into_token_stream().into(),
        Err(error) => error.into_compile_error().into(),
    }
}

/// Expand the same hand-written Program checked by tests/h05.rs. The only
/// query code in the executable comes from the public Sequence translator.
#[proc_macro]
pub fn h05(input: TokenStream) -> TokenStream {
    let capacity = syn::parse_macro_input!(input as syn::LitInt);
    let result = (|| {
        let Stack { physical, structures, program } = h05_program::program_with_capacity(capacity.base10_parse()?);
        let program = cq_gpu_sequence_core::runs::record_representation(&physical, &structures, &program)?;
        let analysis = cq_gpu_sequence::check_grading(&physical, &structures, &program, &Default::default())?;
        cq_gpu_sequence::translate(&physical, &structures, &program, &analysis)
    })();
    match result {
        Ok(expression) => expression.into_token_stream().into(),
        Err(error) => error.into_compile_error().into(),
    }
}

/// Interpret the fixture's Physical program through default CPU structures and
/// Sequential lowering. This is a Physical reference, not the GPU Sequence
/// program with its resident provider types silently replaced.
#[proc_macro]
pub fn h05_sequential_physical_reference(input: TokenStream) -> TokenStream {
    let capacity = syn::parse_macro_input!(input as syn::LitInt);
    let result = (|| {
        let gpu = h05_program::program_with_capacity(capacity.base10_parse()?);
        let physical = gpu.physical;
        let structures = cq_structure_selection::compile(&physical)?;
        let program = cq_sequence_lowering::compile(&physical, &structures)?;
        let machine = cq_sequence_pull::machine();
        let analysis = cq_lang_sequence::check_grading(&physical, &structures, &program, &machine)?;
        cq_sequence_pull::translate(&physical, &structures, &program, &analysis)
    })();
    match result {
        Ok(expression) => expression.into_token_stream().into(),
        Err(error) => error.into_compile_error().into(),
    }
}

#[path = "../../run_holes.rs"]
mod run_holes;

enum Terminal {
    Arena,
    Head { frontier: bool },
}

fn arena_hole(
    name: &syn::Ident,
    output: cq_lang_sequence::OutputProtocol,
    previous: bool,
    request: Terminal,
) -> syn::Result<syn::Expr> {
    let run_holes::StructuresStack { mut physical, mut structures } = run_holes::fixture(&name.to_string());
    let normalized = cq_gpu_sequence_core::constants::compile(&physical)?;
    if normalized != physical {
        let before = cq_lang_structures::physical::contract::check(&physical)?;
        let inputs: std::collections::BTreeMap<_, _> = structures
            .structures
            .entries
            .iter()
            .filter_map(|entry| match &entry.structure {
                cq_lang_structures::Structure::Host { reader, keyed, .. }
                    if matches!(reader, cq_lang_structures::ReaderRef::Scan) =>
                {
                    Some((
                        before.hosts[&entry.name.to_string()].clone(),
                        keyed.provider.clone(),
                    ))
                }
                _ => None,
            })
            .collect();
        structures = cq_structure_selection::compile(&normalized)?;
        let after = cq_lang_structures::contract::check(&normalized, &structures)?;
        for entry in &mut structures.structures.entries {
            if let cq_lang_structures::Structure::Host { reader, keyed, .. } = &mut entry.structure
            {
                if matches!(reader, cq_lang_structures::ReaderRef::Scan) {
                    if let Some(provider) =
                        inputs.get(&after.physical.hosts[&entry.name.to_string()])
                    {
                        keyed.provider = provider.clone();
                    }
                }
            }
        }
        structures
            .structures
            .declare(&cq_gpu_sequence_core::providers::declarations())?;
        physical = normalized;
    }
    let structures = cq_gpu_sequence_core::runs::bind(&physical, &structures)?;
    let source = cq_sequence_lowering::compile(&physical, &structures)?;
    let source = cq_gpu_sequence_core::runs::record_representation(&physical, &structures, &source)?;
    let machine = cq_gpu_sequence::machine();
    let mut planned = cq_gpu_sequence::plan::decompose(&physical, &structures, &source, &machine, &cq_gpu_sequence::catalog())?;
    let terminal = planned.program.sequence.definitions.last_mut().unwrap();
    let cq_lang_sequence::Term::Store { capacity, .. } = &mut terminal.term else {
        return Err(syn::Error::new_spanned(
            name,
            "expected a planned terminal store",
        ));
    };
    if matches!(output, cq_lang_sequence::OutputProtocol::Reserve) && !previous {
        // Keep the fixed-reservation fixture deliberately under-sized so fanout
        // exercises metadata retry independently of previous-count reservation.
        *capacity = Some(1);
    }
    planned.program.sequence.output = Some(output);
    let mut refinement = cq_lang_gpu::Program { previous, ..Default::default() };
    if matches!(request, Terminal::Head { .. }) {
        // Exercise the head request with the same root selection and shared
        // expansion that a spread arena dispatch uses without the request.
        refinement.roots = cq_lang_gpu::Roots::Spread;
    }
    let mut analysis = cq_gpu_sequence::check_grading(&planned.physical, &planned.structures, &planned.program, &refinement)?;
    if let Terminal::Head { frontier } = request {
        if frontier {
            cq_lang_gpu::request_frontier(&planned.program, &mut analysis, 2)?;
        }
        return cq_gpu_sequence_core::translate_arena_head(
            &planned.physical, &planned.structures, &planned.program, analysis, &syn::parse_quote!(&mut arena),
        );
    }
    cq_gpu_sequence_core::translate_arena(
        &planned.physical,
        &planned.structures,
        &planned.program,
        &analysis,
        &syn::parse_quote!(&mut arena),
    )
}

/// Exercise the production arena pipeline with a fixed capacity-one reservation.
#[proc_macro]
pub fn planned_arena_hole(input: TokenStream) -> TokenStream {
    let name = syn::parse_macro_input!(input as syn::Ident);
    match arena_hole(&name, cq_lang_sequence::OutputProtocol::Reserve, false, Terminal::Arena) {
        Ok(expression) => expression.into_token_stream().into(),
        Err(error) => error.into_compile_error().into(),
    }
}

/// Expose the exact first-hole expansion for the acceptance source artifact.
#[proc_macro]
pub fn arena_hole_source(input: TokenStream) -> TokenStream {
    let name = syn::parse_macro_input!(input as syn::Ident);
    match arena_hole(&name, cq_lang_sequence::OutputProtocol::Reserve, false, Terminal::Arena) {
        Ok(expression) => {
            syn::LitStr::new(&expression.into_token_stream().to_string(), name.span())
                .into_token_stream()
                .into()
        }
        Err(error) => error.into_compile_error().into(),
    }
}

/// Exercise arena holes using their last validated count as the initial capacity.
#[proc_macro]
pub fn planned_arena_hole_previous(input: TokenStream) -> TokenStream {
    let name = syn::parse_macro_input!(input as syn::Ident);
    match arena_hole(&name, cq_lang_sequence::OutputProtocol::Reserve, true, Terminal::Arena) {
        Ok(expression) => expression.into_token_stream().into(),
        Err(error) => error.into_compile_error().into(),
    }
}

/// Expose the previous-count reservation expansion for source-level assertions.
#[proc_macro]
pub fn arena_hole_previous_source(input: TokenStream) -> TokenStream {
    let name = syn::parse_macro_input!(input as syn::Ident);
    match arena_hole(&name, cq_lang_sequence::OutputProtocol::Reserve, true, Terminal::Arena) {
        Ok(expression) => {
            syn::LitStr::new(&expression.into_token_stream().to_string(), name.span())
                .into_token_stream()
                .into()
        }
        Err(error) => error.into_compile_error().into(),
    }
}

/// Exercise the binding-requested terminal with the supplied output protocol.
#[proc_macro]
pub fn planned_head_hole(input: TokenStream) -> TokenStream {
    use syn::parse::Parser;
    let parse = |tokens: syn::parse::ParseStream<'_>| {
        mod kw { syn::custom_keyword!(frontier); }
        let frontier = tokens.peek(kw::frontier);
        if frontier {
            tokens.parse::<kw::frontier>()?;
            tokens.parse::<syn::Token![;]>()?;
        }
        mod previous { syn::custom_keyword!(reserve_previous); }
        let previous = tokens.peek(previous::reserve_previous);
        let output = if previous {
            tokens.parse::<previous::reserve_previous>()?;
            cq_lang_sequence::OutputProtocol::Reserve
        } else {
            tokens.parse::<cq_lang_sequence::OutputProtocol>()?
        };
        let name = tokens.parse::<syn::Ident>()?;
        arena_hole(&name, output, previous, Terminal::Head { frontier })
    };
    match parse.parse(input) {
        Ok(expression) => expression.into_token_stream().into(),
        Err(error) => error.into_compile_error().into(),
    }
}
