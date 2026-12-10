//! Estimated facts of derived relations: this dataset's structural bound
//! scaled by what completed runs of the same program showed on example
//! datasets (PLANNING-REDESIGN, static costing). An estimate is a prediction,
//! never a certificate, and every fact it produces is cited as `estimate:`.
use std::collections::{BTreeMap, BTreeSet};

use cq_evidence::{self as ev, DatasetEvidence};
use cq_lang_datalog_round as round;
use cq_syntax::symbol_name;
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, ToPrimitive, Zero};
use serde::{Deserialize, Serialize};

use super::{bounds, inferred::{Inferred, InputFacts}};
use crate::export::{self, CheckedIr, ExportError, PlannerInput};

pub const OBSERVED_SCHEMA: &str = "cq.observed-relations.v1";
pub const PROFILE_SCHEMA: &str = "cq.inferred-profile.v1";
/// Citation prefix of a predicted fact.
pub const ESTIMATE: &str = "estimate:";
/// Citation prefix of a fact certified from the rules and input facts alone.
pub const STRUCTURAL: &str = "structural:";

fn error(message: impl Into<String>) -> ExportError { ExportError(message.into()) }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedColumn {
    #[serde(default)] pub distinct: Option<u64>,
    #[serde(default)] pub max_degree: Option<u64>,
}
/// What a completed run produced for one derived relation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedRelation {
    pub rows: u64,
    /// Executed steady rounds of the relation's component.
    #[serde(default)] pub rounds: Option<u64>,
    /// By declared column name.
    #[serde(default)] pub columns: BTreeMap<String, ObservedColumn>,
}
/// The stated outcome of one completed run. The tool cannot replay it; it
/// rejects a value above the certified bound of the same dataset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observed {
    pub schema: String,
    pub program_hash: String,
    pub dataset_hash: String,
    /// By declared relation name.
    pub relations: BTreeMap<String, ObservedRelation>,
}

/// An observed value and, where one exists, the structural bound of the
/// same dataset, in decimal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub observed: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfiledColumn {
    #[serde(default)] pub distinct: Option<Pair>,
    #[serde(default)] pub max_degree: Option<Pair>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfiledRelation {
    pub rows: Pair,
    #[serde(default)] pub rounds: Option<u64>,
    #[serde(default)] pub columns: BTreeMap<String, ProfiledColumn>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    pub dataset_hash: String,
    /// The rows of the dataset's loaded relations, which an observation
    /// without a bound is carried to another dataset by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_rows: Option<u64>,
    /// The rows of each loaded relation, by declared name: a distinct count
    /// of one is carried by its own rows.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub loaded: BTreeMap<String, u64>,
    pub relations: BTreeMap<String, ProfiledRelation>,
    /// PS-After: the degree facts a completed run of the dataset measured.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub degrees: Vec<ProfiledDegree>,
}
/// A degree fact of an example dataset: the request and the value its
/// completed run measured.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfiledDegree {
    pub request: ev::DegreeRequest,
    pub numerator: String,
    pub denominator: String,
}
/// Per example dataset, observed values beside their structural bounds, for
/// one program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub schema: String,
    pub program_hash: String,
    pub examples: Vec<Example>,
}
impl Profile {
    pub fn new(program_hash: impl Into<String>) -> Self {
        Self { schema: PROFILE_SCHEMA.into(), program_hash: program_hash.into(), examples: Vec::new() }
    }
    /// Add an example, replacing an earlier one of the same dataset.
    pub fn add(&mut self, example: Example) {
        self.examples.retain(|held| held.dataset_hash != example.dataset_hash);
        self.examples.push(example);
        self.examples.sort_by(|left, right| left.dataset_hash.cmp(&right.dataset_hash));
    }
}

/// The structural bounds of one derived relation: rows, and per column the
/// distinct values and the largest group, each when one exists.
struct Structural { rows: BigInt, columns: Vec<(Option<BigInt>, Option<BigInt>)> }

