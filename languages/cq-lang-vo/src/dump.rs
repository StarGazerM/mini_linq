//! Diagnostics of a checked VO, not recognition from a lower representation.
use std::{io::Write, path::Path};
use quote::ToTokens;
use serde::Serialize;
use crate::{Analysis, Program, Step, access::{self, Field}, cq, ordering::OrderingFacts, symbol_name};

#[derive(Serialize)]
struct Test { source: usize, op: String, term: String, quality: &'static str }
#[derive(Serialize)]
struct Search { column: usize, family: &'static str, bounds: Vec<Test> }
#[derive(Serialize)]
struct Row<'a> {
    route: &'a str, version: &'a str, occurrence: Vec<usize>, step: usize, relation: String,
    key: Vec<usize>, search: Search, summary: Option<Search>, residual: Vec<usize>, protocol: &'static str,
}
fn collect<'a>(route: &'a str, version: &'a str, cq: &cq::Program, ordering: Option<&OrderingFacts>, steps: &[Step], facts: &Analysis, rows: &mut Vec<Row<'a>>) {
    for (step, item) in steps.iter().enumerate() {
        match item {
            Step::Atom(atom, _) => if let Some(a) = &atom.access {
                if a.refused { continue; }
                let declaration = cq.inputs().find(|d| d.name == atom.relation).expect("checked read");
                let origin = ordering.and_then(|o| o.origin(&atom.relation));
                let ordinal = |i: usize| origin.map_or(i, |r| r.columns.iter().position(|n| n == &declaration.columns[i].name).expect("checked origin"));
                let placed: std::collections::BTreeMap<_,_> = access::placed(steps, facts, step).map(|(j,s,_)| (s,j)).collect();
                let field = |f: &Field| {
                    let mut bounds: Vec<_> = f.bounds.iter().map(|b| Test { source: placed[&b.source],
                        op: b.op.to_token_stream().to_string(), term: b.term.to_token_stream().to_string(),
                        quality: if b.exact { "exact" } else { "lossy" }, }).collect();
                    bounds.sort_by_key(|b| b.source);
                    Search { column: ordinal(f.column), family: match f.family { cq_syntax::OrderFamily::Identity => "identity" }, bounds }
                };
                let mut residual: Vec<_> = a.residual.iter().map(|s| placed[s]).collect(); residual.sort_unstable();
                let mut key: Vec<_> = a.key.iter().map(|i| ordinal(*i)).collect(); key.sort_unstable();
                rows.push(Row { route, version, occurrence: atom.clause.0.iter().map(|i| i.parse().expect("checked occurrence")).collect(),
                    step, relation: symbol_name(origin.map_or(&atom.relation, |o| &o.relation)), key, search: field(&a.search),
                    summary: a.summary.as_ref().map(field), residual, protocol: if a.membership { "membership" } else { "payload" } });
            },
            Step::Block(b,_) => for (arm, f) in b.branches.iter().zip(&facts.branches[&b.source.clause()]) {
                collect(route, version, cq, ordering, &arm.steps, f, rows);
            },
            _ => {}
        }
    }
}
/// Write one shard per producing invocation (including empty shards). Sorting
/// shards by route/version yields the cross-hole stream. The paired VO text
/// retains the actual variable headings and the stable source identities.
pub fn write(directory: &Path, route: &str, cq: &cq::Program, vo: &Program) -> syn::Result<()> {
    let facts = crate::contract::check(cq, vo)?;
    let o = vo.valuation.ordering.as_ref();
    let version = o.and_then(|o| o.rule.as_ref().map(|r| format!("{r}@{}", o.delta.map_or_else(|| "seed".into(), |i| i.to_string())))).unwrap_or_else(|| symbol_name(&cq.name));
    let mut rows = Vec::new();
    collect(route, &version, cq, o, &vo.valuation.steps, &facts, &mut rows);
    rows.sort_by(|a,b| (&a.occurrence,a.step).cmp(&(&b.occurrence,b.step)));
    let emit = || -> std::io::Result<()> {
        std::fs::create_dir_all(directory)?;
        let name = symbol_name(&cq.name);
        let mut file = std::io::BufWriter::new(std::fs::File::create(directory.join(format!("{name}.jsonl")))?);
        for row in rows { serde_json::to_writer(&mut file, &row)?; file.write_all(b"\n")?; }
        file.flush()?;
        std::fs::write(directory.join(format!("{name}.vo")), format!("{}\n{}\n",cq.to_token_stream(),vo.to_token_stream()))
    };
    emit().map_err(|e| syn::Error::new_spanned(&cq.name, format!("VO access dump: {e}")))
}
