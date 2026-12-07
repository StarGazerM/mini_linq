//! Printable grammar of the derived GPU records.
//!
//! Every record prints its fields by name, `{ field: value, ... }`; enum
//! values print their variant, then fields in the same form (`Variant { .. }`)
//! or positional values (`Variant(..)`). Lists print `[..]`, maps
//! `{ key => value, .. }`, options `None` / `Some(..)`, strings as literals.
//! Rust and upper-language payloads (types, expressions, providers, theta,
//! captures, monoids) print in their own grammar inside parentheses.
//! Parsing a printed record yields an equal record; a parsed record set is
//! accepted only by the GPU checkers ([`Records::check`]).
use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::parse::ParseStream;
use syn::{Ident, Token, braced, bracketed, parenthesized};

use crate::bindings::*;
use crate::publication::{
    ArenaColumn, ArenaRows, FieldBounds, FlatRows, KeyCodec, KeyField, PackedKeys, PublicationRecord,
    PublicationStorage, SetBuild,
};
use crate::realization::*;
use crate::*;

pub(crate) trait Record: Sized {
    fn print(&self, tokens: &mut TokenStream);
    fn read(input: ParseStream<'_>) -> syn::Result<Self>;
}

fn expect(input: ParseStream<'_>, name: &str) -> syn::Result<()> {
    let found: Ident = input.call(syn::ext::IdentExt::parse_any)?;
    if found == name {
        Ok(())
    } else {
        Err(syn::Error::new(found.span(), format!("expected `{name}`")))
    }
}

macro_rules! literal {
    ($($ty:ty => $unsuffixed:ident),* $(,)?) => {$(
        impl Record for $ty {
            fn print(&self, tokens: &mut TokenStream) {
                tokens.extend(std::iter::once(proc_macro2::TokenTree::from(
                    proc_macro2::Literal::$unsuffixed(*self),
                )));
            }
            fn read(input: ParseStream<'_>) -> syn::Result<Self> {
                input.parse::<syn::LitInt>()?.base10_parse()
            }
        }
    )*};
}
literal!(usize => usize_unsuffixed, u32 => u32_unsuffixed, u128 => u128_unsuffixed);

impl Record for i64 {
    fn print(&self, tokens: &mut TokenStream) {
        if *self < 0 {
            tokens.extend(quote!(-));
        }
        let magnitude = proc_macro2::Literal::u64_unsuffixed(self.unsigned_abs());
        tokens.extend(quote!(#magnitude));
    }
    fn read(input: ParseStream<'_>) -> syn::Result<Self> {
        let negative = input.parse::<Option<Token![-]>>()?.is_some();
        let magnitude: u64 = input.parse::<syn::LitInt>()?.base10_parse()?;
        if negative {
            0i64.checked_sub_unsigned(magnitude)
        } else {
            i64::try_from(magnitude).ok()
        }
        .ok_or_else(|| input.error("i64 out of range"))
    }
}

impl Record for bool {
    fn print(&self, tokens: &mut TokenStream) {
        tokens.extend(if *self { quote!(true) } else { quote!(false) });
    }
    fn read(input: ParseStream<'_>) -> syn::Result<Self> {
        Ok(input.parse::<syn::LitBool>()?.value)
    }
}

impl Record for String {
    fn print(&self, tokens: &mut TokenStream) {
        self.as_str().to_tokens(tokens);
    }
    fn read(input: ParseStream<'_>) -> syn::Result<Self> {
        Ok(input.parse::<syn::LitStr>()?.value())
    }
}

/// Payloads with their own grammar, delimited by parentheses.
macro_rules! foreign {
    ($($ty:ty),* $(,)?) => {$(
        impl Record for $ty {
            fn print(&self, tokens: &mut TokenStream) {
                tokens.extend(quote!((#self)));
            }
            fn read(input: ParseStream<'_>) -> syn::Result<Self> {
                let content;
                parenthesized!(content in input);
                let value = content.parse()?;
                if !content.is_empty() {
                    return Err(content.error("unexpected tokens after payload"));
                }
                Ok(value)
            }
        }
    )*};
}
foreign!(
    syn::Type,
    syn::Expr,
    syn::Ident,
    cq_lang_sequence::Monoid,
    cq_lang_structures::Provider,
    cq_lang_structures::CodecId,
    cq_lang_structures::syntax::algebra::Theta,
    cq_lang_structures::syntax::Captures,
    cq_syntax::LogicalTypeId,
);

impl<T: Record> Record for Vec<T> {
    fn print(&self, tokens: &mut TokenStream) {
        let mut body = TokenStream::new();
        for item in self {
            item.print(&mut body);
            body.extend(quote!(,));
        }
        tokens.extend(quote!([#body]));
    }
    fn read(input: ParseStream<'_>) -> syn::Result<Self> {
        let content;
        bracketed!(content in input);
        let mut items = Vec::new();
        while !content.is_empty() {
            items.push(T::read(&content)?);
            content.parse::<Token![,]>()?;
        }
        Ok(items)
    }
}

impl<T: Record + Ord> Record for BTreeSet<T> {
    fn print(&self, tokens: &mut TokenStream) {
        let mut body = TokenStream::new();
        for item in self {
            item.print(&mut body);
            body.extend(quote!(,));
        }
        tokens.extend(quote!([#body]));
    }
    fn read(input: ParseStream<'_>) -> syn::Result<Self> {
        Ok(Vec::<T>::read(input)?.into_iter().collect())
    }
}

impl<K: Record + Ord, V: Record> Record for BTreeMap<K, V> {
    fn print(&self, tokens: &mut TokenStream) {
        let mut body = TokenStream::new();
        for (key, value) in self {
            key.print(&mut body);
            body.extend(quote!(=>));
            value.print(&mut body);
            body.extend(quote!(,));
        }
        tokens.extend(quote!({#body}));
    }
    fn read(input: ParseStream<'_>) -> syn::Result<Self> {
        let content;
        braced!(content in input);
        let mut map = BTreeMap::new();
        while !content.is_empty() {
            let key = K::read(&content)?;
            content.parse::<Token![=>]>()?;
            let value = V::read(&content)?;
            content.parse::<Token![,]>()?;
            map.insert(key, value);
        }
        Ok(map)
    }
}

impl<T: Record> Record for Option<T> {
    fn print(&self, tokens: &mut TokenStream) {
        match self {
            None => tokens.extend(quote!(None)),
            Some(value) => {
                let mut body = TokenStream::new();
                value.print(&mut body);
                tokens.extend(quote!(Some(#body)));
            }
        }
    }
    fn read(input: ParseStream<'_>) -> syn::Result<Self> {
        let name: Ident = input.parse()?;
        if name == "None" {
            return Ok(None);
        }
        if name != "Some" {
            return Err(syn::Error::new(name.span(), "expected `None` or `Some(..)`"));
        }
        let content;
        parenthesized!(content in input);
        let value = T::read(&content)?;
        if !content.is_empty() {
            return Err(content.error("unexpected tokens after optional value"));
        }
        Ok(Some(value))
    }
}

impl<A: Record, B: Record> Record for (A, B) {
    fn print(&self, tokens: &mut TokenStream) {
        let mut body = TokenStream::new();
        self.0.print(&mut body);
        body.extend(quote!(,));
        self.1.print(&mut body);
        tokens.extend(quote!((#body)));
    }
    fn read(input: ParseStream<'_>) -> syn::Result<Self> {
        let content;
        parenthesized!(content in input);
        let first = A::read(&content)?;
        content.parse::<Token![,]>()?;
        let second = B::read(&content)?;
        if !content.is_empty() {
            return Err(content.error("unexpected tokens after pair"));
        }
        Ok((first, second))
    }
}

fn print_fields(tokens: &mut TokenStream, fields: &[(&str, &dyn Fn(&mut TokenStream))]) {
    let mut body = TokenStream::new();
    for (name, value) in fields {
        let name = Ident::new(name, proc_macro2::Span::call_site());
        body.extend(quote!(#name:));
        value(&mut body);
        body.extend(quote!(,));
    }
    tokens.extend(quote!({#body}));
}

fn read_field<T: Record>(input: ParseStream<'_>, name: &str) -> syn::Result<T> {
    expect(input, name)?;
    input.parse::<Token![:]>()?;
    let value = T::read(input)?;
    input.parse::<Token![,]>()?;
    Ok(value)
}

macro_rules! fields {
    (print $tokens:ident, $($field:ident),*) => {
        print_fields($tokens, &[$((stringify!($field), &|body: &mut TokenStream| $field.print(body))),*])
    };
}

macro_rules! record_struct {
    ($($ty:path { $($field:ident),* $(,)? })*) => {$(
        impl Record for $ty {
            #[allow(unused_variables)]
            fn print(&self, tokens: &mut TokenStream) {
                let Self { $($field),* } = self;
                fields!(print tokens, $($field),*);
            }
            fn read(input: ParseStream<'_>) -> syn::Result<Self> {
                let content;
                braced!(content in input);
                $(let $field = read_field(&content, stringify!($field))?;)*
                if !content.is_empty() {
                    return Err(content.error("unexpected record field"));
                }
                Ok(Self { $($field),* })
            }
        }
    )*};
}

macro_rules! record_enum {
    ($($ty:path {
        $(unit $unit:ident;)*
        $(tuple $tuple:ident($($position:ident),*);)*
        $(named $named:ident { $($field:ident),* };)*
    })*) => {$(
        impl Record for $ty {
            #[allow(unused_variables)]
            fn print(&self, tokens: &mut TokenStream) {
                match self {
                    $(Self::$unit => tokens.extend(quote!($unit)),)*
                    $(Self::$tuple($($position),*) => {
                        let mut body = TokenStream::new();
                        $($position.print(&mut body); body.extend(quote!(,));)*
                        tokens.extend(quote!($tuple(#body)));
                    })*
                    $(Self::$named { $($field),* } => {
                        tokens.extend(quote!($named));
                        fields!(print tokens, $($field),*);
                    })*
                }
            }
            fn read(input: ParseStream<'_>) -> syn::Result<Self> {
                let variant: Ident = input.parse()?;
                $(if variant == stringify!($unit) {
                    return Ok(Self::$unit);
                })*
                $(if variant == stringify!($tuple) {
                    let content;
                    parenthesized!(content in input);
                    $(let $position = Record::read(&content)?; content.parse::<Token![,]>()?;)*
                    if !content.is_empty() {
                        return Err(content.error("unexpected variant value"));
                    }
                    return Ok(Self::$tuple($($position),*));
                })*
                $(if variant == stringify!($named) {
                    let content;
                    braced!(content in input);
                    $(let $field = read_field(&content, stringify!($field))?;)*
                    if !content.is_empty() {
                        return Err(content.error("unexpected record field"));
                    }
                    return Ok(Self::$named { $($field),* });
                })*
                Err(syn::Error::new(variant.span(), concat!("unknown ", stringify!($ty), " variant")))
            }
        }
    )*};
}

record_enum! {
    cq_syntax::OrderFamily { unit Identity; }
    Partition { named One { max_rows }; named Tiles { rows }; named Fanout { rows }; named Spread { max_rows }; }
    Publication { unit Rows; named DeferredRange { provider, keys }; }
    OffsetScan { unit None; unit DeviceExclusive; }
    FoldCompletion { unit Local; named BlockPartials { monoids }; }
    Synchronization { unit CountAndFailure; unit CallerOwned; unit RangeOffsets; }
    Grid { unit KernelOccupancy; named Elements { block_threads }; }
    ReservationSeed { unit Zero; unit Declared; tuple Evidence(rows); tuple Rows(rows); }
    InitialCapacity { unit NoStore; unit PreviousCount; tuple DispatchCount(seed); }
    Reservation { unit StripeBatch; }
    FoldScope { unit Whole; tuple Tiles(tiles); }
    Meta { unit Fresh; unit Resident; }
    Share { unit None; named Expansions { slots, min_chunks }; named Frontier { slots, min_chunks, passes }; }
    Split { unit None; tuple Output(list); tuple Level(list); }
    DirectoryPolicy { named DenseU32 { terminal_entries }; }
    ProviderAbi { unit Range; unit RadixRelation; unit Radix; unit Host; }
    RadixRead { unit Group; unit Prefix; named Candidates { column }; }
    RadixWordCapture { named InputView { host }; }
    ColumnBounds { named Resident { sources }; named Scalar { ty }; }
    UploadBounds { unit Measure; unit Scalar; }
    UploadCodec { unit For; }
    UploadAdapter { unit EmptyRows; named NumericColumns { types, columns }; }
    SourceOrigin { named Resident { host }; named RadixRelation { host, providers }; named Uploaded { evaluation }; }
    Side { unit Lower; unit Upper; }
    SourceAccess { unit Scan; tuple Tiles(scan); tuple Positions(interval); named Provider { selection }; }
    Phase { unit Setup; unit Build; }
    TransferSource { tuple Publication(name); tuple Resident(name); }
    crate::realization::Granularity { unit CompleteRows; }
    BoundSource { named Resident { host, index }; named Radix { host, index }; named Upload { publication, index }; }
    BaseBounds { unit None; tuple Union(sources); tuple Scalar(ty); }
    UnionArm { named Copy { publication }; named Decode { publication, grid }; }
    GroupInput { named Canonical { publication }; named Stored { publication }; named Source { source }; named Host { input, upload }; }
    GroupCompletion { named Segmented { arguments, geometry }; named GridPartials { partials, geometry, combine }; }
    crate::realization::Step { unit GroupAlias; unit Host; tuple Group(group); tuple HostUnion(union); named Dispatch { result, provider }; named Upload { evaluation, provider }; }
    Capture { named Value { expression, logical, logical_type_id, logical_column, codec, codec_id }; named Callable { reads, output, closed, body }; }
    Launch { unit InvocationOccupancy; unit ProgramOne; unit ProgramOccupancy; }
    CandidateCount { unit ExactUnion; }
    Ties { unit FirstInOrder; }
    ChoiceCarrier { named PositionTag { choice_bits }; }
    FieldBounds { tuple Column(bounds); named Inclusive { min, max }; }
    KeyCodec { named FrameOfReference { fields }; }
    crate::publication::Granularity { unit Rows; named Canonical { provider }; }
    PublicationStorage { tuple FlatRows(rows); tuple PackedKeys(keys); }
}

record_struct! {
    SplitList { tiny, entries }
    Strip { rows, items, nested, fold, split }
    FactorRoot { keys, payload, group, split }
    RootUnits { factor, select }
    ChainExecution { strips, split_child, roots }
    Execution { partition, block_threads, publication, offsets, fold, synchronization, capacity, reservation, chains, share, meta }
    ProviderLayout { provider, abi, keys, payload, directory, radix }
    RadixParams { ratio, radix_bits, merge_tile_rows, block_threads }
    RadixRealization { key_types, lanes, word, offset, params, reads }
    NativeLookup { host, source, keys, radix }
    RadixScalar { storage, order }
    RadixRelationRead { provider, scalars, word, word_capture, offset, params, fields }
    UploadColumn { codec, bounds }
    Bindings { providers, native, relation_inputs, downloads, host_materializations, carriers, bounds, uploads, realization }
    Interval { column, bounds }
    IntervalBound { definition, side, inclusive, value }
    TileTest { definition, column, bounds }
    TileRead { consumer, field, column, first_load }
    TileScan { vector_rows, block_threads, positions_per_thread, tests, reads }
    SourceRealization { origin, columns, access, phase }
    Transfer { source, granularity }
    HostEvaluation { bound, transfers }
    DescriptorBounds { base, merges }
    ProviderBuild { layouts, columns }
    HostUnion { arms, pack, provider }
    BlockGeometry { block_threads, shared_bytes }
    TerminalGroup { group, input, completion }
    HostOutput { source, pack }
    Captures { query, captures, uses, device, code_copies, host }
    Auxiliary { selection, offsets, range, canon, group, group_reduce, bounds }
    Realization { rejection, sources, whole_lookups, range_probes, stab_probes, steps, output, captures, smallest, auxiliary, launches }
    RangeCut { provider, field, parent, side, inclusive }
    StabProbe { provider, point, start_predicate, end_predicate, end_field, start_inclusive, end_inclusive }
    SmallestSide { provider, prefix }
    SmallestRealization { column, sides, count, ties, carrier }
    KeyField { column, bounds }
    PackedKeys { codec, granularity }
    FlatRows { columns, width }
    ArenaColumn { column, carrier }
    ArenaRows { columns }
    SetBuild { ratio, radix_bits, merge_tile_rows, block_threads }
    PublicationRecord { storage, set_build, union_staging, arena }
}

/// The derived records of one refined program, in the printable grammar:
/// `launches [..] bindings { .. } publications { .. }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Records {
    /// One launch record per Sequence dispatch, in dispatch order.
    pub launches: Vec<Execution>,
    pub bindings: Bindings,
    pub publications: BTreeMap<String, PublicationRecord>,
}

mod kw {
    syn::custom_keyword!(launches);
    syn::custom_keyword!(bindings);
    syn::custom_keyword!(publications);
}

impl ToTokens for Records {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        let mut launches = TokenStream::new();
        self.launches.print(&mut launches);
        let mut bindings = TokenStream::new();
        self.bindings.print(&mut bindings);
        let mut publications = TokenStream::new();
        self.publications.print(&mut publications);
        tokens.extend(quote!(launches #launches bindings #bindings publications #publications));
    }
}

impl syn::parse::Parse for Records {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        input.parse::<kw::launches>()?;
        let launches = Record::read(input)?;
        input.parse::<kw::bindings>()?;
        let bindings = Record::read(input)?;
        input.parse::<kw::publications>()?;
        let publications = Record::read(input)?;
        Ok(Self { launches, bindings, publications })
    }
}

impl Records {
    /// Check supplied records against a graded program and its refinement
    /// advice without deriving them (GPU-Launch, GPU-PublicationStorage).
    pub fn check(
        self,
        refining: &cq_lang_sequence::Refining<'_>,
        refinement: &crate::Program,
    ) -> syn::Result<crate::Analysis> {
        let cq_lang_sequence::Refining { physical, program, structure_analysis, analysis, .. } = *refining;
        refinement.check_base(program)?;
        cq_lang_sequence::require_witness_parents(physical, structure_analysis, program, analysis)?;
        let refined = crate::Analysis {
            sequence: analysis.clone(),
            refinement: refinement.clone(),
            launches: self.launches,
            gpu_bindings: self.bindings,
            gpu_publications: self.publications,
        };
        crate::launch::check(program, &refined)?;
        crate::publication::check(physical, program, structure_analysis, &refined, &refined.gpu_publications)?;
        Ok(refined)
    }
}
