//! THEORY-PARTITION through the planner: degree sequences in the evidence,
//! partition costs on the target, and the cuts a steady variant is decided
//! with. The statistics are exact counts over the reference run.
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};

use cq_cost::cost;
use cq_cost::export::{self, Configuration, Origin, PlannerInput, Target};
use cq_evidence::{self as ev, Claim, DatasetEvidence, Fact, Provenance, Rational, RelationSemantics, ScalarDomain, Source, TargetEvidence, Unit};
use cq_load::{stats::{ColumnSpec, DistinctMode, RelationSpec}, stats_manifest::{DatasetRequest, RelationInput, REQUEST_SCHEMA}, stats_source::SourceOptions};

mod support;
use support::{Database, Program, Rows, atom, rule, Var};

fn config() -> Configuration {
    Configuration { compiler_hash: export::sha256("partition fixture"), target: Target::Cpu, invocation: "partition fixture".into() }
}

fn rational(id: &str, value: u64, dataset: &str) -> Fact<Rational> {
    Fact {
        id: id.into(), source: Source::Declared, claim: Claim::Equal,
        value: Some(Rational { numerator: value.to_string(), denominator: "1".into() }), lower: None, upper: None,
        dataset_hash: dataset.into(), unit: Unit::DeclaredRowWork,
        provenance: Provenance { producer: "test machine".into(), method: "declared constants".into(), locator: "partition.rs".into(), run: None, artifact_hash: None },
    }
}

