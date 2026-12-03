use std::collections::{BTreeMap, BTreeSet};

#[test]
#[allow(non_snake_case)]
fn both_printers_follow_whole_relation_access_for_empty_keys() {
    let L = [(1_i32,), (2,)];
    macro_rules! run {
        ($right:ident, $mode:ident, $operation:ident, $choice:ident, [$($head:ident),+], $($passes:path),+) => {
            mini_linq::passes::select! {
                pipeline { $($passes),+ };
                physical {
                    relation L(a:i32); relation $right(b:i32);
                    l = pipe rename L {a -> a};
                    r = $mode rename $right {b -> b};
                    out = let canon $operation $choice [] l,r;
                    return out as answer($($head),+);
                }
            }
            .collect::<BTreeSet<_>>()
        };
    }
    for R in [vec![], vec![(7_i32,), (8,)]] {
        macro_rules! check {
            ($mode:ident, $($passes:path),+) => {
                assert_eq!(
                    run!(R, $mode, probe, first, [a,b], $($passes),+),
                    L.iter().flat_map(|(a,)| R.iter().map(move |(b,)| (a, b))).collect::<BTreeSet<_>>()
                );
                assert_eq!(
                    run!(R, $mode, semi, eager, [a], $($passes),+),
                    L.iter().filter(|_| !R.is_empty()).map(|(a,)| (a,)).collect::<BTreeSet<_>>()
                );
                assert_eq!(
                    run!(R, $mode, anti, eager, [a], $($passes),+),
                    L.iter().filter(|_| R.is_empty()).map(|(a,)| (a,)).collect::<BTreeSet<_>>()
                );
            };
        }
        check!(pipe, own_push::push);
        check!(let, own_push::push);
        check!(
            pipe,
            mini_linq::passes::sequence,
            mini_linq::passes::sequential,
            mini_linq::passes::translate_pull
        );
        check!(
            let,
            mini_linq::passes::sequence,
            mini_linq::passes::sequential,
            mini_linq::passes::translate_pull
        );
    }
}

#[test]
fn bounded_membership_yields_each_parent_once_after_all_witness_tests() {
    let parents = [(1, 3), (2, 3), (3, 3), (4, 3)];
    let intervals = [
        (1, 1, 5, 1), (1, 2, 4, 1), // two witnesses, one parent
        (2, 1, 2, 1), (2, 4, 5, 1), // opposite bounds on different rows
        (3, 0, 9, 0),               // passes both bounds, not the guard
    ];
    macro_rules! run {
        ($($pass:path),+) => {
            mini_linq::passes::select! {
                context { consumer = canonical };
                pipeline { $($pass),+ };
                physical {
                    relation parents(k:i32,p:i32); relation intervals(k:i32,lo:i32,hi:i32,ok:i32);
                    consumer canonical;
                    l = pipe rename parents {k -> k,p -> p};
                    r = pipe rename intervals {k -> k,lo -> lo,hi -> hi,ok -> ok};
                    matched = pipe @window bounded [l] with r as [pairs] key [k]
                        ordered lo identity [0 <= p exact] summary hi identity [1 >= p lossy] membership
                        where [0 discharged as [starts] select (lo <= p),
                            1 residual as [ends] select (hi >= p), 2 residual as [guarded] guard (*ok != 0)];
                    suffix = pipe bind matched with n:i32 = (*p + 1);
                    result = pipe project suffix keep {k,n};
                    return result as answer(k,n);
                }
            }.map(|(k,n)| (*k,n)).collect::<Vec<_>>()
        };
    }
    assert_eq!(run!(own_push::push), [(1, 4)]);
    assert_eq!(run!(mini_linq::passes::sequence, mini_linq::passes::sequential,
        mini_linq::passes::translate_pull), [(1, 4)]);
}

#[test]
#[allow(non_snake_case)]
fn consumer_form_matches_pull_with_borrowed_and_owned_columns() {
    // The endpoint declaration, not this misleading alias, selects Structures.
    use own_push::push_into as translate_pull;
    let R = [(1_i32,), (2,), (3,)];
    let S = [(1_i32, 10_i32), (2, 20)];
    let pull: BTreeSet<_> = mini_linq::compile! {
        pipeline {}
        struct Q; relation R(x:i32); relation S(x:i32,y:i32);
        answer(x,label) :- R(x), S(x,y), let label:Vec<i32> = vec![*y];
    }
    .map(|(x, label)| (*x, label))
    .collect();
    let mut pushed = BTreeSet::new();
    let result: () = mini_linq::compile! {
        pipeline {
            print_input = structures;
            print = translate_pull(consumer {
                |(x, label): (&i32, Vec<i32>)| { pushed.insert((*x, label)); }
            };);
        }
        struct Q; relation R(x:i32); relation S(x:i32,y:i32);
        answer(x,label) :- R(x), S(x,y), let label:Vec<i32> = vec![*y];
    };
    assert_eq!(result, ());
    assert_eq!(pushed, pull);
}

