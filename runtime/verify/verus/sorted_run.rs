// Verus proof: the clustered-run invariant of runtime/cq-storage/src/sorted_run.rs
// (`RunRows::from_sorted_pairs`, `RunRows::range`, `SortedRun::slot` on its
// binary-search directory), for inputs of every length.
//
// `build` is `from_sorted_pairs` without its statistics (`MAX_GROUP`) and
// counter lines, with the `for (key, item) in pairs` loop written as an index
// loop and `keys.last() != Some(&key)` spelled out. Keys are u64 ranks: the
// code only compares keys (see merge_path.rs).
//
// Proved: the unique keys are strictly increasing; offsets start at 0, end at
// the item count and strictly increase; and for every query key, the range
// that `range(slot(key))` returns holds exactly the positions whose pair has
// that key, in input order. With the stable sort before it (std's documented
// `sort_by_key` stability, trusted; Kani checks the whole build at bounded
// sizes), `lookup(key)` enumerates exactly the items paired with `key`, with
// multiplicity and in source order: the provider law.
// Capacity: every pushed offset is at most the item count, so the narrow
// `u32` offset carrier, chosen when the item count fits `u32`, never fails
// its `run width` conversion.

use vstd::prelude::*;

verus! {

pub open spec fn key_sorted(p: Seq<(u64, u64)>) -> bool {
    forall|i: int, j: int| 0 <= i <= j < p.len() ==> p[i].0 <= p[j].0
}

pub open spec fn strictly_sorted(s: Seq<u64>) -> bool {
    forall|i: int, j: int| 0 <= i < j < s.len() ==> s[i] < s[j]
}

pub struct Run {
    pub keys: Vec<u64>,
    pub offsets: Vec<usize>,
    pub items: Vec<u64>,
}

/// The run invariant over the pairs it was built from.
#[verifier::opaque]
pub open spec fn run_of(r: Run, p: Seq<(u64, u64)>) -> bool {
    &&& strictly_sorted(r.keys@)
    &&& r.offsets.len() == r.keys.len() + 1
    &&& r.items.len() == p.len()
    &&& r.offsets@[0] == 0
    &&& r.offsets@[r.keys.len() as int] == p.len()
    &&& forall|s: int| #![trigger r.offsets@[s]] 0 <= s < r.keys.len() ==> r.offsets@[s] < r.offsets@[s + 1]
    &&& forall|s: int, q: int| #![trigger r.keys@[s], p[q]]
        0 <= s < r.keys.len() && r.offsets@[s] <= q < r.offsets@[s + 1] ==> p[q].0 == r.keys@[s]
    &&& forall|q: int| 0 <= q < p.len() ==> r.items@[q] == p[q].1
}

fn build(pairs: &Vec<(u64, u64)>) -> (r: Run)
    requires
        key_sorted(pairs@),
    ensures
        run_of(r, pairs@),
{
    let mut keys: Vec<u64> = Vec::new();
    let mut offsets: Vec<usize> = Vec::new();
    let mut items: Vec<u64> = Vec::new();
    let mut index: usize = 0;
    while index < pairs.len()
        invariant
            key_sorted(pairs@),
            index <= pairs.len(),
            items.len() == index,
            offsets.len() == keys.len(),
            strictly_sorted(keys@),
            keys.len() > 0 <==> index > 0,
            keys.len() > 0 ==> offsets@[0] == 0,
            keys.len() > 0 ==> keys@.last() == pairs@[index - 1].0,
            forall|s: int| 0 <= s < offsets.len() ==> offsets@[s] < index,
            forall|s: int| #![trigger offsets@[s]] 0 <= s && s + 1 < offsets.len() ==> offsets@[s] < offsets@[s + 1],
            forall|s: int, q: int| #![trigger keys@[s], pairs@[q]]
                0 <= s && s + 1 < keys.len() && offsets@[s] <= q < offsets@[s + 1] ==> pairs@[q].0
                    == keys@[s],
            keys.len() > 0 ==> forall|q: int|
                offsets@[keys.len() - 1] <= q < index ==> pairs@[q].0 == keys@.last(),
            forall|q: int| 0 <= q < index ==> items@[q] == pairs@[q].1,
        decreases pairs.len() - index,
    {
        let (key, item) = pairs[index];
        if keys.len() == 0 || keys[keys.len() - 1] != key {
            proof {
                if keys.len() > 0 {
                    assert(pairs@[index - 1].0 <= pairs@[index as int].0);
                }
            }
            let ghost before = offsets@;
            keys.push(key);
            offsets.push(items.len());
            proof {
                assert(offsets@ =~= before.push(index));
                assert forall|s: int| #![trigger offsets@[s]] 0 <= s && s + 1 < offsets.len() implies offsets@[s] < offsets@[s + 1] by {
                    if s + 1 < before.len() {
                        assert(before[s] < before[s + 1]);
                    } else {
                        assert(before[s] < index);
                    }
                }
            }
        }
        items.push(item);
        index += 1;
    }
    offsets.push(items.len());
    let r = Run { keys, offsets, items };
    proof {
        reveal(run_of);
    }
    r
}

/// std: `Ok(i)` holds the key; `Err` means the key is absent.
#[verifier::external_body]
fn binary_search(keys: &Vec<u64>, key: u64) -> (r: Result<usize, usize>)
    requires
        strictly_sorted(keys@),
    ensures
        match r {
            Ok(i) => i < keys.len() && keys@[i as int] == key,
            Err(_) => !keys@.contains(key),
        },
{
    keys.binary_search(&key)
}

