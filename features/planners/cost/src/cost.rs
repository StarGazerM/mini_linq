//! Offline static advice from recorded candidate facts and declared safe bounds.
//! Runtime guards and compiler-default selection are deliberately outside this stage.
use std::collections::{BTreeMap, BTreeSet};
use serde::{Deserialize, Serialize};
use cq_evidence::Rational;
use crate::export::{ClauseKind, Version};

pub mod bounds;
pub mod enumerate;
pub mod estimate;
pub mod inferred;
pub(crate) mod rank;
pub mod skew;
pub mod variables;

/// How a target executes a partial read that introduces a variable: a
/// declared realization policy, never inferred from a target name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartialReads {
    /// Every matching row is visited: a retained value repeats once per row.
    /// Sound for every realization.
    #[default]
    Rows,
    /// Each distinct retained value is enumerated once.
    Distinct,
}
/// The declared space of candidate valuations. Spaces nest in `phased`, so a
/// larger bound adds candidates and never loses one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Space {
    /// Realization of variable-introducing partial reads.
    pub partial_reads: PartialReads,
    /// The most occurrences one valuation reads in phases, a lookup or
    /// binds before the expansion. Zero is the atom orders.
    pub phased: usize,
}
impl Default for Space {
    fn default() -> Self { Self { partial_reads: PartialReads::Rows, phased: 1 } }
}
impl Space {
    fn is_default(&self) -> bool { *self == Self::default() }
}
impl std::str::FromStr for PartialReads {
    type Err = crate::export::ExportError;
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "rows" => Ok(Self::Rows),
            "distinct" => Ok(Self::Distinct),
            _ => Err(error("partial reads are realized as `rows` or `distinct`")),
        }
    }
}

