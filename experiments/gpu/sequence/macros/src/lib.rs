//! Named pipeline adapters for the checked GPU Sequence compiler.

use proc_macro::TokenStream;
use cq_lang_structures::{Program as Structures, physical::Program as Physical};
use cq_lang_sequence::Program as Sequence;

fn no_arguments(arguments: proc_macro2::TokenStream) -> syn::Result<()> {
    if arguments.is_empty() {
        Ok(())
    } else {
        Err(syn::Error::new_spanned(
            arguments,
            "GPU Sequence passes accept no arguments; record decisions in decompose",
        ))
    }
}

/// Explicit catalog capabilities, using the Sequence `CodecToken` fields.
struct CodecDeclarations(Vec<cq_lang_sequence::CodecToken>);

impl syn::parse::Parse for CodecDeclarations {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        fn name(input: syn::parse::ParseStream<'_>, expected: &str) -> syn::Result<()> {
            let actual: syn::Ident = input.parse()?;
            if actual == expected {
                Ok(())
            } else {
                Err(syn::Error::new(
                    actual.span(),
                    format!("expected `{expected}`"),
                ))
            }
        }
        let mut tokens = Vec::new();
        if input.is_empty() {
            return Ok(Self(tokens));
        }
        name(input, "codecs")?;
        let declarations;
        syn::bracketed!(declarations in input);
        while !declarations.is_empty() {
            name(&declarations, "CodecToken")?;
            let fields;
            syn::braced!(fields in declarations);
            name(&fields, "codec_id")?;
            fields.parse::<syn::Token![:]>()?;
            let variant: syn::Ident = fields.parse()?;
            let codec_id = if variant == "Some" {
                let id;
                syn::parenthesized!(id in fields);
                let value = id.parse::<syn::LitInt>()?.base10_parse::<u32>()?;
                if !id.is_empty() {
                    return Err(id.error("expected one codec id"));
                }
                Some(cq_lang_structures::provider::CodecId(value))
            } else if variant == "None" {
                None
            } else {
                return Err(syn::Error::new(
                    variant.span(),
                    "expected `Some(integer)` or `None`",
                ));
            };
            fields.parse::<syn::Token![,]>()?;
            name(&fields, "codec")?;
            fields.parse::<syn::Token![:]>()?;
            let variant: syn::Ident = fields.parse()?;
            let codec = if variant == "Some" {
                let ty;
                syn::parenthesized!(ty in fields);
                let codec = ty.parse::<syn::Type>()?;
                if !ty.is_empty() {
                    return Err(ty.error("expected one codec type"));
                }
                Some(codec)
            } else if variant == "None" {
                None
            } else {
                return Err(syn::Error::new(
                    variant.span(),
                    "expected `Some(Type)` or `None`",
                ));
            };
            fields.parse::<syn::Token![,]>()?;
            name(&fields, "ordered")?;
            fields.parse::<syn::Token![:]>()?;
            let ordered = fields.parse::<syn::LitBool>()?.value;
            fields.parse::<syn::Token![,]>()?;
            name(&fields, "levels")?;
            fields.parse::<syn::Token![:]>()?;
            let paths;
            syn::bracketed!(paths in fields);
            let mut levels = Vec::new();
            while !paths.is_empty() {
                let path;
                syn::bracketed!(path in paths);
                levels.push(
                    path.parse_terminated(|input| input.parse::<syn::Ident>(), syn::Token![,])?
                        .into_iter()
                        .map(|part| part.to_string())
                        .collect(),
                );
                if !paths.is_empty() {
                    paths.parse::<syn::Token![,]>()?;
                }
            }
            if !fields.is_empty() {
                fields.parse::<syn::Token![,]>()?;
            }
            if !fields.is_empty() {
                return Err(fields.error("unexpected CodecToken field"));
            }
            tokens.push(cq_lang_sequence::CodecToken {
                codec_id,
                codec,
                ordered,
                levels,
            });
            if !declarations.is_empty() {
                declarations.parse::<syn::Token![,]>()?;
            }
        }
        Ok(Self(tokens))
    }
}

