//! Caller-owned candidate publication for checked GPU Sequence programs.

use crate::emit::Terminal;
use cq_lang_sequence::gpu::publication::ArenaRows;
use cq_lang_sequence::{Analysis, Program};
use proc_macro2::TokenStream;
use quote::quote;

#[derive(Debug, PartialEq, Eq)]
pub enum ArenaMode {
    Batch,
    Head,
    Private,
    /// GPU-CountedLaunch (R11Stage6 §3a): a capturable head writer whose root
    /// count and output bag are device records bound to the arena.
    Counted,
}

/// Translate a raw candidate terminal into caller-owned arena storage.
///
/// The arena expression is evaluated once and mutably borrowed. Intermediate
/// publications retain their recorded protocols; terminal canon, folds, groups,
/// and host-only publications require a separate supported publication boundary.
// Formal rule GPU-Arena: Publish the recorded raw-candidate arena encoding into a retained caller-owned lease.
pub fn translate_arena(
    physical: &cq_lang_structures::physical::Program,
    structures: &cq_lang_structures::Program,
    program: &Program,
    analysis: &Analysis,
    arena: &syn::Expr,
) -> syn::Result<syn::Expr> {
    crate::emit::translate_impl(physical, structures, program, analysis, Terminal::Arena(arena))
}

/// Standalone Sequence private publication.
pub fn translate_arena_private(
    physical: &cq_lang_structures::physical::Program,
    structures: &cq_lang_structures::Program,
    program: &Program,
    analysis: &Analysis,
    arena: &syn::Expr,
) -> syn::Result<syn::Expr> {
    crate::emit::translate_impl(physical, structures, program, analysis, Terminal::Private(arena))
}

/// Standalone Sequence grouped head publication.
pub fn translate_arena_head(
    physical: &cq_lang_structures::physical::Program,
    structures: &cq_lang_structures::Program,
    program: &Program,
    analysis: Analysis,
    arena: &syn::Expr,
) -> syn::Result<syn::Expr> {
    translate_arena_mode(physical, structures, program, analysis, arena, ArenaMode::Head, None)
}

/// Translate the selected publication ABI with its caller's placement contract.
pub fn translate_arena_mode(
    physical: &cq_lang_structures::physical::Program,
    structures: &cq_lang_structures::Program,
    program: &Program,
    mut analysis: Analysis,
    arena: &syn::Expr,
    mode: ArenaMode,
    rule: Option<&crate::DatalogRule>,
) -> syn::Result<syn::Expr> {
    // Refine the selected publication ABI before checking its realization.
    let counters = std::env::var_os("CQ_EXPANSION_COUNTERS").is_some();
    let append = matches!(mode, ArenaMode::Head | ArenaMode::Counted) && !counters
        && cq_lang_sequence::gpu::request_head_cursor(program, &mut analysis);
    if mode == ArenaMode::Counted && !append {
        return Err(syn::Error::new(proc_macro2::Span::call_site(),
            "GPU-CountedLaunch: the hole is not an append (head-cursor) writer"));
    }
    let terminal = match mode {
        ArenaMode::Private => Terminal::Private(arena),
        ArenaMode::Counted => Terminal::Counted(arena),
        ArenaMode::Batch | ArenaMode::Head => Terminal::Arena(arena),
    };
    let expression = crate::emit::translate_with_metadata(
        physical, structures, program, &analysis, terminal, counters, &Default::default(), None, rule,
    )?;
    if mode != ArenaMode::Head || append {
        Ok(expression)
    } else {
        Ok(syn::Expr::Call(syn::ExprCall {
            attrs: Vec::new(),
            func: Box::new(syn::parse_quote!(::core::option::Option::Some)),
            paren_token: Default::default(),
            args: std::iter::once(expression).collect(),
        }))
    }
}

pub(crate) struct Packing {
    fields: Vec<String>,
    columns: Vec<TokenStream>,
    pub bits: TokenStream,
}

impl Packing {
    /// Print the recorded GPU-Arena encoding; each field's width and
    /// signedness is its recorded carrier's `Scalar::COLUMN`.
    pub fn new(record: &ArenaRows) -> Self {
        let fields = record
            .columns
            .iter()
            .map(|field| field.column.clone())
            .collect();
        let columns: Vec<_> = record
            .columns
            .iter()
            .map(|field| crate::runs::scalar(&field.carrier))
            .collect();
        let bits = quote!((0u32 #(+ #columns.bits())*));
        Self {
            fields,
            columns,
            bits,
        }
    }

    /// The answer columns the packing writes, in recorded field order.
    pub fn fields(&self) -> &[String] {
        &self.fields
    }

    /// Bind the arena and make its pool the execution pool: a hole runs on its
    /// arena's stream (a DL-WaveLanes lane, or the program stream), reading
    /// inputs that share the arena pool's memory.
    pub fn setup(&self, arena: &syn::Expr) -> TokenStream {
        let columns = &self.columns;
        quote! {
            let __cq_arena = &mut (#arena);
            if !__cq_arena.pool().shares_memory(&__cq_pool) {
                return Err("GPU arena and inputs must share a pool's memory".into());
            }
            let __cq_pool = __cq_arena.pool().clone();
            let __cq_arena_packing = ::gpu_datalog_runtime::Packing::with_columns(
                &[#(#columns),*])?;
        }
    }

    /// Publish a failed answer gate without reading query inputs or launching.
    pub fn empty(&self, arena: &syn::Expr) -> TokenStream {
        let columns = &self.columns;
        quote! {{
            let __cq_arena = &mut (#arena);
            let packing = ::gpu_datalog_runtime::Packing::with_columns(&[#(#columns),*])?;
            unsafe { __cq_arena.reserve(packing, 0)?.finish(0, ::std::vec::Vec::new()) }
        }}
    }

    /// Pack one answer row; each value is a row slot or a capture kernel scalar.
    pub fn write(&self, values: &[TokenStream]) -> TokenStream {
        let bits = &self.bits;
        let parts = values.iter().zip(&self.columns)
            .map(|(value, column)| {
                quote! {
                    let width = #column.bits();
                    __shift -= width;
                    let logical_lane = (__shift / 64) as usize;
                    let lane = if __lanes <= 2 { logical_lane } else { __lanes - 1 - logical_lane };
                    let local = __shift % 64;
                    let mask = u64::MAX >> (64 - width);
                    let sign = if #column.is_signed() { 1u64 << (width - 1) } else { 0 };
                    let value = ((#value) as u64 & mask) ^ sign;
                    *__packed.add(lane) |= value << local;
                    if local != 0 && local + width > 64 {
                        let next = if __lanes <= 2 { logical_lane + 1 } else { __lanes - 2 - logical_lane };
                        *__packed.add(next) |= value >> (64 - local);
                    }
                }
            }).collect::<Vec<_>>();
        quote! {
            let __lanes = (#bits).div_ceil(64).max(1) as usize;
            let mut __shift = #bits;
            let __packed = __output_keys.add(__destination as usize * __lanes);
            for lane in 0..__lanes { *__packed.add(lane) = 0; }
            #(#parts)*
        }
    }
}
