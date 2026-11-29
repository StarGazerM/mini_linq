//! CodeQL's C/C++ dataflow SSA core (`Ssa::Make<Location, IRCfg, SsaInput>` of
//! `cpp/ql/lib/semmle/code/cpp/ir/dataflow/internal/SsaImpl.qll`, shared `codeql/ssa` `Ssa.qll`,
//! CLI 2.25.5) as one mini_linq `datalog!` program ([`ssa_engine!`], `program.rs`): liveness,
//! the SSA definition key sets (write definitions, the iterated-dominance-frontier phi SCC,
//! phi reads), def-reaches-rank / end-of-block / read, the adjacent-reference relations, and the
//! `DataFlowIntegration` value-step relation (`localFlowStep` and the `TNode` key sets).
//!
//! Inputs are exported from CodeQL (`GpuExport/ssa/qN.ql`, SsaPort) and encoded by
//! `codeql-ssa-encode` into u32 codes: entity / newtype ids (CSV columns `ID of …`) through one
//! dense dictionary, integer columns (block indices, ranks, reference kinds) as raw two's-complement
//! u32 (index −1 = `u32::MAX`) so `let` arithmetic on ranks is the integer arithmetic, booleans as
//! the two codes after the ids. Each relation is a file `<name>.u32` (row-major little-endian u32)
//! listed in `relations.tsv` (`name arity rows`). CodeQL's own values of every ported predicate
//! (`out_*`) are encoded with the same dictionary, so exactness is a set comparison of code rows
//! ([`compare`]).
#![recursion_limit = "4096"]
#![allow(non_snake_case)]

mod program;

use std::collections::HashMap;
use std::path::Path;

pub type Result<T, E = Box<dyn std::error::Error + Send + Sync>> = std::result::Result<T, E>;

