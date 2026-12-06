//! Complete physical programs with detailed operators and linear read modes.
//!
//! `contract::check` derives headings, source identifier bindings, computed
//! columns, hosts, renames, reads and modes from this program alone. A pipe
//! has exactly one stream read; keyed and repeated reads require retained
//! storage or a host rename. Structures discharges order and uniqueness
//! premises. IX demands and relational erasure belong to the lowering pass.
//!
//! ```text
//! Program ::= "physical" "{" RelationDecl* Captures Fact* Definition* "return" ["canon"] ["dedup"] Ident "as" Atom ";" "}"
//! Fact ::= "consumer" "canonical" ";"
//! Definition ::= Ident "=" Mode ["canon"] Operator ";"
//! Mode ::= "pipe" | "let" | "exists"
//! Operator ::= Unit | Rename | Select | Point | Bounded | Bind | Guard | Project | Group
//!            | ("probe" | "merge" | "semi" | "anti") [Choice] "[" Ident,* "]" Ident "," Ident
//!            | "union" ["any" | "all"] ["fused"] Ident,+ [BlockOrigin]
//! Choice ::= "first" | "smallest" | "eager" | "lazy"
//! ```
//!
//! Point ::= "point" Select; Bounded ::= "@" DemandName BoundedJoin
//! Captures (`cq_syntax::Captures`, A-Capture) are carried unchanged from RA.
//! Unit, Rename, Select, Bind, Guard, Project and Group are shared syntax.
//! The parser accepts any Choice on any keyed operator; `contract::check`
//! requires `probe` first/smallest, `semi`/`anti` eager/lazy, and `merge` no
//! choice with a nonempty key. Erasure drops probe/merge/semi keys; the keyed
//! execution equals erasure only under PH-H-Keys (key set = common heading).
//! Rust expressions are opaque, pure and total by premise. Their unchanged
//! payloads depend only on their free variables; representation choices add no
//! written-order chain or relational predecessor obligations.
//!
//! Relational equality is Leibniz identity, decided by admissible column `==`.
//! Functional extensionality of shared-reference Rust inputs permits canonical
//! projection whenever free variables remain; see the premises in
//! `cq-syntax`.

//! Physical records union canon/plain, test witnesses any/all, fused/retained prefix use, and anti eager/lazy.
//! Defaults preserve written arm order, hoist Rust-free arms, stop test union at a witness, canon binding union, and fuse per-row Rust arms.
//! Plain union defers dedup to a recorded final boundary.
//!
//! Core blocks denote finite sets (`denotation.tex`; a panic violates the totality premise and aborts, it is not a value): `{ B1 } | { B2 }` unions projected
//! answers; `{ B1 } else { B2 }` selects the first nonempty arm. F is the free
//! heading and I the common new interface; other binders remain branch-local.
//! Join distributes over union; fallback is `B1 union (B2 anti_F B1)`.
//! Union siblings are unordered; fallback retains its relational anti steps.
//! Rust expressions never become relational predicates. Actual anti operators
//! and preserved columns prove disjointness; origin flags and literals do not.
//!
use std::collections::{BTreeMap, BTreeSet};

use syn::{Ident, Token, token};

pub use cq_stage::Context;
pub use cq_syntax::{CommaList, symbol_name};
mod bounded;
pub use bounded::Bounded;
pub mod kw {
    pub use cq_syntax::algebra::kw::*;
    syn::custom_keyword!(physical);
    syn::custom_keyword!(pipe);
    syn::custom_keyword!(canon);
    syn::custom_keyword!(probe);
    syn::custom_keyword!(merge);
    syn::custom_keyword!(semi);
    syn::custom_keyword!(point);
    syn::custom_keyword!(exists);
    syn::custom_keyword!(first);
    syn::custom_keyword!(smallest);
    syn::custom_keyword!(eager);
    syn::custom_keyword!(lazy);
    syn::custom_keyword!(any);
    syn::custom_keyword!(all);
    syn::custom_keyword!(fused);
    syn::custom_keyword!(consumer);
    syn::custom_keyword!(canonical);
    syn::custom_keyword!(dedup);
}

#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct Program {
    pub physical_token: kw::physical,
    #[syn(braced)]
    pub brace: token::Brace,
    #[syn(in = brace)]
    pub program: Body,
}

#[derive(Clone, Debug, PartialEq, Eq, syn_derive::ToTokens)]
pub struct Body {
    #[to_tokens(|tokens, declarations| quote::TokenStreamExt::append_all(tokens, declarations))]
    pub declarations: Vec<cq_syntax::RelationDecl>,
    /// Host-once values carried from RA (A-Capture); never heading columns.
    pub captures: cq_syntax::Captures,
    pub consumer_canonical: Option<ConsumerCanonical>,
    #[to_tokens(|tokens, definitions| quote::TokenStreamExt::append_all(tokens, definitions))]
    pub definitions: Vec<Definition>,
    pub return_token: Token![return],
    pub return_canon: Option<kw::canon>,
    /// PH-HeadDedup: the recorded obligation to deduplicate
    /// computed answers at the return boundary. Required when
    /// [`head_collapses`] and the return is not already `canon`; an extra one
    /// is admissible. [`Body::head_dedup`] is the complete obligation.
    pub return_dedup: Option<kw::dedup>,
    pub returned: Ident,
    pub as_token: Token![as],
    pub head: cq_syntax::Atom,
    pub return_semi: Token![;],
}


impl Body {
    /// PH-HeadDedup: the recorded return-boundary answer dedup
    /// obligation (`return canon` or `return dedup`), which Structures types
    /// with an answer identity index.
    pub fn head_dedup(&self) -> bool {
        self.return_canon.is_some() || self.return_dedup.is_some()
    }

}

/// Formal rule CTX-Consumer: The invoking consumer owns the returned set boundary.
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct ConsumerCanonical {
    pub consumer_token: kw::consumer,
    pub canonical_token: kw::canonical,
    pub semi_token: Token![;],
}

impl syn::parse::Parse for Body {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let declarations = cq_syntax::parse_declarations(input)?;
        let captures = input.parse()?;
        let mut consumer_canonical = None;
        while input.peek(kw::consumer) {
            let fact: ConsumerCanonical = input.parse()?;
            if consumer_canonical.replace(fact).is_some() {
                return Err(input.error("duplicate consumer canonical fact"));
            }
        }
        let mut definitions = Vec::new();
        while !input.peek(Token![return]) && !input.is_empty() {
            definitions.push(input.parse()?);
        }
        Ok(Self {
            declarations,
            captures,
            consumer_canonical,
            definitions,
            return_token: input.parse()?,
            return_canon: input.parse()?,
            return_dedup: input.parse()?,
            returned: input.parse()?,
            as_token: input.parse()?,
            head: input.parse()?,
            return_semi: input.parse()?,
        })
    }
}

/// Explicit context arguments shared by lowering and structure selection.
/// The optional fact is `consumer = canonical`.
#[derive(Clone, Debug, Default)]
pub struct FactPacket {
    pub consumer_canonical: Option<ConsumerCanonical>,
}

impl FactPacket {
    /// The discharged assumptions authorized by this packet.
    pub fn context(&self) -> cq_stage::Context {
        cq_stage::Context {
            consumer_canonical: self.consumer_canonical.is_some(),
        }
    }

    /// Parse one fact, leaving its separating comma to the enclosing packet.
    pub fn parse_fact(&mut self, input: syn::parse::ParseStream<'_>) -> syn::Result<()> {
        let consumer_token = input.parse()?;
        let _: Token![=] = input.parse()?;
        let fact = ConsumerCanonical {
            consumer_token,
            canonical_token: input.parse()?,
            semi_token: Default::default(),
        };
        if self.consumer_canonical.replace(fact).is_some() {
            return Err(input.error("duplicate consumer canonical argument"));
        }
        Ok(())
    }