/// A source relation read, with explicit original column correspondence.
/// `columns` are the columns this read retains.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Read {
    pub source_occurrence: usize,
    pub normalized_clause: usize,
    pub logical_relation: String,
    pub input_relation: String,
    pub version: Version,
    pub columns: Vec<ReadColumn>,
    /// A sub-atom read: the occurrence has variable columns this read drops.
    /// A partial read that introduces nothing is a lookup, otherwise a bind.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadColumn {
    pub source_column: usize,
    pub input_column: String,
    /// None is a normalized closed/literal column, already fixed at entry.
    pub variable: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostStep {
    pub clause: usize,
    pub kind: ClauseKind,
    pub read: Option<Read>,
    pub required: Vec<String>,
    pub provides: Vec<String>,
    pub bound_before: Vec<String>,
    pub introduces: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexVersion { Full, Delta }
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexDemand {
    pub logical_relation: String,
    pub version: IndexVersion,
    /// Original source-column ordinals, in canonical sorted key order.
    pub key: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    /// Reorderable positive-prefix occurrences in original source IDs, in
    /// the order of their first read.
    pub order: Vec<usize>,
    /// The valuation: every step, with each read's retained columns.
    pub steps: Vec<CostStep>,
    pub demands: BTreeSet<IndexDemand>,
    pub current: bool,
    /// An explicit reason this candidate lacks a finite model, never a guessed cost.
    pub unbounded: Vec<String>,
}
impl Candidate {
    /// Whether every occurrence is read once and fully: an atom order.
    pub fn is_atom_order(&self) -> bool {
        self.steps.iter().filter_map(|step| step.read.as_ref()).all(|read| !read.partial)
    }
}

/// An affine upper certificate in this variant's current delta cardinality,
/// plus a whole-run part that bounds the sum over all rounds and is charged
/// once.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeltaCost {
    pub coefficient: Rational,
    pub constant: Rational,
    #[serde(default = "zero", skip_serializing_if = "is_zero")]
    pub once: Rational,
}
fn zero() -> Rational { Rational { numerator: "0".into(), denominator: "1".into() } }
fn is_zero(value: &Rational) -> bool { value.numerator == "0" }
/// Whole-run upper certificate: constant plus sourced F/N variables.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinearCost {
    pub constant: Rational,
    pub terms: BTreeMap<String, Rational>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepBound {
    pub clause: usize,
    pub output: Option<DeltaCost>,
    pub work: Option<DeltaCost>,
    pub inequality: String,
    pub citations: BTreeSet<String>,
    pub unknown: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedStepBound {
    pub vo_step: usize,
    pub bound: StepBound,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateCost {
    pub per_round: Option<DeltaCost>,
    pub whole_run: Option<LinearCost>,
    pub steps: Vec<StepBound>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preprocessing: Vec<RecordedStepBound>,
    pub citations: BTreeSet<String>,
    pub unknown: Vec<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison { Equal, LeftDominates, RightDominates, Crossing, Unknown }

pub mod advice;

pub const REPORT_SCHEMA: &str = "mini-linq.static-advice.v1";
/// RK-Margin: a declared policy, not a fact. A valuation replaces the
/// compiler's schedule where its estimate is at least this many times
/// less. Measured on DDisasm (two inputs, authored and shuffled bodies):
/// adopting every lesser estimate was slower than 1.5x in all three cases,
/// and 1.5x within noise of 2x.
pub const MARGIN: f64 = 1.5;
/// RK-Robust: a declared policy, not a fact. Where no estimate clears the
/// margin, a valuation replaces the compiler's schedule if one root of it
/// can expand to this many times fewer frames. Measured on DDisasm, on the
/// changes of estimated gain under 1.5x whose rule time moved (38, two
/// inputs): the four at 54x or more ran faster (53 to 0.7 ms at 383x), the
/// one at 9.9x ran 23x slower, and below that the sign does not follow.
pub const ROBUST: f64 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision { Changed, Retained, Unknown }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmissionOwner { Admit, InPlan }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AdmissionHint { Admit {}, At { level: usize } }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedAdmission {
    pub held_fixed: bool,
    pub owner: AdmissionOwner,
    pub hint: AdmissionHint,
    pub source_variant: usize,
    /// Other owners may be cheaper; this static-order comparison does not
    /// re-cost or select one. No numeric advantage is asserted without facts.
    pub alternative_owner: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateRecord {
    pub plan: Candidate,
    pub cost: CandidateCost,
    /// Estimated whole-run work in frames, which ranks valuations; the
    /// certificate in `cost` bounds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<u64>,
    /// RK-Unit: the frames one frame of the first read expands to at most,
    /// from the largest group of each read's bound columns. Recorded; it
    /// decides nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<u64>,
}

/// How a hole's space was searched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Search {
    /// Dynamic programming over every state.
    #[default]
    Exact,
    /// Past the state budget: the move of least work from each state.
    Greedy,
}
impl Search {
    fn is_exact(&self) -> bool { *self == Self::Exact }
}

/// What a hole's decision rests on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    /// Certificates over the declared domain of the evidence.
    #[default]
    Certified,
    /// A read of a derived relation whose facts are estimates: the decision
    /// predicts, it does not prove.
    Predicted,
    /// The estimate substituted a structural upper bound for a missing row count.
    Bounded,
    /// PS-Decide: the degree facts of one run chose the hole's variable
    /// order. They observe that run and bound nothing.
    Measured,
    /// VP-Structural: no fact decided the hole; its clause order is
    /// SRDatalog's default.
    Structural,
    /// RK-PerRow: the changing relation's extent or round count is unknown;
    /// the valuations that read it first are ranked by estimated work per
    /// changing row, without index maintenance.
    PerRow,
}
impl Basis {
    fn is_certified(&self) -> bool { *self == Self::Certified }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoleAdvice {
    pub hole: usize,
    pub origin: crate::export::Origin,
    pub planning_rank: usize,
    /// The least estimate of the hole alone, which orders planning.
    pub standalone_estimate: Option<u64>,
    pub shared_before: BTreeSet<IndexDemand>,
    /// The incumbent and, unless it is the incumbent, the search's winner:
    /// the valuations the decision weighed.
    pub candidates: Vec<CandidateRecord>,
    pub selected: usize,
    pub decision: Decision,
    pub reason: String,
    pub citations: BTreeSet<String>,
    pub admission: Option<FixedAdmission>,
    #[serde(default, skip_serializing_if = "Basis::is_certified")]
    pub basis: Basis,
    /// Unavailable ranking inputs, by normalized clause.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub missing_reads: BTreeMap<usize, String>,
    #[serde(default, skip_serializing_if = "Search::is_exact")]
    pub search: Search,
}

/// The profile an analysis synthesized derived-relation facts from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileUse {
    pub hash: String,
    /// The example datasets of the profile.
    pub examples: Vec<String>,
    /// Every synthesized fact by citation id: `estimate:` facts are
    /// predictions, `structural:` facts are certified bounds.
    pub facts: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdviceReport {
    pub schema: String,
    pub input_hash: String,
    pub identity: crate::export::Identity,
    pub evidence_hash: String,
    pub dataset_hash: String,
    pub target: String,
    pub target_constants: cq_evidence::TargetEvidence,
    /// The declared candidate space and partial-read realization.
    #[serde(default, skip_serializing_if = "Space::is_default")]
    pub space: Space,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileUse>,
    pub holes: Vec<HoleAdvice>,
    /// Deduplicated relation/version and missing measures across the run.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub missing_relations: BTreeSet<String>,
    /// Structural row ceilings available to ranking, not measured extents.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inferred_rows: BTreeMap<String, String>,
    pub index_union: BTreeMap<usize, BTreeSet<IndexDemand>>,
    pub whole_run: Option<LinearCost>,
    /// Complete authored directive replacement, including retained old advice.
    pub advice: String,
    /// Source-level production checking is not a target execution/benchmark.
    pub validation: String,
}

fn error(message: impl Into<String>) -> crate::export::ExportError {
    crate::export::ExportError(message.into())
}
fn rational(value: &Rational) -> crate::export::Result<num_rational::BigRational> {
    let numerator = value.numerator.parse::<num_bigint::BigInt>().map_err(|_| error("invalid rational numerator"))?;
    let denominator = value.denominator.parse::<num_bigint::BigInt>().map_err(|_| error("invalid rational denominator"))?;
    if denominator <= num_bigint::BigInt::from(0) || numerator < num_bigint::BigInt::from(0) {
        return Err(error("cost rational must be nonnegative with positive denominator"));
    }
    Ok(num_rational::BigRational::new(numerator, denominator))
}
fn encoded(value: num_rational::BigRational) -> Rational {
    Rational { numerator: value.numer().to_string(), denominator: value.denom().to_string() }
}
fn stratum(hole: &crate::export::Hole) -> usize {
    use crate::export::{Origin, ViewScan};
    match hole.origin {
        Origin::Rule { stratum, .. } | Origin::NegativeKey { stratum, .. }
            | Origin::View { scan: ViewScan::Delta { stratum }, .. } => stratum,
        // A view load runs once the inputs are loaded, before every stratum:
        // what it demands is owed from the first stratum on.
        Origin::View { scan: ViewScan::Load { .. }, .. } | Origin::Cq {} => 0,
    }
}
/// Rank each hole's valuations by their estimated work, found by a search
/// over the declared [`Space`], and certify the ones the decision weighs.
/// The single greedy stratum order and every reused demand are recorded;
/// neither a printer nor runtime re-optimizes.
pub fn analyze(
    input: &crate::export::PlannerInput,
    evidence: &cq_evidence::DatasetEvidence,
    target: &str,
) -> crate::export::Result<AdviceReport> {
    analyze_with(input, evidence, target, Space::default())
}

/// [`analyze`] over a declared space of valuations.
pub fn analyze_with(
    input: &crate::export::PlannerInput,
    evidence: &cq_evidence::DatasetEvidence,
    target: &str,
    space: Space,
) -> crate::export::Result<AdviceReport> {
    analyze_inner(input, evidence, target, space, None)
}

/// [`analyze_with`], reading derived relations the evidence does not bind
/// through facts synthesized from a profile. Decisions that rest on an
/// estimate are marked [`Basis::Predicted`].
pub fn analyze_predicted(
    input: &crate::export::PlannerInput,
    evidence: &cq_evidence::DatasetEvidence,
    target: &str,
    space: Space,
    profile: &estimate::Profile,
) -> crate::export::Result<AdviceReport> {
    analyze_inner(input, evidence, target, space, Some(profile))
}

/// Every valuation of one hole beside its estimate, and the valuation the
/// search finds with its estimate, the hole planned alone: the listing the
/// search must agree with, and the space an oracle judges.
pub struct Listing {
    pub valuations: Vec<Valued>,
    pub searched: Option<(Candidate, f64)>,
}
/// A valuation with its whole-run estimate and the estimate of each step.
pub struct Valued {
    pub plan: Candidate,
    pub estimate: Option<f64>,
    pub steps: Vec<Option<f64>>,
}
/// The [`Listing`] of every hole, in hole order.
pub fn listed(
    input: &crate::export::PlannerInput,
    evidence: &cq_evidence::DatasetEvidence,
    target: &str,
    space: Space,
    profile: Option<&estimate::Profile>,
) -> crate::export::Result<Vec<Listing>> {
    input.check()?;
    bounds::validate_context(input, evidence, target)?;
    let synthesized = profile.map(|profile| estimate::synthesize(input, evidence, profile)).transpose()?;
    let mut model = match &synthesized {
        Some(extended) => bounds::BoundModel::synthesized(input, &extended.evidence, target, extended.relations.clone())?,
        None => bounds::BoundModel::new(input, evidence, target)?,
    }.with_partial_reads(space.partial_reads);
    let none = BTreeSet::new();
    let prepared = input.holes.iter().map(|hole| enumerate::prepare(input, hole, space)).collect::<crate::export::Result<Vec<_>>>()?;
    if matches!(input.checked_ir, crate::export::CheckedIr::Datalog { .. }) {
        model.fill_rows(&prepared, &advice::recorded(input)?)?;
    }
    input.holes.iter().zip(&prepared).map(|(hole, prepared)| {
        let Ok(mut estimator) = rank::Estimator::new(&model, hole, prepared.reads(), &none, &none)? else {
            return Ok(Listing { valuations: prepared.all().into_iter().map(|plan| Valued { plan, estimate: None, steps: Vec::new() }).collect(), searched: None });
        };
        let mut valuations = Vec::new();
        for plan in prepared.all() {
            let estimable = plan.unbounded.is_empty();
            let estimate = if estimable { estimator.total(&plan.steps)? } else { None };
            let steps = if estimable { estimator.steps(&plan.steps)? } else { Vec::new() };
            valuations.push(Valued { plan, estimate, steps });
        }
        let searched = prepared.best(&mut estimator, false);
        estimator.take_failure()?;
        Ok(Listing { valuations, searched: searched.map(|found| (found.candidate, found.work)) })
    }).collect()
}

fn analyze_inner(
    input: &crate::export::PlannerInput,
    evidence: &cq_evidence::DatasetEvidence,
    target: &str,
    space: Space,
    profile: Option<&estimate::Profile>,
) -> crate::export::Result<AdviceReport> {
    input.check()?;
    let synthesized = match profile {
        Some(profile) => {
            bounds::validate_context(input, evidence, target)?;
            Some(estimate::synthesize(input, evidence, profile)?)
        }
        None => None,
    };
    let mut model = match &synthesized {
        Some(extended) => bounds::BoundModel::synthesized(input, &extended.evidence, target, extended.relations.clone())?,
        None => bounds::BoundModel::new(input, evidence, target)?,
    }.with_partial_reads(space.partial_reads);
    // The declared relations with a predicted fact.
    let estimated: BTreeSet<&str> = synthesized.iter().flat_map(|extended| extended.facts.keys())
        .filter_map(|id| id.strip_prefix(estimate::ESTIMATE)).filter_map(|rest| rest.split(':').next()).collect();
    let prepared = input.holes.iter().map(|hole| enumerate::prepare(input, hole, space)).collect::<crate::export::Result<Vec<_>>>()?;
    // PS-Decide: the variable order VP-Index decides for every hole whose
    // degree facts the evidence holds, with the VP-Cost of its recorded order.
    // RK-History: where the evidence holds none, the degree facts the
    // profile's examples measured, carried to this dataset.
    let measured = synthesized.as_ref().map_or(evidence, |extended| &extended.evidence);
    let carried = evidence.degrees.is_empty() && !measured.degrees.is_empty();
    let planned: Vec<Option<Measured>> = if measured.degrees.is_empty() { vec![None; input.holes.len()] } else {
        let planner = variables::Planner::new(input, measured)?;
        planner.decide(target)?.into_iter().enumerate().map(|(hole, decided)| Ok(match decided {
            Some(decided) => Some(Measured { recorded: planner.recorded(hole)?, decided, carried }),
            None => None,
        })).collect::<crate::export::Result<_>>()?
    };
    let profile = match (profile, synthesized.as_ref()) {
        (Some(profile), Some(extended)) => Some(ProfileUse {
            hash: crate::export::sha256(serde_json::to_string(profile).map_err(|e| error(e.to_string()))?),
            examples: profile.examples.iter().map(|example| example.dataset_hash.clone()).collect(),
            facts: extended.facts.clone(),
        }),
        _ => None,
    };
    let evidence_hash = crate::export::sha256(evidence.canonical_json().map_err(|e| error(e.to_string()))?);
    // What production showed each hole's advice cannot be: each pass
    // compiles all advice once, and the next searches around what it found,
    // until every advised index is provisioned. That compilation also
    // validates the printed advice.
    let mut excluded = vec![Excluded::default(); input.holes.len()];
    let recorded = match &input.checked_ir {
        crate::export::CheckedIr::Datalog { .. } => Some(advice::recorded(input)?),
        _ => None,
    };
    if let Some(program) = &recorded { model.fill_rows(&prepared, program)?; }
    let (mut report, compiled) = loop {
        let (holes, shared) = plan_holes(input, evidence, &model, &prepared, &planned, &estimated, &excluded)?;
        let mut report = AdviceReport {
            schema: REPORT_SCHEMA.into(), input_hash: input.input_hash.clone(), identity: input.identity.clone(),
            evidence_hash: evidence_hash.clone(), dataset_hash: evidence.dataset.hash.clone(), target: target.into(),
            target_constants: evidence.targets[target].clone(), space, profile: profile.clone(),
            inferred_rows: model.inferred_rows.iter().map(|(name, bound)| (name.clone(), bound.rows.value.to_string())).collect(),
            missing_relations: holes.iter().flat_map(|hole| hole.missing_reads.values().cloned()).collect(),
            whole_run: sum_selected(&holes)?, holes, index_union: shared, advice: String::new(), validation: String::new(),
        };
        advice::record_admission_constraints(input, recorded.as_ref(), &mut report)?;
        let Some(program) = &recorded else { break (report, None) };
        let changed: Vec<usize> = (0..report.holes.len()).filter(|&at| report.holes[at].decision == Decision::Changed).collect();
        let compiled = match advice::compile_report(input, program, &report) {
            Ok(Ok(compiled)) => compiled,
            outcome => {
                // Attribute the rejection to the holes production rejects alone.
                let alone = advice::each_alone(input, &changed, |program, &at|
                    advice::provisioned(program, &input.holes[at], &report.holes[at].candidates[report.holes[at].selected].plan))?;
                let mut attributed = false;
                for (&at, alone) in changed.iter().zip(alone) {
                    if let Err(reason) = alone {
                        excluded[at].rejected = Some(reason);
                        attributed = true;
                    }
                }
                if !attributed {
                    return Err(match outcome { Err(failure) => failure, Ok(Err(rejection)) => error(rejection), Ok(Ok(_)) => unreachable!() });
                }
                continue;
            }
        };
        let actual = advice::provisions(&compiled.1);
        let mut gap = false;
        for &at in &changed {
            let plan = &report.holes[at].candidates[report.holes[at].selected].plan;
            let missing: Vec<IndexDemand> = plan.demands.iter().filter(|demand| !actual.contains(*demand)).cloned().collect();
            let Some(first) = missing.first() else { continue };
            gap = true;
            // Step advice keeps the written atom permutation, from which
            // Storage derives layouts: a gap there rules out partial reads.
            if plan.is_atom_order() { excluded[at].indexes.extend(missing); } else { excluded[at].partial = Some(first.clone()); }
        }
        if !gap { break (report, Some(compiled)); }
    };
    let (text, validation) = advice::render(input, &report, compiled.as_ref())?;
    report.advice = text;
    report.validation = validation;
    Ok(report)
}

/// What production showed a hole's advice cannot be: indexes Storage does
/// not provision for an atom order; an index it does not provision under
/// step advice, which rules out valuations with partial reads; a rejection.
#[derive(Clone, Default)]
struct Excluded { indexes: BTreeSet<IndexDemand>, partial: Option<IndexDemand>, rejected: Option<String> }

/// The indexes the planned holes demand, per stratum.
type IndexUnion = BTreeMap<usize, BTreeSet<IndexDemand>>;

/// A hole's decided variable order and the VP-Cost of its recorded order.
#[derive(Clone)]
struct Measured {
    decided: variables::Decided, recorded: Option<f64>,
    /// The degree facts are the profile's, carried from other datasets.
    carried: bool,
}

/// Plan every hole in the greedy stratum order, each with the indexes the
/// holes before it already demand; returns the advice and the index union.
fn plan_holes(
    input: &crate::export::PlannerInput,
    evidence: &cq_evidence::DatasetEvidence,
    model: &bounds::BoundModel<'_>,
    prepared: &[enumerate::Prepared],
    planned: &[Option<Measured>],
    estimated: &BTreeSet<&str>,
    excluded: &[Excluded],
) -> crate::export::Result<(Vec<HoleAdvice>, IndexUnion)> {
    // Expensive holes establish demands first. Unestimated holes do not
    // receive a guessed rank; their original hole order is retained last.
    let none = BTreeSet::new();
    let mut rank = Vec::with_capacity(input.holes.len());
    for (index, hole) in input.holes.iter().enumerate() {
        let standalone = match rank::Estimator::new(model, hole, prepared[index].reads(), &none, &excluded[index].indexes)? {
            Ok(mut estimator) => {
                let found = prepared[index].best(&mut estimator, excluded[index].partial.is_some());
                estimator.take_failure()?;
                found.map(|found| found.work)
            }
            Err(_) => None,
        };
        rank.push((index, stratum(hole), standalone));
    }
    rank.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| match (a.2, b.2) {
        (Some(a), Some(b)) => b.total_cmp(&a),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }).then(a.0.cmp(&b.0)));
    let mut shared: BTreeMap<usize, BTreeSet<IndexDemand>> = BTreeMap::new();
    // Recorded full indexes survive component boundaries. Charge each demand
    // once for the program, while retaining per-stratum union ownership below.
    let mut known = BTreeSet::new();
    for hole in &input.holes {
        if let Some(ordering) = &hole.ordering_ir {
            let facts: cq_lang_vo::ordering::OrderingFacts = syn::parse_str(ordering)?;
            for demand in facts.shared_demand.into_iter().flatten() {
                let mut key = demand.columns;
                key.sort_unstable();
                let demand = IndexDemand {
                    logical_relation: cq_syntax::symbol_name(&demand.relation),
                    version: IndexVersion::Full, key,
                };
                known.insert(demand.clone());
                shared.entry(stratum(hole)).or_default().insert(demand);
            }
        }
    }
    let mut reports = vec![None; input.holes.len()];
    for (planning_rank, (index, component, standalone)) in rank.into_iter().enumerate() {
        let hole = &input.holes[index];
        let mut advice = plan_hole(model, hole, &prepared[index], planned[index].as_ref(), estimated, &known, &excluded[index])?;
        for fact in &evidence.relative {
            advice.citations.insert(fact.id.clone());
            advice.citations.insert(fact.factor.id.clone());
        }
        let demands = &advice.candidates[advice.selected].plan.demands;
        advice.planning_rank = planning_rank;
        advice.standalone_estimate = standalone.map(|work| work.ceil() as u64);
        advice.shared_before = known.clone();
        known.extend(demands.iter().cloned());
        shared.entry(component).or_default().extend(demands.iter().cloned());
        reports[index] = Some(advice);
    }
    let holes = reports.into_iter().map(|r| r.ok_or_else(|| error("missing planned hole"))).collect::<crate::export::Result<Vec<_>>>()?;
    Ok((holes, shared))
}

/// Decide one hole. With the hole's degree facts, its planned variable
/// order (PS-Decide); else by estimate, the incumbent against the search's
/// winner, the only two that are certified.
fn plan_hole(
    model: &bounds::BoundModel<'_>,
    hole: &crate::export::Hole,
    prepared: &enumerate::Prepared,
    planned: Option<&Measured>,
    estimated: &BTreeSet<&str>,
    known: &BTreeSet<IndexDemand>,
    excluded: &Excluded,
) -> crate::export::Result<HoleAdvice> {
    let incumbent = &prepared.incumbent;
    let predicted = incumbent.steps.iter().filter_map(|step| step.read.as_ref())
        .any(|read| estimated.contains(read.logical_relation.as_str()));
    let mut kept: Vec<(Candidate, Option<f64>)> = vec![(incumbent.clone(), None)];
    let mut units: Vec<Option<f64>> = Vec::new();
    let mut selected = 0;
    let mut decision = Decision::Unknown;
    let mut search = Search::Exact;
    let mut reason;
    let (mut estimator, missing_reads) = match rank::Estimator::new(model, hole, prepared.reads(), known, &excluded.indexes)? {
        Ok(estimator) => { let unknown = estimator.unknown().clone(); (Some(estimator), unknown) }
        Err(missing) => (None, missing),
    };
    let bounded = estimator.as_ref().is_some_and(rank::Estimator::bounded);
    let per_row = estimator.as_ref().is_some_and(rank::Estimator::relative);
    if let Some(Measured { decided, recorded, carried }) = planned {
        let order = &decided.order;
        // The estimates are recorded beside the valuations; they decide nothing.
        if let Some(estimator) = &mut estimator { kept[0].1 = estimator.total(&incumbent.steps)?; }
        let facts = if *carried { "degree facts carried from the profile's examples" } else { "measured degree facts" };
        reason = format!("variable order [{}] planned from {facts}, VP-Cost {:.4}{}", order.order.join(", "), order.estimate,
            recorded.map_or(String::new(), |recorded| format!(" against {recorded:.4} for the recorded order")));
        if let Some(work) = decided.work {
            reason = format!("{reason}; {work:.0} bindings and {:.0} for new indexes, the least of {} orders", decided.added, decided.weighed);
        }
        if order.before > 0 {
            reason = format!("{reason}; reads the changing occurrence after {} others, once a round", order.before);
        }
        if !excluded.indexes.is_empty() || excluded.partial.is_some() {
            decision = Decision::Retained;
            reason = format!("{reason}; retain the recorded order");
        } else if enumerate::same(&order.candidate, incumbent) {
            decision = Decision::Retained;
            reason = format!("{reason}; the recorded order reads the same");
        } else {
            let work = match &mut estimator { Some(estimator) => estimator.total(&order.candidate.steps)?, None => None };
            kept.push((order.candidate.clone(), work));
            (selected, decision) = (1, Decision::Changed);
        }
        if let Some(estimator) = &mut estimator { estimator.take_failure()?; }
    } else if !incumbent.unbounded.is_empty() {
        reason = format!("the incumbent has no finite model ({}); retain recorded structural order", incumbent.unbounded.join("; "));
    } else if let Some(mut estimator) = estimator {
        kept[0].1 = estimator.total(&incumbent.steps)?;
        let winner = prepared.best(&mut estimator, excluded.partial.is_some());
        estimator.take_failure()?;
        // The winner, kept beside the incumbent unless it is the incumbent.
        let winner = winner.map(|found| {
            if !found.exact { search = Search::Greedy; }
            if enumerate::same(&found.candidate, incumbent) { return 0; }
            kept.push((found.candidate, Some(found.work)));
            kept.len() - 1
        });
        // RK-Margin: the search's winner replaces the compiler's schedule
        // only where its estimate is at least [`MARGIN`] times less: the
        // facts behind an estimate are off by factors (a carried row count
        // 3.5x at the median on DDisasm), so a smaller gain is not one. The
        // winner is kept beside the incumbent either way. An incumbent
        // without an estimate yields to a winner with one.
        reason = match (kept[0].1, winner.and_then(|at| kept[at].1.map(|work| (at, work)))) {
            (current, Some((best, least))) if best != 0 && current.is_none_or(|current| least * MARGIN <= current) => {
                (selected, decision) = (best, Decision::Changed);
                if per_row { "least estimated work per changing row; its extent or round count is unknown".into() }
                else { "least estimated whole-run work".into() }
            }
            (Some(current), Some((best, least))) if best != 0 && enumerate::compare(least, current).is_lt() => {
                decision = Decision::Retained;
                format!("an estimated gain of {:.2}x is below the declared margin of {MARGIN}x; the compiler's schedule stands", current / least.max(f64::MIN_POSITIVE))
            }
            (Some(_), Some(_)) => { decision = Decision::Retained; "the incumbent has the least estimate".into() }
            _ => "no estimate for the incumbent or for every valuation; retain recorded structural order".into(),
        };
        // RK-Robust: where no estimate clears the margin the estimates do
        // not tell the valuations apart; what one root can expand to still
        // does. The valuation of least worst case replaces the schedule
        // where its root owns [`ROBUST`] times fewer frames at most and its
        // estimate is within the margin of the schedule's.
        if let (Decision::Retained, Some(current), Some(owned)) = (decision, kept[0].1, estimator.unit(&incumbent.steps)) {
            // Atom orders alone: the worst case of a phased read is not what RK-Unit prices.
            let found = prepared.rooted(&mut rank::Worst(&estimator))
                .filter(|found| !enumerate::same(&found.candidate, incumbent));
            if let Some((found, least)) = found.and_then(|found| estimator.unit(&found.candidate.steps).map(|least| (found, least))) {
                let estimate = estimator.total(&found.candidate.steps)?;
                if least * ROBUST <= owned && estimate.is_some_and(|estimate| estimate <= current * MARGIN) {
                    reason = format!("one root expands to {:.0}x fewer frames at most, on an estimate within the margin", owned / least.max(1.0));
                    let at = kept.iter().position(|(plan, _)| enumerate::same(plan, &found.candidate))
                        .unwrap_or_else(|| { kept.push((found.candidate, estimate)); kept.len() - 1 });
                    (selected, decision) = (at, Decision::Changed);
                }
            }
        }
        units = kept.iter().map(|(plan, _)| estimator.unit(&plan.steps)).collect();
    } else {
        reason = if missing_reads.is_empty() { "no changing occurrence in the steady hole".into() } else { String::new() };
    }
    if !missing_reads.is_empty() {
        if !reason.is_empty() { reason.push_str("; "); }
        reason.push_str("missing estimate inputs: ");
        reason.push_str(&missing_reads.iter().map(|(at, missing)| format!("clause {at} {missing}")).collect::<Vec<_>>().join("; "));
    }
    // VP-Structural: no fact decides the hole, so the planner advises
    // nothing and the compiler's own schedule stands. A clause order
    // chosen without an estimate replaced it before: on a shuffled DDisasm
    // body that turned one rule version from 23 ms into 9.5 s.
    let mut structural = false;
    if let (Decision::Unknown, crate::export::Origin::Rule { .. }) = (decision, &hole.origin) {
        if !excluded.indexes.is_empty() || excluded.partial.is_some() {
            reason = format!("{reason}; retain the recorded order");
        } else {
            structural = true;
            decision = Decision::Retained;
            reason = format!("{reason}; no estimate: the compiler's schedule stands");
        }
    }
    if let (Some(rejection), Decision::Changed) = (&excluded.rejected, decision) {
        (selected, decision) = (0, Decision::Retained);
        reason = format!("{reason}; production rejects the change: {rejection}");
    }
    if let Some(gap) = &excluded.partial {
        reason = format!("{reason}; valuations with partial reads are not advised: under step advice production provisions no index on {} {:?} {:?}",
            gap.logical_relation, gap.version, gap.key);
    }
    if let Some(gap) = excluded.indexes.first() {
        reason = format!("{reason}; {} index(es) production does not provision are excluded, e.g. {} {:?} {:?}",
            excluded.indexes.len(), gap.logical_relation, gap.version, gap.key);
    }
    let candidates = kept.into_iter().enumerate().map(|(at, (plan, estimate))| Ok(CandidateRecord {
        cost: model.cost(hole, &plan, known)?, plan, estimate: estimate.map(|work| work.ceil() as u64),
        unit: units.get(at).copied().flatten().map(|frames| frames.ceil() as u64),
    })).collect::<crate::export::Result<Vec<_>>>()?;
    let mut citations = candidates[selected].cost.citations.clone();
    if bounded && planned.is_none() && !structural {
        for read in prepared.reads() {
            if let Some(bound) = model.inferred_rows.get(&read.logical_relation) {
                citations.extend(bound.rows.citations.iter().cloned());
            }
        }
    }
    Ok(HoleAdvice {
        hole: hole.id, origin: hole.origin.clone(), planning_rank: 0, standalone_estimate: None, shared_before: BTreeSet::new(),
        citations, candidates, selected, decision, reason,
        admission: None, search, missing_reads,
        basis: if planned.is_some_and(|planned| planned.carried) { Basis::Predicted } else if planned.is_some() { Basis::Measured } else if structural { Basis::Structural } else if per_row { Basis::PerRow }
            else if predicted { Basis::Predicted } else if bounded { Basis::Bounded } else { Basis::Certified },
    })
}

fn sum_selected(holes: &[HoleAdvice]) -> crate::export::Result<Option<LinearCost>> {
    let mut constant = num_rational::BigRational::from_integer(0.into());
    let mut terms: BTreeMap<String, num_rational::BigRational> = BTreeMap::new();
    for hole in holes {
        let Some(cost) = &hole.candidates[hole.selected].cost.whole_run else { return Ok(None) };
        constant += rational(&cost.constant)?;
        for (variable, coefficient) in &cost.terms {
            *terms.entry(variable.clone()).or_insert_with(|| num_rational::BigRational::from_integer(0.into())) += rational(coefficient)?;
        }
    }
    Ok(Some(LinearCost { constant: encoded(constant), terms: terms.into_iter().map(|(k, v)| (k, encoded(v))).collect() }))
}
