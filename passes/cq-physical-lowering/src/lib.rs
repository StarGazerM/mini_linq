//! IX → Physical: choose operators and retention using plan reads only.
//! Unfiltered host renames are reusable pipe reads. Literal occurrences build
//! filtered retained rows or keyed storage from a base scan.
//! Opaque, total Rust bind/guard expressions retain their recorded placement.
//! Lowering chooses representations without reinterpreting Rust syntax.
//! Canonicality follows from plan operators, the input-set contract, and canon boundaries.
//!
//! Relational equality is Leibniz identity, decided by admissible column `==`.
//! Functional extensionality of shared-reference Rust inputs permits canonical
//! projection whenever free variables remain; see the premises in
//! `cq-syntax`.

//! Lowering records union canonicalization/witness/fusion and eager anti membership.
//! Proven disjoint arms omit cross-arm canon; a separate final canon boundary can still remove duplicate witnesses within an arm.
//!
//! Core blocks denote finite sets (`denotation.tex`; a panic violates the totality premise and aborts, it is not a value): `{ B1 } | { B2 }` unions projected
//! answers; `{ B1 } else { B2 }` selects the first nonempty arm. F is the free
//! heading and I the common new interface; other binders remain branch-local.
//! Join distributes over union; fallback is `B1 union (B2 anti_F B1)`.
//! Union siblings are unordered; fallback retains its relational anti steps.
//! Actual anti operators prove disjointness; origin flags and literals prove nothing.
//!
use std::collections::{BTreeMap, BTreeSet};

use cq_lang_ix as ix;
use cq_lang_ix::ra::Operator as Op;
use cq_lang_ix::syntax::symbol_name;
use cq_lang_physical as physical;
use syn::Ident;

/// How one result is read, gathered from every reader in RA order.
#[derive(Default)]
struct Reads {
    /// Operand references, the return counted once.
    count: usize,
    /// Whether any reader needs this result as a keyed provider.
    keyed: bool,
}

/// Lower IX to Physical with deterministic defaults, then check the Physical contract.
pub fn compile(source: &ix::Program) -> syn::Result<physical::Program> {
    compile_with(source, proc_macro2::TokenStream::new())
}

/// Context premises authorized by the lowering argument packet.
pub fn context(arguments: proc_macro2::TokenStream) -> syn::Result<physical::Context> {
    Ok(syn::parse2::<physical::FactPacket>(arguments)?.context())
}

/// Lower under explicit facts established by the invoking compiler.
/// Formal rule PH-Lower: Preserve RA erasure and recorded IX demands under the supplied context facts.
pub fn compile_with(
    source: &ix::Program,
    arguments: proc_macro2::TokenStream,
) -> syn::Result<physical::Program> {
    let packet: physical::FactPacket = syn::parse2(arguments)?;
    let consumer_canonical = packet.consumer_canonical.is_some();
    ix::contract::check(source)?;
    let info = ix::ra::contract::check(&source.ra)?;
    let requirements = ix::read_requirements(source, &info)?;
    let operations = &source.ra.plan.definitions;
    let returned = source.ra.plan.output.input.clone();
    let (operators, reads) = operators(&source.ra, &info, &requirements);
    let mut modes = modes(operations, &reads);
    fuse_modes(operations, &operators, &reads, &mut modes);
    let group_inputs: BTreeSet<_> = operations
        .iter()
        .filter_map(|d| match &d.operator {
            Op::Group(group) => Some(symbol_name(&group.input)),
            _ => None,
        })
        .collect();
    let definitions = operations
        .iter()
        .zip(modes)
        .zip(operators)
        .map(|((d, mode), operator)| {
            let name = &d.result;
            physical::Definition {
                name: name.clone(),
                eq_token: Default::default(),
                mode: if matches!(mode, physical::Mode::Let(_))
                    && info[&symbol_name(name)].heading.is_empty()
                {
                    physical::Mode::Exists(Default::default())
                } else {
                    mode
                },
                canon: None,
                operator,
                semi_token: Default::default(),
            }
        })
        .collect();
    let mut target = physical::Program {
        physical_token: Default::default(),
        brace: Default::default(),
        program: physical::Body {
            declarations: source.ra.plan.declarations.clone(),
            captures: source.ra.plan.captures.clone(),
            consumer_canonical: packet.consumer_canonical,
            definitions,
            return_token: Default::default(),
            return_canon: None,
            return_dedup: None,
            returned,
            as_token: Default::default(),
            head: source.ra.plan.output.head.clone(),
            return_semi: Default::default(),
        },
    };
    let headings = info.iter().map(|(name, row)| {
        (name.clone(), row.heading.iter().cloned().collect())
    }).collect();
    let disjoint = physical::disjoint_unions(&target, &headings);
    let mut boundaries = Vec::with_capacity(target.program.definitions.len());
    let unique = physical::uniqueness(&target, &headings, &disjoint, |definition, inherited| {
        let name = symbol_name(&definition.name);
        let canon = inherited.is_none()
            && (group_inputs.contains(&name)
                || (definition.name == target.program.returned
                    && (!consumer_canonical || reads[&name].count > 1)
                    && !disjoint.contains(&name))
                || matches!(&definition.operator, physical::Operator::Union(union)
                    if !disjoint.contains(&name)
                        && union.origin.as_ref().is_none_or(|origin| !origin.interface.is_empty())));
        boundaries.push(canon);
        canon
    });
    for (definition, canon) in target.program.definitions.iter_mut().zip(boundaries) {
        if canon {
            let name = symbol_name(&definition.name);
            // PH-Canon: a canon result is stored in its canonical index.
            definition.canon = Some(Default::default());
            definition.mode = if info[&name].heading.is_empty() {
                physical::Mode::Exists(Default::default())
            } else {
                physical::Mode::Let(Default::default())
            };
        }
    }
    target.program.return_canon = (!consumer_canonical
        && !unique.contains_key(&symbol_name(&target.program.returned))
        && disjoint.contains(&symbol_name(&target.program.returned)))
    .then(Default::default);
    // Formal rule PH-HeadDedup: record the dedup obligation of computed
    // answers that may collapse, unless the return is already canonicalized;
    // a consumer canonical boundary owns answer identity.
    target.program.return_dedup = (!consumer_canonical
        && target.program.return_canon.is_none()
        && physical::head_collapses(
            &target.program,
            info[&symbol_name(&target.program.returned)].bindings.keys(),
        ))
    .then(Default::default);
    correspondence::check_indexed(&source.ra, &info, &requirements, &target)?;
    Ok(target)
}