    /// Formal rule CTX-Discharge: Record context facts supplied by the invoking
    /// compiler's packet. Its correspondence checker must prove these premises.
    /// Facts already recorded in the source leave its explicit choices intact.
    pub fn apply(&self, program: &mut Program) -> syn::Result<()> {
        if let Some(fact) = &self.consumer_canonical {
            if program.program.consumer_canonical.is_some() {
                return contract::check(program).map(|_| ());
            }
            program.program.consumer_canonical = Some(fact.clone());
            program.program.return_canon = None;
            program.program.return_dedup = None;
            let returned = &program.program.returned;
            let internal =
                program
                    .program
                    .definitions
                    .iter()
                    .any(|definition| match &definition.operator {
                        Operator::Union(union) => {
                            union.operands.iter().any(|input| input == returned)
                        }
                        Operator::Probe(_, keyed)
                        | Operator::Merge(_, keyed)
                        | Operator::Semi(_, keyed)
                        | Operator::Anti(_, keyed) => {
                            &keyed.left == returned || &keyed.right == returned
                        }
                        operator => operator.input() == Some(returned),
                    });
            if !internal {
                if let Some(definition) = program
                    .program
                    .definitions
                    .iter_mut()
                    .find(|definition| definition.name == *returned)
                {
                    if !matches!(definition.operator, Operator::Union(_)) {
                        definition.canon = None;
                    }
                }
            }
        }
        contract::check(program).map(|_| ())
    }
}

impl syn::parse::Parse for FactPacket {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let mut packet = Self::default();
        while !input.is_empty() {
            packet.parse_fact(input)?;
            if !input.is_empty() {
                let _: Token![,] = input.parse()?;
            }
        }
        Ok(packet)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct Definition {
    pub name: Ident,
    pub eq_token: Token![=],
    pub mode: Mode,
    pub canon: Option<kw::canon>,
    pub operator: Operator,
    pub semi_token: Token![;],
}

#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub enum Mode {
    #[parse(peek = kw::pipe)]
    Pipe(kw::pipe),
    #[parse(peek = Token![let])]
    Let(Token![let]),
    #[parse(peek = kw::exists)]
    Exists(kw::exists),
}

#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub enum Operator {
    #[parse(peek = kw::union)]
    Union(Box<Union>),
    #[parse(peek = kw::anti)]
    Anti(kw::anti, Keyed),
    #[parse(peek = kw::unit)]
    Unit(cq_syntax::algebra::Unit),
    #[parse(peek = kw::rename)]
    Rename(Box<cq_syntax::algebra::Rename>),
    #[parse(peek = kw::select)]
    Select(Box<cq_syntax::algebra::Select>),
    #[parse(peek = kw::point)]
    Point(kw::point, Box<cq_syntax::algebra::Select>),
    #[parse(peek = Token![@])]
    Bounded(Box<Bounded>),
    #[parse(peek = kw::bind)]
    Bind(Box<cq_syntax::algebra::Bind>),
    #[parse(peek = kw::guard)]
    Guard(Box<cq_syntax::algebra::Guard>),
    #[parse(peek = kw::project)]
    Project(Box<cq_syntax::algebra::Project>),
    #[parse(peek = kw::group)]
    Group(Box<cq_syntax::algebra::Group>),
    #[parse(peek = kw::probe)]
    Probe(kw::probe, Keyed),
    #[parse(peek = kw::merge)]
    Merge(kw::merge, Keyed),
    #[parse(peek = kw::semi)]
    Semi(kw::semi, Keyed),
}

/// Physical union records witness execution and shared-prefix fusion. The
/// definition's canon flag records its sole cross-branch dedup boundary.
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct Union {
    pub union_token: kw::union,
    #[parse(parse_witness)]
    pub witness: Option<Witness>,
    pub fused: Option<kw::fused>,
    #[parse(CommaList::parse_separated_nonempty)]
    pub operands: CommaList<Ident>,
    #[parse(parse_origin)]
    pub origin: Option<cq_syntax::algebra::BlockOrigin>,
}
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub enum Witness {
    #[parse(peek = kw::any)]
    Any(kw::any),
    #[parse(peek = kw::all)]
    All(kw::all),
}
fn parse_witness(input: syn::parse::ParseStream<'_>) -> syn::Result<Option<Witness>> {
    if input.peek(kw::any) || input.peek(kw::all) {
        input.parse().map(Some)
    } else {
        Ok(None)
    }
}
fn parse_origin(
    input: syn::parse::ParseStream<'_>,
) -> syn::Result<Option<cq_syntax::algebra::BlockOrigin>> {
    if input.peek(kw::block) {
        input.parse().map(Some)
    } else {
        Ok(None)
    }
}
impl Union {
    pub fn logical(&self) -> cq_syntax::algebra::Union {
        cq_syntax::algebra::Union {
            union_token: self.union_token,
            operands: self.operands.clone(),
            origin: self.origin.clone(),
        }
    }
}

/// `[a, b] left, right`: the join columns by name, then both operands.
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct Keyed {
    #[parse(parse_choice)]
    pub choice: Option<Choice>,
    #[syn(bracketed)]
    pub bracket: token::Bracket,
    #[syn(in = bracket)]
    #[parse(CommaList::parse_terminated)]
    pub columns: CommaList<Ident>,
    pub left: Ident,
    pub comma: Token![,],
    pub right: Ident,
}

/// Per-operator execution choice; never a query-wide strategy.
#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub enum Choice {
    #[parse(peek = kw::first)]
    First(kw::first),
    #[parse(peek = kw::smallest)]
    Smallest(kw::smallest),
    #[parse(peek = kw::eager)]
    Eager(kw::eager),
    #[parse(peek = kw::lazy)]
    Lazy(kw::lazy),
}

fn parse_choice(input: syn::parse::ParseStream<'_>) -> syn::Result<Option<Choice>> {
    if input.peek(kw::first)
        || input.peek(kw::smallest)
        || input.peek(kw::eager)
        || input.peek(kw::lazy)
    {
        input.parse().map(Some)
    } else {
        Ok(None)
    }
}

impl Operator {
    /// Every named operand, including union arms and negative references.
    pub fn operands(&self) -> Vec<&Ident> {
        match self {
            Self::Union(union) => union.operands.iter().collect(),
            Self::Bounded(b) => b.read.left.iter().chain([&b.read.right]).collect(),
            Self::Probe(_, k) | Self::Merge(_, k) | Self::Semi(_, k) | Self::Anti(_, k) => {
                vec![&k.left, &k.right]
            }
            _ => self.input().into_iter().collect(),
        }
    }
    /// The result read as this operator's input stream, if any.
    pub fn input(&self) -> Option<&Ident> {
        match self {
            Self::Probe(_, k) | Self::Merge(_, k) | Self::Semi(_, k) | Self::Anti(_, k) => {
                Some(&k.left)
            }
            Self::Select(s) => Some(&s.input),
            Self::Point(_, s) => Some(&s.input),
            Self::Bounded(b) => b.read.left.as_ref().or(Some(&b.read.right)),
            Self::Bind(b) => Some(&b.input),
            Self::Guard(g) => Some(&g.input),
            Self::Project(p) => Some(&p.input),
            Self::Group(g) => Some(&g.input),
            _ => None,
        }
    }

    /// The result read through a key, with the key columns, if any.
    pub fn keyed(&self) -> Option<(&Ident, Vec<String>)> {
        match self {
            Operator::Bounded(b) if b.read.left.is_some() => {
                Some((&b.read.right, b.read.key.iter().map(symbol_name).collect()))
            }
            Operator::Probe(_, k) | Operator::Semi(_, k) | Operator::Anti(_, k) => {
                Some((&k.right, k.columns.iter().map(symbol_name).collect()))
            }
            _ => None,
        }
    }
}

/// How a result's grades and reads are known once the contract holds.
#[derive(Clone, Debug, Default)]
pub struct Analysis {
    /// The invoking consumer owns canonicalization of returned answers.
    pub consumer_canonical: bool,
    /// Union arms proved disjoint by actual anti operators and preserved columns.
    pub disjoint: BTreeSet<String>,
    /// Fused union -> prefix and arm-local definitions. Shared pipe reads in
    /// these groups are one streamed traversal, never independent traversals.
    pub fused: BTreeMap<String, Fused>,
    pub rows: BTreeMap<String, Row>,
    /// Sorted heading of every result.
    pub headings: BTreeMap<String, Vec<String>>,
    /// The host relation behind every `rename`, by result name.
    pub hosts: BTreeMap<String, String>,
    /// Column mapping of every `rename`: result attribute → host attribute.
    pub renames: BTreeMap<String, BTreeMap<String, String>>,
    /// For every result read through a key: (reader, key columns).
    pub key_reads: BTreeMap<String, Vec<(String, Vec<String>)>>,
    /// For every result read as a merge side: (reader, key columns).
    pub merge_reads: BTreeMap<String, Vec<(String, Vec<String>)>>,
    /// Every keyed read records where its key values come from.
    pub keyed_reads: BTreeMap<String, Vec<(String, Vec<String>, cq_syntax::SupplyKind)>>,
    /// Results whose rows are enumerated (pipe input, scan of a let).
    pub scanned: BTreeSet<String>,
    /// Number of reads of every result (scans, keyed and merge reads, and the
    /// return), each reading definition counted once per operand.
    pub readers: BTreeMap<String, usize>,
    /// Results flagged `canon`.
    pub canon: BTreeSet<String>,
    /// Mode of every result.
    pub modes: BTreeMap<String, ModeKind>,
}

