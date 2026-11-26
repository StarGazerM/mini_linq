//! Inputs come either per body as comma-separated `<rel>.facts` (the
//! integer files of `convert_facts.py`) or as `<rel>.u32le` little-endian
//! tuples (the batched-crate format of `design-notes/polonius/data/batch.cpp`).
//! Rows are deduplicated: every Datalog input is a set.
//!
//! The batched format is only loaded here, not given a body guard. The
//! disconnected rule `origin_live_on_entry(o,p) :- cfg_node(p), universal_region(o)`
//! crosses bodies in a flat batch, so evaluating a batched crate with this
//! program is not the union of its per-body results.

use crate::Facts;
use std::path::Path;

impl Facts {
    /// Load a directory holding all 18 `<rel>.facts` or all 18 `<rel>.u32le` files.
    pub fn load(directory: &Path) -> Result<Self, String> {
        if directory.join("cfg_edge.facts").exists() {
            Self::fill(&mut |file, arity| read_facts(&directory.join(format!("{file}.facts")), arity))
        } else if directory.join("cfg_edge.u32le").exists() {
            Self::fill(&mut |file, arity| read_u32le(&directory.join(format!("{file}.u32le")), arity))
        } else {
            Err(format!("{}: neither cfg_edge.facts nor cfg_edge.u32le", directory.display()))
        }
    }
}

fn read_facts(path: &Path, arity: usize) -> Result<Vec<u32>, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut values = Vec::with_capacity(bytes.len() / 4);
    let mut value: u64 = 0;
    let mut digits = 0usize;
    let mut fields = 0usize;
    let mut line = 1usize;
    let malformed = |line: usize| format!("{}:{line}: malformed row", path.display());
    for &byte in &bytes {
        match byte {
            b'0'..=b'9' => {
                value = value * 10 + u64::from(byte - b'0');
                digits += 1;
                if value > u64::from(u32::MAX) {
                    return Err(format!("{}:{line}: value exceeds u32", path.display()));
                }
            }
            b',' | b'\t' | b'\n' => {
                if digits == 0 {
                    if byte == b'\n' && fields == 0 {
                        line += 1;
                        continue;
                    }
                    return Err(malformed(line));
                }
                values.push(value as u32);
                value = 0;
                digits = 0;
                fields += 1;
                if byte == b'\n' {
                    if fields != arity {
                        return Err(malformed(line));
                    }
                    fields = 0;
                    line += 1;
                }
            }
            b'\r' => {}
            _ => return Err(malformed(line)),
        }
    }
    if digits != 0 {
        values.push(value as u32);
        fields += 1;
    }
    if fields != 0 && fields != arity {
        return Err(malformed(line));
    }
    Ok(values)
}

fn read_u32le(path: &Path, arity: usize) -> Result<Vec<u32>, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() % (4 * arity) != 0 {
        return Err(format!("{}: {} bytes is not a whole number of {arity}-tuples", path.display(), bytes.len()));
    }
    Ok(bytes.chunks_exact(4).map(|word| u32::from_le_bytes(word.try_into().unwrap())).collect())
}