/// Keep GPU scheduling in Sequence rather than inheriting CPU batch decisions.
#[proc_macro]
pub fn stage(input: TokenStream) -> TokenStream {
    cq_stage::Structures::<Physical, Structures>::rewrite(input.into(), |physical: &Physical, source: &Structures, arguments| {
        no_arguments(arguments)?;
        let target = cq_gpu_sequence_core::bind_structures(physical, source)?;
        let analysis = cq_lang_structures::contract::check(physical, &target)?;
        cq_gpu_sequence_core::check_structures(physical, &target, &analysis)?;
        Ok((physical.clone(), target))
    })
    .into()
}

/// Decompose a checked authored traversal without automatic relational replanning.
#[proc_macro]
pub fn decompose(input: TokenStream) -> TokenStream {
    expand_decompose(input.into()).into()
}

fn expand_decompose(input: proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    cq_stage::Sequence::<Physical, Structures, Sequence>::rewrite(input, |physical: &Physical, structures: &Structures, source: &Sequence, arguments| {
        let declarations = syn::parse2::<CodecDeclarations>(arguments)?;
        let mut catalog = cq_gpu_sequence_core::catalog();
        catalog.codecs.extend(declarations.0);
        let source = cq_gpu_sequence_core::runs::record_representation(physical, structures, source)?;
        let target =
            cq_gpu_sequence_core::plan::decompose(physical, structures, &source, &cq_gpu_sequence_core::machine(), &catalog)?;
        Ok((target.physical, target.structures, target.program))
    })
}

/// The checked Sequence stack and its GPU refinement advice (ST-Refine).
type Refined = cq_stage::Refinement<cq_lang_gpu::Base, cq_lang_gpu::Program>;

/// Record GPU-ReservePrevious: `output(reserve_previous)` sets the Sequence
/// output to `reserve` and refines it to seed capacity from the arena's last
/// validated count. Explicit advice, never a default planner selection.
/// Formal rule GPU-OutputAdvice: the base output rewrite is checked; the refinement records `reserve_previous`.
#[proc_macro]
pub fn output(input: TokenStream) -> TokenStream {
    Refined::rewrite(input.into(), |base: &cq_lang_gpu::Base, refinement: &cq_lang_gpu::Program, arguments| {
        let protocol: syn::Ident = syn::parse2(arguments)?;
        if protocol != "reserve_previous" {
            return Err(syn::Error::new_spanned(protocol, "expected output(reserve_previous)"));
        }
        let sequence = cq_sequence_plan::rewrites::output(&base.physical, &base.structures, &base.sequence, quote::quote!(reserve))?;
        let base = cq_lang_gpu::Base::new(base.physical.clone(), base.structures.clone(), sequence);
        Ok((base, cq_lang_gpu::Program { previous: true, ..refinement.clone() }))
    })
    .into()
}

/// Record the root partition policy (GPU-RootSpread): `roots(spread)` sizes
/// every fold-free dispatch's root tiles at launch from the resident block
/// count, never above the declared tile. Rows, their order within a part and
/// support are unchanged.
/// Formal rule GPU-RootsAdvice: the base stack is unchanged; the refinement records `roots spread`.
#[proc_macro]
pub fn roots(input: TokenStream) -> TokenStream {
    Refined::rewrite(input.into(), |base: &cq_lang_gpu::Base, refinement: &cq_lang_gpu::Program, arguments| {
        let policy: syn::Ident = syn::parse2(arguments)?;
        if policy != "spread" {
            return Err(syn::Error::new_spanned(policy, "expected roots(spread)"));
        }
        let base = cq_lang_gpu::Base::new(base.physical.clone(), base.structures.clone(), base.sequence.clone());
        Ok((base, cq_lang_gpu::Program { roots: cq_lang_gpu::Roots::Spread, ..refinement.clone() }))
    })
    .into()
}

/// Check the authored grades and their GPU refinement against the GPU
/// machine without choosing grades.
#[proc_macro]
pub fn machine_grade(input: TokenStream) -> TokenStream {
    Refined::rewrite(input.into(), |base: &cq_lang_gpu::Base, refinement: &cq_lang_gpu::Program, arguments| {
        no_arguments(arguments)?;
        let source = cq_gpu_sequence_core::runs::record_representation(&base.physical, &base.structures, &base.sequence)?;
        cq_gpu_sequence_core::check_grading(&base.physical, &base.structures, &source, refinement)?;
        Ok((cq_lang_gpu::Base::new(base.physical.clone(), base.structures.clone(), source), refinement.clone()))
    })
    .into()
}