type Requirements<'a> = BTreeMap<String, &'a ix::IndexDefinition>;

fn operators(
    ra: &ix::ra::Program,
    info: &ix::ra::Analysis,
    requirements: &Requirements<'_>,
) -> (Vec<physical::Operator>, BTreeMap<String, Reads>) {
    let operations = &ra.plan.definitions;
    let mut reads: BTreeMap<String, Reads> = operations
        .iter()
        .map(|d| (symbol_name(&d.result), Reads::default()))
        .collect();
    let mut operators = Vec::with_capacity(operations.len());
    for d in operations {
        let (name, op) = (&d.result, &d.operator);
        let operator = match op {
            Op::Union(union) => {
                for operand in &union.operands {
                    scan(&mut reads, operand);
                }
                physical::Operator::Union(Box::new(physical::Union {
                    union_token: union.union_token,
                    witness: union
                        .origin
                        .as_ref()
                        .filter(|o| o.interface.is_empty())
                        .map(|_| physical::Witness::Any(Default::default())),
                    fused: union
                        .origin
                        .as_ref()
                        .and_then(|o| o.over.as_ref())
                        .map(|_| Default::default()),
                    operands: union.operands.clone(),
                    origin: union.origin.clone(),
                }))
            }
            Op::Anti(anti) => {
                scan(&mut reads, &anti.left);
                probe(&mut reads, &anti.right);
                physical::Operator::Anti(
                    Default::default(),
                    physical::Keyed {
                        choice: Some(physical::Choice::Eager(Default::default())),
                        bracket: anti.bracket,
                        columns: anti.columns.clone(),
                        left: anti.left.clone(),
                        comma: anti.comma,
                        right: anti.right.clone(),
                    },
                )
            }

            Op::Unit(u) => physical::Operator::Unit(u.clone()),
            Op::Rename(r) => physical::Operator::Rename(r.clone()),
            Op::NaturalJoin(_) | Op::Semijoin(_) => {
                let (left, right) = match op {
                    Op::NaturalJoin(j) => (&j.left, &j.right),
                    Op::Semijoin(j) => (&j.left, &j.right),
                    _ => unreachable!(),
                };
                let lh = &info[&symbol_name(left)];
                let heading = &info[&symbol_name(right)].heading;
                let columns = requirements[&symbol_name(name)].requirement.columns.iter()
                    .map(|c| &lh.bindings[heading.iter().nth(c.index as usize).expect("checked IX ordinal")]);
                scan(&mut reads, left);
                let keyed = physical::Keyed {
                    choice: Some(if matches!(op, Op::Semijoin(_)) {
                        physical::Choice::Eager(Default::default())
                    } else {
                        physical::Choice::First(Default::default())
                    }),
                    bracket: Default::default(),
                    columns: columns.cloned().collect(),
                    left: left.clone(),
                    comma: Default::default(),
                    right: right.clone(),
                };
                probe(&mut reads, right);
                if matches!(op, Op::Semijoin(_)) {
                    physical::Operator::Semi(Default::default(), keyed)
                } else {
                    physical::Operator::Probe(Default::default(), keyed)
                }
            }
            Op::Select(s) => {
                scan(&mut reads, &s.input);
                if requirements.contains_key(&symbol_name(name)) {
                    physical::Operator::Point(Default::default(), s.clone())
                } else {
                    physical::Operator::Select(s.clone())
                }
            }
            Op::Bind(b) => {
                scan(&mut reads, &b.input);
                physical::Operator::Bind(b.clone())
            }
            Op::Guard(g) => {
                scan(&mut reads, &g.input);
                physical::Operator::Guard(g.clone())
            }
            Op::Project(p) => {
                scan(&mut reads, &p.input);
                physical::Operator::Project(p.clone())
            }
            Op::Bounded(read) => {
                if let Some(left) = &read.left {
                    scan(&mut reads, left);
                    probe(&mut reads, &read.right);
                } else {
                    scan(&mut reads, &read.right);
                }
                let mut bounded = (**read).clone();
                for (source, copied) in read.predicates.iter().zip(&mut bounded.predicates) {
                    if source.residual && read.discharges(source) {
                        copied.residual = false;
                    }
                }
                physical::Operator::Bounded(Box::new(physical::Bounded {
                    demand: requirements[&symbol_name(name)].name.clone(),
                    read: bounded,
                }))
            }
            Op::Group(group) => {
                scan(&mut reads, &group.input);
                physical::Operator::Group(group.clone())
            }
        };
        operators.push(operator);
    }
    scan(&mut reads, &ra.plan.output.input);
    (operators, reads)
}