/// `SortedRun::slot` (binary-search directory) then `RunRows::range`.
fn range(run: &Run, key: u64, pairs: Ghost<Seq<(u64, u64)>>) -> (r: (usize, usize))
    requires
        run_of(*run, pairs@),
    ensures
        r.0 <= r.1 <= run.items.len(),
        forall|q: int| 0 <= q < pairs@.len() ==> (pairs@[q].0 == key <==> r.0 <= q < r.1),
{
    proof {
        reveal(run_of);
    }
    let slot = match binary_search(&run.keys, key) {
        Ok(slot) => Some(slot),
        Err(_) => None,
    };
    match slot {
        Some(slot) => {
            proof {
                lemma_range_of_slot(*run, pairs@, slot as int);
                lemma_shape(*run, pairs@, slot as int);
            }
            (run.offsets[slot], run.offsets[slot + 1])
        },
        None => {
            proof {
                lemma_absent(*run, pairs@, key);
                reveal(run_of);
            }
            (run.items.len(), run.items.len())
        },
    }
}

proof fn lemma_shape(r: Run, p: Seq<(u64, u64)>, slot: int)
    requires
        run_of(r, p),
        0 <= slot < r.keys.len(),
    ensures
        r.offsets.len() == r.keys.len() + 1,
        r.items.len() == p.len(),
        r.offsets@[slot] <= r.offsets@[slot + 1] <= p.len(),
{
    reveal(run_of);
    lemma_offsets_monotone(r, p, slot + 1, r.keys.len() as int);
}

/// A slot's range holds exactly the positions of its key.
proof fn lemma_range_of_slot(r: Run, p: Seq<(u64, u64)>, slot: int)
    requires
        run_of(r, p),
        0 <= slot < r.keys.len(),
    ensures
        forall|q: int|
            0 <= q < p.len() ==> (#[trigger] p[q].0 == r.keys@[slot] <==> r.offsets@[slot] <= q
                < r.offsets@[slot + 1]),
{
    reveal(run_of);
    lemma_slot_of_position(r, p);
    assert forall|q: int| 0 <= q < p.len() implies (#[trigger] p[q].0 == r.keys@[slot] <==> r.offsets@[slot]
        <= q < r.offsets@[slot + 1]) by {
        assert(covered(r, q));
        let t = choose|t: int| in_slot(r, q, t);
        if t < slot {
            lemma_offsets_monotone(r, p, t + 1, slot);
            assert(r.keys@[t] < r.keys@[slot]);
        } else if t > slot {
            lemma_offsets_monotone(r, p, slot + 1, t);
            assert(r.keys@[slot] < r.keys@[t]);
        }
    }
}

/// An absent key has no position.
proof fn lemma_absent(r: Run, p: Seq<(u64, u64)>, key: u64)
    requires
        run_of(r, p),
        !r.keys@.contains(key),
    ensures
        forall|q: int| 0 <= q < p.len() ==> #[trigger] p[q].0 != key,
{
    reveal(run_of);
    lemma_slot_of_position(r, p);
    assert forall|q: int| 0 <= q < p.len() implies #[trigger] p[q].0 != key by {
        assert(covered(r, q));
        let t = choose|t: int| in_slot(r, q, t);
        assert(p[q].0 == r.keys@[t]);
        assert(r.keys@.contains(p[q].0));
    }
}

proof fn lemma_offsets_monotone(r: Run, p: Seq<(u64, u64)>, s: int, t: int)
    requires
        run_of(r, p),
        0 <= s <= t <= r.keys.len(),
    ensures
        r.offsets@[s] <= r.offsets@[t],
    decreases t - s,
{
    reveal(run_of);
    if s < t {
        lemma_offsets_monotone(r, p, s + 1, t);
    }
}

pub open spec fn in_slot(r: Run, q: int, t: int) -> bool {
    0 <= t < r.keys.len() && r.offsets@[t] <= q < r.offsets@[t + 1]
}

pub open spec fn covered(r: Run, q: int) -> bool {
    exists|t: int| #[trigger] in_slot(r, q, t)
}

/// Every position lies in a slot's range.
proof fn lemma_slot_of_position(r: Run, p: Seq<(u64, u64)>)
    requires
        run_of(r, p),
    ensures
        forall|q: int| 0 <= q < p.len() ==> #[trigger] covered(r, q),
{
    reveal(run_of);
    assert forall|q: int| 0 <= q < p.len() implies #[trigger] covered(r, q) by {
        lemma_find_slot(r, p, q, 0);
    }
}

proof fn lemma_find_slot(r: Run, p: Seq<(u64, u64)>, q: int, s: int)
    requires
        run_of(r, p),
        0 <= q < p.len(),
        0 <= s < r.keys.len(),
        r.offsets@[s] <= q,
    ensures
        covered(r, q),
    decreases r.keys.len() - s,
{
    reveal(run_of);
    if q >= r.offsets@[s + 1] {
        if s + 1 == r.keys.len() {
            assert(false);
        } else {
            lemma_find_slot(r, p, q, s + 1);
        }
    } else {
        assert(in_slot(r, q, s));
    }
}

fn main() {
}

} // verus!
