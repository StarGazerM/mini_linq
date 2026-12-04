//! GPU refinement IR, stacked below Sequence (ST-Refine).
//!
//! Sequence names no machine. A GPU program is a checked Physical +
//! Structures + Sequence stack refined by this program:
//!
//! ```text
//! gpu { output reserve_previous; roots spread; }
//! ```
//!
//! Both statements are optional advice. `output reserve_previous` refines the
//! base program's `output reserve`: the arena's last validated count is the
//! initial capacity hint (zero on first use), never a bound; full counter and
//! BE-Abort checks and overflow replay precede publication. It is
//! arena-terminal only. `roots spread` records the root partition policy of
//! every fold-free dispatch (GPU-RootSpread): root tiles are sized at launch
//! to fill the machine's resident blocks, never larger than the declared tile.
//!
//! [`refine`] derives the launch, binding, publication and realization
//! records of the graded program from these facts and checks them
//! (GPU-Launch, GPU-PublicationStorage). Every derived record prints in the
//! grammar of [`Records`]; a printed record set parses back and is checked
//! by the same checkers.
pub mod bindings;
mod grammar;
mod launch;
pub mod publication;
pub mod realization;

pub use grammar::Records;
pub use launch::*;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Deref, DerefMut};

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::parse::ParseStream;
use syn::{Token, braced};

/// The checked stack this IR refines.
pub type Base = cq_stage::Sequence<
    cq_lang_structures::physical::Program,
    cq_lang_structures::Program,
    cq_lang_sequence::Program,
>;

mod kw {
    syn::custom_keyword!(gpu);
    syn::custom_keyword!(output);
    syn::custom_keyword!(reserve_previous);
    syn::custom_keyword!(roots);
    syn::custom_keyword!(spread);
}

/// Root partition policy of the program's dispatches (GPU-RootSpread).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Roots {
    /// The declared distributed tile, or one part covering the source.
    #[default]
    Declared,
    /// Root tiles sized at launch from the resident block count, at most the
    /// declared tile (one block of rows when undeclared). Fold-free dispatches only.
    Spread,
}

/// Authored GPU refinement advice. Neither statement changes the answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Program {
    /// GPU-ReservePrevious: the base `reserve` output seeds its capacity from
    /// the arena's previous validated count.
    pub previous: bool,
    pub roots: Roots,
}

impl Program {
    fn parse_body(input: ParseStream<'_>) -> syn::Result<Self> {
        let mut program = Self::default();
        if input.peek(kw::output) {
            input.parse::<kw::output>()?;
            input.parse::<kw::reserve_previous>()?;
            input.parse::<Token![;]>()?;
            program.previous = true;
        }
        if input.peek(kw::roots) {
            input.parse::<kw::roots>()?;
            input.parse::<kw::spread>()?;
            input.parse::<Token![;]>()?;
            program.roots = Roots::Spread;
        }
        if !input.is_empty() {
            return Err(input.error("expected `output reserve_previous;` then `roots spread;`"));
        }
        Ok(program)
    }

    /// The refinement facts the base program must already state.
    pub fn check_base(&self, program: &cq_lang_sequence::Program) -> syn::Result<()> {
        if self.previous && program.sequence.output != Some(cq_lang_sequence::OutputProtocol::Reserve) {
            return Err(syn::Error::new(
                proc_macro2::Span::call_site(),
                "GPU-ReservePrevious refines a Sequence `output reserve`",
            ));
        }
        Ok(())
    }
}

impl syn::parse::Parse for Program {
    /// An absent refinement is the empty program.
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.is_empty() {
            return Ok(Self::default());
        }
        input.parse::<kw::gpu>()?;
        let body;
        braced!(body in input);
        Self::parse_body(&body)
    }
}