fn modes(operations: &[ix::ra::Definition], reads: &BTreeMap<String, Reads>) -> Vec<physical::Mode> {
    operations
        .iter()
        .map(|d| {
            let result = &reads[&symbol_name(&d.result)];
            match &d.operator {
                Op::Rename(rename) if rename.constants.is_some() => {
                    physical::Mode::Let(Default::default())
                }
                Op::Rename(_) => physical::Mode::Pipe(Default::default()),
                _ if result.keyed || result.count >= 2 => {
                    physical::Mode::Let(Default::default())
                }
                _ => physical::Mode::Pipe(Default::default()),
            }
        })
        .collect()
}

fn operands(operator: &physical::Operator) -> impl Iterator<Item = String> {
    operator.operands().into_iter().map(symbol_name)
}
fn fuse_modes(
    operations: &[ix::ra::Definition],
    operators: &[physical::Operator],
    reads: &BTreeMap<String, Reads>,
    modes: &mut [physical::Mode],
) {
    for (position, operator) in operators.iter().enumerate() {
        let physical::Operator::Union(union) = operator else {
            continue;
        };
        if union.fused.is_none() {
            continue;
        }
        let prefix = symbol_name(
            &union
                .origin
                .as_ref()
                .expect("fused origin")
                .over
                .as_ref()
                .expect("fused prefix")
                .prefix,
        );
        let mut members = BTreeSet::from([prefix.clone()]);
        for (i, op) in operators.iter().take(position).enumerate() {
            if operands(op).any(|operand| members.contains(&operand)) {
                members.insert(symbol_name(&operations[i].result));
            }
        }
        let all_local = operators.iter().enumerate().all(|(i, op)| {
            !operands(op).any(|operand| operand == prefix) || members.contains(&symbol_name(&operations[i].result))
        });
        if all_local && !reads[&prefix].keyed {
            if let Some(i) = operations
                .iter()
                .position(|d| symbol_name(&d.result) == prefix)
            {
                if !matches!(&operations[i].operator, Op::Rename(rename) if rename.constants.is_some()) {
                    modes[i] = physical::Mode::Pipe(Default::default());
                }
            }
        }
    }
}


fn scan(reads: &mut BTreeMap<String, Reads>, operand: &Ident) {
    reads
        .get_mut(&symbol_name(operand))
        .expect("operand is a result")
        .count += 1;
}

fn probe(reads: &mut BTreeMap<String, Reads>, right: &Ident) {
    let right = reads
        .get_mut(&symbol_name(right))
        .expect("operand is a result");
    right.count += 1;
    right.keyed = true;
}