/// Translate a checked, explicitly graded Sequence program to CUDA.
#[proc_macro]
pub fn translate(input: TokenStream) -> TokenStream {
    Refined::pass::<syn::Expr>(input.into(), |base: &cq_lang_gpu::Base, refinement: &cq_lang_gpu::Program, arguments| {
        no_arguments(arguments)?;
        let (physical, structures) = (&base.physical, &base.structures);
        let source = cq_gpu_sequence_core::runs::record_representation(physical, structures, &base.sequence)?;
        let analysis = cq_gpu_sequence_core::check_grading(physical, structures, &source, refinement)?;
        cq_gpu_sequence_core::translate(physical, structures, &source, &analysis)
    })
    .into()
}

use cq_gpu_sequence_core::{ArenaMode, DatalogRule};

struct ArenaArgument {
    rule: Option<DatalogRule>,
    /// GPU-FactorRoot: `factor;` marks a hole whose plan factors its delta root.
    factor: bool,
    /// GPU-LevelSplit / GPU-OutputSplit: `split;` marks a hole whose
    /// first-level and terminal expansions are split over the grid.
    split: bool,
    /// GPU-ExpansionShare: `unshared;` marks a hole whose dispatch keeps no
    /// expansion pool.
    unshared: bool,
    /// Frontier pass count: `frontier;` = 2, `frontier(N);` = N.
    frontier: Option<u32>,
    mode: ArenaMode,
    arena: syn::Expr,
}

impl syn::parse::Parse for ArenaArgument {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        mod keyword {
            syn::custom_keyword!(factor);
            syn::custom_keyword!(split);
            syn::custom_keyword!(unshared);
            syn::custom_keyword!(frontier);
            syn::custom_keyword!(head);
            syn::custom_keyword!(private);
            syn::custom_keyword!(datalog_rule);
        }
        let rule = if input.peek(keyword::datalog_rule) && input.peek2(syn::token::Paren) && input.peek3(syn::Token![;]) {
            input.parse::<keyword::datalog_rule>()?;
            let content;
            syn::parenthesized!(content in input);
            let rule = content.parse()?;
            input.parse::<syn::Token![;]>()?;
            Some(rule)
        } else {
            None
        };
        let factor = input.peek(keyword::factor) && input.peek2(syn::Token![;]);
        if factor {
            input.parse::<keyword::factor>()?;
            input.parse::<syn::Token![;]>()?;
        }
        let split = input.peek(keyword::split) && input.peek2(syn::Token![;]);
        if split {
            input.parse::<keyword::split>()?;
            input.parse::<syn::Token![;]>()?;
        }
        let unshared = input.peek(keyword::unshared) && input.peek2(syn::Token![;]);
        if unshared {
            input.parse::<keyword::unshared>()?;
            input.parse::<syn::Token![;]>()?;
        }
        let fork = input.fork();
        let passes = (|| -> syn::Result<u32> {
            fork.parse::<keyword::frontier>()?;
            let passes = if fork.peek(syn::token::Paren) {
                let content;
                syn::parenthesized!(content in fork);
                let passes = content.parse::<syn::LitInt>()?.base10_parse()?;
                if !content.is_empty() {
                    return Err(content.error("expected one pass count"));
                }
                passes
            } else {
                2
            };
            fork.parse::<syn::Token![;]>()?;
            Ok(passes)
        })();
        let frontier = passes.ok();
        if frontier.is_some() {
            use syn::parse::discouraged::Speculative;
            input.advance_to(&fork);
        }
        let mode = if input.peek(keyword::head) && input.peek2(syn::Token![;]) {
            input.parse::<keyword::head>()?;
            input.parse::<syn::Token![;]>()?;
            ArenaMode::Head
        } else if input.peek(keyword::private) && input.peek2(syn::Token![;]) {
            input.parse::<keyword::private>()?;
            input.parse::<syn::Token![;]>()?;
            ArenaMode::Private
        } else {
            ArenaMode::Batch
        };
        // A Datalog origin changes legality, never the frontier or result ABI.
        Ok(Self { rule, factor, split, unshared, frontier, mode, arena: input.parse()? })
    }
}