impl Analysis {
    /// Query columns read by a Rust expression; an empty set means a closed
    /// host expression. Lexically opaque expressions read their whole scope.
    pub fn rust_reads(&self, operator: &Operator) -> Option<BTreeSet<String>> {
        let (input, expression, environment) = match operator {
            Operator::Bind(bind) => (&bind.input, &bind.expression, &bind.environment),
            Operator::Guard(guard) => (&guard.input, &guard.condition, &guard.environment),
            _ => return None,
        };
        let heading = self.headings[&symbol_name(input)].iter().cloned().collect();
        let scope = environment.as_ref().map_or_else(
            || heading,
            |environment| environment.variables.iter().map(symbol_name).collect(),
        );
        Some(cq_syntax::rust::free_variables(expression).dependencies(&scope))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fused {
    pub prefix: String,
    pub members: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeKind {
    Pipe,
    Let,
    Exists,
}

impl From<&Mode> for ModeKind {
    fn from(mode: &Mode) -> Self {
        match mode {
            Mode::Pipe(_) => ModeKind::Pipe,
            Mode::Let(_) => ModeKind::Let,
            Mode::Exists(_) => ModeKind::Exists,
        }
    }
}

/// Column binders retain the source identifiers and their macro hygiene.
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub bindings: BTreeMap<String, Ident>,
    pub computed: BTreeSet<String>,
    pub types: BTreeMap<String, syn::Type>,
    pub logical_type_ids: BTreeMap<String, cq_syntax::LogicalTypeId>,
}

impl Row {
    fn join(mut left: Self, mut right: Self, membership: bool) -> Self {
        left.logical_type_ids.retain(|c, id| !right.bindings.contains_key(c) || right.logical_type_ids.get(c) == Some(id));
        if membership { return left; }
        right.logical_type_ids.retain(|c, id| !left.bindings.contains_key(c) || left.logical_type_ids.get(c) == Some(id));
        right.bindings.extend(left.bindings);
        right.computed.extend(left.computed);
        right.types.extend(left.types);
        right.logical_type_ids.extend(left.logical_type_ids);
        right
    }
}

impl Program {
    pub fn inputs(&self) -> impl Iterator<Item = &cq_syntax::RelationDecl> {
        self.program
            .declarations
            .iter()
            .filter(|d| symbol_name(&d.name) != symbol_name(&self.program.head.relation))
    }
}

pub mod contract {
    pub fn check(program: &super::Program) -> syn::Result<super::Analysis> {
        super::analyze(program)
    }
}

fn error<T>(spanned: &impl quote::ToTokens, message: impl std::fmt::Display) -> syn::Result<T> {
    Err(syn::Error::new_spanned(spanned, message))
}

/// Formal rule WF-Physical: Derive local headings and reads, then check output, reachability and modes.
/// Formal rule PH-Pipe: Require linear stream use except for reusable noncanonical host renames.
/// Formal rule PH-Let: Require every let to be read.
fn analyze(module: &Program) -> syn::Result<Analysis> {
    let program = &module.program;
    // Formal rule PH-H-Heading: Combine definition, key, range, union and output heading checks.
    let declarations = cq_syntax::check_input_declarations(&program.declarations)?;
    let mut output_logical_type_ids = BTreeMap::new();
    if let Some(output) = declarations.get(&symbol_name(&program.head.relation)) {
        output.check_result()?;
        for (argument, column) in program.head.args.iter().zip(&output.columns) {
            if let (Some(variable), Some(id)) =
                (cq_syntax::rust::variable(argument), column.logical_type_id)
            {
                let name = symbol_name(&variable);
                if output_logical_type_ids
                    .insert(name, id)
                    .is_some_and(|previous| previous != id)
                {
                    return error(
                        argument,
                        "one output column has conflicting logical type identities",
                    );
                }
            }
        }
    }
    let logical: BTreeSet<String> = program
        .definitions
        .iter()
        .flat_map(|d| match &d.operator {
            Operator::Rename(r) => r.mapping.iter().map(|m| symbol_name(&m.target)).collect(),
            Operator::Bind(b) => cq_syntax::rust::bindings(&b.pattern)
                .into_iter()
                .map(|i| symbol_name(&i))
                .collect(),
            Operator::Group(group) => group
                .aggregates
                .iter()
                .map(|aggregate| symbol_name(&aggregate.name))
                .collect(),
            _ => Vec::new(),
        })
        .collect();
    // Formal rule WF-Capture: carried captures bind host names outside every heading.
    program.captures.check(&logical)?;
    let captures = program.captures.names();
    let mut analysis = Analysis {
        consumer_canonical: program.consumer_canonical.is_some(),
        ..Analysis::default()
    };
    let mut readers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut operands: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let bound_definitions = std::cell::OnceCell::new();
    // Formal rule PH-H-Definitions: Check unique earlier definitions, rename partitions, fresh bindings, visible uses and reachable output.
    for definition in &program.definitions {
        let name = symbol_name(&definition.name);
        if analysis.rows.contains_key(&name) {
            return error(
                &definition.name,
                format!("result `{name}` is defined twice"),
            );
        }
        let of = |id: &Ident| -> syn::Result<Row> {
            analysis.rows.get(&symbol_name(id)).cloned().ok_or_else(|| {
                syn::Error::new_spanned(
                    id,
                    format!("operand `{id}` must be defined before `{name}`"),
                )
            })
        };
        let check_uses = |expr: &syn::Expr, row: &Row| -> syn::Result<()> {
            let heading = row.bindings.keys().cloned().collect();
            if let Some(missing) = cq_syntax::rust::known_uses(expr, &logical)
                .difference(&heading)
                .next()
            {
                return error(
                    expr,
                    format!("`{name}` uses unavailable attribute `{missing}`"),
                );
            }
            Ok(())
        };
        let mut deps = Vec::new();
        let row = match &definition.operator {
            Operator::Union(union) => {
                // Formal rule PH-H-Union: Require matching arm headings and type identities, valid origin interfaces and dependent fused arms.
                if union.operands.len() < 2 {
                    return error(union, "union requires at least two operands");
                }
                let mut row = of(&union.operands[0])?;
                let mut schema = cq_syntax::algebra::UnionSchema::default();
                for operand in &union.operands {
                    let other = of(operand)?;
                    if let Err(message) = schema.include(
                        other.bindings.keys(),
                        &other.logical_type_ids,
                        &other.computed,
                    ) {
                        return error(operand, message);
                    }
                    row.logical_type_ids
                        .retain(|column, _| other.logical_type_ids.contains_key(column));
                    row.computed.extend(other.computed);
                    deps.push(symbol_name(operand));
                    analysis.scanned.insert(symbol_name(operand));
                }
                if let Some(origin) = &union.origin {
                    let mut expected: BTreeSet<_> = origin
                        .free
                        .iter()
                        .chain(&origin.interface)
                        .map(symbol_name)
                        .collect();
                    if let Some(over) = &origin.over {
                        expected.extend(of(&over.prefix)?.bindings.into_keys());
                    }
                    if expected != row.bindings.keys().cloned().collect() {
                        return error(
                            origin,
                            "block union must have exactly its context and interface heading",
                        );
                    }
                    if origin.interface.is_empty() != union.witness.is_some() {
                        return error(
                            union,
                            "test blocks record any/all; binding blocks have no witness choice",
                        );
                    }
                } else if union.witness.is_some() && !row.bindings.is_empty() {
                    return error(
                        union,
                        "a witness union needs a block's test interface or an empty heading",
                    );
                }
                if union.fused.is_some()
                    && union
                        .origin
                        .as_ref()
                        .and_then(|o| o.over.as_ref())
                        .is_none()
                {
                    return error(union, "fused union requires a recorded prefix");
                }
                row
            }

            Operator::Unit(_) => Row::default(),
            Operator::Rename(r) => {
                let host = symbol_name(&r.relation);
                let Some(declaration) = declarations.get(&host) else {
                    return error(r, format!("`{name}` renames undeclared relation `{host}`"));
                };
                let mut row = Row::default();
                let mut mapping = BTreeMap::new();
                let mut sources = BTreeSet::new();
                for m in &r.mapping {
                    let source = symbol_name(&m.source);
                    let target = symbol_name(&m.target);
                    let Some(column) = declaration
                        .columns
                        .iter()
                        .find(|c| symbol_name(&c.name) == source)
                    else {
                        return error(
                            m,
                            format!("rename `{name}`: `{host}` has no column `{source}`"),
                        );
                    };
                    if !sources.insert(source.clone())
                        || row
                            .bindings
                            .insert(target.clone(), m.target.clone())
                            .is_some()
                    {
                        return error(m, format!("rename `{name}` must be one-to-one"));
                    }
                    row.types.insert(target.clone(), column.ty.clone());
                    if let Some(id) = column.logical_type_id {
                        row.logical_type_ids.insert(target.clone(), id);
                    }
                    mapping.insert(target, source);
                }
                if let Some(constants) = &r.constants {
                    constants.check()?;
                    if matches!(definition.mode, Mode::Pipe(_)) {
                        return error(r, "constant occurrences require retained filtered storage");
                    }
                    for binding in &constants.bindings {
                        let source = symbol_name(&binding.column);
                        let Some(_) = declaration
                            .columns
                            .iter()
                            .find(|c| symbol_name(&c.name) == source)
                        else {
                            return error(binding, format!("`{host}` has no column `{source}`"));
                        };
                        if !sources.insert(source) {
                            return error(
                                binding,
                                "rename source columns must occur exactly once",
                            );
                        }
                    }
                }
                if sources.len() != declaration.columns.len() {
                    return error(
                        r,
                        format!("rename `{name}` must map or constrain every column of `{host}`"),
                    );
                }
                analysis.hosts.insert(name.clone(), host);
                analysis.renames.insert(name.clone(), mapping);
                row
            }
            // Formal rule PH-Bounded: the read consumes the named order; closed windows are unit-parent bounded reads, not selections recognized here.
            Operator::Bounded(b) => {
                let r = &b.read;
                let left = r.left.as_ref().map(of).transpose()?.unwrap_or_default();
                let right = of(&r.right)?;
                b.check(&left, &right, &logical, &program.captures, |id,t| {
                    let definitions = bound_definitions.get_or_init(|| program.definitions.iter()
                        .map(|d| (symbol_name(&d.name), &d.operator)).collect());
                    bounded::restricted(&r.right, id, t, definitions, &analysis)
                })?;
                let rhs = symbol_name(&r.right);
                if let Some(l) = &r.left {
                    deps.push(symbol_name(l));
                    let mut k: Vec<_> = r.key.iter().map(symbol_name).collect();
                    k.sort();
                    analysis.key_reads.entry(rhs.clone()).or_default().push((name.clone(), k.clone()));
                    analysis.keyed_reads.entry(rhs.clone()).or_default().push((name.clone(), k, cq_syntax::SupplyKind::Stream));
                } else if b.closed_window() {
                    analysis.keyed_reads.entry(rhs.clone()).or_default()
                        .push((name.clone(), vec![symbol_name(&r.search.column)], cq_syntax::SupplyKind::Range));
                }
                deps.push(rhs);
                Row::join(left, right, r.membership)
            }
            Operator::Probe(_, k)
            | Operator::Merge(_, k)
            | Operator::Semi(_, k)
            | Operator::Anti(_, k) => {
                let valid = match &definition.operator {
                    Operator::Probe(..) => {
                        matches!(k.choice, Some(Choice::First(_) | Choice::Smallest(_)))
                    }
                    Operator::Semi(..) | Operator::Anti(..) => {
                        matches!(k.choice, Some(Choice::Eager(_) | Choice::Lazy(_)))
                    }
                    Operator::Merge(..) => k.choice.is_none() && !k.columns.is_empty(),
                    _ => unreachable!(),
                };
                if !valid {
                    return error(
                        k,
                        "probe requires first/smallest; semi requires eager/lazy; merge requires a nonempty ordered key",
                    );
                }
                let left = of(&k.left)?;
                let right = of(&k.right)?;
                let lh = left.bindings.keys().cloned().collect::<Vec<_>>();
                let rh = right.bindings.keys().cloned().collect::<Vec<_>>();
                let columns = if matches!(definition.operator, Operator::Anti(..)) {
                    let key: BTreeSet<_> = k.columns.iter().map(symbol_name).collect();
                    if key.len() != k.columns.len()
                        || !key.iter().all(|c| lh.contains(c) && rh.contains(c))
                    {
                        return error(k, "anti key must list distinct columns in both operands");
                    }
                    key.into_iter().collect()
                } else {
                    join_columns(k, &lh, &rh)?
                };
                deps.extend([symbol_name(&k.left), symbol_name(&k.right)]);
                let sides = if matches!(definition.operator, Operator::Merge(..)) {
                    vec![&k.left, &k.right]
                } else {
                    vec![&k.right]
                };
                for side in sides {
                    analysis
                        .keyed_reads
                        .entry(symbol_name(side))
                        .or_default()
                        .push((name.clone(), columns.clone(), cq_syntax::SupplyKind::Stream));
                }
                if matches!(definition.operator, Operator::Merge(..)) {
                    for side in [&k.left, &k.right] {
                        analysis
                            .merge_reads
                            .entry(symbol_name(side))
                            .or_default()
                            .push((name.clone(), columns.clone()));
                    }
                } else {
                    analysis
                        .key_reads
                        .entry(symbol_name(&k.right))
                        .or_default()
                        .push((name.clone(), columns));
                }
                Row::join(left, right, matches!(definition.operator, Operator::Semi(..) | Operator::Anti(..)))
            }
            Operator::Select(s) | Operator::Point(_, s) => {
                s.condition.check()?;
                let row = of(&s.input)?;
                for c in s.condition.columns() {
                    if !row.types.contains_key(&c) {
                        return error(s, format!("select `{name}` uses unavailable column `{c}`"));
                    }
                }
                for c in &s.condition.constraints {
                    for p in c.parameters() {
                        let heading = row.types.keys().cloned().collect();
                        if !cq_syntax::rust::free_variables(p)
                            .dependencies(&heading)
                            .is_empty()
                        {
                            return error(p, "closed relational operand reads an input column");
                        }
                    }
                }
                if matches!(definition.operator, Operator::Point(..)) {
                    let Some(keys) = s.condition.point_columns() else {
                        return error(
                            s,
                            "point read requires a nonempty conjunction of column = constant or literal membership constraints",
                        );
                    };
                    let columns: Vec<_> = keys.into_iter().collect();
                    analysis
                        .keyed_reads
                        .entry(symbol_name(&s.input))
                        .or_default()
                        .push((name.clone(), columns, cq_syntax::SupplyKind::Const));
                }
                deps.push(symbol_name(&s.input));
                row
            }
            Operator::Guard(g) => {
                let row = of(&g.input)?;
                cq_syntax::capture::check_reference(
                    g.capture.as_ref(),
                    &g.condition,
                    &program.captures,
                )?;
                if g.environment.is_none() {
                    check_uses(&g.condition, &row)?;
                }
                if let Some(environment) = &g.environment {
                    environment.check(&row.bindings.keys().cloned().collect(), &g.condition)?;
                }
                deps.push(symbol_name(&g.input));
                row
            }
            Operator::Bind(b) => {
                let mut row = of(&b.input)?;
                cq_syntax::capture::check_reference(
                    b.capture.as_ref(),
                    &b.expression,
                    &program.captures,
                )?;
                if b.environment.is_none() {
                    check_uses(&b.expression, &row)?;
                }
                if let Some(environment) = &b.environment {
                    environment.check(&row.bindings.keys().cloned().collect(), &b.expression)?;
                }
                // A typed scalar copy preserves its source's logical identity
                // even for an intermediate let with no declared answer slot.
                // An explicit output identity below still takes precedence.
                let copied_id = b.copied_column().and_then(|source| {
                    let source = symbol_name(source);
                    let ty = &b.annotation.as_ref()?.ty;
                    (row.types.get(&source) == Some(ty))
                        .then(|| row.logical_type_ids.get(&source).copied()).flatten()
                });
                for (ident, ty) in b.binding_types() {
                    let c = symbol_name(&ident);
                    if row.bindings.insert(c.clone(), ident).is_some() {
                        return error(b, format!("bind `{name}` repeats attribute `{c}`"));
                    }
                    row.computed.insert(c.clone());
                    if let Some(id) = output_logical_type_ids.get(&c).copied().or(copied_id) {
                        row.logical_type_ids.insert(c.clone(), id);
                    }
                    row.types.insert(c, ty);
                }
                deps.push(symbol_name(&b.input));
                row
            }
            Operator::Group(group) => {
                let input = of(&group.input)?;
                group.check(&input.types, &captures)?;
                let mut row = Row::default();
                // A capture key groups by one host value and is not a column.
                for key in group
                    .keys
                    .iter()
                    .filter(|key| !captures.contains(&symbol_name(key)))
                {
                    let column = symbol_name(key);
                    row.bindings
                        .insert(column.clone(), input.bindings[&column].clone());
                    row.types
                        .insert(column.clone(), input.types[&column].clone());
                    if let Some(id) = input.logical_type_ids.get(&column) {
                        row.logical_type_ids.insert(column.clone(), *id);
                    }
                    if input.computed.contains(&column) {
                        row.computed.insert(column);
                    }
                }
                for aggregate in &group.aggregates {
                    let column = symbol_name(&aggregate.name);
                    row.bindings.insert(column.clone(), aggregate.name.clone());
                    row.types.insert(column.clone(), aggregate.ty.clone());
                    if let Some(id) = output_logical_type_ids.get(&column) {
                        row.logical_type_ids.insert(column.clone(), *id);
                    }
                    row.computed.insert(column);
                }
                deps.push(symbol_name(&group.input));
                row
            }
            Operator::Project(p) => {
                let mut row = of(&p.input)?;
                let mut kept = BTreeSet::new();
                for c in &p.attributes {
                    let column = symbol_name(c);
                    if !row.bindings.contains_key(&column) || !kept.insert(column.clone()) {
                        return error(
                            p,
                            format!("project `{name}` has invalid attribute `{column}`"),
                        );
                    }
                }
                row.bindings.retain(|c, _| kept.contains(c));
                row.types.retain(|c, _| kept.contains(c));
                row.logical_type_ids.retain(|c, _| kept.contains(c));
                row.computed.retain(|c| kept.contains(c));
                deps.push(symbol_name(&p.input));
                row
            }
        };
        analysis
            .headings
            .insert(name.clone(), row.bindings.keys().cloned().collect());
        analysis.rows.insert(name.clone(), row);
        operands.insert(name.clone(), deps.clone());
        for input in deps {
            readers.entry(input).or_default().push(name.clone());
        }
        // Ordered merge reads must not erase a scan required by another reader.
        if !matches!(definition.operator, Operator::Merge(..)) {
            if let Some(input) = definition.operator.input() {
                analysis.scanned.insert(symbol_name(input));
            }
        }
        let mode = ModeKind::from(&definition.mode);
        // Formal rule PH-Modes: Check each result mode, canon eligibility and empty exists headings.
        if mode == ModeKind::Exists && !analysis.headings[&name].is_empty() {
            return error(&definition.name, "exists mode requires an empty heading");
        }
        analysis.modes.insert(name.clone(), mode);
        if definition.canon.is_some() {
            // Formal rule PH-Canon: a canon result is materialized in its
            // canonical index, so it is stored (let/exists); only a host
            // rename may stay a pipe, its canonical index being the host carrier.
            if mode == ModeKind::Pipe && !matches!(definition.operator, Operator::Rename(_)) {
                return error(
                    &definition.name,
                    "a canon result is stored in its canonical index: use let, or canon a host rename",
                );
            }
            analysis.canon.insert(name);
        }
    }
    let returned = symbol_name(&program.returned);
    let Some(row) = analysis.rows.get(&returned) else {
        return error(
            &program.returned,
            format!("return `{returned}` names no result"),
        );
    };
    let heading: BTreeSet<_> = row.bindings.keys().cloned().collect();
    for expr in &program.head.args {
        if let Some(c) = cq_syntax::rust::known_uses(expr, &logical)
            .difference(&heading)
            .next()
        {
            return error(
                expr,
                format!("return `{returned}` uses unavailable attribute `{c}`"),
            );
        }
    }
    let output: BTreeSet<_> = program
        .head
        .args
        .iter()
        .flat_map(|e| cq_syntax::rust::free_variables(e).dependencies(&heading))
        .collect();
    // Formal rule PH-H-Output: Require an all-bare head dependency set to equal the returned heading.
    if program.head.variables().count() == program.head.args.len() && output != heading {
        return error(
            &program.head,
            format!("return `{returned}` head must match its heading"),
        );
    }
    let mut reachable = BTreeSet::new();
    let mut pending = vec![returned.clone()];
    while let Some(name) = pending.pop() {
        if reachable.insert(name.clone()) {
            pending.extend(operands[&name].iter().cloned());
        }
    }
    if let Some(unused) = program
        .definitions
        .iter()
        .find(|d| !reachable.contains(&symbol_name(&d.name)))
    {
        return error(
            &unused.name,
            format!(
                "result `{}` does not contribute to return `{returned}`",
                unused.name
            ),
        );
    }
    readers
        .entry(returned.clone())
        .or_default()
        .push("return".into());
    analysis.scanned.insert(returned);
    analysis.readers = readers
        .iter()
        .map(|(name, uses)| (name.clone(), uses.len()))
        .collect();
    for definition in &program.definitions {
        let Operator::Union(union) = &definition.operator else {
            continue;
        };
        if union.fused.is_none() {
            continue;
        }
        let prefix = symbol_name(
            &union
                .origin
                .as_ref()
                .expect("origin checked")
                .over
                .as_ref()
                .expect("prefix checked")
                .prefix,
        );
        let mut dependent = BTreeSet::from([prefix.clone()]);
        let mut members = BTreeSet::new();
        for candidate in &program.definitions {
            let name = symbol_name(&candidate.name);
            if name == symbol_name(&definition.name) {
                break;
            }
            if name != prefix
                && operands[&name]
                    .iter()
                    .any(|input| dependent.contains(input))
            {
                dependent.insert(name.clone());
                members.insert(name);
            }
        }
        if !union
            .operands
            .iter()
            .all(|id| members.contains(&symbol_name(id)))
        {
            return error(union, "every fused arm must follow its recorded prefix");
        }
        analysis
            .fused
            .insert(symbol_name(&definition.name), Fused { prefix, members });
    }
    for definition in &program.definitions {
        let name = symbol_name(&definition.name);
        let mode = analysis.modes[&name];
        let reads = readers.get(&name).map_or(0, Vec::len);
        match mode {
            ModeKind::Pipe
                if !analysis.hosts.contains_key(&name) || analysis.canon.contains(&name) =>
            {
                let shared = analysis.fused.values().any(|group| {
                    group.prefix == name
                        && readers.get(&name).is_some_and(|uses| {
                            uses.iter().all(|reader| group.members.contains(reader))
                        })
                });
                if reads != 1 && !shared {
                    return error(
                        &definition.name,
                        format!("pipe `{name}` must be read exactly once; read {reads} times"),
                    );
                }
                if analysis.key_reads.contains_key(&name) {
                    return error(
                        &definition.name,
                        format!("`{name}` is read through a key and must be let"),
                    );
                }
            }
            ModeKind::Let | ModeKind::Exists if reads == 0 => {
                return error(&definition.name, format!("`{name}` is never read"));
            }
            _ => (),
        }
    }
    for (position, definition) in program.definitions.iter().enumerate() {
        if matches!(&definition.operator, Operator::Probe(_, k) if matches!(k.choice, Some(Choice::Smallest(_))))
            && intersection(&program.definitions[position..], &analysis).is_none()
        {
            return error(
                &definition.name,
                "smallest requires an admissible adjacent intersection of at least two providers",
            );
        }
        if let Operator::Semi(_, k) | Operator::Anti(_, k) = &definition.operator {
            if matches!(k.choice, Some(Choice::Lazy(_))) {
                let right = symbol_name(&k.right);
                if !analysis.hosts.contains_key(&right) || analysis.modes[&right] != ModeKind::Pipe
                {
                    return error(
                        &definition.name,
                        "lazy semi requires a reusable host rename",
                    );
                }
                if program
                    .definitions
                    .iter()
                    .any(|reader| match &reader.operator {
                        Operator::Probe(_, other) => {
                            other.right == k.right && other.columns == k.columns
                        }
                        Operator::Semi(_, other) | Operator::Anti(_, other) => {
                            other.right == k.right
                                && other.columns == k.columns
                                && !matches!(other.choice, Some(Choice::Lazy(_)))
                        }
                        _ => false,
                    })
                {
                    return error(
                        &definition.name,
                        "lazy semi requires exclusively lazy membership reads on its shared key",
                    );
                }
            }
        }
    }
    analysis.disjoint = disjoint_unions(module, &analysis.headings);
    let unique = uniqueness(module, &analysis.headings, &analysis.disjoint, |definition, _| definition.canon.is_some());
    // Formal rule PH-CanonPlacement: Refuse duplicate valuations at groups and noncanonical returns.
    for definition in &program.definitions {
        if let Operator::Group(group) = &definition.operator
            && !unique.contains_key(&symbol_name(&group.input))
        {
            return error(group, "group requires canonical complete input valuations");
        }
    }
    // Formal rule CK-Return: A consumer may own only the final canonical boundary.
    if !unique.contains_key(&symbol_name(&program.returned))
        && program.return_canon.is_none()
        && !analysis.consumer_canonical
    {
        return error(&program.returned, "return requires canonical complete input valuations");
    }
    // Formal rule PH-HeadDedup: answers that may collapse distinct canonical
    // valuations record their dedup obligation; an extra one is harmless.
    if !program.head_dedup()
        && !analysis.consumer_canonical
        && head_collapses(program, &analysis.headings[&symbol_name(&program.returned)])
    {
        return error(
            &program.returned,
            "computed answers may collapse distinct valuations: record `return dedup`",
        );
    }
    Ok(analysis)
}

/// PH-HeadDedup: whether computed answers can collapse distinct
/// canonical valuations: a head with a computed argument that leaves some of
/// the returned `columns` unprojected.
pub fn head_collapses<'a>(program: &Body, columns: impl IntoIterator<Item = &'a String>) -> bool {
    let head = &program.head;
    head.args
        .iter()
        .any(|e| cq_syntax::rust::variable(e).is_none())
        && columns.into_iter().any(|c| {
            !head
                .args
                .iter()
                .filter_map(cq_syntax::rust::variable)
                .any(|v| symbol_name(v) == *c)
        })
}

/// Formal rule PH-H-Keys: Require distinct common join keys; anti uses a common subset and semi/anti preserve the left heading.
fn join_columns(keyed: &Keyed, left: &[String], right: &[String]) -> syn::Result<Vec<String>> {
    let shared: BTreeSet<String> = left.iter().filter(|c| right.contains(c)).cloned().collect();
    let written: BTreeSet<String> = keyed.columns.iter().map(symbol_name).collect();
    if written != shared || written.len() != keyed.columns.len() {
        return Err(syn::Error::new(
            keyed.bracket.span.join(),
            format!("join columns are {shared:?}, written {written:?}"),
        ));
    }
    Ok(shared.into_iter().collect())
}

/// The join columns of a keyed read, as sorted-heading ordinals of `result`.
pub fn ordinals(analysis: &Analysis, result: &str, columns: &[String]) -> Vec<usize> {
    let heading = &analysis.headings[result];
    columns
        .iter()
        .map(|c| {
            heading
                .iter()
                .position(|h| h == c)
                .expect("column in heading")
        })
        .collect()
}

/// The two-provider instance of the public smallest-intersection law.
/// One pipe probe introduces one column and the next probe/semi checks it.
pub fn binary_intersection<'a>(
    first: &'a Definition,
    second: &'a Definition,
    analysis: &Analysis,
) -> Option<(&'a Keyed, &'a Keyed, String)> {
    let Operator::Probe(_, a) = &first.operator else {
        return None;
    };
    let b = intersection_extension(first, first, second, analysis)?;
    let left = &analysis.headings[&symbol_name(&a.left)];
    let column = analysis.headings[&symbol_name(&a.right)]
        .iter()
        .find(|c| !left.contains(c))?;
    Some((a, b, column.clone()))
}

