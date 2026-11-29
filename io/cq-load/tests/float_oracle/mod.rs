//! One operation dispatch, one immutable oracle for the CPU and real CUDA tests.
//! Expected results are Java binary64 bits (not Rust-computed expectations).
use cq_load::{Load, QlFloat as F};

macro_rules! ops {
    ($($op:ident),+) => {
        #[derive(Clone, Copy, Debug)]
        #[repr(u64)]
        pub enum Op { $($op),+ }
        impl Op {
            fn parse(s: &str) -> Self {
                match s { $(stringify!($op) => Self::$op,)+ _ => panic!("unknown oracle op {s}") }
            }
        }
    }
}
ops!(Maximum, Minimum, Add, SumGt, NextDown, NextUp, SameNextUp, Floor, Ceil, Pow2,
    PowGtZero, Div, Rem, SameDiv, Abs, PowTimesEq, ResidualGtZero, Sub, Mul, MulThenAdd,
    ToLong, FromLong, Neg, FromBits, Equal, Value);

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Probe {
    pub op: Op,
    pub a: F,
    pub b: F,
    pub c: F,
    n: i64,
}

impl Probe {
    // Device-reachable. Read inputs through a typed carrier; return observed
    // IEEE bits so signs, subnormals, and NaN canonicalization cannot be hidden.
    #[inline]
    pub fn observe(self) -> u64 {
        use Op::*;
        let Self { op, a, b, c, n } = self;
        let result = match op {
            Maximum => a.maximum(b), Minimum => a.minimum(b), Add => a + b,
            SumGt => return ((a + b) > c) as u64,
            NextDown => a.next_down(), NextUp => a.next_up(),
            SameNextUp => return (a.next_up() == b.next_up()) as u64,
            Floor => a.floor(), Ceil => a.ceil(), Pow2 => F::pow2(n),
            PowGtZero => return (F::pow2(n) > F::from_f64(0.0)) as u64,
            Div => a / b, Rem => a % b, SameDiv => return (a == b / c) as u64,
            Abs => a.abs(), PowTimesEq => return (F::pow2(n) * a == b) as u64,
            ResidualGtZero => return ((a + b) - c > F::from_f64(0.0)) as u64,
            Sub => a - b, Mul => a * b, MulThenAdd => a * b + c,
            ToLong => return a.to_long() as u64, FromLong => F::from_long(n),
            Neg => -a, FromBits => F::from_f64(f64::from_bits(n as u64)),
            Equal => return (a == b) as u64, Value => a,
        };
        result.to_f64().to_bits()
    }
}

fn scalar(s: &str) -> F {
    if let Some(text) = s.strip_prefix(':') { F::load(text).unwrap() }
    else { F::from_f64(f64::from_bits(u64::from_str_radix(s, 16).unwrap())) }
}

pub fn cases() -> Vec<(&'static str, Probe, u64)> {
    include_str!("probes.tsv").lines().skip(1).filter_map(|line| {
        let mut fields = line.split('\t');
        let id = fields.next().unwrap();
        let op = fields.next().unwrap();
        let a = fields.next().unwrap();
        let b = scalar(fields.next().unwrap());
        let c = scalar(fields.next().unwrap());
        let n = fields.next().unwrap().parse().unwrap();
        let expected = u64::from_str_radix(fields.next().unwrap(), 16).unwrap();
        assert!(fields.next().is_none());
        if op == "Invalid" {
            // Parsing is a host ingestion boundary. An invalid string contributes
            // no float row: in particular, do not send a synthetic NaN to a GPU.
            assert!(F::load(a.strip_prefix(':').unwrap()).is_err(), "probe {id}");
            return None;
        }
        Some((id, Probe { op: Op::parse(op), a: scalar(a), b, c, n }, expected))
    }).collect()
}