/// Publish raw candidate rows into the explicitly supplied mutable arena.
///
/// Use `translate_arena(&mut arena)` as the terminal pipeline pass. The
/// recorded output protocol still controls counting and capacity retries.
/// `translate_arena(head; &mut arena)` requests grouped append and returns
/// `Option<CandidateBatch>`: `None` for append, `Some` for legacy publication.
/// `translate_arena(private; &mut arena)` returns `None` for a parked private
/// lease, `Some` for a ready batch (including a closed gate).
/// Prefix with `factor;` (after any `datalog_rule(…);` origin, before any
/// frontier prefix) for a hole whose plan factors its delta root (GPU-FactorRoot),
/// then `split;` for a hole whose first-level and terminal expansions are split
/// over the grid (GPU-LevelSplit, GPU-OutputSplit), then `unshared;` for a
/// hole whose dispatch keeps no expansion pool (GPU-ExpansionShare); a
/// frontier terminal keeps its descriptor pools and cannot be unshared.
/// Prefix any arena terminal with `frontier;` (two passes) or `frontier(N);`
/// to require checked N-pass expansion. An ineligible terminal is an error,
/// not a scheduling fallback.
#[proc_macro]
pub fn translate_arena(input: TokenStream) -> TokenStream {
    Refined::pass::<syn::Expr>(input.into(), |base: &cq_lang_gpu::Base, refinement: &cq_lang_gpu::Program, arguments| {
        let (physical, structures, source) = (&base.physical, &base.structures, &base.sequence);
        if arguments.is_empty() {
            return Err(syn::Error::new(
                proc_macro2::Span::call_site(),
                "GPU Sequence translate_arena requires an explicit arena expression",
            ));
        }
        let ArenaArgument { rule, factor, split, unshared, frontier, mode, arena } = syn::parse2(arguments)?;
        if unshared && frontier.is_some() {
            return Err(syn::Error::new(proc_macro2::Span::call_site(), "GPU-FrontierResume keeps its descriptor pools: a frontier terminal cannot be unshared"));
        }
        let translate = || {
            let source = cq_gpu_sequence_core::runs::record_representation(physical, structures, source)?;
            let mut analysis = cq_gpu_sequence_core::check_grading(physical, structures, &source, refinement)?;
            if let Some(passes) = frontier {
                cq_lang_gpu::request_frontier(&source, &mut analysis, passes)?;
            }
            cq_gpu_sequence_core::translate_arena_mode(physical, structures, &source, analysis, &arena, mode, rule.as_ref(), factor, split, unshared)
        };
        translate().map_err(|err| match &rule {
            Some(rule) => rule.diagnostic(err),
            None => err,
        })
    })
    .into()
}

/// Bind declared native run inputs before lowering Structures to Sequence.
#[proc_macro]
pub fn bind_runs(input: TokenStream) -> TokenStream {
    cq_stage::Structures::<Physical, Structures>::rewrite(input.into(), |physical: &Physical, source: &Structures, arguments| {
        no_arguments(arguments)?;
        let target = cq_gpu_sequence_core::runs::bind(physical, source)?;
        Ok((physical.clone(), target))
    })
    .into()
}

/// Select device providers from the GPU catalog for every computed structure
/// (filtered supports, built indexes, key sets) that `bind_runs` did not bind
/// to a declared run input. Bound runs already match a catalog token.
/// Catalog selection checks the retention correspondence itself: unsupported
/// host indexes may become explicit retained builds, rather than preserving
/// the Physical tree required by an ordinary Structures rewrite.
#[proc_macro]
pub fn select_catalog(input: TokenStream) -> TokenStream {
    cq_stage::Structures::<Physical, Structures>::pass::<cq_stage::Structures<Physical, Structures>>(
        input.into(),
        |physical: &Physical, source: &Structures, arguments| {
            no_arguments(arguments)?;
            let (physical, structures) = cq_sequence_plan::select_from_catalog(physical, source, &cq_gpu_sequence_core::catalog())?;
            Ok(cq_stage::Structures::new(physical, structures))
        },
    )
    .into()
}