#[test]
#[allow(non_snake_case)]
fn consumer_observes_recorded_whole_stream_canon_barriers() {
    // An operational witness: Sort must finish the computed-head stream before publication.
    let R = [(1_i32,), (2,), (3,)];
    let evaluated = std::cell::Cell::new(0);
    let consumed = std::cell::Cell::new(0);
    let next = |x: i32| {
        evaluated.set(evaluated.get() + 1);
        x
    };
    mini_linq::compile! {
        pipeline {
            print_input = structures;
            print = own_push::push_into(consumer {
                |(_x,): (i32,)| {
                    assert_eq!(evaluated.get(), 3, "canon published before its input ended");
                    consumed.set(consumed.get() + 1);
                }
            };);
        }
        struct Q; relation R(x:i32); relation answer(x:i32);
        answer(next(*x)) :- R(x);
    };
    assert_eq!(consumed.get(), 3);
}

#[test]
#[allow(non_snake_case)]
fn staged_selection_chain_pushes_only_survivors_into_partial_suffix() {
    let R = [(0, 9, 90), (1, 7, 70), (2, 8, 80), (3, 7, 70), (4, 9, 90)];
    let answers: BTreeSet<_> = own_push::push! {
        pipeline {};
        physical {
            relation R(a:i32,b:i32,unused:i32);
            r = pipe rename R {a -> x,b -> y,unused -> unused};
            s = pipe select r if (x > 0);
            t = pipe select s if (y = 7);
            p = pipe project t keep {x,y};
            b = pipe bind p with z: i32 = (12 / *x);
            out = let canon project b keep {y,z};
            return out as answer(y,z);
        }
        structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
            r host scan = @host_scan as ::core::iter::Map<_,_> [];
            p stage = batch 2;
            out rows = @sort as ::cq_storage::dedup::Sort; out canon = rows;
        }
    }
    .map(|(y, z)| (*y, z))
    .collect();
    assert_eq!(answers, BTreeSet::from([(7, 12), (7, 4)]));
}

#[test]
#[allow(non_snake_case)]
fn both_printers_preserve_fused_union_fallback_and_suffix_rust() {
    let P = [(1_i32,), (2,), (3,)];
    let R = [(1_i32, 10_i32), (1, 11)];
    let S = [(1_i32, 99_i32), (2, 20)];
    macro_rules! run {
        ($endpoint:ident, $printer:path) => { mini_linq::compile! {
            pipeline {print_input = $endpoint; print = $printer;}
            struct Q; relation P(x:i32); relation R(x:i32,y:i32); relation S(x:i32,y:i32);
            answer(x,y) :- P(x), {{R(x,y), if std::convert::identity(*y)>0} | {R(x,y)}} else {S(x,y), if std::convert::identity(*y)>0},
                if std::convert::identity(*x)>0;
        }.map(|(x,y)|(*x,*y)).collect::<BTreeSet<_>>() };
    }
    let push = run!(structures, own_push::push);
    let pull = run!(sequence, mini_linq::passes::translate_pull);
    assert_eq!(push, pull);
    assert_eq!(pull, BTreeSet::from([(1, 10), (1, 11), (2, 20)]));
}

#[test]
#[allow(non_snake_case)]
fn both_printers_keep_owned_non_copy_fallback_interfaces() {
    let R = [(1_i32,), (2,)];
    macro_rules! run {
        ($endpoint:ident, $printer:path) => {
            mini_linq::compile! {
                pipeline {print_input = $endpoint; print = $printer;}
                struct Q; relation R(x:i32);
                answer(y) :- R(x), {if std::convert::identity(*x)==1, let y:Vec<i64>=vec![1]}
                    else {let y:Vec<i64>=vec![2]};
            }
            .map(|(y,)| y)
            .collect::<BTreeSet<_>>()
        };
    }
    assert_eq!(
        run!(structures, own_push::push),
        run!(sequence, mini_linq::passes::translate_pull)
    );
    assert_eq!(
        run!(structures, own_push::push),
        BTreeSet::from([vec![1_i64], vec![2_i64]])
    );
}

#[test]
#[allow(non_snake_case)]
fn filtered_storage_reconstructs_constants_in_both_printers() {
    let L = [(1,), (2,), (3,)];
    let R = [(7, 1, 10), (8, 2, 20), (7, 3, 30), (7, 1, 11)];
    macro_rules! recorded {
        ($([$($passes:path),*])? $($printer:ident)::+) => {
            $($printer)::+! {
                pipeline { $($($passes),*)? };
                physical {
                    relation L(k:i32); relation R(a:i32,k:i32,value:i32);
                    l = pipe rename L {k -> k}; r = pipe rename R {a -> a,k -> k,value -> value};
                    filtered = let point select r if (a = 7);
                    joined = pipe probe first [k] l,filtered;
                    out = let canon project joined keep {a,k}; return out as answer(a,k);
                }
                structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; hash_index = ::cq_storage::HashIndex<'_, _, _> { reads [exact, membership], supports [keys], build typed, join_filter, statistics_build [rows, max_group], statistics [ rows: rows occurrences exact hash_finalize stat_rows host optional build single, keys: keys distinct_keys exact hash_finalize stat_keys host optional build single, max_group: max_group max_bucket_occurrences exact hash_finalize stat_max_group host optional build single ] }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                    l host scan = @host_scan as ::core::iter::Map<_,_> [];
                    r host scan = @host_scan as ::core::iter::Map<_,_> [];
                    r host result(filtered) = @host_scan as ::core::iter::Map<_,_> [a];
                    filtered = @hash_index as ::cq_storage::HashIndex<'_,_,_> [k] payload [k] constants {a = 7};
                    out rows = @sort as ::cq_storage::dedup::Sort; out canon = rows;
                }
            }
        };
    }
    let push: BTreeSet<_> = recorded!(own_push::push).map(|(a, k)| (*a, *k)).collect();
    let pull: BTreeSet<_> = recorded!([mini_linq::passes::sequential, mini_linq::passes::translate_pull] mini_linq::passes::sequence)
        .map(|(a, k)| (*a, *k))
        .collect();
    assert_eq!(push, [(7, 1), (7, 3)].into_iter().collect());
    assert_eq!(push, pull);
}

