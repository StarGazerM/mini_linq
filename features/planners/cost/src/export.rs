//! Versioned, deterministic input for an external planner.
//!
//! Canonical compiler-language text is authoritative, including all opaque
//! expressions, premises, reductions and invocation queues. JSON projections
//! are checked against that text, not against a replay of the scheduler.
use cq_lang_cq as cq;
use cq_lang_datalog_round as round;
use cq_lang_vo as vo;
use cq_syntax::symbol_name;
use quote::ToTokens;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt;

pub const SCHEMA: &str = "mini-linq.planner-input.v1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportError(pub String);
impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
}
impl std::error::Error for ExportError {}
impl From<syn::Error> for ExportError {
    fn from(error: syn::Error) -> Self { Self(error.to_string()) }
}
impl From<serde_json::Error> for ExportError {
    fn from(error: serde_json::Error) -> Self { Self(error.to_string()) }
}
pub type Result<T, E = ExportError> = std::result::Result<T, E>;

fn require(condition: bool, message: &str) -> Result<()> {
    if condition { Ok(()) } else { Err(ExportError(message.into())) }
}
fn text(value: &(impl ToTokens + ?Sized)) -> String { value.to_token_stream().to_string() }
pub fn sha256(bytes: impl AsRef<[u8]>) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes.as_ref()))
}
fn check_hash(value: &str) -> Result<()> {
    require(value.len() == 71 && value.starts_with("sha256:")
        && value.as_bytes()[7..].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c)),
        "expected sha256:<64 lowercase hex digits>")
}

