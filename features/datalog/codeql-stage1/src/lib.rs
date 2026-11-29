//! CodeQL data-flow Stage 1 for all configurations of a suite, batched with a configuration
//! column, as one mini_linq `datalog!` program ([`stage1_engine!`], `program.rs`).
//!
//! Inputs are the Stage 1 input frontier exported from CodeQL (`Stage1Export.ql`, GpuPort) and
//! encoded by `encode.py` into u32 codes: one dense dictionary over every exported value (entity /
//! newtype ids, configuration and flow-state strings, booleans). Each relation is a file
//! `<name>.u32` (row-major little-endian u32) listed in `relations.tsv` (`name arity rows`).
//! CodeQL's own Stage 1 outputs (`out_*`) are encoded with the same dictionary, so exactness is a
//! set comparison of code rows ([`compare`]).
#![recursion_limit = "4096"]
#![allow(non_snake_case)]

mod program;

use std::collections::HashMap;
use std::path::Path;

pub type Result<T, E = Box<dyn std::error::Error + Send + Sync>> = std::result::Result<T, E>;

/// Codes of the two boolean values.
#[derive(Clone, Copy, Debug)]
pub struct Consts {
    pub t: u32,
    pub f: u32,
}

macro_rules! facts {
    ($($name:ident: $arity:literal ($($c:tt),+)),+ $(,)?) => {
        /// The encoded input frontier.
        #[derive(Clone, Debug)]
        pub struct Facts {
            pub k: Consts,
            $(pub $name: Vec<($(facts!(@u32 $c),)+)>,)+
        }

        impl Facts {
            /// Load every input relation of an encoded export directory.
            pub fn load(dir: &Path) -> Result<Self> {
                let manifest = Manifest::read(dir)?;
                let consts = std::fs::read_to_string(dir.join("consts.tsv"))?;
                let mut t = None;
                let mut f = None;
                for line in consts.lines() {
                    match line.split_once('\t') {
                        Some(("true", v)) => t = Some(v.parse()?),
                        Some(("false", v)) => f = Some(v.parse()?),
                        _ => {}
                    }
                }
                Ok(Self {
                    k: Consts { t: t.ok_or("consts.tsv: no true")?, f: f.ok_or("consts.tsv: no false")? },
                    $($name: manifest.rows::<$arity>(dir, stringify!($name))?
                        .into_iter().map(|r| ($(r[$c],)+)).collect(),)+
                })
            }

            /// (relation, rows) of every input.
            pub fn sizes(&self) -> Vec<(&'static str, usize)> {
                vec![$((stringify!($name), self.$name.len()),)+]
            }
        }
    };
    (@u32 $c:tt) => { u32 };
}

facts! {
    in_sourceNode: 3 (0, 1, 2),
    in_hasSourceCallCtx: 2 (0, 1),
    in_hasSinkCallCtx: 2 (0, 1),
    in_useFieldFlow: 2 (0, 1),
    in_localFlowStepEx: 3 (0, 1, 2),
    in_additionalLocalFlowStep: 3 (0, 1, 2),
    in_additionalLocalStateStep: 5 (0, 1, 2, 3, 4),
    in_jumpStepEx1: 3 (0, 1, 2),
    in_additionalJumpStep1: 3 (0, 1, 2),
    in_additionalJumpStateStep: 5 (0, 1, 2, 3, 4),
    in_store: 6 (0, 1, 2, 3, 4, 5),
    in_readSetEx: 4 (0, 1, 2, 3),
    in_fullBarrier: 2 (0, 1),
    in_inBarrier: 2 (0, 1),
    in_outBarrier: 2 (0, 1),
    in_relevantSinkEx: 2 (0, 1),
    in_sinkNodeWithState: 3 (0, 1, 2),
    sh_viableParamArgEx: 3 (0, 1, 2),
    sh_reducedViable: 1 (0),
    sh_viableImplInCallContextExt: 3 (0, 1, 2),
    sh_paramEnclosing: 2 (0, 1),
    sh_disallowed: 2 (0, 1),
    sh_retPos: 2 (0, 1),
    sh_retKind: 2 (0, 1),
    sh_retEnclosing: 2 (0, 1),
    sh_viableReturnPosOutEx: 3 (0, 1, 2),
    sh_posKindSome: 2 (0, 1),
    sh_readContent: 2 (0, 1),
    sh_paramFlowThroughAllowed: 2 (0, 1),
}