macro_rules! partial {
    ($endpoint:ident, $printer:path, $r:expr, $s:expr) => {{
        #[allow(non_snake_case)]
        let R = $r;
        #[allow(non_snake_case)]
        let S = $s;
        mini_linq::compile! {
            pipeline { print_input = $endpoint; print = $printer; }
            struct Partial;
            relation R(x: i32);
            relation S(w: i32);
            answer(x, z) :- R(x), S(w), where x != 0 && w > 1,
                let y: i32 = 10 / *x, where y > 1, let z: i32 = *y + 1;
        }
        .map(|(x, z)| vec![*x, z])
        .collect::<cq_testkit::Rows>()
    }};
}

#[test]
fn push_chain_preserves_guard_and_binds_computed_columns_as_references() {
    fn reference(r: &[(i32,)], s: &[(i32,)]) -> cq_testkit::Rows {
        let mut answers = cq_testkit::Rows::new();
        for (x,) in r {
            for (w,) in s {
                if *x != 0 && *w > 1 {
                    let y = 10 / *x;
                    if y > 1 {
                        answers.insert(vec![*x, y + 1]);
                    }
                }
            }
        }
        answers
    }
    for r in [vec![], vec![(0,), (2,)], vec![(2,), (20,)]] {
        for s in [vec![], vec![(1,)], vec![(3,), (4,)]] {
            cq_testkit::harness::check_refinement(
                || reference(&r, &s),
                || partial!(structures, own_push::push, r.as_slice(), s.as_slice()),
            )
            .unwrap();
            assert_eq!(
                partial!(structures, own_push::push, r.as_slice(), s.as_slice()),
                partial!(
                    sequence,
                    mini_linq::passes::translate_pull,
                    r.as_slice(),
                    s.as_slice()
                ),
            );
        }
    }
}

// No Clone, Copy or Hash implementation: host columns remain references and
// the written ordered representations impose only their own trait bounds.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Value(i32);

#[test]
#[allow(non_snake_case)]
fn authored_structures_control_build_retention_and_nested_canonical_states() {
    let R = [
        (Value(1), Value(10), 0),
        (Value(1), Value(10), 1),
        (Value(1), Value(11), 2),
        (Value(2), Value(20), 3),
    ];
    macro_rules! recorded {
        ($([$($passes:path),*])? $($printer:ident)::+) => {
            $($printer)::+! {
                pipeline { $($($passes),*)? };
                physical {
                    relation R(a: Value,b: Value,witness:i32);
                    raw = pipe rename R { a -> a, b -> b, witness -> witness };
                    r = let canon project raw keep { a,b };
                    p = pipe project r keep { a };
                    j = pipe probe first[a] p,r;
                    o = let canon project j keep { a,b };
                    return o as answer(b,a);
                }
                structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; btree_map_grouped = ::std::collections::BTreeMap<_, ::std::vec::Vec<_>> { reads [exact, membership, ordered], supports [keys], build typed, shared }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                    raw host scan = @host_scan as ::core::iter::Map<_,_> [];
                    r = @btree_map_grouped as ::std::collections::BTreeMap<_,::std::vec::Vec<_>> [a];
                    r rows = @sort as ::cq_storage::dedup::Sort; r canon = rows;
                    o rows = @sort as ::cq_storage::dedup::Sort; o canon = rows;
                }
            }
        };
    }
    let push: Vec<(&Value, &Value)> = recorded!(own_push::push).collect();
    let pull: Vec<(&Value, &Value)> = recorded!([mini_linq::passes::sequential, mini_linq::passes::translate_pull] mini_linq::passes::sequence).collect();
    let values = |rows: &[(&Value, &Value)]| {
        rows.iter()
            .map(|(b, a)| (b.0, a.0))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(values(&push), BTreeSet::from([(10, 1), (11, 1), (20, 2)]));
    assert_eq!(values(&push), values(&pull));
    assert_eq!(push.len(), 3);
    for (b, a) in push {
        assert!(R.iter().any(|(ra, _, _)| std::ptr::eq(ra, a)));
        assert!(R.iter().any(|(_, rb, _)| std::ptr::eq(rb, b)));
    }
}

struct HeadState<T>(BTreeSet<T>);
impl<T: Ord> HeadState<T> {
    fn new() -> Self {
        Self(BTreeSet::new())
    }
    fn insert(&mut self, key: T) -> bool {
        self.0.insert(key)
    }
}

