//! Physical bounded reads (PH-Bounded, PH-Witness) on the pull and Rayon
//! task printers, against independently computed answers.

macro_rules! both {
    ($check:ident; $($query:tt)*) => {{
        let pull: Vec<_> = mini_linq::compile! {
            pipeline {
                sequence = ::mini_linq::passes::sequence;
                grade = ::mini_linq::passes::sequential;
                print = ::mini_linq::passes::translate_pull;
            }
            $($query)*
        }
        .collect();
        $check(pull, "pull");
        let tasks: Vec<_> = mini_linq::compile! {
            pipeline {
                decompose = [::cq_sequence_tasks_macros::plan];
                grade = ::cq_sequence_tasks_macros::tasks;
                print = ::cq_sequence_tasks_macros::translate_tasks;
            }
            $($query)*
        }
        .collect();
        $check(tasks, "rayon");
    }};
}

/// Answers are sets: the facade owns the final canonical boundary.
fn sorted<T: Ord>(mut rows: Vec<T>) -> Vec<T> {
    rows.sort();
    rows.dedup();
    rows
}

/// Each parent has duplicate witnesses, a parent whose bounds are met only
/// by different rows (never by one row), and keys with no interval at all.
const PARENTS: [(i32, i32); 6] = [(1, 5), (1, 9), (2, 3), (2, 6), (3, 7), (4, 1)];
const INTERVALS: [(i32, i32, i32); 8] = [
    (1, 1, 4),
    (1, 6, 8),
    (1, 8, 12),
    (1, 8, 12),
    (2, 3, 4),
    (2, 1, 9),
    (2, 1, 9),
    (3, 7, 7),
];

#[test]
fn keyed_membership_tests_one_candidate_and_yields_each_parent_once() {
    let parents = PARENTS;
    let intervals = INTERVALS;
    // A parent qualifies only through a single row meeting both bounds.
    let expected: Vec<(i32, i32)> = sorted(
        parents
            .iter()
            .filter(|(k, p)| intervals.iter().any(|(j, s, e)| j == k && s <= p && e > p))
            .copied()
            .collect(),
    );
    assert_eq!(expected, [(1, 9), (2, 3), (2, 6)]);
    let check = |rows: Vec<(&i32, &i32)>, target: &str| {
        let rows = sorted(rows.into_iter().map(|(k, p)| (*k, *p)).collect());
        assert_eq!(rows, expected, "{target}");
    };
    both!(check;
        struct KeyedStab;
        relation P(k:i32,p:i32) = (parents);
        relation I(k:i32,s:i32,e:i32) = (intervals);
        answer(k,p) :- P(k,p), I(k,s,e), where s <= p, where e > p;
    );
}

#[test]
fn keyless_membership_stops_at_a_whole_witness() {
    // p = 13 meets `s <= p` on every row and `e > p` on none.
    let parents = [(0, 0), (1, 5), (2, 13), (3, 7)];
    let intervals = INTERVALS;
    let expected: Vec<(i32, i32)> = sorted(
        parents
            .iter()
            .filter(|(_, p)| intervals.iter().any(|(_, s, e)| s <= p && e > p))
            .copied()
            .collect(),
    );
    assert_eq!(expected, [(1, 5), (3, 7)]);
    let check = |rows: Vec<(&i32, &i32)>, target: &str| {
        let rows = sorted(rows.into_iter().map(|(k, p)| (*k, *p)).collect());
        assert_eq!(rows, expected, "{target}");
    };
    both!(check;
        struct Stab;
        relation P(k:i32,p:i32) = (parents);
        relation I(j:i32,s:i32,e:i32) = (intervals);
        answer(k,p) :- P(k,p), I(_,s,e), where s <= p, where e > p;
    );
}

#[test]
fn closed_membership_is_one_whole_witness_for_the_unit_parent() {
    let parents = PARENTS;
    let intervals = INTERVALS;
    // 12 meets `s <= point` on every row and `e > point` on none.
    for point in [3, 12, 0] {
        let hit = intervals.iter().any(|(_, s, e)| *s <= point && *e > point);
        let expected: Vec<i32> =
            if hit { sorted(parents.iter().map(|(k, _)| *k).collect()) } else { Vec::new() };
        let check = |rows: Vec<(&i32,)>, target: &str| {
            let rows = sorted(rows.into_iter().map(|(k,)| *k).collect());
            assert_eq!(rows, expected, "{target} at {point}");
        };
        both!(check;
            struct Closed;
            relation P(k:i32,p:i32) = (parents);
            relation I(j:i32,s:i32,e:i32) = (intervals);
            answer(k) :- P(k,_), I(_,s,e), where s <= point, where e > point;
        );
    }
}

#[test]
fn keyed_band_payload_keeps_every_witness() {
    let bands: Vec<(i32, i32, i32)> = PARENTS.iter().map(|&(k, p)| (k, p - 4, p)).collect();
    let intervals = INTERVALS;
    // Inclusive lower and strict upper edges, both taken from the parent row.
    let expected: Vec<(i32, i32, i32, i32)> = sorted(
        bands
            .iter()
            .flat_map(|&(k, lo, hi)| {
                intervals
                    .iter()
                    .filter(move |&&(j, s, _)| j == k && s >= lo && s < hi)
                    .map(move |&(_, s, e)| (k, hi, s, e))
            })
            .collect(),
    );
    assert_eq!(expected.len(), 5);
    let check = |rows: Vec<(&i32, &i32, &i32, &i32)>, target: &str| {
        let rows = sorted(rows.into_iter().map(|(k, hi, s, e)| (*k, *hi, *s, *e)).collect());
        assert_eq!(rows, expected, "{target}");
    };
    let bands = bands.as_slice();
    both!(check;
        struct Band;
        relation P(k:i32,lo:i32,hi:i32) = (bands);
        relation I(k:i32,s:i32,e:i32) = (intervals);
        answer(k,hi,s,e) :- P(k,lo,hi), I(k,s,e), where s >= lo, where s < hi;
    );
}

#[test]
fn closed_exact_window_answers_without_its_discharged_comparison() {
    use std::collections::BTreeMap;
    // A native ordered host enforces the exact closed bounds (D3); every
    // strict and inclusive edge is decided by the window alone.
    let map: BTreeMap<(i32,), Vec<(i32,)>> =
        (0..20).map(|x| ((x,), vec![(x * 10,), (x * 10 + 1,)])).collect();
    for (low, high) in [(3, 7), (0, 0), (19, 19), (8, 2), (-5, 25)] {
        let expected: Vec<(i32, i32)> = sorted(
            (0..20)
                .filter(|x| *x > low && *x <= high)
                .flat_map(|x| [(x, x * 10), (x, x * 10 + 1)])
                .collect(),
        );
        let check = |rows: Vec<(&i32, &i32)>, target: &str| {
            let rows = sorted(rows.into_iter().map(|(x, y)| (*x, *y)).collect());
            assert_eq!(rows, expected, "{target} ({low}, {high}]");
        };
        both!(check;
            struct Window;
            relation map(key:i32,value:i32) host [key] reads [exact, membership, range, ordered];
            answer(x,y) :- map(x,y), where x > low, where x <= high;
        );
    }
}