/// Caller-supplied compiler build identity and the actual invocation description.
/// The compiler digest is an identity, not a claim that export rebuilt a compiler.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    pub compiler_hash: String,
    pub target: Target,
    pub invocation: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Target { Cpu, CpuPar, Gpu }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DatasetIdentity {
    /// No evidence supplied: unknown, not the identity of an empty dataset.
    Unbound {},
    Bound { dataset_hash: String, schema_hash: String, evidence_hash: String },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub source_hash: String,
    /// Canonical semantic source with only declared_evidence erased; numeric
    /// run evidence may cite this digest without creating a self-reference.
    pub program_hash: String,
    pub compiler_hash: String,
    pub configuration_hash: String,
    /// Binds every consumed plan and candidate projection, not merely its source.
    pub checked_records_hash: String,
    pub dataset: DatasetIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "language", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckedIr {
    Cq {},
    /// Complete Round includes Source, Strata, Incremental and Storage records.
    Datalog { round: String, source_form: SourceForm },
}
/// Which spelling of a Round's source program a Datalog record was given.
/// Both name one program: identity hashes the authored program either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceForm {
    /// The program the production pipeline starts from: the Round's recorded
    /// source with its DL-Specialize views and hoisted invariants erased.
    Authored,
    /// The Round's recorded source exactly: a re-entered checked Round, e.g.
    /// one whose evidence binds its views.
    Recorded,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlannerInput {
    pub schema: String,
    pub identity: Identity,
    pub configuration: Configuration,
    /// Exact UTF-8 input bytes, not a pathname or generated Rust translation.
    pub source: String,
    pub checked_ir: CheckedIr,
    /// All holes, including negative-key construction holes, in compiler order.
    pub holes: Vec<Hole>,
    pub layouts: Vec<Layout>,
    /// Digest of this entire record with this field replaced by the empty string.
    pub input_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    /// Checked independently with cq_evidence, never legacy PlanOptions.
    pub canonical_json: String,
    /// The complete declared_evidence attachment, including explicit aliases.
    pub attachment_ir: String,
    pub bindings: Vec<EvidenceBinding>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceBinding {
    pub input_relation: String,
    pub dataset_relation: String,
    pub view: EvidenceView,
    pub columns: Vec<EvidenceColumn>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceView { Full, Delta, Subset }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceColumn {
    pub input_column: String,
    pub dataset_column: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Origin {
    Cq {},
    Rule {
        stratum: usize,
        seed: bool,
        variant: usize,
        source_rule: usize,
        source_label: Option<String>,
        /// Source's single-head rule index plus head relation is the split-head
        /// identity. Export does not invent a pre-elaboration multihead label.
        head_relation: usize,
        original_delta: Option<usize>,
        driver: String,
        permutation: Vec<usize>,
        authored: bool,
        admission: String,
        fanout: Vec<String>,
    },
    NegativeKey { stratum: usize, key: usize, relation: usize },
    /// DL-ViewHole: the compiled hole maintaining filtered view `view` from
    /// its base `base` (Round relation indices) by one fixed scan. It owns no
    /// admission, wave or planning invocation, so it has no order advice.
    View { view: usize, base: usize, scan: ViewScan },
}
/// What a view hole scans (DL-ViewHole, CK-DL-ViewHole).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ViewScan {
    /// `Stratum.view_holes`: the base member's delta, in each publication
    /// transaction of the base in stratum `stratum`.
    Delta { stratum: usize },
    /// `RoundContext.view_loads`: the base's canonical full layout `layout`,
    /// once, where the base's full state is loaded.
    Load { layout: usize },
}
impl Origin {
    /// Whether the hole runs in every round on the delta of its changing
    /// occurrence: a steady rule variant, or a view hole on its base's delta
    /// (DL-FilterView: |δR_t| rows per step, |R_T| in total).
    pub fn changing(&self) -> bool {
        matches!(self, Self::Rule { seed: false, .. } | Self::View { scan: ViewScan::Delta { .. }, .. })
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hole {
    pub id: usize,
    pub origin: Origin,
    pub source_cq: String,
    pub normalized_cq: String,
    pub checked_vo: String,
    pub vo_hash: String,
    pub captures_ir: String,
    pub ordering_ir: Option<String>,
    pub evidence: Option<Evidence>,
    pub candidate: Scope,
    /// Source-written proof reference, NOT another recorded executable plan.
    /// Contains every predicate even when the incumbent uses Restrict instead.
    /// Its coverage/binding analysis deliberately imposes no VO-Order schedule.
    pub candidate_reference: Scope,
    pub occurrences: Vec<Occurrence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Occurrence {
    /// CQ scope path alternates enclosing body-clause and branch ordinals.
    pub source_path: Vec<usize>,
    pub normalized_path: Vec<usize>,
    pub logical_relation: String,
    pub input_relation: String,
    /// Input-column ordinal -> logical source-column ordinal.
    pub columns: Vec<usize>,
    pub version: Version,
    pub demand: Option<Demand>,
    /// VO step paths alternate enclosing step and branch ordinals.
    pub vo_steps: Vec<Vec<usize>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Version { Full, Delta }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Demand {
    pub kind: String,
    pub index: usize,
    pub columns: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub version: Version,
    pub index: usize,
    pub logical_relation: String,
    pub input_relation: String,
    pub columns: Vec<usize>,
    pub key: usize,
    pub provider_ir: String,
    pub hasher_ir: String,
    pub maintenance: String,
    pub protocol_ir: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    /// Complete normalized candidate body, not just the introducing atoms.
    pub clauses: Vec<Clause>,
    /// All positive occurrences in this scope; nested scopes are separate.
    pub positive_clauses: Vec<usize>,
    pub steps: Vec<Step>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClauseKind { Atom, Block, Equality, Constraint, OpaqueGuard, OpaqueLet, OpaqueFor, Negation }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clause {
    pub index: usize,
    pub kind: ClauseKind,
    pub ir: String,
    pub opaque: Option<OpaqueBindings>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpaqueBindings {
    /// Supplied lexical analysis, not a Rust-expression classifier in this tool.
    pub observed_free_names: Vec<String>,
    pub conservative_environment: bool,
    pub bindings: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub index: usize,
    pub ir: String,
    pub required: Vec<String>,
    pub provides: Vec<String>,
    pub bound_before: Vec<String>,
    pub provided_before: Vec<String>,
    pub introduces: Vec<String>,
    pub atom: bool,
    pub preprocessing: bool,
    pub occurrence: Option<Vec<usize>>,
    /// Block kind/placement are semantic scope boundaries, not guessed barriers.
    pub block_kind: Option<String>,
    pub block_placement: Option<String>,
    pub domain_requires: Vec<String>,
    pub branches: Vec<Scope>,
}

thread_local! {
    // A program repeats one evidence document in every hole: the last
    // document checked and serialized on this thread is kept.
    static CANONICAL: std::cell::RefCell<Option<(std::sync::Arc<cq_evidence::DatasetEvidence>, String)>> = const { std::cell::RefCell::new(None) };
}
thread_local! {
    // Consumers of one record ask for its recorded source per hole: the last
    // one parsed on this thread is kept, keyed by the record's input hash.
    static RECORDED: std::cell::RefCell<Option<(String, std::rc::Rc<round::incremental::source::Program>)>> = const { std::cell::RefCell::new(None) };
}
fn canonical(document: &std::sync::Arc<cq_evidence::DatasetEvidence>) -> Result<String> {
    if let Some(json) = CANONICAL.with(|last| last.borrow().as_ref().filter(|(held, _)| std::sync::Arc::ptr_eq(held, document)).map(|(_, json)| json.clone())) {
        return Ok(json);
    }
    let json = document.canonical_json().map_err(|e| ExportError(e.to_string()))?;
    CANONICAL.with(|last| *last.borrow_mut() = Some((std::sync::Arc::clone(document), json.clone())));
    Ok(json)
}

fn evidence(record: Option<&cq_syntax::declared_evidence::DeclaredEvidence>) -> Result<Option<Evidence>> {
    record.map(|record| Ok(Evidence {
        canonical_json: canonical(&record.document)?,
        attachment_ir: text(record),
        bindings: record.bindings.iter().map(|binding| EvidenceBinding {
            input_relation: symbol_name(&binding.relation),
            dataset_relation: binding.source.clone(),
            view: match binding.view {
                cq_syntax::declared_evidence::EvidenceView::Full => EvidenceView::Full,
                cq_syntax::declared_evidence::EvidenceView::Delta => EvidenceView::Delta,
                cq_syntax::declared_evidence::EvidenceView::Subset => EvidenceView::Subset,
            },
            columns: binding.columns.iter().map(|column| EvidenceColumn {
                input_column: symbol_name(&column.column),
                dataset_column: column.source.clone(),
            }).collect(),
        }).collect(),
    })).transpose()
}
fn dataset(record: Option<&cq_syntax::declared_evidence::DeclaredEvidence>) -> Result<DatasetIdentity> {
    match record {
        None => Ok(DatasetIdentity::Unbound {}),
        Some(record) => {
            let canonical = canonical(&record.document)?;
            Ok(DatasetIdentity::Bound {
                dataset_hash: record.document.dataset.hash.clone(),
                schema_hash: record.document.dataset.schema_hash.clone(),
                evidence_hash: sha256(canonical),
            })
        }
    }
}
fn identity(source: &str, program: &impl ToTokens, config: &Configuration, dataset: DatasetIdentity) -> Result<Identity> {
    check_hash(&config.compiler_hash)?;
    require(!config.invocation.trim().is_empty(), "configuration invocation must not be blank")?;
    Ok(Identity {
        source_hash: sha256(source), program_hash: sha256(text(program)),
        compiler_hash: config.compiler_hash.clone(),
        configuration_hash: sha256(serde_json::to_vec(config)?), dataset,
        checked_records_hash: String::new(),
    })
}

fn scope(body: &cq::CommaList<cq::BodyItem>, steps: &[vo::Step], analysis: &vo::Analysis) -> Result<Scope> {
    let clauses = body.iter().enumerate().map(|(index, item)| {
        let kind = match item {
            cq::BodyItem::Positive { .. } => ClauseKind::Atom,
            cq::BodyItem::Block(_) => ClauseKind::Block,
            cq::BodyItem::Equality(_) => ClauseKind::Equality,
            cq::BodyItem::Constraint(_) => ClauseKind::Constraint,
            cq::BodyItem::Filter(_) => ClauseKind::OpaqueGuard,
            cq::BodyItem::Let(_) => ClauseKind::OpaqueLet,
            cq::BodyItem::For(_) => ClauseKind::OpaqueFor,
            cq::BodyItem::Negation(_) => ClauseKind::Negation,
            _ => return Err(ExportError("unsupported clause at checked normal-form boundary".into())),
        };
        Ok(Clause { index, kind, ir: text(item), opaque: item.rust_step().map(|rust| OpaqueBindings {
            observed_free_names: rust.free_variables.names.into_iter().collect(),
            conservative_environment: rust.free_variables.opaque,
            bindings: rust.bindings.iter().map(symbol_name).collect(),
        }) })
    }).collect::<Result<Vec<_>>>()?;
    let mut records = Vec::with_capacity(steps.len());
    for (index, step) in steps.iter().enumerate() {
        let facts = &analysis.order[index];
        let mut record = Step {
            index, ir: text(step), required: facts.required.iter().cloned().collect(),
            provides: facts.provides.iter().cloned().collect(),
            bound_before: analysis.bound_before[index].clone(),
            provided_before: analysis.provided_before[index].iter().cloned().collect(),
            introduces: analysis.introduces[index].clone(), atom: facts.atom,
            preprocessing: facts.preprocessing, occurrence: None,
            block_kind: None, block_placement: None, domain_requires: Vec::new(), branches: Vec::new(),
        };
        match step {
            vo::Step::Atom(atom, _) => record.occurrence = Some(occurrence_path(&atom.clause)),
            vo::Step::Block(block, _) => {
                let clause = block.source.clause();
                record.occurrence = Some(occurrence_path(&block.source.clause));
                record.block_kind = Some(match block.kind { cq::blocks::Kind::Union => "union", cq::blocks::Kind::Fallback => "fallback" }.into());
                record.block_placement = Some(text(&block.placement));
                record.domain_requires = analysis.domain_requires.get(&clause).into_iter().flatten().cloned().collect();
                let cq::BodyItem::Block(source) = &body[clause] else {
                    return Err(ExportError("checked block has no candidate scope".into()));
                };
                for ((source, branch), facts) in source.branches.iter().zip(&block.branches).zip(&analysis.branches[&clause]) {
                    record.branches.push(scope(&source.body, &branch.steps, facts)?);
                }
            }
            _ => {}
        }
        records.push(record);
    }
    Ok(Scope {
        positive_clauses: body.iter().enumerate().filter_map(|(i, item)| matches!(item, cq::BodyItem::Positive { .. } | cq::BodyItem::Block(_)).then_some(i)).collect(),
        clauses, steps: records,
    })
}

fn occurrence_path(path: &cq_syntax::Occurrence) -> Vec<usize> {
    path.0.iter().map(|part| part.parse().expect("checked occurrence ordinal")).collect()
}
fn step_paths(steps: &[vo::Step], wanted: &[usize], prefix: &[usize], result: &mut Vec<Vec<usize>>) {
    for (index, step) in steps.iter().enumerate() {
        let mut path = prefix.to_vec();
        path.push(index);
        match step {
            vo::Step::Atom(atom, _) if occurrence_path(&atom.clause) == wanted => result.push(path),
            vo::Step::Block(block, _) => {
                if occurrence_path(&block.source.clause) == wanted { result.push(path.clone()); }
                for (branch, body) in block.branches.iter().enumerate() {
                    let mut nested = path.clone(); nested.push(branch);
                    step_paths(&body.steps, wanted, &nested, result);
                }
            }
            _ => {}
        }
    }
}
fn map_occurrences(source: &cq::CommaList<cq::BodyItem>, normal: &cq::CommaList<cq::BodyItem>, source_prefix: &[usize], normal_prefix: &[usize], steps: &[vo::Step], records: &mut Vec<Occurrence>) -> Result<()> {
    let positives = |body: &cq::CommaList<cq::BodyItem>| body.iter().enumerate().filter_map(|(i, item)| matches!(item, cq::BodyItem::Positive { .. } | cq::BodyItem::Block(_)).then_some(i)).collect::<Vec<_>>();
    let original = positives(source);
    let normalized = positives(normal);
    require(original.len() == normalized.len(), "normalization changed candidate occurrence coverage")?;
    for (a, b) in original.into_iter().zip(normalized) {
        let mut source_path = source_prefix.to_vec(); source_path.push(a);
        let mut normalized_path = normal_prefix.to_vec(); normalized_path.push(b);
        match (&source[a], &normal[b]) {
            (cq::BodyItem::Positive { atom: old }, cq::BodyItem::Positive { atom }) => {
                let mut vo_steps = Vec::new(); step_paths(steps, &normalized_path, &[], &mut vo_steps);
                require(!vo_steps.is_empty(), "candidate occurrence has no checked VO read")?;
                records.push(Occurrence { source_path, normalized_path, logical_relation: symbol_name(&old.relation), input_relation: symbol_name(&atom.relation), columns: (0..old.args.len()).collect(), version: Version::Full, demand: None, vo_steps });
            }
            (cq::BodyItem::Block(old), cq::BodyItem::Block(new)) => {
                require(old.branches.len() == new.branches.len(), "normalization changed branch coverage")?;
                for (branch, (old, new)) in old.branches.iter().zip(&new.branches).enumerate() {
                    let mut sp = source_path.clone(); sp.push(branch);
                    let mut np = normalized_path.clone(); np.push(branch);
                    map_occurrences(&old.body, &new.body, &sp, &np, steps, records)?;
                }
            }
            _ => return Err(ExportError("normalization changed occurrence kind".into())),
        }
    }
    Ok(())
}

/// Mechanical source-to-proof-reference translation. There is exactly one step
/// per source clause, in source order; no readiness drainage or ranking occurs.
/// The production reference checker, not this adapter, supplies binding facts.
fn reference_steps(
    body: &cq::CommaList<cq::BodyItem>,
    context: &BTreeSet<String>,
    parent: Option<(&cq_syntax::Occurrence, usize)>,
) -> Result<Vec<vo::Step>> {
    let mut written = context.clone();
    let mut result = Vec::with_capacity(body.len());
    for (index, item) in body.iter().enumerate() {
        let path = match parent {
            Some((path, branch)) => path.child(branch, index),
            None => cq_syntax::Occurrence::new(index),
        };
        let step = match item {
            cq::BodyItem::Positive { atom } => {
                written.extend(atom.variables().map(symbol_name));
                vo::Step::Atom(vo::Subatom {
                    relation: atom.relation.clone(), at: Default::default(),
                    clause: path, paren: Default::default(),
                    access: None,
                    columns: atom.variables().cloned().map(vo::Column::Variable).collect(),
                }, Default::default())
            }
            cq::BodyItem::Block(block) => {
                let facts = block.analyze(&written);
                let context = facts.free.keys().cloned().collect();
                let mut branches = Vec::with_capacity(block.branches.len());
                for (branch, source) in block.branches.iter().enumerate() {
                    branches.push(vo::blocks::Branch {
                        brace: source.brace,
                        steps: reference_steps(&source.body, &context, Some((&path, branch)))?,
                    });
                }
                written.extend(facts.interface.keys().cloned());
                vo::Step::Block(vo::blocks::Block {
                    source: vo::Subatom {
                        relation: syn::Ident::new("block", proc_macro2::Span::call_site()),
                        at: Default::default(), clause: path, paren: Default::default(),
                        access: None,
                        columns: facts.free.values().chain(facts.interface.values())
                            .cloned().map(vo::Column::Variable).collect(),
                    },
                    placement: if facts.rust { vo::Placement::Correlated } else { vo::Placement::Hoisted },
                    kind: block.kind, branches,
                }, Default::default())
            }
            cq::BodyItem::Equality(value) => vo::Step::Equality(value.clone(), Default::default()),
            cq::BodyItem::Constraint(value) => vo::Step::Constraint(value.clone(), Default::default()),
            cq::BodyItem::Negation(value) => vo::Step::Negation(value.clone(), Default::default()),
            cq::BodyItem::Filter(value) => vo::Step::Guard(value.clone(), Default::default()),
            cq::BodyItem::Let(value) => vo::Step::Let(value.clone(), Default::default()),
            cq::BodyItem::For(value) => vo::Step::For(value.clone(), Default::default()),
            _ => return Err(ExportError("non-normal clause in candidate reference".into())),
        };
        if let Some(rust) = item.rust_step() {
            written.extend(rust.bindings.iter().map(symbol_name));
        }
        result.push(step);
    }
    Ok(result)
}

fn hole(source: &cq::Program, normal: &cq::Program, id: usize, plan: &vo::Program, origin: Origin) -> Result<Hole> {
    cq::contract::check(source)?;
    let analysis = vo::contract::check(normal, plan)?;
    // Check the supplied normalization; do not replace the recorded CQ.
    require(cq::normal::normalize(source)? == *normal, "checked VO source differs from this complete normalized candidate")?;
    let reference = reference_steps(&normal.query.body, &BTreeSet::new(), None)?;
    let reference_analysis = vo::order::analyze_reference(normal, &reference)?;
    let mut occurrences = Vec::new();
    map_occurrences(&source.query.body, &normal.query.body, &[], &[], &plan.valuation.steps, &mut occurrences)?;
    let checked_vo = text(plan);
    Ok(Hole {
        id, origin, source_cq: text(source), normalized_cq: text(normal),
        vo_hash: sha256(&checked_vo), checked_vo, captures_ir: text(&normal.query.captures),
        ordering_ir: plan.valuation.ordering.as_ref().map(text), evidence: evidence(normal.declared_evidence.as_ref())?,
        candidate: scope(&normal.query.body, &plan.valuation.steps, &analysis)?, occurrences,
        candidate_reference: scope(&normal.query.body, &reference, &reference_analysis)?,
    })
}

fn seal(mut record: PlannerInput) -> Result<PlannerInput> {
    record.identity.checked_records_hash = sha256(serde_json::to_vec(&(
        &record.checked_ir, &record.holes, &record.layouts,
    ))?);
    record.input_hash.clear();
    record.input_hash = sha256(serde_json::to_vec(&record)?);
    Ok(record)
}
/// Project a consumed checked CQ/VO pair. Does not select an order or a provider.
pub fn export_cq(source: &str, normal: &cq::Program, plan: &vo::Program, configuration: Configuration) -> Result<PlannerInput> {
    let mut program: cq::Program = syn::parse_str(source)?;
    // Numeric attachments may themselves cite program_hash. Exclude only this
    // nonsemantic attachment, retaining legacy keys and authored ordering.
    let declared = program.declared_evidence.take();
    let identity = identity(source, &program, &configuration, dataset(declared.as_ref())?)?;
    program.declared_evidence = declared;
    seal(PlannerInput {
        schema: SCHEMA.into(), identity, configuration, source: source.into(), checked_ir: CheckedIr::Cq {},
        holes: vec![hole(&program, normal, 0, plan, Origin::Cq {})?], layouts: Vec::new(), input_hash: String::new(),
    })
}

/// Project the complete checked Round and the normalized CQ/VO pairs consumed
/// for every hole. Missing key/seed/steady holes and unrelated programs are errors.
pub fn export_datalog(source: &str, program: &round::Program, plans: &[(cq::Program, vo::Program)], configuration: Configuration) -> Result<PlannerInput> {
    use round::storage::text::Text;
    round::contract::check(program)?;
    match configuration.target {
        Target::Cpu => require(
            program.storage.device.is_none() && program.execution.is_empty()
                && program.holes.iter().all(|hole| hole.interface != round::HoleInterface::Batch),
            "CPU target conflicts with recorded device, batch or parallel execution",
        )?,
        Target::CpuPar => {
            let partitioned: BTreeSet<_> = program.execution.iter().map(|entry| entry.hole).collect();
            let scans_covered = program.context.strata.iter()
                .flat_map(|stratum| stratum.seeds.iter().chain(&stratum.steps))
                .filter(|rule| rule.scan.is_some())
                .all(|rule| partitioned.contains(&rule.hole));
            require(
                program.storage.device.is_none() && scans_covered
                    && program.execution.iter().all(|entry| entry.strategy == "rayon_sharded")
                    && program.holes.iter().all(|hole| hole.interface != round::HoleInterface::Batch),
                "CPU-par target requires rayon_sharded certificates for every eligible scan and no device/batch holes",
            )?;
        }
        Target::Gpu => require(
            program.storage.device.is_some() && program.execution.is_empty()
                && program.holes.iter().all(|hole| hole.interface == round::HoleInterface::Batch),
            "GPU target requires recorded device storage and batch holes without CPU execution",
        )?,
    }
    require(plans.len() == program.holes.len(), "export requires exactly one checked VO per Round hole")?;
    let mut parsed: round::incremental::source::Program = syn::parse_str(source)?;
    let original = &program.storage.incremental.strata.source;
    // CK-DL-Specialize: erasing the views (WF-DL-Specialization), then the
    // hoisted invariants (DL-InvariantProjection) recovers the authored source exactly.
    let mut authored = round::incremental::source::invariants::erase(&round::incremental::source::views::erase(original)?)?;
    let source_form = if parsed == authored {
        SourceForm::Authored
    } else if &parsed == original {
        SourceForm::Recorded
    } else {
        return Err(ExportError("Round embeds a different source program: neither its recorded source nor that source with its views and hoisted invariants erased (CK-DL-Specialize)".into()));
    };
    let declared = parsed.declared_evidence.take();
    authored.declared_evidence = None;
    let identity = identity(source, &authored, &configuration, dataset(declared.as_ref())?)?;
    let mut origins = vec![None; plans.len()];
    // DL-ViewGuard: per rule hole, the number of guard occurrences fork removed.
    let mut guards = vec![0; plans.len()];
    for (stratum, component) in program.context.strata.iter().enumerate() {
        for (seed, rules) in [(true, &component.seeds), (false, &component.steps)] {
            for rule in rules {
                let variant = &program.storage.incremental.variants[rule.variant];
                require(origins[rule.hole].is_none(), "a Round hole has multiple owners")?;
                guards[rule.hole] = rule.guards.len();
                origins[rule.hole] = Some(Origin::Rule {
                    stratum, seed, variant: rule.variant, source_rule: variant.rule,
                    source_label: original.labels[variant.rule].as_ref().map(symbol_name),
                    head_relation: rule.head, original_delta: variant.delta,
                    driver: text(&program.storage.incremental.driver), permutation: variant.order.clone(),
                    authored: variant.authored, admission: rule.known.text().to_string(),
                    fanout: rule.fanout.iter().map(|f| f.text().to_string()).collect(),
                });
            }
        }
        for (key, owner) in component.keys.iter().enumerate() {
            require(origins[owner.hole].is_none(), "a key hole has multiple owners")?;
            origins[owner.hole] = Some(Origin::NegativeKey { stratum, key, relation: owner.relation });
        }
        // DL-ViewHole: a stratum's view holes scan their base member's delta.
        for entry in &component.view_holes {
            let base = program.context.owner(entry.view);
            require(entry.scan.source == round::InputSource::Delta(base), "a view hole scans its base's delta")?;
            require(origins[entry.hole].is_none(), "a view hole has multiple owners")?;
            origins[entry.hole] = Some(Origin::View { view: entry.view, base, scan: ViewScan::Delta { stratum } });
        }
    }
    // DL-ViewHole: a view load scans its base's canonical full layout.
    for entry in &program.context.view_loads {
        let base = program.context.owner(entry.view);
        let layout = program.context.relations[base].providers.canonical_layout();
        require(entry.scan.source == round::InputSource::Layout(layout), "a view load scans its base's canonical layout")?;
        require(origins[entry.hole].is_none(), "a view load has multiple owners")?;
        origins[entry.hole] = Some(Origin::View { view: entry.view, base, scan: ViewScan::Load { layout } });
    }
    let mut holes = Vec::with_capacity(plans.len());
    for (id, ((input, (normal, plan)), origin)) in program.holes.iter().zip(plans).zip(origins).enumerate() {
        let origin = origin.ok_or_else(|| ExportError("unowned Round hole".into()))?;
        let mut record = hole(&input.cq, normal, id, plan, origin)?;
        if let Origin::Rule { variant, source_rule, original_delta, .. } = &record.origin {
            let variant_index = *variant;
            let variant = &program.storage.incremental.variants[variant_index];
            // DL-ViewGuard: the hole's CQ body is the variant body without its
            // guard occurrences, recorded as Storage guard reads; map each hole
            // position to the variant position it keeps.
            let mut guarded: Vec<usize> = program.storage.reads.iter()
                .filter(|r| r.variant == variant_index && round::storage::guard_read(&r.kind).is_some())
                .map(|r| r.position)
                .collect();
            guarded.sort_unstable();
            require(guarded.len() == guards[id], "Round hole guards differ from the variant's Storage guard reads")?;
            let kept: Vec<usize> = (0..variant.query.body.len()).filter(|p| !guarded.contains(p)).collect();
            for occurrence in &mut record.occurrences {
                // Datalog's source contract has flat rule bodies. No source
                // occurrence identity is inferred from a generated alias name.
                require(occurrence.source_path.len() == 1, "nested Datalog occurrence lacks source correspondence")?;
                let position = *kept.get(occurrence.source_path[0])
                    .ok_or_else(|| ExportError("hole occurrence lies outside its variant body".into()))?;
                let original_position = variant.order[position];
                let cq::BodyItem::Positive { atom } = &original.rules[*source_rule].body[original_position] else {
                    return Err(ExportError("variant occurrence has no positive source clause".into()));
                };
                let read = program.storage.reads.iter().find(|r| r.variant == variant_index && r.position == position)
                    .ok_or_else(|| ExportError("positive occurrence lacks checked Storage demand".into()))?;
                occurrence.source_path[0] = original_position;
                occurrence.logical_relation = symbol_name(&atom.relation);
                occurrence.columns = read.columns.clone();
                occurrence.version = if *original_delta == Some(original_position) { Version::Delta } else { Version::Full };
                occurrence.demand = Some(Demand { kind: symbol_name(&read.kind), index: read.index, columns: read.columns.clone() });
            }
        } else if let Origin::NegativeKey { relation, .. } = record.origin {
            for occurrence in &mut record.occurrences {
                occurrence.logical_relation = symbol_name(&original.declarations[relation].name);
                // Key construction reads the canonical complete relation layout;
                // a negated relation is never a view, so it has one.
                occurrence.columns = program.context.layouts[program.context.relations[relation].providers.canonical_layout()].columns.clone();
            }
        } else if let Origin::View { base, scan, .. } = record.origin {
            // DL-ViewHole: the hole's one occurrence is Fork's whole scan of
            // the base, not a Storage read; it has no demand.
            require(record.occurrences.len() == 1, "a view hole has exactly one scan occurrence")?;
            let occurrence = &mut record.occurrences[0];
            occurrence.logical_relation = symbol_name(&original.declarations[base].name);
            match scan {
                ViewScan::Delta { .. } => occurrence.version = Version::Delta,
                // The scan declares the layout's columns in its order.
                ViewScan::Load { layout } => occurrence.columns = program.context.layouts[layout].columns.clone(),
            }
        }
        holes.push(record);
    }
    let mut layouts = Vec::new();
    for (version, entries) in [(Version::Full, &program.context.layouts), (Version::Delta, &program.context.delta_layouts)] {
        for (index, layout) in entries.iter().enumerate() {
            layouts.push(Layout {
                version, index, logical_relation: symbol_name(&original.declarations[layout.relation].name),
                input_relation: symbol_name(&layout.name), columns: layout.columns.clone(), key: layout.key,
                provider_ir: layout.provider.text().to_string(), hasher_ir: layout.hasher.text().to_string(),
                maintenance: symbol_name(&layout.maintenance), protocol_ir: layout.protocol.text().to_string(),
            });
        }
    }
    seal(PlannerInput { schema: SCHEMA.into(), identity, configuration, source: source.into(),
        checked_ir: CheckedIr::Datalog { round: text(program), source_form }, holes, layouts, input_hash: String::new() })
}

impl PlannerInput {
    /// Recheck full IR and every projection, without rerunning any producer.
    pub fn check(&self) -> Result<()> {
        require(self.schema == SCHEMA, "unsupported planner-input version")?;
        let plans = self.holes.iter().map(|hole| {
            let normal = syn::parse_str(&hole.normalized_cq)?;
            let valuation = syn::parse::Parser::parse_str(
                |input: syn::parse::ParseStream| vo::Program::parse(input, &normal), &hole.checked_vo,
            )?;
            Ok((normal, valuation))
        }).collect::<syn::Result<Vec<_>>>()?;
        let expected = match &self.checked_ir {
            CheckedIr::Cq {} => {
                require(plans.len() == 1, "CQ requires exactly one complete checked VO")?;
                export_cq(&self.source, &plans[0].0, &plans[0].1, self.configuration.clone())?
            }
            CheckedIr::Datalog { round, .. } => {
                let round: round::Program = syn::parse_str(round)?;
                export_datalog(&self.source, &round, &plans, self.configuration.clone())?
            }
        };
        require(self == &expected, "planner input identity, candidate, occurrence or checked-record projection differs")
    }
    /// Binding a later result to a compilation requires an out-of-band expected
    /// identity; a self-consistent digest is not an authenticity certificate.
    pub fn check_against(&self, expected: &Identity) -> Result<()> {
        self.check()?;
        require(&self.identity == expected, "planner input belongs to a different source/compiler/configuration/dataset")
    }
    pub fn canonical_json(&self) -> Result<String> {
        self.check()?;
        Ok(serde_json::to_string(self)?)
    }
    /// The Round's recorded source program, which a rule origin's
    /// `source_rule`/`permutation` and Datalog occurrence `source_path`s
    /// index: `source` itself in the recorded form, the Round's specialized
    /// source in the authored form.
    pub fn recorded_source(&self) -> Result<std::rc::Rc<round::incremental::source::Program>> {
        let CheckedIr::Datalog { round, source_form } = &self.checked_ir else {
            return Err(ExportError("a CQ record has no Round source".into()));
        };
        RECORDED.with(|cached| {
            if let Some((hash, program)) = &*cached.borrow() && *hash == self.input_hash {
                return Ok(program.clone());
            }
            let program = std::rc::Rc::new(match source_form {
                SourceForm::Recorded => syn::parse_str(&self.source)?,
                SourceForm::Authored => syn::parse_str::<round::Program>(round)?.storage.incremental.strata.source,
            });
            *cached.borrow_mut() = Some((self.input_hash.clone(), program.clone()));
            Ok(program)
        })
    }
}
pub const STORED_SCHEMA: &str = "mini-linq.planner-input.stored.v1";
/// Delimits a reference `MARK index MARK` into the shared texts of a stored
/// record. Token text never holds it: a literal prints it escaped.
const MARK: char = '\u{1}';
/// A shared text shorter than this is stored in place.
const SHARED: usize = 256;

/// A record as stored. The source, every hole's CQ texts and evidence, and
/// the Round embed the dataset evidence in full (one rule hole is a complete
/// CQ program): `shared` holds each such text once and `record` a reference
/// at every use. Decoding restores the record exactly; its hashes are over the
/// restored record.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored { schema: String, shared: Vec<String>, record: PlannerInput }

/// The string literal that follows the `declared_evidence` keyword of an attachment.
fn literal(attachment: &str) -> Option<&str> {
    let start = attachment.find('"')?;
    let mut escaped = false;
    for (at, byte) in attachment.bytes().enumerate().skip(start + 1) {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return Some(&attachment[start..=at]),
            _ => {}
        }
    }
    None
}

impl PlannerInput {
    /// The record's stored text: [`from_stored`] restores this record.
    pub fn to_stored(&self) -> Result<String> {
        let mut shared: Vec<String> = Vec::new();
        for evidence in self.holes.iter().filter_map(|hole| hole.evidence.as_ref()) {
            for text in [Some(evidence.canonical_json.as_str()), literal(&evidence.attachment_ir)].into_iter().flatten() {
                if text.len() >= SHARED && !shared.iter().any(|held| held == text) { shared.push(text.to_owned()); }
            }
        }
        // The longest first: a text that holds another is replaced whole.
        shared.sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
        let marked = self.source.contains(MARK) || match &self.checked_ir { CheckedIr::Datalog { round, .. } => round.contains(MARK), CheckedIr::Cq {} => false }
            || self.holes.iter().any(|hole| hole.source_cq.contains(MARK) || hole.normalized_cq.contains(MARK)
                || hole.evidence.as_ref().is_some_and(|evidence| evidence.canonical_json.contains(MARK) || evidence.attachment_ir.contains(MARK)));
        if marked { shared.clear(); }
        let refer = |text: &str| -> String {
            let mut text = text.to_owned();
            for (at, held) in shared.iter().enumerate() {
                if text.contains(held.as_str()) { text = text.replace(held.as_str(), &format!("{MARK}{at}{MARK}")); }
            }
            text
        };
        let mut record = PlannerInput {
            schema: self.schema.clone(), identity: self.identity.clone(), configuration: self.configuration.clone(), source: refer(&self.source),
            checked_ir: match &self.checked_ir {
                CheckedIr::Datalog { round, source_form } => CheckedIr::Datalog { round: refer(round), source_form: source_form.clone() },
                CheckedIr::Cq {} => CheckedIr::Cq {},
            },
            holes: Vec::with_capacity(self.holes.len()), layouts: self.layouts.clone(), input_hash: self.input_hash.clone(),
        };
        for hole in &self.holes {
            record.holes.push(Hole {
                id: hole.id, origin: hole.origin.clone(), source_cq: refer(&hole.source_cq), normalized_cq: refer(&hole.normalized_cq),
                checked_vo: hole.checked_vo.clone(), vo_hash: hole.vo_hash.clone(), captures_ir: hole.captures_ir.clone(), ordering_ir: hole.ordering_ir.clone(),
                evidence: hole.evidence.as_ref().map(|evidence| Evidence {
                    canonical_json: refer(&evidence.canonical_json), attachment_ir: refer(&evidence.attachment_ir), bindings: evidence.bindings.clone(),
                }),
                candidate: hole.candidate.clone(), candidate_reference: hole.candidate_reference.clone(), occurrences: hole.occurrences.clone(),
            });
        }
        Ok(serde_json::to_string(&Stored { schema: STORED_SCHEMA.into(), shared, record })?)
    }
}

/// A record from its stored text, or from its plain JSON.
pub fn from_stored(text: &str) -> Result<PlannerInput> {
    let Ok(Stored { schema, shared, mut record }) = serde_json::from_str::<Stored>(text) else { return Ok(serde_json::from_str(text)?); };
    require(schema == STORED_SCHEMA, "unsupported stored planner-input version")?;
    let restore = |text: &mut String| -> Result<()> {
        if !text.contains(MARK) { return Ok(()); }
        let mut restored = String::new();
        for (at, part) in text.split(MARK).enumerate() {
            if at % 2 == 0 { restored.push_str(part); continue; }
            let held = part.parse::<usize>().ok().and_then(|index| shared.get(index))
                .ok_or_else(|| ExportError("stored planner input refers to no shared text".into()))?;
            restored.push_str(held);
        }
        require(text.matches(MARK).count() % 2 == 0, "stored planner input has an unclosed reference")?;
        *text = restored;
        Ok(())
    };
    restore(&mut record.source)?;
    if let CheckedIr::Datalog { round, .. } = &mut record.checked_ir { restore(round)?; }
    for hole in &mut record.holes {
        restore(&mut hole.source_cq)?;
        restore(&mut hole.normalized_cq)?;
        if let Some(evidence) = &mut hole.evidence {
            restore(&mut evidence.canonical_json)?;
            restore(&mut evidence.attachment_ir)?;
        }
    }
    Ok(record)
}

pub fn parse_json(input: &str) -> Result<PlannerInput> {
    let record: PlannerInput = serde_json::from_str(input)?;
    record.check()?;
    Ok(record)
}

/// A front-end convenience, explicitly separate from record-only export.
pub fn compile_cq(source: &str, options: &cq_planning::PlanOptions, configuration: Configuration) -> Result<PlannerInput> {
    require(configuration.target == Target::Cpu, "compile_cq constructs only the CPU route; export a consumed backend-neutral VO for another target")?;
    let parsed: cq::Program = syn::parse_str(source)?;
    let (normal, plan) = cq_planning::prefix_valuation(&parsed, options)?;
    export_cq(source, &normal, &plan, configuration)
}
/// Compile the production `datalog!` route with the default pipeline.
/// Custom pass queues should supply their actual Round and VOs to
/// `export_datalog` instead.
pub fn compile_datalog(source: &str, configuration: Configuration) -> Result<PlannerInput> {
    compile_datalog_with(source, configuration, cq_datalog_configuration::DatalogConfiguration::default())
}
/// The production route with `incremental(driver(..))`, so the costed
/// incumbent is the order the target runs.
pub fn compile_datalog_with_driver(source: &str, configuration: Configuration, driver: cq_datalog_incremental::DriverPolicy) -> Result<PlannerInput> {
    let mut datalog = cq_datalog_configuration::DatalogConfiguration::default();
    datalog.incremental = Some(cq_stage::Invocation {
        path: syn::parse_quote!(::cq_datalog::passes::incremental),
        arguments: cq_datalog_configuration::passes::incremental_packet(driver, &[]),
    });
    compile_datalog_with(source, configuration, datalog)
}
/// The Round `datalog!` compiles from the authored `source` under `datalog`,
/// by the same resolved pass list and pass bodies (`compile_round`); a
/// configuration naming any non-default pass is rejected.
pub fn compile_datalog_with(source: &str, configuration: Configuration, datalog: cq_datalog_configuration::DatalogConfiguration) -> Result<PlannerInput> {
    require(configuration.target == Target::Cpu, "compile_datalog constructs only the CPU route; supply consumed target Round/VO records")?;
    let pipeline = datalog.resolve_entry(false)?;
    let round = cq_datalog_configuration::compile_round(&pipeline, syn::parse_str(source)?)?;
    let mut plans = Vec::with_capacity(round.holes.len());
    for hole in &round.holes {
        let pipeline = hole.invocation_pipeline()?;
        let plan = hole.plan.ok_or_else(|| ExportError("Round hole has no planning invocation".into()))?;
        let options: cq_planning::PlanOptions = syn::parse2(pipeline.passes[plan].arguments.clone())?;
        plans.push(cq_planning::prefix_valuation(&hole.cq, &options)?);
    }
    export_datalog(source, &round, &plans, configuration)
}
