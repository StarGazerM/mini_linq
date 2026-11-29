//! RangeScout's reduced SimpleRangeAnalysis. Only the public pipeline changes
//! between the CPU and GPU tests; facts, recursive rules and assertions do not.
use cq_datalog::QlFloat;

type Row = (i32, QlFloat);

fn rows(input: &[(i32, f64)]) -> Vec<Row> {
    input.iter().map(|&(e, v)| (e, QlFloat::from_f64(v))).collect()
}

fn assert_rows(label: &str, actual: impl Iterator<Item = Row>, expected: &[Row]) {
    let mut actual: Vec<_> = actual.collect();
    actual.sort_unstable();
    assert_eq!(actual, expected, "{label}");
}

struct Fixture {
    lit: Vec<Row>,
    add: Vec<(i32, i32, i32)>,
    assign: Vec<(i32, i32)>,
    rec: Vec<(i32,)>,
    uses: Vec<(i32, i32)>,
}

macro_rules! check_sra {
    ($($pipeline:tt)*) => {{
        let analyze = |facts: Fixture, lo: &[Row], defs: &[Row], lower: &[Row], upper: &[Row], matches: &[Row]| {
            let Fixture { lit, add, assign, rec, uses } = facts;
            // The reference has a single widening type. Its sorted constants
            // determine disjoint [w, successor) intervals plus one final ray.
            let bounds = [f64::NEG_INFINITY, -65536.0, -32768.0, -256.0, -128.0,
                          -16.0, -8.0, -2.0, -1.0, 0.0, 1.0, 2.0].map(QlFloat::from_f64);
            let next: Vec<_> = bounds.windows(2).map(|w| (w[0], w[1])).collect();
            let last = vec![(*bounds.last().unwrap(),)];
            // Group and publish actual float keys over more than 2^63 ordinals;
            // a 32-bit key domain cannot represent even the gap from -0 to NaN.
            let probes = rows(&[(20, -0.0), (21, 0.0), (22, f64::from_bits(0x7ff8_0000_0000_0071)),
                (23, f64::from_bits(0xfff8_0000_0000_0042)), (24, -1e300), (25, 1e-300),
                (26, 1e300), (27, f64::NEG_INFINITY), (28, f64::INFINITY)]);
            let (l, d, low, high, joined, by_value) = cq_datalog::datalog! {
                $($pipeline)*
                struct SraMini;
                relation Lit(e:i32, f:QlFloat) = (&lit);
                relation Add(e:i32, a:i32, b:i32) = (&add);
                relation Assign(d:i32, e:i32) = (&assign);
                relation Rec(d:i32) = (&rec);
                relation Use(e:i32, d:i32) = (&uses);
                relation NextW(w:QlFloat, successor:QlFloat) = (&next);
                relation LastW(w:QlFloat) = (&last);
                relation Probe(id:i32, key:QlFloat) = (&probes);
                relation Matched(id:i32, value:QlFloat);
                relation Lo(e:i32, f:QlFloat);
                relation Sum(e:i32, x:QlFloat, y:QlFloat, s:QlFloat);
                relation DefLo(d:i32, f:QlFloat);
                relation LowerBound(e:i32, f:QlFloat);
                relation UpperBound(e:i32, f:QlFloat);
                relation FirstProbe(value:QlFloat, id:i32);
                output Lo, DefLo, LowerBound, UpperBound, Matched, FirstProbe;

                Lo(*e, *f) :- Lit(e, f);
                Sum(*e, *x, *y, *x + *y) :- Add(e, a, b), Lo(a, x), Lo(b, y);
                Lo(*e, s.next_down()) :- Sum(e, x, y, s),
                    if (*s - *x > *y + 0.0ql) || (*s - *y > *x + 0.0ql);
                Lo(*e, *s) :- Sum(e, x, y, s),
                    if (*s - *x <= *y + 0.0ql) && (*s - *y <= *x + 0.0ql);
                Lo(*e, *f) :- Use(e, d), DefLo(d, f);
                DefLo(*d, *x) :- Assign(d, e), Lo(e, x), !Rec(d);
                DefLo(*d, *w) :- Assign(d, e), Rec(d), Lo(e, x), NextW(w, successor),
                    if (*w <= *x) && (*x < *successor);
                DefLo(*d, *w) :- Assign(d, e), Rec(d), Lo(e, x), LastW(w), if *w <= *x;
                LowerBound(e, min(f)) :- Lo(e, f);
                UpperBound(e, max(f)) :- Lo(e, f);
                Matched(*id, *value) :- Lit(e, value), Probe(id, value);
                FirstProbe(key, min(id)) :- Probe(id, key);
            };
            assert_rows("Lo", l, lo);
            assert_rows("DefLo", d, defs);
            assert_rows("lowerBound", low, lower);
            assert_rows("upperBound", high, upper);
            assert_rows("float equality join", joined, matches);
            let mut groups: Vec<_> = by_value.collect();
            groups.sort_unstable();
            assert_eq!(groups, [(f64::NEG_INFINITY, 27), (-1e300, 24), (-0.0, 20), (0.0, 21),
                (1e-300, 25), (1e300, 26), (f64::INFINITY, 28), (f64::NAN, 22)]
                .map(|(f, id)| (QlFloat::from_f64(f), id)));
        };

        // Complete rows from need/sra_mini.expected.txt. In particular e=7
        // rounds down one ULP, its use e=8 inherits that value, and e=11 widens.
        let expected = rows(&[(1, 3.0), (2, -0.0), (3, 9007199254740992.0), (4, 1.0),
                              (5, 3.0), (6, 9007199254740992.0), (7, 9007199254740994.0),
                              (8, 9007199254740994.0), (9, 0.1), (10, 0.2), (11, 0.0)]);
        analyze(Fixture {
            lit: rows(&[(1, 3.0), (2, -0.0), (3, 9007199254740992.0), (4, 1.0), (9, 0.1)]),
            add: vec![(5, 1, 2), (6, 3, 4), (7, 5, 6), (10, 9, 9)],
            assign: vec![(100, 7), (101, 10)], rec: vec![(101,)], uses: vec![(8, 100), (11, 101)],
        }, &expected, &rows(&[(100, 9007199254740994.0), (101, 0.0)]), &expected, &expected,
           &rows(&[(20, -0.0)]));

        // Distinguish both zero keys, canonicalize different NaN bit patterns,
        // and order NaN above infinity. Also cover the unbounded widening ray.
        analyze(Fixture {
            lit: rows(&[(1, 0.0), (2, f64::NAN), (2, f64::INFINITY), (1, -0.0),
                        (2, f64::from_bits(0xfff8_0000_0000_0042))]),
            add: vec![], assign: vec![(10, 2)], rec: vec![(10,)], uses: vec![(3, 10)],
        }, &rows(&[(1, -0.0), (1, 0.0), (2, f64::INFINITY), (2, f64::NAN), (3, 2.0)]),
           &rows(&[(10, 2.0)]), &rows(&[(1, -0.0), (2, f64::INFINITY), (3, 2.0)]),
           &rows(&[(1, 0.0), (2, f64::NAN), (3, 2.0)]),
           &rows(&[(20, -0.0), (21, 0.0), (22, f64::NAN), (23, f64::NAN),
               (28, f64::INFINITY)]));
    }};
}