/// Codes of the booleans and the integer constants the rules use. Reference kinds follow the
/// export (`RefKind.gpuCode()`): read 0, write (false) 1, write (true) 2, def 3.
#[derive(Clone, Copy, Debug)]
pub struct Consts {
    pub t: u32,
    pub f: u32,
    /// `Read()`.
    pub rd: u32,
    /// `Write(false)`.
    pub wf: u32,
    /// `Write(true)`.
    pub wt: u32,
    /// `Def()`.
    pub df: u32,
    /// Rank 1.
    pub one: u32,
    /// Block index −1 (phi nodes and phi reads).
    pub m1: u32,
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
                    k: Consts {
                        t: t.ok_or("consts.tsv: no true")?,
                        f: f.ok_or("consts.tsv: no false")?,
                        rd: 0,
                        wf: 1,
                        wt: 2,
                        df: 3,
                        one: 1,
                        m1: u32::MAX,
                    },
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
    sh_varRead: 4 (0, 1, 2, 3),
    sh_varWrite: 4 (0, 1, 2, 3),
    sh_succ: 2 (0, 1),
    sh_idom: 2 (0, 1),
    sh_df: 2 (0, 1),
    in_lvRank: 5 (0, 1, 2, 3, 4),
    in_sdRank: 5 (0, 1, 2, 3, 4),
    in_adRank: 5 (0, 1, 2, 3, 4),
    in_writeId: 4 (0, 1, 2, 3),
    in_phiId: 3 (0, 1, 2),
    in_phiReadId: 3 (0, 1, 2),
    sh_instr: 3 (0, 1, 2),
    sh_guardEdge: 2 (0, 1),
    sh_domEdge: 2 (0, 1),
    in_exprNodeId: 3 (0, 1, 2),
    in_defNodeId: 2 (0, 1),
    in_inputNodeId: 3 (0, 1, 2),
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

/// Every ported output: (CodeQL export name, arity, flat rows in export column order).
pub struct Results {
    pub relations: Vec<(&'static str, usize, Vec<u32>)>,
}

/// Outputs written by [`dump`], as (name, arity, flat rows).
pub fn load_dump(dir: &Path) -> Result<Vec<(String, usize, Vec<u32>)>> {
    let manifest = Manifest::read(dir)?;
    let mut names: Vec<String> = manifest.names().map(str::to_owned).collect();
    names.sort();
    names.into_iter().map(|name| {
        let (arity, flat) = manifest.flat(dir, &name)?;
        Ok((name, arity, flat))
    }).collect()
}

/// Write every output as `<name>.u32` plus `relations.tsv` (the encoded-directory layout).
pub fn dump<N: AsRef<str>>(relations: &[(N, usize, Vec<u32>)], dir: &Path) -> Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    let mut manifest = String::new();
    for (name, arity, flat) in relations {
        let name = name.as_ref();
        let mut out = std::io::BufWriter::with_capacity(1 << 22, std::fs::File::create(dir.join(format!("{name}.u32")))?);
        for v in flat {
            out.write_all(&v.to_le_bytes())?;
        }
        out.flush()?;
        manifest.push_str(&format!("{name}\t{arity}\t{}\n", flat.len() / arity.max(&1)));
    }
    std::fs::write(dir.join("relations.tsv"), manifest)?;
    Ok(())
}

/// One `compare` line per relation and the `exact k/n` summary.
pub fn print_comparisons(comparisons: &[Comparison]) {
    let mut exact = 0;
    for c in comparisons {
        exact += usize::from(c.exact());
        println!("compare\t{}\t{}\t{}\t{:016x}\t{:016x}\tmissing={}\textra={}\t{}", c.name, c.ours, c.codeql,
            c.ours_digest, c.codeql_digest, c.missing, c.extra, if c.exact() { "EXACT" } else { "DIFF" });
    }
    println!("exact\t{exact}/{}", comparisons.len());
}

/// Row indices of `flat` in sorted order with duplicate rows removed, and an order-independent
/// digest (FNV-1a 64 over the sorted distinct rows).
pub fn canonical(arity: usize, flat: &[u32]) -> (Vec<u32>, u64) {
    let arity = arity.max(1);
    let row = |i: u32| &flat[i as usize * arity..(i as usize + 1) * arity];
    let mut idx: Vec<u32> = (0..u32::try_from(flat.len() / arity).expect("rows fit u32")).collect();
    idx.sort_unstable_by(|&a, &b| row(a).cmp(row(b)));
    idx.dedup_by(|a, b| row(*a) == row(*b));
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &i in &idx {
        for v in row(i) {
            for b in v.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    (idx, h)
}

/// One output relation compared with CodeQL's tuples.
pub struct Comparison {
    pub name: String,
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
pub fn compare<N: AsRef<str>>(relations: &[(N, usize, Vec<u32>)], dir: &Path) -> Result<Vec<Comparison>> {
    let manifest = Manifest::read(dir)?;
    let mut out = Vec::new();
    for (name, arity, flat) in relations {
        let name = name.as_ref();
        let (expected_arity, expected) = manifest.flat(dir, name)?;
        if expected_arity != *arity {
            return Err(format!("{name}: arity {arity} vs CodeQL {expected_arity}").into());
        }
        let (ours, ours_digest) = canonical(*arity, flat);
        let (theirs, codeql_digest) = canonical(*arity, &expected);
        let a = (*arity).max(1);
        let (mut i, mut j, mut missing, mut extra) = (0, 0, 0, 0);
        while i < ours.len() || j < theirs.len() {
            let o = ours.get(i).map(|&r| &flat[r as usize * a..(r as usize + 1) * a]);
            let t = theirs.get(j).map(|&r| &expected[r as usize * a..(r as usize + 1) * a]);
            match (o, t) {
                (Some(o), Some(t)) if o == t => (i, j) = (i + 1, j + 1),
                (Some(o), Some(t)) if o < t => (i, extra) = (i + 1, extra + 1),
                (Some(_), None) => (i, extra) = (i + 1, extra + 1),
                _ => (j, missing) = (j + 1, missing + 1),
            }
        }
        out.push(Comparison { name: name.to_owned(), ours: ours.len(), codeql: theirs.len(), ours_digest, codeql_digest, missing, extra });
    }
    Ok(out)
}

pub mod engine {
    crate::ssa_engine!(run_seq, pipeline {
        incremental = ::cq_datalog::passes::incremental(driver(delta_first););
    });
}
