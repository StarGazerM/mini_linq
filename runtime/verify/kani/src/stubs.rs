//! Replacements for the two parts of aHash that Kani cannot use or cannot
//! afford. Neither changes a law under test: every hashed structure here
//! must be exact for every deterministic hash function and every seed.
//!
//! * `RandomState::new` draws its seeds from `getrandom`, which Kani cannot
//!   run. The replacement takes every seed nondeterministically.
//! * `folded_multiply`, aHash's 64x64->128-bit mixing step, makes symbolic
//!   hashing intractable for the SAT back end. The replacement mixes by XOR:
//!   still a deterministic function of the hashed bytes and the seeds, so
//!   equal keys hash equally, while unequal keys may collide (which the
//!   tables must handle anyway). In the routed-provider harness, routing
//!   (`route_index`) is then a different deterministic function of the key,
//!   which is all the routing law uses; `route_index_in_range*` run the real
//!   aHash.

#[allow(dead_code)] // named by `kani::stub` attributes only
pub(crate) fn any_random_state() -> ahash::RandomState {
    ahash::RandomState::with_seeds(kani::any(), kani::any(), kani::any(), kani::any())
}

#[allow(dead_code)] // named by `kani::stub` attributes only
pub(crate) fn xor_mix(s: u64, by: u64) -> u64 {
    s ^ by
}

/// The slices std sorts here hold at most a handful of elements, yet CBMC
/// unrolls every branch of std's ipnsort/driftsort for them. These harnesses
/// sort with a plain insertion sort instead: stable, so it also stands in
/// for std's stable sort. std's sorts are trusted (with the rest of the
/// toolchain); the laws verified are those of the code that calls them.
#[allow(dead_code)] // named by `kani::stub` attributes only
pub(crate) fn insertion_sort<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], is_less: &mut F) {
    for i in 1..v.len() {
        let mut j = i;
        while j > 0 && is_less(&v[j], &v[j - 1]) {
            v.swap(j, j - 1);
            j -= 1;
        }
    }
}

#[allow(dead_code)] // named by `kani::stub` attributes only
pub(crate) fn stable_insertion_sort<T, F: FnMut(&T, &T) -> bool, B>(v: &mut [T], is_less: &mut F) {
    insertion_sort(v, is_less)
}

/// Replaces `cq_load::refine::permuted_excess` in harnesses whose rows are
/// already ordered by the projection: reaching it is a failure.
#[allow(dead_code)] // named by `kani::stub` attributes only
pub(crate) fn unreachable_excess<Row>(
    _: &[Row],
    _: fn(&Row, &Row) -> std::cmp::Ordering,
    _: u128,
) -> Option<usize> {
    assert!(false, "rows ordered by the projection take the in-place scan");
    None
}