/// Admit one membership check following an introducing probe and its existing
/// checks. Intermediate results must remain uncanonicalized linear pipes.
pub fn intersection_extension<'a>(
    first: &Definition,
    previous: &Definition,
    next: &'a Definition,
    analysis: &Analysis,
) -> Option<&'a Keyed> {
    intersection_extension_impl(first, previous, next, analysis, false)
}

/// Formal rule PH-KeyProjection: A smallest membership side may retain its
/// exact join-key projection without changing the later full occurrence read.
pub fn intersection_key_projection(
    first: &Definition,
    previous: &Definition,
    next: &Definition,
    analysis: &Analysis,
) -> bool {
    matches!(next.operator, Operator::Semi(..))
        && intersection_extension_impl(first, previous, next, analysis, true).is_some()
}

fn intersection_extension_impl<'a>(
    first: &Definition,
    previous: &Definition,
    next: &'a Definition,
    analysis: &Analysis,
    project_membership: bool,
) -> Option<&'a Keyed> {
    let Operator::Probe(_, a) = &first.operator else {
        return None;
    };
    let (Operator::Probe(_, b) | Operator::Semi(_, b)) = &next.operator else {
        return None;
    };
    if !matches!(previous.mode, Mode::Pipe(_))
        || previous.canon.is_some()
        || b.left != previous.name
    {
        return None;
    }
    let left = &analysis.headings[&symbol_name(&a.left)];
    let ah = &analysis.headings[&symbol_name(&a.right)];
    let bk: Vec<_> = b.columns.iter().map(symbol_name).collect();
    let bh = if project_membership {
        &bk
    } else {
        &analysis.headings[&symbol_name(&b.right)]
    };
    let added: Vec<_> = ah.iter().filter(|c| !left.contains(c)).collect();
    if added.len() != 1 {
        return None;
    }
    let v = added[0];
    let ak: Vec<_> = a.columns.iter().map(symbol_name).collect();
    if ak.is_empty()
        || bk.len() < 2
        || !bk.contains(v)
        || ah.len() != ak.len() + 1
        || bh.len() != bk.len()
        || !bh.iter().all(|c| left.contains(c) || c == v)
        || [&a.right, &b.right].iter().any(|r| {
            analysis.modes[&symbol_name(r)] != ModeKind::Let
                && !analysis.hosts.contains_key(&symbol_name(r))
        })
    {
        return None;
    }
    Some(b)
}

