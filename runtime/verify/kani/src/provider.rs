//! The provider law (ir_structures.tex:736-740; certify README "Structures and
//! Sequence"): `lookup(k)` enumerates exactly the items paired with `k`, in
//! source order, and `contains(k)` holds exactly for the supplied keys.
//! Bounded to the lengths that CBMC finishes (one pair or key): `SortedRun`
//! (binary-search directory, also the `RangeCursor` read), `DenseMembership`
//! and `AdaptiveMembership` at the recorded budget `B = 16777216`, and the
//! default `HashSet`; and BE-Code for the `Dense` sequence codec (lengths up
//! to 4). The unbounded run invariant is Verus `sorted_run.rs`.

use crate::lengths::{has, per_length, same};
use cq_storage::sequence::{Dense, RangeCursor, SequenceCodec};
use cq_storage::{
    AdaptiveMembership, Build, DenseMembership, ExactMembership, IndexRead, KeyCodec, NoDense,
    SortedRun,
};

/// Items paired with `key`, in source order.
fn bucket<K: PartialEq, V: Copy>(pairs: &[(K, V)], key: &K) -> Vec<V> {
    pairs.iter().filter(|(k, _)| k == key).map(|&(_, v)| v).collect()
}

fn sorted_run_law<K, C>(pairs: &[(K, u8)], query: K)
where
    K: Ord + Copy,
    C: KeyCodec<K> + Default,
{
    let run = SortedRun::<K, u8, C>::from_pairs(pairs.iter().copied(), C::default());
    let expected = bucket(pairs, &query);
    assert!(same(&(&run).lookup(&query).collect::<Vec<_>>(), &expected));
    assert_eq!(run.contains(&query), !expected.is_empty());
    // RangeCursor: the range read is the bucket read
    let (begin, end) = RangeCursor::range(&run, &query);
    assert!(same(&RangeCursor::items(&run)[begin..end], &expected));
    // The directory holds each distinct key once, in increasing order.
    let keys: Vec<K> = run.keys().copied().collect();
    assert!(keys.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(pairs.iter().all(|(k, _)| has(&keys, k)));
    assert_eq!(run.items().len(), pairs.len());
}

fn binary_search_law<const N: usize>() {
    let pairs: [(u8, u8); N] = kani::any();
    sorted_run_law::<u8, NoDense>(&pairs, kani::any());
}

per_length!(
    #[kani::stub(core::slice::sort::unstable::sort, crate::stubs::insertion_sort)]
    #[kani::stub(core::slice::sort::stable::sort, crate::stubs::stable_insertion_sort)]
    binary_search_law { sorted_run_binary_search_len1 = 1 @ 4 }
);

fn membership_law<M: ExactMembership<i64>, const N: usize>(build: fn(&[(i64, ())]) -> M) {
    let keys: [i64; N] = kani::any();
    let pairs = keys.map(|k| (k, ()));
    let set = build(&pairs);
    let query: i64 = kani::any();
    assert_eq!(set.contains(&query), has(&keys, &query));
}

fn dense<const N: usize>() {
    membership_law::<_, N>(|pairs| DenseMembership::<i64, 16777216>::build(pairs.iter().copied()));
}

fn adaptive<const N: usize>() {
    membership_law::<_, N>(|pairs| AdaptiveMembership::<i64, 16777216>::build(pairs.iter().copied()));
}

fn hash_set<const N: usize>() {
    membership_law::<_, N>(|pairs| cq_storage::HashSet::<i64>::build(pairs.iter().copied()));
}

// `dense_membership`, the recorded one-column membership token, at its
// recorded budget: bitmap form when the span fits 2^24 bits, hash otherwise.
per_length!(
    #[kani::stub(core::slice::sort::unstable::sort, crate::stubs::insertion_sort)]
    #[kani::stub(core::slice::sort::stable::sort, crate::stubs::stable_insertion_sort)]
    #[kani::stub(ahash::RandomState::new, crate::stubs::any_random_state)]
    #[kani::stub(ahash::operations::folded_multiply, crate::stubs::xor_mix)]
    dense { dense_membership_exact_len1 = 1 @ 8 }
);

// `adaptive_membership`, the recorded wider-key membership token.
per_length!(
    #[kani::stub(core::slice::sort::unstable::sort, crate::stubs::insertion_sort)]
    #[kani::stub(core::slice::sort::stable::sort, crate::stubs::stable_insertion_sort)]
    #[kani::stub(ahash::RandomState::new, crate::stubs::any_random_state)]
    #[kani::stub(ahash::operations::folded_multiply, crate::stubs::xor_mix)]
    adaptive { adaptive_membership_exact_len1 = 1 @ 8 }
);

// The default `::cq_storage::HashSet<_>` membership.
per_length!(
    #[kani::stub(core::slice::sort::unstable::sort, crate::stubs::insertion_sort)]
    #[kani::stub(core::slice::sort::stable::sort, crate::stubs::stable_insertion_sort)]
    #[kani::stub(ahash::RandomState::new, crate::stubs::any_random_state)]
    #[kani::stub(ahash::operations::folded_multiply, crate::stubs::xor_mix)]
    hash_set { hash_set_membership_exact_len1 = 1 @ 8 }
);

/// BE-Code for the `Dense` sequence codec: `decode(encode(v)) = v` on the
/// domain, `encode` is `None` exactly outside it, and it is monotone.
fn dense_codec_law<const N: usize>() {
    let values: [u8; N] = kani::any();
    let codec = Dense::new(values);
    let v: u8 = kani::any();
    match codec.encode(&v) {
        Some(code) => {
            assert!(has(&values, &v));
            assert_eq!(codec.decode(code), v);
        }
        None => {
            assert!(!has(&values, &v));
        }
    }
    let w: u8 = kani::any();
    if let (Some(a), Some(b)) = (codec.encode(&v), codec.encode(&w)) {
        assert_eq!(v <= w, a <= b);
    }
}

per_length!(
    #[kani::stub(core::slice::sort::unstable::sort, crate::stubs::insertion_sort)]
    #[kani::stub(core::slice::sort::stable::sort, crate::stubs::stable_insertion_sort)]
    dense_codec_law { sequence_dense_codec_len1 = 1 @ 4, sequence_dense_codec_len2 = 2 @ 4, sequence_dense_codec_len4 = 4 @ 6 }
);
