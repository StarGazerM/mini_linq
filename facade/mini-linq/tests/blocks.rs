#![allow(non_snake_case)]

#[test]
fn multi_rule_opaque_macros_retain_the_source_binder_hygiene() {
    macro_rules! accept {
        ($x:expr) => {
            *$x > 0
        };
    }
    macro_rules! query {
        ($r:expr, $s:expr) => {
            mini_linq::mini_linq! {
                struct Q; relation R(x:i32)=($r); relation S(x:i32)=($s);
                answer(x) :- R(x), if accept!(x);
                answer(x) :- S(x), if accept!(x);
            }
        };
    }
    let R = [(-1_i32,), (1,)];
    let S = [(2_i32,)];
    let answers: std::collections::BTreeSet<_> = query!(R, S).map(|(x,)| *x).collect();
    assert_eq!(answers, std::collections::BTreeSet::from([1, 2]));
}

#[test]
fn fallback_can_return_owned_non_copy_interface_values() {
    let R = [(1_i32,), (2,)];
    let rows: std::collections::BTreeSet<_> = mini_linq::mini_linq! {
        struct Q; relation R(x:i32);
        answer(y) :- R(x),
            {if std::convert::identity(*x)==1, let y:Vec<i64>=vec![1]}
            else {let y:Vec<i64>=vec![2]};
    }
    .map(|(y,)| y)
    .collect();
    assert_eq!(
        rows,
        std::collections::BTreeSet::from([vec![1_i64], vec![2_i64]])
    );
}
use std::collections::BTreeSet;

#[test]
fn binding_union_deduplicates_overlap_and_drops_local_witnesses() {
    let R = [(1, 4), (1, 5), (2, 6)];
    let S = [(2, 9), (3, 8)];
    let result: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation R(x:i32,y:i32); relation S(x:i32,y:i32);
        answer(x) :- { R(x,a) } | { S(x,b) };
    }
    .map(|(x,)| *x)
    .collect();
    assert_eq!(result, [1, 2, 3].into());
}

#[test]
fn a_closed_let_restricts_a_branch_atom_that_uses_its_binder() {
    let P = [(1,), (2,), (3,)];
    let R = [(1, 5), (2, 7)];
    let S = [(3,)];
    let union: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation R(x:i32,k:i32); relation S(x:i32);
        answer(x, k) :- let k:i32 = 5, { R(x, k) } | { S(x) };
    }
    .map(|(x, k)| (*x, k))
    .collect();
    assert_eq!(union, [(1, 5), (3, 5)].into());
    let fallback: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation P(x:i32); relation R(x:i32,k:i32); relation S(x:i32);
        answer(x, k) :- P(x), let k:i32 = 5, { R(x, k) } else { S(x) };
    }
    .map(|(x, k)| (*x, k))
    .collect();
    assert_eq!(fallback, [(1, 5), (3, 5)].into());
}

#[test]
fn fallback_is_per_free_variable_and_preserves_the_suffix() {
    let P = [(1,), (2,), (3,)];
    let R = [(1, 10), (1, 11)];
    let S = [(1, 99), (2, 20)];
    let result: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation P(x:i32); relation R(x:i32,y:i32); relation S(x:i32,y:i32);
        answer(x,y) :- P(x), { R(x,y) } else { S(x,y) }, where y < 90;
    }
    .map(|(x, y)| (*x, *y))
    .collect();
    assert_eq!(result, [(1, 10), (1, 11), (2, 20)].into());
}

#[test]
fn rust_fallback_never_evaluates_a_later_nonempty_rows_branch() {
    let P = [(1,), (2,)];
    let R = [(1,)];
    let second = |x: &i32| {
        assert_eq!(*x, 2);
        true
    };
    let suffix = |x: &i32| *x > 0;
    let result: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation P(x:i32); relation R(x:i32);
        answer(x) :- P(x), { R(x) } else { if second(x) }, if suffix(x);
    }
    .map(|(x,)| *x)
    .collect();
    assert_eq!(result, [1, 2].into());
}

#[test]
fn test_union_accepts_overlapping_total_branches() {
    let P = [(1,)];
    let first = |_: &i32| true;
    let second = |_: &i32| true;
    let result: Vec<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation P(x:i32);
        answer(x) :- P(x), { if first(x) } | { if second(x) };
    }
    .map(|(x,)| *x)
    .collect();
    assert_eq!(result, vec![1]);
}