/// A maximal adjacent chain implementing one variable's set intersection.
#[derive(Clone, Debug)]
pub struct Intersection<'a> {
    /// Introducing probe followed by membership checks, in written order.
    pub keys: Vec<&'a Keyed>,
    pub column: String,
}

/// Formal rule PH-Smallest: Enumerate a minimum-size candidate set and test
/// all remaining providers; every prefix is nonempty and binds the same column.
pub fn intersection<'a>(
    definitions: &'a [Definition],
    analysis: &Analysis,
) -> Option<Intersection<'a>> {
    let first = definitions.first()?;
    let second = definitions.get(1)?;
    let (a, b, column) = binary_intersection(first, second, analysis)?;
    let mut keys = vec![a, b];
    for pair in definitions[1..].windows(2) {
        let Some(key) = intersection_extension(first, &pair[0], &pair[1], analysis) else {
            break;
        };
        keys.push(key);
    }
    Some(Intersection { keys, column })
}

/// Candidate prefixes for a recorded smallest intersection.
#[derive(Clone, Debug)]
pub struct CandidatePrefixes<'a> {
    pub reader: &'a Ident,
    pub column: String,
    pub sides: Vec<(String, Vec<String>)>,
}

/// Read the smallest decisions of a checked Physical program in definition order.
pub fn candidate_prefixes<'a>(
    program: &'a Program,
    analysis: &Analysis,
) -> Vec<CandidatePrefixes<'a>> {
    program.program.definitions.iter().enumerate().filter_map(|(position, first)| {
        if !matches!(&first.operator, Operator::Probe(_, k) if matches!(k.choice, Some(Choice::Smallest(_)))) {
            return None;
        }
        let Intersection { keys, column } =
            intersection(&program.program.definitions[position..], analysis)?;
        let sides = keys.iter().map(|key| {
            let mut prefix: Vec<_> = key.columns.iter().map(symbol_name)
                .filter(|c| c != &column).collect();
            prefix.sort();
            (symbol_name(&key.right), prefix)
        }).collect();
        Some(CandidatePrefixes { reader: &first.name, column, sides })
    }).collect()
}