#[test]
fn sra_mini_cpu() {
    check_sra!();
}

#[test]
fn sra_mini_gpu() {
    check_sra! {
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

#[test]
fn wide_float_directory_and_dense_sentinel() -> Result<(), Box<dyn std::error::Error>> {
    use gpu_datalog_runtime::{Buffer, Pool, RadixLayout, RadixRunParams, SortedBatch};
    use cq_gpu_sequence_runtime::{Bounds, dense_key_domain};
    type Layout = RadixLayout<(QlFloat,), (), u64, u64, ()>;
    let keys = [f64::NEG_INFINITY, -1e300, -0.0, 0.0, 1e-300, 1e300, f64::INFINITY, f64::NAN]
        .map(QlFloat::from_f64);
    let min = keys[0].lane();
    let max = keys[7].lane();
    assert!(i128::from(max) - i128::from(min) > i128::from(u64::MAX / 2));
    assert!(dense_key_domain(Bounds::Inclusive { min, max }).is_err());
    let packing = Layout::derive_packing_with_fields(&[(64, true)])?;
    assert!(RadixLayout::<(i64,), (), u64, u64, ()>::derive_packing_with_fields(&[(64, true)]).is_err());
    let words = keys.map(QlFloat::key);
    let pool = Pool::new(0, 0, 0)?;
    // SAFETY: the complete initialized prefix is unique in unsigned radix order.
    let sorted = unsafe { SortedBatch::from_sorted(Buffer::from_host(pool.clone(), &words)?, words.len())? };
    let params = RadixRunParams { ratio: 4, radix_bits: 4, merge_tile_rows: 32, block_threads: 256 };
    let layout = Layout::from_sorted(pool.clone(), packing, params, sorted, 64)?;
    let mut probes = words.to_vec();
    probes.push(QlFloat::from_f64(42.0).key());
    let probes = Buffer::from_host(pool.clone(), &probes)?;
    let found = layout.probe_keys(&pool, &probes, probes.len())?.to_host()?;
    assert_eq!(found.iter().map(|p| p.contains).collect::<Vec<_>>(), [1,1,1,1,1,1,1,1,0]);
    assert_eq!(layout.to_rows()?, keys.map(|k| vec![i128::from(k.lane())]));
    Ok(())
}