impl ToTokens for Program {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        let output = self.previous.then(|| quote!(output reserve_previous;));
        let roots = (self.roots == Roots::Spread).then(|| quote!(roots spread;));
        tokens.extend(quote!(gpu { #output #roots }));
    }
}

impl<'a> cq_stage::Annotation<&'a Base> for Program {
    fn parse(input: ParseStream<'_>, _base: &'a Base) -> syn::Result<Self> {
        <Self as syn::parse::Parse>::parse(input)
    }

    fn check(&self, base: &'a Base) -> syn::Result<()> {
        self.check_base(&base.sequence)
    }

    /// Advice may change freely; the target must still refine its base.
    fn check_rewrite(_: &'a Base, _: &Self, target_base: &'a Base, target: &Self) -> syn::Result<()> {
        target.check_base(&target_base.sequence)
    }
}

/// A Sequence analysis with its checked GPU records.
#[derive(Clone, Debug)]
pub struct Analysis {
    pub sequence: cq_lang_sequence::Analysis,
    pub refinement: Program,
    /// One launch record per Sequence dispatch, in dispatch order.
    pub launches: Vec<Execution>,
    pub gpu_bindings: bindings::Bindings,
    /// Concrete GPU carrier storage, ordered key-codec recipes with their
    /// bounds sources, and packed-key equality granularity.
    pub gpu_publications: BTreeMap<String, publication::PublicationRecord>,
}

impl Deref for Analysis {
    type Target = cq_lang_sequence::Analysis;
    fn deref(&self) -> &Self::Target {
        &self.sequence
    }
}

impl DerefMut for Analysis {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.sequence
    }
}

/// An unrefined analysis: a machine without GPU records (no launches,
/// bindings or publication records).
impl From<cq_lang_sequence::Analysis> for Analysis {
    fn from(sequence: cq_lang_sequence::Analysis) -> Self {
        Self {
            sequence,
            refinement: Program::default(),
            launches: Vec::new(),
            gpu_bindings: Default::default(),
            gpu_publications: BTreeMap::new(),
        }
    }
}

impl Analysis {
    /// Whether this dispatch publishes the `reserve` output under GPU-ReservePrevious.
    /// Only the dispatch holding the final definition concatenates by the
    /// program's output protocol; every other dispatch counts.
    pub fn previous(&self, dispatch: &cq_lang_sequence::Dispatch) -> bool {
        self.refinement.previous && dispatch.concatenation == cq_lang_sequence::OutputProtocol::Reserve
    }

    /// Dispatches whose terminal contiguous range publishes offsets into the
    /// range provider instead of rows (the Sequence range-publication fact).
    pub fn range_publications(&self) -> BTreeSet<usize> {
        self.launches
            .iter()
            .enumerate()
            .filter(|(_, execution)| matches!(execution.publication, Publication::DeferredRange { .. }))
            .map(|(index, _)| index)
            .collect()
    }

    /// The printable derived records.
    pub fn records(&self) -> Records {
        Records {
            launches: self.launches.clone(),
            bindings: self.gpu_bindings.clone(),
            publications: self.gpu_publications.clone(),
        }
    }

    /// The launch record of one of this analysis's dispatches.
    pub fn launch(&self, dispatch: &cq_lang_sequence::Dispatch) -> Option<&Execution> {
        let index = self.dispatches.iter().position(|candidate| std::ptr::eq(candidate, dispatch))?;
        self.launches.get(index)
    }
}

/// Formal rule GPU-Refine: derive the GPU records of a graded Sequence
/// program, checking each before the next is derived: launches (GPU-Launch),
/// target bindings, publication storage (GPU-PublicationStorage), then
/// target realization.
pub fn refine(
    refining: &cq_lang_sequence::Refining<'_>,
    refinement: &Program,
    machine: &Machine,
) -> syn::Result<Analysis> {
    let cq_lang_sequence::Refining { physical, structures, program, structure_analysis, analysis } = *refining;
    refinement.check_base(program)?;
    cq_lang_sequence::require_witness_parents(physical, structure_analysis, program, analysis)?;
    let launches = launch::derive(physical, structure_analysis, program, analysis, refinement, machine)?;
    let mut refined = Analysis {
        sequence: analysis.clone(),
        refinement: refinement.clone(),
        launches,
        gpu_bindings: Default::default(),
        gpu_publications: BTreeMap::new(),
    };
    launch::check(program, &refined)?;
    // Publication codecs copy the column bounds sources recorded by bindings.
    refined.gpu_bindings = (machine.bindings)(physical, structures, program, structure_analysis, &refined)?;
    refined.gpu_publications = publication::derive(physical, program, structure_analysis, &refined)?;
    publication::check(physical, program, structure_analysis, &refined, &refined.gpu_publications)?;
    refined.gpu_bindings.realization = (machine.realize)(physical, structures, program, structure_analysis, &refined)?;
    Ok(refined)
}

/// Grade a Sequence program on `machine` and refine it in one pass. The
/// refinement runs where grading invokes the machine's refinement, so the
/// returned Sequence analysis is the complete graded one.
pub fn check_grading(
    physical: &cq_lang_structures::physical::Program,
    structures: &cq_lang_structures::Program,
    program: &cq_lang_sequence::Program,
    machine: &cq_lang_sequence::Machine,
    refinement: &Program,
    launch: &Machine,
) -> syn::Result<Analysis> {
    let (sequence, mut refined) = cq_lang_sequence::check_refined(physical, structures, program, machine, |refining| {
        let refined = refine(refining, refinement, launch)?;
        let ranges = refined.range_publications();
        Ok((refined, ranges))
    })?;
    refined.sequence = sequence;
    Ok(refined)
}