struct Analysis {
    inferred: Inferred, facts: InputFacts, bound: BTreeSet<String>,
    /// DL-Specialize: by view, its base and the base position of each of its columns.
    views: BTreeMap<usize, (usize, Vec<usize>)>,
}
impl Analysis {
    fn new(input: &PlannerInput, evidence: &DatasetEvidence) -> export::Result<Self> {
        let CheckedIr::Datalog { round: recorded, .. } = &input.checked_ir else { return Err(error("derived-relation estimates need a recorded Datalog Round")); };
        let program: round::Program = syn::parse_str(recorded)?;
        let source = &program.storage.incremental.strata.source;
        let bound = source.declared_evidence.iter().flat_map(|attachment| &attachment.bindings)
            .map(|binding| symbol_name(&binding.relation)).collect();
        let inferred = Inferred::new(source)?;
        let views = source.views.iter().filter_map(|view| {
            Some((inferred.index(&symbol_name(&view.name))?, (inferred.index(&symbol_name(&view.base))?, view.columns())))
        }).collect();
        Ok(Self { inferred, facts: InputFacts::bound(source, evidence)?, bound, views })
    }
    /// The rows of the dataset's loaded relations.
    fn loaded(&self) -> u64 { self.facts.rows.values().map(|(rows, _)| *rows).sum() }
    fn structural(&mut self, relation: usize) -> Option<Structural> {
        let arity = self.inferred.column_names(relation).len();
        let rows = self.inferred.support(&self.facts, relation, &(0..arity).collect()).ok()?.value;
        let columns = (0..arity).map(|column| {
            let key = BTreeSet::from([column]);
            let capped = |value: BigInt| value.min(rows.clone());
            (self.inferred.support(&self.facts, relation, &key).ok().map(|bound| capped(bound.value)),
                self.inferred.degree(&self.facts, relation, &key).ok().map(|bound| capped(bound.value)))
        }).collect();
        Some(Structural { rows, columns })
    }
}

/// One example for a profile: the observation of a completed run beside the
/// structural bounds of the same dataset.
pub fn example(input: &PlannerInput, evidence: &DatasetEvidence, observed: &Observed) -> export::Result<Example> {
    input.check()?;
    bounds::validate_dataset(input, evidence)?;
    if observed.schema != OBSERVED_SCHEMA { return Err(error("unsupported observation schema")); }
    if observed.program_hash != input.identity.program_hash { return Err(error("observation is of another program")); }
    if observed.dataset_hash != evidence.dataset.hash { return Err(error("observation is of another dataset")); }
    let mut analysis = Analysis::new(input, evidence)?;
    let mut relations = BTreeMap::new();
    for (name, seen) in &observed.relations {
        let relation = analysis.inferred.index(name).filter(|&relation| analysis.inferred.derived(relation))
            .ok_or_else(|| error(format!("observed relation {name} is not a derived relation of the program")))?;
        // A count without a structural bound is recorded alone.
        let structural = analysis.structural(relation);
        let pair = |observed: u64, bound: Option<&BigInt>, what: &str| -> export::Result<Pair> {
            if let Some(bound) = bound.filter(|bound| BigInt::from(observed) > **bound) {
                return Err(error(format!("observed {name} {what} {observed} exceeds its certified bound {bound}: another dataset or program")));
            }
            Ok(Pair { observed, bound: bound.map(BigInt::to_string) })
        };
        let mut columns = BTreeMap::new();
        for (column, seen) in &seen.columns {
            let at = analysis.inferred.column_names(relation).iter().position(|held| held == column)
                .ok_or_else(|| error(format!("observed column {name}.{column} is not declared")))?;
            let (distinct, degree) = structural.as_ref().map_or((None, None), |held| (held.columns[at].0.as_ref(), held.columns[at].1.as_ref()));
            columns.insert(column.clone(), ProfiledColumn {
                distinct: seen.distinct.map(|seen| pair(seen, distinct, &format!("{column} distinct"))).transpose()?,
                max_degree: seen.max_degree.map(|seen| pair(seen, degree, &format!("{column} max degree"))).transpose()?,
            });
        }
        relations.insert(name.clone(), ProfiledRelation { rows: pair(seen.rows, structural.as_ref().map(|held| &held.rows), "rows")?, rounds: seen.rounds, columns });
    }
    let loaded = analysis.facts.rows.iter().map(|(relation, (rows, _))| (analysis.inferred.name(*relation).to_string(), *rows)).collect();
    Ok(Example { dataset_hash: observed.dataset_hash.clone(), input_rows: Some(analysis.loaded()), loaded, relations, degrees: Vec::new() })
}