#[test]
#[allow(non_snake_case)]
fn computed_head_deduplicates_its_image_with_the_recorded_type() {
    let R = [(1,), (5,), (3,), (4,)];
    macro_rules! image {
        ($([$($passes:path),*])? $($printer:ident)::+) => {
            $($printer)::+! {
                pipeline { $($($passes),*)? };
                physical {
                    relation R(x: i32);
                    r = pipe rename R { x -> x };
                    o = let canon project r keep { x };
                    return dedup o as answer(*x % 2);
                }
                structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                    r host scan = @host_scan as ::core::iter::Map<_,_> [];
                    o rows = @sort as ::cq_storage::dedup::Sort; o canon = rows;
                    o head = @sort as ::cq_storage::dedup::Sort;
                }
            }
        };
    }
    let push: Vec<_> = image!(own_push::push).collect();
    let pull: Vec<_> = image!([mini_linq::passes::sequential, mini_linq::passes::translate_pull] mini_linq::passes::sequence).collect();
    assert_eq!(push.len(), 2);
    assert_eq!(
        push.into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from([(0,), (1,)])
    );
    assert_eq!(
        pull.into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from([(0,), (1,)])
    );
}

#[test]
fn exists_retains_only_nonemptiness_under_total_rust() {
    fn checked(x: &i32) -> bool {
        *x != 0
    }
    macro_rules! exists {
        ($([$($passes:path),*])? $($printer:ident)::+, $rows:expr) => {{
            #[allow(non_snake_case)]
            let R = $rows;
            $($printer)::+! {
                pipeline { $($($passes),*)? };
                physical {
                    relation R(x: i32);
                    r = pipe rename R { x -> x };
                    g = pipe guard r if (checked(x));
                    e = exists canon project g keep {};
                    return e as answer();
                }
                structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; exists = ::cq_storage::Exists { reads [distinct], build inferred, shared }; }
                    r host scan = @host_scan as ::core::iter::Map<_,_> [];
                    e canon = rows;
                    e rows = @exists as ::cq_storage::Exists;
                }
            }
            .collect::<BTreeSet<_>>()
        }};
    }
    for rows in [vec![], vec![(1,), (2,)], vec![(1,), (0,)], vec![(0,)]] {
        cq_testkit::harness::check_refinement(
            || {
                let mut nonempty = false;
                for (x,) in &rows {
                    if checked(x) {
                        nonempty = true;
                    }
                }
                if nonempty {
                    BTreeSet::from([()])
                } else {
                    BTreeSet::new()
                }
            },
            || exists!(own_push::push, rows.as_slice()),
        )
        .unwrap();
        cq_testkit::harness::check_refinement(
            || exists!([mini_linq::passes::sequential, mini_linq::passes::translate_pull] mini_linq::passes::sequence, rows.as_slice()),
            || exists!(own_push::push, rows.as_slice()),
        )
        .unwrap();
    }
}

#[test]
#[allow(non_snake_case)]
fn native_and_fallback_point_range_reads_agree_with_pull() {
    macro_rules! windows {
        ($endpoint:ident, $printer:path, $rows:expr, $low:expr, $high:expr) => {{
            let R = $rows;
            let low = $low;
            let high = $high;
            mini_linq::compile! {
                pipeline { print_input = $endpoint; print = $printer; }
                struct Window;
                relation R(x: i32,y: i32);
                answer(x,y) :- R(x,y), where x >= low && x < high, where y == 7;
            }
            .map(|(x, y)| (*x, *y))
            .collect::<BTreeSet<_>>()
        }};
    }
    let rows = [(1, 7), (2, 7), (3, 8), (4, 7)];
    let ordered = std::collections::BTreeMap::from([
        ((1,), vec![(7,)]),
        ((2,), vec![(7,)]),
        ((3,), vec![(8,)]),
        ((4,), vec![(7,)]),
    ]);
    for (low, high) in [(0, 5), (2, 4), (4, 2), (2, 2)] {
        let expected = rows
            .iter()
            .copied()
            .filter(|(x, y)| *x >= low && *x < high && *y == 7)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            windows!(structures, own_push::push, rows.as_slice(), low, high),
            expected
        );
        assert_eq!(
            windows!(structures, own_push::push, &ordered, low, high),
            expected
        );
        assert_eq!(
            windows!(
                sequence,
                mini_linq::passes::translate_pull,
                &ordered,
                low,
                high
            ),
            expected
        );
    }
    macro_rules! points {
        ($endpoint:ident, $printer:path, $rows:expr) => {{
            let R = $rows;
            mini_linq::compile! {
                pipeline { print_input = $endpoint; print = $printer; }
                struct Point;
                relation R(x: i32,y: i32);
                answer(x,y) :- R(x,y), where x == 2;
            }
            .map(|(x, y)| (*x, *y))
            .collect::<BTreeSet<_>>()
        }};
    }
    assert_eq!(
        points!(structures, own_push::push, rows.as_slice()),
        BTreeSet::from([(2, 7)])
    );
    assert_eq!(
        points!(structures, own_push::push, &ordered),
        points!(sequence, mini_linq::passes::translate_pull, &ordered)
    );
}

