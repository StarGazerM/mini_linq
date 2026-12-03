//! Scan predicates (ir_structures.tex RT-Translate and block pruning):
//! a block-relative test holds of a code exactly when the logical predicate
//! holds of its ordinal `base + code`, for every width, base, point, window
//! (open endpoints at the ordinal extremes included) and membership; and
//! block classification is sound: `Disqualified` blocks hold no match and
//! `Qualified` blocks hold only matches. Also `intersect_lower`/`upper`
//! (lib.rs): the intersection of two bounds admits exactly the values both
//! admit.

use cq_storage::scan::{BlockHeader, Classification, CodecId, MinMax, Predicate, Width};
use cq_storage::{intersect_lower, intersect_upper};
use std::ops::{Bound, RangeBounds};

fn any_bound() -> Bound<u64> {
    match kani::any::<u8>() % 3 {
        0 => Bound::Included(kani::any()),
        1 => Bound::Excluded(kani::any()),
        _ => Bound::Unbounded,
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Point,
    Window,
    Membership,
}

fn any_predicate(kind: Kind) -> Predicate {
    match kind {
        Kind::Point => Predicate::Point(kani::any()),
        Kind::Window => Predicate::Window {
            lo: any_bound(),
            hi: any_bound(),
        },
        // Concrete lengths: CBMC handles a symbolic-length key vector badly.
        Kind::Membership => Predicate::Membership(match kani::any::<u8>() % 3 {
            0 => vec![],
            1 => vec![kani::any()],
            _ => vec![kani::any(), kani::any()],
        }),
    }
}

/// The logical predicate on an ordinal, from the bounds' own meaning.
fn holds(predicate: &Predicate, ordinal: u64) -> bool {
    match predicate {
        Predicate::Point(c) => ordinal == *c,
        Predicate::Window { lo, hi } => (*lo, *hi).contains(&ordinal),
        Predicate::Membership(keys) => keys.contains(&ordinal),
    }
}

fn any_width() -> (Width, u64) {
    match kani::any::<u8>() % 5 {
        0 => (Width::W0, 0),
        1 => (Width::W8, u64::from(u8::MAX)),
        2 => (Width::W16, u64::from(u16::MAX)),
        3 => (Width::W32, u64::from(u32::MAX)),
        _ => (Width::W64, u64::MAX),
    }
}

fn translate_law(kind: Kind) {
    let predicate = any_predicate(kind);
    let (width, max) = any_width();
    let header = BlockHeader {
        offset: kani::any(),
        base: kani::any(),
        rows: kani::any(),
        width,
        codec: CodecId::For,
        reserved: [0; 2],
    };
    let code: u64 = kani::any();
    kani::assume(code <= max);
    // a stored code is the offset of a representable ordinal
    let Some(ordinal) = header.base.checked_add(code) else {
        return;
    };
    assert_eq!(predicate.matches(ordinal), holds(&predicate, ordinal));
    assert_eq!(predicate.translate(&header).matches(code), holds(&predicate, ordinal));
}

fn classify_law(kind: Kind) {
    let predicate = any_predicate(kind);
    let lo: u64 = kani::any();
    let hi: u64 = kani::any();
    kani::assume(lo <= hi);
    let ordinal: u64 = kani::any();
    kani::assume(lo <= ordinal && ordinal <= hi);
    match predicate.classify(MinMax { lo, hi }) {
        Classification::Disqualified => {
            assert!(!holds(&predicate, ordinal));
        }
        Classification::Qualified => {
            assert!(holds(&predicate, ordinal));
        }
        _ => {}
    }
}

macro_rules! scan_harnesses {
    ($($translate:ident, $classify:ident: $kind:expr;)*) => {$(
        #[kani::proof]
        #[kani::unwind(3)]
        fn $translate() {
            translate_law($kind);
        }

        #[kani::proof]
        #[kani::unwind(3)]
        fn $classify() {
            classify_law($kind);
        }
    )*};
}

scan_harnesses! {
    scan_translate_point, scan_classify_point: Kind::Point;
    scan_translate_window, scan_classify_window: Kind::Window;
    scan_translate_membership, scan_classify_membership: Kind::Membership;
}

fn admits_lower(bound: Bound<i8>, value: i8) -> bool {
    (bound, Bound::Unbounded).contains(&value)
}

fn admits_upper(bound: Bound<i8>, value: i8) -> bool {
    (Bound::Unbounded, bound).contains(&value)
}

fn any_small_bound() -> Bound<i8> {
    match kani::any::<u8>() % 3 {
        0 => Bound::Included(kani::any()),
        1 => Bound::Excluded(kani::any()),
        _ => Bound::Unbounded,
    }
}

#[kani::proof]
fn intersect_bounds_exact() {
    let a = any_small_bound();
    let b = any_small_bound();
    let value: i8 = kani::any();
    assert_eq!(
        admits_lower(intersect_lower(a, b), value),
        admits_lower(a, value) && admits_lower(b, value)
    );
    assert_eq!(
        admits_upper(intersect_upper(a, b), value),
        admits_upper(a, value) && admits_upper(b, value)
    );
}
