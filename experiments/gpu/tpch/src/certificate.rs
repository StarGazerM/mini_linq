//! Per-run result certificates (certify/gpu-cert/README.md).
//!
//! Compiled only with the `certificates` feature. A certified run executes
//! each stage's generated `execute` unchanged, then writes what the stage
//! read and published: the stored relations, the host parameters, the
//! answer tuples and the stage's graded Sequence stack. `gpucert check`
//! (certify/gpu-cert) re-evaluates the Sequence meaning on that database with
//! a Rocq-verified evaluator and compares. Nothing here is trusted beyond
//! writing the values the run held: the file format is `gpucert.ml`'s FORMAT.

use crate::manifest::Result;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// One certificate value: an integer, a boolean, `None` or `Some`.
pub trait Value {
    fn write(&self, out: &mut String);
}

macro_rules! integers {
    ($($t:ty),*) => { $(impl Value for $t {
        fn write(&self, out: &mut String) { write!(out, "{self}").unwrap(); }
    })* };
}
integers!(i8, i16, i32, i64, i128, u8, u16, u32, u64, u128, usize, isize);

impl Value for bool {
    fn write(&self, out: &mut String) {
        out.push(if *self { 'T' } else { 'F' });
    }
}

/// Premise StoredCoefficient (certify/theories/RustFragment.v): a date is
/// its epoch-day count.
impl Value for cq_load::Date {
    fn write(&self, out: &mut String) {
        self.days_since_epoch().write(out)
    }
}

/// Premise StoredCoefficient: a decimal is its scaled coefficient.
impl<const S: u32> Value for cq_load::Decimal<S> {
    fn write(&self, out: &mut String) {
        self.scaled().write(out)
    }
}

impl Value for cq_load::StringCode {
    fn write(&self, out: &mut String) {
        self.0.write(out)
    }
}

impl<T: Value> Value for Option<T> {
    fn write(&self, out: &mut String) {
        match self {
            None => out.push('N'),
            Some(value) => {
                out.push('S');
                value.write(out)
            }
        }
    }
}

impl<T: Value + ?Sized> Value for &T {
    fn write(&self, out: &mut String) {
        (**self).write(out)
    }
}

/// One tuple: its components in declared column order.
pub trait Row {
    fn write(&self, out: &mut String);
}

macro_rules! tuples {
    ($(($($name:ident),+))*) => { $(
        #[allow(non_snake_case)]
        impl<$($name: Value),+> Row for ($($name,)+) {
            fn write(&self, out: &mut String) {
                let ($($name,)+) = self;
                let mut first = true;
                $(
                    if !first { out.push(' '); }
                    first = false;
                    $name.write(out);
                )+
                let _ = first;
            }
        }
    )* };
}
tuples! {
    (A) (A, B) (A, B, C) (A, B, C, D) (A, B, C, D, E) (A, B, C, D, E, F)
    (A, B, C, D, E, F, G) (A, B, C, D, E, F, G, H) (A, B, C, D, E, F, G, H, I)
    (A, B, C, D, E, F, G, H, I, J) (A, B, C, D, E, F, G, H, I, J, K)
    (A, B, C, D, E, F, G, H, I, J, K, L) (A, B, C, D, E, F, G, H, I, J, K, L, M)
    (A, B, C, D, E, F, G, H, I, J, K, L, M, N) (A, B, C, D, E, F, G, H, I, J, K, L, M, N, O)
    (A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P)
}

fn rows<R: Row>(out: &mut std::io::BufWriter<std::fs::File>, rows: &[R]) -> Result<()> {
    let mut line = String::new();
    for row in rows {
        line.clear();
        row.write(&mut line);
        line.push('\n');
        out.write_all(line.as_bytes())?;
    }
    Ok(())
}

/// The certificate of one query run: a directory of stage files and its
/// `certificate.txt` index.
pub struct Run {
    directory: PathBuf,
    index: String,
    /// Per stage: GPU `execute` wall time and certificate writing time (ms).
    pub timings: Vec<(f64, f64)>,
}

impl Run {
    pub fn new(directory: &Path) -> Result<Self> {
        std::fs::create_dir_all(directory)?;
        Ok(Self { directory: directory.to_owned(), index: String::new(), timings: Vec::new() })
    }

    /// Start stage `index`'s files with its grade text.
    pub fn stage(&mut self, index: usize, grade: &str) -> Result<Stage> {
        let name = format!("s{index}");
        std::fs::write(self.directory.join(format!("{name}.grade")), grade)?;
        writeln!(self.index, "stage {name}").unwrap();
        let open = |extension: &str| -> Result<_> {
            Ok(std::io::BufWriter::new(std::fs::File::create(
                self.directory.join(format!("{name}.{extension}")),
            )?))
        };
        Ok(Stage { params: open("params")?, db: open("db")?, answers: open("answers")? })
    }

    /// Stage `consumer` read relation `relation` as stage `producer`'s answer,
    /// each nullable column of `presence` as a value lane and a trailing
    /// presence flag (src/nullable.rs `pack`).
    pub fn chain(&mut self, consumer: usize, relation: &str, producer: usize, presence: &[usize]) {
        write!(self.index, "chain s{consumer} {relation} s{producer}").unwrap();
        for column in presence {
            write!(self.index, " {column}").unwrap();
        }
        self.index.push('\n');
    }

    pub fn finish(self) -> Result<Vec<(f64, f64)>> {
        std::fs::write(self.directory.join("certificate.txt"), &self.index)?;
        Ok(self.timings)
    }
}

pub struct Stage {
    params: std::io::BufWriter<std::fs::File>,
    db: std::io::BufWriter<std::fs::File>,
    answers: std::io::BufWriter<std::fs::File>,
}

impl Stage {
    /// A host name the stage's captures and closed operands read.
    pub fn param(&mut self, name: &str, value: &impl Value) -> Result<()> {
        let mut text = String::new();
        value.write(&mut text);
        writeln!(self.params, "{name}\t{text}")?;
        Ok(())
    }

    /// A relation the stage read, under its declared name.
    pub fn relation<R: Row>(&mut self, name: &str, tuples: &[R]) -> Result<()> {
        writeln!(self.db, "relation {name} {}", tuples.len())?;
        rows(&mut self.db, tuples)
    }

    /// The answer tuples the stage published.
    pub fn answers<R: Row>(mut self, tuples: &[R]) -> Result<()> {
        writeln!(self.answers, "answers {}", tuples.len())?;
        rows(&mut self.answers, tuples)?;
        self.params.flush()?;
        self.db.flush()?;
        self.answers.flush()?;
        Ok(())
    }
}