/// Erase physical choices to the relational program they implement.
pub fn erase(target: &physical::Program) -> ix::ra::Program {
    use ix::ra;
    use ra::Operator as Op;
    ra::Program {
        relational_token: Default::default(),
        relational_brace: Default::default(),
        plan: ra::Plan {
            declarations: target.program.declarations.clone(),
            captures: target.program.captures.clone(),
            definitions: target
                .program
                .definitions
                .iter()
                .map(|d| ra::Definition {
                    result: d.name.clone(),
                    eq_token: d.eq_token,
                    semi_token: d.semi_token,
                    operator: match &d.operator {
                        physical::Operator::Union(union) => Op::Union(Box::new(union.logical())),
                        physical::Operator::Anti(_, k) => Op::Anti(Box::new(ra::Anti {
                            anti_token: Default::default(),
                            bracket: k.bracket,
                            columns: k.columns.clone(),
                            left: k.left.clone(),
                            comma: k.comma,
                            right: k.right.clone(),
                        })),
                        physical::Operator::Unit(u) => Op::Unit(u.clone()),
                        physical::Operator::Rename(r) => Op::Rename(r.clone()),
                        physical::Operator::Select(s)
                        | physical::Operator::Point(_, s) => Op::Select(s.clone()),
                        physical::Operator::Bounded(b) => Op::Bounded(Box::new(b.read.clone())),
                        physical::Operator::Bind(b) => Op::Bind(b.clone()),
                        physical::Operator::Guard(g) => Op::Guard(g.clone()),
                        physical::Operator::Project(p) => Op::Project(p.clone()),
                        physical::Operator::Group(group) => Op::Group(group.clone()),
                        physical::Operator::Probe(_, k) | physical::Operator::Merge(_, k) => {
                            Op::NaturalJoin(Box::new(ra::NaturalJoin {
                                natural_join_token: Default::default(),
                                left: k.left.clone(),
                                with_token: Default::default(),
                                right: k.right.clone(),
                            }))
                        }
                        physical::Operator::Semi(_, k) => Op::Semijoin(Box::new(ra::Semijoin {
                            semijoin_token: Default::default(),
                            left: k.left.clone(),
                            with_token: Default::default(),
                            right: k.right.clone(),
                        })),
                    },
                })
                .collect(),
            output: ra::Output {
                output_token: Default::default(),
                input: target.program.returned.clone(),
                as_token: target.program.as_token,
                head: target.program.head.clone(),
                semi_token: target.program.return_semi,
            },
        },
    }
}

/// Formal rule CK-Demands: Verify each Physical read against the actual IX descriptor of its RA reader.
fn check_demands(info: &ix::ra::Analysis, requirements: &Requirements<'_>, target: &physical::Program) -> syn::Result<()> {
    let analysis = physical::contract::check(target)?;
    for d in &target.program.definitions {
        if let physical::Operator::Bounded(b) = &d.operator {
            let index = requirements[&symbol_name(&d.name)];
            if b.demand != index.name {
                return Err(syn::Error::new_spanned(&b.demand,
                    format!("bounded read `{}` needs demand `{}`", d.name, index.name)));
            }
        }
    }
    for (input, reads) in &analysis.keyed_reads {
        for (reader, columns, supply) in reads {
            let definition = target
                .program
                .definitions
                .iter()
                .find(|d| symbol_name(&d.name) == *reader)
                .expect("reader exists");
            if matches!(&definition.operator, physical::Operator::Merge(_, k) if symbol_name(&k.left) == *input && k.left != k.right)
            {
                continue;
            }
            if matches!(definition.operator, physical::Operator::Bounded(_)) {
                // Its complete field/protocol record was compared by erasure;
                // its name was checked above even when the equality key is empty.
                continue;
            }
            if !requirements.get(reader).is_some_and(|index| {
                let r = &index.requirement;
                let heading = &info[input].heading;
                symbol_name(&r.relation) == *input
                    && r.columns.iter().filter_map(|c| heading.iter().nth(c.index as usize)).eq(columns)
                    && matches!((r.supply.kind(), supply),
                        (ix::SupplyKind::Const, ix::syntax::SupplyKind::Const)
                        | (ix::SupplyKind::Stream, ix::syntax::SupplyKind::Stream))
            }) {
                return Err(syn::Error::new_spanned(
                    &definition.name,
                    format!(
                        "read `{reader}` needs demand `@{input}[{}] {supply:?}`",
                        columns.join(",")
                    ),
                ));
            }
        }
    }
    Ok(())
}

mod correspondence;
pub use correspondence::check;