/// Shared syntax used by this language.
pub use cq_syntax as syntax;

/// Prove union arm disjointness from anti operators and column-preserving
/// support lineage. A fallback origin annotation alone supplies no proof.
/// Formal rule PH-DisjointAnti: Every pair has an anti-excluded side and a side contained in its blocker.
pub fn disjoint_unions(
    program: &Program,
    headings: &BTreeMap<String, Vec<String>>,
) -> BTreeSet<String> {
    let definitions = &program.program.definitions;
    if !definitions.iter().any(|d| matches!(d.operator, Operator::Union(_)))
        || !definitions.iter().any(|d| matches!(d.operator, Operator::Anti(..)))
    {
        return BTreeSet::new();
    }
    let positions: BTreeMap<_, _> = definitions.iter().enumerate()
        .map(|(index, definition)| (symbol_name(&definition.name), index)).collect();
    let mut unions: Vec<_> = definitions.iter().enumerate().filter_map(|(index, definition)| {
        let Operator::Union(union) = &definition.operator else { return None };
        let arms: Vec<_> = union.operands.iter().map(|arm| positions[&symbol_name(arm)]).collect();
        let pairs: Vec<_> = arms.iter().enumerate().flat_map(|(right, &r)| {
            arms[..right].iter().map(move |&l| (l, r, false))
        }).collect();
        Some((index, pairs))
    }).collect();
    // For each anti, bit 0 follows its surviving rows and bit 1 follows rows
    // of its right operand. Reuse one array; no path search or per-pair sets.
    let mut lineage = vec![0_u8; definitions.len()];
    for (excluded, definition) in definitions.iter().enumerate() {
        let Operator::Anti(_, anti) = &definition.operator else { continue };
        let blocker = positions[&symbol_name(&anti.right)];
        let columns: Vec<_> = anti.columns.iter().map(symbol_name).collect();
        lineage.fill(0);
        for (index, definition) in definitions.iter().enumerate() {
            let heading = &headings[&symbol_name(&definition.name)];
            if !columns.iter().all(|column| heading.contains(column)) {
                continue;
            }
            let of = |input: &Ident| lineage[positions[&symbol_name(input)]];
            let inherited = match &definition.operator {
                Operator::Bounded(b) => b.read.left.as_ref().map_or(0, of) | if b.read.membership { 0 } else { of(&b.read.right) },
                Operator::Probe(_, keyed) | Operator::Merge(_, keyed) => of(&keyed.left) | of(&keyed.right),
                Operator::Semi(_, keyed) | Operator::Anti(_, keyed) => of(&keyed.left),
                Operator::Union(union) => union.operands.iter().fold(3, |mask, input| mask & of(input)),
                Operator::Unit(_) | Operator::Rename(_) | Operator::Group(_) => 0,
                operator => operator.input().map_or(0, of),
            };
            lineage[index] = inherited
                | if index == excluded { 1 } else { 0 }
                | if index == blocker { 2 } else { 0 };
        }
        for (_, pairs) in &mut unions {
            for (left, right, proved) in pairs {
                *proved |= (lineage[*left] & 1 != 0 && lineage[*right] & 2 != 0)
                    || (lineage[*right] & 1 != 0 && lineage[*left] & 2 != 0);
            }
        }
    }
    unions.into_iter().filter_map(|(index, pairs)| {
        pairs.iter().all(|(_, _, proved)| *proved).then(|| symbol_name(&definitions[index].name))
    }).collect()
}

