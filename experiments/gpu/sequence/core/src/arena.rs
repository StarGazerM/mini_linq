//! Caller-owned candidate publication for checked GPU Sequence programs.

use crate::emit::Terminal;
use cq_lang_sequence::gpu::publication::ArenaRows;
use cq_lang_sequence::{Analysis, Program};
use proc_macro2::TokenStream;
use quote::quote;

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

/// Publish a completed grouped Sequence fold directly into Datalog's packed IDB.
/// `carriers` are the device storage refinement's head columns in relation order.
pub fn translate_extrema_arena(
    physical: &cq_lang_structures::physical::Program,
    structures: &cq_lang_structures::Program,
    program: &Program,
    analysis: &Analysis,
    arena: &syn::Expr,
    carriers: &[syn::Type],
) -> syn::Result<syn::Expr> {
    crate::emit::translate_impl(physical, structures, program, analysis, Terminal::Extrema(arena, carriers))
}

/// Translate a `private; arena` terminal: return a ready batch in `Some`,
/// or park a resident terminal in the active private cut and return `None`.
pub fn translate_arena_private(
    physical: &cq_lang_structures::physical::Program,
    structures: &cq_lang_structures::Program,
    program: &Program,
    analysis: &Analysis,
    arena: &syn::Expr,
) -> syn::Result<syn::Expr> {
    crate::emit::translate_impl(physical, structures, program, analysis, Terminal::Private(arena))
}

/// Translate a `head; arena` terminal. A successful refinement appends to
/// the caller's current head and returns `None`; otherwise keep the ordinary
/// arena publication, including its empty gate, and return it in `Some`.
pub fn translate_arena_head(
    physical: &cq_lang_structures::physical::Program,
    structures: &cq_lang_structures::Program,
    program: &Program,
    mut analysis: Analysis,
    arena: &syn::Expr,
) -> syn::Result<syn::Expr> {
    let counters = std::env::var_os("CQ_EXPANSION_COUNTERS").is_some();
    let append = !counters && cq_lang_sequence::gpu::request_head_cursor(program, &mut analysis);
    let expression = crate::emit::translate_observed(
        physical, structures, program, &analysis, Terminal::Arena(arena), counters,
    )?;
    if append {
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

    pub fn extrema(fields: &[String], carriers: &[syn::Type]) -> syn::Result<Self> {
        if fields.len() != carriers.len() {
            return Err(syn::Error::new(proc_macro2::Span::call_site(), "grouped arena carrier arity mismatch"));
        }
        let columns = carriers.iter().map(crate::runs::scalar).collect::<Vec<_>>();
        let bits = quote!((0u32 #(+ #columns.bits())*));
        Ok(Self { fields: fields.to_vec(), columns, bits })
    }

    /// The segmented/global fold stores `[keys..., measures...]`. Project its
    /// live lanes into the head's relation order, retaining exact signed keys.
    pub fn publish_group(
        &self,
        group: &cq_lang_structures::syntax::algebra::Group,
        kernel: &syn::Ident,
        block_threads: u32,
        rows: &crate::rows::Rows,
    ) -> syn::Result<(TokenStream, TokenStream)> {
        use cq_lang_structures::{physical::symbol_name, syntax::algebra::AggregateKind};
        if group.aggregates.is_empty() || group.aggregates.iter().any(|a| !matches!(a.kind, AggregateKind::Min | AggregateKind::Max)) {
            return Err(syn::Error::new_spanned(group, "nonnullable Datalog groups require extrema"));
        }
        let lanes: Vec<_> = group.keys.iter().chain(group.aggregates.iter().map(|a| &a.name)).map(symbol_name).collect();
        let width = lanes.len();
        let values = self.fields.iter().map(|field| {
            let slot = lanes.iter().position(|name| name == field)
                .ok_or_else(|| syn::Error::new_spanned(group, "missing grouped arena output lane"))?;
            Ok(quote!(*values.add(__destination * #width + #slot)))
        }).collect::<syn::Result<Vec<_>>>()?;
        let write = self.write(&values);
        let threads = proc_macro2::Literal::u32_unsuffixed(block_threads);
        let parameters = vec![
            (quote::format_ident!("values"), syn::parse_quote!(*const i64)),
            (quote::format_ident!("rows"), syn::parse_quote!(usize)),
            (quote::format_ident!("__output_keys"), syn::parse_quote!(*mut u64)),
        ];
        let uses = parameters.iter().map(|(name, _)| name.to_string()).collect();
        let abi = crate::emit::CheckedKernel::lower(kernel, quote! {
            #[kernel]
            #[launch_bounds(#threads)]
            #[launch_contract(domain=1,block=(#threads,1,1))]
        }, parameters, uses, quote! {
                unsafe {
                    let mut __destination = ::cuda_device::thread::index_1d().get() as usize;
                    while __destination < rows {
                        #write
                        __destination += ::cuda_device::thread::gridDim_x() as usize * #threads;
                    }
                }
        }, rows, cq_lang_sequence::gpu::realization::Launch::InvocationOccupancy, 0)?;
        let shape = abi.prepare(quote!(::cuda_core::LaunchConfig1D::new(1, #threads, 0)));
        let prepare = abi.prepare(quote!(::cuda_core::LaunchConfig1D::new(grid, #threads, 0)));
        let call = abi.call(quote!(__cq_pool.stream()), quote!(&prepared), quote!(grid), vec![
            (quote::format_ident!("values"), quote!(values.ptr())),
            (quote::format_ident!("rows"), quote!(rows)),
            (quote::format_ident!("__output_keys"), quote!(lease.buffer().ptr())),
        ])?;
        Ok((abi.definition(), quote! {
            let (values, rows) = __cq_result.extrema_rows()?;
            let lease = __cq_arena.reserve(__cq_arena_packing, rows)?;
            if rows != 0 {
                let shape = #shape?;
                let grid = ::cq_gpu_runtime::launch_grid_for_kernel(shape.function(), rows.div_ceil(#threads), #threads, 0)?;
                let prepared = #prepare?;
                #call?;
            }
            // The pack dispatch and destruction of the fold's buffers use the same stream.
            let __cq_result = unsafe { lease.finish(rows, ::std::vec::Vec::new())? };
        }))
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