/// PS-After in a profile: the example with the degree facts `calibrated`
/// holds, the evidence of the same dataset after a completed run measured
/// them (`calibration::measure`).
pub fn with_degrees(mut example: Example, calibrated: &DatasetEvidence) -> export::Result<Example> {
    if calibrated.dataset.hash != example.dataset_hash { return Err(error("the degree facts are of another dataset")); }
    example.degrees = calibrated.degrees.iter().filter_map(|degree| {
        let value = degree.value.value.as_ref()?;
        Some(ProfiledDegree { request: degree.request.clone(), numerator: value.numerator.clone(), denominator: value.denominator.clone() })
    }).collect();
    Ok(example)
}

/// RK-History for degree facts: the facts of the profile's examples carried
/// to this dataset, for every request each example with degree facts holds
/// and the evidence does not.
/// - A distinct count is a count of the relation's rows: of a loaded
///   relation it is scaled by the relation's rows here over its rows in the
///   example, of a derived one by the loaded rows of the two datasets. Where
///   the evidence holds it exactly (one column, or every column, of a loaded
///   relation without a fixed column) that value is taken.
/// - A joined degree, a visible share and a round count are properties of
///   how relations meet, not of their size: carried as they are.
/// - Over the examples: the central value in log space; the mean where one
///   is zero, so that one empty example does not predict an empty relation.
fn carried_degrees(profile: &Profile, analysis: &Analysis, evidence: &DatasetEvidence) -> Vec<ev::DegreeEvidence> {
    let examples: Vec<&Example> = profile.examples.iter().filter(|example| !example.degrees.is_empty()).collect();
    if examples.is_empty() { return Vec::new(); }
    let held: BTreeSet<&ev::DegreeRequest> = evidence.degrees.iter().map(|degree| &degree.request).collect();
    let here: BTreeMap<&str, (usize, u64)> = analysis.facts.rows.iter()
        .map(|(relation, (rows, _))| (analysis.inferred.name(*relation), (*relation, *rows))).collect();
    let loaded = analysis.loaded() as f64;
    let mut values: BTreeMap<&ev::DegreeRequest, Vec<f64>> = BTreeMap::new();
    for example in &examples {
        for degree in &example.degrees {
            if held.contains(&degree.request) { continue; }
            let (Ok(numerator), Ok(denominator)) = (degree.numerator.parse::<f64>(), degree.denominator.parse::<f64>()) else { continue; };
            if denominator == 0.0 { continue; }
            let scale = match &degree.request {
                ev::DegreeRequest::Distinct { rows, .. } => match (here.get(rows.relation.as_str()), example.loaded.get(&rows.relation)) {
                    (Some((_, here)), Some(there)) if *there > 0 => *here as f64 / *there as f64,
                    _ => match example.input_rows { Some(there) if there > 0 => loaded / there as f64, _ => continue },
                },
                _ => 1.0,
            };
            values.entry(&degree.request).or_default().push(numerator / denominator * scale);
        }
    }
    let exact = |request: &ev::DegreeRequest| -> Option<u64> {
        let ev::DegreeRequest::Distinct { rows, columns } = request else { return None; };
        if !rows.fixed.is_empty() { return None; }
        let (relation, held) = here.get(rows.relation.as_str())?;
        match columns.as_slice() {
            [column] => analysis.facts.distinct.get(&(*relation, *column)).map(|(distinct, _)| *distinct),
            all if all.len() == analysis.inferred.column_names(*relation).len() => Some(*held),
            _ => None,
        }
    };
    values.into_iter().filter(|(_, seen)| seen.len() == examples.len()).map(|(request, seen)| {
        let whole = matches!(request, ev::DegreeRequest::Distinct { .. } | ev::DegreeRequest::Rounds { .. });
        let value = if seen.iter().all(|value| *value > 0.0) { central(seen.clone()).expect("an example holds it") }
            else { seen.iter().sum::<f64>() / seen.len() as f64 };
        let (numerator, denominator, method) = match exact(request) {
            Some(value) => (value.to_string(), "1", "exact input fact of this dataset"),
            None if whole => ((if value > 0.0 { value.round().max(1.0) } else { 0.0 } as u128).to_string(), "1",
                "prediction: the degree fact of the profile's examples carried to this dataset; not a measurement of it"),
            None => (((value * 1e9).round() as u128).to_string(), "1000000000",
                "prediction: the degree fact of the profile's examples carried to this dataset; not a measurement of it"),
        };
        let id = request.id();
        ev::DegreeEvidence { request: request.clone(), value: ev::Fact {
            id: id.clone(), source: ev::Source::Declared, claim: ev::Claim::Equal,
            value: Some(ev::Rational { numerator, denominator: denominator.into() }), lower: None, upper: None,
            dataset_hash: evidence.dataset.hash.clone(), unit: request.unit(),
            provenance: ev::Provenance { producer: "cq-cost".into(), method: method.into(), locator: id, run: None, artifact_hash: None },
        } }
    }).collect()
}