/// Expose literal atom arguments as checked guards before provider selection.
#[proc_macro]
pub fn capture_constants(input: TokenStream) -> TokenStream {
    cq_stage::rewrite::<cq_lang_structures::physical::Program>(input.into(), |source, arguments| {
        no_arguments(arguments)?;
        cq_gpu_sequence_core::constants::compile(source)
    })
    .into()
}

#[cfg(test)]
mod tests {
    include!("../../tests/support/stack.rs");
    use super::*;
    use cq_lang_structures::provider::CodecId;
    use quote::quote;

    #[test]
    fn rule_origin_precedes_frontier_and_publication_abi() {
        let request: ArenaArgument = syn::parse_quote!(
            datalog_rule("Seed@seed", encoded [(inputs.0, Symbol, Codec, inputs.1)]);
            factor; frontier(3); private; &mut arena
        );
        assert!(request.rule.is_some());
        assert!(request.factor);
        assert_eq!(request.frontier, Some(3));
        assert_eq!(request.mode, ArenaMode::Private);
        let ordinary: ArenaArgument = syn::parse_quote!(datalog_rule("an arena expression"));
        assert!(ordinary.rule.is_none());
    }

    #[test]
    fn arena_modes_require_a_marker_and_an_expression() {
        for (bare, marked, mode) in [
            (quote!(head), quote!(head; &mut *arena), ArenaMode::Head),
            (quote!(private), quote!(private; &mut *arena), ArenaMode::Private),
        ] {
            assert_eq!(syn::parse2::<ArenaArgument>(bare).unwrap().mode, ArenaMode::Batch);
            let marked = syn::parse2::<ArenaArgument>(marked).unwrap();
            assert_eq!(marked.mode, mode);
            assert_eq!(marked.arena, syn::parse_quote!(&mut *arena));
        }
        for invalid in [quote!(head;), quote!(private;), quote!(other; &mut arena),
                        quote!(head; private; arena), quote!(private; head; arena)] {
            assert!(syn::parse2::<ArenaArgument>(invalid).is_err());
        }
    }

    #[test]
    fn frontier_precedes_the_optional_mode_and_requires_an_arena() {
        let bare: ArenaArgument = syn::parse_quote!(frontier);
        assert!(bare.frontier.is_none());
        assert_eq!(bare.mode, ArenaMode::Batch);
        let ordinary: ArenaArgument = syn::parse_quote!(frontier; head);
        assert_eq!(ordinary.frontier, Some(2));
        assert_eq!(ordinary.mode, ArenaMode::Batch);
        assert_eq!(ordinary.arena, syn::parse_quote!(head));
        for (tokens, mode) in [
            (quote!(frontier; head; &mut arena), ArenaMode::Head),
            (quote!(frontier; private; &mut arena), ArenaMode::Private),
        ] {
            let marked = syn::parse2::<ArenaArgument>(tokens).unwrap();
            assert_eq!(marked.frontier, Some(2));
            assert_eq!(marked.mode, mode);
            assert_eq!(marked.arena, syn::parse_quote!(&mut arena));
        }
        let three = syn::parse2::<ArenaArgument>(quote!(frontier(3); head; &mut arena)).unwrap();
        assert_eq!((three.frontier, three.mode), (Some(3), ArenaMode::Head));
        let call: ArenaArgument = syn::parse_quote!(frontier(3));
        assert!(call.frontier.is_none());
        for invalid in [quote!(frontier;), quote!(frontier; head;), quote!(frontier; private;),
                        quote!(head; frontier; arena), quote!(private; frontier; arena),
                        quote!(frontier; frontier; arena), quote!(frontier(3);)] {
            assert!(syn::parse2::<ArenaArgument>(invalid).is_err());
        }
    }

