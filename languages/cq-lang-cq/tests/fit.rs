use cq_lang_cq::fit::{Interval, Report, Rule, Semantics, check};

fn report(source: &str) -> Report {
    check(&syn::parse_str(source).unwrap()).unwrap()
}

fn rules(report: &Report) -> Vec<(Rule, String)> {
    report
        .failures
        .iter()
        .map(|failure| (failure.rule, failure.site.clone()))
        .collect()
}

#[test]
fn unrefined_let_arithmetic_fails_op_fit_and_ranges_discharge_it() {
    let unrefined = report(
        "struct Q; relation R(x: i32, y: i32); relation out(s: i32);
         out(s) :- R(x, y), let s: i32 = x + y;",
    );
    assert_eq!(rules(&unrefined), [(Rule::OpFit, "x + y".to_owned())]);
    let refined = report(
        "struct Q; relation R(x: i32 where 0..=10, y: i32 where -5..5); relation out(s: i32);
         out(s) :- R(x, y), let s: i32 = x + y;",
    );
    assert!(refined.failures.is_empty(), "{:?}", refined.failures);
}

#[test]
fn widening_before_the_product_fits_and_narrowing_by_where_applies() {
    let widened = report(
        "struct Q; relation L(price: Decimal, discount: Decimal); relation out(a: i128);
         out(a) :- L(price, discount), let a: i128 = i128::from(price.scaled()) * i128::from(discount.scaled());",
    );
    assert!(widened.failures.is_empty(), "{:?}", widened.failures);
    let narrow = report(
        "struct Q; relation L(price: Decimal, discount: Decimal); relation out(a: i64);
         out(a) :- L(price, discount), let a: i64 = price.scaled() * (100 - discount.scaled());",
    );
    assert_eq!(
        rules(&narrow),
        [(
            Rule::OpFit,
            "price . scaled () * (100 - discount . scaled ())".to_owned()
        )]
    );
    let guarded = report(
        "struct Q; relation R(x: i64); relation out(y: i64);
         out(y) :- R(x), where x >= 0, where x < 1000, let y: i64 = x * x;",
    );
    assert!(guarded.failures.is_empty(), "{:?}", guarded.failures);
}

#[test]
fn sums_and_counts_need_a_valuation_bound() {
    let unbounded = report(
        "struct Q; relation L(o: i64, line: i64, price: i64 where 0..=10_494_950);
         relation out(total: i64, n: usize);
         out(sum(price), count()) :- L(o, line, price);",
    );
    assert_eq!(unbounded.valuations, None);
    assert_eq!(
        rules(&unbounded),
        [
            (Rule::SumFit, "total".to_owned()),
            (Rule::CountFit, "n".to_owned())
        ]
    );
    let bounded = report(
        "struct Q;
         relation Orders(o: i64, customer: i32) where key(o), rows <= 1_500_000;
         relation Lines(o: i64, line: i64, price: i64 where 0..=10_494_950) where key(o, line), degree(o) <= 7;
         relation out(customer: i32, total: i64, n: usize);
         out(customer, sum(price), count()) :- Orders(o, customer), Lines(o, line, price);",
    );
    assert_eq!(bounded.valuations, Some(10_500_000));
    assert!(bounded.failures.is_empty(), "{:?}", bounded.failures);
    let total = &bounded.aggregates[0];
    assert_eq!(total.semantics, Semantics::Exact);
    assert_eq!(
        total.result,
        Some(Interval::new(0, 10_500_000 * 10_494_950))
    );
    let narrow = report(
        "struct Q;
         relation Lines(o: i64, line: i64, price: i64 where 0..=10_494_950) where rows <= 10_500_000;
         relation out(total: i32);
         out(sum(price)) :- Lines(o, line, price);",
    );
    assert_eq!(rules(&narrow), [(Rule::SumFit, "total".to_owned())]);
}

