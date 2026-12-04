//! Symbolic evaluated-position work and dependency-chain span.
//!
//! Tiles and references are not extra row evaluations. Owned row publication
//! pays span; provider insertion also pays work. Borrows and aliases are free.
//! Store/dispatch counts remain tie breakers. Span follows data dependencies:
//! independent branches join at their maximum, not definition order. A tile
//! only creates parallel parts when grading records `Distribute`; strip widths
//! and per-lane item counts never manufacture additional processors.
//! Retained provider routing pays a routing pass and P bucket publications;
//! unknown lengths cannot prove that this setup is amortized. Streamed
//! collectives instead use amortized routing bandwidth when counts are unknown:
//! routing plus consumption halves their effective lanes. Known counts retain
//! the explicit setup cost, including for empty and singleton collectives.
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use cq_lang_sequence::structures::{self, physical::{self, Operator}};
use cq_lang_sequence::{
    Analysis, Len, LevelNode, Machine, OutputProtocol, Program, Publication, Term, Tiling,
};
use cq_syntax::symbol_name;

/// A conservative symbolic cost. Incomparable costs retain candidate order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cost {
    work: Sum,
    span: Sum,
    /// Retained row traffic, separate from row-expression dependency span.
    copies: Sum,
    /// Shrinking lookups evaluated after an upstream Expand in the same pipeline.
    pub lookup_after_expand: usize,
    pub stores: usize,
    pub dispatches: usize,
}

/// Check grading and derive cost from authored count estimates where available;
/// absent input counts remain symbolic. Estimates guide schedules, not semantics.
/// Physical and Structures facts are checked independently of Sequence analysis.
pub fn cost(
    physical: &physical::Program,
    structures: &structures::Program,
    program: &Program,
    machine: &Machine,
) -> syn::Result<Cost> {
    let analysis = cq_lang_sequence::check_grading(physical, structures, program, machine)?;
    Cost::from_analysis(physical, structures, program, machine, &analysis)
}

impl Cost {
    pub(crate) fn from_analysis(
        physical: &physical::Program,
        structures: &structures::Program,
        program: &Program,
        machine: &Machine,
        analysis: &Analysis,
    ) -> syn::Result<Self> {
        let structures_analysis = structures::contract::check(physical, structures)?;
        // Sequence results and Structures facts name the executable graph.
        let physical = structures_analysis.executable(physical);
        let mut evaluator = Evaluator {
            physical,
            structures_analysis: &structures_analysis,
            program,
            analysis,
            facts: BTreeMap::new(),
            scheduler_parts: machine
                .root
                .children
                .iter()
                .find(|level| !level.collaborative && !level.children.is_empty())
                .and_then(|level| level.width)
                .unwrap_or(1)
                .max(1),
        };
        let mut work = Sum::default();
        let mut copies = Sum::default();
        let mut ends = Vec::new();
        let mut stores = 0usize;
        let mut lookup_after_expand = 0usize;
        for definition in &program.sequence.definitions {
            let name = symbol_name(&definition.name);
            let mut level = &machine.root;
            for component in analysis.levels[&name].iter().skip(1) {
                level = level
                    .children
                    .iter()
                    .find(|child| symbol_name(&child.name) == *component)
                    .ok_or_else(|| {
                        syn::Error::new(definition.name.span(), "PL-Cost: unknown execution level")
                    })?;
            }
            let mut tile = ConstructorCursor::default();
            let mut fact = evaluator.term(&definition.term, &name, level, &mut tile)?;
            let copies_rows = match analysis.publications.get(&name) {
                Some(
                    Publication::OwnRows { staged: true }
                    | Publication::DeferredRows { .. }
                    | Publication::Parts { .. },
                ) => true,
                Some(Publication::OwnRows { staged: false }) => {
                    structures_analysis.retained.contains_key(&fact.result)
                        || structures_analysis
                            .physical
                            .modes
                            .get(&fact.result)
                            .is_none_or(|mode| {
                                *mode == cq_lang_sequence::structures::physical::ModeKind::Pipe
                            })
                }
                _ => false,
            };
            if copies_rows {
                copies.add(&Sum::positions(&fact.size)?)?;
            }
            if let Some(result) = analysis.results.get(&name) {
                fact.result.clone_from(result);
            }
            stores = stores
                .checked_add(count_stores(&definition.term)?)
                .ok_or_else(overflow)?;
            // Pure named views run at their consumers, not at their declaration.
            if matches!(definition.term, Term::Store { .. })
                || program
                    .sequence
                    .definitions
                    .last()
                    .is_some_and(|last| last.name == definition.name)
            {
                work.add(&fact.work)?;
                lookup_after_expand = lookup_after_expand
                    .checked_add(fact.lookup_after_expand)
                    .ok_or_else(overflow)?;
                ends.push(fact.span.clone());
            }
            evaluator.facts.insert(name, fact);
        }
        // Carrier publications have symbolic row volumes independently of the
        // surrounding result (a later compact/fold may shrink that result).
        // Summing conditional publications is a conservative traffic bound.
        let pull = machine.root.children.is_empty();
        let tasks = machine.root.children.len() == 1
            && !machine.root.children[0].collaborative
            && machine.root.children[0].children.len() == 1
            && machine.root.children[0].children[0].children.is_empty();
        if pull || tasks {
            for (node, _) in analysis.task_execution.staging(pull) {
                copies.add(&Sum::positions(&Size::Unknown(format!(
                    "carrier({}:{})",
                    node.id.owner, node.id.ordinal
                )))?)?;
            }
        }
        // PL-Reserve: a dispatch at a level that executes no host Rust counts
        // and writes together. Only charge mandatory Count replay to an
        // ordinary count producer; references to already materialized
        // dependencies do not repeat.
        if let Some((name, OutputProtocol::Count)) = &analysis.output
            && !analysis.dispatches.iter().any(|d| {
                d.inner_stores.last() == Some(name) && !host_rust(&machine.root, &d.level)
            })
        {
            let fact = &evaluator.facts[name];
            work.add(&fact.work)?;
            let mut replay = fact.span.clone();
            replay.add(&fact.local_span)?;
            ends.push(replay);
        }
        Ok(Self {
            work,
            span: Sum::maximum(ends),
            copies,
            lookup_after_expand,
            stores,
            dispatches: analysis.dispatches.len(),
        })
    }

    /// True only when symbolic comparison establishes no greater cost.
    pub fn leq(&self, other: &Self) -> bool {
        matches!(
            self.partial_cmp(other),
            Some(Ordering::Less | Ordering::Equal)
        )
    }

    /// Strict improvement; ties and unknown comparisons keep the earlier plan.
    pub fn better_than(&self, other: &Self) -> bool {
        self.partial_cmp(other) == Some(Ordering::Less)
    }
}