fn median(mut values: Vec<BigRational>) -> Option<BigRational> {
    values.sort();
    let middle = values.len() / 2;
    match values.len() {
        0 => None,
        odd if odd % 2 == 1 => Some(values[middle].clone()),
        _ => Some((&values[middle - 1] + &values[middle]) / BigRational::from_integer(2.into())),
    }
}
/// The bound times the median observed/bound ratio: rounded up, at least one
/// when the bound is, never above the bound.
fn scaled(bound: &BigInt, pairs: Vec<&Pair>) -> export::Result<Option<u64>> {
    let mut ratios = Vec::new();
    for pair in pairs {
        let Some(seen) = &pair.bound else { continue; };
        let seen: BigInt = seen.parse().map_err(|_| error("profile bound is not a decimal integer"))?;
        if seen < BigInt::from(pair.observed) { return Err(error("profile records an observation above its bound")); }
        if !seen.is_zero() { ratios.push(BigRational::new(pair.observed.into(), seen)); }
    }
    let Some(ratio) = median(ratios) else { return Ok(None); };
    let estimate = (BigRational::from_integer(bound.clone()) * ratio).ceil().to_integer();
    Ok(estimate.max(BigInt::one().min(bound.clone())).min(bound.clone()).to_u64())
}
/// The median of nonnegative values in log space: of an even count, the
/// geometric mean of the middle two. A count carried between datasets is
/// off by a factor, not by a difference.
fn central(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    match values.len() {
        0 => None,
        odd if odd % 2 == 1 => Some(values[middle]),
        _ => Some((values[middle - 1] * values[middle]).sqrt()),
    }
}
/// An observed row count carried to this dataset: the central value over
/// examples of the count times the ratio of this dataset's loaded rows to
/// the example's.
fn carried(pairs: &[(&Pair, Option<u64>)], loaded: u64) -> Option<u64> {
    let scaled = pairs.iter().filter_map(|(pair, rows)| {
        let rows = rows.filter(|rows| *rows > 0)?;
        Some(pair.observed as f64 * loaded as f64 / rows as f64)
    }).collect();
    Some(central(scaled)?.ceil() as u64)
}
/// An observed column count (distinct values, largest group) carried to a
/// relation of `rows` rows: `rows` times the central value over examples of
/// the count's share of the example relation's rows. What ranks a read is
/// rows per key; the share keeps it whatever the rows are predicted to be.
fn shared(pairs: &[(&Pair, u64)], rows: u64) -> Option<u64> {
    let shares = pairs.iter().filter(|(_, held)| *held > 0).map(|(pair, held)| pair.observed as f64 / *held as f64).collect();
    Some(((central(shares)? * rows as f64).ceil() as u64).clamp(rows.min(1), rows))
}

