//! Code-domain laws of io/cq-load's `StringDictionary`, the dictionary every
//! interned string column is stored with, called the way A-Domain captures
//! call it: `::cq_storage::domain::{exact, lower, upper}(&(D), &(e))`.
//!
//! certify/theories/Domain.v, for a present `x` and any `v`:
//! - `exact_law`: `exact x = exact v <-> x = v`;
//! - `lower_law`: `x < v <-> exact x < lower v`;
//! - `upper_law`: `x <= v <-> exact x < upper v`.
//! The `OrderedCodeDomain` law (lib.rs:221-225, README "Code domains" finding 1):
//! for present `x`, `y`, `x <= y <-> exact x <= exact y`.
//! The loader half of the `stored` premise: `StringDictionary::encode` returns,
//! for each source value, the dictionary's `exact` code of that value.
//!
//! Bounds: at most 3 source values (with duplicates); every value and operand
//! is any string of at most 2 bytes over `{a, b}`. String order is byte order,
//! so these 7 strings already produce every comparison outcome (equal, less
//! as a proper prefix, less at a differing byte) in every arrangement.

use crate::lengths::per_length;
use cq_load::{StringCode, StringDictionary};
use cq_storage::domain::{exact, lower, upper};

const WORDS: [&str; 7] = ["", "a", "b", "aa", "ab", "ba", "bb"];

fn any_word() -> &'static str {
    let index: u8 = kani::any();
    kani::assume(usize::from(index) < WORDS.len());
    WORDS[usize::from(index)]
}

fn any_index<const N: usize>() -> usize {
    let index: usize = kani::any();
    kani::assume(index < N);
    index
}

fn laws<const N: usize>() {
    let values: [&str; N] = std::array::from_fn(|_| any_word());
    let dictionary = StringDictionary::new(values.iter().copied());

    let x = values[any_index::<N>()];
    let v = any_word();
    let cx = exact(&dictionary, x);
    let cv = exact(&dictionary, v);
    // exact_law (a present x; v present or absent)
    assert_eq!(cx == cv, x == v);
    // an absent value has the reserved code, which no present value has
    assert!(cx != StringCode::MAX);
    if !values.contains(&v) {
        assert_eq!(cv, StringCode::MAX);
    }
    // lower_law and upper_law
    assert_eq!(x < v, cx < lower(&dictionary, v));
    assert_eq!(x <= v, cx < upper(&dictionary, v));
    // OrderedCodeDomain: code order is value order on present values
    let y = values[any_index::<N>()];
    assert_eq!(x <= y, cx <= exact(&dictionary, y));
}

/// An empty dictionary (an unregistered column's domain): no value is present
/// and every operand gets the reserved code.
#[kani::proof]
#[kani::stub(ahash::RandomState::new, crate::stubs::any_random_state)]
#[kani::stub(ahash::operations::folded_multiply, crate::stubs::xor_mix)]
fn string_dictionary_empty() {
    let dictionary = StringDictionary::new(std::iter::empty::<&str>());
    let v = any_word();
    assert_eq!(exact(&dictionary, v), StringCode::MAX);
    assert_eq!(lower(&dictionary, v), StringCode(0));
    assert_eq!(upper(&dictionary, v), StringCode(0));
}

per_length!(
    #[kani::stub(core::slice::sort::unstable::sort, crate::stubs::insertion_sort)]
    #[kani::stub(core::slice::sort::stable::sort, crate::stubs::stable_insertion_sort)]
    #[kani::stub(ahash::RandomState::new, crate::stubs::any_random_state)]
    #[kani::stub(ahash::operations::folded_multiply, crate::stubs::xor_mix)]
    laws { string_dictionary_laws_len1 = 1 @ 8 }
);

/// `stored` (loader half): every row's code is the dictionary's exact code
/// of its source value, independently of row order and duplicates.
fn encode_law<const N: usize>() {
    let values: [&str; N] = std::array::from_fn(|_| any_word());
    let (dictionary, codes) = StringDictionary::encode(values.iter().copied());
    assert_eq!(codes.len(), N);
    for row in 0..N {
        assert_eq!(codes[row], exact(&dictionary, values[row]));
    }
}

per_length!(
    #[kani::stub(core::slice::sort::unstable::sort, crate::stubs::insertion_sort)]
    #[kani::stub(core::slice::sort::stable::sort, crate::stubs::stable_insertion_sort)]
    #[kani::stub(ahash::RandomState::new, crate::stubs::any_random_state)]
    #[kani::stub(ahash::operations::folded_multiply, crate::stubs::xor_mix)]
    encode_law { string_dictionary_encode_is_exact_len1 = 1 @ 8 }
);
