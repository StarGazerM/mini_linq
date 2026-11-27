//! The full pinned Souffle ddisasm extraction (`ddisasm.dl`, 156 ordinary
//! clauses, 99 inputs, 37 outputs) as one mini_linq `datalog!` program.
//!
//! `src/generated.rs` is produced by `translate.py` from the pinned source;
//! do not edit it by hand. Logical values: symbols are interned `u32`
//! identities, `unsigned`/`address` are `u64`, `number` is `i64`, and the
//! `stack_var` record is two columns. Byte-reading functors are joins on the
//! host memory image `mem(ea,width,unsigned,signed)`; `range` (DL:697) is an
//! equality-only recursive walk (`translate.py` `expand_ranges`). `value_reg` subsumption is dropped, so
//! that relation keeps every Steps value (user decision; compare keys and
//! per-key minimum Steps against Souffle).
#![recursion_limit = "4096"]
#![allow(non_snake_case)]

mod generated;
pub use generated::*;

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

pub type Result<T, E = Box<dyn std::error::Error + Send + Sync>> = std::result::Result<T, E>;

/// One symbol table for every input column and source literal.
#[derive(Default)]
pub struct Interner {
    ids: HashMap<Box<str>, u32>,
    names: Vec<Box<str>>,
}

impl Interner {
    pub fn intern(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.ids.get(name) {
            return id;
        }
        let id = u32::try_from(self.names.len()).expect("more than 2^32 symbols");
        self.names.push(name.into());
        self.ids.insert(name.into(), id);
        id
    }
    pub fn name(&self, id: u32) -> &str {
        &self.names[id as usize]
    }
    pub fn len(&self) -> usize {
        self.names.len()
    }
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

/// One TSV row of a Souffle `.facts` file.
pub struct Row<'a, 'i> {
    fields: Vec<&'a str>,
    interner: &'i mut Interner,
}

impl<'a> Row<'a, '_> {
    fn field(&self, i: usize) -> Result<&'a str> {
        self.fields.get(i).copied().ok_or_else(|| format!("missing column {i}").into())
    }
    pub fn symbol(&mut self, i: usize) -> Result<u32> {
        let text = self.field(i)?;
        Ok(self.interner.intern(text))
    }
    pub fn unsigned(&self, i: usize) -> Result<u64> {
        let text = self.field(i)?;
        text.parse().map_err(|e| format!("column {i} {text:?}: {e}").into())
    }
    pub fn number(&self, i: usize) -> Result<i64> {
        let text = self.field(i)?;
        text.parse().map_err(|e| format!("column {i} {text:?}: {e}").into())
    }
    /// `stack_var` record as Souffle serializes it: `[REG, -8]`.
    pub fn record(&mut self, i: usize) -> Result<(u32, i64)> {
        let text = self.field(i)?;
        let (reg, pos) = parse_record(text).ok_or_else(|| format!("column {i}: bad record {text:?}"))?;
        Ok((self.interner.intern(reg), pos))
    }
}

fn parse_record(text: &str) -> Option<(&str, i64)> {
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let (reg, pos) = inner.split_once(", ")?;
    Some((reg, pos.parse().ok()?))
}

/// Read a Souffle TSV fact file into a deduplicated, sorted relation
/// (CQ inputs are sets of distinct complete rows).
pub fn read_facts<T: Ord>(
    path: &Path,
    arity: usize,
    mut parse: impl FnMut(&mut Row<'_, '_>) -> Result<T>,
    interner: &mut Interner,
) -> Result<Vec<T>> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut rows = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != arity {
            return Err(format!("{}:{}: {} columns, expected {arity}", path.display(), n + 1, fields.len()).into());
        }
        let mut row = Row { fields, interner };
        rows.push(parse(&mut row).map_err(|e| format!("{}:{}: {e}", path.display(), n + 1))?);
    }
    rows.sort_unstable();
    rows.dedup();
    Ok(rows)
}

/// Host memory image `ea\twidth\tunsigned\tsigned`, one row per valid read.
pub fn read_memory(path: &Path) -> Result<Vec<(u64, u64, u64, i64)>> {
    let mut interner = Interner::default();
    read_facts(
        path,
        4,
        |row| Ok((row.unsigned(0)?, row.unsigned(1)?, row.unsigned(2)?, row.number(3)?)),
        &mut interner,
    )
}

pub fn write_rows<T>(
    path: &Path,
    rows: &[T],
    mut line: impl FnMut(&mut std::io::BufWriter<std::fs::File>, &T) -> std::io::Result<()>,
) -> Result<()> {
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(path)?);
    for row in rows {
        line(&mut out, row)?;
    }
    out.flush()?;
    Ok(())
}

/// Load every input of `facts_dir`, the source facts and the memory image.
pub fn load(facts_dir: &Path, memory: &Path, interner: &mut Interner) -> Result<Facts> {
    let mut facts = Facts::default();
    load_inputs(facts_dir, interner, &mut facts)?;
    source_facts(&mut facts);
    facts.r_mem = read_memory(memory)?;
    Ok(facts)
}

// `driver(delta_first)`: each semi-naive version leads with its delta inside
// the contiguous positive prefix (translate.py keeps atoms first).
// `phase-timing` prints per-round candidates/fresh rows to stderr.
pub mod engine {
    #[cfg(all(feature = "par", not(feature = "phase-timing")))]
    crate::ddisasm_full_engine!(run_par, pipeline {
        incremental = ::cq_datalog::passes::incremental(driver(delta_first););
        storage_rewrites = [::cq_datalog_parallel::shard_storage(layouts(sharded))];
        round = [::cq_datalog_parallel::partition(threshold = 64)];
        print = ::cq_datalog_parallel::print_rounds;
    });
    #[cfg(all(feature = "par", feature = "phase-timing"))]
    crate::ddisasm_full_engine!(run_par, pipeline {
        incremental = ::cq_datalog::passes::incremental(driver(delta_first););
        storage_rewrites = [::cq_datalog_parallel::shard_storage(layouts(sharded))];
        fork = ::cq_datalog::passes::fork(timing = phases;);
        round = [::cq_datalog_parallel::partition(threshold = 64)];
        print = ::cq_datalog_parallel::print_rounds;
    });
    #[cfg(feature = "seq")]
    crate::ddisasm_full_engine!(run_seq, pipeline {
        incremental = ::cq_datalog::passes::incremental(driver(delta_first););
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_rows_parse_like_souffle_output() {
        assert_eq!(parse_record("[RSP, -8]"), Some(("RSP", -8)));
        assert_eq!(parse_record("[RBP, 576]"), Some(("RBP", 576)));
        assert_eq!(parse_record("RSP, 8"), None);
        let dir = std::env::temp_dir().join(format!("ddisasm-full-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x.facts");
        std::fs::write(&path, "5\t[RSP, -8]\tNONE\n5\t[RSP, -8]\tNONE\n1\t[RBP, 3]\tRAX\n").unwrap();
        let mut interner = Interner::default();
        let rows = read_facts(
            &path,
            3,
            |row| Ok((row.unsigned(0)?, row.record(1)?.0, row.record(1)?.1, row.symbol(2)?)),
            &mut interner,
        )
        .unwrap();
        assert_eq!(rows.len(), 2);
        let names: Vec<_> = rows.iter().map(|r| (r.0, interner.name(r.1), r.2, interner.name(r.3))).collect();
        assert_eq!(names, [(1, "RBP", 3, "RAX"), (5, "RSP", -8, "NONE")]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