#[test]
#[allow(non_snake_case)]
fn full_depth_curried_probes_and_prefix_membership_use_written_levels() {
    let R = [(1, 10, 100), (1, 11, 101), (2, 20, 200)];
    let L = [(1, 10), (1, 11), (1, 12), (2, 20), (3, 30)];
    macro_rules! curried {
        ($([$($passes:path),*])? $($printer:ident)::+) => {
            $($printer)::+! {
                pipeline { $($($passes),*)? };
                physical {
                    relation R(a: i32,b: i32,c: i32);
                    relation L(a: i32,b: i32);
                    r = let rename R { a -> a,b -> b,c -> c };
                    l = pipe rename L { a -> a,b -> b };
                    p = pipe project l keep { a };
                    m = pipe semi eager[a] p,r;
                    n = pipe probe first[a] m,l;
                    j = pipe probe first[a,b] n,r;
                    o = let canon project j keep { a,b,c };
                    return o as answer(a,b,c);
                }
                structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; hash_index = ::cq_storage::HashIndex<'_, _, _> { reads [exact, membership], supports [keys], build typed, join_filter, statistics_build [rows, max_group], statistics [ rows: rows occurrences exact hash_finalize stat_rows host optional build single, keys: keys distinct_keys exact hash_finalize stat_keys host optional build single, max_group: max_group max_bucket_occurrences exact hash_finalize stat_max_group host optional build single ] }; trie = ::cq_storage::Trie<'_, _, _> { reads [exact, membership], build typed, nested 2 }; vec = ::std::vec::Vec<_> { reads [], build typed, accounting rows }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                    r host scan = @host_scan as ::core::iter::Map<_,_> [];
                    l host scan = @host_scan as ::core::iter::Map<_,_> [];
                    l host result(n) = @hash_index as ::cq_storage::HashIndex<'_,_,_> [a];
                    r = @trie(@hash_index as ::cq_storage::HashIndex<'_,_,_>) as ::cq_storage::Trie<'_,_,::cq_storage::HashIndex<'_,_,_>> [a][b];
                    r rows = @vec as ::std::vec::Vec<_>;
                    o rows = @sort as ::cq_storage::dedup::Sort; o canon = rows;
                }
            }
        };
    }
    let push = curried!(own_push::push)
        .map(|(a, b, c)| (*a, *b, *c))
        .collect::<BTreeSet<_>>();
    let pull = curried!([mini_linq::passes::sequential, mini_linq::passes::translate_pull] mini_linq::passes::sequence)
        .map(|(a, b, c)| (*a, *b, *c))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        push,
        BTreeSet::from([(1, 10, 100), (1, 11, 101), (2, 20, 200)])
    );
    assert_eq!(push, pull);
}

#[test]
#[allow(non_snake_case)]
fn written_lazy_host_membership_and_fallback_type_are_preserved() {
    let R = [(1,), (2,), (3,)];
    let S = [(2,), (4,)];
    macro_rules! lazy {
        ($([$($passes:path),*])? $($printer:ident)::+) => {
            $($printer)::+! {
                pipeline { $($($passes),*)? };
                physical {
                    relation R(x: i32);
                    relation S(x: i32);
                    r = pipe rename R { x -> x };
                    s = pipe rename S { x -> x };
                    m = pipe semi lazy[x] r,s;
                    o = let canon project m keep { x };
                    return o as answer(x);
                }
                structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; keyset = ::cq_storage::dispatch::KeySet<_> { reads [membership], build typed, choice 1 [eager true, lazy false] }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
                    r host scan = @host_scan as ::core::iter::Map<_,_> [];
                    s host scan = @host_scan as ::core::iter::Map<_,_> [];
                    s host result(m) = @keyset as ::cq_storage::dispatch::KeySet<_> [x];
                    o rows = @sort as ::cq_storage::dedup::Sort; o canon = rows;
                }
            }
        };
    }
    let push: Vec<_> = lazy!(own_push::push).collect();
    let pull: Vec<_> = lazy!([mini_linq::passes::sequential, mini_linq::passes::translate_pull] mini_linq::passes::sequence).collect();
    assert_eq!(push, [(&2,)]);
    assert_eq!(push, pull);
}

#[test]
#[allow(non_snake_case)]
fn nested_stream_canonical_boundaries_have_separate_state() {
    let R = [(1, 10, 0), (1, 11, 1), (1, 10, 2), (2, 20, 3)];
    let rows: Vec<_> = own_push::push! {
        pipeline {};
        physical {
            relation R(a: i32,b: i32,witness:i32);
            raw = pipe rename R { a -> a,b -> b,witness -> witness };
            r = let canon project raw keep { a,b };
            o = let canon project r keep { a };
            return o as answer(a);
        }
        structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
            raw host scan = @host_scan as ::core::iter::Map<_,_> [];
            r rows = @sort as ::cq_storage::dedup::Sort; r canon = rows;
            o rows = @sort as ::cq_storage::dedup::Sort; o canon = rows;
        }
    }
    .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.into_iter().map(|(a,)| *a).collect::<BTreeSet<_>>(),
        BTreeSet::from([1, 2])
    );
}

#[test]
#[allow(non_snake_case)]
fn wider_join_answers_use_grouped_keys_and_keep_flat_rows() {
    let R = [(1, 2, 3, 4, 5, 6, 7)];
    let S = [(8, 9, 10, 11, 12, 13), (8, 9, 10, 11, 12, 14)];
    macro_rules! wide {
        ($endpoint:ident, $printer:path) => {
            mini_linq::compile! {
                pipeline { print_input = $endpoint; print = $printer; }
                struct Wide;
                relation R(a: i32,b: i32,c: i32,d: i32,e: i32,f: i32,g: i32);
                relation S(h: i32,i: i32,j: i32,k: i32,l: i32,m: i32);
                answer(a,b,c,d,e,f,g,h,i,j,k,l,m) :- R(a,b,c,d,e,f,g), S(h,i,j,k,l,m);
            }
            .map(|(a, b, c, d, e, f, g, h, i, j, k, l, m)| {
                vec![*a, *b, *c, *d, *e, *f, *g, *h, *i, *j, *k, *l, *m]
            })
            .collect::<Vec<_>>()
        };
    }
    let push = wide!(structures, own_push::push);
    let pull = wide!(sequence, mini_linq::passes::translate_pull);
    let expected = BTreeSet::from([
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13],
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14],
    ]);
    assert_eq!(push.len(), 2);
    assert_eq!(push.into_iter().collect::<BTreeSet<_>>(), expected);
    assert_eq!(pull.into_iter().collect::<BTreeSet<_>>(), expected);
}

