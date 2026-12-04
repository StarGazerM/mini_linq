//! Partition routing (backend_ir.tex BE-Partition / BE-KeyPartCanon, the
//! routed provider law): `route_index(k, P) < P` for every key and positive
//! `P`, with the real aHash; `with_disjoint_key_count` sums per-part counts
//! and reports overflow as unknown.

use cq_storage::sharded::route_index;
use cq_storage::Sharded;

#[kani::proof]
fn route_index_in_range() {
    let key: u64 = kani::any();
    let count: usize = kani::any();
    kani::assume(count > 0);
    assert!(route_index(&key, count) < count);
}

#[kani::proof]
fn route_index_in_range_pair() {
    let key: (i64, u32) = kani::any();
    let count: usize = kani::any();
    kani::assume(count > 0);
    assert!(route_index(&key, count) < count);
}

#[kani::proof]
fn disjoint_key_count_overflow_is_unknown() {
    let a: u64 = kani::any();
    let b: u64 = kani::any();
    let c: Option<u64> = kani::any();
    let sharded = Sharded::from_parts(vec![Some(a), Some(b), c])
        .with_disjoint_key_count(|count: &Option<u64>| *count);
    let expected = c.and_then(|c| a.checked_add(b)?.checked_add(c));
    assert_eq!(sharded.stat_keys(), expected);
}
