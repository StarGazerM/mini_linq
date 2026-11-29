//! `codeql-ssa-encode CSV_DIR OUT_DIR`: encode the decoded SSA export (`codeql bqrs decode
//! --format=csv --entities=id`, one `<result set>.csv` per relation, names `sh_*` / `in_*` /
//! `out_*`) into u32 codes:
//! - entity / newtype columns (header `ID of …`): one dense dictionary over every id value of every
//!   relation, ascending;
//! - integer columns: the value as two's-complement u32 (−1 = `u32::MAX`), so rank arithmetic in
//!   the program is integer arithmetic;
//! - booleans: the two codes after the ids (`false`, `true`).
//!
//! Writes `<name>.u32`, `relations.tsv` (`name arity rows`), `consts.tsv` and `dictionary.tsv`.
use std::collections::HashMap;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Id,
    Int,
}

/// CSV header → column kinds (`"ID of x"` = id, anything else = int or boolean).
fn kinds(header: &str) -> Vec<Kind> {
    header.split(',').map(|h| if h.trim_matches('"').starts_with("ID of ") { Kind::Id } else { Kind::Int }).collect()
}

fn csvs(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "csv") {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            if name.starts_with("in_") || name.starts_with("sh_") || name.starts_with("out_") {
                out.push((name, path));
            }
        }
    }
    out.sort();
    Ok(out)
}

fn reader(path: &Path) -> Result<(Vec<Kind>, impl Iterator<Item = std::io::Result<String>>)> {
    let mut lines = BufReader::with_capacity(1 << 22, std::fs::File::open(path)?).lines();
    let header = lines.next().transpose()?.unwrap_or_default();
    Ok((if header.is_empty() { Vec::new() } else { kinds(&header) }, lines))
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: codeql-ssa-encode CSV_DIR OUT_DIR";
    let csv_dir = PathBuf::from(args.next().ok_or(usage)?);
    let out_dir = PathBuf::from(args.next().ok_or(usage)?);
    std::fs::create_dir_all(&out_dir)?;
    let files = csvs(&csv_dir)?;
    // Pass 1: the id domain.
    let mut ids: Vec<i64> = Vec::new();
    for (_, path) in &files {
        let (kinds, lines) = reader(path)?;
        for line in lines {
            let line = line?;
            for (field, kind) in line.split(',').zip(&kinds) {
                if *kind == Kind::Id {
                    ids.push(field.parse()?);
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
    }
    let code: HashMap<i64, u32> = ids.iter().enumerate().map(|(c, &id)| (id, c as u32)).collect();
    let f = u32::try_from(ids.len())?;
    std::fs::write(out_dir.join("consts.tsv"), format!("false\t{f}\ntrue\t{}\n", f + 1))?;
    std::fs::write(
        out_dir.join("dictionary.tsv"),
        format!("kind\tcount\tfirst_code\nid\t{f}\t0\nboolean\t2\t{f}\nmin_id\t{}\t\nmax_id\t{}\t\n",
            ids.first().copied().unwrap_or(0), ids.last().copied().unwrap_or(0)),
    )?;
    // Pass 2: encode.
    let mut manifest = BufWriter::new(std::fs::File::create(out_dir.join("relations.tsv"))?);
    for (name, path) in &files {
        let mut out = BufWriter::with_capacity(1 << 22, std::fs::File::create(out_dir.join(format!("{name}.u32")))?);
        let (kinds, lines) = reader(path)?;
        let mut rows = 0usize;
        for line in lines {
            let line = line?;
            let mut n = 0;
            for (field, kind) in line.split(',').zip(&kinds) {
                let v = match (kind, field) {
                    (Kind::Id, _) => code[&field.parse::<i64>()?],
                    (Kind::Int, "false") => f,
                    (Kind::Int, "true") => f + 1,
                    (Kind::Int, _) => i32::try_from(field.parse::<i64>()?)? as u32,
                };
                out.write_all(&v.to_le_bytes())?;
                n += 1;
            }
            if n != kinds.len() {
                return Err(format!("{name}: row with {n} fields, header {}", kinds.len()).into());
            }
            rows += 1;
        }
        out.flush()?;
        writeln!(manifest, "{name}\t{}\t{rows}", kinds.len())?;
    }
    manifest.flush()?;
    println!("ids\t{f}\nrelations\t{}", files.len());
    Ok(())
}