#[test]
fn nested_fallback_and_union_with_rust_bindings() {
    let P = [(1,), (2,)];
    let yes = |x: &i32| *x == 1;
    let result: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation P(x:i32); relation answer(x:i32,y:i32);
        answer(x,y) :- P(x),
            { if yes(x), { let y:i32 = *x + 10 } | { let y:i32 = *x + 20 } }
            else { let y:i32 = *x + 30 };
    }
    .map(|(x, y)| (*x, y))
    .collect();
    assert_eq!(result, [(1, 11), (1, 21), (2, 32)].into());
}

#[test]
fn constraint_only_pure_arms_use_the_prefix_domain() {
    let P = [(1,), (2,), (3,)];
    let result: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation P(x:i32);
        answer(x) :- P(x), { where x == 1 } | { where x == 2 };
    }
    .map(|(x,)| *x)
    .collect();
    assert_eq!(result, [1, 2].into());
}

#[test]
fn multi_rule_sugar_has_a_head_only_interface_and_borrowed_answers() {
    let R = [(1, 4), (2, 5)];
    let S = [(2, 6), (3, 7)];
    let result: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation R(x:i32,y:i32); relation S(x:i32,y:i32);
        answer(x) :- R(x,witness); answer(y) :- S(y,witness);
    }
    .map(|(x,)| *x)
    .collect();
    assert_eq!(result, [1, 2, 3].into());
}

#[test]
fn computed_multi_rule_heads_keep_the_declared_output_types() {
    let R = [(1,), (2,)];
    let result: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation R(x:i32); relation answer(x:i32);
        answer(*x) :- R(x); answer(*x+1) :- R(x);
    }
    .collect();
    assert_eq!(result, [(1,), (2,), (3,)].into());
}

#[test]
fn opaque_branch_captures_survive_elimination_of_later_binders() {
    let R = [(1, 2)];
    let Q = [(1, 3)];
    let S = [(1, 2, 4)];
    let z = &99_i32;
    macro_rules! capture {
        ($value:ident) => {
            *$value == 99
        };
    }
    let result: Vec<_> = mini_linq::compile! {
        pipeline { plan = core_pass_fixtures::plan_elimination_fine; }
        struct C; relation R(x:i32,a:i32); relation Q(x:i32,b:i32); relation S(x:i32,a:i32,z:i32);
        answer(x) :- R(x,a), Q(x,b), { if capture!(z) } | { if false }, S(x,a,z);
    }
    .map(|(x,)| *x)
    .collect();
    assert_eq!(result, vec![1]);
}

#[test]
fn one_arms_local_name_does_not_hide_another_arms_host_capture() {
    let R = [(1,), (2,)];
    let local = |_: &i32| false;
    let result: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct C; relation R(x:i32); relation answer(x:i32);
        answer(x) :- { R(x), let local:i32 = *x + 10 } | { R(x), if local(x) };
    }
    .map(|(x,)| *x)
    .collect();
    assert_eq!(result, [1, 2].into());
}

#[test]
fn canonical_union_sorts_all_disjuncts_once_and_retains_borrowed_non_copy_columns() {
    let A = [(vec![1_i64],)];
    let B = [(vec![2_i64],)];
    let first = std::cell::Cell::new(0);
    let second = std::cell::Cell::new(0);
    let visit_first = |_: &Vec<i64>| {
        first.set(first.get() + 1);
        true
    };
    let visit_second = |_: &Vec<i64>| {
        second.set(second.get() + 1);
        true
    };
    let mut result = mini_linq::compile! { pipeline {}
       struct Lazy; relation A(x:Vec<i64>); relation B(x:Vec<i64>);
       answer(x) :- A(x), if visit_first(x); answer(x) :- B(x), if visit_second(x);
    };
    // Sort canonicalization is a barrier: the first answer consumes every disjunct.
    let (value,) = result.next().unwrap();
    assert!(std::ptr::eq(value, &A[0].0));
    assert_eq!((first.get(), second.get()), (1, 1));
    let (value,) = result.next().unwrap();
    assert!(std::ptr::eq(value, &B[0].0));
    assert!(result.next().is_none());
    assert_eq!((first.get(), second.get()), (1, 1));
}

#[test]
fn union_leaf_expressions_run_once_for_all_disjuncts() {
    let calls = std::cell::Cell::new(0);
    let result: BTreeSet<_> = mini_linq::compile! { pipeline {}
       struct Leaves;
       relation A(x:i32) = ({calls.set(calls.get()+1); [(1,),(2,)]});
       relation answer(x:i32);
       answer(*x) :- A(x); answer(*x) :- A(x), where x > 1;
    }
    .collect();
    assert_eq!(result, [(1,), (2,)].into());
    assert_eq!(calls.get(), 1);
}

