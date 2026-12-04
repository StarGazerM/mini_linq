// Verus proof: the canonical-rows build of runtime/cq-storage/src/dedup.rs
// (`Sorted::next` and `par_sort`: `sort_unstable_by(compare)` then
// `dedup_by(|a, b| compare(a, b) == Equal)`; formal rules PL-Distinct and
// BE-CanonSort) returns a strictly increasing stream with exactly the input's
// support, for inputs of every length. This is certify's BE-CanonUnique
// premise for an executed `canon` (Sequence.v: a distinct build of the same
// support).
//
// Rows are u64 ranks under the comparator: the code only calls `compare`,
// whose `Equal` is relational equality (the Leibniz premise of dedup.rs:3-4),
// so the proof carries over to every pure total order.
//
// Trusted: std's documented contracts of `sort_unstable_by` (the result is a
// sorted permutation) and `dedup_by` ("removes all but the first of
// consecutive elements" that the predicate relates), stated by
// `sort_unstable` and realised by the loop of `dedup`, which keeps an element
// exactly when it differs from the last element kept.

use vstd::prelude::*;

verus! {

pub open spec fn sorted(s: Seq<u64>) -> bool {
    forall|i: int, j: int| 0 <= i <= j < s.len() ==> s[i] <= s[j]
}

pub open spec fn strictly_sorted(s: Seq<u64>) -> bool {
    forall|i: int, j: int| 0 <= i < j < s.len() ==> s[i] < s[j]
}

/// std `sort_unstable_by` with a total order: a sorted permutation.
#[verifier::external_body]
fn sort_unstable(rows: &mut Vec<u64>)
    ensures
        sorted(final(rows)@),
        final(rows)@.to_multiset() == old(rows)@.to_multiset(),
{
    rows.sort_unstable_by(|a, b| a.cmp(b));
}

/// std `dedup_by(|a, b| compare(a, b) == Equal)`: keep each element unless it
/// equals the last element kept.
fn dedup(rows: &Vec<u64>) -> (out: Vec<u64>)
    requires
        sorted(rows@),
    ensures
        strictly_sorted(out@),
        forall|x: u64| out@.contains(x) <==> rows@.contains(x),
{
    let mut out: Vec<u64> = Vec::new();
    let mut i: usize = 0;
    while i < rows.len()
        invariant
            sorted(rows@),
            i <= rows.len(),
            strictly_sorted(out@),
            i > 0 ==> out.len() > 0 && out@.last() == rows@[i - 1],
            i == 0 ==> out.len() == 0,
            forall|x: u64| out@.contains(x) <==> rows@.subrange(0, i as int).contains(x),
        decreases rows.len() - i,
    {
        let row = rows[i];
        let ghost before = out@;
        let ghost prefix = rows@.subrange(0, i as int);
        assert(rows@.subrange(0, i + 1) =~= prefix.push(row));
        assert(forall|x: u64| #[trigger] before.contains(x) <==> prefix.contains(x));
        if out.len() == 0 || out[out.len() - 1] != row {
            proof {
                if i > 0 {
                    assert(rows@[i - 1] <= rows@[i as int]);
                }
            }
            out.push(row);
            proof {
                assert(out@ =~= before.push(row));
                assert forall|x: u64| out@.contains(x) <==> prefix.push(row).contains(x) by {
                    if out@.contains(x) {
                        let k = choose|k: int| 0 <= k < out@.len() && out@[k] == x;
                        if k < before.len() {
                            assert(before[k] == x);
                            assert(before.contains(x));
                            let j = choose|j: int| 0 <= j < prefix.len() && prefix[j] == x;
                            assert(prefix.push(row)[j] == x);
                        } else {
                            assert(prefix.push(row)[prefix.len() as int] == x);
                        }
                    }
                    if prefix.push(row).contains(x) {
                        let k = choose|k: int| 0 <= k < prefix.len() + 1 && prefix.push(row)[k] == x;
                        if k < prefix.len() {
                            assert(prefix[k] == x);
                            assert(prefix.contains(x));
                            assert(before.contains(x));
                            let j = choose|j: int| 0 <= j < before.len() && before[j] == x;
                            assert(out@[j] == x);
                        } else {
                            assert(out@[before.len() as int] == x);
                        }
                    }
                }
                assert forall|a: int, b: int| 0 <= a < b < out@.len() implies out@[a] < out@[b] by {
                    if b == out@.len() - 1 && a < b {
                        assert(before[a] <= before.last());
                    }
                }
            }
        } else {
            proof {
                assert forall|x: u64| out@.contains(x) <==> prefix.push(row).contains(x) by {
                    if prefix.push(row).contains(x) {
                        let k = choose|k: int| 0 <= k < prefix.len() + 1 && prefix.push(row)[k] == x;
                        if k < prefix.len() {
                            assert(prefix[k] == x);
                            assert(prefix.contains(x));
                        } else {
                            assert(out@[out.len() - 1] == x);
                        }
                    }
                    if out@.contains(x) {
                        assert(prefix.contains(x));
                        let j = choose|j: int| 0 <= j < prefix.len() && prefix[j] == x;
                        assert(prefix.push(row)[j] == x);
                    }
                }
            }
        }
        i += 1;
    }
    assert(rows@.subrange(0, rows.len() as int) =~= rows@);
    out
}

/// `dedup::sort` / `par_sort` (dedup.rs:71-120): the canonical build.
fn canon(rows: Vec<u64>) -> (out: Vec<u64>)
    ensures
        strictly_sorted(out@),
        forall|x: u64| out@.contains(x) <==> rows@.contains(x),
{
    broadcast use vstd::seq_lib::group_to_multiset_ensures;

    let mut rows = rows;
    let ghost input = rows@;
    sort_unstable(&mut rows);
    proof {
        assert forall|x: u64| rows@.contains(x) <==> input.contains(x) by {
            assert(rows@.contains(x) <==> rows@.to_multiset().count(x) > 0);
            assert(input.contains(x) <==> input.to_multiset().count(x) > 0);
        }
    }
    dedup(&rows)
}

fn main() {
}

} // verus!