/// Derive duplicate-free results and their column keys from Physical operators,
/// the input-set contract, and recorded canon boundaries.
/// `headings` is the local heading analysis of this same program. The boundary
/// callback receives the inherited key before the definition's own canon and
/// supplies its recorded or proposed boundary. No asserted partial key or
/// consumer evidence participates in the transfer.
pub fn uniqueness(
    program: &Program,
    headings: &BTreeMap<String, Vec<String>>,
    disjoint: &BTreeSet<String>,
    mut canon: impl FnMut(&Definition, Option<&[String]>) -> bool,
) -> BTreeMap<String, Vec<String>> {
    let mut keys = BTreeMap::new();
    for definition in &program.program.definitions {
        let name = symbol_name(&definition.name);
        let heading = &headings[&name];
        let inherited = inherited_key(
            &definition.operator,
            heading,
            disjoint.contains(&name),
            |input| keys.get(&symbol_name(input)).map(Vec::as_slice),
        );
        // Formal rule PH-UniqueCanon: A recorded boundary supplies the full-heading key.
        let boundary = canon(definition, inherited.as_deref());
        if let Some(key) = inherited.or_else(|| boundary.then(|| heading.clone())) {
            keys.insert(name, key);
        }
    }
    keys
}


/// Inherit an already established uniqueness key through one operator.
/// Canonical boundaries are applied by the caller after this transfer.
/// `disjoint` is the checked operator-disjointness fact for this result.
pub fn inherited_key<'a>(
    operator: &Operator,
    heading: &[String],
    disjoint: bool,
    mut key: impl FnMut(&Ident) -> Option<&'a [String]>,
) -> Option<Vec<String>> {
    match operator {
        // Formal rule PH-UniqueUnion: Disjoint arms must each be duplicate-free.
        Operator::Union(union) => (disjoint && union.operands.iter().all(|arm| key(arm).is_some()))
            .then(|| heading.to_vec()),
        // Formal rule PH-UniqueInput: Every input traversal enumerates a set of full rows.
        Operator::Rename(_) => Some(heading.to_vec()),
        // Formal rule PH-UniqueUnit: Unit has at most its one empty valuation.
        Operator::Unit(_) => Some(Vec::new()),
        Operator::Bounded(b) => match &b.read.left {
            Some(l) if b.read.membership => key(l).map(<[String]>::to_vec),
            Some(l) => key(l).zip(key(&b.read.right)).map(combined_key),
            None if b.read.membership => Some(Vec::new()),
            None => key(&b.read.right).map(<[String]>::to_vec),
        },
        Operator::Probe(_, k) | Operator::Merge(_, k) => {
            // Formal rule PH-UniqueJoin: A joined valuation determines both operand keys.
            key(&k.left).zip(key(&k.right)).map(combined_key)
        }
        // Formal rule PH-UniqueAnti: Membership filtering preserves the left key.
        Operator::Semi(_, k) | Operator::Anti(_, k) => key(&k.left).map(<[String]>::to_vec),
        // Formal rule PH-UniqueSelect: Closed equalities make their columns constant across retained rows.
        Operator::Select(s) | Operator::Point(_, s) => {
            use cq_syntax::constraint::{Comparison, Constraint, Term};
            key(&s.input).map(|input_key| input_key.iter().filter(|column| {
                !(s.condition.equalities.iter().any(|equality| {
                    symbol_name(&equality.left) == **column
                        && matches!(equality.right, cq_syntax::EqualityValue::Literal(_))
                }) || s.condition.constraints.iter().any(|constraint| {
                    let Constraint::Compare { left, comparison: Comparison::Eq(_), right } = constraint else {
                        return false;
                    };
                    match (left, right) {
                        (Term::Variable(variable), Term::Literal(_) | Term::Closed(_))
                        | (Term::Literal(_) | Term::Closed(_), Term::Variable(variable)) => {
                            symbol_name(variable) == **column
                        }
                        _ => false,
                    }
                }))
            }).cloned().collect())
        }
        // Formal rule PH-UniqueFilter: Guard and scalar extension preserve the input key.
        Operator::Bind(b) if b.for_token.is_none() => key(&b.input).map(<[String]>::to_vec),
        // Formal rule PH-UniqueGenerator: An opaque generator can repeat a valuation.
        Operator::Bind(_) => None,
        Operator::Guard(g) => key(&g.input).map(<[String]>::to_vec),
        Operator::Project(p) => {
            // Formal rule PH-UniqueProject: Retaining every key column preserves uniqueness.
            // Formal rule PH-UniqueProjectDrop: Losing a key column loses the proof.
            key(&p.input).filter(|key| key.iter().all(|k| heading.contains(k))).map(<[String]>::to_vec)
        }
        Operator::Group(group) => {
            // Formal rule PH-UniqueGroup: One row per grouping tuple; captures are fixed.
            let mut keys: Vec<_> = group.keys.iter().map(symbol_name)
                .filter(|key| heading.contains(key)).collect();
            keys.sort();
            Some(keys)
        }
    }
}

fn combined_key((left, right): (&[String], &[String])) -> Vec<String> {
    let mut columns = Vec::with_capacity(left.len() + right.len());
    columns.extend(left.iter().chain(right).cloned());
    columns.sort();
    columns.dedup();
    columns
}

