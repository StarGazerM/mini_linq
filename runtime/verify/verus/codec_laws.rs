// Verus proof: the code-domain laws certify takes as premises
// (certify/theories/Domain.v `exact_law`, `lower_law`, `upper_law`, and the
// `OrderedCodeDomain` law of runtime/cq-storage/src/lib.rs:221-225) hold for
// the dictionary algorithm of io/cq-load/src/intern.rs (`StringDictionary`:
// `lookup`, `rank`, `exact`, `lower`, `upper`), for every dictionary size.
//
// The algorithm only compares values, so it behaves on any finite set of
// strings (the dictionary plus the operands) as on the u64 ranks of those
// strings in byte order; the laws are proved over u64 and carry over.
//
// Trusted here: the documented contracts of `<[T]>::binary_search_by` and
// `<[T]>::partition_point` (the `external_body` functions below call exactly
// them). The Kani harnesses `string_dictionary_laws_*` check the real
// dictionary, std included, at bounded sizes.
//
// Premises, both established by the dictionary's builder (`StringInterner`):
// the values are strictly increasing (`finish` sorts distinct entries), and
// there are at most `u32::MAX` of them (`encode` asserts `next < u32::MAX`),
// so code `u32::MAX` (`StringCode::MAX`) is never a stored value's code.

use vstd::prelude::*;

verus! {

pub open spec fn strictly_sorted(s: Seq<u64>) -> bool {
    forall|i: int, j: int| 0 <= i < j < s.len() ==> s[i] < s[j]
}

/// std: "If the value is found then `Ok` is returned, containing the index of
/// the matching element ... If the value is not found then `Err` is returned".
#[verifier::external_body]
fn binary_search(values: &Vec<u64>, value: u64) -> (r: Result<usize, usize>)
    requires
        strictly_sorted(values@),
    ensures
        match r {
            Ok(i) => i < values.len() && values@[i as int] == value,
            Err(_) => !values@.contains(value),
        },
{
    values.binary_search_by(|candidate| candidate.cmp(&value))
}

/// std: the index of the first element of the second partition, for a slice
/// partitioned by the predicate (`candidate < value` partitions a sorted one).
#[verifier::external_body]
fn partition_point_lt(values: &Vec<u64>, value: u64) -> (r: usize)
    requires
        strictly_sorted(values@),
    ensures
        r <= values.len(),
        forall|i: int| 0 <= i < r ==> values@[i] < value,
        forall|i: int| r <= i < values.len() ==> !(values@[i] < value),
{
    values.partition_point(|candidate| *candidate < value)
}

#[verifier::external_body]
fn partition_point_le(values: &Vec<u64>, value: u64) -> (r: usize)
    requires
        strictly_sorted(values@),
    ensures
        r <= values.len(),
        forall|i: int| 0 <= i < r ==> values@[i] <= value,
        forall|i: int| r <= i < values.len() ==> !(values@[i] <= value),
{
    values.partition_point(|candidate| *candidate <= value)
}

pub const MAX: u32 = u32::MAX;

/// `StringDictionary::lookup`: `binary_search_by(..).ok().map(|index| index as u32)`.
fn lookup(values: &Vec<u64>, value: u64) -> (r: Option<u32>)
    requires
        strictly_sorted(values@),
        values.len() <= u32::MAX,
    ensures
        match r {
            Some(c) => c < values.len() && values@[c as int] == value,
            None => !values@.contains(value),
        },
{
    match binary_search(values, value) {
        Ok(index) => Some(index as u32),
        Err(_) => None,
    }
}

/// `CodeDomain::exact`: `self.lookup(value).map_or(StringCode::MAX, StringCode)`.
fn exact(values: &Vec<u64>, value: u64) -> (r: u32)
    requires
        strictly_sorted(values@),
        values.len() <= u32::MAX,
    ensures
        r == MAX <==> !values@.contains(value),
        r != MAX ==> r < values.len() && values@[r as int] == value,
{
    match lookup(values, value) {
        Some(code) => code,
        None => MAX,
    }
}

/// `OrderedCodeDomain::lower`: `self.rank(|candidate| candidate < value)`.
fn lower(values: &Vec<u64>, value: u64) -> (r: u32)
    requires
        strictly_sorted(values@),
        values.len() <= u32::MAX,
    ensures
        r <= values.len(),
        forall|i: int| 0 <= i < r ==> values@[i] < value,
        forall|i: int| r <= i < values.len() ==> !(values@[i] < value),
{
    partition_point_lt(values, value) as u32
}

/// `OrderedCodeDomain::upper`: `self.rank(|candidate| candidate <= value)`.
fn upper(values: &Vec<u64>, value: u64) -> (r: u32)
    requires
        strictly_sorted(values@),
        values.len() <= u32::MAX,
    ensures
        r <= values.len(),
        forall|i: int| 0 <= i < r ==> values@[i] <= value,
        forall|i: int| r <= i < values.len() ==> !(values@[i] <= value),
{
    partition_point_le(values, value) as u32
}

/// The laws, for a present `x = values[xi]`, a present `y = values[yi]` and
/// any `v`, as certify states them (Domain.v:87-97) and the ordered law.
fn codec_laws(values: &Vec<u64>, xi: usize, yi: usize, v: u64)
    requires
        strictly_sorted(values@),
        values.len() <= u32::MAX,
        xi < values.len(),
        yi < values.len(),
{
    let x = values[xi];
    let y = values[yi];
    let cx = exact(values, x);
    let cy = exact(values, y);
    let cv = exact(values, v);
    let l = lower(values, v);
    let u = upper(values, v);
    proof {
        assert(values@.contains(x));
        assert(values@.contains(y));
        // exact is injective on present values: equal codes index the same entry
        assert(cx as int == xi as int) by {
            if (cx as int) < xi as int {
                assert(values@[cx as int] < values@[xi as int]);
            } else if (cx as int) > xi as int {
                assert(values@[xi as int] < values@[cx as int]);
            }
        }
        assert(cy as int == yi as int) by {
            if (cy as int) < yi as int {
                assert(values@[cy as int] < values@[yi as int]);
            } else if (cy as int) > yi as int {
                assert(values@[yi as int] < values@[cy as int]);
            }
        }
    }
    // exact_law: for a present x and any v, exact x = exact v <-> x = v
    assert((cx == cv) == (x == v));
    // the reserved code is no present value's code
    assert(cx != MAX);
    // lower_law: x < v <-> exact x < lower v
    assert((x < v) == (cx < l));
    // upper_law: x <= v <-> exact x < upper v
    assert((x <= v) == (cx < u));
    // OrderedCodeDomain: x <= y <-> exact x <= exact y
    assert((x <= y) == (cx <= cy)) by {
        if xi < yi {
            assert(values@[xi as int] < values@[yi as int]);
        } else if yi < xi {
            assert(values@[yi as int] < values@[xi as int]);
        }
    }
}

fn main() {
}

} // verus!