/// Exact evidence of the inputs, and a target that divides work over 284
/// workers, a phase costing 1,000 rows and a frontier row one.
fn profiled(program: &Program, inputs: &Database) -> DatasetEvidence {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!("cq-partition-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir(&root).unwrap();
    for (name, _) in &program.inputs {
        let text: String = inputs[name].iter().map(|row| row.iter().map(i64::to_string).collect::<Vec<_>>().join(",") + "\n").collect();
        std::fs::write(root.join(format!("{name}.csv")), text).unwrap();
    }
    let request = DatasetRequest {
        schema: REQUEST_SCHEMA.into(), name: "partition".into(), date: "2026-12-06".into(), formulation: "cost-test".into(),
        hash_mode: ev::HASH_MODE.into(), distinct: DistinctMode::Exact, metadata: Vec::new(),
        relations: program.inputs.iter().map(|(name, arity)| RelationInput {
            relation: RelationSpec { name: (*name).into(), semantics: RelationSemantics::Set,
                columns: (0..*arity).map(|c| ColumnSpec { name: format!("c{c}"), domain: ScalarDomain::SignedInteger }).collect(), key_sets: Vec::new() },
            path: format!("{name}.csv"), options: SourceOptions::default(), missing_as_empty: false,
        }).collect(),
    };
    let mut evidence = request.collect(&root).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    let dataset = evidence.dataset.hash.clone();
    evidence.targets.insert("cpu".into(), TargetEvidence {
        unit: Unit::DeclaredRowWork, configuration_hash: export::sha256(serde_json::to_vec(&config()).unwrap()),
        build_per_row_h: rational("cpu.h", 1, &dataset), merge_per_row_m: rational("cpu.m", 1, &dataset), index_per_group_g: None, scan_per_row_s: None,
        partition: Some(ev::PartitionCosts {
            workers: rational("cpu.workers", 284, &dataset), phase: rational("cpu.phase", 1_000, &dataset),
            frontier_row: rational("cpu.frontier", 1, &dataset), capacity: rational("cpu.capacity", 1 << 30, &dataset),
        }),
    });
    evidence.check().unwrap();
    evidence
}

fn planned(program: &Program, evidence: &DatasetEvidence) -> PlannerInput {
    let bindings: String = program.inputs.iter().map(|(name, arity)| format!("{name} = \"{name}\" full [{}];",
        (0..*arity).map(|c| format!("c{c}=\"c{c}\"")).collect::<Vec<_>>().join(","))).collect();
    let json = evidence.canonical_json().unwrap();
    let attachment = format!("declared_evidence {} {{ {bindings} }}\n", quote::quote!(#json));
    export::compile_datalog(&program.source_with(&attachment), config()).unwrap()
}

/// The degree facts and degree sequences the planner asks for, exact over
/// the final relations of the reference run; a derived row carries the
/// round it was new in.
fn with_statistics(input: &PlannerInput, mut evidence: DatasetEvidence, history: &support::History) -> DatasetEvidence {
    let database = &history.database;
    let planner = cost::variables::Planner::new(input, &evidence).unwrap();
    let mut collector = cq_load::stats::DegreeCollector::new(planner.requests().unwrap());
    for (name, rows) in database {
        let Some(relation) = collector.relation(name) else { continue };
        let round: HashMap<&Vec<i64>, u32> = history.component.get(name).map_or(HashMap::new(), |component| history.rounds[*component].iter().enumerate()
            .flat_map(|(round, state)| state.delta[name].iter().map(move |row| (row, round as u32))).collect());
        for row in rows { collector.push(relation, round.get(row).copied().unwrap_or(0), row); }
    }
    let provenance = Provenance { producer: "test reference run".into(), method: "exact statistics of the reference run".into(), locator: "partition.rs".into(), run: None, artifact_hash: None };
    evidence.degrees = cq_load::stats::bind_degrees(collector.finish(4).unwrap(), &evidence.dataset.hash, Source::Exact, Claim::Equal, provenance.clone());
    evidence.sequences = planner.sequences().unwrap().into_iter().map(|request| {
        let rows = database.iter().find(|(name, _)| **name == request.rows.relation).map(|(_, rows)| rows).expect("a declared relation");
        let mut keys: HashMap<Vec<i64>, u64> = HashMap::new();
        for row in rows.iter().filter(|row| request.rows.fixed.iter().all(|(column, value)| row[*column] == *value)) {
            *keys.entry(request.columns.iter().map(|column| row[*column]).collect()).or_default() += 1;
        }
        ev::SequenceEvidence {
            value: Fact {
                id: request.id(), source: Source::Exact, claim: Claim::Equal, value: Some(ev::DegreeSequence::of(keys.into_values().collect())),
                lower: None, upper: None, dataset_hash: evidence.dataset.hash.clone(), unit: Unit::Sequence, provenance: provenance.clone(),
            },
            request,
        }
    }).collect();
    evidence.check().unwrap();
    evidence
}

/// R(a, c) :- R(a, b), E(b, m), F(m, c), seeded by Base: rooted at the
/// delta of R, E then F expand below it.
fn program() -> Program {
    Program { inputs: vec![("Base", 2), ("E", 2), ("F", 2)], derived: vec![("R", 2)], rules: vec![
        rule(atom("R", &[Var("a"), Var("b")]), &[atom("Base", &[Var("a"), Var("b")])]),
        rule(atom("R", &[Var("a"), Var("c")]), &[atom("R", &[Var("a"), Var("b")]), atom("E", &[Var("b"), Var("m")]), atom("F", &[Var("m"), Var("c")])]),
    ] }
}

fn steady(inputs: &Database) -> cost::variables::Decided {
    let program = program();
    let history = program.semi_naive(inputs);
    let evidence = profiled(&program, inputs);
    let input = planned(&program, &evidence);
    let evidence = with_statistics(&input, evidence, &history);
    let decided = cost::variables::Planner::new(&input, &evidence).unwrap().decide("cpu").unwrap();
    let mut steady = input.holes.iter().zip(decided).filter(|(hole, _)| matches!(&hole.origin, Origin::Rule { seed: false, .. }))
        .map(|(_, decided)| decided.expect("the steady variant plans"));
    let only = steady.next().expect("one steady variant");
    assert!(steady.next().is_none());
    only
}

/// 300 roots over 50 keys `b`; `fanout(b)` gives each key its `m`s and each
/// `m` its `c`s. `E` and `F` also hold 20,000 rows each that no root reaches,
/// so the delta is far smaller than the relations below it and is read first.
fn inputs(fanout: impl Fn(i64) -> (Vec<i64>, i64)) -> Database {
    let (mut e, mut f) = (Rows::new(), Rows::new());
    for b in 0..50 {
        let (ms, cs) = fanout(b);
        for m in ms {
            e.insert(vec![b, m]);
            for c in 0..cs { f.insert(vec![m, 10_000 + m * 1_000 + c]); }
        }
    }
    e.extend((1_000..21_000).map(|b| vec![b, 900_000 + b]));
    f.extend((1_000..21_000).map(|m| vec![m, 900_000 + m]));
    BTreeMap::from([("Base", (0..300).map(|a| vec![a, a % 50]).collect::<Rows>()), ("E", e), ("F", f)])
}

#[test]
fn a_hub_below_the_delta_is_cut() {
    // Key 0 reaches 50 `m`s of 200 `c`s each: 10,000 rows under each of its
    // six roots, against 2 under every other root. Delta first, then a
    // phase per level divides it.
    let decided = steady(&inputs(|b| if b == 0 { ((100..150).collect(), 200) } else { (vec![200 + b], 1) }));
    assert_eq!(decided.order.before, 0, "{:?}", decided.order.order);
    let cuts = decided.cuts.expect("a target that divides work and known sequences decide cuts");
    assert!(!cuts.at.is_empty(), "{cuts:?}");
}

#[test]
fn uniform_levels_are_not_cut() {
    let decided = steady(&inputs(|b| (vec![200 + b, 300 + b], 2)));
    assert_eq!(decided.order.before, 0, "{:?}", decided.order.order);
    let cuts = decided.cuts.expect("a target that divides work and known sequences decide cuts");
    assert!(cuts.at.is_empty(), "{cuts:?}");
}