#[test]
fn keys_bound_joins_and_blocks_add_their_arms() {
    let joined = report(
        "struct Q;
         relation A(k: i32, v: i32) where rows <= 100;
         relation B(k: i32, w: i32) where key(k);
         relation C(k: i32) where rows <= 7;
         relation out(n: usize);
         out(count()) :- A(k, v), B(k, w), { C(k) } | { A(k, w) };",
    );
    // A: 100, B keyed on k: 1, block: C fully bound (1) + A fully bound (1).
    assert_eq!(joined.valuations, Some(200));
    let cross = report(
        "struct Q; relation A(k: i32) where rows <= 4294967296; relation out(n: u32);
         out(count()) :- A(x), A(y);",
    );
    assert_eq!(rules(&cross), [(Rule::CountFit, "n".to_owned())]);
}

/// The bound is the least over chain orders: starting at the smallest
/// relation (Nation) and walking unkeyed foreign keys would give
/// 25 * 1_000 * 10_000 * 7, the key/degree chain from Orders gives 70_000.
#[test]
fn the_valuation_bound_takes_the_least_chain_order() {
    let star = report(
        "struct Q;
         relation Nation(n: i32) where key(n), rows <= 25;
         relation Customer(c: i64, n: i32) where key(c), rows <= 1_000;
         relation Orders(o: i64, c: i64) where key(o), rows <= 10_000;
         relation Lines(o: i64, line: i64, price: i64 where 0..=10_494_950)
             where key(o, line), degree(o) <= 7, rows <= 70_000;
         relation out(n: i32, total: i64);
         out(n, sum(price)) :- Orders(o, c), Lines(o, line, price), Customer(c, n), Nation(n);",
    );
    assert_eq!(star.valuations, Some(70_000));
    assert!(star.failures.is_empty(), "{:?}", star.failures);
}

#[test]
fn named_semantics_are_not_exact_obligations() {
    let modular = report(
        "struct Q; relation R(x: i64); relation out(total: std::num::Wrapping<i64>);
         out(sum(y)) :- R(x), let y = std::num::Wrapping(x);",
    );
    assert_eq!(modular.aggregates[0].semantics, Semantics::Modular);
    assert!(modular.failures.is_empty(), "{:?}", modular.failures);
}

#[test]
fn division_by_a_range_containing_zero_fails() {
    let divided = report(
        "struct Q; relation R(x: i64 where 0..=10, y: i64 where 0..=10); relation out(q: i64);
         out(q) :- R(x, y), let q: i64 = x / y;",
    );
    assert_eq!(rules(&divided), [(Rule::OpFit, "x / y".to_owned())]);
    let positive = report(
        "struct Q; relation R(x: i64 where 0..=10, y: i64 where 1..=10); relation out(q: i64);
         out(q) :- R(x, y), let q: i64 = x / y;",
    );
    assert!(positive.failures.is_empty(), "{:?}", positive.failures);
}

#[test]
fn measures_over_answer_rows_use_the_column_type_and_the_body_bound() {
    use cq_lang_cq::fit::{Measure, check_with_measures};
    use cq_syntax::algebra::AggregateKind;
    let program = syn::parse_str(
        "struct Q; relation Sale(d: i32, id: i32, a: i32 where 0..=100) where rows <= 1000;
         rows(d, id, a) :- Sale(d, id, a);",
    )
    .unwrap();
    let measures = [
        Measure {
            name: "n".into(),
            kind: AggregateKind::Count,
            column: None,
        },
        Measure {
            name: "s".into(),
            kind: AggregateKind::Sum,
            column: Some("a".into()),
        },
    ];
    let fitting = check_with_measures(&program, &measures).unwrap();
    assert!(fitting.failures.is_empty(), "{:?}", fitting.failures);
    assert_eq!(
        fitting.aggregates[1].result,
        Some(Interval::new(0, 100_000))
    );
    let program = syn::parse_str(
        "struct Q; relation Sale(d: i32, id: i32, a: i32 where 0..=100) where rows <= 100000000;
         rows(d, id, a) :- Sale(d, id, a);",
    )
    .unwrap();
    let wide = check_with_measures(&program, &measures).unwrap();
    assert_eq!(rules(&wide), [(Rule::SumFit, "s".to_owned())]);
}