/// A synthesized count and whether it is a prediction.
#[derive(Clone, Copy)]
struct Held { value: u64, predicted: bool }
/// `(estimate, bound)` of a count no greater than `limit`: a view holds a
/// subset of its base's rows, so no row count, distinct count or group of
/// it exceeds the base's (DL-Specialize). A predicted limit makes the count
/// a prediction.
fn within((estimate, bound): (Option<u64>, Option<u64>), limit: Option<Held>) -> (Option<u64>, Option<u64>) {
    let Some(limit) = limit else { return (estimate, bound); };
    if estimate.or(bound).is_some_and(|own| own <= limit.value) { return (estimate, bound); }
    if limit.predicted { (Some(limit.value), bound) } else { (estimate.map(|own| own.min(limit.value)), Some(limit.value)) }
}

/// Evidence extended with a synthesized relation for every derived relation
/// the evidence does not bind.
pub struct Synthesized {
    pub evidence: DatasetEvidence,
    /// Declared relation name to its synthesized evidence relation.
    pub relations: BTreeMap<String, String>,
    /// Every synthesized fact, by citation id.
    pub facts: BTreeMap<String, u64>,
    /// The degree facts carried from the profile's examples.
    pub degrees: usize,
}

/// Synthesize facts of unbound derived relations: the estimate where the
/// profile has a ratio to the structural bound, else the profile's
/// observation carried by loaded rows, else the structural bound, else nothing.
/// RK-History: an observation is of relations, not of one writing of the
/// program. A profile of another program is read where each relation it
/// holds is a derived relation here with the columns it names.
pub fn synthesize(input: &PlannerInput, evidence: &DatasetEvidence, profile: &Profile) -> export::Result<Synthesized> {
    if profile.schema != PROFILE_SCHEMA { return Err(error("unsupported profile schema")); }
    let mut analysis = Analysis::new(input, evidence)?;
    if profile.program_hash != input.identity.program_hash {
        for (name, held) in profile.examples.iter().flat_map(|example| &example.relations) {
            let relation = analysis.inferred.index(name).filter(|&relation| analysis.inferred.derived(relation))
                .ok_or_else(|| error(format!("profile is of another program: {name} is not a derived relation of this one")))?;
            if let Some(column) = held.columns.keys().find(|column| !analysis.inferred.column_names(relation).contains(column)) {
                return Err(error(format!("profile is of another program: {name} has no column {column} here")));
            }
        }
    }
    let derived: Vec<usize> = (0..analysis.inferred.relations())
        .filter(|&relation| analysis.inferred.derived(relation) && !analysis.bound.contains(analysis.inferred.name(relation))).collect();
    let structural: BTreeMap<usize, Structural> = derived.iter().filter_map(|&relation| Some((relation, analysis.structural(relation)?))).collect();
    let mut facts = BTreeMap::new();
    let dataset = evidence.dataset.hash.clone();
    let mut count = |name: &str, what: &str, unit: ev::Unit, estimate: Option<u64>, bound: Option<u64>| -> Option<ev::CountFact> {
        let (prefix, value, source, claim, method) = match (estimate, bound) {
            (Some(value), _) => (ESTIMATE, value, ev::Source::Declared, ev::Claim::Equal,
                "prediction from the profile's examples: this dataset's structural bound times the median observed/bound ratio, else the observation carried by loaded rows; not a certificate"),
            (None, Some(value)) => (STRUCTURAL, value, ev::Source::Bound, ev::Claim::Upper,
                "certified from the rules and exact input facts: factored size-bound adornments"),
            (None, None) => return None,
        };
        let id = format!("{prefix}{name}:{what}");
        facts.insert(id.clone(), value);
        Some(ev::Fact { id: id.clone(), source, claim, value: Some(value), lower: None, upper: None, dataset_hash: dataset.clone(), unit,
            provenance: ev::Provenance { producer: "cq-cost".into(), method: method.into(), locator: id, run: None, artifact_hash: None } })
    };
    let loaded = analysis.loaded();
    let observed = |name: &str| -> Vec<(&ProfiledRelation, Option<u64>)> {
        profile.examples.iter().filter_map(|example| Some((example.relations.get(name)?, example.input_rows))).collect()
    };
    // Rounds are shared by a component: the largest carried-over median, else
    // one more than the rows its members can hold.
    let mut rounds = BTreeMap::<usize, (String, Option<u64>, Option<u64>)>::new();
    for &relation in derived.iter().filter(|&&relation| analysis.inferred.recursive(relation)) {
        let component = analysis.inferred.component(relation);
        let first = *component.first().expect("a component holds its relation");
        if rounds.contains_key(&first) { continue; }
        let carried = component.iter().filter_map(|&member| {
            let seen: Vec<BigRational> = observed(analysis.inferred.name(member)).into_iter().filter_map(|(held, _)| held.rounds)
                .map(|rounds| BigRational::from_integer(rounds.into())).collect();
            median(seen).and_then(|rounds| rounds.ceil().to_integer().to_u64())
        }).max();
        let capacity = component.iter().map(|member| structural.get(member).map(|bound| bound.rows.clone()))
            .sum::<Option<BigInt>>().and_then(|rows| (rows + BigInt::one()).to_u64());
        rounds.insert(first, (analysis.inferred.name(first).to_string(), carried, capacity));
    }
    let mut extended = evidence.clone();
    let mut relations = BTreeMap::new();
    // Every derived relation, a view after its base.
    let order: Vec<usize> = derived.iter().copied().filter(|relation| !analysis.views.contains_key(relation))
        .chain(derived.iter().copied().filter(|relation| analysis.views.contains_key(relation))).collect();
    let held_of = |fact: &ev::CountFact| Held { value: fact.value.expect("synthesized value"), predicted: matches!(fact.source, ev::Source::Declared) };
    let mut synthesized: BTreeMap<usize, (Held, Vec<(Option<Held>, Option<Held>)>)> = BTreeMap::new();
    for relation in order {
        let bound = structural.get(&relation);
        let name = analysis.inferred.name(relation).to_string();
        // The base's counts: synthesized here, or the facts of a loaded base.
        let base = analysis.views.get(&relation).and_then(|(base, positions)| {
            let certified = |fact: Option<&(u64, String)>| fact.map(|(value, _)| Held { value: *value, predicted: false });
            let counts = synthesized.get(base).cloned().or_else(|| {
                let rows = certified(analysis.facts.rows.get(base))?;
                let arity = analysis.inferred.column_names(*base).len();
                Some((rows, (0..arity).map(|column| (certified(analysis.facts.distinct.get(&(*base, column))), certified(analysis.facts.degree.get(&(*base, column))))).collect()))
            })?;
            Some((counts, positions))
        });
        let seen = observed(&name);
        let pairs: Vec<(&Pair, Option<u64>)> = seen.iter().map(|(held, rows)| (&held.rows, *rows)).collect();
        // RK-History: the carried observation first; the ratio to the
        // structural bound where no example records its loaded rows. A
        // bound's ratio does not carry: on DDisasm it predicts the rows of
        // a third input 38x off at the median, the carried count 3.5x.
        let own = match bound {
            Some(bound) => (scaled(&bound.rows, pairs.iter().map(|(pair, _)| *pair).collect())?, bound.rows.to_u64()),
            None => (None, None),
        };
        let own = (carried(&pairs, loaded).or(own.0).map(|value| own.1.map_or(value, |bound| value.min(bound))), own.1);
        let (rows, ceiling) = within(own, base.as_ref().map(|((rows, _), _)| *rows));
        let Some(rows_fact) = count(&name, "rows", ev::Unit::Rows, rows, ceiling) else { continue; };
        let held = rows_fact.value.expect("synthesized value");
        let mut columns = BTreeMap::new();
        let mut kept = Vec::new();
        for at in 0..analysis.inferred.column_names(relation).len() {
            let (distinct, degree) = bound.map_or((None, None), |bound| (bound.columns[at].0.as_ref(), bound.columns[at].1.as_ref()));
            let declared = &analysis.inferred.column_names(relation)[at];
            let profiled = |pick: fn(&ProfiledColumn) -> Option<&Pair>| -> Vec<(&Pair, u64)> {
                seen.iter().filter_map(|(held, _)| Some((pick(held.columns.get(declared)?)?, held.rows.observed))).collect()
            };
            let limits = base.as_ref().and_then(|((_, columns), positions)| columns.get(*positions.get(at)?).copied()).unwrap_or((None, None));
            // No column holds more distinct values or a larger group than the relation has rows.
            let fact = |what: &str, unit, structural: Option<&BigInt>, pairs: Vec<(&Pair, u64)>, limit: Option<Held>, count: &mut dyn FnMut(&str, &str, ev::Unit, Option<u64>, Option<u64>) -> Option<ev::CountFact>| -> export::Result<Option<ev::CountFact>> {
                let own = match structural {
                    Some(structural) => (scaled(structural, pairs.iter().map(|(pair, _)| *pair).collect())?, structural.to_u64()),
                    None => (None, None),
                };
                let ceiling = own.1.map_or(held, |bound| bound.min(held));
                let own = (shared(&pairs, held).or(own.0).map(|value| value.min(ceiling)), own.1.map(|value| value.min(held)));
                let (estimate, bound) = within(own, limit.map(|limit| Held { value: limit.value.min(held), ..limit }));
                Ok(count(&name, &format!("c{at}:{what}"), unit, estimate, bound))
            };
            let distinct = fact("distinct", ev::Unit::Distinct, distinct, profiled(|column| column.distinct.as_ref()), limits.0, &mut count)?;
            let max_degree = fact("max_degree", ev::Unit::Degree, degree, profiled(|column| column.max_degree.as_ref()), limits.1, &mut count)?;
            kept.push((distinct.as_ref().map(held_of), max_degree.as_ref().map(held_of)));
            columns.insert(format!("c{at}"), ev::ColumnEvidence {
                domain: ev::ScalarDomain::Unordered { limitation: "synthesized derived column: no scalar order is known".into() },
                distinct, min: None, max: None, max_degree, heavy: None, ranges: None,
            });
        }
        synthesized.insert(relation, (held_of(&rows_fact), kept));
        let recursive = if analysis.inferred.recursive(relation) {
            let first = *analysis.inferred.component(relation).first().expect("a component holds its relation");
            let (stratum, carried, capacity) = &rounds[&first];
            let Some(rounds) = count(stratum, "rounds", ev::Unit::Rounds, *carried, *capacity) else { continue; };
            Some(ev::RecursiveEvidence {
                stratum: format!("inferred:{stratum}"), final_rows: rows_fact.clone(), rounds,
                round_convention: ev::ROUND_CONVENTION.into(),
                run: ev::RunIdentity { program_hash: input.identity.program_hash.clone(), configuration_hash: input.identity.configuration_hash.clone(),
                    admission: ev::Admission::InsertOnlySet, run_id: "cq-cost synthesized; no run".into(), completed: false },
                seed_rows: None, unconsumed_final_delta_rows: None,
            })
        } else { None };
        let held = format!("inferred:{name}");
        if extended.relations.contains_key(&held) { return Err(error(format!("evidence already names a relation {held}"))); }
        if recursive.is_some() {
            let id = format!("{STRUCTURAL}{name}:delta_subset");
            extended.premises.push(ev::Premise::DeltaSubset { id: id.clone(), relations: vec![held.clone()], source: ev::Source::Declared, dataset_hash: dataset.clone(),
                provenance: ev::Provenance { producer: "cq-cost".into(), method: "set fixpoint: every delta is a subset of the final relation, and deltas are disjoint".into(), locator: id, run: None, artifact_hash: None } });
        }
        extended.relations.insert(held.clone(), ev::RelationEvidence {
            semantics: ev::RelationSemantics::Set,
            scope: if recursive.is_some() { ev::RelationScope::RecursiveFinal } else { ev::RelationScope::Frozen },
            columns, rows: recursive.is_none().then_some(rows_fact), key_sets: Vec::new(), keys: Vec::new(), recursive,
        });
        relations.insert(name, held);
    }
    let carried = carried_degrees(profile, &analysis, evidence);
    let degrees = carried.len();
    extended.degrees.extend(carried);
    Ok(Synthesized { evidence: extended, relations, facts, degrees })
}
