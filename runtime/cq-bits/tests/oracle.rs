//! `Bits` against its source languages and independent bit-by-bit references.
//! `vectors/ql_bits.csv`: OpenJDK 21 `int` operators (`& | ^ ~ << >>> >>`, CodeQL's
//! evaluator runs on the JVM) on the operands of `ql_bits.ql` (R11Bits-data/ql-probe).
//! `vectors/souffle/*.csv`: Soufflé 2.4 (64-bit word) `shifts.dl`; the interpreter
//! and the compiled program produced identical relations.
use cq_bits::Bits;

fn rows(text: &str, sep: char) -> impl Iterator<Item = Vec<&str>> {
    text.lines().filter(|l| !l.is_empty()).map(move |l| l.split(sep).map(|f| f.trim_matches('"')).collect())
}

#[test]
fn codeql_int_builtins_match_the_evaluator() {
    let mut seen = std::collections::BTreeMap::new();
    for row in rows(include_str!("vectors/ql_bits.csv"), ',').skip(1) {
        let [op, a, b, r] = row[..] else { panic!("{row:?}") };
        let (a, b, r): (i32, i32, i32) = (a.parse().unwrap(), b.parse().unwrap(), r.parse().unwrap());
        let got = match op {
            "bitAnd" => Bits::ql_bit_and(a, b),
            "bitOr" => Bits::ql_bit_or(a, b),
            "bitXor" => Bits::ql_bit_xor(a, b),
            "bitNot" => Bits::ql_bit_not(a),
            "bitShiftLeft" => Bits::ql_bit_shift_left(a, b),
            "bitShiftRight" => Bits::ql_bit_shift_right(a, b),
            "bitShiftRightSigned" => Bits::ql_bit_shift_right_signed(a, b),
            _ => panic!("unknown QL built-in {op}"),
        };
        assert_eq!(got, r, "{op}({a}, {b})");
        *seen.entry(op).or_insert(0) += 1;
    }
    // 10 values; 10 pair partners or 16 shift counts.
    assert_eq!(seen.values().sum::<usize>(), 3 * 100 + 10 + 3 * 160, "{seen:?}");
}

fn souffle(name: &str) -> Vec<Vec<i128>> {
    let text = match name {
        "n_shl" => include_str!("vectors/souffle/n_shl.csv"),
        "n_shr" => include_str!("vectors/souffle/n_shr.csv"),
        "n_shru" => include_str!("vectors/souffle/n_shru.csv"),
        "u_shl" => include_str!("vectors/souffle/u_shl.csv"),
        "u_shr" => include_str!("vectors/souffle/u_shr.csv"),
        "u_shru" => include_str!("vectors/souffle/u_shru.csv"),
        "n_bits" => include_str!("vectors/souffle/n_bits.csv"),
        "u_bits" => include_str!("vectors/souffle/u_bits.csv"),
        "n_logic" => include_str!("vectors/souffle/n_logic.csv"),
        _ => unreachable!(),
    };
    rows(text, '\t').map(|r| r.iter().map(|f| f.parse().unwrap()).collect()).collect()
}

#[test]
fn souffle_functors_match_both_souffle_backends() {
    type N = fn(i64, i64) -> i64;
    type U = fn(u64, u64) -> u64;
    let shifts_n: [(&str, N); 3] = [("n_shl", Bits::souffle_bshl_n), ("n_shr", Bits::souffle_bshr_n),
        ("n_shru", Bits::souffle_bshru_n)];
    let shifts_u: [(&str, U); 3] = [("u_shl", Bits::souffle_bshl_u), ("u_shr", Bits::souffle_bshr_u),
        ("u_shru", Bits::souffle_bshru_u)];
    for (name, f) in shifts_n {
        let v = souffle(name);
        assert_eq!(v.len(), 8 * 13, "{name}");
        for r in v { assert_eq!(f(r[0] as i64, r[1] as i64) as i128, r[2], "{name} {r:?}"); }
    }
    for (name, f) in shifts_u {
        let v = souffle(name);
        assert_eq!(v.len(), 6 * 13, "{name}");
        // The count column is the `number` before `as(c, unsigned)`.
        for r in v { assert_eq!(f(r[0] as u64, r[1] as i64 as u64) as i128, r[2], "{name} {r:?}"); }
    }
    let v = souffle("n_bits");
    assert_eq!(v.len(), 64);
    for r in v {
        let (a, b) = (r[0] as i64, r[1] as i64);
        let got = [Bits::souffle_band_n(a, b), Bits::souffle_bor_n(a, b), Bits::souffle_bxor_n(a, b), Bits::souffle_bnot_n(a)];
        assert_eq!(got.map(i128::from)[..], r[2..], "{r:?}");
    }
    let v = souffle("u_bits");
    assert_eq!(v.len(), 36);
    for r in v {
        let (a, b) = (r[0] as u64, r[1] as u64);
        let got = [Bits::souffle_band_u(a, b), Bits::souffle_bor_u(a, b), Bits::souffle_bxor_u(a, b), Bits::souffle_bnot_u(a)];
        assert_eq!(got.map(i128::from)[..], r[2..], "{r:?}");
    }
    let v = souffle("n_logic");
    assert_eq!(v.len(), 64);
    for r in v {
        let (a, b) = (r[0] as i64, r[1] as i64);
        let got = [Bits::souffle_land_n(a, b), Bits::souffle_lor_n(a, b), Bits::souffle_lxor_n(a, b), Bits::souffle_lnot_n(a)];
        assert_eq!(got.map(i128::from)[..], r[2..], "{r:?}");
        let (a, b) = (a as u64, b as u64);
        let got = [Bits::souffle_land_u(a, b), Bits::souffle_lor_u(a, b), Bits::souffle_lxor_u(a, b), Bits::souffle_lnot_u(a)];
        assert_eq!(got.map(i128::from)[..], r[2..], "unsigned {r:?}");
    }
}