/// Physical rewrites preserve the named logical graph and satisfy their read contracts.
/// Operator choices, retention modes and canonicalization may change while
/// declarations, operands, relational predicates and Rust payloads remain fixed.
/// Definitions may commute in dependency order. Rust expressions retain their
/// payload and free-variable dependencies, without additional ordering barriers.
/// PH-KeyProjection additionally permits a private retained key view on a
/// smallest membership edge; erasing that view restores the exact named graph.
/// PH-ConstantGuard permits a private literal-column rename/select/project
/// expansion; erasure restores the original occurrence's literal restrictions.
pub fn check_rewrite(source: &Program, target: &Program) -> syn::Result<()> {
    let source_facts = contract::check(source)?;
    // The contract is a function of the program: one program has one analysis.
    let target_analysis;
    let target_facts = if std::ptr::eq(source, target) {
        &source_facts
    } else {
        target_analysis = contract::check(target)?;
        &target_analysis
    };
    let target_definitions: BTreeMap<_, _> = target
        .program
        .definitions
        .iter()
        .map(|definition| (symbol_name(&definition.name), definition))
        .collect();
    let source_definitions: BTreeMap<_, _> = source
        .program
        .definitions
        .iter()
        .map(|definition| (symbol_name(&definition.name), definition))
        .collect();
    let mut key_views = BTreeSet::new();
    let mut projected_memberships = BTreeSet::new();
    let mut constant_guards = BTreeSet::new();
    for definition in &source.program.definitions {
        let Operator::Rename(original) = &definition.operator else {
            continue;
        };
        let Some(constants) = &original.constants else {
            continue;
        };
        if constants.bindings.is_empty() {
            continue;
        }
        let Some(replacement) = target_definitions.get(&symbol_name(&definition.name)) else {
            continue;
        };
        let Operator::Project(project) = &replacement.operator else {
            continue;
        };
        let Some(filtered) = target_definitions.get(&symbol_name(&project.input)) else {
            continue;
        };
        let Operator::Select(select) = &filtered.operator else {
            continue;
        };
        let Some(raw) = target_definitions.get(&symbol_name(&select.input)) else {
            continue;
        };
        let Operator::Rename(renamed) = &raw.operator else {
            continue;
        };
        // PH-ConstantGuard: inspect the recorded expansion, not the producer's
        // naming algorithm. Private pipe intermediates introduce exactly the
        // constant columns that the original occurrence restricted.
        if [raw, filtered].iter().any(|d| {
            source_definitions.contains_key(&symbol_name(&d.name))
                || !matches!(d.mode, Mode::Pipe(_))
                || d.canon.is_some()
                || target
                    .program
                    .definitions
                    .iter()
                    .flat_map(|d| d.operator.operands())
                    .filter(|operand| **operand == d.name)
                    .count()
                    != 1
        }) || raw.name == filtered.name
            || renamed.constants.is_some()
            || renamed.mapping.len() != original.mapping.len() + constants.bindings.len()
            || project
                .attributes
                .iter()
                .ne(original.mapping.iter().map(|m| &m.target))
        {
            continue;
        }
        let mut restored = renamed.clone();
        restored.mapping = original.mapping.clone();
        restored.constants = original.constants.clone();
        if &restored != original
            || !renamed
                .mapping
                .iter()
                .take(original.mapping.len())
                .eq(original.mapping.iter())
        {
            continue;
        }
        let mut conditions = Vec::new();
        let mut valid = true;
        for (mapping, binding) in renamed
            .mapping
            .iter()
            .skip(original.mapping.len())
            .zip(&constants.bindings)
        {
            if mapping.source != binding.column {
                valid = false;
                break;
            }
            let variable = &mapping.target;
            let value = &binding.value;
            conditions.push(quote::quote!(#variable = #value));
        }
        if !valid {
            continue;
        }
        let expected: cq_syntax::algebra::Theta = syn::parse2(quote::quote!(#(#conditions),*))?;
        if select.condition != expected {
            continue;
        }
        key_views.insert(symbol_name(&raw.name));
        key_views.insert(symbol_name(&filtered.name));
        constant_guards.insert(symbol_name(&definition.name));
    }
    for (position, definition) in target.program.definitions.iter().enumerate() {
        if !matches!(&definition.operator, Operator::Probe(_, key)
            if matches!(key.choice, Some(Choice::Smallest(_))))
        {
            continue;
        }
        let Some(site) = intersection(&target.program.definitions[position..], target_facts)
        else {
            continue;
        };
        for offset in 1..site.keys.len() {
            let member = &target.program.definitions[position + offset];
            let Operator::Semi(_, key) = &member.operator else {
                continue;
            };
            let view_name = symbol_name(&key.right);
            if source_definitions.contains_key(&view_name) {
                continue;
            }
            let view = target_definitions[&view_name];
            let Operator::Project(project) = &view.operator else {
                continue;
            };
            let Some(original) = source_definitions.get(&symbol_name(&member.name)) else {
                continue;
            };
            let Operator::Semi(_, original_key) = &original.operator else {
                continue;
            };
            let columns: BTreeSet<_> = key.columns.iter().map(symbol_name).collect();
            let projected: BTreeSet<_> = project.attributes.iter().map(symbol_name).collect();
            if !matches!(view.mode, Mode::Let(_))
                || project.input != original_key.right
                || key.left != original_key.left
                || key.columns != original_key.columns
                || projected != columns
                || target
                    .program
                    .definitions
                    .iter()
                    .flat_map(|d| d.operator.operands())
                    .filter(|operand| **operand == view.name)
                    .count()
                    != 1
            {
                continue;
            }
            key_views.insert(view_name);
            projected_memberships.insert(symbol_name(&member.name));
        }
    }
    if source.program.declarations != target.program.declarations
        || source.program.captures != target.program.captures
        || source_facts.consumer_canonical != target_facts.consumer_canonical
        || source.program.head != target.program.head
        || source.program.returned != target.program.returned
        || source.program.definitions.len() + key_views.len() != target.program.definitions.len()
        || source.program.definitions.iter().any(|definition| {
            target_definitions
                .get(&symbol_name(&definition.name))
                .is_none_or(|target| {
                    !same_logical_operator(&definition.operator, &target.operator)
                        && !projected_memberships.contains(&symbol_name(&definition.name))
                        && !constant_guards.contains(&symbol_name(&definition.name))
                })
        })
    {
        return error(
            &target.program.returned,
            "Physical rewrite changes RA erasure",
        );
    }

    Ok(())
}

// Probe/merge implement the same join; point retains the same selection.
fn same_logical_operator(source: &Operator, target: &Operator) -> bool {
    match (source, target) {
        (Operator::Union(s), Operator::Union(t)) => {
            let mut source = s.logical();
            let mut target = t.logical();
            if source.origin.as_ref().is_none_or(|o| o.fallback.is_none())
                && target.origin.as_ref().is_none_or(|o| o.fallback.is_none())
            {
                let mut a: Vec<_> = source.operands.into_iter().collect();
                let mut b: Vec<_> = target.operands.into_iter().collect();
                a.sort_by_key(symbol_name);
                b.sort_by_key(symbol_name);
                source.operands = a.into_iter().collect();
                target.operands = b.into_iter().collect();
            }
            source == target
        }
        (Operator::Unit(s), Operator::Unit(t)) => s == t,
        (Operator::Rename(s), Operator::Rename(t)) => s == t,
        (Operator::Bounded(s), Operator::Bounded(t)) => s == t,
        (Operator::Select(s) | Operator::Point(_, s), Operator::Select(t) | Operator::Point(_, t)) => s == t,
        (Operator::Bind(s), Operator::Bind(t)) => s == t,
        (Operator::Guard(s), Operator::Guard(t)) => s == t,
        (Operator::Project(s), Operator::Project(t)) => s == t,
        (Operator::Group(s), Operator::Group(t)) => s == t,
        (
            Operator::Probe(_, s) | Operator::Merge(_, s),
            Operator::Probe(_, t) | Operator::Merge(_, t),
        )
        | (Operator::Semi(_, s), Operator::Semi(_, t))
        | (Operator::Anti(_, s), Operator::Anti(_, t)) => {
            s.left == t.left && s.right == t.right && s.columns == t.columns
        }
        _ => false,
    }
}

impl cq_stage::Language for Program {
    fn context(&self) -> cq_stage::Context {
        cq_stage::Context {
            consumer_canonical: self.program.consumer_canonical.is_some(),
        }
    }
    fn check(&self) -> syn::Result<()> {
        contract::check(self).map(|_| ())
    }
    fn check_rewrite(source: &Self, target: &Self) -> syn::Result<()> {
        check_rewrite(source, target)
    }
}
