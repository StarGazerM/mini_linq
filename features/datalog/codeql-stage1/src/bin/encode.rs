//! `codeql-stage1-encode CSV_DIR OUT_DIR [CONFIGS]`: encode the decoded Stage 1 export
//! (`codeql bqrs decode --format=csv --entities=id`, one `<result set>.csv` per relation) into
//! u32 codes with one dense dictionary over every value of every relation:
//! entity / newtype ids (CodeQL's numeric ids) by ascending rank first, then strings
//! (configuration names, flow-state `toString`s) in UTF-16 code-unit order, then `false`, `true`.
//! Writes `<name>.u32`, `relations.tsv` (`name arity rows`), `consts.tsv`, `dictionary.tsv`
//! (`kind count first_code`) and `strings.tsv` (`code string`). With `CONFIGS` (one configuration
//! name per line), rows of per-configuration relations (`in_*`, `out_*`, column 0 = configuration)
//! of other configurations are dropped, e.g. to keep exactly the configurations whose Stage 1 the
//! CodeQL run being compared evaluated.
use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Value {
    Int(i64),
    Str(String),
    Bool(bool),
}

/// Split one CSV line (CodeQL quotes strings; `""` escapes a quote).
fn fields(line: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let b = line.as_bytes();
    let mut i = 0;
    loop {
        if i < b.len() && b[i] == b'"' {
            let mut s = String::new();
            i += 1;
            let mut start = i;
            loop {
                if b[i] == b'"' {
                    if i + 1 < b.len() && b[i + 1] == b'"' {
                        s.push_str(&line[start..=i]);
                        i += 2;
                        start = i;
                        continue;
                    }
                    s.push_str(&line[start..i]);
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(Value::Str(s));
        } else {
            let end = line[i..].find(',').map_or(b.len(), |p| i + p);
            let tok = &line[i..end];
            out.push(match tok {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => tok.parse().map(Value::Int).unwrap_or_else(|_| Value::Str(tok.to_owned())),
            });
            i = end;
        }
        if i >= b.len() {
            break;
        }
        i += 1; // comma
    }
    out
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

fn lines(path: &Path) -> Result<impl Iterator<Item = std::io::Result<String>>> {
    Ok(BufReader::with_capacity(1 << 22, std::fs::File::open(path)?).lines().skip(1))
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: codeql-stage1-encode CSV_DIR OUT_DIR [CONFIGS]";
    let csv_dir = PathBuf::from(args.next().ok_or(usage)?);
    let out_dir = PathBuf::from(args.next().ok_or(usage)?);
    let configs: Option<std::collections::HashSet<String>> = match args.next() {
        Some(path) => Some(std::fs::read_to_string(path)?.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect()),
        None => None,
    };
    let keep = |name: &str, vs: &[Value]| match (&configs, vs.first()) {
        (Some(set), Some(Value::Str(cfg))) if !name.starts_with("sh_") => set.contains(cfg),
        _ => true,
    };
    std::fs::create_dir_all(&out_dir)?;
    let files = csvs(&csv_dir)?;
    // Pass 1: the value domain.
    let mut ints = Vec::new();
    let mut strs = BTreeSet::new();
    for (name, path) in &files {
        for line in lines(path)? {
            let vs = fields(&line?);
            if !keep(name, &vs) {
                continue;
            }
            for v in vs {
                match v {
                    Value::Int(x) => ints.push(x),
                    Value::Str(s) => {
                        strs.insert(s.encode_utf16().collect::<Vec<u16>>());
                    }
                    Value::Bool(_) => {}
                }
            }
        }
        ints.sort_unstable();
        ints.dedup();
    }
    let n_int = ints.len();
    let mut code: HashMap<Value, u32> = HashMap::with_capacity(n_int + strs.len() + 2);
    for (i, &x) in ints.iter().enumerate() {
        code.insert(Value::Int(x), i as u32);
    }
    let mut strings = BufWriter::new(std::fs::File::create(out_dir.join("strings.tsv"))?);
    for (j, s) in strs.iter().enumerate() {
        let s = String::from_utf16(s)?;
        let c = (n_int + j) as u32;
        writeln!(strings, "{c}\t{s}")?;
        code.insert(Value::Str(s), c);
    }
    strings.flush()?;
    let f = (n_int + strs.len()) as u32;
    code.insert(Value::Bool(false), f);
    code.insert(Value::Bool(true), f + 1);
    std::fs::write(out_dir.join("consts.tsv"), format!("false\t{f}\ntrue\t{}\n", f + 1))?;
    std::fs::write(
        out_dir.join("dictionary.tsv"),
        format!(
            "kind\tcount\tfirst_code\nid\t{n_int}\t0\nstring\t{}\t{n_int}\nboolean\t2\t{f}\nmin_id\t{}\t\nmax_id\t{}\t\n",
            strs.len(),
            ints.first().copied().unwrap_or(0),
            ints.last().copied().unwrap_or(0)
        ),
    )?;
    // Pass 2: encode.
    let mut manifest = BufWriter::new(std::fs::File::create(out_dir.join("relations.tsv"))?);
    for (name, path) in &files {
        let mut out = BufWriter::with_capacity(1 << 22, std::fs::File::create(out_dir.join(format!("{name}.u32")))?);
        let header = BufReader::new(std::fs::File::open(path)?).lines().next().transpose()?.unwrap_or_default();
        let arity = if header.is_empty() { 0 } else { header.split(',').count() };
        let mut rows = 0usize;
        for line in lines(path)? {
            let vs = fields(&line?);
            if vs.len() != arity {
                return Err(format!("{name}: row with {} fields, header {arity}", vs.len()).into());
            }
            if !keep(name, &vs) {
                continue;
            }
            for v in &vs {
                out.write_all(&code[v].to_le_bytes())?;
            }
            rows += 1;
        }
        out.flush()?;
        writeln!(manifest, "{name}\t{arity}\t{rows}")?;
    }
    manifest.flush()?;
    println!("ids\t{n_int}\nstrings\t{}\nrelations\t{}", strs.len(), files.len());
    Ok(())
}
