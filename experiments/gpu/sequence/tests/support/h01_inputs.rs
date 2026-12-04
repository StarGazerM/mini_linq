//! Host-side H01 lineitem inputs, exported from `/data/tpch-gpu/sf{scale}/dbgen.duckdb`.
//!
//! The CSV export through DuckDB is pure host work (about 210 s at SF10). Its rows are
//! cached per build under `CARGO_TARGET_TMPDIR`, keyed by the database's path, length
//! and modification time and by the export query, so the device test reads a binary
//! copy. `tests/grouped_h01_inputs.rs` fills the cache without touching the GPU; a
//! missing or stale cache is rebuilt here from the database, never trusted.
use cq_gpu_sequence_runtime::Result;
use std::{
    fs::File,
    io::{BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub type Line = (u32, u32, u32, u32, i64, i64, i32);

const EXPORT: &str = "SET threads=24; SELECT l_orderkey,l_linenumber,unicode(l_returnflag),unicode(l_linestatus),CAST(l_quantity*100 AS BIGINT),CAST(l_extendedprice*100 AS BIGINT),date_diff('day',DATE '1970-01-01',l_shipdate) FROM lineitem;\n";
const MAGIC: &[u8; 8] = b"H01ROWS1";
const WIDTH: usize = 4 * 4 + 8 * 2 + 4;

pub fn duckdb(database: &Path, sql: &str) -> Result<std::process::Child> {
    let mut child = Command::new(std::env::var("DUCKDB").unwrap_or_else(|_| "duckdb".into()))
        .args(["-batch", "-bail", "-csv", "-noheader", "-readonly"])
        .arg(database)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(sql.as_bytes())?;
    Ok(child)
}

pub fn database(scale: u32) -> Result<PathBuf> {
    let database = PathBuf::from(format!("/data/tpch-gpu/sf{scale}/dbgen.duckdb"));
    if !database.is_file() {
        return Err(format!("H01 acceptance requires {}", database.display()).into());
    }
    Ok(database)
}

/// Lineitem rows of `scale`, from the per-build cache when it matches the database.
pub fn rows(scale: u32) -> Result<Vec<Line>> {
    let database = database(scale)?;
    let meta = std::fs::metadata(&database)?;
    let modified = meta.modified()?.duration_since(std::time::UNIX_EPOCH)?;
    let key = format!(
        "{}\n{}\n{}.{}\n{EXPORT}",
        database.display(),
        meta.len(),
        modified.as_secs(),
        modified.subsec_nanos()
    );
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("grouped_h01_sf{scale}.rows"));
    if let Some(rows) = read_cache(&cache, &key)? {
        return Ok(rows);
    }
    let rows = export(&database)?;
    write_cache(&cache, &key, &rows)?;
    Ok(rows)
}

fn export(database: &Path) -> Result<Vec<Line>> {
    let mut loader = duckdb(database, EXPORT)?;
    let mut raw = Vec::<Line>::new();
    let mut reader = BufReader::new(loader.stdout.take().unwrap());
    let mut line = String::new();
    while reader.read_line(&mut line)? != 0 {
        let mut fields = line.trim_end().split(',');
        raw.push((
            fields.next().unwrap().parse()?,
            fields.next().unwrap().parse()?,
            fields.next().unwrap().parse()?,
            fields.next().unwrap().parse()?,
            fields.next().unwrap().parse()?,
            fields.next().unwrap().parse()?,
            fields.next().unwrap().parse()?,
        ));
        line.clear();
    }
    if !loader.wait()?.success() {
        return Err("DuckDB H01 source export failed".into());
    }
    Ok(raw)
}

fn read_cache(path: &Path, key: &str) -> Result<Option<Vec<Line>>> {
    let Ok(file) = File::open(path) else { return Ok(None) };
    let mut reader = BufReader::with_capacity(1 << 22, file);
    let mut word = [0u8; 8];
    reader.read_exact(&mut word)?;
    if &word != MAGIC {
        return Ok(None);
    }
    reader.read_exact(&mut word)?;
    let mut stored = vec![0u8; u64::from_le_bytes(word) as usize];
    reader.read_exact(&mut stored)?;
    if stored != key.as_bytes() {
        return Ok(None);
    }
    reader.read_exact(&mut word)?;
    let count = u64::from_le_bytes(word) as usize;
    let mut rows = Vec::with_capacity(count);
    let mut record = [0u8; WIDTH];
    for _ in 0..count {
        reader.read_exact(&mut record)?;
        let u = |at: usize| u32::from_le_bytes(record[at..at + 4].try_into().unwrap());
        let i = |at: usize| i64::from_le_bytes(record[at..at + 8].try_into().unwrap());
        rows.push((u(0), u(4), u(8), u(12), i(16), i(24), u(32) as i32));
    }
    if reader.read(&mut word)? != 0 {
        return Err(format!("{}: trailing bytes after {count} rows", path.display()).into());
    }
    Ok(Some(rows))
}

fn write_cache(path: &Path, key: &str, rows: &[Line]) -> Result<()> {
    let partial = path.with_extension(format!("rows.{}", std::process::id()));
    let mut writer = BufWriter::with_capacity(1 << 22, File::create(&partial)?);
    writer.write_all(MAGIC)?;
    writer.write_all(&(key.len() as u64).to_le_bytes())?;
    writer.write_all(key.as_bytes())?;
    writer.write_all(&(rows.len() as u64).to_le_bytes())?;
    for &(a, b, c, d, e, f, g) in rows {
        for word in [a, b, c, d] {
            writer.write_all(&word.to_le_bytes())?;
        }
        writer.write_all(&e.to_le_bytes())?;
        writer.write_all(&f.to_le_bytes())?;
        writer.write_all(&g.to_le_bytes())?;
    }
    writer.into_inner().map_err(|error| error.into_error())?.sync_all()?;
    std::fs::rename(&partial, path)?;
    Ok(())
}