impl PartialOrd for Cost {
    /// Formal rule PL-Cost: Compare checked execution costs; Group mode comes from Analysis.partial_groups, and ties retain enumeration order.
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        match self.work.compare(&other.work)? {
            Ordering::Equal => match self.lookup_after_expand.cmp(&other.lookup_after_expand) {
                Ordering::Equal => match self.span.compare(&other.span)? {
                    Ordering::Equal => match self.copies.compare(&other.copies)? {
                        Ordering::Equal => Some(
                            (self.stores, self.dispatches).cmp(&(other.stores, other.dispatches)),
                        ),
                        ordering => Some(ordering),
                    },
                    ordering => Some(ordering),
                },
                ordering => Some(ordering),
            },
            ordering => Some(ordering),
        }
    }
}

impl fmt::Display for Cost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "(work={}, lookup_after_expand={}, span={}, copies={}, stores={}, dispatches={})",
            self.work,
            self.lookup_after_expand,
            self.span,
            self.copies,
            self.stores,
            self.dispatches
        )
    }
}

/// Stable type-length identities: scan names denote the operation's result,
/// not the name of an inserted store. Unknown bucket sizes are never capacities.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Size {
    Constant(u128),
    Input(String),
    Scan(String),
    Unknown(String),
    Add(Box<Size>, Box<Size>),
    CeilDiv(Box<Size>, usize),
}