/// Edge values, then a fixed xorshift sequence.
fn values() -> Vec<u64> {
    let mut v = vec![0, 1, 2, 3, 0x80, 0xff, 0x8000_0000, 0x7fff_ffff, 0xffff_ffff, 0x1_0000_0000,
        0x0123_4567_89ab_cdef, 0xfedc_ba98_7654_3210, 1 << 63, u64::MAX >> 1, u64::MAX, u64::MAX - 1];
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..512 { s ^= s << 13; s ^= s >> 7; s ^= s << 17; v.push(s); }
    v
}

fn counts() -> Vec<u32> {
    let mut c: Vec<u32> = (0..=72).collect();
    c.extend([100, 127, 128, 255, 256, 1 << 16, 1 << 31, u32::MAX - 1, u32::MAX]);
    c
}

/// Bit `k` of an infinite extension: zeros, or the sign bit of a `w`-bit value.
fn bit(x: u64, w: u32, k: u64, signed: bool) -> u64 {
    if k < u64::from(w) { (x >> k) & 1 } else if signed { (x >> (w - 1)) & 1 } else { 0 }
}

fn from_bits(w: u32, f: impl Fn(u64) -> u64) -> u64 { (0..u64::from(w)).map(|i| f(i) << i).sum() }

macro_rules! extras_against_reference {
    ($test:ident, $u:ty, $s:ty, $popc:ident, $clz:ident, $ctz:ident, $brev:ident, $bswap:ident, $rotl:ident,
     $rotr:ident, $parity:ident, $extract:ident, $extract_signed:ident, $insert:ident) => {
        #[test]
        fn $test() {
            const W: u32 = <$u>::BITS;
            let values: Vec<$u> = values().into_iter().map(|v| v as $u).collect();
            for &x in &values {
                let x64 = x as u64;
                let ones = (0..W).filter(|&i| (x64 >> i) & 1 == 1).count() as u32;
                assert_eq!(Bits::$popc(x), ones, "{x:#x}");
                assert_eq!(Bits::$parity(x), ones % 2, "{x:#x}");
                assert_eq!(Bits::$clz(x), (0..W).rev().take_while(|&i| (x64 >> i) & 1 == 0).count() as u32);
                assert_eq!(Bits::$ctz(x), (0..W).take_while(|&i| (x64 >> i) & 1 == 0).count() as u32);
                assert_eq!(Bits::$brev(x) as u64, from_bits(W, |i| bit(x64, W, u64::from(W) - 1 - i, false)));
                assert_eq!(Bits::$bswap(x) as u64, from_bits(W, |i| bit(x64, W, (u64::from(W) / 8 - 1 - i / 8) * 8 + i % 8, false)));
                for n in counts() {
                    let r = u64::from(n % W);
                    let w = u64::from(W);
                    assert_eq!(Bits::$rotl(x, n) as u64, from_bits(W, |i| bit(x64, W, (i + w - r) % w, false)), "{x:#x} rotl {n}");
                    assert_eq!(Bits::$rotr(x, n) as u64, from_bits(W, |i| bit(x64, W, (i + r) % w, false)), "{x:#x} rotr {n}");
                }
            }
            for &x in values.iter().take(64) {
                let x64 = x as u64;
                let field = values[values.len() - 1 - (x64 % 97) as usize];
                for pos in counts() {
                    for len in counts() {
                        let (p, l) = (u64::from(pos), u64::from(len));
                        let unsigned = from_bits(W, |i| if i < l { bit(x64, W, p + i, false) } else { 0 });
                        assert_eq!(Bits::$extract(x, pos, len) as u64, unsigned, "extract {x:#x} {pos} {len}");
                        let top = |i: u64| bit(x64, W, p + i.min(l - 1), true);
                        let signed = if len == 0 { 0 } else { from_bits(W, top) };
                        assert_eq!(Bits::$extract_signed(x as $s, pos, len) as $u as u64, signed,
                            "extract_signed {x:#x} {pos} {len}");
                        let f64_ = field as u64;
                        let inserted = from_bits(W, |i| if i >= p && i - p < l { bit(f64_, W, i - p, false) } else { bit(x64, W, i, false) });
                        assert_eq!(Bits::$insert(x, field, pos, len) as u64, inserted, "insert {x:#x} {field:#x} {pos} {len}");
                    }
                }
            }
        }
    };
}

extras_against_reference!(extras32_match_bitwise_reference, u32, i32, popc32, clz32, ctz32, brev32, bswap32,
    rotl32, rotr32, parity32, extract32, extract_signed32, insert32);
extras_against_reference!(extras64_match_bitwise_reference, u64, i64, popc64, clz64, ctz64, brev64, bswap64,
    rotl64, rotr64, parity64, extract64, extract_signed64, insert64);

/// The QL family is total and profile independent, including the counts that
/// a plain Rust `<<` rejects in a debug build.
#[test]
fn ql_shifts_never_panic_on_any_count() {
    for n in [i32::MIN, -33, -32, -1, 32, 33, 64, i32::MAX] {
        assert_eq!(Bits::ql_bit_shift_left(1, n), 1i32.wrapping_shl(n as u32));
        assert_eq!(Bits::ql_bit_shift_right(-1, n), (u32::MAX >> (n & 31)) as i32);
        assert_eq!(Bits::ql_bit_shift_right_signed(i32::MIN, n), i32::MIN >> (n & 31));
    }
}