#[test]
fn unit_has_one_empty_answer() {
    let push: Vec<()> = own_push::push! {
        pipeline {};
        physical { u = pipe unit; return u as answer(); }
        structures { providers {  }}
    }
    .collect();
    let pull: Vec<()> = mini_linq::passes::sequence! {
        pipeline { mini_linq::passes::sequential, mini_linq::passes::translate_pull };
        physical { u = pipe unit; return u as answer(); }
        structures { providers {  }}
    }
    .collect();
    assert_eq!(push, [()]);
    assert_eq!(push, pull);
}

/// A stage bounds lookahead from above; a second boundary inside the chain is
/// not a plain selection spine, so push realizes it at the scalar bound.
#[test]
#[allow(non_snake_case)]
fn nested_stage_boundaries_run_within_their_bound() {
    let R = [(-1, 1), (0, 2), (3, 3), (5, 4)];
    let answers: BTreeSet<_> = own_push::push! {
        pipeline {};
        physical {
            relation R(a:i32,b:i32);
            r = pipe rename R {a -> x,b -> y};
            s = pipe select r if (x >= 0);
            out = let canon project s keep {x,y};
            return out as answer(x,y);
        }
        structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
            r host scan = @host_scan as ::core::iter::Map<_,_> [];
            out rows = @sort as ::cq_storage::dedup::Sort; out canon = rows;
            r stage = batch 2;
            s stage = batch 4;
        }
    }
    .map(|(x, y)| (*x, *y))
    .collect();
    assert_eq!(answers, BTreeSet::from([(0, 2), (3, 3), (5, 4)]));
}

/// A literal point selection reads a column the result no longer carries: the
/// shared host read yields the scan carrier and must be narrowed before the
/// push loop binds the result's columns (fuzz seed 29).
#[test]
#[allow(non_snake_case)]
fn literal_point_selection_narrows_the_scan_carrier() {
    let r0: BTreeMap<(i32,), Vec<(i32,)>> =
        BTreeMap::from([((-1,), vec![(-2,)]), ((0,), vec![(5,)])]);
    let rows: Vec<_> = mini_linq::compile! {
        pipeline { print_input = structures; print = ::own_push::push; }
        struct Seed29;
        relation r0(c0: i32, c1: i32);
        answer(v0) :- r0(v0, -2), where v0 == -1 || v0 == 0;
    }
    .map(|row| *row.0)
    .collect();
    assert_eq!(rows, vec![-1]);
}

#[test]
fn both_printers_execute_nested_generators_with_owned_tuple_prefixes() {
    let rows = [(2_i32,)];
    macro_rules! run {
        ($endpoint:ident, $printer:path) => {
            mini_linq::compile! {
                pipeline { print_input = $endpoint; print = $printer; }
                struct Q; relation rows(n:i32);
                relation answer(prefix:Vec<i64>,label:Vec<i32>,index:i32,other:i32);
                answer(prefix,label,index,other) :- rows(n),
                    let prefix:Vec<i64> = vec![-1_i64],
                    for (label,index) in (0..*n).map(|i| (vec![i], i)),
                    for other in 0..(*index + 1);
            }
            .collect::<BTreeSet<_>>()
        };
    }
    let expected = BTreeSet::from([
        (vec![-1_i64], vec![0_i32], 0, 0),
        (vec![-1_i64], vec![1_i32], 1, 0),
        (vec![-1_i64], vec![1_i32], 1, 1),
    ]);
    assert_eq!(run!(structures, own_push::push), expected);
    assert_eq!(run!(sequence, mini_linq::passes::translate_pull), expected);
}

#[test]
fn both_printers_borrow_collections_and_canonicalize_generator_duplicates() {
    let rows = [(1_i32, vec![1_i32, 2, 1]), (2, vec![])];
    let captured = vec![vec![2_i64], vec![1_i64], vec![2_i64]];
    macro_rules! run {
        ($endpoint:ident, $printer:path) => {
            mini_linq::compile! {
                pipeline { print_input = $endpoint; print = $printer; }
                struct Q; relation rows(key:i32,values:Vec<i32>);
                relation answer(key:i32,value:i32,label:&Vec<i64>);
                answer(key,value,label) :- rows(key,values),
                    for value in values.iter().copied(), for label in &captured;
            }
            .collect::<Vec<_>>()
        };
    }
    let push = run!(structures, own_push::push);
    let pull = run!(sequence, mini_linq::passes::translate_pull);
    assert_eq!(push.len(), 4);
    assert_eq!(pull.len(), 4);
    let expected = BTreeSet::from([
        (&rows[0].0, 1, &captured[0]),
        (&rows[0].0, 1, &captured[1]),
        (&rows[0].0, 2, &captured[0]),
        (&rows[0].0, 2, &captured[1]),
    ]);
    assert_eq!(push.into_iter().collect::<BTreeSet<_>>(), expected);
    assert_eq!(pull.into_iter().collect::<BTreeSet<_>>(), expected);
    assert_eq!(captured.len(), 3);
}