impl Size {
    fn from_len(length: &Len, identity: &str) -> Self {
        match length {
            Len::Lit(n) => Self::Constant(*n as u128),
            Len::Input(name) => Self::Input(name.clone()),
            Len::Scan(_) => Self::Scan(identity.into()),
            Len::Unknown(_) => Self::Unknown(identity.into()),
            Len::Add(a, b) => Self::Add(
                Box::new(Self::from_len(a, identity)),
                Box::new(Self::from_len(b, identity)),
            ),
            Len::CeilDiv(inner, n) => Self::CeilDiv(Box::new(Self::from_len(inner, identity)), *n),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Partition {
    driver: Size,
    rows: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Atom {
    One,
    Positions(Size),
    /// `part` is the largest actual part, not an average bucket cardinality.
    /// Ordinary depth is ceil(part/lanes). For nonempty inputs scan depth is
    /// ceil(part/lanes) + ceil(log2(min(part,lanes))); empty inputs have depth
    /// zero. One effective lane instead normalizes to all input positions,
    /// since it must process every part; a whole-width scan is logarithmic.
    Depth {
        size: Size,
        partition: Option<Partition>,
        lanes: usize,
        scan: bool,
    },
    Max(Vec<Sum>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Sum(BTreeMap<Atom, u128>);

/// Whether the machine level at `path` (from the root) executes host Rust;
/// an absent path is the host.
fn host_rust(root: &cq_lang_sequence::LevelNode, path: &[String]) -> bool {
    let mut node = root;
    for name in path.iter().skip(1) {
        match node.children.iter().find(|child| symbol_name(&child.name) == *name) {
            Some(child) => node = child,
            None => return true,
        }
    }
    node.host_rust
}

fn overflow() -> syn::Error {
    syn::Error::new(
        proc_macro2::Span::call_site(),
        "PL-Cost: symbolic coefficient overflow",
    )
}

impl Sum {
    fn atom(atom: Atom, coefficient: u128) -> Self {
        let mut result = Self::default();
        if coefficient != 0 {
            result.0.insert(atom, coefficient);
        }
        result
    }

    fn positions(size: &Size) -> syn::Result<Self> {
        match size {
            Size::Constant(n) => Ok(Self::atom(Atom::One, *n)),
            Size::Add(a, b) => {
                let mut sum = Self::positions(a)?;
                sum.add(&Self::positions(b)?)?;
                Ok(sum)
            }
            _ => Ok(Self::atom(Atom::Positions(size.clone()), 1)),
        }
    }

    fn add(&mut self, other: &Self) -> syn::Result<()> {
        for (atom, coefficient) in &other.0 {
            let entry = self.0.entry(atom.clone()).or_default();
            *entry = entry.checked_add(*coefficient).ok_or_else(overflow)?;
        }
        Ok(())
    }

    fn maximum(mut alternatives: Vec<Self>) -> Self {
        alternatives.sort();
        alternatives.dedup();
        let mut retained: Vec<Self> = Vec::new();
        for alternative in alternatives {
            if retained
                .iter()
                .any(|current| alternative.proven_leq(current, &mut 4096))
            {
                continue;
            }
            retained.retain(|current| !current.proven_leq(&alternative, &mut 4096));
            retained.push(alternative);
        }
        match retained.len() {
            0 => Self::default(),
            1 => retained.pop().expect("one alternative"),
            _ => Self::atom(Atom::Max(retained), 1),
        }
    }

    fn compare(&self, other: &Self) -> Option<Ordering> {
        if self == other {
            return Some(Ordering::Equal);
        }
        match (
            self.proven_leq(other, &mut 4096),
            other.proven_leq(self, &mut 4096),
        ) {
            (true, true) => Some(Ordering::Equal),
            (true, false) => Some(Ordering::Less),
            (false, true) => Some(Ordering::Greater),
            _ => None,
        }
    }

    /// Bounded coefficient matching proves an inequality or gives up. It never
    /// substitutes sample cardinalities and never multiplies coefficients.
    fn proven_leq(&self, other: &Self, budget: &mut usize) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        if self == other || self.0.is_empty() {
            return true;
        }
        if let Some((Atom::Max(branches), 1)) = self.single() {
            return branches
                .iter()
                .all(|branch| branch.proven_leq(other, budget));
        }
        if let Some((Atom::Max(branches), 1)) = other.single()
            && branches
                .iter()
                .any(|branch| self.proven_leq(branch, budget))
        {
            return true;
        }
        let mut available: Vec<_> = other.0.iter().map(|(atom, n)| (atom, *n)).collect();
        for (atom, coefficient) in &self.0 {
            let mut needed = *coefficient;
            // Exact terms first; do not spend their coefficients on weaker bounds.
            for exact in [true, false] {
                for (candidate, remaining) in &mut available {
                    if needed == 0 {
                        break;
                    }
                    if *budget == 0 {
                        return false;
                    }
                    *budget -= 1;
                    if (*candidate == atom) != exact || *remaining == 0 {
                        continue;
                    }
                    if atom_leq(atom, candidate, budget) {
                        let taken = needed.min(*remaining);
                        needed -= taken;
                        *remaining -= taken;
                    }
                }
            }
            if needed != 0 {
                return false;
            }
        }
        true
    }

    fn single(&self) -> Option<(&Atom, u128)> {
        if self.0.len() != 1 {
            return None;
        }
        self.0
            .first_key_value()
            .map(|(atom, coefficient)| (atom, *coefficient))
    }
}

fn atom_leq(left: &Atom, right: &Atom, budget: &mut usize) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    if left == right {
        return true;
    }
    match (left, right) {
        (
            Atom::Depth {
                size: a,
                partition: ap,
                lanes: aw,
                scan: ac,
            },
            Atom::Depth {
                size: b,
                partition: bp,
                lanes: bw,
                scan: bc,
            },
        ) => {
            a == b
                && ac == bc
                && (aw == bw || *bw == 1)
                && (ap == bp
                    || bp.is_none()
                    || matches!((ap, bp), (Some(a), Some(b)) if a.driver == b.driver && b.rows % a.rows == 0))
        }
        (Atom::Depth { size, .. }, Atom::Positions(other)) => size == other,
        (Atom::Max(branches), _) => branches
            .iter()
            .all(|branch| branch.proven_leq(&Sum::atom(right.clone(), 1), budget)),
        (_, Atom::Max(branches)) => branches
            .iter()
            .any(|branch| Sum::atom(left.clone(), 1).proven_leq(branch, budget)),
        _ => false,
    }
}

#[derive(Clone)]
enum Layer {
    Tile { parents: Size },
    Bucket { parents: Size },
    KeyPart { parts: usize, lanes: usize },
}

#[derive(Clone)]
struct Fact {
    size: Size,
    result: String,
    layers: Vec<Layer>,
    partition: Option<Partition>,
    work: Sum,
    span: Sum,
    local_span: Sum,
    expands: usize,
    lookup_after_expand: usize,
}

impl Fact {
    fn evaluate(&mut self, size: &Size, level: &LevelNode, scan: bool) -> syn::Result<()> {
        self.work.add(&Sum::positions(size)?)?;
        self.advance(size, level, scan)
    }

    /// Advance the dependency chain without inventing row-expression work for
    /// organizational operations such as routing and publication.
    fn advance(&mut self, size: &Size, level: &LevelNode, scan: bool) -> syn::Result<()> {
        let lanes = self
            .layers
            .iter()
            .rev()
            .find_map(|layer| match layer {
                Layer::KeyPart { lanes, .. } => Some(*lanes),
                _ => None,
            })
            .unwrap_or_else(|| level.width.unwrap_or(1))
            .max(1);
        self.advance_with_lanes(size, lanes, scan)
    }

    fn advance_with_lanes(&mut self, size: &Size, lanes: usize, scan: bool) -> syn::Result<()> {
        // A one-part covering view contains the entire input, not a smaller
        // maximum bucket. Normalize the identity before symbolic comparison.
        let partition = self
            .partition
            .as_ref()
            .filter(|partition| partition.rows != 1);
        let depth = if lanes == 1 {
            Sum::positions(size)?
        } else if matches!(size, Size::Constant(0)) {
            Sum::default()
        } else if let Size::Constant(n) = size
            && partition.is_none()
        {
            let lanes = lanes as u128;
            let waves = n / lanes + u128::from(n % lanes != 0);
            let reduction = if scan {
                u128::from(u128::BITS - ((*n).min(lanes) - 1).leading_zeros())
            } else {
                0
            };
            Sum::atom(
                Atom::One,
                waves.checked_add(reduction).ok_or_else(overflow)?,
            )
        } else {
            Sum::atom(
                Atom::Depth {
                    size: size.clone(),
                    partition: partition.cloned(),
                    lanes,
                    scan,
                },
                1,
            )
        };
        self.span.add(&depth)?;
        self.local_span.add(&depth)
    }
}

#[derive(Default)]
struct ConstructorCursor {
    tile: usize,
    group: usize,
}

struct Evaluator<'a> {
    physical: &'a physical::Program,
    structures_analysis: &'a structures::Analysis,
    program: &'a Program,
    analysis: &'a Analysis,
    facts: BTreeMap<String, Fact>,
    scheduler_parts: usize,
}

impl Evaluator<'_> {
    fn input_size(&self, name: &str) -> Size {
        if let Some(rows) = self.program.evidence.count(name) {
            return Size::Constant(rows as u128);
        }
        if let Some(definition) = self
            .physical
            .program
            .definitions
            .iter()
            .find(|definition| symbol_name(&definition.name) == name)
        {
            match &definition.operator {
                Operator::Unit(_) => return Size::Constant(1),
                Operator::Rename(rename) => {
                    if let Some(rows) = self.program.evidence.count(&symbol_name(&rename.relation))
                    {
                        return Size::Constant(rows as u128);
                    }
                }
                _ => {}
            }
        }
        Size::Input(name.into())
    }

    fn term(
        &self,
        term: &Term,
        owner: &str,
        level: &LevelNode,
        tile: &mut ConstructorCursor,
    ) -> syn::Result<Fact> {
        match term {
            Term::Rows(name) => {
                let result = symbol_name(name);
                let size = self.input_size(&result);
                let mut fact = Fact {
                    size: size.clone(),
                    result,
                    layers: Vec::new(),
                    partition: None,
                    work: Sum::default(),
                    span: Sum::default(),
                    local_span: Sum::default(),
                    expands: 0,
                    lookup_after_expand: 0,
                };
                fact.evaluate(&size, level, false)?;
                Ok(fact)
            }
            Term::Ref(name) => {
                let mut fact = self.facts[&symbol_name(name)].clone();
                if self.program.sequence.definitions.iter().any(|definition| {
                    definition.name == *name && matches!(definition.term, Term::Store { .. })
                }) {
                    fact.work = Sum::default();
                    fact.local_span = Sum::default();
                    fact.expands = 0;
                    fact.lookup_after_expand = 0;
                }
                Ok(fact)
            }
            Term::Store { inner, .. } => {
                let separated = symbol_name(&level.name) != "host" && !level.collaborative;
                let producer = if separated && level.children.len() == 1 {
                    &level.children[0]
                } else {
                    level
                };
                let mut fact = self.term(inner, owner, producer, tile)?;
                let publication = self.analysis.publications.get(owner).filter(|_| {
                    self.program.sequence.definitions.iter().any(|definition| {
                        symbol_name(&definition.name) == owner
                            && std::ptr::eq(&definition.term, term)
                    })
                });
                if !matches!(
                    publication,
                    Some(
                        Publication::BorrowHost { .. }
                            | Publication::Alias { .. }
                            | Publication::OwnRows { staged: true }
                            | Publication::DeferredRows { .. }
                    )
                ) && self
                    .structures_analysis
                    .built
                    .get(&fact.result)
                    .is_some_and(|providers| !providers.is_empty())
                {
                    // Provider insertion evaluates rows; copying their carrier
                    // is separately accounted as retained publication traffic.
                    let size = fact.size.clone();
                    fact.evaluate(&size, producer, false)?;
                }
                // A collaborative scratch store does not close the enclosing
                // dispatch's partition; separated publication does.
                if separated {
                    fact.partition = None;
                }
                Ok(fact)
            }
            Term::Tile { n, inner, .. } => {
                let distribute = self
                    .analysis
                    .tilings
                    .get(owner)
                    .and_then(|kinds| kinds.get(tile.tile))
                    == Some(&Tiling::Distribute);
                tile.tile += 1;
                let mut fact = self.term(inner, owner, level, tile)?;
                if distribute {
                    fact.partition = Some(Partition {
                        driver: fact.size.clone(),
                        rows: *n,
                    });
                }
                fact.layers.push(Layer::Tile {
                    parents: Size::CeilDiv(Box::new(fact.size.clone()), *n),
                });
                Ok(fact)
            }
            Term::PartitionK { parts, inner, .. } => {
                let mut fact = self.term(inner, owner, level, tile)?;
                // Routing schedules the complete flat publication anew. An
                // ancestor's contiguous tiles cannot reduce the total volume
                // processed by this pool's effective lanes a second time.
                fact.partition = None;
                if *parts == 1 {
                    // The singleton cover is an identity view: native provider
                    // Build has no hashing, routing pass, or bucket publication.
                    fact.layers.push(Layer::KeyPart { parts: 1, lanes: 1 });
                    return Ok(fact);
                }
                let size = fact.size.clone();
                let collective = self
                    .program
                    .sequence
                    .definitions
                    .iter()
                    .find(|definition| symbol_name(&definition.name) == owner)
                    .is_some_and(|definition| streamed_collective(&definition.term));
                if collective && !matches!(size, Size::Constant(_)) {
                    // A streamed collective consumes every routed row. Charge
                    // its routing pass in amortized bandwidth, rather than
                    // requiring a literal row count to exploit any parallelism.
                    // Retained providers cannot use this estimate: their build
                    // may be tiny compared with the stream probing them.
                    fact.layers.push(Layer::KeyPart {
                        parts: *parts,
                        lanes: (*parts / 2).max(1),
                    });
                } else {
                    // Known inputs and retained providers pay the complete
                    // routing pass plus every bucket publication, even empty.
                    fact.layers.push(Layer::KeyPart {
                        parts: *parts,
                        lanes: *parts,
                    });
                    fact.advance(&size, level, false)?;
                    let setup = Sum::atom(Atom::One, *parts as u128);
                    fact.span.add(&setup)?;
                    fact.local_span.add(&setup)?;
                }
                Ok(fact)
            }
            Term::Lookup {
                provider,
                keys,
                inner,
            } => {
                let mut fact = self.term(inner, owner, level, tile)?;
                fact.lookup_after_expand = fact
                    .lookup_after_expand
                    .checked_add(fact.expands)
                    .ok_or_else(overflow)?;
                let size = fact.size.clone();
                fact.evaluate(&size, level, false)?;
                let mut keys: Vec<_> = keys.iter().map(symbol_name).collect();
                keys.sort();
                let provider = symbol_name(provider);
                let result = self.physical.program.definitions.iter().find(|definition| {
                    matches!(&definition.operator, Operator::Probe(_, keyed) | Operator::Merge(_, keyed)
                        if symbol_name(&keyed.left) == fact.result && symbol_name(&keyed.right) == provider
                        && { let mut columns: Vec<_> = keyed.columns.iter().map(symbol_name).collect(); columns.sort(); columns == keys })
                }).map(|definition| symbol_name(&definition.name))
                    .unwrap_or_else(|| format!("lookup({provider},{keys:?},{})", fact.result));
                fact.layers.push(Layer::Bucket { parents: size });
                fact.size = Size::Unknown(result.clone());
                fact.result = result;
                Ok(fact)
            }
            Term::Map(name, inner) | Term::Compact(name, inner) => {
                // A membership lookup tests one parent position; it does not
                // enumerate (or guess the cardinality of) the matching bucket.
                let filtering_lookup = matches!(term, Term::Compact(_, inner)
                    if matches!(inner.as_ref(), Term::Lookup { .. }));
                let inner = if matches!(term, Term::Compact(_, _)) {
                    if let Term::Lookup { inner, .. } = inner.as_ref() {
                        inner.as_ref()
                    } else {
                        inner.as_ref()
                    }
                } else {
                    inner.as_ref()
                };
                let mut fact = self.term(inner, owner, level, tile)?;
                if filtering_lookup {
                    fact.lookup_after_expand = fact
                        .lookup_after_expand
                        .checked_add(fact.expands)
                        .ok_or_else(overflow)?;
                }
                let size = fact.size.clone();
                fact.evaluate(&size, level, false)?;
                let result = symbol_name(name);
                let mut current = result.clone();
                let mut changes_length = false;
                let mut nested = false;
                // A PH-Witness probe searches for one witness per parent; it
                // yields each parent at most once and never expands.
                let witness = self.structures_analysis.bounded_witnesses.contains_key(&result);
                while current != fact.result {
                    let Some(definition) = self
                        .physical
                        .program
                        .definitions
                        .iter()
                        .find(|definition| symbol_name(&definition.name) == current)
                    else {
                        break;
                    };
                    changes_length |= !matches!(
                        definition.operator,
                        Operator::Rename(_) | Operator::Project(_) | Operator::Unit(_)
                    );
                    nested |= !witness && matches!(
                        definition.operator,
                        Operator::Probe(_, _) | Operator::Merge(_, _)
                    );
                    let Some(input) = definition.operator.input() else {
                        break;
                    };
                    current = symbol_name(input);
                }
                if nested {
                    fact.layers.push(Layer::Bucket { parents: size });
                    fact.size = Size::Unknown(result.clone());
                } else if changes_length || matches!(term, Term::Compact(_, _)) {
                    fact.size = Size::Scan(result.clone());
                }
                fact.result = result;
                Ok(fact)
            }
            Term::Flatten(inner) => {
                let mut fact = self.term(inner, owner, level, tile)?;
                if let Some(Layer::Bucket { parents }) = fact.layers.pop() {
                    fact.expands = fact.expands.checked_add(1).ok_or_else(overflow)?;
                    // Offsets scan one length per parent; enumeration evaluates
                    // the resulting payload positions. Neither is output count.
                    fact.evaluate(&parents, level, true)?;
                    if let Size::Unknown(identity) = &fact.size {
                        fact.size = Size::Scan(identity.clone());
                    }
                    let size = fact.size.clone();
                    fact.evaluate(&size, level, false)?;
                }
                // Flattening a tile is only a view: no new row evaluations.
                Ok(fact)
            }
            Term::Group(name, inner) => {
                let partial = self.analysis.partial_groups[owner][tile.group];
                tile.group += 1;
                let mut fact = self.term(inner, owner, level, tile)?;
                // A scalar collective consumes the joined stream, not each
                // previously flattened tile independently. Only an explicit
                // nesting layer gives it partition-local inputs.
                if fact.layers.is_empty() {
                    fact.partition = None;
                }
                let global = self
                    .physical
                    .program
                    .definitions
                    .iter()
                    .find(|definition| definition.name == *name)
                    .is_some_and(|definition| {
                        matches!(&definition.operator,
                        Operator::Group(group) if group.keys.is_empty())
                    });
                let contiguous = !fact.layers.is_empty()
                    && fact
                        .layers
                        .iter()
                        .all(|layer| !matches!(layer, Layer::KeyPart { .. }));
                let size = fact.size.clone();
                let amortized_merge = partial && global && !matches!(size, Size::Constant(_));
                if partial && (contiguous || amortized_merge) {
                    // One accumulator per scheduler task owns all its logical
                    // tiles; tile grain does not create additional processors.
                    // With unknown input size, a scalar host merge follows
                    // routing's amortized-bandwidth convention: charge it by
                    // halving fold throughput, rather than dropping its cost.
                    let lanes = fact
                        .layers
                        .iter()
                        .rev()
                        .find_map(|layer| match layer {
                            Layer::KeyPart { lanes, .. } => Some(*lanes),
                            _ => None,
                        })
                        .unwrap_or(self.scheduler_parts);
                    let lanes = if amortized_merge {
                        (lanes / 2).max(1)
                    } else {
                        lanes
                    };
                    fact.partition = None;
                    fact.work.add(&Sum::positions(&size)?)?;
                    fact.advance_with_lanes(&size, lanes, true)?;
                } else {
                    fact.evaluate(&size, level, true)?;
                }
                fact.result = symbol_name(name);
                let groups = if global {
                    Size::Constant(1)
                } else {
                    self.program
                        .evidence
                        .count(&fact.result)
                        .or_else(|| self.program.evidence.count(owner))
                        .map(|count| Size::Constant(count as u128))
                        .unwrap_or_else(|| Size::Scan(format!("group({})", fact.result)))
                };
                if partial && !amortized_merge {
                    // Host merge combines aggregate states, not original row
                    // expressions. Charge its serial dependency span just as
                    // routing charges organizational work. Unknown groups stay
                    // symbolic; no cardinality sample makes this merge free.
                    let merge = if let Size::Constant(groups) = &groups {
                        let mut states = groups
                            .checked_mul(self.scheduler_parts as u128)
                            .ok_or_else(overflow)?;
                        if !global && let Size::Constant(rows) = &size {
                            states = states.min(*rows);
                        }
                        Sum::atom(Atom::One, states)
                    } else {
                        Sum::atom(
                            Atom::Positions(groups.clone()),
                            self.scheduler_parts as u128,
                        )
                    };
                    fact.span.add(&merge)?;
                    fact.local_span.add(&merge)?;
                }
                if global || partial {
                    fact.layers.clear();
                    fact.partition = None;
                }
                fact.size = groups;
                Ok(fact)
            }
            Term::Fold(_, inner) | Term::Canon(inner) => {
                let mut fact = self.term(inner, owner, level, tile)?;
                if matches!(term, Term::Canon(_)) && fact.layers.is_empty() {
                    // Contiguous tiles do not establish key disjointness:
                    // canonicalizing their flattened stream is a global pass.
                    fact.partition = None;
                }
                let size = fact.size.clone();
                fact.evaluate(&size, level, true)?;
                fact.size = if matches!(term, Term::Fold(_, _)) {
                    match fact.layers.last() {
                        None => Size::Constant(1),
                        Some(Layer::Tile { parents } | Layer::Bucket { parents, .. }) => {
                            parents.clone()
                        }
                        Some(Layer::KeyPart { parts, .. }) => Size::Constant(*parts as u128),
                    }
                } else {
                    Size::Scan(format!("canon({})", fact.result))
                };
                Ok(fact)
            }
            Term::Union(arms) => {
                let mut facts = arms.iter().map(|arm| self.term(arm, owner, level, tile));
                let mut fact = facts.next().expect("checked nonempty union")?;
                let mut spans = vec![fact.span.clone()];
                let mut local_spans = vec![fact.local_span.clone()];
                for next in facts {
                    let next = next?;
                    fact.expands = fact.expands.max(next.expands);
                    fact.lookup_after_expand = fact
                        .lookup_after_expand
                        .checked_add(next.lookup_after_expand)
                        .ok_or_else(overflow)?;
                    fact.size = Size::Add(Box::new(fact.size), Box::new(next.size));
                    fact.work.add(&next.work)?;
                    spans.push(next.span);
                    local_spans.push(next.local_span);
                }
                fact.span = Sum::maximum(spans);
                fact.local_span = Sum::maximum(local_spans);
                fact.partition = None;
                Ok(fact)
            }
            Term::Choose(arms) => {
                let mut facts = arms
                    .iter()
                    .map(|(_, arm)| self.term(arm, owner, level, tile));
                let mut fact = facts.next().expect("checked exhaustive choice")?;
                let mut works = vec![fact.work.clone()];
                let mut spans = vec![fact.span.clone()];
                let mut local_spans = vec![fact.local_span.clone()];
                for next in facts {
                    let next = next?;
                    fact.expands = fact.expands.max(next.expands);
                    fact.lookup_after_expand =
                        fact.lookup_after_expand.max(next.lookup_after_expand);
                    works.push(next.work);
                    spans.push(next.span);
                    local_spans.push(next.local_span);
                    if fact.size != next.size {
                        fact.size = Size::from_len(&self.analysis.lengths[owner], &fact.result);
                    }
                    if fact.partition != next.partition {
                        fact.partition = None;
                    }
                }
                fact.work = Sum::maximum(works);
                fact.span = Sum::maximum(spans);
                fact.local_span = Sum::maximum(local_spans);
                Ok(fact)
            }
        }
    }
}
fn streamed_collective(term: &Term) -> bool {
    match term {
        Term::Canon(_) | Term::Group(_, _) => true,
        Term::Store { inner, .. } | Term::Flatten(inner) => streamed_collective(inner),
        _ => false,
    }
}

fn count_stores(term: &Term) -> syn::Result<usize> {
    match term {
        Term::Store { inner, .. } => count_stores(inner)?.checked_add(1).ok_or_else(overflow),
        Term::Map(_, inner)
        | Term::Compact(_, inner)
        | Term::Flatten(inner)
        | Term::Fold(_, inner)
        | Term::Group(_, inner)
        | Term::Canon(inner)
        | Term::Tile { inner, .. }
        | Term::PartitionK { inner, .. }
        | Term::Lookup { inner, .. } => count_stores(inner),
        Term::Union(arms) => arms.iter().try_fold(0usize, |sum, arm| {
            sum.checked_add(count_stores(arm)?).ok_or_else(overflow)
        }),
        Term::Choose(arms) => arms.iter().try_fold(0usize, |sum, (_, arm)| {
            sum.checked_add(count_stores(arm)?).ok_or_else(overflow)
        }),
        Term::Rows(_) | Term::Ref(_) => Ok(0),
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Constant(n) => write!(f, "{n}"),
            Self::Input(name) => write!(f, "len({name})"),
            Self::Scan(name) => write!(f, "scan({name})"),
            Self::Unknown(name) => write!(f, "unknown({name})"),
            Self::Add(a, b) => write!(f, "({a}+{b})"),
            Self::CeilDiv(inner, n) => write!(f, "ceil({inner}/{n})"),
        }
    }
}

impl fmt::Display for Sum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return f.write_str("0");
        }
        for (index, (atom, coefficient)) in self.0.iter().enumerate() {
            if index != 0 {
                f.write_str(" + ")?;
            }
            if *coefficient != 1 || matches!(atom, Atom::One) {
                write!(f, "{coefficient}")?;
            }
            if *coefficient != 1 && !matches!(atom, Atom::One) {
                f.write_str("*")?;
            }
            match atom {
                Atom::One => {}
                Atom::Positions(size) => write!(f, "{size}")?,
                Atom::Depth {
                    size,
                    partition,
                    lanes,
                    scan,
                } => {
                    f.write_str(if *scan { "scan_depth(" } else { "depth(" })?;
                    if let Some(partition) = partition {
                        write!(f, "maxpart({size};{};{})", partition.driver, partition.rows)?;
                    } else {
                        write!(f, "{size}")?;
                    }
                    write!(f, ";lanes={lanes})")?;
                }
                Atom::Max(branches) => {
                    f.write_str("max(")?;
                    for (index, branch) in branches.iter().enumerate() {
                        if index != 0 {
                            f.write_str(", ")?;
                        }
                        write!(f, "{branch}")?;
                    }
                    f.write_str(")")?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    include!("../tests/support/mod.rs");
    use cq_lang_sequence::structures::{Program as Structures, physical::Program as Physical};
    use quote::quote;

    fn sequential() -> Machine {
        Machine {
            refine: None,
            root_partition: None,
            layout: None,
            name: syn::parse_quote!(target),
            items: 1,
            key_partition_threshold: 65536,
            key_partition_cache_threshold: 6 * 1024 * 1024,
            root: LevelNode {
                shared_bytes: None,
                name: syn::parse_quote!(host),
                host_rust: true,
                collaborative: false,
                dynamic: false,
                width: None,
                children: Vec::new(),
            },
        }
    }

    fn program(body: proc_macro2::TokenStream) -> (Physical, Structures, Program) {
        fixture! {
            physical {
                relation R(a:i32);
                r = pipe canon rename R {a -> a};
                return r as answer(a);
            }
            structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; } r host scan = @reader as Reader []; r canon = host; }
            sequence { #body }
        }
    }

    #[test]
    fn only_growing_flattens_contribute_lookup_inversions() {
        let (source_physical, source_structures, source) = program(quote!(input = rows r;));
        let analysis = cq_lang_sequence::contract::check(&source_physical, &source_structures, &source).unwrap();
        let structures_analysis = structures::contract::check(&source_physical, &source_structures).unwrap();
        let evaluator = Evaluator {
            physical: &source_physical,
            structures_analysis: &structures_analysis,
            program: &source,
            analysis: &analysis,
            facts: BTreeMap::new(),
            scheduler_parts: 1,
        };
        let level = sequential().root;
        let delayed: Term = syn::parse_quote!(flatten lookup r [a] flatten lookup r [a] rows r);
        let early: Term = syn::parse_quote!(flatten flatten lookup r [a] lookup r [a] rows r);
        let partition: Term = syn::parse_quote!(flatten lookup r [a] flatten tile 8 rows r);
        assert_eq!(
            evaluator
                .term(&delayed, "test", &level, &mut ConstructorCursor::default())
                .unwrap()
                .lookup_after_expand,
            1
        );
        assert_eq!(
            evaluator
                .term(&early, "test", &level, &mut ConstructorCursor::default())
                .unwrap()
                .lookup_after_expand,
            0
        );
        assert_eq!(
            evaluator
                .term(
                    &partition,
                    "test",
                    &level,
                    &mut ConstructorCursor::default()
                )
                .unwrap()
                .lookup_after_expand,
            0
        );
    }

    #[test]
    fn one_lane_span_is_exactly_all_part_work_not_a_maxpart_bound() {
        for size in [Size::Input("r".into()), Size::Scan("expanded".into())] {
            for parts in [1, 3, 16] {
                for scan in [false, true] {
                    let mut fact = Fact {
                        size: size.clone(),
                        result: "r".into(),
                        layers: Vec::new(),
                        partition: Some(Partition {
                            driver: Size::Input("r".into()),
                            rows: parts,
                        }),
                        work: Sum::default(),
                        span: Sum::default(),
                        local_span: Sum::default(),
                        expands: 0,
                        lookup_after_expand: 0,
                    };
                    fact.advance_with_lanes(&size, 1, scan).unwrap();
                    assert_eq!(fact.span, Sum::positions(&size).unwrap());
                    assert_eq!(fact.local_span, fact.span);
                }
            }
        }
    }

    #[test]
    fn real_key_input_copies_pay_retained_traffic_but_aliases_do_not() {
        let (alias_physical, alias_structures, mut alias) = program(quote! {
            source = store canon rows r;
            source_parts = partition_k[a](4) source;
            out = store source;
            result = flatten partition_k[a](4) out;
        });
        alias.graded = Some(syn::parse_quote! {
            graded target {
                source at host; source_parts at device.block;
                out at host; result at device.block;
            }
        });
        let mut machine = device();
        machine.root.children[0].width = Some(4);
        let mut copied = alias.clone();
        copied.sequence.definitions[2].term = syn::parse_quote!(store flatten tile 8 source);
        let alias_analysis = cq_lang_sequence::contract::check(&alias_physical, &alias_structures, &alias).unwrap();
        let copied_analysis = cq_lang_sequence::contract::check(&alias_physical, &alias_structures, &copied).unwrap();
        assert_eq!(
            alias_analysis.publications["out"],
            Publication::Alias {
                source: "source".into()
            },
        );
        assert_eq!(
            copied_analysis.publications["out"],
            Publication::OwnRows { staged: true },
        );
        let alias = cost(&alias_physical, &alias_structures, &alias, &machine).unwrap();
        let copied = cost(&alias_physical, &alias_structures, &copied, &machine).unwrap();
        assert_eq!(alias.work, copied.work, "copying is not a row expression");
        assert_eq!(alias.span, copied.span);
        assert_eq!(alias.copies.compare(&copied.copies), Some(Ordering::Less));
        assert!(alias.better_than(&copied));
    }

    #[test]
    fn deferred_raw_rows_keep_worst_case_owned_publication_cost() {
        let (physical, structures, program) = fixture! {
            physical {
                relation R(a:i32); relation P(a:i32);
                r = pipe canon rename R {a -> a};
                selected = let select r if (a > 0);
                probe = pipe rename P {a -> a};
                out = let canon probe first [a] probe,selected;
                return out as answer(a);
            }
            structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; sharded = ::cq_storage::sharded::Sharded<_> { reads [], build typed, routed 0, shared }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                r host scan = @reader as Reader [];
                r canon = host;
                selected = @sharded(@provider as Provider) as ::cq_storage::sharded::Sharded<Provider> [a];
                probe host scan = @reader as Reader [];
                out rows = @sort as ::cq_storage::dedup::Sort;
                out canon = rows;
            }
            sequence {
                input = store compact selected rows r;
                selected = store choose [
                    workers < 2 => partition_k[a](1) input,
                    len input < 8 => partition_k[a](1) input,
                    else => partition_k[a](4) input
                ];
                out = flatten lookup selected [a] rows probe;
            }
            graded target {
                input at host;
                selected at device;
                out at device.block;
            }
        };
        let mut machine = device();
        machine.root.children[0].width = Some(4);
        let mut analysis = cq_lang_sequence::check_grading(&physical, &structures, &program, &machine).unwrap();
        assert_eq!(
            analysis.publications["input"],
            Publication::DeferredRows {
                consumer: "selected".into()
            }
        );
        let deferred = Cost::from_analysis(&physical, &structures, &program, &machine, &analysis).unwrap();
        analysis
            .publications
            .insert("input".into(), Publication::OwnRows { staged: true });
        let owned = Cost::from_analysis(&physical, &structures, &program, &machine, &analysis).unwrap();
        assert_eq!(deferred, owned, "fusion is not a planner cost discount");
        assert_ne!(deferred.copies, Sum::default());
    }

    #[test]
    fn aliases_and_partition_views_do_not_add_evaluated_positions() {
        let (plain_physical, plain_structures, plain) = program(quote!(a = store rows r; output reserve;));
        let (aliased_physical, aliased_structures, aliased) = program(quote!(source = rows r; a = store source; output reserve;));
        let (tiled_physical, tiled_structures, tiled) = program(quote!(a = store flatten tile 8 rows r; output reserve;));
        let expected = cost(&plain_physical, &plain_structures, &plain, &sequential()).unwrap();
        assert_eq!(cost(&aliased_physical, &aliased_structures, &aliased, &sequential()).unwrap(), expected);
        let tiled = cost(&tiled_physical, &tiled_structures, &tiled, &sequential()).unwrap();
        assert_eq!(tiled.work, expected.work);
        assert_eq!(expected.span, tiled.span);
        assert_eq!(expected.copies.compare(&tiled.copies), Some(Ordering::Less));
    }

    #[test]
    fn a_fold_evaluates_its_input_not_its_single_output() {
        // BE-Output: the fold is a non-final definition beside the returned answer.
        let (plain_physical, plain_structures, plain) = program(quote!(answer = store rows r; output reserve;));
        let (folded_physical, folded_structures, folded) =
            program(quote!(a = store fold count rows r; answer = store rows r; output reserve;));
        let plain = cost(&plain_physical, &plain_structures, &plain, &sequential()).unwrap();
        let evaluated = cost(&folded_physical, &folded_structures, &folded, &sequential()).unwrap();
        let mut expected = Sum::positions(&Size::Input("r".into())).unwrap();
        expected.add(&expected.clone()).unwrap();
        let mut work = plain.work.clone();
        work.add(&expected).unwrap();
        assert_eq!(evaluated.work, work);
        let mut copies = plain.copies.clone();
        copies.add(&Sum::positions(&Size::Constant(1)).unwrap()).unwrap();
        assert_eq!(evaluated.copies, copies);
        assert_eq!(evaluated.span, expected);
    }

    #[test]
    fn independent_definitions_take_maximum_span_not_sum() {
        let (independent_physical, independent_structures, independent) = program(quote!(
            a = store rows r;
            b = store rows r;
            output reserve;
        ));
        let evaluated = cost(&independent_physical, &independent_structures, &independent, &sequential()).unwrap();
        let one = Sum::positions(&Size::Input("r".into())).unwrap();
        let mut two = one.clone();
        two.add(&one).unwrap();
        assert_eq!(evaluated.work, two);
        assert_eq!(evaluated.span, one);
        assert_eq!(evaluated.stores, 2);
    }

    #[test]
    fn unused_pure_views_are_not_evaluated() {
        let (plain_physical, plain_structures, plain) = program(quote!(a = store rows r; output reserve;));
        let (unused_physical, unused_structures, unused) = program(quote!(unused = map r rows r; a = store rows r; output reserve;));
        assert_eq!(
            cost(&plain_physical, &plain_structures, &plain, &sequential()).unwrap(),
            cost(&unused_physical, &unused_structures, &unused, &sequential()).unwrap()
        );
    }

    #[test]
    fn count_records_producer_replay_but_not_materialized_dependencies() {
        let (reserve_physical, reserve_structures, reserve) = program(quote!(source = store rows r; a = store map r source; output reserve;));
        let (count_physical, count_structures, count) = program(quote!(source = store rows r; a = store map r source; output count;));
        let first = cost(&reserve_physical, &reserve_structures, &reserve, &sequential()).unwrap();
        let second = cost(&count_physical, &count_structures, &count, &sequential()).unwrap();
        let mut expected = first.work.clone();
        expected
            .add(&Sum::positions(&Size::Input("r".into())).unwrap())
            .unwrap();
        assert_eq!(second.work, expected);
        assert!(first.better_than(&second));
    }

    fn device() -> Machine {
        let mut machine = sequential();
        machine.items = 4;
        machine.root.children.push(LevelNode {
            shared_bytes: None,
            name: syn::parse_quote!(device),
            host_rust: false,
            collaborative: false,
            dynamic: true,
            width: None,
            children: vec![LevelNode {
                shared_bytes: None,
                name: syn::parse_quote!(block),
                host_rust: false,
                collaborative: true,
                dynamic: false,
                width: Some(8),
                children: vec![LevelNode {
                    shared_bytes: None,
                    name: syn::parse_quote!(lane),
                    host_rust: false,
                    collaborative: false,
                    dynamic: false,
                    width: None,
                    children: Vec::new(),
                }],
            }],
        });
        machine
    }

    fn join(body: proc_macro2::TokenStream) -> (Physical, Structures, Program) {
        fixture! {
            physical {
                relation L(a:i32); relation R(a:i32,b:i32);
                l = pipe rename L {a -> a};
                r = let rename R {a -> a,b -> b};
                j = let canon probe first [a] l,r;
                return j as answer(a,b);
            }
            structures { providers { reader = Reader { reads [exact, range, membership], build inferred }; provider = Provider { reads [exact, range, membership], build inferred }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                l host scan = @reader as Reader [];
                r host scan = @reader as Reader [];
                r = @provider as Provider [a];
                j rows = @sort as ::cq_storage::dedup::Sort;
                j canon = rows;
            }
            sequence {
                left = store rows l;
                right = store rows r;
                result = #body;
                output reserve;
            }
            graded target { left at host; right at host; result at device; }
        }
    }

    #[test]
    fn segmented_b_and_r_like_schedules_dominate_single_part_a() {
        let (a_physical, a_structures, a) = join(quote!(store canon flatten lookup r [a] left));
        let (b_physical, b_structures, b) = join(quote!(store canon flatten flatten lookup r [a] tile 8 left));
        let (r_physical, r_structures, r) = join(quote!(
            store canon flatten flatten tile 32 items 4
                store flatten lookup r [a] tile 8 left
        ));
        let a = cost(&a_physical, &a_structures, &a, &device()).unwrap();
        for (candidate_physical, candidate_structures, candidate) in [
            (b_physical, b_structures, b),
            (r_physical, r_structures, r),
        ] {
            let candidate = cost(&candidate_physical, &candidate_structures, &candidate, &device()).unwrap();
            assert_eq!(
                candidate.work, a.work,
                "partitioning preserves evaluated positions"
            );
            assert!(candidate.better_than(&a), "{candidate} must dominate {a}");
            assert!(candidate.leq(&a));
        }
    }

    #[test]
    fn named_views_preserve_the_enclosing_publication_partition() {
        let (inline_physical, inline_structures, inline) = join(quote!(store canon flatten flatten lookup r [a] tile 8 left));
        let (named_physical, named_structures, mut named) = join(quote!(store canon flatten expanded));
        named.sequence.definitions.insert(
            2,
            cq_lang_sequence::Definition {
                name: syn::parse_quote!(partitioned),
                term: syn::parse_quote!(tile 8 left),
            },
        );
        named.sequence.definitions.insert(
            3,
            cq_lang_sequence::Definition {
                name: syn::parse_quote!(expanded),
                term: syn::parse_quote!(flatten lookup r [a] partitioned),
            },
        );
        named.graded.as_mut().unwrap().grades.extend([
            cq_lang_sequence::Grade {
                name: syn::parse_quote!(partitioned),
                level: vec![syn::parse_quote!(device), syn::parse_quote!(block)],
            },
            cq_lang_sequence::Grade {
                name: syn::parse_quote!(expanded),
                level: vec![syn::parse_quote!(device), syn::parse_quote!(block)],
            },
        ]);
        assert_eq!(
            cost(&named_physical, &named_structures, &named, &device()).unwrap(),
            cost(&inline_physical, &inline_structures, &inline, &device()).unwrap()
        );
    }

    #[test]
    fn unnamed_strip_store_uses_the_store_tiebreaker() {
        let (plain_physical, plain_structures, plain) = join(quote!(store canon flatten flatten lookup r [a] tile 8 left));
        let (segmented_physical, segmented_structures, segmented) = join(quote!(
            store canon flatten flatten tile 32 items 4
                store flatten lookup r [a] tile 8 left
        ));
        let plain = cost(&plain_physical, &plain_structures, &plain, &device()).unwrap();
        let segmented = cost(&segmented_physical, &segmented_structures, &segmented, &device()).unwrap();
        assert_eq!(plain.work, segmented.work);
        assert_eq!(plain.span.compare(&segmented.span), Some(Ordering::Equal));
        assert!(plain.better_than(&segmented));
    }

    #[test]
    fn item_count_does_not_invent_lanes_and_nested_stores_are_counted() {
        let (one_physical, one_structures, one) = join(quote!(
            store canon flatten flatten tile 32 items 1
                store flatten lookup r [a] tile 8 left
        ));
        let (four_physical, four_structures, four) = join(quote!(
            store canon flatten flatten tile 32 items 4
                store flatten lookup r [a] tile 8 left
        ));
        let one = cost(&one_physical, &one_structures, &one, &device()).unwrap();
        let four = cost(&four_physical, &four_structures, &four, &device()).unwrap();
        assert_eq!(one, four);
        assert_eq!(one.stores, 4);
        assert!(one.to_string().contains("maxpart("));
        assert!(one.to_string().contains("scan(j)"));
    }

    #[test]
    fn unknown_lengths_remain_distinct_and_do_not_become_capacities() {
        assert_eq!(
            Size::from_len(&Len::Unknown(Some(1024)), "bucket"),
            Size::Unknown("bucket".into())
        );
        let a = Sum::positions(&Size::Unknown("a".into())).unwrap();
        let b = Sum::positions(&Size::Unknown("b".into())).unwrap();
        assert_eq!(a.compare(&b), None);
        let a = Cost {
            work: a,
            span: Sum::default(),
            copies: Sum::default(),
            lookup_after_expand: 0,
            stores: 0,
            dispatches: 0,
        };
        let b = Cost {
            work: b,
            span: Sum::default(),
            copies: Sum::default(),
            lookup_after_expand: 0,
            stores: 0,
            dispatches: 0,
        };
        assert!(!a.leq(&b));
        assert!(!a.better_than(&b));
    }

    #[test]
    fn coefficient_comparison_does_not_cross_multiply_or_overflow() {
        let a = Sum::atom(Atom::Positions(Size::Input("n".into())), u128::MAX);
        let b = Sum::atom(Atom::Positions(Size::Input("n".into())), u128::MAX - 1);
        assert_eq!(b.compare(&a), Some(Ordering::Less));
        let mut full = a;
        assert!(
            full.add(&Sum::atom(Atom::Positions(Size::Input("n".into())), 1))
                .is_err()
        );
    }

    #[test]
    fn incompatible_part_boundaries_are_not_assumed_to_reduce_skew() {
        let depth = |rows| {
            Sum::atom(
                Atom::Depth {
                    size: Size::Scan("payload".into()),
                    partition: Some(Partition {
                        driver: Size::Input("driver".into()),
                        rows,
                    }),
                    lanes: 8,
                    scan: true,
                },
                1,
            )
        };
        assert_eq!(depth(2).compare(&depth(3)), None);
        assert_eq!(depth(2).compare(&depth(4)), Some(Ordering::Less));
    }

    #[test]
    fn equal_work_uses_span_then_stores_then_dispatches_and_stable_ties() {
        let base = Cost {
            work: Sum::default(),
            span: Sum::default(),
            copies: Sum::default(),
            lookup_after_expand: 0,
            stores: 1,
            dispatches: 1,
        };
        let mut later = base.clone();
        later.dispatches += 1;
        assert!(base.better_than(&later));
        later = base.clone();
        later.stores += 1;
        later.dispatches = 0;
        assert!(base.better_than(&later));
        later = base.clone();
        later.copies = Sum::atom(Atom::One, 1);
        later.stores = 0;
        assert!(base.better_than(&later));
        later = base.clone();
        later.span = Sum::atom(Atom::One, 1);
        later.stores = 0;
        assert!(base.better_than(&later));
        later = base.clone();
        later.lookup_after_expand = 1;
        later.stores = 0;
        later.dispatches = 0;
        assert!(base.better_than(&later));
        assert!(base.leq(&base));
        assert!(!base.better_than(&base));
    }
}
