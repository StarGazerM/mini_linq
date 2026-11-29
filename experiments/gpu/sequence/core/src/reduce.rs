//! Collective reduction templates; the caller places these at the recorded
//! partition boundary, never at an implementation stripe boundary.
//!
//! DESIGN translator-gpu-reduce
//! Owns collective templates, not reduction placement (translator-decides-nothing, T-Gpu).
//! Source: doc/PLANNING-REDESIGN.md Architecture; doc/formal/CONFORMANCE.md GPU-FoldCompletion.
//! Consume the recorded partition boundary and completion/partial-combine facts.
//! DO NOT fold once per implementation stripe, invent extra reductions, or pick a grouping strategy.

use std::collections::BTreeSet;

use cq_lang_sequence::Monoid;
use cq_lang_sequence::gpu::realization::{Auxiliary, BlockGeometry};
use proc_macro2::TokenStream;
use quote::quote;
use syn::Ident;

pub struct Reduction {
    pub declare: TokenStream,
    pub update: TokenStream,
    pub finish: TokenStream,
}

pub fn build(
    monoid: &Monoid,
    input_slot: Option<usize>,
    output_slot: usize,
    shared_offset: usize,
    accumulator: &Ident,
) -> syn::Result<Reduction> {
    let value = match monoid {
        Monoid::Count | Monoid::Or => quote!(1i64),
        Monoid::Sum(column) => {
            let slot = input_slot.ok_or_else(|| {
                syn::Error::new_spanned(column, "T-Gpu: sum lacks a checked input column slot")
            })?;
            quote!(__row[#slot] as i64)
        }
    };
    let update = if matches!(monoid, Monoid::Or) {
        quote!(if __live { #accumulator = 1; })
    } else {
        quote! {
            if __live {
                match #accumulator.checked_add(#value) {
                    Some(__sum) => #accumulator = __sum,
                    None => ::cq_gpu_sequence_runtime::device::flag_overflow(__meta.add(2)),
                }
            }
        }
    };
    let combine = if matches!(monoid, Monoid::Or) {
        quote!(*__values.add(__tid) |= *__values.add(__tid + __stride);)
    } else {
        quote! {
            match (*__values.add(__tid)).checked_add(*__values.add(__tid + __stride)) {
                Some(__sum) => *__values.add(__tid) = __sum,
                None => ::cq_gpu_sequence_runtime::device::flag_overflow(__meta.add(2)),
            }
        }
    };
    Ok(Reduction {
        declare: quote!(let mut #accumulator = 0i64;),
        update,
        finish: quote! {
            {
                let __values = __shared.add(#shared_offset).cast::<i64>();
                *__values.add(__tid) = #accumulator;
                ::cuda_device::thread::sync_threads();
                let mut __stride = 128usize;
                while __stride != 0 {
                    if __tid < __stride { #combine }
                    ::cuda_device::thread::sync_threads();
                    __stride /= 2;
                }
                __row[#output_slot] = *__values;
                __live = __tid == 0;
                // Every lane has consumed the result before scratch reuse.
                ::cuda_device::thread::sync_threads();
            }
        },
    })
}

pub struct GroupInput {
    pub parameters: Vec<(Ident, syn::Type)>,
    pub arguments: Vec<(Ident, TokenStream)>,
    pub uses: BTreeSet<String>,
    pub load: TokenStream,
    pub columns: std::collections::BTreeMap<String, TokenStream>,
    pub length: TokenStream,
    pub tiles: Option<crate::tiles::TileLoop>,
}

/// Lower the machine instance of BE-Group at an already published canonical
/// valuation boundary. No sorting/canonicalization choices are made here.
pub fn group(
    group: &cq_lang_structures::syntax::algebra::Group,
    provider: Option<&syn::Type>,
    input_columns: &[String],
    output_columns: &[String],
    output_types: &std::collections::BTreeMap<String, syn::Type>,
    input_index: usize,
    kernel: &Ident,
    direct: Option<GroupInput>,
    codecs: &crate::runs::Codecs,
    captures: &cq_lang_structures::syntax::Captures,
    geometry: &BlockGeometry,
    dense_geometry: &BlockGeometry,
    rows: &crate::rows::Rows,
    bounds: &std::collections::BTreeMap<String, cq_lang_sequence::gpu::bindings::ColumnBounds>,
    computed_inputs: &BTreeSet<(String, usize)>,
    carriers: &std::collections::BTreeMap<String, syn::Type>,
    arena: bool,
) -> syn::Result<(TokenStream, TokenStream)> {
    let threads = proc_macro2::Literal::u32_unsuffixed(geometry.block_threads);
    let shared = proc_macro2::Literal::u32_unsuffixed(geometry.shared_bytes);
    use cq_lang_structures::{physical::symbol_name, syntax::algebra::AggregateKind};
    use quote::format_ident;
    let owner = format_ident!("__cq_canonical_{input_index}");
    let fields = format_ident!("__cq_fields_{input_index}");
    let length = direct
        .as_ref()
        .map(|input| input.length.clone())
        .unwrap_or_else(|| {
            let id = format_ident!("__cq_store_length_{input_index}");
            quote!(#id)
        });
    if let Some(key) = group
        .keys
        .iter()
        .find(|key| captures.contains(&symbol_name(key)))
    {
        return Err(syn::Error::new_spanned(
            key,
            "T-Gpu: a capture group key has no GPU realization",
        ));
    }
    let mut columns = group.keys.iter().map(symbol_name).collect::<Vec<_>>();
    let keys = columns.len();
    let domain_keys: Vec<_> = columns.iter().map(|column| {
        if matches!(bounds.get(column), Some(cq_lang_sequence::gpu::bindings::ColumnBounds::Resident { sources })
            if sources.iter().any(|source| !computed_inputs.contains(source))) {
            let carrier = &carriers[column];
            quote!(<#carrier as ::gpu_datalog_runtime::Scalar>::MAX_KEY_BITS <= 32)
        } else { quote!(false) }
    }).collect();
    let fold = match (keys, provider) {
        // The recorded provider owns frame admission. Missing measured
        // enclosures postpone that decision until the live keys are measured.
        (0, None) => quote!(::cq_gpu_sequence_runtime::group::fold),
        (0, Some(_)) => {
            return Err(syn::Error::new_spanned(
                group,
                "GPU-Group: global fold cannot carry a keyed accumulator provider",
            ));
        }
        (_, Some(provider)) => quote!(<#provider>::fold),
        (_, None) => {
            return Err(syn::Error::new_spanned(
                group,
                "GPU-Group: keyed fold lacks a recorded accumulator provider",
            ));
        }
    };
    let mut arguments = columns.iter().cloned().map(Some).collect::<Vec<_>>();
    let enclosures: Vec<_> = columns.iter().map(|key| match bounds.get(key) {
        Some(b @ cq_lang_sequence::gpu::bindings::ColumnBounds::Resident { .. }) =>
            crate::emit::packing_bounds(&cq_lang_sequence::gpu::publication::FieldBounds::Column(b.clone())),
        _ => quote!(::cq_gpu_runtime::Bounds::Empty),
    }).collect();
    let mut kinds = Vec::new();
    let mut descriptors = Vec::new();
    for aggregate in &group.aggregates {
        let kind = match aggregate.kind {
            AggregateKind::Count => 0u32,
            AggregateKind::Sum => 1,
            AggregateKind::Min => 2,
            AggregateKind::Max => 3,
        };
        kinds.push(kind);
        let ty = &aggregate.ty;
        let optional = kind >= 2;
        descriptors.push(quote!(
            ::cq_gpu_sequence_runtime::group::aggregate::<#ty, #optional>(#kind)?
        ));
        columns.push(symbol_name(&aggregate.name));
        arguments.push(if kind == 0 {
            None
        } else {
            let expression = aggregate
                .expression
                .as_ref()
                .expect("checked aggregate argument");
            Some(symbol_name(
                cq_lang_structures::syntax::rust::variable(expression).ok_or_else(|| {
                    syn::Error::new_spanned(
                        expression,
                        "GPU aggregate argument must be a normalized variable",
                    )
                })?,
            ))
        });
    }
    let width = columns.len();
    let mut params = vec![
        (format_ident!("values"), syn::parse_quote!(*mut i64)),
        (format_ident!("length"), syn::parse_quote!(usize)),
    ];
    let mut args = vec![
        (format_ident!("values"), quote!(__cq_group_values.ptr())),
        (format_ident!("length"), length.clone()),
    ];
    let mut uses = BTreeSet::from(["length".to_owned()]);
    if let Some(input) = &direct {
        params.extend(input.parameters.iter().cloned());
        args.extend(input.arguments.iter().cloned());
        uses.extend(input.uses.iter().cloned());
    }
    if width != 0 {
        uses.insert("values".to_owned());
    }
    let mut writes = Vec::new();
    let names = (0..width).map(|i| format_ident!("__arg_{i}")).collect::<Vec<_>>();
    for (column, argument) in arguments.iter().enumerate() {
        let name = &names[column];
        if let Some(argument) = argument {
            // IF-Capture: a capture argument is one host value, passed as a kernel scalar.
            if let Some((parameter, value)) = capture_argument(captures, argument, column) {
                params.push((parameter.clone(), syn::parse_quote!(i64)));
                args.push((parameter.clone(), value));
                uses.insert(parameter.to_string());
                writes.push(quote!(let #name = #parameter;));
                continue;
            }
            if let Some(input) = &direct {
                let value = input.columns.get(argument).ok_or_else(|| {
                    syn::Error::new_spanned(group, "GPU resident group argument is absent")
                })?;
                writes.push(quote!(let #name = #value as i64;));
                continue;
            }
            let field = input_columns
                .iter()
                .position(|name| name == argument)
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        group,
                        "GPU group input lacks a canonical valuation column",
                    )
                })?;
            let base = format_ident!("base_{column}");
            let shift = format_ident!("shift_{column}");
            let bits = format_ident!("bits_{column}");
            params.extend([
                (base.clone(), syn::parse_quote!(i64)),
                (shift.clone(), syn::parse_quote!(u32)),
                (bits.clone(), syn::parse_quote!(u32)),
            ]);
            args.extend([
                (base.clone(), quote!(#fields[#field].base)),
                (shift.clone(), quote!(#fields[#field].shift)),
                (bits.clone(), quote!(#fields[#field].bits)),
            ]);
            uses.extend([
                base.to_string(),
                shift.to_string(),
                bits.to_string(),
                "packed".to_owned(),
                "lanes".to_owned(),
            ]);
            let offset = crate::emit::packed_offset(
                quote!(packed),
                quote!(position),
                quote!(lanes),
                quote!(#shift),
                quote!(#bits),
            );
            // DECODE V: P6 grouped input reconstructs packed FOR fields before relational grouping and aggregation.
            writes.push(quote! {
                let #name = #base.wrapping_add((#offset) as i64);
            });
        } else {
            writes.push(quote!(let #name = 1i64;));
        }
    }
    let decode = decoder_adapter(group, &columns, output_columns, output_types, codecs, arena)?;
    let filtered = direct.is_some();
    let (load, status, live_argument) = if let Some(input) = direct {
        params.push((format_ident!("live"), syn::parse_quote!(*mut u32)));
        args.push((
            format_ident!("live"),
            quote!(__cq_group_live.cu_deviceptr() as *mut u32),
        ));
        uses.insert("live".to_owned());
        (input.load, quote!(), quote!(Some(&__cq_group_live)))
    } else {
        params.extend([
            (format_ident!("packed"), syn::parse_quote!(*const u64)),
            (format_ident!("lanes"), syn::parse_quote!(usize)),
        ]);
        args.extend([
            (format_ident!("packed"), quote!(#owner.keys().ptr())),
            (format_ident!("lanes"), quote!(#owner.lanes())),
        ]);
        (
            quote!(),
            quote!(__cq_statuses.push(#owner.metadata().clone());),
            quote!(None),
        )
    };
    let live_write = filtered.then(|| quote!(*live.add(position)=__live as u32;));
    let live_buffer = filtered.then(|| quote! {
        let __cq_group_live=unsafe {::cq_gpu_sequence_runtime::Buffer::<u32>::uninitialized(__cq_pool.clone(),#length)?};
    });
    let release_live = filtered.then(|| quote!(drop(__cq_group_live);));
    let stores = names.iter().enumerate().map(|(column, name)| quote!(*values.add(position*#width+#column)=#name;));
    let dense = if let Some(provider) = provider {
        let mut parameters = params.clone();
        let mut arguments = args.clone();
        let mut used = uses.clone();
        for unused in ["values", "live"] {
            parameters.retain(|(p, _)| p != unused);
            arguments.retain(|(p, _)| p != unused);
            used.remove(unused);
        }
        for (n, ty, arg) in [
            ("axes", syn::parse_quote!(*const i64), quote!(__dense.axes())),
            ("bins", syn::parse_quote!(usize), quote!(__dense.bins())),
            ("partials", syn::parse_quote!(*mut i64), quote!(__dense.partials())),
            ("error", syn::parse_quote!(*mut u32), quote!(__dense.error())),
        ] {
            parameters.push((format_ident!("{n}"), ty));
            arguments.push((format_ident!("{n}"), arg));
            used.insert(n.into());
        }
        let stride = kinds.len()+1;
        let identities = std::iter::once(quote!(0i64)).chain(kinds.iter().map(|kind| match kind {
            2 => quote!(i64::MAX), 3 => quote!(i64::MIN), _ => quote!(0i64),
        }));
        let address = names[..keys].iter().enumerate().map(|(i, name)| quote! {
            let radix = *axes.add(2*#i+1) as usize;
            let digit = #name.wrapping_sub(*axes.add(2*#i)) as usize;
            in_frame &= digit < radix;
            bin = bin.wrapping_mul(radix).wrapping_add(digit);
        });
        let updates = names[keys..].iter().zip(&kinds).enumerate().map(|(i,(name,kind))| quote! {
            ::cq_gpu_sequence_runtime::group::dense_add(cell.add(1+#i), #kind, #name, error);
        });
        let dense_name = format_ident!("{kernel}_dense");
        let smem = proc_macro2::Literal::u32_unsuffixed(dense_geometry.shared_bytes);
        let t = proc_macro2::Literal::u32_unsuffixed(dense_geometry.block_threads);
        let abi = crate::emit::CheckedKernel::lower(&dense_name, quote! {
            #[kernel] #[launch_bounds(#t)]
            #[launch_contract(domain=1,block=(#t,1,1),dynamic_shared_range=(#smem,#smem))]
        }, parameters, used, quote! { unsafe {
            let lane = ::cuda_device::thread::threadIdx_x() as usize;
            let shared = ::cuda_device::DynamicSharedArray::<i64,16>::get_raw().cast::<i64>();
            let cells = bins * #stride;
            let mut j = lane;
            while j < cells {
                *shared.add(j) = [#(#identities),*][j % #stride];
                j += #t;
            }
            ::cuda_device::thread::sync_threads();
            let mut position = ::cuda_device::thread::index_1d().get() as usize;
            while position < length {
                let mut __live = true;
                #load
                if __live {
                    #(#writes)*
                    let mut bin = 0usize;
                    let mut in_frame = true;
                    #(#address)*
                    if in_frame {
                        let cell = shared.add(bin * #stride);
                        ::cq_gpu_sequence_runtime::group::dense_add(cell, 0, 1, error);
                        #(#updates)*
                    } else { ::cq_gpu_sequence_runtime::device::flag_overflow(error); }
                }
                position += ::cuda_device::thread::gridDim_x() as usize * #t;
            }
            ::cuda_device::thread::sync_threads();
            let mut j = lane;
            while j < cells {
                *partials.add(::cuda_device::thread::blockIdx_x() as usize*cells+j) = *shared.add(j);
                j += #t;
            }
        } }, rows, cq_lang_sequence::gpu::realization::Launch::InvocationOccupancy, dense_geometry.shared_bytes)?;
        let shape = abi.prepare(quote!(::cuda_core::LaunchConfig1D::new(1,#t,#smem)));
        let prepare = abi.prepare(quote!(::cuda_core::LaunchConfig1D::new(grid,#t,#smem)));
        let call = abi.call(quote!(__cq_pool.stream()), quote!(&prepared), quote!(grid), arguments)?;
        Some((abi.definition(), quote! {
            if let Some(frame) = <#provider>::dense_frame(#length, &[#(#enclosures),*], #stride-1, &__cq_auxiliary)? {
                let shape = #shape?;
                let grid = ::cq_gpu_runtime::launch_grid_for_kernel(shape.function(), (#length).div_ceil(#t), #t, #smem)?;
                let __dense = ::cq_gpu_sequence_runtime::group::DenseFold::new(__cq_pool.clone(), frame, grid, &__cq_specs)?;
                let prepared = #prepare?;
                #call?;
                unsafe { __dense.finish(__cq_statuses, &__cq_auxiliary)? }
            } else
        }))
    } else { None };
    let (dense_definition, dense_guard) = dense.unwrap_or_default();
    let abi = crate::emit::CheckedKernel::lower(kernel, quote! {
        #[kernel]
        #[launch_bounds(#threads)]
        #[launch_contract(domain=1,block=(#threads,1,1))]
    }, params, uses, quote! {
                unsafe {
                    let mut position=::cuda_device::thread::index_1d().get() as usize;
                    while position<length {
                        let mut __live = true;
                        #load
                        #live_write
                        if __live { #(#writes)* #(#stores)* }
                        position+=::cuda_device::thread::gridDim_x() as usize*#threads;
                    }
                }
    }, rows, cq_lang_sequence::gpu::realization::Launch::InvocationOccupancy, geometry.shared_bytes)?;
    let shape = abi.prepare(quote!(::cuda_core::LaunchConfig1D::new(1,#threads,#shared)));
    let prepare = abi.prepare(quote!(::cuda_core::LaunchConfig1D::new(grid,#threads,#shared)));
    let call = abi.call(quote!(__cq_pool.stream()), quote!(&prepared), quote!(grid),
        args)?;
    Ok((
        { let definition = abi.definition(); quote!(#definition #dense_definition) },
        quote! {
            #status
            let __cq_specs = [#(#descriptors),*];
            let __cq_result = (#dense_guard {
            let __cq_group_values=unsafe {::cq_gpu_runtime::Buffer::<i64>::uninitialized(__cq_pool.clone(),#length.checked_mul(#width).ok_or("group allocation overflow")?)?};
            #live_buffer
            if #length!=0 {
                let shape = #shape?;
                let grid=::cq_gpu_runtime::launch_grid_for_kernel(shape.function(),#length.div_ceil(#threads),#threads,#shared)?;
                let prepared = #prepare?;
                #call?;
            }
            let output = unsafe {#fold(
                __cq_pool.clone(),&__cq_group_values,#live_argument,#length,&[#(#domain_keys),*],&__cq_specs,__cq_statuses,&__cq_auxiliary,
            )?};
            #release_live
            output
            }) #decode;
        },
    ))
}

/// A capture aggregate argument's kernel scalar and its host value, read once
/// through the capture binder bound in the host setup (IF-Capture).
fn capture_argument(
    captures: &cq_lang_structures::syntax::Captures,
    argument: &str,
    column: usize,
) -> Option<(Ident, TokenStream)> {
    let binder = captures
        .binders()
        .find(|binder| cq_lang_structures::physical::symbol_name(binder) == argument)?;
    let parameter = quote::format_ident!("__cq_capture_argument_{column}");
    Some((
        parameter,
        quote!((::core::clone::Clone::clone(#binder) as i64)),
    ))
}

/// Device-to-device consumers keep the fold's signed lanes and never instantiate
/// a logical host decoder (not even for the unused nullable output columns).
fn decoder_adapter(
    group: &cq_lang_structures::syntax::algebra::Group,
    columns: &[String],
    output_columns: &[String],
    output_types: &std::collections::BTreeMap<String, syn::Type>,
    codecs: &crate::runs::Codecs,
    arena: bool,
) -> syn::Result<TokenStream> {
    if arena { return Ok(TokenStream::new()); }
    let decoded = decoders(group, columns, output_columns, output_types, codecs)?;
    Ok(quote!(.with_decoder(move |values:&[i64],valid:&[u8]| -> ::cq_gpu_sequence_runtime::Result<_> {
        Ok((#(#decoded,)*))
    })))
}

/// Decode each grouped output column from its machine value and validity.
fn decoders(
    group: &cq_lang_structures::syntax::algebra::Group,
    columns: &[String],
    output_columns: &[String],
    output_types: &std::collections::BTreeMap<String, syn::Type>,
    codecs: &crate::runs::Codecs,
) -> syn::Result<Vec<TokenStream>> {
    use cq_lang_structures::{physical::symbol_name, syntax::algebra::AggregateKind};
    let mut decoded = Vec::new();
    for column in output_columns {
        let slot = columns
            .iter()
            .position(|name| name == column)
            .ok_or_else(|| syn::Error::new_spanned(group, "GPU grouped output column is absent"))?;
        let ty = &output_types[column];
        let optional = group.aggregates.iter().any(|aggregate| {
            symbol_name(&aggregate.name) == *column
                && matches!(aggregate.kind, AggregateKind::Min | AggregateKind::Max)
        });
        // DECODE P: grouped answer decoder resolves symbols, nullable extrema and scalars only when the host requests logical rows.
        decoded.push(if let Some(codec) = codecs.column(column) {
            quote!(<#codec as ::gpu_datalog_runtime::SymbolCodec<#ty>>::decode(
                u32::try_from(values[#slot]).map_err(|_| "GPU symbol code exceeds u32")?
            ))
        } else if optional {
            quote!({
                let value: #ty = if valid[#slot] == 0 { None } else {
                    Some(::cq_gpu_runtime::decode_value(values[#slot], &__cq_dictionary)?)
                };
                value
            })
        } else {
            quote!(::cq_gpu_runtime::decode_value::<#ty>(values[#slot], &__cq_dictionary)?)
        });
    }
    Ok(decoded)
}

/// Formal rule GPU-GroupGridFold: a keyless group folds its canonical
/// valuations in one fused pass: every occupancy-grid block (recorded block
/// geometry) reduces its grid-stride rows into typed per-aggregate partials
/// (with presence for extrema), and one stream-ordered block per aggregate
/// (recorded combine geometry) combines them into the single global row,
/// keeping the empty-input identity and checked overflow.
pub fn global(
    group: &cq_lang_structures::syntax::algebra::Group,
    input_columns: &[String],
    output_columns: &[String],
    output_types: &std::collections::BTreeMap<String, syn::Type>,
    input_index: usize,
    kernel: &Ident,
    direct: Option<GroupInput>,
    codecs: &crate::runs::Codecs,
    captures: &cq_lang_structures::syntax::Captures,
    geometry: &BlockGeometry,
    combine: &BlockGeometry,
    rows: &crate::rows::Rows,
    arena: bool,
) -> syn::Result<(TokenStream, TokenStream)> {
    let threads = proc_macro2::Literal::u32_unsuffixed(geometry.block_threads);
    let shared = proc_macro2::Literal::u32_unsuffixed(geometry.shared_bytes);
    let half = proc_macro2::Literal::usize_suffixed(geometry.block_threads as usize / 2);
    let presence = proc_macro2::Literal::usize_unsuffixed(geometry.block_threads as usize * 8);
    let combine_geometry = geometry_tokens(combine);
    use cq_lang_structures::{physical::symbol_name, syntax::algebra::AggregateKind};
    use quote::format_ident;
    if !group.keys.is_empty() {
        return Err(syn::Error::new_spanned(
            group,
            "GPU-GroupGridFold: keyed groups use the recorded accumulator",
        ));
    }
    let owner = format_ident!("__cq_canonical_{input_index}");
    let fields = format_ident!("__cq_fields_{input_index}");
    let length = direct
        .as_ref()
        .map(|input| input.length.clone())
        .unwrap_or_else(|| {
            let id = format_ident!("__cq_store_length_{input_index}");
            quote!(#id)
        });
    let mut params = vec![
        (format_ident!("partials"), syn::parse_quote!(*mut i64)),
        (format_ident!("partial_present"), syn::parse_quote!(*mut u32)),
        (format_ident!("error"), syn::parse_quote!(*mut u32)),
        (format_ident!("length"), syn::parse_quote!(usize)),
    ];
    let mut args = vec![
        (format_ident!("partials"), quote!(__cq_global.partials())),
        (format_ident!("partial_present"), quote!(__cq_global.present())),
        (format_ident!("error"), quote!(__cq_global.error())),
        (format_ident!("length"), length.clone()),
    ];
    let mut uses = BTreeSet::from(["length".to_owned()]);
    if let Some(input) = &direct {
        params.extend(input.parameters.iter().cloned());
        args.extend(input.arguments.iter().cloned());
        uses.extend(input.uses.iter().cloned());
    }
    let mut columns = Vec::new();
    let mut descriptors = Vec::new();
    let mut declare = Vec::new();
    let mut update = Vec::new();
    let mut reduce = Vec::new();
    let width = group.aggregates.len();
    for (column, aggregate) in group.aggregates.iter().enumerate() {
        let (kind, identity) = match aggregate.kind {
            AggregateKind::Count => (0u32, quote!(0i64)),
            AggregateKind::Sum => (1, quote!(0i64)),
            AggregateKind::Min => (2, quote!(i64::MAX)),
            AggregateKind::Max => (3, quote!(i64::MIN)),
        };
        uses.extend(["partials".to_owned(), "partial_present".to_owned()]);
        if kind < 2 {
            uses.insert("error".to_owned());
        }
        let ty = &aggregate.ty;
        let optional = kind >= 2;
        descriptors
            .push(quote!(::cq_gpu_sequence_runtime::group::aggregate::<#ty, #optional>(#kind)?));
        columns.push(symbol_name(&aggregate.name));
        let value = format_ident!("__cq_value_{column}");
        let present = format_ident!("__cq_present_{column}");
        declare.push(quote!(let mut #value = #identity; let mut #present = false;));
        let argument = if kind == 0 {
            quote!(1i64)
        } else {
            let expression = aggregate
                .expression
                .as_ref()
                .expect("checked aggregate argument");
            let name = symbol_name(
                cq_lang_structures::syntax::rust::variable(expression).ok_or_else(|| {
                    syn::Error::new_spanned(
                        expression,
                        "GPU aggregate argument must be a normalized variable",
                    )
                })?,
            );
            if let Some((parameter, value)) = capture_argument(captures, &name, column) {
                params.push((parameter.clone(), syn::parse_quote!(i64)));
                args.push((parameter.clone(), value));
                uses.insert(parameter.to_string());
                quote!(#parameter)
            } else if let Some(input) = &direct {
                let value = input.columns.get(&name).ok_or_else(|| {
                    syn::Error::new_spanned(group, "GPU resident group argument is absent")
                })?;
                quote!((#value as i64))
            } else {
                let field = input_columns
                    .iter()
                    .position(|column| *column == name)
                    .ok_or_else(|| {
                        syn::Error::new_spanned(
                            group,
                            "GPU group input lacks a canonical valuation column",
                        )
                    })?;
                let base = format_ident!("base_{column}");
                let shift = format_ident!("shift_{column}");
                let bits = format_ident!("bits_{column}");
                params.extend([
                    (base.clone(), syn::parse_quote!(i64)),
                    (shift.clone(), syn::parse_quote!(u32)),
                    (bits.clone(), syn::parse_quote!(u32)),
                ]);
                args.extend([
                    (base.clone(), quote!(#fields[#field].base)),
                    (shift.clone(), quote!(#fields[#field].shift)),
                    (bits.clone(), quote!(#fields[#field].bits)),
                ]);
                uses.extend([
                    base.to_string(),
                    shift.to_string(),
                    bits.to_string(),
                    "packed".to_owned(),
                    "lanes".to_owned(),
                ]);
                let offset = crate::emit::packed_offset(
                    quote!(packed),
                    quote!(position),
                    quote!(lanes),
                    quote!(#shift),
                    quote!(#bits),
                );
                // DECODE V: P6 keyless grid fold reconstructs packed FOR fields before typed per-block partials.
                quote!({ let offset = #offset; #base.wrapping_add(offset as i64) })
            }
        };
        let combine = |into: TokenStream,
                       from: TokenStream,
                       from_present: TokenStream,
                       present: TokenStream| match kind {
            2 => {
                quote!(if #from_present && (!#present || #from < #into) { #into = #from; } #present |= #from_present;)
            }
            3 => {
                quote!(if #from_present && (!#present || #from > #into) { #into = #from; } #present |= #from_present;)
            }
            _ => quote! {
                match (#into).checked_add(#from) {
                    Some(sum) => #into = sum,
                    None => ::cq_gpu_sequence_runtime::device::flag_overflow(error),
                }
            },
        };
        let accumulate = combine(
            quote!(#value),
            quote!(__argument),
            quote!(true),
            quote!(#present),
        );
        update.push(quote!({ let __argument = #argument; #accumulate }));
        let shared_combine = combine(
            quote!(*values.add(__tid)),
            quote!(*values.add(__tid + stride)),
            quote!((*present.add(__tid + stride) != 0)),
            quote!(__present),
        );
        reduce.push(quote! {
            *values.add(__tid) = #value;
            *present.add(__tid) = #present as u32;
            ::cuda_device::thread::sync_threads();
            let mut stride = #half;
            while stride != 0 {
                if __tid < stride {
                    let mut __present = *present.add(__tid) != 0;
                    #shared_combine
                    *present.add(__tid) = __present as u32;
                }
                ::cuda_device::thread::sync_threads();
                stride /= 2;
            }
            if __tid == 0 {
                let block = ::cuda_device::thread::blockIdx_x() as usize;
                *partials.add(block * #width + #column) = *values;
                *partial_present.add(block * #width + #column) = *present;
            }
            ::cuda_device::thread::sync_threads();
        });
    }
    let decode = decoder_adapter(group, &columns, output_columns, output_types, codecs, arena)?;
    let tile_loop = direct.as_ref().and_then(|input| input.tiles.as_ref());
    let domain = if let Some(tiles) = tile_loop {
        let vector_rows = tiles.vector_rows as usize;
        quote!((#length).div_ceil(#vector_rows))
    } else {
        quote!(#length.div_ceil(#threads))
    };
    // Formal rule GPU-TilePredicate: all partial and reduction adds remain
    // checked. An unflagged sum is exact; cancellation-dependent flags depend
    // on the partition, just as with the previous occupancy grid-stride scan.
    let body = if let Some(tiles) = tile_loop {
        let prologue = &tiles.prologue;
        let predicates = &tiles.predicates;
        let vector_rows = tiles.vector_rows as usize;
        let positions = tiles.positions_per_thread as usize;
        let load = &direct.as_ref().expect("tile input").load;
        let live_mask = if let Some(frame) = &tiles.live_frame {
            quote!(::cq_gpu_runtime::tile::live_mask(#frame, __tid))
        } else {
            quote!({
                let mut mask = 0u8;
                let mut k = 0usize;
                while k < #positions {
                    let physical = __tid + k * #threads as usize;
                    let position = __cq_tile_vector * #vector_rows
                        + ::cq_gpu_sequence_runtime::device::original_position(physical);
                    if position < length { mask |= 1u8 << k; }
                    k += 1;
                }
                mask
            })
        };
        quote! {
            let mut __cq_tile_vector = ::cuda_device::thread::blockIdx_x() as usize;
            while __cq_tile_vector < length.div_ceil(#vector_rows) {
                #prologue
                let mut __cq_tile_mask = #live_mask;
                #predicates
                let mut __cq_tile_k = 0usize;
                while __cq_tile_k < #positions {
                    let __cq_tile_physical = __tid + __cq_tile_k * #threads as usize;
                    let mut __live = __cq_tile_mask & (1u8 << __cq_tile_k) != 0;
                    #load
                    if __live { #(#update)* }
                    __cq_tile_k += 1;
                }
                __cq_tile_vector += ::cuda_device::thread::gridDim_x() as usize;
            }
        }
    } else {
        let load = direct.as_ref().map(|input| input.load.clone()).unwrap_or_default();
        quote! {
            let mut position = ::cuda_device::thread::index_1d().get() as usize;
            while position < length {
                let mut __live = true;
                #load
                if __live { #(#update)* }
                position += ::cuda_device::thread::gridDim_x() as usize * #threads;
            }
        }
    };
    let status = if direct.is_some() {
        quote!()
    } else {
        params.extend([
            (format_ident!("packed"), syn::parse_quote!(*const u64)),
            (format_ident!("lanes"), syn::parse_quote!(usize)),
        ]);
        args.extend([
            (format_ident!("packed"), quote!(#owner.keys().ptr())),
            (format_ident!("lanes"), quote!(#owner.lanes())),
        ]);
        quote!(__cq_statuses.push(#owner.metadata().clone());)
    };
    let abi = crate::emit::CheckedKernel::lower(kernel, quote! {
        #[kernel]
        #[launch_bounds(#threads)]
        #[launch_contract(domain=1,block=(#threads,1,1),dynamic_shared_range=(#shared,#shared))]
    }, params, uses, quote! {
                unsafe {
                    let __tid = ::cuda_device::thread::threadIdx_x() as usize;
                    #(#declare)*
                    #body
                    let shared = ::cuda_device::DynamicSharedArray::<u8, 16>::get_raw();
                    let values = shared.cast::<i64>();
                    let present = shared.add(#presence).cast::<u32>();
                    #(#reduce)*
                }
    }, rows, cq_lang_sequence::gpu::realization::Launch::InvocationOccupancy, geometry.shared_bytes)?;
    let shape = abi.prepare(quote!(::cuda_core::LaunchConfig1D::new(1,#threads,#shared)));
    let prepare = abi.prepare(quote!(::cuda_core::LaunchConfig1D::new(grid,#threads,#shared)));
    let call = abi.call(quote!(__cq_pool.stream()), quote!(&prepared), quote!(grid),
        args)?;
    Ok((
        abi.definition(),
        quote! {
            let shape = #shape?;
            let grid = ::cq_gpu_runtime::launch_grid_for_kernel(shape.function(),#domain,#threads,#shared)?;
            let __cq_global = ::cq_gpu_sequence_runtime::group::GlobalFold::new(
                __cq_pool.clone(), grid as usize, &[#(#descriptors),*])?;
            let prepared = #prepare?;
            #call?;
            #status
            let __cq_result = unsafe { __cq_global.finish(__cq_statuses, #combine_geometry)? } #decode;
        },
    ))
}

/// The runtime value of a recorded kernel geometry.
pub(crate) fn geometry_tokens(geometry: &BlockGeometry) -> TokenStream {
    let threads = proc_macro2::Literal::u32_unsuffixed(geometry.block_threads);
    let shared = proc_macro2::Literal::u32_unsuffixed(geometry.shared_bytes);
    quote!(::cq_gpu_sequence_runtime::Geometry { block_threads: #threads, shared_bytes: #shared })
}

/// The runtime `Auxiliary` value of the recorded auxiliary geometry.
pub(crate) fn auxiliary_tokens(auxiliary: &Auxiliary) -> TokenStream {
    let Auxiliary {
        selection,
        offsets,
        range,
        canon,
        group,
        group_reduce,
        bounds,
    } = auxiliary;
    let [
        selection,
        offsets,
        range,
        canon,
        group,
        group_reduce,
        bounds,
    ] = [
        selection,
        offsets,
        range,
        canon,
        group,
        group_reduce,
        bounds,
    ]
    .map(geometry_tokens);
    quote!(::cq_gpu_sequence_runtime::Auxiliary {
        selection: #selection,
        offsets: #offsets,
        range: #range,
        canon: #canon,
        group: #group,
        group_reduce: #group_reduce,
        bounds: #bounds,
    })
}