#[test]
fn both_printers_join_generated_values_and_preserve_guard_before_chain() {
    let rows = [(0_i32,), (2,)];
    let labels = [(4_i32, vec![4_i64]), (5, vec![5_i64])];
    macro_rules! run {
        ($endpoint:ident, $printer:path) => {
            mini_linq::compile! {
                pipeline { print_input = $endpoint; print = $printer; }
                struct Q; relation rows(n:i32); relation labels(key:i32,label:Vec<i64>);
                relation answer(value:i32,label:Vec<i64>,next:i32);
                answer(value,label,next) :- rows(n), if std::convert::identity(*n) != 0,
                    for value in 0..(10 / *n), labels(value,label),
                    let next:i32 = *value + 1;
            }
            .collect::<BTreeSet<_>>()
        };
    }
    let expected = BTreeSet::from([(4, &labels[0].1, 5)]);
    assert_eq!(run!(structures, own_push::push), expected);
    assert_eq!(run!(sequence, mini_linq::passes::translate_pull), expected);
}

#[test]
fn both_printers_keep_dead_generators_empty_or_nonempty() {
    let seed = [(0_i32,)];
    macro_rules! run {
        ($endpoint:ident, $printer:path, $end:expr) => {
            mini_linq::compile! {
                pipeline { print_input = $endpoint; print = $printer; }
                struct Q; relation seed(x:i32); relation answer(x:i32);
                answer(x) :- seed(x), for _value in 0..$end;
            }
            .collect::<Vec<_>>()
        };
    }
    assert!(run!(structures, own_push::push, 0_i32).is_empty());
    assert!(run!(sequence, mini_linq::passes::translate_pull, 0_i32).is_empty());
    assert_eq!(run!(structures, own_push::push, 3_i32), [(&seed[0].0,)]);
    assert_eq!(
        run!(sequence, mini_linq::passes::translate_pull, 3_i32),
        [(&seed[0].0,)]
    );
}

#[test]
fn both_printers_propagate_generator_expression_and_iteration_panics() {
    let seed = [(0_i32,)];
    fn partial_expression() -> std::ops::Range<i32> {
        panic!("generator expression");
    }
    fn partial_iteration() -> impl Iterator<Item = i32> {
        (0..2).map(|value| {
            assert_eq!(value, 0, "generator iteration");
            value
        })
    }
    macro_rules! run {
        ($endpoint:ident, $printer:path, $generator:ident) => {
            std::panic::catch_unwind(|| {
                mini_linq::compile! {
                    pipeline { print_input = $endpoint; print = $printer; }
                    struct Q; relation seed(x:i32); relation answer(value:i32);
                    answer(value) :- seed(_), for value in $generator();
                }
                .collect::<Vec<_>>()
            })
        };
    }
    assert!(run!(structures, own_push::push, partial_expression).is_err());
    assert!(
        run!(
            sequence,
            mini_linq::passes::translate_pull,
            partial_expression
        )
        .is_err()
    );
    assert!(run!(structures, own_push::push, partial_iteration).is_err());
    assert!(
        run!(
            sequence,
            mini_linq::passes::translate_pull,
            partial_iteration
        )
        .is_err()
    );
}

#[test]
fn both_printers_apply_ir_generator_annotations_to_items() {
    let rows = [(2_i32,)];
    macro_rules! run {
        ($($passes:path),+) => {
            mini_linq::passes::select! {
                pipeline { $($passes),+ };
                physical {
                    relation rows(n:i32);
                    relation answer(value:i32,label:Vec<i32>);
                    r = pipe rename rows {n -> n};
                    g = pipe bind r with for (value,label):(i32,Vec<i32>) =
                        ((0..*n).map(|i| (i, vec![i])));
                    out = let canon project g keep {value,label};
                    return out as answer(value,label);
                }
            }
            .collect::<BTreeSet<_>>()
        };
    }
    let expected = BTreeSet::from([(0, vec![0_i32]), (1, vec![1_i32])]);
    assert_eq!(run!(own_push::push), expected);
    assert_eq!(
        run!(
            mini_linq::passes::sequence,
            mini_linq::passes::sequential,
            mini_linq::passes::translate_pull
        ),
        expected
    );
}

#[test]
fn both_printers_borrow_generator_captures_inside_union_and_fallback() {
    let rows = [(0_i32,), (1,), (2,)];
    let captured = vec![vec![1_i64], vec![2_i64]];
    let alternate = vec![vec![3_i64]];
    macro_rules! union {
        ($endpoint:ident, $printer:path) => {
            mini_linq::compile! {
                pipeline { print_input = $endpoint; print = $printer; }
                struct Q; relation rows(x:i32);
                relation answer(x:i32,y:&Vec<i64>);
                answer(x,y) :- rows(x),
                    { for y in captured.iter().take(*x as usize) } |
                    { for y in alternate.iter() };
            }
            .collect::<BTreeSet<_>>()
        };
    }
    macro_rules! fallback {
        ($endpoint:ident, $printer:path) => {
            mini_linq::compile! {
                pipeline { print_input = $endpoint; print = $printer; }
                struct Q; relation rows(x:i32);
                relation answer(x:i32,y:&Vec<i64>);
                answer(x,y) :- rows(x),
                    { for y in captured.iter().take(*x as usize) } else
                    { for y in alternate.iter() };
            }
            .collect::<BTreeSet<_>>()
        };
    }
    let expected_union = BTreeSet::from([
        (&rows[0].0, &alternate[0]),
        (&rows[1].0, &captured[0]),
        (&rows[1].0, &alternate[0]),
        (&rows[2].0, &captured[0]),
        (&rows[2].0, &captured[1]),
        (&rows[2].0, &alternate[0]),
    ]);
    let expected_fallback = BTreeSet::from([
        (&rows[0].0, &alternate[0]),
        (&rows[1].0, &captured[0]),
        (&rows[2].0, &captured[0]),
        (&rows[2].0, &captured[1]),
    ]);
    assert_eq!(union!(structures, own_push::push), expected_union);
    assert_eq!(
        union!(sequence, mini_linq::passes::translate_pull),
        expected_union
    );
    assert_eq!(fallback!(structures, own_push::push), expected_fallback);
    assert_eq!(
        fallback!(sequence, mini_linq::passes::translate_pull),
        expected_fallback
    );
    assert_eq!(captured.len(), 2);
    assert_eq!(alternate.len(), 1);
}

