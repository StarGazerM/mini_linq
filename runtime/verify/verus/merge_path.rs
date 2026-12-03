// Verus proof: the merge-path co-rank of runtime/cq-storage/src/sorted_run.rs
// and the tiled run merge built on it (`RunRows::merge_with_statistics`).
//
// `merge_path` below is the production function, text for text (checked by
// runtime/verify.sh, which strips the lines marked `// ghost`), instantiated
// at `K = u64`. It only compares keys, so its behaviour on any `K: Ord` input
// is its behaviour on the u64 ranks of those keys: the proof carries over to
// every total order.
//
// Proved for all lengths:
// * `merge_path` returns the unique stable co-rank of its diagonal: the first
//   `diagonal` items of the stable merge (left before equal right) are exactly
//   `left[..a]` and `right[..b]` (`corank`, `lemma_corank_unique`).
// * `tiled_merge`, the production tile loop (TILE-sized diagonals, each tile
//   restarted from `merge_path`, then sequential choices), keeps that co-rank
//   at every step, so tiles stitch into one stable merge; its output is sorted
//   and is the multiset union of both runs.

use vstd::multiset::Multiset;
use vstd::prelude::*;

verus! {

pub open spec fn sorted(s: Seq<u64>) -> bool {
    forall|i: int, j: int| 0 <= i <= j < s.len() ==> s[i] <= s[j]
}

/// `(a, d - a)` is the stable co-rank of diagonal `d`.
pub open spec fn corank(l: Seq<u64>, r: Seq<u64>, d: int, a: int) -> bool {
    &&& 0 <= a <= l.len()
    &&& 0 <= d - a <= r.len()
    &&& (a == 0 || d - a == r.len() || l[a - 1] <= r[d - a])
    &&& (d - a == 0 || a == l.len() || r[d - a - 1] < l[a])
}

/// The binary search predicate: `a` is too small.
pub open spec fn too_small(l: Seq<u64>, r: Seq<u64>, d: int, a: int) -> bool {
    d - a > 0 && a < l.len() && r[d - a - 1] >= l[a]
}

pub proof fn lemma_corank_unique(l: Seq<u64>, r: Seq<u64>, d: int, a1: int, a2: int)
    requires
        sorted(l),
        sorted(r),
        corank(l, r, d, a1),
        corank(l, r, d, a2),
    ensures
        a1 == a2,
{
    if a1 < a2 {
        assert(l[a1] <= l[a2 - 1]);
        assert(r[d - a2] <= r[d - a1 - 1]);
    } else if a2 < a1 {
        assert(l[a2] <= l[a1 - 1]);
        assert(r[d - a1] <= r[d - a2 - 1]);
    }
}

/// The production choice: take the left run's next key unless the left run is
/// exhausted or the right key is strictly smaller.
pub open spec fn take_left(l: Seq<u64>, r: Seq<u64>, a: int, b: int) -> bool {
    b == r.len() || (a < l.len() && l[a] <= r[b])
}

pub proof fn lemma_corank_step(l: Seq<u64>, r: Seq<u64>, d: int, a: int)
    requires
        sorted(l),
        sorted(r),
        corank(l, r, d, a),
        d < l.len() + r.len(),
    ensures
        take_left(l, r, a, d - a) ==> corank(l, r, d + 1, a + 1),
        !take_left(l, r, a, d - a) ==> corank(l, r, d + 1, a),
        // the chosen key is not below any key already chosen
        a > 0 ==> l[a - 1] <= (if take_left(l, r, a, d - a) { l[a] } else { r[d - a] }),
        d - a > 0 ==> r[d - a - 1] <= (if take_left(l, r, a, d - a) { l[a] } else { r[d - a] }),
{
    let b = d - a;
    if take_left(l, r, a, b) {
        assert(a < l.len());
        if b > 0 && a + 1 < l.len() {
            assert(l[a] <= l[a + 1]);
        }
        if a > 0 {
            assert(l[a - 1] <= l[a]);
        }
    } else {
        assert(b < r.len());
        if b > 0 {
            assert(r[b - 1] <= r[b]);
        }
        if a > 0 && b + 1 < r.len() {
            assert(r[b] <= r[b + 1]);
        }
    }
}

/// Stable co-rank of a merge diagonal: left keys precede equal right keys.
fn merge_path(left: &[u64], right: &[u64], diagonal: usize) -> (result: (usize, usize))
    requires
        sorted(left@),
        sorted(right@),
        diagonal <= left.len() + right.len(),
        // Rust slices of a sized key hold at most isize::MAX elements; a
        // zero-sized key has at most one distinct key per run
        left.len() <= isize::MAX,
    ensures
        result.0 + result.1 == diagonal,
        corank(left@, right@, diagonal as int, result.0 as int),
{
    let mut low = diagonal.saturating_sub(right.len());
    let mut high = diagonal.min(left.len());
    let ghost low0 = low as int; // ghost
    let ghost high0 = high as int; // ghost
    while low < high
        invariant // ghost
            low0 <= low <= high <= high0, // ghost
            low0 == if diagonal >= right.len() { diagonal - right.len() } else { 0 }, // ghost
            high0 == if diagonal <= left.len() { diagonal as int } else { left.len() as int }, // ghost
            sorted(left@), // ghost
            sorted(right@), // ghost
            diagonal <= left.len() + right.len(), // ghost
            left.len() <= isize::MAX, // ghost
            low > low0 ==> too_small(left@, right@, diagonal as int, low - 1), // ghost
            !too_small(left@, right@, diagonal as int, high as int), // ghost
        decreases high - low, // ghost
    {
        let a = (low + high) / 2;
        let b = diagonal - a;
        if b > 0 && a < left.len() && right[b - 1] >= left[a] {
            low = a + 1;
        } else {
            high = a;
        }
    }
    proof { // ghost
        let l = left@; // ghost
        let r = right@; // ghost
        let d = diagonal as int; // ghost
        let a = low as int; // ghost
        if a > 0 && d - a < r.len() { // ghost
            assert(a - 1 >= low0); // ghost
            assert(too_small(l, r, d, a - 1)); // ghost
        } // ghost
    } // ghost
    (low, diagonal - low)
}

/// The production tile loop of `RunRows::merge_with_statistics`, over keys:
/// each tile restarts from `merge_path` and then takes sequential choices.
/// (Production then copies the chosen key's item group; the order of groups is
/// the order of keys chosen here.)
fn tiled_merge(left: &[u64], right: &[u64], tile: usize) -> (out: Vec<u64>)
    requires
        sorted(left@),
        sorted(right@),
        tile > 0,
        // both runs are resident: their total plus a tile fits the address space
        left.len() + right.len() + tile <= usize::MAX,
        left.len() <= isize::MAX,
    ensures
        sorted(out@),
        out@.to_multiset() == left@.to_multiset().add(right@.to_multiset()),
{
    broadcast use vstd::seq_lib::group_to_multiset_ensures, vstd::multiset::group_multiset_axioms;

    let total = left.len() + right.len();
    let mut out: Vec<u64> = Vec::new();
    let mut diagonal: usize = 0;
    let ghost mut ga: int = 0;
    assert(left@.subrange(0, 0) =~= Seq::<u64>::empty());
    assert(right@.subrange(0, 0) =~= Seq::<u64>::empty());
    assert(out@ =~= Seq::<u64>::empty());
    assert(Seq::<u64>::empty().to_multiset() =~= Multiset::<u64>::empty());
    assert(Multiset::<u64>::empty().add(Multiset::<u64>::empty()) =~= Multiset::<u64>::empty());
    while diagonal < total
        invariant
            sorted(left@),
            sorted(right@),
            tile > 0,
            total == left.len() + right.len(),
            diagonal <= total,
            out.len() == diagonal,
            sorted(out@),
            left.len() + right.len() + tile <= usize::MAX,
            left.len() <= isize::MAX,
            corank(left@, right@, diagonal as int, ga),
            out@.to_multiset() == left@.subrange(0, ga).to_multiset().add(
                right@.subrange(0, diagonal - ga).to_multiset(),
            ),
            out.len() > 0 ==> (ga > 0 && out@.last() == left@[ga - 1]) || (diagonal - ga > 0
                && out@.last() == right@[diagonal - ga - 1]),
        decreases total - diagonal,
    {
        let (mut a, mut b) = merge_path(left, right, diagonal);
        proof {
            lemma_corank_unique(left@, right@, diagonal as int, a as int, ga);
        }
        let end = if diagonal + tile < total { diagonal + tile } else { total };
        let mut position = diagonal;
        while position < end
            invariant
                sorted(left@),
                sorted(right@),
                total == left.len() + right.len(),
                diagonal <= position <= end <= total,
                out.len() == position,
                a + b == position,
                sorted(out@),
                corank(left@, right@, position as int, a as int),
                out@.to_multiset() == left@.subrange(0, a as int).to_multiset().add(
                    right@.subrange(0, b as int).to_multiset(),
                ),
                out.len() > 0 ==> (a > 0 && out@.last() == left@[a - 1]) || (b > 0
                    && out@.last() == right@[b - 1]),
            decreases end - position,
        {
            proof {
                lemma_corank_step(left@, right@, position as int, a as int);
            }
            let ghost before = out@;
            let ghost lm = left@.subrange(0, a as int).to_multiset();
            let ghost rm = right@.subrange(0, b as int).to_multiset();
            let key = if b == right.len() || (a < left.len() && left[a] <= right[b]) {
                let key = left[a];
                proof {
                    assert(left@.subrange(0, a + 1) =~= left@.subrange(0, a as int).push(key));
                    vstd::seq_lib::to_multiset_build(left@.subrange(0, a as int), key);
                }
                a += 1;
                proof {
                    assert(left@.subrange(0, a as int).to_multiset() =~= lm.insert(key));
                    assert(lm.insert(key).add(rm) =~= lm.add(rm).insert(key));
                }
                key
            } else {
                let key = right[b];
                proof {
                    assert(right@.subrange(0, b + 1) =~= right@.subrange(0, b as int).push(key));
                    vstd::seq_lib::to_multiset_build(right@.subrange(0, b as int), key);
                }
                b += 1;
                proof {
                    assert(right@.subrange(0, b as int).to_multiset() =~= rm.insert(key));
                    assert(lm.add(rm.insert(key)) =~= lm.add(rm).insert(key));
                }
                key
            };
            proof {
                if before.len() > 0 {
                    assert(before.last() <= key);
                }
            }
            out.push(key);
            proof {
                assert(out@ =~= before.push(key));
                vstd::seq_lib::to_multiset_build(before, key);
                assert forall|i: int, j: int| 0 <= i <= j < out@.len() implies out@[i] <= out@[j] by {
                    if j == out@.len() - 1 && i < j {
                        assert(before[i] <= before.last());
                    }
                }
            }
            position += 1;
        }
        proof {
            ga = a as int;
        }
        diagonal = end;
    }
    proof {
        assert(left@.subrange(0, ga) =~= left@);
        assert(right@.subrange(0, total - ga) =~= right@);
    }
    out
}

fn main() {
}

} // verus!
