//! Print the checked common traversal and one projection/suffix per sink.
use super::{Access, Atom, RoundShared};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use syn::Ident;

fn var(n: usize) -> Ident { format_ident!("v{n}") }
fn dir(n: usize) -> Ident { format_ident!("src{n}") }
fn reads(atoms: &[Atom], base: usize) -> (Vec<TokenStream>,TokenStream,TokenStream) {
    let mut params = Vec::new();
    let mut words = Vec::new();
    let mut bounds = Vec::new();
    for (offset,a) in atoms.iter().enumerate() {
        let src = dir(base + offset);
        let w = format_ident!("W{}",base+offset);
        params.push(match a.access {
            Access::Hash => quote!(#src: ::gpu_datalog_runtime::shared_prefix::Directory),
            _ => {
                words.push(&a.word);
                bounds.push(quote!(#w: ::gpu_datalog_runtime::Word + Copy));
                quote!(#src: ::gpu_datalog_runtime::RadixLayoutView<#w,u64>)
            }
        });
    }
    if words.is_empty() { (params,quote!(),quote!()) }
    else { (params,quote!(<#(#bounds),*>),quote!(::<#(#words),*>)) }
}

fn loops(atoms: &[Atom], start: usize, mut body: TokenStream) -> TokenStream {
    for (offset,a) in atoms.iter().enumerate().rev() {
        let src = dir(start + offset);
        let cols = a.vars.len();
        let vars: Vec<_> = a.vars.iter().map(|&v| var(v)).collect();
        let keys = a.keys;
        let load = |index: TokenStream| vars.iter().enumerate().skip(keys).map(|(c,v)| {
            let c = c as u32;
            quote!(let #v = decode_key(#src, r, #index, #c) as u32;)
        }).collect::<TokenStream>();
        body = match a.access {
            Access::Scan => {
                let load = load(quote!(i as u64));
                quote! { let mut r = 0; while r < #src.keys.run_count {
                    let n = run(#src.keys,r).keys_len as usize;
                    let mut i = shared_tid(); while i < n {
                        #load #body i += shared_stride();
                    } r += 1;
                }}
            }
            Access::Radix => {
                let fields = vars[..keys].iter();
                let n = keys as u32;
                let load = load(quote!(row));
                quote! {{let values = [#(#fields as i64),*];
                    let (low,high,fits) = encode_prefix(#src,values.as_ptr(),#n);
                    if fits { let mut r = 0; while r < #src.keys.run_count {
                        let (mut row,end) = interval(run(#src.keys,r),low,high);
                        while row < end { #load #body row += 1; }
                        r += 1;
                    }}
                }}
            }
            Access::Hash => {
                let key = |i: usize| vars.get(i).filter(|_| i < keys).map_or(quote!(0), |v| quote!(#v));
                let (a,b,c) = (key(0),key(1),key(2));
                let n = keys as u32;
                let eqs = vars[..keys].iter().enumerate().map(|(i,v)| {let j=i+1; quote!(*row.add(#j) == #v)});
                let loads = vars.iter().enumerate().skip(keys).map(|(i,v)| {let j=i+1; quote!(let #v = *row.add(#j);)});
                let stride = cols + 1;
                quote! {{let h = shared_hash(#a,#b,#c,#n);
                    let mut slot = *#src.heads.add((h & #src.mask) as usize);
                    while slot != 0 { let row = #src.rows.add((slot as usize-1)*#stride); slot = *row;
                        if #(#eqs)&&* { #(#loads)* #body }
                    }
                }}
            }
        };
    }
    body
}

/// Definitions/cache lifetime are component-local. `prepare` lives in exactly
/// one epoch; branch launches borrow the validated witness buffer on replays.
pub(crate) fn lower(group: &RoundShared, heads: &std::collections::BTreeSet<usize>) -> (TokenStream,TokenStream,BTreeMap<usize,TokenStream>) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let id = NEXT.fetch_add(1,Ordering::Relaxed);
    let module = format_ident!("__cq_round_shared_{id}");
    let instance = format_ident!("__cq_round_shared_module_{id}");
    let directories = format_ident!("__cq_round_shared_tables_{id}");
    let hint = format_ident!("__cq_round_shared_hint_{id}");
    let bindings = format_ident!("__cq_round_shared_witnesses_{id}");
    let prefix = format_ident!("round_shared_prefix_{id}");
    let prefix_prepare = format_ident!("prepare_{prefix}");
    let width = group.live.len();
    let stores: Vec<_> = group.live.iter().enumerate().map(|(i,&v)| {let v=var(v);quote!(*p.add(#i) = #v;)}).collect();
    let mut defs = TokenStream::new();
    let mut prepare = TokenStream::new();
    let mut kernels = TokenStream::new();
    let attr = quote!(#[kernel] #[launch_bounds(256)] #[launch_contract(domain=1,block=(256,1,1))]);
    let body = loops(&group.prefix,0,quote! {
        let slot = DeviceAtomicU64::from_ptr(cursor).fetch_add(1,Relaxed);
        if slot < cap { let p = out.add(slot as usize * #width); #(#stores)* }
    });
    let (params,bounds,prefix_words) = reads(&group.prefix,0);
    kernels.extend(quote! { #attr pub fn #prefix #bounds(#(#params,)* out: *mut u32, cap:u64, cursor:*mut u64) { unsafe { #body } } });
    // DL-RoundShared split: the first range after the root is the measured
    // unbounded fan-out (one root thread otherwise walks it serially). Read
    // it as a sorted radix interval: the same leading-key multiset as its hash
    // directory. A range longer than 8 rows becomes one descriptor whose
    // children a second launch spreads over the whole grid; one 64-bit atomic
    // per descriptor yields its index and child offset together, so offsets
    // are monotone in index. Short ranges, and ranges past the fixed
    // descriptor capacity, stay inline exactly as in the unsplit kernel.
    let split = (group.prefix.len() >= 2).then(|| {
        let mut sp = group.prefix.clone();
        sp[1].access = Access::Radix;
        let (a0,a1) = (&sp[0],&sp[1]);
        let v0: Vec<_> = a0.vars.iter().map(|&v| var(v)).collect();
        let words = 3 + v0.len();
        let keys1: Vec<_> = a1.vars[..a1.keys].iter().map(|&v| var(v)).collect();
        let nk1 = a1.keys as u32;
        let load1 = a1.vars.iter().enumerate().skip(a1.keys).map(|(c,&v)| {let c=c as u32;let v=var(v);quote!(let #v = decode_key(src1, r, row, #c) as u32;)}).collect::<TokenStream>();
        let store = quote! {
            let slot = DeviceAtomicU64::from_ptr(cursor).fetch_add(1,Relaxed);
            if slot < cap { let p = out.add(slot as usize * #width); #(#stores)* }
        };
        let tail = loops(&sp[2..],2,store);
        let put = v0.iter().enumerate().map(|(j,v)| {let j=3+j;quote!(*d.add(#j) = #v;)});
        let get = v0.iter().enumerate().map(|(j,v)| {let j=3+j;quote!(let #v = *d.add(#j);)});
        let emit = quote! {{
            let values = [#(#keys1 as i64),*];
            let (low,high,fits) = encode_prefix(src1,values.as_ptr(),#nk1);
            if fits { let mut r = 0; while r < src1.keys.run_count {
                let (mut row,end) = interval(run(src1.keys,r),low,high);
                let mut inline = true;
                let len = end - row;
                let mask = (1u64 << 40) - 1;
                if len > 8 && len <= mask {
                    // One count and one starting child rank, in the same order.
                    // Do not let an unheld range overflow either packed field.
                    let count = DeviceAtomicU64::from_ptr(dcount);
                    let mut old = count.load(Relaxed);
                    while old >> 40 < dcap && (old & mask) <= mask - len {
                        match count.compare_exchange(old, old + (1u64 << 40) + len, Relaxed, Relaxed) {
                            Ok(_) => {
                                let idx = (old >> 40) as usize;
                                let d = desc.add(idx * #words);
                                *d = r; *d.add(1) = row as u32; *d.add(2) = (row >> 32) as u32;
                                #(#put)*
                                *dstart.add(idx) = old & mask;
                                inline = false;
                                break;
                            }
                            Err(observed) => old = observed,
                        }
                    }
                }
                if inline { while row < end { #load1 #tail row += 1; } }
                r += 1;
            }}
        }};
        let body_a = loops(&sp[..1],0,emit);
        let body_b = quote! {
            let packed = *dcount;
            let held = packed >> 40;
            if held != 0 {
                let n = packed & ((1u64 << 40) - 1);
                let mut c = shared_tid() as u64;
                while c < n {
                    let mut a = 0u64; let mut b = held;
                    while b - a > 1 { let m = a + (b-a)/2; if *dstart.add(m as usize) <= c { a = m; } else { b = m; } }
                    let d = desc.add(a as usize * #words);
                    let r = *d;
                    let row = ((*d.add(1) as u64) | ((*d.add(2) as u64) << 32)) + (c - *dstart.add(a as usize));
                    #(#get)*
                    #load1 #tail
                    c += shared_stride() as u64;
                }
            }
        };
        let split_a = format_ident!("round_shared_split_{id}");
        let split_b = format_ident!("round_shared_expand_{id}");
        let (params_a,bounds_a,words_a) = reads(&sp,0);
        let (params_b,bounds_b,words_b) = reads(&sp[1..],1);
        kernels.extend(quote! {
            #attr pub fn #split_a #bounds_a(#(#params_a,)* desc:*mut u32, dstart:*mut u64, dcount:*mut u64, dcap:u64, out:*mut u32, cap:u64, cursor:*mut u64) { unsafe { #body_a } }
            #attr pub fn #split_b #bounds_b(#(#params_b,)* desc:*const u32, dstart:*const u64, dcount:*const u64, out:*mut u32, cap:u64, cursor:*mut u64) { unsafe { #body_b } }
        });
        (words, split_a, split_b, words_a, words_b, sp[1].host.clone())
    });
    // Use unique local names outside each kernel's ABI: several groups may be
    // live simultaneously, and a branch must not observe another group's view.
    let mut bind = |a: &Atom,i: usize| {
        let arg = format_ident!("__cq_round_shared_input_{id}_{i}");
        let host = &a.host;
        if a.access == Access::Hash {
            let slot = format_ident!("__cq_round_shared_index_{id}_{i}");
            let keys = a.keys as u32;
            defs.extend(quote!(let mut #slot = ::gpu_datalog_runtime::shared_prefix::IndexSlot::default();));
            prepare.extend(quote!(let #arg = #slot.get(&#directories, &__cq_gpu_pool, &#host, #keys)?;));
        } else {
            prepare.extend(quote!(let #arg = #host.view_on(&__cq_gpu_pool)?;));
        }
        arg
    };
    let prefix_inputs = group.prefix.iter().enumerate().map(|(i,a)| bind(a,i)).collect::<Vec<_>>();
    let mut next = group.prefix.len();
    let mut branches = BTreeMap::new();
    for sink in &group.sinks {
        let direct = sink.suffix.is_empty();
        let (params,bounds,words) = reads(&sink.suffix,next);
        let inputs = sink.suffix.iter().enumerate().map(|(i,a)| bind(a,i+next)).collect::<Vec<_>>();
        let proj = format_ident!("round_shared_project_{id}_{}",sink.hole);
        let project_prepare = format_ident!("prepare_{proj}");
        let load = group.live.iter().enumerate().map(|(j,&v)| { let v = var(v);quote!(let #v = *p.add(#j);)});
        let a = var(sink.head[0]);
        let packed = if let Some(&b) = sink.head.get(1) {let b=var(b);quote!(u64::from(#a)<<32 | u64::from(#b))} else {quote!(u64::from(#a))};
        let write = if direct { quote!(*out.add(i) = #packed;) } else { quote!{
            let slot = DeviceAtomicU64::from_ptr(cursor).fetch_add(1,Relaxed);
            if slot < cap { *out.add(slot as usize) = #packed; }
        }};
        let body = loops(&sink.suffix,next,write);
        next += sink.suffix.len();
        kernels.extend(quote!{ #attr pub fn #proj #bounds(#(#params,)* rows:*const u32, n:usize, out:*mut u64, cap:u64, cursor:*mut u64) { unsafe {
            let mut i = shared_tid(); while i<n { let p=rows.add(i*#width); #(#load)* #body i+=shared_stride(); }
        }}});
        let packing = format_ident!("__cq_gpu_packing_{}",sink.owner);
        // SAFETY: the emitted suffix's only store is `write` above, using
        // this packing, either at the witness position or a bounded reservation.
        // The kernel runs on the arena's stream, which orders the lease, its
        // cursor and every later reuse; with writer lanes that is a split lane,
        // not the owner stream (`__cq_gpu_pool`).
        let project = quote! { {
            let __cq_sink_stream = __cq_gpu_arena.pool().stream().clone();
            unsafe { ::gpu_datalog_runtime::shared_prefix::project(__cq_gpu_arena, &#packing, #bindings.len, #direct, |out,cap,cursor| {
                #instance.#proj(&__cq_sink_stream, &#instance.#project_prepare #words (::gpu_datalog_runtime::shared_prefix::grid(#bindings.len))?,
                    #(#inputs,)* #bindings.ptr(), #bindings.len, out, cap, cursor)?;
                Ok(())
            })? }
        } };
        branches.insert(sink.hole,if heads.contains(&sink.hole) {quote!(Some(#project))} else {project});
    }
    let root = &group.prefix[0].host;
    let unsplit = quote! {
        #instance.#prefix(__cq_gpu_pool.stream(), &#instance.#prefix_prepare #prefix_words (::gpu_datalog_runtime::shared_prefix::grid(#root.len()))?,
            #(#prefix_inputs,)* out,cap,cursor)?;
    };
    let launch = match &split {
        None => unsplit,
        Some((words,split_a,split_b,words_a,words_b,host1)) => {
            let prepare_a = format_ident!("prepare_{split_a}");
            let prepare_b = format_ident!("prepare_{split_b}");
            let first = &prefix_inputs[0];
            let rest = &prefix_inputs[2..];
            quote! {
                if ::gpu_datalog_runtime::shared_prefix::split_enabled() {
                    let __split_view = #host1.view_on(&__cq_gpu_pool)?;
                    let __dcap = ::gpu_datalog_runtime::shared_prefix::SPLIT_DESCRIPTORS;
                    let __desc = ::gpu_datalog_runtime::Buffer::<u32>::uninitialized(__cq_gpu_pool.clone(), __dcap * #words)?;
                    let __dstart = ::gpu_datalog_runtime::Buffer::<u64>::uninitialized(__cq_gpu_pool.clone(), __dcap)?;
                    let __dcount = ::gpu_datalog_runtime::Buffer::<u64>::zeroed(__cq_gpu_pool.clone(), 1)?;
                    #instance.#split_a(__cq_gpu_pool.stream(), &#instance.#prepare_a #words_a (::gpu_datalog_runtime::shared_prefix::grid(#root.len()))?,
                        #first, __split_view, #(#rest,)* __desc.ptr(), __dstart.ptr(), __dcount.ptr(), __dcap as u64, out, cap, cursor)?;
                    #instance.#split_b(__cq_gpu_pool.stream(), &#instance.#prepare_b #words_b (::gpu_datalog_runtime::shared_prefix::spread_grid())?,
                        __split_view, #(#rest,)* __desc.ptr(), __dstart.ptr(), __dcount.ptr(), out, cap, cursor)?;
                } else { #unsplit }
            }
        }
    };
    // SAFETY: `stores` writes each live column once at the validated slot;
    // the bounded store and unconditional count run on this pool's stream.
    // The split pair counts every witness once: a range is either inlined or
    // held by exactly one descriptor whose children the second launch covers.
    prepare.extend(quote!{
        let #bindings = unsafe { ::gpu_datalog_runtime::shared_prefix::materialize(&__cq_gpu_pool,#width,&mut #hint,#root.is_empty(),|out,cap,cursor| {
            #launch
            Ok(())
        })? };
    });
    let tables = (!defs.is_empty()).then(|| quote!(let #directories = ::gpu_datalog_runtime::shared_prefix::Directories::new(&__cq_gpu_pool)?;));
    (quote! {
        #[::cuda_device::cuda_module]
        mod #module {
            use ::cuda_device::{kernel,launch_bounds,launch_contract,atomic::{AtomicOrdering::Relaxed, DeviceAtomicU64}};
            use ::gpu_datalog_runtime::{radix_run::device::{decode_key,encode_prefix,interval,run},shared_prefix::{shared_hash,shared_tid,shared_stride}};
            #kernels
        }
        let #instance = unsafe { #module::load(__cq_gpu_pool.context())? };
        let mut #hint = ::gpu_datalog_runtime::shared_prefix::WitnessHint::default();
        #tables
        #defs
    },prepare,branches)
}