#[test]
#[allow(non_snake_case)]
fn canonical_consumer_delegates_duplicate_answers_and_keeps_internal_canon() {
    let R = [(1_i32, 10_i32, 0_i32), (1, 10, 1), (1, 20, 2), (3, 30, 3)];
    let mut witnesses = Vec::new();
    own_push::push_into! {
        arguments { consumer { |(a,): (i32,)| witnesses.push(a) }; };
        context { consumer = canonical };
        pipeline {};
        physical {
            relation R(a:i32,b:i32,witness:i32);
            consumer canonical;
            raw = pipe rename R {a -> a,b -> b,witness -> witness};
            r = let canon project raw keep {a,b};
            return r as answer(*a % 2);
        }
        structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; }
            raw host scan = @host_scan as ::core::iter::Map<_,_> [];
            r rows = @sort as ::cq_storage::dedup::Sort; r canon = rows;
        }
    };
    assert_eq!(witnesses, vec![1, 1, 1]);
    let canonical: BTreeSet<_> = witnesses.into_iter().collect();
    assert_eq!(canonical, BTreeSet::from([1]));
}

#[test]
#[allow(non_snake_case)]
fn input_sets_need_no_hashable_columns_in_either_printer() {
    #[derive(PartialEq, Eq)]
    struct NoHash(i32);
    let R = [(NoHash(1),), (NoHash(2),)];
    macro_rules! recorded {
        ($($printer:ident)::+; $($pipeline:tt)*) => {
            $($printer)::+! {
                pipeline { $($pipeline)* };
                physical {
                    relation R(a:NoHash);
                    r = pipe rename R {a -> a};
                    return r as answer(a);
                }
                structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; } r host scan = @host_scan as ::core::iter::Map<_,_> []; }
            }
        };
    }
    assert_eq!(recorded!(own_push::push;).count(), 2);
    assert_eq!(
        recorded!(mini_linq::passes::sequence;
            mini_linq::passes::sequential, mini_linq::passes::translate_pull
        )
        .count(),
        2
    );
}

#[test]
#[allow(non_snake_case)]
fn authored_group_provider_and_role_named_readers_execute() {
    let L = [(1,), (2,)];
    let R = [(1, 10), (1, 20), (2, 7)];
    macro_rules! run {
        ($reader:ident) => {
            mini_linq::passes::sequence! {
                pipeline { mini_linq::passes::sequential, mini_linq::passes::translate_pull };
                physical {
                    relation L(k:i32); relation R(k:i32,v:i32);
                    l = pipe rename L {k -> k};
                    r = pipe rename R {k -> k,v -> v};
                    $reader = let canon probe first[k] l,r;
                    grouped = pipe group $reader by [k] { n:usize=count(); total:i32=sum(v); };
                    return grouped as answer(k,n,total);
                }
                structures { providers { host_scan = ::core::iter::Map<_, _> { reads [], build typed }; hash_index = ::cq_storage::HashIndex<'_, _, _> { reads [exact, membership], supports [keys], build typed, join_filter, statistics_build [rows, max_group], statistics [ rows: rows occurrences exact hash_finalize stat_rows host optional build single, keys: keys distinct_keys exact hash_finalize stat_keys host optional build single, max_group: max_group max_bucket_occurrences exact hash_finalize stat_max_group host optional build single ] }; sort = ::cq_storage::dedup::Sort { reads [distinct], build inferred, shared }; group_map = ::std::collections::HashMap<_, _, ::cq_storage::HashState> { reads [], build typed }; }
                    l host scan = @host_scan as ::core::iter::Map<_,_> [];
                    r host scan = @host_scan as ::core::iter::Map<_,_> [];
                    r host result($reader) = @hash_index as ::cq_storage::HashIndex<'_,_,_> [k];
                    $reader rows = @sort as ::cq_storage::dedup::Sort; $reader canon = rows;
                    grouped group = @group_map as ::std::collections::BTreeMap<_, (usize,i32)>;
                }
            }
            .map(|(k, n, total)| (*k, n, total))
            .collect::<BTreeSet<_>>()
        };
    }
    let expected = BTreeSet::from([(1, 2, 30), (2, 1, 7)]);
    assert_eq!(run!(scan), expected);
    assert_eq!(run!(candidates), expected);
    assert_eq!(run!(membership), expected);
}