/// `relations.tsv` of an encoded directory.
pub struct Manifest(HashMap<String, (usize, usize)>);

impl Manifest {
    pub fn read(dir: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(dir.join("relations.tsv"))?;
        let mut map = HashMap::new();
        for line in text.lines().filter(|l| !l.is_empty()) {
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() != 3 {
                return Err(format!("relations.tsv: bad line {line:?}").into());
            }
            map.insert(cols[0].to_owned(), (cols[1].parse()?, cols[2].parse()?));
        }
        Ok(Self(map))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// Flat code rows of one relation (row-major).
    pub fn flat(&self, dir: &Path, name: &str) -> Result<(usize, Vec<u32>)> {
        let &(arity, rows) = self.0.get(name).ok_or_else(|| format!("relations.tsv: no {name}"))?;
        let bytes = std::fs::read(dir.join(format!("{name}.u32")))?;
        if bytes.len() != arity * rows * 4 {
            return Err(format!("{name}.u32: {} bytes, expected {}", bytes.len(), arity * rows * 4).into());
        }
        let flat = bytes.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        Ok((arity, flat))
    }

    pub fn rows<const N: usize>(&self, dir: &Path, name: &str) -> Result<Vec<[u32; N]>> {
        let (arity, flat) = self.flat(dir, name)?;
        if arity != N {
            return Err(format!("{name}: arity {arity}, expected {N}").into());
        }
        Ok(flat.chunks_exact(N).map(|c| std::array::from_fn(|i| c[i])).collect())
    }
}

/// Every Stage 1 output: (CodeQL export name, arity, flat rows in export column order).
pub struct Results {
    pub relations: Vec<(&'static str, usize, Vec<u32>)>,
}

/// Sorted distinct rows and an order-independent digest (FNV-1a 64 over the sorted rows).
pub fn canonical(arity: usize, flat: &[u32]) -> (Vec<Vec<u32>>, u64) {
    let mut rows: Vec<Vec<u32>> = flat.chunks_exact(arity.max(1)).map(<[u32]>::to_vec).collect();
    rows.sort_unstable();
    rows.dedup();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for row in &rows {
        for v in row {
            for b in v.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    (rows, h)
}

/// One output relation compared with CodeQL's tuples.
pub struct Comparison {
    pub name: &'static str,
    pub ours: usize,
    pub codeql: usize,
    pub ours_digest: u64,
    pub codeql_digest: u64,
    pub missing: usize,
    pub extra: usize,
}

impl Comparison {
    pub fn exact(&self) -> bool {
        self.missing == 0 && self.extra == 0 && self.ours_digest == self.codeql_digest
    }
}

/// Compare every output with CodeQL's encoded `out_*` relation of `dir`.
pub fn compare(results: &Results, dir: &Path) -> Result<Vec<Comparison>> {
    let manifest = Manifest::read(dir)?;
    let mut out = Vec::new();
    for (name, arity, flat) in &results.relations {
        let (expected_arity, expected) = manifest.flat(dir, name)?;
        if expected_arity != *arity {
            return Err(format!("{name}: arity {arity} vs CodeQL {expected_arity}").into());
        }
        let (ours, ours_digest) = canonical(*arity, flat);
        let (theirs, codeql_digest) = canonical(*arity, &expected);
        let ours_set: std::collections::HashSet<&Vec<u32>> = ours.iter().collect();
        let theirs_set: std::collections::HashSet<&Vec<u32>> = theirs.iter().collect();
        out.push(Comparison {
            name,
            ours: ours.len(),
            codeql: theirs.len(),
            ours_digest,
            codeql_digest,
            missing: theirs.iter().filter(|r| !ours_set.contains(r)).count(),
            extra: ours.iter().filter(|r| !theirs_set.contains(r)).count(),
        });
    }
    Ok(out)
}

pub mod engine {
    crate::stage1_engine!(run_seq, pipeline {
        incremental = ::cq_datalog::passes::incremental(driver(delta_first););
    });
}
