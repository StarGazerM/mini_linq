mod float_oracle;

use cq_load::QlFloat as F;
use std::collections::{BTreeSet, HashSet};

#[test]
fn java_binary64_vectors() {
    for (id, probe, expected) in float_oracle::cases() {
        assert_eq!(probe.observe(), expected, "probe {id}: {probe:?}");
    }
}

#[test]
fn signed_zero_and_nan_set_identity() {
    let ordered = [F::NEG_INFINITY, F::from_f64(-1.0), F::from_f64(-0.0),
        F::from_f64(0.0), F::from_f64(1.0), F::INFINITY, F::NAN];
    let mut hash = HashSet::from(ordered);
    let mut tree = BTreeSet::from(ordered);
    assert_eq!(hash.len(), ordered.len());
    assert_eq!(tree.iter().copied().collect::<Vec<_>>(), ordered);
    for bits in [0x7ff0_0000_0000_0001, 0x7ff8_0000_0000_ffff, 0xfff0_0000_0000_0001, u64::MAX] {
        let nan = F::from_f64(f64::from_bits(bits));
        assert_eq!(nan.key(), u64::MAX);
        assert_eq!(nan.to_f64().to_bits(), 0x7ff8_0000_0000_0000);
        assert!(!tree.insert(nan));
        assert!(!hash.insert(nan));
    }
    assert_eq!(F::from_key(0), F::NAN);
    assert_eq!(F::from_key(F::INFINITY.key() + 1), F::NAN);
}

#[test]
fn raw_bits_and_truncating_remainder() {
    // Exercise mixed-sign normals, subnormals, and very widely separated
    // exponents. Host `%` is an independent oracle for our device-safe fmod.
    let mut seed = 0xc709_4b9d_4bcf_f125u64;
    let mut next = || {
        seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
        f64::from_bits(seed)
    };
    for _ in 0..4096 {
        let (a, b) = (next(), next());
        let (x, y) = (F::from_f64(a), F::from_f64(b));
        assert_eq!(F::from_key(x.key()), x);
        assert_eq!(F::from_lane(x.lane()), x);
        if !a.is_nan() {
            let raw = a.to_bits();
            assert_eq!(x.to_f64().to_bits(), raw);
            assert_eq!(x.key(), if raw >> 63 != 0 { !raw } else { raw ^ (1 << 63) });
        }
        if !a.is_nan() && !b.is_nan() { assert_eq!(x.cmp(&y), a.total_cmp(&b)); }
        assert_eq!(x % y, F::from_f64(a % b), "{a} % {b}");
    }
}