    #[test]
    fn grouped_answer_gate_is_one_checked_diagnostic_expression() {
        let Stack { mut physical, mut structures, mut program } = syn::parse_quote! {
            physical {
                relation R(k:u32) = (data);
                r = let canon rename R {k -> k};
                grouped = let group r by [k] { n:usize=count(); };
                return grouped as answer(k,n);
            }
            structures {
                providers {
                    device_columns = ::cq_gpu_runtime::DeviceColumns<_> {
                        reads [], build typed, abi columns, bounds resident_columns
                    };
                    radix_set = ::gpu_datalog_runtime::RadixLayout<
                        ::gpu_datalog_runtime::radix_run::EncodedRow, (),
                        ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()
                    > { reads [distinct, resident], build inferred };
                    grouped_rows = ::cq_gpu_sequence_runtime::group::GroupedRows<_> {
                        reads [exact, range, membership], build typed
                    };
                    group_map = ::std::collections::HashMap<_, _, ::cq_storage::HashState> {
                        reads [], build typed
                    };
                }
                r host scan = @device_columns input { keys 0; columns [u32 => u32] }
                    as ::cq_gpu_runtime::DeviceColumns<'static,(u32,)> [];
                r rows = @radix_set as ::gpu_datalog_runtime::RadixLayout<
                    ::gpu_datalog_runtime::radix_run::EncodedRow, (),
                    ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()
                >;
                r canon = rows;
                grouped rows = @grouped_rows as ::cq_gpu_sequence_runtime::group::GroupedRows<_>;
                grouped group = @group_map as ::std::collections::HashMap<_, (usize,)>;
            }
            sequence {
                source = store rows r;
                feed = canon flatten tile 256 source;
                valuations = store feed;
                result = store group grouped valuations;
                output count;
            }
            graded gpu {
                source at host; feed at device.block; valuations at host; result at host;
            }
        };
        structures = cq_gpu_sequence_core::bind_structures(&physical, &structures).unwrap();
        program = cq_gpu_sequence_core::runs::record_representation(&physical, &structures, &program).unwrap();
        let machine = cq_gpu_sequence_core::machine();
        cq_gpu_sequence_core::check_grading(&physical, &structures, &program, &Default::default()).unwrap();

        // The same grouped publication reaches its continuation without a gate.
        let accepted = expand_decompose(quote!(pipeline { continuation }; #physical #structures #program));
        let accepted: syn::ExprMacro = syn::parse2(accepted).unwrap();
        assert!(accepted.mac.path.is_ident("continuation"));

        physical
            .program
            .captures
            .items
            .push(syn::parse_quote!(if (limit != 3)));
        assert!(cq_gpu_sequence_core::check_grading(&physical, &structures, &program, &Default::default()).is_err());

        // Exercise the actual decompose ABI adapter, not a printer or a copy of
        // the checker. Candidate failures must not escape as adjacent macros.
        let rejected = expand_decompose(quote!(pipeline { continuation }; #physical #structures #program));
        let expression: syn::ExprBlock = syn::parse2(rejected.clone()).unwrap();
        assert_eq!(expression.block.stmts.len(), 1);
        let syn::Stmt::Macro(diagnostic) = &expression.block.stmts[0] else {
            panic!("expected one checked diagnostic");
        };
        assert_eq!(diagnostic.mac.path.segments.last().unwrap().ident, "compile_error");
        let message: syn::LitStr = syn::parse2(diagnostic.mac.tokens.clone()).unwrap();
        assert!(!message.value().is_empty());
        syn::parse2::<syn::Expr>(quote!(Some(#rejected))).unwrap();
    }

    #[test]
    fn codec_declarations_require_explicit_identity() {
        let declarations = syn::parse2::<CodecDeclarations>(quote!(codecs [
            CodecToken {
                codec_id: Some(7),
                codec: Some(Codec),
                ordered: true,
                levels: [[host, device]],
            },
            CodecToken {
                codec_id: None,
                codec: None,
                ordered: true,
                levels: [[host]],
            },
        ]))
        .unwrap();
        assert_eq!(declarations.0[0].codec_id, Some(CodecId(7)));
        assert_eq!(declarations.0[0].codec, Some(syn::parse_quote!(Codec)));
        assert_eq!(declarations.0[1].codec_id, None);
        assert_eq!(declarations.0[1].codec, None);

        for declaration in [
            quote!(codec: Some(Codec), ordered: true, levels: [[host]]),
            quote!(codec_id: Some(4294967296), codec: Some(Codec), ordered: true, levels: [[host]]),
            quote!(codec_id: Some(7, 8), codec: Some(Codec), ordered: true, levels: [[host]]),
            quote!(codec_id: Some(CodecId(7)), codec: Some(Codec), ordered: true, levels: [[host]]),
        ] {
            assert!(
                syn::parse2::<CodecDeclarations>(quote!(
                    codecs [CodecToken { #declaration }]
                ))
                .is_err()
            );
        }
    }
}