#[test]
fn union_matches_authored_sets_with_duplicate_witnesses_and_empty_disjuncts() {
    for (A, B, expected) in [
        (
            vec![(1, 0), (1, 1), (2, 0)],
            vec![(2, 0), (3, 0)],
            vec![vec![1], vec![2], vec![3]],
        ),
        (vec![], vec![(4, 0), (4, 1)], vec![vec![4]]),
        (vec![], vec![], vec![]),
    ] {
        let expected: cq_testkit::Rows = expected.into_iter().collect();
        let result = cq_testkit::harness::check_refinement(
            || {
                A.iter()
                    .chain(&B)
                    .map(|&(x, _)| vec![x])
                    .collect::<cq_testkit::Rows>()
            },
            || {
                mini_linq::compile! {
                    pipeline {}
                    struct U; relation A(x:i32,witness:i32); relation B(x:i32,witness:i32);
                        answer(x) :- A(x,_); answer(x) :- B(x,_);
                }
                .map(|(x,)| vec![*x])
                .collect::<cq_testkit::Rows>()
            },
        )
        .unwrap();
        assert_eq!(
            result.target,
            cq_testkit::harness::Outcome::Returned(expected)
        );
    }
}

#[test]
fn finite_branch_domains_keep_suffix_constraints() {
    let R = [(-1_i32,), (0,), (1,), (2,), (3,)];
    let S = [(2_i32,), (3,)];
    macro_rules! answers {
        ($choice:tt) => {
            mini_linq::compile! {
                pipeline {}
                struct Q; relation R(x:i32); relation S(x:i32);
                answer(x) :- R(x), where x >= 0,
                    {where x == 1} $choice {S(x)}, where x <= 2;
            }
            .map(|(x,)| *x)
            .collect::<BTreeSet<_>>()
        };
    }
    assert_eq!(answers!(|), BTreeSet::from([1, 2]));
    assert_eq!(answers!(else), BTreeSet::from([1, 2]));
}

#[test]
fn closed_capture_where_restricts_answers_and_evaluates_host_values_once() {
    let R = [(1_i32,), (2,), (3,)];
    let literal: BTreeSet<_> = mini_linq::mini_linq! {
        struct CaptureLiteral;
        relation R(x: i32);
        answer(x) :- R(x), let c: i32 = 7, where c == 7;
    }
    .map(|(x,)| *x)
    .collect();
    assert_eq!(literal, BTreeSet::from([1, 2, 3]));

    for captured in [7, 8] {
        let calls = std::cell::Cell::new([0; 3]);
        let closed_value = |index: usize| {
            let mut counts = calls.get();
            counts[index] += 1;
            calls.set(counts);
            [captured, 7, 9][index]
        };
        let answers: BTreeSet<_> = mini_linq::mini_linq! {
            struct CaptureOpaque;
            relation R(x: i32); relation answer(x: i32, value: i32);
            answer(x, closed_value(2)) :- R(x), let c: i32 = closed_value(0),
                if closed_value(1) == 7, where c == 7;
        }
        .map(|(x, value)| (*x, value))
        .collect();
        assert_eq!(
            answers,
            if captured == 7 {
                BTreeSet::from([(1, 9), (2, 9), (3, 9)])
            } else {
                BTreeSet::new()
            }
        );
        assert_eq!(calls.get(), [1, 1, 1]);
    }
}

#[test]
fn copy_and_owned_captures_keep_answers_lazy() {
    let R = [(1_i32,), (2,), (3,), (4,)];
    let captures = std::cell::Cell::new(0);
    let visits = std::cell::Cell::new(0);
    let capture_text = || {
        captures.set(captures.get() + 1);
        String::from("owned")
    };
    let visit = |_: &i32, text: &String| {
        assert_eq!(text, "owned");
        visits.set(visits.get() + 1);
        true
    };
    let mut answers = mini_linq::compile! {
        pipeline {}
        struct LazyCaptures;
        relation R(x: i32);
        answer(x) :- R(x), let limit: i32 = 2, let text: String = capture_text(),
            if visit(x, text) && *x > *limit;
    }
    .map(|(x,)| *x);
    assert_eq!(captures.get(), 1);
    assert_eq!(
        visits.get(),
        0,
        "capture ownership must not collect the answer"
    );
    assert_eq!(answers.next(), Some(3));
    // Canonical adapters may look ahead once polled; setup above must not poll.
    assert_eq!(answers.next(), Some(4));
    assert_eq!(answers.next(), None);
    assert_eq!(captures.get(), 1);
    assert_eq!(visits.get(), 4);
}
