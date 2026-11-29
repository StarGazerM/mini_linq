//! A recursive `datalog!` program calling `cq_datalog::Bits` in heads, a
//! recursive step and filters. Only the pipeline differs between the CPU and
//! GPU tests; both must equal a direct host evaluation of the same functions.
//! (The functions' QL/Soufflé semantics are checked in `runtime/cq-bits`.)
use cq_datalog::Bits;
use std::collections::BTreeSet;

type Ql = (i32, i32, i32, i32, i32);
type Sf = (i64, i64, i64, i64, i64, i64);
type Wide = (u32, u32, u32, u32, u32, u32, u32, i32, u32, u64);

const SEEDS: [u32; 2] = [1, 0x80];
const MASKS: [u32; 2] = [0x5, 0x30];
const QA: [i32; 7] = [0, 1, -1, -8, i32::MIN, i32::MAX, 0x1234_5678];
const QN: [i32; 7] = [0, 1, 31, 32, 33, -1, -33];
const SA: [i64; 6] = [0, 1, -1, -8, i64::MIN, 0x0123_4567_89ab_cdef];
const SN: [i64; 7] = [0, 1, 63, 64, 65, -1, -65];

fn step(x: u32, m: u32) -> u32 { Bits::extract32(Bits::rotl32(x, 3) ^ m, 0, 12) }

fn expected() -> (Vec<u32>, Vec<Ql>, Vec<Sf>, Vec<Wide>) {
    let mut reach: BTreeSet<u32> = SEEDS.into();
    loop {
        let next: BTreeSet<u32> = reach.iter().flat_map(|&x| MASKS.map(|m| step(x, m))).collect();
        if next.is_subset(&reach) { break; }
        reach.extend(next);
    }
    let ql: Vec<Ql> = QA.iter().flat_map(|&a| QN.map(|n| (a, n, Bits::ql_bit_shift_left(a, n),
        Bits::ql_bit_shift_right(a, n), Bits::ql_bit_shift_right_signed(a, n)))).collect();
    let sf: Vec<Sf> = SA.iter().flat_map(|&a| SN.map(|n| (a, n, Bits::souffle_bshl_n(a, n), Bits::souffle_bshr_n(a, n),
        Bits::souffle_bshru_n(a, n), Bits::souffle_bxor_n(Bits::souffle_bnot_n(a), n)))).collect();
    let wide: Vec<Wide> = reach.iter().filter(|&&x| Bits::popc32(x) % 2 == 1).map(|&x| (x, Bits::popc32(x), Bits::clz32(x),
        Bits::ctz32(x), Bits::brev32(x), Bits::bswap32(x), Bits::insert32(x, 0xff, 4, 8),
        Bits::extract_signed32(x as i32, 2, 5), Bits::parity64(x as u64), Bits::rotr64(x as u64, 13))).collect();
    let mut out = (reach.into_iter().collect::<Vec<_>>(), ql, sf, wide);
    out.1.sort_unstable(); out.2.sort_unstable(); out.3.sort_unstable();
    out
}

fn sorted<T: Ord>(rows: impl Iterator<Item = T>) -> Vec<T> {
    let mut rows: Vec<T> = rows.collect();
    rows.sort_unstable();
    rows
}

macro_rules! check_bits {
    ($($pipeline:tt)*) => {{
        let seed: Vec<(u32,)> = SEEDS.map(|x| (x,)).into();
        let mask: Vec<(u32,)> = MASKS.map(|x| (x,)).into();
        let qa: Vec<(i32,)> = QA.map(|x| (x,)).into();
        let qn: Vec<(i32,)> = QN.map(|x| (x,)).into();
        let sa: Vec<(i64,)> = SA.map(|x| (x,)).into();
        let sn: Vec<(i64,)> = SN.map(|x| (x,)).into();
        let (reach, ql, sf, wide) = cq_datalog::datalog! {
            $($pipeline)*
            struct BitsProgram;
            relation Seed(x: u32) = (&seed);
            relation Mask(m: u32) = (&mask);
            relation QA(a: i32) = (&qa);
            relation QN(n: i32) = (&qn);
            relation SA(a: i64) = (&sa);
            relation SN(n: i64) = (&sn);
            relation Reach(x: u32);
            relation Ql(a: i32, n: i32, shl: i32, shr: i32, sar: i32);
            relation Sf(a: i64, n: i64, shl: i64, shr: i64, shru: i64, flip: i64);
            relation Wide(x: u32, popc: u32, clz: u32, ctz: u32, rev: u32, swap: u32, put: u32, field: i32,
                parity: u32, rot: u64);
            output Reach, Ql, Sf, Wide;

            Reach(*x) :- Seed(x);
            Reach(cq_datalog::Bits::extract32(cq_datalog::Bits::rotl32(*x, 3) ^ *m, 0, 12)) :- Reach(x), Mask(m);
            Ql(*a, *n, cq_datalog::Bits::ql_bit_shift_left(*a, *n), cq_datalog::Bits::ql_bit_shift_right(*a, *n),
                cq_datalog::Bits::ql_bit_shift_right_signed(*a, *n)) :- QA(a), QN(n);
            Sf(*a, *n, cq_datalog::Bits::souffle_bshl_n(*a, *n), cq_datalog::Bits::souffle_bshr_n(*a, *n),
                cq_datalog::Bits::souffle_bshru_n(*a, *n),
                cq_datalog::Bits::souffle_bxor_n(cq_datalog::Bits::souffle_bnot_n(*a), *n)) :- SA(a), SN(n);
            Wide(*x, cq_datalog::Bits::popc32(*x), cq_datalog::Bits::clz32(*x), cq_datalog::Bits::ctz32(*x),
                cq_datalog::Bits::brev32(*x), cq_datalog::Bits::bswap32(*x), cq_datalog::Bits::insert32(*x, 0xff, 4, 8),
                cq_datalog::Bits::extract_signed32(*x as i32, 2, 5), cq_datalog::Bits::parity64(*x as u64),
                cq_datalog::Bits::rotr64(*x as u64, 13)) :-
                Reach(x), if cq_datalog::Bits::popc32(*x) % 2 == 1;
        };
        let (r, q, s, w) = expected();
        assert!(r.len() > SEEDS.len() && !w.is_empty());
        assert_eq!(sorted(reach.map(|(x,)| x)), r, "Reach");
        assert_eq!(sorted(ql), q, "Ql");
        assert_eq!(sorted(sf), s, "Sf");
        assert_eq!(sorted(wide), w, "Wide");
    }};
}

#[test]
fn bits_program_cpu() {
    check_bits!();
}

#[test]
fn bits_program_gpu() {
    check_bits! {
        pipeline {
            incremental = ::cq_datalog::passes::incremental(driver(delta_first););
            storage_rewrites = [::cq_gpu_datalog::device_storage];
            cq = pipeline {
                physical = [::cq_gpu_sequence::capture_constants];
                structures = [::cq_gpu_datalog::bind_inputs, ::cq_gpu_sequence::bind_runs];
                sequence = ::mini_linq::passes::sequence;
                stage = ::cq_gpu_sequence::stage;
                decompose = [::cq_gpu_sequence::decompose];
                grade = ::cq_gpu_sequence::machine_grade;
                print = ::cq_gpu_sequence::translate_arena;
            };
            terminals = [::cq_gpu_sequence::translate_arena => batch];
            round = [::cq_gpu_datalog::bind_round(binding = 5)];
            print = ::cq_gpu_datalog::print_rounds;
        }
    }
}
